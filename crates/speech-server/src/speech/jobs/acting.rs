//! K5-K7 style auditions. Prepared is a short-lived server capability, never
//! reconstructed from request JSON or a plan found in an imported project.
use super::*;
use crate::performance::{alignment::Projection, compile, types::*};
use crate::speech::storage;
use sp::acting as ctx;
mod line;
pub(in crate::speech) mod target_rhythm;
pub(in crate::speech) use line::{LineProof, SessionLineProof};
mod attestation;
mod pair;
pub(in crate::speech) use attestation::{reattest, available as reattest_available};
mod render;
mod replay_dictionary;
mod source;
pub(in crate::speech) use source::{proof_format, reviewed_reference, ReferenceReview};
#[cfg(test)]
pub(in crate::speech) mod tests;

fn voice_kind(engine: &str, voice: &str) -> VoiceKind {
    if preset_of(engine, Some(voice)).is_some() {
        VoiceKind::Preset
    } else {
        VoiceKind::Clone
    }
}

/// Resolve against the effective binding (including unsaved overrides). This
/// is an advisory source identity, never a substitute for pinning its bytes.
pub(in crate::speech) fn source_hint(
    p: &SpeechPaths,
    project: &SpeechProject,
    b: &Block,
) -> (Source, Option<MatchPrevious>) {
    let engine = project.engine_of(b);
    let voice = project.voice_of(b).unwrap_or_else(|| "own_ref".into());
    let kind = voice_kind(engine, &voice);
    let source = source::select(project, b, synth_ref_limit(p, engine), kind);
    let previous = match source {
        Source::Continuation | Source::MatchPrevious => {
            sp::continuation_source(project, b).map(|(left, take)| MatchPrevious {
                block: left.id.clone(),
                take: take.n,
            })
        }
        _ => None,
    };
    (source, previous)
}

/// Advisory source identities for one immutable editor view. Never caches source bytes or settings across requests.
pub(in crate::speech) struct SourceHints<'a> {
    project: &'a SpeechProject,
    base_limit: f64,
    sources: std::collections::HashMap<&'a str, (&'a Block, &'a Take)>,
}

impl<'a> SourceHints<'a> {
    pub(in crate::speech) fn new(p: &SpeechPaths, project: &'a SpeechProject) -> Self {
        let index = ctx::KeyIndex::new(project);
        Self {
            project,
            base_limit: ref_limit(&p.models_root),
            sources: sp::continuation_index_for(project, index.as_ref()),
        }
    }

    pub(in crate::speech) fn hint(&self, b: &Block) -> (Source, Option<MatchPrevious>) {
        let engine = self.project.engine_of(b);
        let voice = self.project.voice_of(b).unwrap_or_else(|| "own_ref".into());
        let candidate = self.sources.get(b.id.as_str()).copied();
        let kind = voice_kind(engine, &voice);
        let limit = engine_ref_limit(self.base_limit, engine);
        let source = source::select_from(b, kind, || {
            candidate.is_some_and(|(_, take)| usable_ref_duration(take, limit))
        });
        let previous = match source {
            Source::Continuation | Source::MatchPrevious => candidate.map(|(left, take)| MatchPrevious {
                block: left.id.clone(),
                take: take.n,
            }),
            _ => None,
        };
        (source, previous)
    }
}

fn failure(f: Failure) -> String {
    format!(
        "performance: {}",
        serde_json::to_string(&f).expect("failure DTO")
    )
}
fn fail(status: Status, reason: Reason) -> String {
    failure(Failure {
        schema: Version,
        status,
        reason,
        block_id: None,
        range: None,
    })
}
fn stale() -> String {
    fail(Status::Stale, Reason::StaleSource)
}
pub(super) fn unsupported() -> String {
    fail(Status::Inapplicable, Reason::UnsupportedMode)
}
fn key(data: &impl serde::Serialize) -> Result<String, String> {
    Ok(digest(
        &serde_json::to_string(data).map_err(|_| unsupported())?,
    ))
}
fn block<'a>(project: &'a SpeechProject, id: &str) -> Result<&'a Block, String> {
    project
        .blocks()
        .find(|b| b.id == id && !b.hidden)
        .ok_or_else(stale)
}
fn recognize(
    p: &SpeechPaths,
    file: &Path,
    lang: &str,
) -> Result<crate::app::recognition::Heard, String> {
    crate::jobs::check_cancelled()?;
    if !lang.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'-') {
        return Err(unsupported());
    }
    crate::app::recognition::transcribe(&p.repo_root, &p.models_root, file, lang, "performance")
}

type LineTranscript = (String, Vec<(String, f64, f64)>);

/// Recognize a *server-cropped* file then place word times once on the
/// original recording timeline. This path never installs an ASR model.
pub(in crate::speech) fn line_words(
    p: &SpeechPaths,
    cut_wav: &Path,
    lang: &str,
    cut: [f64; 2],
) -> Result<LineTranscript, String> {
    if cut.iter().any(|t| !t.is_finite()) || cut[0] < 0. || cut[0] >= cut[1] {
        return Err(fail(Status::Invalid, Reason::AmbiguousRange));
    }
    crate::app::recognition::choice_of(&p.repo_root, &p.models_root, lang, "performance", "")
        .map_err(|_| fail(Status::Inapplicable, Reason::MissingModel))?;
    let heard = recognize(p, cut_wav, lang).map_err(|e| {
        if e == crate::jobs::CANCELLED || e.starts_with("performance: {") {
            e
        } else {
            "acting_asr_failed".into()
        }
    })?;
    if heard.words.is_empty() {
        return Err(fail(Status::Inapplicable, Reason::MissingText));
    }
    Ok((heard.text, source_line_times(heard.words, cut)?))
}

/// Only the line proof uses raw recognition seconds. Millisecond formatting
/// in ordinary project QC remains unchanged; never round to ms then to frames.
fn source_line_times(mut words: Vec<crate::voices::ref_pick::Word>, cut: [f64;2]) -> Result<Vec<(String,f64,f64)>,String> {
    if !cut[0].is_finite() || !cut[1].is_finite() || cut[0]<0. || cut[0]>=cut[1]
        || words.iter().any(|w| !w.start.is_finite() || !w.end.is_finite() || w.start>=w.end)
    { return Err(fail(Status::Inapplicable,Reason::AmbiguousRange)); }
    place_checked_words(&Take {cut:Some(cut),..Default::default()}, &mut words);
    if words.iter().any(|w| w.start>=w.end) {
        return Err(fail(Status::Inapplicable,Reason::AmbiguousRange));
    }
    Ok(words.into_iter().map(|w|(w.word,w.start,w.end)).collect())
}

/// Trusted adapter inputs. Evidence and version must come from the server.
/// The binding is an overlay; even a protected block is unchanged until accept.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::speech) struct Draft {
    pub character: Option<CharacterProfile>,
    pub style: Option<StyleRevision>,
}

fn section(project: &mut SpeechProject) -> &mut Performance {
    project.performance.get_or_insert(Performance {
        schema: Version,
        characters: None,
        styles: None,
        samples: None,
        scenes: None,
        bindings: None,
        plans: None,
        takes: None,
    })
}

/// Derive original bytes from the live block, never from the browser. A
/// translation must already be a registered and approved revision.
fn register(project: &mut SpeechProject, binding: &BlockBinding) -> Result<Option<String>, String> {
    let text = block(project, &binding.block_id)?.text.clone();
    let r = binding.reading.as_ref().ok_or_else(stale)?;
    if digest(&text) != r.original.digest {
        return Err(stale());
    }
    let id = format!("{}@{}", r.original.id, r.original.rev);
    let added = if let std::collections::btree_map::Entry::Vacant(e) =
        project.reading_revisions.entry(id.clone())
    {
        e.insert(text);
        Some(id)
    } else {
        None
    };
    project.reading_text(&r.original)?;
    project.reading_text(&r.selected)?;
    Ok(added)
}
fn overlay(
    project: &mut SpeechProject,
    binding: &BlockBinding,
    draft: Option<&Draft>,
) -> Result<(), String> {
    let Some(draft) = draft else { return Ok(()) };
    let speaker = block(project, &binding.block_id)?.speaker.clone();
    let perf = section(project);
    if let Some(c) = &draft.character {
        if c.speaker != speaker {
            return Err(stale());
        }
        let chars = perf.characters.get_or_insert_with(Vec::new);
        match chars
            .iter()
            .find(|old| old.id == c.id || old.speaker == speaker)
        {
            Some(old) if old != c => return Err(stale()),
            Some(_) => (),
            None => chars.push(c.clone()),
        }
    }
    if let Some(s) = &draft.style {
        if s.purpose != Purpose::Style
            || binding.style_rev.as_deref() != Some(&format!("{}@{}", s.id, s.rev))
        {
            return Err(unsupported());
        }
        let styles = perf.styles.get_or_insert_with(Vec::new);
        match styles.iter().find(|old| old.id == s.id && old.rev == s.rev) {
            Some(old) if old != s => return Err(stale()),
            Some(_) => (),
            None => styles.push(s.clone()),
        }
    }
    Ok(())
}

fn commit<T>(
    d: &Prepared,
    p: &SpeechPaths,
    pid: &str,
    expected: u64,
    edit: impl FnOnce(&mut SpeechProject) -> Result<T, String>,
) -> Result<T, String> {
    storage::with_writer(&p.workspace, pid, || {
        let (mut project, rev) = storage::load_with_revision(&p.workspace, pid)?;
        refuse_drama_trial(&project)?;
        if rev != expected {
            return Err(stale());
        }
        let out = edit(&mut project)?;
        d.live()?;
        storage::save_checked_revision(&p.workspace, pid, &project, rev).map_err(|e| {
            if e == "performance: stale project" {
                stale()
            } else {
                e
            }
        })?;
        Ok(out)
    })
}
pub(in crate::speech) struct Options {
    pub draft: Option<Draft>,
    pub binding: BlockBinding,
    pub previous: Option<MatchPrevious>,
    pub evidence: compile::Evidence,
    pub instruction_language_checked: bool,
    pub version: String,
    pub seed: Option<u64>,
    pub variant: String,
}
#[derive(Clone)]
pub(in crate::speech) struct Prepared {
    neutral: Option<Box<Prepared>>,
    line: Option<line::Line>,
    rhythm: Option<target_rhythm::Goal>,
    replay_dictionary: Option<replay_dictionary::Pinned>,
    restored: bool,
    restored_source: Option<attestation::SourceProof>,
    consumed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    receipts: std::sync::Arc<std::sync::OnceLock<Vec<String>>>,
    pub lease: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub plan: PerformancePlan,
    pub input_key: String,
    pub target_key: String,
    binding: BlockBinding,
    text: String,
    spoken: String,
    instruction: Option<String>,
    clip: Option<std::sync::Arc<source::Pinned>>,
    params: tts_host::Params,
    models: RenderModels,
    number: u32,
    guard: String,
    variant: String,
    draft: Option<Draft>,
    added: Option<String>,
}

impl Prepared {
    /// The rendered request uses this pinned clip, not the editor's
    /// demonstration, a voice name, or a historical take selected in the UI.
    pub(in crate::speech) fn has_similarity_reference(&self) -> bool {
        self.clip.is_some() && self.neutral.as_ref().is_none_or(|d| d.clip.is_some())
    }
}

fn bind(p: &mut SpeechProject, b: &BlockBinding, link: bool) -> Result<(), String> {
    let bindings = p
        .performance
        .as_mut()
        .ok_or_else(stale)?
        .bindings
        .get_or_insert_with(Vec::new);
    bindings.retain(|x| x.block_id != b.block_id);
    bindings.push(b.clone());
    if link {
        p.block_mut(&b.block_id).ok_or_else(stale)?.match_previous = true;
    }
    Ok(())
}

fn assets(
    p: &SpeechPaths,
    pid: &str,
    project: &SpeechProject,
    b: &Block,
    sample_checked_by_line_proof: Option<&str>,
) -> Result<String, String> {
    let mut files = vec![];
    for n in [b.active, b.approved_take, b.pinned].into_iter().flatten() {
        let take = b.takes.iter().find(|t| t.n == n).ok_or_else(stale)?;
        files.push(source::hash(&crate::speech::review_montage::take_path(
            p, pid, take,
        )?)?);
    }
    if let Some(r) = ctx::binding(project, b).and_then(|x| x.sample.as_ref()) {
        let sample = project
            .performance
            .as_ref()
            .and_then(|x| x.samples.as_ref())
            .and_then(|s| s.iter().find(|s| s.id == r.id))
            .ok_or_else(stale)?;
        if !sample.consent || sample.availability != Availability::Available {
            return Err(fail(Status::Inapplicable, Reason::MissingConsent));
        }
        if sample.asset_id.is_some() && sample_checked_by_line_proof != Some(sample.id.as_str()) {
            let path = storage::asset_path(&p.workspace.join(pid), sample)?;
            if std::fs::metadata(&path).map_err(|_| stale())?.len() > 128 * 1024 * 1024 {
                return Err(unsupported());
            }
            storage::check_wav(sample, &std::fs::read(path).map_err(|_| stale())?)
                .map_err(|_| stale())?;
        }
    }
    key(&(
        files,
        crate::engines::models::load_selection(&p.models_root),
        crate::engines::stress::omograph_model(&p.models_root),
    ))
}

/// Adapter tags pin the host's model choice. Include the selected files'
/// identities as well: replacing an artifact under the same quant must not
/// authorize an old audition. Never persist model paths or device settings.
fn artifacts(p: &SpeechPaths, engine: &str, kind: VoiceKind) -> Result<String, String> {
    use crate::engines::{models, qwen_tts as q};
    let root = &p.models_root;
    let mut paths = Vec::new();
    match engine {
        "qwen3-tts" | "qwen3-tts-ru" => {
            paths.push(q::dir(root).join(q::CODEC));
            if let Some(path) = q::talker(root, &models::qwen_quant(root), kind == VoiceKind::Clone)
            {
                paths.push(path)
            }
            if engine == q::ENGINE_STRESS {
                paths.push(q::dir(root).join(q::STRESS_LORA))
            }
        }
        "voxcpm2" => paths.push(crate::engines::voxcpm::gguf(root)),
        "audio8" => paths.push(crate::engines::audio8::gguf(root)),
        "higgs" => paths.push(models::higgs_source(root)?.0),
        "drama3" | "supertonic" => {
            let folder = if engine == "drama3" {
                paths.push(models::drama_dll(root));
                root.join(engine)
            } else {
                crate::engines::supertonic::dir(root)
            };
            if folder.is_dir() {
                for entry in std::fs::read_dir(folder).map_err(|_| stale())? {
                    paths.push(entry.map_err(|_| stale())?.path())
                }
            }
        }
        _ => return Err(unsupported()),
    }
    if let Some(exe) = std::env::var_os("SPEECH_STUDIO_AUDIOCPP_SERVER") {
        paths.push(exe.into())
    }
    paths.sort();
    let mut identities = Vec::new();
    for path in paths {
        let stamp = match std::fs::metadata(&path) {
            Ok(m) => Some((m.len(), m.modified().map_err(|_| stale())?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            _ => return Err(stale()),
        };
        identities.push((path, stamp));
    }
    let settings = models::load_selection(root);
    key(&(
        identities,
        settings.get("tts_backend"),
        settings.get("drama_vram_limit_mb"),
    ))
}

fn selection(project: &SpeechProject, b: &Block) -> Result<SelectionSnapshot, String> {
    let selected = b
        .takes
        .iter()
        .filter(|t| [b.active, b.approved_take, b.pinned].contains(&Some(t.n)))
        .collect::<Vec<_>>();
    Ok(SelectionSnapshot {
        active: b.active,
        approved: b.approved_take,
        pinned: b.pinned,
        review: (!b.review.is_empty()).then(|| b.review.clone()),
        trim_hash: key(&selected.iter().map(|t| t.cut).collect::<Vec<_>>())?,
        qc_hash: key(&selected)?,
        cue_hash: key(&cue_boundary_snapshot(project, b))?,
    })
}

pub(in crate::speech) fn preview(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    o: Options,
) -> Result<Prepared, String> {
    if o.variant == "line" || o.binding.reference_mode.is_some_and(|mode| mode != Requested::Auto) {
        return Err(unsupported());
    }
    preview_impl(p, (pid, bid), expected_revision, o, None, None, None)
}

pub(in crate::speech) fn preview_reference(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    o: Options,
    mode: Requested,
    review: &ReferenceReview,
) -> Result<Prepared, String> {
    if o.variant != "style" || o.previous.is_some() || !review.valid(mode) {
        return Err(unsupported());
    }
    preview_impl(p, (pid, bid), expected_revision, o, None, None, Some((mode, review)))
}

pub(in crate::speech) fn preview_line(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    o: Options,
    review: LineProof,
) -> Result<Prepared, String> {
    if o.variant != "line"
        || o.binding.reference_mode.is_some_and(|mode| mode != Requested::Auto)
        || o.previous.is_some()
        || o.binding
            .sample
            .as_ref()
            .is_none_or(|s| s.purpose != Purpose::Line)
    {
        return Err(unsupported());
    }
    preview_impl(p, (pid, bid), expected_revision, o, Some(review), None, None)
}

/// Private line preview keeps the reviewed sample outside the project graph.
pub(in crate::speech) fn preview_session_line(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    o: Options,
    proof: SessionLineProof,
) -> Result<Prepared, String> {
    let sample = proof.sample;
    if o.variant != "line"
        || o.binding.reference_mode.is_some_and(|mode| mode != Requested::Auto)
        || o.previous.is_some()
        || sample.storage != Storage::Session
        || sample.purpose != Purpose::Line
        || !sample.consent
        || sample.availability != Availability::Available
        || o.binding
            .sample
            .as_ref()
            .is_none_or(|s| s.id != sample.id || s.purpose != Purpose::Line)
    {
        return Err(unsupported());
    }
    sample
        .check()
        .map_err(|s| fail(s, Reason::IncompatibleRecipe))?;
    preview_impl(
        p,
        (pid, bid),
        expected_revision,
        o,
        Some(LineProof {
            audio: proof.audio,
            evidence: proof.evidence,
        }),
        Some(std::sync::Arc::new(sample)),
        None,
    )
}

/// Prepare the same pinned S→N→U→E path used by synthesis, without looking
/// at a voice reference, loading a TTS host, or mutating the project.
pub(in crate::speech) fn prepare_line_reading(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    o: &Options,
) -> Result<(Reading, LanguagePlan, Projection), String> {
    let (mut project, rev) = storage::load_with_revision(&p.workspace, pid)?;
    refuse_drama_trial(&project)?;
    if rev != expected_revision || o.binding.block_id != bid {
        return Err(stale());
    }
    if o.variant != "line" || o.binding.mode == Mode::Off {
        return Err(unsupported());
    }
    register(&mut project, &o.binding)?;
    overlay(&mut project, &o.binding, o.draft.as_ref())?;
    let b = block(&project, bid)?;
    let engine = project.engine_of(b);
    let voice = project
        .voice_of(b)
        .or_else(|| b.own_ref.as_ref().map(|_| "own_ref".into()))
        .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingVoice))?;
    let language = o
        .binding
        .language_plan
        .clone()
        .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingProfile))?;
    let code = language
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or_else(unsupported)?;
    let mut reading = o.binding.reading.clone().ok_or_else(stale)?;
    if project.reading_text(&reading.original)? != b.text {
        return Err(stale());
    }
    let projection = project_reading(
        p,
        &project,
        &mut reading,
        code,
        engine,
        &voice,
        &dictionary(p, &project),
    )?;
    projection
        .check(&language, &reading)
        .map_err(|s| fail(s, Reason::AmbiguousRange))?;
    Ok((reading, language, projection))
}

fn project_reading(
    p: &SpeechPaths,
    project: &SpeechProject,
    reading: &mut Reading,
    code: &str,
    engine: &str,
    voice: &str,
    entries: &[crate::text::pron_dict::Entry],
) -> Result<Projection, String> {
    let text = project.reading_text(&reading.selected)?;
    let opts = prep_opts(
        p,
        project,
        code,
        engine,
        Some(voice),
        entries,
        project.settings.auto_stress,
    );
    let prepared = preparation::prepare(text, &opts)?;
    let rules = crate::text::prep::Opts {
        lang: code,
        engine,
        voice: Some(voice),
        entries,
        normalize: opts.normalize,
        normalize_off: opts.normalize_off,
    };
    let projection = Projection::from_prepared(text, &rules, &prepared.text, &prepared.engine_text)
        .map_err(|s| fail(s, Reason::AmbiguousRange))?;
    // K1 selected S is immutable. Derive U on the server, never from a client hash.
    reading.prepared_digest = digest(&prepared.text);
    if !matches!(stx::pieces(&prepared.text).as_slice(), [Piece::Say(_)]) {
        return Err(unsupported());
    }
    Ok(projection)
}

/// Model-free editor preflight. The runtime later derives its own U/E for
/// the same immutable S; preview never invokes the optional stress model.
pub(in crate::speech) fn author_projection(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    text: &str,
    lang: &str,
) -> Result<Projection, String> {
    let entries = dictionary(p, project);
    author_projection_inner(p, project, block, text, lang, &entries, None)
}

pub(in crate::speech) fn author_projection_bounded(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    text: &str,
    lang: &str,
    byte_limit: usize,
) -> Result<(Projection, String), String> {
    let refused = || "prosody_preparation_budget".to_owned();
    if text.len() > byte_limit || project.dictionary.len() > 2048
        || project.dictionary.iter().fold(0usize, |n,e| n.saturating_add(e.find.len()).saturating_add(e.say.len())) > 256*1024
    {
        return Err(refused());
    }
    let mut entries = project.dictionary.clone();
    let global = pron_dict::load_global_bounded(&p.repo_root, 1024*1024).map_err(|_| refused())?;
    // Ordinary key compilation validates every global regex, even one that
    // would not apply to this line. Abstain rather than compile one here.
    if entries.len().saturating_add(global.len()) > 2048
        || entries.iter().chain(&global).any(|e| e.kind == "regex")
    {
        return Err(refused());
    }
    if pron_dict::validate(&global).is_err() {
        return Err(refused());
    }
    entries.extend(global);
    let projection = author_projection_inner(p, project, block, text, lang, &entries, Some(byte_limit))?;
    // Same ordered local/global rows as ordinary block_key, no second file
    // read. Borrow this bounded snapshot for the original key calculator.
    let compiled = pron_dict::compiled(&entries);
    Ok((projection, block_key_with(p, project, block, &compiled)))
}

// Review-only upper bound. Dictionary replacement segments are frozen by
// apply_compiled: later rules may consume untouched text, not earlier output.
// Charge every input scalar the largest applicable literal replacement.
// Scoped regex is not admitted: even a literal replacement may backtrack.
fn admit_review_dictionary(
    text: &str,
    entries: &[crate::text::pron_dict::Entry],
    scope: &crate::text::pron_dict::Scope<'_>,
    limit: usize,
) -> bool {
    const MAX_ROWS: usize = 2048;
    const MAX_FIELD: usize = 512;
    const MAX_WORK: usize = 512 * 1024;
    if text.len() > limit || text.contains(['<', '[']) || entries.len() > MAX_ROWS {
        return false;
    }
    let mut max_replacement = 0usize;
    let mut rows = 0usize;
    for entry in entries.iter().filter(|e| e.applies(scope)) {
        rows += 1;
        if entry.find.len() > MAX_FIELD || entry.say.len() > MAX_FIELD
            || entry.kind == "regex"
        {
            return false;
        }
        max_replacement = max_replacement.max(entry.say.len() + if entry.kind == "phonemes" { 4 } else { 0 });
    }
    // Captured word boundaries are reused input bytes, not new text. Empty
    // regex matches are ignored by the dictionary implementation.
    text.len().checked_add(text.chars().count().saturating_mul(max_replacement))
        .is_some_and(|bound| bound <= limit)
        && rows.saturating_mul(text.len()) <= MAX_WORK
}

fn author_projection_inner(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    text: &str,
    lang: &str,
    entries: &[crate::text::pron_dict::Entry],
    byte_limit: Option<usize>,
) -> Result<Projection, String> {
    if byte_limit.is_some_and(|limit| text.len() > limit) {
        return Err(unsupported());
    }
    let voice = project.voice_of(block);
    let engine = project.engine_of(block);
    let opts = prep_opts(p, project, lang, engine, voice.as_deref(), entries, false);
    if let Some(limit) = byte_limit {
        let language = crate::text::prep::block_lang(text, lang);
        let scope = crate::text::pron_dict::Scope { lang: &language, voice: voice.as_deref(), engine };
        if !admit_review_dictionary(text, entries, &scope, limit) {
            return Err("prosody_preparation_budget".into());
        }
    }
    let prepared = preparation::prepare(text, &opts)?;
    if byte_limit.is_some_and(|limit| {
        prepared.text.len() > limit || prepared.engine_text.len() > limit
            || prepared.steps.iter().any(|step| step.from.len() > limit || step.to.len() > limit)
    }) {
        return Err(unsupported());
    }
    let rules = crate::text::prep::Opts {
        lang,
        engine,
        voice: voice.as_deref(),
        entries,
        normalize: opts.normalize,
        normalize_off: opts.normalize_off,
    };
    Projection::from_prepared(text, &rules, &prepared.text, &prepared.engine_text)
        .map_err(|status| fail(status, Reason::AmbiguousRange))
}

fn preview_impl(
    p: &SpeechPaths,
    (pid, bid): (&str, &str),
    expected_revision: u64,
    mut o: Options,
    review: Option<LineProof>,
    session: Option<std::sync::Arc<PerformanceSample>>,
    reference_review: Option<(Requested, &ReferenceReview)>,
) -> Result<Prepared, String> {
    let (mut project, revision) = storage::load_with_revision(&p.workspace, pid)?;
    refuse_drama_trial(&project)?;
    if revision != expected_revision || bid != o.binding.block_id {
        return Err(stale());
    }
    let guard = guard_key(&project)?;
    // The immutable baseline is the saved block, not the proposed reading or
    // character. Even a newly bootstrapped role can change acting::update_key
    // on a block with an existing line sample. verify() checks both identities.
    let original_key = block_key(p, &project, block(&project, bid)?)?;
    let added = register(&mut project, &o.binding)?;
    overlay(&mut project, &o.binding, o.draft.as_ref())?;
    let original = block(&project, bid)?;
    if o.binding.mode == Mode::Off || o.variant.trim().is_empty() {
        return Err(unsupported());
    }
    let number = next_take_number(original)?;
    let engine = project.engine_of(original).to_string();
    let voice = project
        .voice_of(original)
        .or_else(|| original.own_ref.as_ref().map(|_| "own_ref".into()))
        .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingVoice))?;
    let kind = voice_kind(&engine, &voice);
    let mut lang = o
        .binding
        .language_plan
        .clone()
        .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingProfile))?;
    if crate::speech::acting::language::review_only(&lang) {
        return Err("reading_annotation_only".into());
    }
    crate::speech::acting::language::check_block_override(original, &o.binding, &lang)
        .map_err(|reason| {
            if reason == "ambiguous_language" {
                fail(Status::Inapplicable, Reason::WrongLanguage)
            } else {
                stale()
            }
        })?;
    let mode = reference_review.map(|(mode, _)| mode).or(o.binding.reference_mode).unwrap_or(Requested::Auto);
    let reference_proof = if let Some((_, review)) = reference_review {
        if kind != VoiceKind::Clone || !matches!(engine.as_str(), "qwen3-tts" | "qwen3-tts-ru")
            || original.match_previous || original.own_ref.is_some()
        {
            return Err(unsupported());
        }
        let (language, proof) = source::reference_evidence(p, &voice, mode, &engine, Some(review))?;
        lang.voice_ref_lang = Some(language);
        Some(proof)
    } else {
        None
    };
    let code = lang
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or_else(unsupported)?;
    let reading = o.binding.reading.as_mut().ok_or_else(stale)?;
    if project.reading_text(&reading.original)? != original.text {
        return Err(stale());
    }
    let (entries, replay_dictionary) = if review.is_some() && session.is_none() {
        match replay_dictionary::Pinned::capture(p, pid, &project.dictionary) {
            Ok((entries, pinned)) => (entries, Some(pinned)),
            // A valid fresh preview still follows the normal narration path
            // if its dictionaries can't be pinned within the replay budget.
            Err(_) => (dictionary(p, &project), None),
        }
    } else {
        (dictionary(p, &project), None)
    };
    let projection = project_reading(p, &project, reading, code, &engine, &voice, &entries)?;
    let reading = reading.clone();
    let mut effective = o.binding.clone();
    if session.is_some() {
        effective.sample = None;
    }
    bind(&mut project, &effective, o.previous.is_some())?;
    crate::speech::acting::validate(&project)
        .map_err(|_| fail(Status::Invalid, Reason::IncompatibleRecipe))?;
    let b = block(&project, bid)?;
    let perf = project.performance.as_ref().ok_or_else(stale)?;
    let context = ctx::context(&project, b)
        .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingProfile))?;
    let a = assets(p, pid, &project, b, None)?;
    let models = RenderModels::capture(p, &[&engine]);
    let tag = engine_tag(p, &project, &engine);
    let artifact = artifacts(p, &engine, kind)?;
    let selected = selection(&project, b)?;
    let proposed_key = block_key(p, &project, b)?;
    let (voice_fingerprint, clip) = source::pin(
        p, pid, (&project, b), (&voice, kind), number, source::Reading {
            mode,
            lang: &lang,
            reviewed_proof: reference_proof.as_deref(),
        },
    )?;
    if let Some(proof) = &reference_proof {
        if source::reference_evidence(p, &voice, mode, &engine, reference_review.map(|(_, review)| review))?.1 != *proof {
            return Err(stale());
        }
    }
    let mut params = take_params(&project.render_params_of(b), number);
    params.seed = o.seed.unwrap_or_else(|| {
        if params.seed_mode == "random" {
            seed_for(bid, number) % tts_host::SEED_RANGE
        } else {
            params.seed
        }
    });
    params.seed_mode = "fixed".into();
    params
        .checked()
        .map_err(|_| fail(Status::Invalid, Reason::UnsupportedMode))?;
    let snapshot = JobSnapshot {
        project_id: pid.into(),
        revision,
        block_id: bid.into(),
        reading,
        language_plan: lang.clone(),
        dictionary_hash: key(&entries)?,
        settings_hash: a,
        voice_fingerprint,
        references: clip.iter().map(|x| x.audio.hash.clone()).collect(),
        selected,
        neighbors_hash: key(&project.chapters)?,
        transition: TransitionSnapshot {
            mode: LinkMode::Off,
            source: Source::Library,
            previous: None,
            style_source: None,
            unavailable: None,
        },
        reference_mode: mode,
        map_version: projection.map.version.clone(),
        original_key,
        proposed_key,
    };
    let mut inherited = o.binding.clone();
    // Keep the retained reference in the binding that Accept will write, but
    // it is not a sample for an ordinary style render. In particular, it must
    // not enter the compiled style plan or its voice conditioning.
    if review.is_none() && inherited.sample.as_ref().is_some_and(|r| r.purpose == Purpose::Line) {
        inherited.sample = None;
    }
    if reference_review.is_some() {
        inherited.reference_mode = Some(mode);
        inherited.language_plan = Some(lang.clone());
    }
    inherited.style_rev = context.state.style.clone();
    if context.state.transition.is_some() && o.binding.style_rev.is_none() {
        inherited.intensity = Some(inherited.intensity.unwrap_or(1.) * context.state.fraction);
    }
    let locks = context
        .character
        .locks
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let sample = session.as_deref().or_else(|| {
        inherited.sample
            .as_ref()
            .and_then(|r| perf.samples.iter().flatten().find(|s| s.id == r.id))
    });
    let clip = clip.map(std::sync::Arc::new);
    let c = clip.as_ref();
    let previous = c.and_then(|x| {
        x.previous.as_ref().map(|take| compile::Previous {
            take,
            engine: &engine,
            transcript: x.text.as_deref().unwrap_or_default(),
            eligible: true,
        })
    });
    let source = compile::Sources {
        explicit: o.previous.as_ref(),
        live: b.match_previous && o.previous.is_none(),
        own: c.filter(|x| x.source == Source::OwnRef).map(|x| x.clip()),
        continuation: project.settings.continuation,
        library: c.filter(|x| x.source == Source::Library).map(|x| x.clip()),
        previous,
        character: &context.character.id,
        scene: context.scene.as_deref(),
        mood: context.state.mood.as_deref(),
        fit_conflict: project.settings.timeline
            || crate::text::markup::has_explicit_pause(&projection.pronounced),
    };
    let id = sp::new_id();
    let output = compile::compile(compile::Input {
        id: &id,
        route: if review.is_some() {
            Route::TtsLine
        } else {
            Route::TtsStyle
        },
        engine: &engine,
        version: &o.version,
        base_speed: params.speed,
        kind,
        voice: &voice,
        synthesis: o.evidence,
        instruction_language_checked: o.instruction_language_checked,
        projection: &projection,
        snapshot,
        sources: source,
        style: compile::Style {
            layers: [None, None, None, Some(&inherited), None],
            revisions: perf.styles.as_deref().unwrap_or_default(),
            author_locks: &locks,
            direction: (!b.direction.trim().is_empty()).then(|| b.direction.trim()),
            locked_voice: Some(&voice),
            sample,
            ..Default::default()
        },
    })
    .map_err(failure)?;
    let mut plan = output.plan;
    if let Some(proof) = reference_proof {
        plan.provenance.insert("reference_review".into(), proof);
    }
    if let Some(previous) = &plan.snapshot.transition.previous {
        if previous.audio != c.ok_or_else(stale)?.audio {
            return Err(stale());
        }
    }
    if output.clip.as_ref().map(|x| (x.audio, x.transcript))
        != c.map(|x| (&x.audio, x.text.as_deref()))
    {
        return Err(stale());
    }
    let base_params = params.clone();
    if let Some(speed) = output.speed {
        params.speed = speed;
    }
    if plan.targets.keys().any(|k| k.starts_with("pause:")) {
        plan.provenance.insert("axis:pause".into(), "manual".into());
        plan.losses.push("pause:unmeasured_boundary".into());
    }
    if b.own_ref.is_some() && b.match_previous {
        plan.constraints.push("own_ref_overridden".into());
    }
    ctx::annotate(&context, &mut plan);
    plan.provenance.insert("model".into(), tag.clone());
    plan.provenance.insert("artifacts".into(), artifact.clone());
    plan.provenance
        .insert("seed".into(), params.seed.to_string());
    plan.provenance.insert(
        "params".into(),
        serde_json::to_string(&params).map_err(|_| unsupported())?,
    );
    let actual_segments = lang
        .segments
        .iter()
        .map(|s| {
            (
                s.from,
                s.to,
                &s.speech_lang.effective,
                &s.speech_lang.engine_code,
            )
        })
        .collect::<Vec<_>>();
    let previous = plan
        .snapshot
        .transition
        .previous
        .as_ref()
        .map(|x| (&x.block, x.take, &x.audio));
    let input = |params: &tts_host::Params, text: &str, instruction: &Option<String>| {
        key(&(
            (
                &engine,
                &tag,
                &o.version,
                &artifact,
                &voice,
                &params,
                text,
                instruction,
                code,
                &lang.speech_lang.effective,
                &actual_segments,
            ),
            (
                c.map(|x| (&x.audio, x.text.as_deref().map(digest))),
                plan.reference_policy.as_ref().map(|x| x.effective),
                previous,
                &plan.snapshot.selected.cue_hash,
                "fade-fit-v1",
            ),
        ))
    };
    let input_key = input(&params, &output.text, &output.instruction)?;
    let target_key = key(&(
        &plan.targets,
        &context.state,
        &context.scene,
        &lang.profile,
        &lang.segments,
        &plan.snapshot.selected,
        &plan.snapshot.voice_fingerprint,
        plan.provenance.get("sample_hash"),
        "k7-v1",
    ))?;
    plan.provenance
        .insert("input_key".into(), input_key.clone());
    plan.provenance
        .insert("target_key".into(), target_key.clone());
    let mut frozen = Prepared {
        neutral: None,
        line: None,
        rhythm: None,
        replay_dictionary,
        restored: false,
        restored_source: None,
        consumed: Default::default(),
        receipts: Default::default(),
        lease: None,
        plan: plan.clone(),
        input_key,
        target_key,
        binding: o.binding,
        text: output.text,
        spoken: stx::visible(&projection.engine),
        instruction: output.instruction,
        clip: clip.clone(),
        params,
        models,
        number,
        guard,
        variant: o.variant,
        draft: o.draft,
        added,
    };
    pair::attach(&mut frozen, &projection, base_params, input)?;
    if let Some(proof) = review {
        proof.attach(
            p,
            &project,
            sample.ok_or_else(stale)?,
            projection,
            &mut frozen,
            session.clone(),
        )?;
    }
    let (current, now) = storage::load_with_revision(&p.workspace, pid)?;
    frozen.verify(p, pid, bid, &current, now)?;
    Ok(frozen)
}

impl Prepared {
    pub(in crate::speech) fn take_number(&self)->u32 {self.number}
    pub(in crate::speech) fn is_reattested(&self) -> bool {
        self.restored
    }
    pub(in crate::speech) fn is_private_session(&self) -> bool {
        self.line
            .as_ref()
            .is_some_and(|line| line.session.is_some())
    }
    pub(in crate::speech) fn binding(&self) -> &BlockBinding {
        &self.binding
    }
    /// Revalidate capture, project, bound sources and lease before releasing
    /// bytes already held by this editor. Never returns the project or audio.
    pub(in crate::speech) fn verify_session_audition(
        &self,
        p: &SpeechPaths,
        pid: &str,
        bid: &str,
    ) -> Result<(), String> {
        if !self.is_private_session() || self.lease.is_none() {
            return Err(unsupported());
        }
        let (current, rev) = storage::load_with_revision(&p.workspace, pid)?;
        self.verify(p, pid, bid, &current, rev)?;
        self.live()
    }
    /// The receipt is not a new preview. Verify its existing ticket and local
    /// inputs using the same proof as a render, without staging or running it.
    pub(in crate::speech) fn verify_retained_line_replay(
        &self,
        p: &SpeechPaths,
        pid: &str,
        bid: &str,
        project: &SpeechProject,
        revision: u64,
    ) -> Result<(), String> {
        if self.plan.route != Route::TtsLine
            || self.line.is_none()
            || self.is_private_session()
            || self.is_reattested()
            || self.lease.is_none()
        {
            return Err(stale());
        }
        self.verify_inputs(p, pid, bid, project, revision, true)?;
        self.live()
    }
    fn live(&self) -> Result<(), String> {
        if self
            .lease
            .as_ref()
            .is_some_and(|v| v.load(std::sync::atomic::Ordering::Acquire))
        {
            return Err(crate::jobs::CANCELLED.into());
        }
        crate::jobs::check_cancelled()
    }
    fn verify(
        &self,
        p: &SpeechPaths,
        pid: &str,
        bid: &str,
        project: &SpeechProject,
        revision: u64,
    ) -> Result<SpeechProject, String> {
        self.verify_inputs(p, pid, bid, project, revision, false)
    }

    fn verify_inputs(
        &self,
        p: &SpeechPaths,
        pid: &str,
        bid: &str,
        project: &SpeechProject,
        revision: u64,
        retained_replay: bool,
    ) -> Result<SpeechProject, String> {
        self.live()?;
        // Restored plans or an older browser cannot reach the ordinary Drama
        // render with a trial block's distinct key or transport.
        refuse_drama_trial(project)?;
        let plan = &self.plan;
        let snap = &plan.snapshot;
        if revision != snap.revision
            || pid != snap.project_id
            || bid != snap.block_id
            || guard_key(project)? != self.guard
        {
            return Err(stale());
        }
        // On retry, only exact bounded reads of the same two dictionary
        // files permit using the rules pinned at preparation. The project
        // guard above also binds its effective local/legacy inline entries.
        let rules = if retained_replay {
            Some(
                self.replay_dictionary
                    .as_ref()
                    .ok_or_else(stale)?
                    .verify(p, pid, &|| self.live().is_err())?,
            )
        } else {
            None
        };
        let current_key = |book: &SpeechProject, b: &Block| match rules.as_deref() {
            Some(rules) => Ok(block_key_with(p, book, b, rules)),
            None => block_key(p, book, b),
        };
        if snap.original_key != current_key(project, block(project, bid)?)?
            || (rules.is_none() && snap.dictionary_hash != key(&dictionary(p, project))?)
        {
            return Err(stale());
        }
        let mut proposed = project.clone();
        register(&mut proposed, &self.binding)?;
        overlay(&mut proposed, &self.binding, self.draft.as_ref())?;
        let mut effective = self.binding.clone();
        if self.is_private_session() {
            effective.sample = None;
        }
        bind(
            &mut proposed,
            &effective,
            snap.transition.mode == LinkMode::Explicit,
        )?;
        let b = block(&proposed, bid)?;
        let line_proof = self.line.as_ref();
        let sample_checked_by_line_proof = match (retained_replay, line_proof, plan.sample.as_ref())
        {
            // Line's proof below reads and verifies this exact retained WAV.
            // Asset checks still validate its metadata and all selected takes.
            (true, Some(_), Some(sample)) => Some(sample.id.as_str()),
            (true, _, _) => return Err(stale()),
            (false, _, _) => None,
        };
        if snap.proposed_key != current_key(&proposed, b)?
            || assets(p, pid, &proposed, b, sample_checked_by_line_proof)? != snap.settings_hash
            || selection(&proposed, b)? != snap.selected
        {
            return Err(stale());
        }
        let library_ids = if retained_replay
            && plan.voice_kind == VoiceKind::Clone
            && snap.transition.source == Source::Library
            && self
                .clip
                .as_ref()
                .is_some_and(|clip| clip.source == Source::Library)
        {
            Some(source::library_identities(p, &plan.voice_id)?)
        } else {
            None
        };
        let fingerprint = if let Some((fingerprint, _)) = &library_ids {
            fingerprint.clone()
        } else {
            source::fingerprint(
                p,
                pid,
                b,
                &plan.voice_id,
                snap.transition.source,
                plan.voice_kind,
            )?
        };
        if fingerprint != snap.voice_fingerprint
            || plan.provenance.get("artifacts")
                != Some(&artifacts(p, &plan.engine, plan.voice_kind)?)
            || plan.provenance.get("model") != Some(&engine_tag(p, &proposed, &plan.engine))
        {
            return Err(stale());
        }
        if let Some(proof) = plan.provenance.get("reference_review") {
            if source::reference_evidence(p, &plan.voice_id, snap.reference_mode, &plan.engine, None)
                .ok().is_none_or(|(lang, current)| current != *proof || Some(lang) != snap.language_plan.voice_ref_lang)
            {
                return Err(stale());
            }
        }
        if let Some(c) = &self.clip {
            c.verify()?;
            let origin = if let Some((_, origin)) = &library_ids {
                origin.clone()
            } else {
                source::origin(p, pid, &proposed, b, &plan.voice_id, c.source, rules.as_deref())?
            };
            if origin != c.source_hash {
                return Err(stale());
            }
            if let Some(link) = &c.matching {
                if !alignment::current(p, pid, &proposed, b, &link.info)? {
                    return Err(stale());
                }
            }
        }
        if let Some(line) = line_proof {
            line.recheck(p, plan, &proposed)?;
        }
        target_rhythm::recheck(p, self, project)?;
        if let Some(s) = &self.restored_source {
            if s.source != snap.transition.source
                || source::origin(p, pid, &proposed, b, &plan.voice_id, s.source, rules.as_deref())?
                    != s.hash
            {
                return Err(stale());
            }
            if let Some(info) = &s.alignment {
                if !alignment::current(p, pid, &proposed, b, info)? {
                    return Err(stale());
                }
            }
        }
        Ok(proposed)
    }
}

/// One ticket = one fixed-seed call per distinct arm. A12 owns aggregate budget and
/// idempotency across variants, including concurrent/replayed requests.
pub(in crate::speech) fn candidate(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    d: &Prepared,
    request: &Candidate,
    accepted_losses: &[String],
) -> Result<Value, String> {
    if d.is_private_session() {
        return Err(unsupported());
    }
    if d.line.is_some() || d.rhythm.is_some() {
        let lang = d
            .plan
            .snapshot
            .language_plan
            .speech_lang
            .engine_code
            .as_deref()
            .ok_or_else(unsupported)?;
        crate::app::recognition::choice_of(&p.repo_root, &p.models_root, lang, "performance", "")
            .map_err(|_| fail(Status::Inapplicable, Reason::MissingModel))?;
    }
    execute(
        p,
        (pid, bid),
        d,
        request,
        accepted_losses,
        |req| render::native(p, d, req),
        |project, _, t, path, reviewed| {
            render::check(
                p,
                d,
                project,
                t,
                path,
                d.line.is_some() || d.rhythm.is_some() || request.check.unwrap_or(false),
                reviewed,
            )
        },
    )
}

/// Memory-only output: authority lives in the owner registry, not these bytes.
pub(in crate::speech) struct SessionAudition {
    pub bytes: Vec<u8>,
    pub duration: f64,
}
const SESSION_MAX_SECONDS: usize = 90;
const SESSION_MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(in crate::speech) fn session_candidate(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    d: &Prepared,
    request: &Candidate,
    accepted_losses: &[String],
) -> Result<SessionAudition, String> {
    if !d.is_private_session() || d.lease.is_none() {
        return Err(unsupported());
    }
    let lang = d
        .plan
        .snapshot
        .language_plan
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or_else(unsupported)?;
    crate::app::recognition::choice_of(&p.repo_root, &p.models_root, lang, "performance", "")
        .map_err(|_| fail(Status::Inapplicable, Reason::MissingModel))?;
    execute_session(
        p,
        (pid, bid),
        d,
        request,
        accepted_losses,
        |req| render::native(p, d, req),
        |project, _, t, path, reviewed| render::check(p, d, project, t, path, true, reviewed),
    )
}

fn execute_session(
    p: &SpeechPaths,
    (pid, bid): (&str, &str),
    d: &Prepared,
    request: &Candidate,
    accepted_losses: &[String],
    mut run: impl FnMut(&tts_host::Request) -> Result<tts_host::Synth, String>,
    mut check: impl FnMut(
        &SpeechProject,
        &Block,
        &Take,
        &Path,
        Option<&line::CheckedPause<'_>>,
    ) -> Result<crate::audio::qc::Check, String>,
) -> Result<SessionAudition, String> {
    use std::io::Read;
    if !d.is_private_session() || d.lease.is_none() || d.neutral.is_some() {
        return Err(unsupported());
    }
    admission(d, request, accepted_losses)?;
    let (current, rev) = storage::load_with_revision(&p.workspace, pid)?;
    let project = d.verify(p, pid, bid, &current, rev)?;
    if d.consumed.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return Err(stale());
    }
    // Outside the project tree. Only generated sound is staged; the private
    // demonstration is never opened by the host or copied into scratch.
    let work = tempfile::Builder::new()
        .prefix("acting-session-")
        .tempdir()
        .map_err(|_| "acting_store_failed")?;
    let b = block(&project, bid)?;
    let (take, _, path, line_evidence) = render_arm(
        p,
        (pid, bid),
        (d, d),
        (&project, b),
        work.path(),
        &mut run,
        &mut check,
    )?;
    let qc = take.qc.as_ref();
    let qc_ok = qc.is_some_and(|q| q.ok());
    let text_checked = qc.is_some_and(|q| q.text_checked);
    if take.fit_over || !take.flawed.is_empty() || !qc_ok || !text_checked {
        // Only bounded categories: no reading, transcript, filename or reference IDs.
        tracing::warn!(
            stage = "private_audition_eligibility",
            fit_over = take.fit_over,
            render_flawed = !take.flawed.is_empty(),
            qc_ok,
            text_checked,
            "acting candidate rejected"
        );
        return Err(fail(Status::Inapplicable, Reason::FailedQc));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "acting_store_failed")?
        .take(SESSION_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "acting_store_failed")?;
    if bytes.len() as u64 > SESSION_MAX_BYTES
        || !bytes.starts_with(b"fLaC")
        || !take.duration.is_finite()
        || take.duration <= 0.
        || take.duration > SESSION_MAX_SECONDS as f64
    {
        return Err(unsupported());
    }
    if let Some(hash) = line_evidence.and_then(|receipt| receipt.verified_output) {
        use sha2::{Digest, Sha256};
        let actual: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        if actual != hash {
            return Err(stale());
        }
    }
    // Both authorization and physical evidence must still be live after readback.
    d.verify_session_audition(p, pid, bid)?;
    Ok(SessionAudition {
        bytes,
        duration: take.duration,
    })
}

fn admission(d: &Prepared, request: &Candidate, accepted_losses: &[String]) -> Result<(), String> {
    request
        .check(&d.plan)
        .map_err(|s| fail(s, Reason::IncompatibleRecipe))?;
    let c = &request.performance;
    if c.budget != (if d.variant == "pair" { 2 } else { 1 })
        || c.variant != d.variant
        || request.rate.is_some()
        || c.seed
            .as_ref()
            .is_some_and(|s| s != &d.params.seed.to_string())
        || d.plan.losses != accepted_losses
    {
        return Err(unsupported());
    }
    Ok(())
}

fn write_acting_flac(d: &Prepared, samples: &[f32], dst: &Path) -> Result<(), String> {
    d.live()?;
    let dir = dst.parent().ok_or_else(unsupported)?;
    let input = tempfile::tempdir_in(dir).map_err(|e| e.to_string())?;
    let wav = input.path().join("generated.wav");
    crate::audio::wavio::write_mono_f32(&wav, samples, SR)?;
    crate::audio::media::encode_acting_flac_bounded(
        &wav,
        dst,
        std::time::Duration::from_secs(30),
        || d.live(),
    )
}

struct TimingReceipt {
    json: String,
    verified_output: Option<String>,
}

fn render_arm(
    p: &SpeechPaths,
    (pid, bid): (&str, &str),
    (d, arm): (&Prepared, &Prepared),
    (project, b): (&SpeechProject, &Block),
    work: &Path,
    run: impl FnMut(&tts_host::Request) -> Result<tts_host::Synth, String>,
    mut check: impl FnMut(
        &SpeechProject,
        &Block,
        &Take,
        &Path,
        Option<&line::CheckedPause<'_>>,
    ) -> Result<crate::audio::qc::Check, String>,
) -> Result<(Take, Fit, PathBuf, Option<TimingReceipt>), String> {
    d.live()?;
    let (mut take, mut samples, mut fit) = render::synth(arm, project, b, run)?;
    if d.is_private_session() && samples.len() > SESSION_MAX_SECONDS * SR as usize {
        return Err(unsupported());
    }
    let tmp = work.join(format!("candidate-{}.flac", arm.number));
    write_acting_flac(d, &samples, &tmp).map_err(|e| render::stage(e, "acting_store_failed"))?;
    take.bytes = std::fs::metadata(&tmp).map_err(|e| e.to_string())?.len();
    let (now, rev) = storage::load_with_revision(&p.workspace, pid)?;
    d.verify(p, pid, bid, &now, rev)?;
    let dry_digest=arm.rhythm.as_ref().map(|_|source::hash(&tmp)).transpose()?;
    let line_input_hash = arm.line.as_ref().filter(|l| l.has_pauses()).map(|_| source::hash(&tmp)).transpose()?;
    let mut checked = check(project, b, &take, &tmp, None).inspect_err(|_| {
        if arm.line.is_some() {
            tracing::warn!(stage = "line_dry_check", "acting candidate rejected");
        }
    })?;
    let mut timing = None;
    if let Some(goal) = &arm.rhythm {
        if arm.line.is_some() || !std::ptr::eq(arm,d) || take.fit_stretch != 1.
            || take.fit_over || take.alignment.is_some() || take.fit_lead != 0.
            || !take.flawed.is_empty() { return Err(unsupported()); }
        let (dry_pcm,dry_sr)=crate::speech::acting::raw_take::staged_mono_flac(&tmp,&take,dry_digest.as_deref().ok_or_else(stale)?,&|| d.live().is_err())?;
        if dry_sr!=SR || dry_pcm.len()!=samples.len() || dry_digest!=Some(source::hash(&tmp)?) { return Err(stale()); }
        let edit=goal.extend(&mut samples,&checked)?;
        let (now,rev)=storage::load_with_revision(&p.workspace,pid)?;
        d.verify(p,pid,bid,&now,rev)?;
        let path=work.join("checked-target-rhythm.flac");
        write_acting_flac(d,&samples,&path).map_err(|e|render::stage(e,"acting_store_failed"))?;
        let duration=samples.len() as f64/f64::from(SR);
        let added=duration-take.duration;
        take.duration=duration;
        take.inserted_silence=Some(added);
        take.inserted_silence_inner=Some(added);
        fit.after_ms=(1000.*duration).round() as u32;
        take.bytes=std::fs::metadata(&path).map_err(|e|e.to_string())?.len();
        let hash=source::hash(&path)?;
        // No line-edit exemption: a suspect elsewhere or excessive pause still rejects the take.
        checked=check(project,b,&take,&path,None)?;
        let (decoded,sr)=crate::speech::acting::raw_take::staged_mono_flac(&path,&take,&hash,&|| d.live().is_err())?;
        if sr!=SR || decoded.len()!=samples.len() || source::hash(&path)?!=hash { return Err(stale()); }
        edit.verify_untouched_speech(&dry_pcm,&decoded)?;
        timing=Some(TimingReceipt{json:goal.verify_final(&decoded,&checked,&edit)?,verified_output:Some(hash)});
        let (now,rev)=storage::load_with_revision(&p.workspace,pid)?;
        d.verify(p,pid,bid,&now,rev)?;
        let kept=crate::audio::trim::tidy_keeping_pauses(&decoded,SR).samples.len() as f64/f64::from(SR);
        take.tidy=Some(kept);
        take.tidy_pauses=Some(kept);
        take.qc=marked(Some(checked),&take.flawed);
        return Ok((take,fit,path,timing));
    }
    if let Some(line) = &arm.line {
        let original = samples.len();
        // Read the actual staged bytes for both recognition and acoustic verification.
        // Marking just a focus is currently listen-only; the line render has at least one verified pause.
        let mut evidence = line_input_hash.as_ref().map(|hash| {
            line::staged_pause_evidence(&tmp, &take, samples.len(), hash, &|| d.live().is_err())
        }).transpose()?;
        let mut published_hash = line_input_hash;
        let mut measurements = line.render(&mut samples, &checked, evidence.as_ref()).inspect_err(|_| {
            tracing::warn!(
                stage = "line_pause_edit",
                text_checked = checked.text_checked,
                text_passed = checked.passed,
                acoustic_rejected = !checked.issues.is_empty(),
                voice_rejected = checked.similar == Some(false),
                "acting candidate rejected"
            );
        })?;
        if samples.len() != original {
            let (now, rev) = storage::load_with_revision(&p.workspace, pid)?;
            d.verify(p, pid, bid, &now, rev)?;
            let final_wav = work.join("checked-line.flac");
            write_acting_flac(d, &samples, &final_wav)
                .map_err(|e| render::stage(e, "acting_store_failed"))?;
            take.duration = samples.len() as f64 / f64::from(SR);
            let added = (samples.len() - original) as f64 / f64::from(SR);
            take.inserted_silence = Some(added);
            take.inserted_silence_inner = Some(added);
            fit.after_ms = (take.duration * 1000.).round() as u32;
            take.bytes = std::fs::metadata(&final_wav)
                .map_err(|e| e.to_string())?
                .len();
            // A dry/neutral pass, generic recheck or historical take never
            // receives pause authority. Revalidate the sealed source after
            // encoding and again after final recognition, before publication.
            if !std::ptr::eq(arm, d) {
                return Err(stale());
            }
            let (now, rev) = storage::load_with_revision(&p.workspace, pid)?;
            d.verify(p, pid, bid, &now, rev)?;
            let hash=source::hash(&final_wav)?;
            evidence=Some(line::staged_pause_evidence(&final_wav,&take,samples.len(),&hash,&|| d.live().is_err())?);
            let reviewed = line.checked_pause(&take,&final_wav,&measurements,&checked,evidence.as_ref().ok_or_else(stale)?,&hash)?;
            checked = check(project, b, &take, &final_wav, Some(&reviewed)).inspect_err(|_| {
                tracing::warn!(stage = "line_edited_check", "acting candidate rejected");
            })?;
            reviewed.verify_output(&take, &final_wav)?;
            published_hash=Some(hash);
            let (now, rev) = storage::load_with_revision(&p.workspace, pid)?;
            d.verify(p, pid, bid, &now, rev)?;
            std::fs::remove_file(&tmp)
                .map_err(|e| render::stage(e.to_string(), "acting_store_failed"))?;
            std::fs::rename(&final_wav, &tmp)
                .map_err(|e| render::stage(e.to_string(), "acting_store_failed"))?;
        }
        let kept = crate::audio::trim::tidy_keeping_pauses(&samples, SR)
            .samples
            .len() as f64
            / f64::from(SR);
        take.tidy = Some(kept);
        take.tidy_pauses = Some(kept);
        let hash=published_hash.ok_or_else(stale)?;
        if source::hash(&tmp)?!=hash{return Err(stale());}
        line.final_check(take.duration, &checked, &mut measurements, evidence.as_ref())
            .inspect_err(|_| {
                tracing::warn!(stage = "line_pause_verification", "acting candidate rejected");
            })?;
        // Private comparison used the unchanged ASR punctuation. Public/exported
        // take timing remains lexical: never make a comma a third spoken word.
        line::stored_line_timings(&mut checked.timed);
        timing = Some(TimingReceipt { json: serde_json::to_string(&measurements).map_err(|_| unsupported())?, verified_output: Some(hash) });
    }

    take.qc = marked(Some(checked), &take.flawed);
    Ok((take, fit, tmp, timing))
}

fn execute(
    p: &SpeechPaths,
    (pid, bid): (&str, &str),
    d: &Prepared,
    request: &Candidate,
    accepted_losses: &[String],
    mut run: impl FnMut(&tts_host::Request) -> Result<tts_host::Synth, String>,
    mut check: impl FnMut(
        &SpeechProject,
        &Block,
        &Take,
        &Path,
        Option<&line::CheckedPause<'_>>,
    ) -> Result<crate::audio::qc::Check, String>,
) -> Result<Value, String> {
    if d.is_private_session() {
        return Err(unsupported());
    }
    admission(d, request, accepted_losses)?;
    let (current, revision) = storage::load_with_revision(&p.workspace, pid)?;
    let project = d.verify(p, pid, bid, &current, revision)?;
    let b = block(&project, bid)?;

    // A ticket grants exactly one render group. The host receives fixed
    // seeds, so its internal guard gets one try per arm. No silent retries.
    if d.consumed.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return Err(stale());
    }
    let work = tempfile::tempdir_in(p.workspace.join(pid)).map_err(|e| e.to_string())?;
    let mut staged = Vec::new();
    for arm in std::iter::once(d).chain(d.neutral.as_deref()) {
        let (take, fit, tmp, timing) = render_arm(
            p,
            (pid, bid),
            (d, arm),
            (&project, b),
            work.path(),
            &mut run,
            &mut check,
        )?;
        let output = if let Some(hash) = timing.as_ref().and_then(|receipt| receipt.verified_output.as_ref()) {
            if source::hash(&tmp)?!=*hash{return Err(stale());}
            hash.clone()
        } else {source::hash(&tmp)?};
        let qc = match &take.qc {
            Some(q) if !q.ok() || take.fit_over || !take.flawed.is_empty() => Qc::Failed,
            Some(q) if q.text_checked => Qc::Passed,
            _ => Qc::Unavailable,
        };
        let mut plan = arm.plan.clone();
        if plan.engine=="supertonic" {
            // The ongoing QC pass must use the speed actually sent on this
            // generation, not a new block setting or a ratio applied twice.
            plan.provenance.insert("rendered_native_speed".into(),arm.params.speed.to_string());
        }
        let timing_key = if arm.rhythm.is_some() { "style_quiet_result" } else { "line_timing" };
        if let Some(timing) = timing {
            if timing.verified_output.as_ref().is_some_and(|checked|checked!=&output) {return Err(stale());}
            plan.provenance.insert(timing_key.into(), timing.json);
            if arm.rhythm.is_some() {
                plan.provenance.insert("axis:pause".into(),"timing".into());
                plan.losses.retain(|s|s!="pause:unmeasured_boundary");
            }
            if arm.line.is_some() {
                plan.provenance.insert("line_pause_measurement".into(), "native_flac_neighbor_core_v2".into());
            }
        }
        plan.provenance
            .insert("output_sha256".into(), output.clone());
        plan.provenance.insert("take".into(), key(&take)?);
        let matched_rate = take.alignment.as_ref().map(|a| a.rate);
        let render_key = key(&(
            &arm.input_key,
            take.seed,
            take.temperature,
            matched_rate,
            take.fit_stretch,
            take.fit_lead,
            take.fit_over,
            take.native_speed,
        ))?;
        let render_key = if let Some(timing) = plan.provenance.get(timing_key) {
            key(&(&render_key, timing))?
        } else {
            render_key
        };
        let meta = TakePerformance {
            block_id: bid.into(),
            take: take.n,
            plan_id: plan.id.clone(),
            recipe_hash: key(&(&render_key, &output))?,
            seed: Some(take.seed.to_string()),
            render_key: render_key.clone(),
            target_key: arm.target_key.clone(),
            alignment_id: take.alignment.as_ref().map(|x| x.fingerprint.clone()),
            evaluator_version: "k7-v1".into(),
            before: BTreeMap::new(),
            after: BTreeMap::new(),
            fit: Some(fit),
            reasons: plan.losses.clone(),
            qc,
            reproducible: true,
        };

        let (now, rev) = storage::load_with_revision(&p.workspace, pid)?;
        d.verify(p, pid, bid, &now, rev)?;
        staged.push((plan, meta, take, tmp, output));
    }
    let (plan, meta, take, _, _) = &staged[0];
    let mut response = json!({"plan_id":plan.id,"candidate_take":take.n,"reference_take":b.approved_take.or(b.active),"approved_take":b.approved_take,
        "first":b.approved_take.or(b.active).is_none(),"revision":revision+1,"render_key":meta.render_key,"target_key":meta.target_key,"matched_rate":take.alignment.as_ref().map(|a|a.rate),"qc":meta.qc});
    if let Some(result)=plan.provenance.get("style_quiet_result") {
        response["style_quiet_result"]=serde_json::from_str(result).map_err(|_|stale())?;
    }
    if d.variant == "pair" {
        response["renders"] = json!(staged.len());
        response["style_pair_mode"] = json!(plan.provenance["style_pair_mode"]);
        let (neutral, _, take, _, _) = staged.last().ok_or_else(stale)?;
        response["neutral_plan_id"] = json!(neutral.id);
        response["neutral_take"] = json!(take.n);
    }
    let mut moved = Vec::new();
    let result = commit(d, p, pid, revision, |fresh| {
        d.verify(p, pid, bid, fresh, crate::app::revision(pid))?;
        if next_take_number(block(fresh, bid)?)? != d.number {
            return Err(stale());
        }
        register(fresh, &d.binding)?;
        std::fs::create_dir_all(takes_dir(p, pid)).map_err(|e| e.to_string())?;
        let mut receipts = Vec::new();
        let mut outputs = Vec::new();
        for (plan, meta, take, tmp, output) in staged {
            if source::hash(&tmp)? != output {
                return Err(stale());
            }
            let native_line=plan.provenance.contains_key("line_pause_measurement");
            receipts.push(key(&(&plan, &meta, &take))?);
            outputs.push(attestation::measured_output(&plan,&meta,&take)?);
            let destination = takes_dir(p, pid).join(&take.file);
            let per = section(fresh);
            per.plans.get_or_insert_with(Vec::new).push(plan);
            per.takes.get_or_insert_with(Vec::new).push(meta);
            fresh.block_mut(bid).ok_or_else(stale)?.takes.push(take);
            d.live()?;
            if moved.is_empty() {
                if let Some(job) = crate::jobs::current() {
                    job.begin_commit()?
                }
            }
            crate::platform::fs::move_new(&tmp, &destination).map_err(|e| e.to_string())?;
            moved.push(destination);
            // The rollback list now owns this newly linked file; compare with the
            // measured digest, not with a fresh authority from the staging path.
            if (native_line || d.rhythm.is_some()) && source::hash(moved.last().ok_or_else(stale)?)?!=output {return Err(stale());}
        }
        // Same rollback list as the kept audio; commit failure leaves no witness.
        if d.plan.route == Route::TtsStyle {
            moved.push(attestation::store(p, d, &receipts,&outputs)?);
        }
        Ok(receipts)
    });
    match result {
        Ok(receipts) => {
            d.receipts.set(receipts).map_err(|_| stale())?;
            Ok(response)
        }
        Err(error) => {
            let mut msg = error;
            for path in moved {
                if let Err(e) = std::fs::remove_file(path) {
                    msg.push_str(&format!("; rollback: {e}"))
                }
            }
            Err(render::stage(msg, "acting_store_failed"))
        }
    }
}

fn snapshot<'a>(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    d: &Prepared,
    project: &'a SpeechProject,
) -> Result<(SpeechProject, &'a Take), String> {
    let b = block(project, bid)?;
    let take = b
        .takes
        .iter()
        .find(|t| t.n == d.number && t.source == "acting_candidate")
        .ok_or_else(stale)?;
    let receipts = d.receipts.get().ok_or_else(stale)?;
    let mut prior = project.clone();
    if let Some(id) = &d.added {
        prior.reading_revisions.remove(id);
    }
    let per = project.performance.as_ref().ok_or_else(stale)?;
    for (i, arm) in std::iter::once(d).chain(d.neutral.as_deref()).enumerate() {
        let t = b
            .takes
            .iter()
            .find(|t| t.n == arm.number && t.source == "acting_candidate")
            .ok_or_else(stale)?;
        let plan = ctx::frozen(project, bid, t.n).ok_or_else(stale)?;
        let meta = per
            .takes
            .iter()
            .flatten()
            .find(|m| m.block_id == bid && m.take == t.n)
            .ok_or_else(stale)?;
        let path = crate::speech::review_montage::take_path(p, pid, t)?;
        if plan.id != arm.plan.id
            || plan.provenance.get("output_sha256") != Some(&source::hash(&path)?)
            || receipts.get(i) != Some(&key(&(plan, meta, t))?)
        {
            return Err(stale());
        }
        prior
            .block_mut(bid)
            .ok_or_else(stale)?
            .takes
            .retain(|t| t.n != arm.number);
        let per = prior.performance.as_mut().ok_or_else(stale)?;
        per.plans
            .as_mut()
            .ok_or_else(stale)?
            .retain(|x| x.id != arm.plan.id);
        per.takes
            .as_mut()
            .ok_or_else(stale)?
            .retain(|x| x.plan_id != arm.plan.id);
    }

    Ok((prior, take))
}

fn eligible(take: &Take) -> bool {
    !take.fit_over
        && take.cut.is_none()
        && take.flawed.is_empty()
        && take
            .qc
            .as_ref()
            .is_some_and(|q| q.ok() && (take.alignment.is_none() || q.text_checked))
}

/// verify_pair must recheck the K7 fingerprint, comparison token, mode and
/// cached comparison under this same writer. It is never used for a first take.
pub(in crate::speech) fn accept(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    d: &Prepared,
    request: &Accept,
    verify_pair: impl FnOnce(&SpeechProject, &Block, &Take, &Accept) -> Result<(), String>,
) -> Result<Value, String> {
    if d.is_private_session() {
        return Err(unsupported());
    }
    commit(d, p, pid, request.expected_revision, |project| {
        let rev = crate::app::revision(pid);
        if rev != request.expected_revision
            || rev != d.plan.snapshot.revision + 1
            || request.candidate_take != d.number
            || request.plan_id != d.plan.id
        {
            return Err(stale());
        }
        let b = block(project, bid)?;
        let take = b
            .takes
            .iter()
            .find(|t| t.n == d.number && t.source == "acting_candidate")
            .ok_or_else(stale)?;
        let saved = ctx::frozen(project, bid, take.n).ok_or_else(stale)?;
        let (prior, _) = snapshot(p, pid, bid, d, project)?;
        let proposed = d.verify(p, pid, bid, &prior, rev - 1)?;
        let first = b.active.is_none() && b.approved_take.is_none();
        let safe = eligible(take) && (d.line.is_none() || take.qc.as_ref().is_some_and(|q| q.text_checked));
        if !safe {
            return Err(fail(Status::Inapplicable, Reason::FailedQc));
        }
        if d.restored && first {
            return Err(fail(Status::Inapplicable, Reason::ProtectedBlock));
        }
        let mut rebased = d.plan.clone();
        rebased.snapshot.revision = rev;
        request
            .check(&rebased, &rebased.snapshot, true)
            .map_err(|s| fail(s, Reason::ProtectedBlock))?;
        if first {
            if b.pinned.is_some()
                || b.review == "approved"
                || request.mode.is_some()
                || b.takes
                    .iter()
                    .any(|t| t.n != d.number && t.source != "acting_candidate")
            {
                return Err(fail(Status::Stale, Reason::ProtectedBlock));
            }
        } else {
            verify_pair(project, b, take, request)?;
        }
        let applied = block(&proposed, bid)?;
        let current = block_key(p, &proposed, applied)?;
        if current != saved.snapshot.proposed_key {
            return Err(stale());
        }
        crate::jobs::check_cancelled()?;
        overlay(project, &d.binding, d.draft.as_ref())?;
        bind(project, &d.binding, applied.match_previous)?;
        let live = project.block_mut(bid).ok_or_else(stale)?;
        let chosen = live
            .takes
            .iter_mut()
            .find(|t| t.n == d.number)
            .ok_or_else(stale)?;
        chosen.key = current;
        chosen.source = "acting".into();
        live.active = Some(d.number);
        live.error = None;
        if !first {
            live.approved_take = Some(d.number);
            live.approved_take_inferred = false;
            live.review = "approved".into();
            live.pinned = live.pinned.map(|_| d.number);
        }
        d.live()?;
        if let Some(job) = crate::jobs::current() {
            job.begin_commit()?
        }
        Ok(
            json!({"active":d.number,"approved_take":live.approved_take,"revision":rev+1,"review":live.review,"pinned":live.pinned,"match_previous":live.match_previous}),
        )
    })
}

fn guard_key(project: &SpeechProject) -> Result<String, String> {
    let mut project = project.clone();
    if let Some(p) = &mut project.performance {
        if p.plans.as_ref().is_some_and(Vec::is_empty) {
            p.plans = None
        }
        if p.takes.as_ref().is_some_and(Vec::is_empty) {
            p.takes = None
        }
    }
    if omit_performance(&project.performance) {
        project.performance = None
    }
    key(&project)
}

fn refuse_drama_trial(project: &SpeechProject) -> Result<(), String> {
    // Include the control mode: a trial has its own reference/seed identity
    // even when its text happens to use the ordinary Drama phoneme handling.
    if project.settings.drama_ipa_trial.is_some() { Err(unsupported()) } else { Ok(()) }
}

#[cfg(test)]
mod author_review_budget_tests {
    use super::*;
    #[test]
    fn legitimate_large_literal_refuses_diagnostic_without_expanding_narration() {
        let entry = crate::text::pron_dict::Entry {
            id: "review-budget-fixture".into(), kind: "word".into(), find: "Слово".into(), say: "а".repeat(100), ..Default::default()
        };
        let scope = crate::text::pron_dict::Scope { lang:"ru", voice:None, engine:"qwen3-tts" };
        let text = "Слово ".repeat(220);
        assert!(crate::text::pron_dict::validate(std::slice::from_ref(&entry)).is_ok());
        assert!(!admit_review_dictionary(&text, std::slice::from_ref(&entry), &scope, 16*1024));
        assert!(admit_review_dictionary("Слово.", std::slice::from_ref(&entry), &scope, 16*1024));
        let rendered = crate::text::pron_dict::apply("Слово.", &[entry], &scope, false);
        assert!(rendered.text.starts_with(&"а".repeat(100)));
    }
    #[test]
    fn bounded_snapshot_derives_the_ordinary_key_and_not_a_previous_dictionary_key() {
        let dir = tempfile::tempdir().unwrap();
        let p = SpeechPaths { workspace: dir.path().join("ws"), voices_dir: dir.path().join("voices"),
            repo_root: dir.path().to_owned(), models_root: dir.path().join("models") };
        let mut project = crate::speech::project::from_text("Test", "Привет.", "А");
        project.settings.lang = "ru".into();
        project.settings.auto_stress = false;
        project.settings.engine = "qwen3-tts".into();
        let block = project.blocks().next().unwrap();
        let snapshot = || author_projection_bounded(&p,&project,block,&block.text,"ru",16*1024);
        let (_, previous) = snapshot().unwrap();
        assert_eq!(previous, block_key(&p,&project,block).unwrap());
        let literal = pron_dict::Entry { id:"one".into(), find:"Привет".into(), say:"Здравствуй".into(), ..Default::default() };
        pron_dict::save_global(&p.repo_root, &[literal.clone()]).unwrap();
        let (projection, next) = snapshot().unwrap();
        assert_eq!(next, block_key(&p,&project,block).unwrap());
        assert_ne!(next,previous);
        assert_eq!(projection.engine,"Здравствуй.");
        let regex = pron_dict::Entry { kind:"regex".into(), ..literal };
        pron_dict::save_global(&p.repo_root, &[regex]).unwrap();
        assert_eq!(snapshot().unwrap_err(),"prosody_preparation_budget");
    }

}
