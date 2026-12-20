//! Private, revision-bound evidence about an adopted recording. Never used to prepare speech.
use super::*;
use std::collections::BTreeMap;

pub(crate) type Layer = BTreeMap<String, BTreeMap<u32, Record>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    start: usize,
    end: usize,
    literal: String,
    requested_pinyin: String,
    lexical_hint: Option<String>,
    original_take: u32,
    file: String,
    source_digest: String,
    audio_digest: String,
    /// No inferred answer: the explicit listener observation belongs to these exact audio bytes.
    heard: Option<Hearing>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Hearing {
    Uncertain,
    Clear,
    Reading { pinyin: String },
}

impl Record {
    pub(super) fn new(
        selection: &mandarin::Selection,
        plan: &Plan,
        sound: &Sound,
        file: &str,
    ) -> Self {
        let hint = selection.hint(&plan.source);
        Self {
            start: selection.start,
            end: selection.end,
            literal: selection.literal.clone(),
            requested_pinyin: selection.pinyin.clone(),
            lexical_hint: hint.map(str::to_string),
            original_take: plan.snapshot.take,
            file: file.to_owned(),
            source_digest: blake3::hash(plan.source.as_bytes()).to_hex().to_string(),
            audio_digest: blake3::hash(&sound.flac).to_hex().to_string(),
            heard: None,
        }
    }
    fn matches(&self, take: &Take) -> bool {
        take.source == "pinyin_audition"
            && take.file == self.file
            && self.source_digest == blake3::hash(take.text.as_bytes()).to_hex().as_str()
    }
    fn view(&self, take: &Take) -> Value {
        let (assessment, heard) = match &self.heard {
            None | Some(Hearing::Clear) => ("not_listened", None),
            Some(Hearing::Uncertain) => ("listener_uncertain", None),
            Some(Hearing::Reading { pinyin }) => ("listener_reported", Some(pinyin.as_str())),
        };
        json!({"start":self.start,"end":self.end,"literal":self.literal,"requested_pinyin":self.requested_pinyin,
            "lexical_hint":self.lexical_hint,"source":take.text,"original_take":self.original_take,"take":take.n,
            "heard_pinyin":heard,"heard_tone":heard.and_then(|s|s.chars().last()?.to_digit(10)),"assessment":assessment})
    }
}

pub(crate) fn retain_existing(project: &mut SpeechProject) {
    let mut layer = std::mem::take(&mut project.pinyin_receipts);
    let mut keep = Layer::new();
    for block in project.blocks() {
        if let Some(mut records) = layer.remove(&block.id) {
            records.retain(|n, r| block.takes.iter().any(|t| t.n == *n && r.matches(t)));
            if !records.is_empty() {
                keep.insert(block.id.clone(), records);
            }
        }
    }
    project.pinyin_receipts = keep;
}

// An owner may open/assess a historical take selected in the editor. Never trust the caller's
// claim about its source, pronunciation or audio; read and fingerprint the actual stored clip.
fn checked<'a>(
    p: &SpeechPaths,
    scope: &Scope,
    project: &'a SpeechProject,
    snapshot: Snapshot,
) -> Result<Option<(&'a Record, &'a Take)>> {
    let block = project
        .blocks()
        .find(|b| b.id == scope.bid && !b.hidden && b.active == Some(snapshot.take))
        .ok_or_else(Error::stale)?;
    let take = block
        .takes
        .iter()
        .find(|t| t.n == snapshot.take)
        .ok_or_else(Error::stale)?;
    if take.source != "pinyin_audition" {
        return Err(Error::stale());
    }
    let Some(record) = project
        .pinyin_receipts
        .get(&scope.bid)
        .and_then(|m| m.get(&take.n))
    else {
        return Ok(None);
    };
    if !record.matches(take) {
        return Err(Error::stale());
    }
    let bytes = original(p, scope, take)?;
    if record.audio_digest != blake3::hash(&bytes).to_hex().as_str()
        || crate::app::revision(&scope.pid) != snapshot.revision
    {
        return Err(Error::stale());
    }
    Ok(Some((record, take)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assessment {
    snapshot: Snapshot,
    heard: Hearing,
}

pub(crate) async fn read(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Snapshot>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        let (project, rev) =
            storage::load_with_revision(&p.workspace, &scope.pid).map_err(Error::detail)?;
        if rev != req.revision {
            return Err(Error::stale());
        }
        Ok(checked(&p, &scope, &project, req)?
            .map(|(r, t)| r.view(t))
            .unwrap_or(Value::Null))
    })
    .await
}

pub(crate) async fn assess(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Assessment>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        storage::with_writer(&p.workspace, &scope.pid, || {
            let (mut project, rev) =
                storage::load_with_revision(&p.workspace, &scope.pid).map_err(Error::detail)?;
            if rev != req.snapshot.revision {
                return Err(Error::stale());
            }
            let (record, take) =
                checked(&p, &scope, &project, req.snapshot)?.ok_or_else(Error::stale)?;
            if let Hearing::Reading { pinyin } = &req.heard {
                if speech_ipa_proposal::drama3::mandarin_wire(
                    &take.text,
                    take.text.trim(),
                    record.start,
                    record.end,
                    &record.literal,
                    pinyin,
                )
                .is_none()
                {
                    return Err(Error(
                        StatusCode::BAD_REQUEST,
                        "mandarin_pinyin_selection",
                        t!("mandarin-pinyin-selection"),
                    ));
                }
            }
            let n = take.n;
            let record = project
                .pinyin_receipts
                .get_mut(&scope.bid)
                .and_then(|r| r.get_mut(&n))
                .ok_or_else(Error::stale)?;
            record.heard = match req.heard {
                Hearing::Clear => None,
                other => Some(other),
            };
            storage::save_checked_revision(&p.workspace, &scope.pid, &project, rev)
                .map_err(Error::detail)?;
            Ok(json!({"saved":true}))
        })
    })
    .await
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::tests::{json_response, Fixture};
    use super::*;
    use axum::http::Method;
    use tower::ServiceExt;

    #[tokio::test]
    async fn adopted_occurrence_is_private_and_listening_is_explicit_revision_bound_to_audio() {
        let f = Fixture::make();
        let source = "他在银行，他行走。";
        let mut pr = f.project();
        let b = pr.block_mut(&f.scope.bid).unwrap();
        b.text = source.into();
        let t = &mut b.takes[0];
        t.text = source.into();
        t.spoken = source.into();
        t.source = "pinyin_audition".into();
        let original = std::fs::read(&f.source).unwrap();
        let record = Record {
            start: 6,
            end: 7,
            literal: "行".into(),
            requested_pinyin: "xing2".into(),
            lexical_hint: Some("xing2".into()),
            original_take: 0,
            file: t.file.clone(),
            source_digest: blake3::hash(source.as_bytes()).to_hex().to_string(),
            audio_digest: blake3::hash(&original).to_hex().to_string(),
            heard: None,
        };
        pr.pinyin_receipts
            .entry(f.scope.bid.clone())
            .or_default()
            .insert(1, record);
        storage::save(&f.paths.workspace, &f.scope.pid, &pr).unwrap();
        let rev = || {
            storage::load_with_revision(&f.paths.workspace, &f.scope.pid)
                .unwrap()
                .1
        };
        let app = crate::app::build_router(f.state.clone());
        let request = |suffix: &str, body| {
            app.clone()
                .oneshot(f.call(Method::POST, suffix, body, f.scope.window))
        };
        let snapshot = || json!({"take":1,"revision":rev()});
        let sound_identity = || {
            crate::speech::director_review::fingerprint(&f.paths, &f.scope.pid, &f.project(), &[])
                .unwrap()
        };
        let original_sound = sound_identity();
        let before = snapshot();
        let read = request("pinyin-receipt", before.clone()).await.unwrap();
        assert_eq!(read.status(), StatusCode::OK);
        let view = json_response(read).await;
        assert_eq!(view["literal"], "行");
        assert_eq!(view["start"], 6);
        assert_eq!(view["requested_pinyin"], "xing2");
        assert_eq!(view["heard_tone"], Value::Null);
        assert_eq!(view["assessment"], "not_listened");
        let update =
            |sn: Value, h: Value| request("pinyin-heard", json!({"snapshot":sn,"heard":h}));
        assert_eq!(
            update(
                before.clone(),
                json!({"kind":"reading","pinyin":"xing2<span>"})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            update(before.clone(), json!({"kind":"reading","pinyin":"hang4"}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            update(before, json!({"kind":"clear"}))
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        let view = json_response(request("pinyin-receipt", snapshot()).await.unwrap()).await;
        assert_eq!(view["heard_tone"], 4);
        assert_eq!(view["heard_pinyin"], "hang4");
        assert_eq!(view["requested_pinyin"], "xing2");
        assert_eq!(view["lexical_hint"], "xing2");
        assert_eq!(view["assessment"], "listener_reported");
        assert_eq!(sound_identity(), original_sound);
        let reopened = f.project();
        assert_eq!(reopened.blocks().next().unwrap().text, source);
        assert_eq!(reopened.blocks().next().unwrap().takes.len(), 1);
        for agent in [false, true] {
            let public =
                crate::speech::api::shown_to(&f.paths, &f.scope.pid, &reopened, agent).to_string();
            assert!(!public.contains("hang4") && !public.contains("requested_pinyin"));
        }
        let (file, _) = crate::speech::package::pack(&f.paths, &f.scope.pid, true).unwrap();
        let archive = std::fs::read(
            f.paths
                .workspace
                .join(&f.scope.pid)
                .join("exports")
                .join(file),
        )
        .unwrap();
        let (copy, _) = crate::speech::package::unpack(&f.paths, &archive).unwrap();
        let (portable, newrev) = storage::load_with_revision(&f.paths.workspace, &copy).unwrap();
        assert!(portable.pinyin_receipts.is_empty());
        let scope = Scope {
            pid: copy,
            ..f.scope.clone()
        };
        assert!(checked(
            &f.paths,
            &scope,
            &portable,
            Snapshot {
                revision: newrev,
                take: 1
            }
        )
        .unwrap()
        .is_none());
        assert_eq!(
            update(snapshot(), json!({"kind":"uncertain"}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            json_response(request("pinyin-receipt", snapshot()).await.unwrap()).await["assessment"],
            "listener_uncertain"
        );
        assert_eq!(
            update(snapshot(), json!({"kind":"clear"}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert!(
            json_response(request("pinyin-receipt", snapshot()).await.unwrap()).await["heard_tone"]
                .is_null()
        );
        assert_eq!(std::fs::read(&f.source).unwrap(), original);
        assert_eq!(sound_identity(), original_sound);
        let mut different = original;
        let last = different.len() - 1;
        different[last] ^= 1;
        std::fs::write(&f.source, different).unwrap();
        assert_ne!(sound_identity(), original_sound);
        assert_eq!(
            request("pinyin-receipt", snapshot())
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
    }
}
