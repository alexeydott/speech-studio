//! Machine-local witness for exactly one completed candidate publication.
use super::*;
use std::{
    fs,
    io::{Read, Write},
    sync::{atomic::AtomicBool, Arc},
};

const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceProof {
    pub source: Source,
    pub hash: String,
    pub alignment: Option<sp::Alignment>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Arm {
    take: u32,
    plan_id: String,
    receipt: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Witness {
    format: u32,
    project_id: String,
    block_id: String,
    revision: u64,
    guard: String,
    binding: BlockBinding,
    draft: Option<Draft>,
    added: Option<String>,
    source: Option<SourceProof>,
    arms: Vec<Arm>,
}

fn deny_link(path: &Path) -> Result<(), String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(stale()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(stale());
        }
    }
    if m.is_symlink() {
        return Err(stale());
    }
    Ok(())
}

fn path(p: &SpeechPaths, pid: &str, plan: &str) -> Result<PathBuf, String> {
    witness_path(&p.workspace.join(pid),pid,plan)
}
fn witness_path(dir:&Path,pid:&str,plan:&str)->Result<PathBuf,String> {
    if !crate::platform::workspace::is_pid(pid)
        || dir.file_name().and_then(|x|x.to_str())!=Some(pid)
        || plan.len() != 10
        || !plan
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(stale());
    }
    deny_link(dir)?;
    let local = dir.join(".acting-local");
    deny_link(&local)?;
    Ok(local.join(format!("witness-{plan}.json")))
}

fn read_witness(file:&Path)->Result<Witness,String>{
    deny_link(file)?;
    let mut bytes=Vec::new();
    fs::File::open(file).map_err(|_|stale())?.take(MAX_BYTES as u64+1)
        .read_to_end(&mut bytes).map_err(|_|stale())?;
    if bytes.len()>MAX_BYTES {return Err(stale());}
    serde_json::from_slice(&bytes).map_err(|_|stale())
}

/// Only actual, locally generated output qualifies. An archive has no witness;
/// a metadata-shaped plan or a different take cannot change export policy.
pub(super) fn output_witness(src:&Path,plan:&PerformancePlan,meta:&TakePerformance,take:&Take)->Result<bool,String>{
    let dir=src.parent().and_then(Path::parent).ok_or_else(stale)?;
    let pid=&plan.snapshot.project_id;
    if src.file_name().and_then(|x|x.to_str())!=Some(take.file.as_str())
        || src.parent().and_then(Path::file_name).and_then(|x|x.to_str())!=Some("takes")
        || dir.file_name().and_then(|x|x.to_str())!=Some(pid.as_str()) {return Ok(false);}
    deny_link(src)?; deny_link(src.parent().ok_or_else(stale)?)?;
    let file=witness_path(dir,pid,&plan.id)?;
    if !file.try_exists().map_err(|_|stale())? {return Ok(false);}
    let w=read_witness(&file)?;
    let mut generated=take.clone();
    if generated.source=="acting" {
        // Acceptance changes just these two fields of the generated take.
        generated.source="acting_candidate".into(); generated.key=format!("audition:{}",plan.id);
    }
    Ok(w.format==1 && w.project_id==*pid && w.block_id==plan.snapshot.block_id
        && plan.snapshot.revision.checked_add(1)==Some(w.revision)
        && w.arms.len()==1 && w.arms[0].take==take.n && w.arms[0].plan_id==plan.id
        && w.arms[0].receipt==key(&(plan,meta,&generated))?)
}

/// Called inside the project writer. A half-published witness cannot match
/// both the durable project revision and all candidate receipts.
pub(super) fn store(p: &SpeechPaths, d: &Prepared, receipts: &[String]) -> Result<PathBuf, String> {
    let snap = &d.plan.snapshot;
    let source = d.clip.as_ref().map(|c| SourceProof {
        source: c.source,
        hash: c.source_hash.clone(),
        alignment: c.matching.as_ref().map(|l| l.info.clone()),
    });
    let witness = Witness {
        format: 1,
        project_id: snap.project_id.clone(),
        block_id: snap.block_id.clone(),
        revision: snap.revision.checked_add(1).ok_or_else(stale)?,
        guard: d.guard.clone(),
        binding: d.binding.clone(),
        draft: d.draft.clone(),
        added: d.added.clone(),
        source,
        arms: std::iter::once(d)
            .chain(d.neutral.as_deref())
            .zip(receipts)
            .map(|(arm, hash)| Arm {
                take: arm.number,
                plan_id: arm.plan.id.clone(),
                receipt: hash.clone(),
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&witness).map_err(|_| unsupported())?;
    if bytes.len() > MAX_BYTES {
        return Err(unsupported());
    }
    let file = path(p, &snap.project_id, &d.plan.id)?;
    let private = file.parent().ok_or_else(stale)?;
    match fs::create_dir(private) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(stale()),
    }
    deny_link(private)?;
    let mut handle = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&file)
        .map_err(|_| stale())?;
    if handle
        .write_all(&bytes)
        .and_then(|_| handle.sync_all())
        .is_err()
    {
        drop(handle);
        let _ = fs::remove_file(&file);
        return Err(stale());
    }
    Ok(file)
}

pub(in crate::speech) fn available(
    p: &SpeechPaths,
    pid: &str,
    b: &Block,
    t: &TakePerformance,
    rev: u64,
    frozen: Option<&PerformancePlan>,
) -> bool {
    frozen.is_some_and(|plan| {
        plan.id == t.plan_id
            && plan.route == Route::TtsStyle
            && plan.snapshot.revision.checked_add(1) == Some(rev)
    }) && b
        .takes
        .iter()
        .any(|take| take.n == t.take && eligible(take))
        && path(p, pid, &t.plan_id).is_ok_and(|path| deny_link(&path).is_ok() && path.is_file())
}

pub(in crate::speech) fn reattest(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    rev: u64,
    plan_id: &str,
    number: u32,
    lease: Arc<AtomicBool>,
) -> Result<Prepared, String> {
    reopen(
        p,
        pid,
        bid,
        rev,
        plan_id,
        number,
        lease,
        cfg!(test) || crate::speech::acting_api::available(),
    )
}

pub(super) fn reopen(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    rev: u64,
    plan_id: &str,
    number: u32,
    lease: Arc<AtomicBool>,
    enabled: bool,
) -> Result<Prepared, String> {
    if !enabled {
        return Err(unsupported());
    }
    storage::with_writer(&p.workspace, pid, || {
        let file = path(p, pid, plan_id)?;
        let w=read_witness(&file)?;
        if w.format != 1
            || w.project_id != pid
            || w.block_id != bid
            || w.revision != rev
            || !(1..=2).contains(&w.arms.len())
            || w.arms[0].plan_id != plan_id
            || w.arms[0].take != number
        {
            return Err(stale());
        }
        let (current, revision) = storage::load_with_revision(&p.workspace, pid)?;
        if revision != rev {
            return Err(stale());
        }
        let selected = block(&current, bid)?;
        if selected.active.is_none() && selected.approved_take.is_none() {
            return Err(fail(Status::Inapplicable, Reason::ProtectedBlock));
        }
        let mut arms = w.arms.iter().map(|a| {
            let plan = ctx::frozen(&current, bid, a.take)
                .filter(|x| {
                    x.id == a.plan_id
                        && x.route == Route::TtsStyle
                        && x.snapshot.revision.checked_add(1) == Some(rev)
                })
                .ok_or_else(stale)?
                .clone();
            let role = plan.provenance.get("style_pair_arm").map(String::as_str);
            if (a.take == number && role == Some("neutral"))
                || (a.take != number && role != Some("neutral"))
            {
                return Err(stale());
            }
            Ok(Prepared {
                neutral: None,
                line: None,
                rhythm: None,
                consumed: Arc::new(AtomicBool::new(true)),
                receipts: Default::default(),
                lease: Some(lease.clone()),
                input_key: plan.provenance.get("input_key").ok_or_else(stale)?.clone(),
                target_key: plan.provenance.get("target_key").ok_or_else(stale)?.clone(),
                binding: w.binding.clone(),
                text: String::new(),
                spoken: String::new(),
                instruction: None,
                clip: None,
                params: Default::default(),
                models: RenderModels::capture(p, &[]),
                plan,
                number: a.take,
                guard: w.guard.clone(),
                variant: "restored".into(),
                draft: w.draft.clone(),
                added: w.added.clone(),
                restored_source: w.source.clone(),
                restored: true,
            })
        });
        let mut primary = arms.next().ok_or_else(stale)??;
        primary.neutral = arms.next().transpose()?.map(Box::new);
        let receipts = w.arms.into_iter().map(|a| a.receipt).collect();
        primary.receipts.set(receipts).map_err(|_| stale())?;
        let (prior, take) = snapshot(p, pid, bid, &primary, &current)?;
        if !eligible(take) {
            return Err(fail(Status::Inapplicable, Reason::FailedQc));
        }
        primary.verify(p, pid, bid, &prior, primary.plan.snapshot.revision)?;
        primary.live()?;
        Ok(primary)
    })
}
