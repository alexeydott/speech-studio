//! Private, block-only authoring. Preview never mutates project state.
use super::*;
use crate::speech::acting::language::{self, checked_line_script, declared_line_language};
use serde::Deserialize;
use std::collections::HashSet;

const MAX_READING: usize = 32 * 1024;
const MAX_SEGMENTS: usize = 32;

#[derive(Default)]
pub(super) struct Slot {
    pending: Option<Pending>,
    undo: Option<Undo>,
}

struct Pending {
    id: Uuid,
    revision: u64,
    before: BlockBinding,
    next: BlockBinding,
    original: String,
    selected: String,
}

struct Undo {
    id: Uuid,
    revision: u64,
    before: BlockBinding,
    after: BlockBinding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Range {
    from: u32,
    to: u32,
    expected: String,
    profile: String,
}

fn reason(code: &'static str) -> Error {
    Error::Sample(code.into())
}

fn anchors(b: &project::Block, binding: &BlockBinding) -> bool {
    b.match_previous
        || b.start.is_some()
        || b.end.is_some()
        || !b.direction.trim().is_empty()
        || binding.intent.is_some()
        || binding.focus.as_ref().is_some_and(|x| !x.is_empty())
        || binding.pauses.as_ref().is_some_and(|x| !x.is_empty())
        || binding
            .sample
            .as_ref()
            .is_some_and(|r| r.purpose == Purpose::Line)
}

fn line_readings(p: &project::SpeechProject) -> impl Iterator<Item = &TextRevision> {
    p.performance
        .iter()
        .flat_map(|x| x.samples.iter().flatten())
        .filter(|s| s.purpose == Purpose::Line)
        .filter_map(|s| s.reading.as_ref())
}

fn checked<'a>(
    b: &project::Block,
    binding: Option<&'a BlockBinding>,
    retained: impl FnOnce(&BlockBinding) -> bool,
) -> Result<&'a BlockBinding, Error> {
    if b.hidden || b.review == "approved" || b.approved_take.is_some() || b.pinned.is_some() {
        return Err(reason("protected_block"));
    }
    let binding = binding
        .filter(|r| r.mode != Mode::Off)
        .ok_or_else(|| reason("reading_not_managed"))?;
    if anchors(b, binding) || retained(binding) {
        return Err(reason("reading_has_anchors"));
    }
    Ok(binding)
}

fn eligible<'a>(
    p: &'a project::SpeechProject,
    b: &project::Block,
) -> Result<&'a BlockBinding, Error> {
    checked(b, project::acting::binding(p, b), |binding| {
        line_readings(p).any(|rev| {
            rev.id == b.id
                || binding
                    .reading
                    .as_ref()
                    .is_some_and(|r| rev == &r.original || rev == &r.selected)
        })
    })
}

type ReadingKey<'a> = (&'a str, u32, &'a str);

fn reading_key(r: &TextRevision) -> ReadingKey<'_> {
    (&r.id, r.rev, &r.digest)
}

/// One pass over retained samples for the complete editor view; it already
/// has a per-block binding index. Writes still verify the fresh exact scope.
#[derive(Default)]
pub(super) struct Availability<'a> {
    by_id: HashSet<&'a str>,
    by_revision: HashSet<ReadingKey<'a>>,
}

impl<'a> Availability<'a> {
    pub(super) fn new(p: &'a project::SpeechProject) -> Self {
        let mut out = Self::default();
        for r in line_readings(p) {
            out.by_id.insert(&r.id);
            out.by_revision.insert(reading_key(r));
        }
        out
    }

    pub(super) fn available(&self, b: &project::Block, binding: Option<&BlockBinding>) -> bool {
        checked(b, binding, |binding| {
            self.by_id.contains(b.id.as_str())
                || binding.reading.as_ref().is_some_and(|r| {
                    self.by_revision.contains(&reading_key(&r.original))
                        || self.by_revision.contains(&reading_key(&r.selected))
                })
        })
        .is_ok()
    }
}

/// A single MCP target uses the same eligibility check as the private routes.
/// Return no reading, revision, or manuscript data to the proposal code.
pub(super) fn available_for_handoff(p: &project::SpeechProject, b: &project::Block) -> bool {
    eligible(p, b).is_ok()
}

fn profile_id(profile: &ReadingProfile) -> Option<String> {
    let id = format!("{}@{}", profile.id, profile.version);
    language::line_profile(&id)
        .filter(|known| known == profile)
        .map(|_| id)
}

fn declared_source(p: &project::SpeechProject, b: &project::Block, old: &BlockBinding) -> Language {
    if language::primary(&b.lang).is_some() {
        return language::language(&b.lang, LanguageSource::Block);
    }
    if let Some(prior) = &old.language_plan {
        if language::primary(&prior.source_lang.effective).is_some() {
            return prior.source_lang.clone();
        }
    }
    let tag = p.lang_of(b);
    if language::primary(tag).is_some() {
        language::language(tag, LanguageSource::Project)
    } else {
        let mut unknown = language::language("und", LanguageSource::Unknown);
        if tag == "auto" {
            unknown.selected = "auto".into();
        }
        unknown
    }
}

fn view(
    p: &project::SpeechProject,
    b: &project::Block,
    binding: &BlockBinding,
    selected: &str,
    adapter_reason: Option<&str>,
) -> Value {
    let language_plan = binding.language_plan.as_ref();
    let speech = language_plan.map(|p| &p.speech_lang);
    let source = declared_source(p, b, binding);
    let profile = language_plan.and_then(|p| profile_id(&p.profile));
    let segments: Vec<_> = language_plan
        .into_iter()
        .flat_map(|l| &l.segments)
        .map(|s| {
            json!({
                "from":s.from,"to":s.to,"expected":s.expected,"profile":profile_id(&s.profile)
            })
        })
        .collect();
    let profile_source = if profile.is_some() {
        "explicit"
    } else if source.source != LanguageSource::Unknown {
        "inherited"
    } else {
        "unresolved"
    };
    let annotation = language_plan.is_some_and(language::review_only);
    json!({
        "block":b.id,"sourceText":b.text,"selectedText":selected,"profile":profile,
        "profileSource":profile_source,"sourceLanguage":source.effective,
        "effectiveLanguage":speech.map_or(source.effective.as_str(), |s| s.effective.as_str()),
        "engineCode":speech.and_then(|s| s.engine_code.as_deref()),"segments":segments,
        "annotationOnly":annotation,"adapterReason":adapter_reason.or(annotation.then_some("reading_annotation_only")),
        "translationConfirmed":binding.reading.as_ref().is_some_and(|r| r.approved && r.requires_translation)
    })
}

fn refs(
    p: &project::SpeechProject,
    b: &project::Block,
    old: &BlockBinding,
) -> Result<(TextRevision, String), Error> {
    if let Some(r) = &old.reading {
        if p.reading_text(&r.original).ok() != Some(b.text.as_str()) {
            return Err(Error::Conflict);
        }
        let selected = p.reading_text(&r.selected).map_err(|_| Error::Conflict)?;
        return Ok((r.original.clone(), selected.into()));
    }
    Ok((revision(&b.id, &b.text), b.text.clone()))
}

fn revision(id: &str, text: &str) -> TextRevision {
    // Opaque ID, no working folder, book title, or original text in the key.
    TextRevision {
        id: format!("{id}-{}", Uuid::new_v4().simple()),
        rev: 1,
        digest: digest(text),
    }
}

fn selected_language(
    profile: &ReadingProfile,
    source: &Language,
    kind: LanguageSource,
) -> Language {
    let tag = if declared_line_language(&profile.id, &source.effective) {
        &source.effective
    } else {
        &profile.id
    };
    language::language(tag, kind)
}

fn proposal(
    st: &AppState,
    p: &project::SpeechProject,
    b: &project::Block,
    old: &BlockBinding,
    scope: &Scope,
    v: &Value,
) -> Result<(Pending, Value), Error> {
    let text = v["text"].as_str().ok_or(Error::Invalid)?;
    if text.trim().is_empty() || text.len() > MAX_READING || text.contains('\0') {
        return Err(Error::Invalid);
    }
    let confirmed = v["translation_confirmed"].as_bool().ok_or(Error::Invalid)?;
    let review = v
        .get("annotation_only")
        .map(|v| v.as_bool().ok_or(Error::Invalid))
        .transpose()?
        .unwrap_or(false);
    let input_ranges: Vec<Range> = v
        .get("segments")
        .map(|v| serde_json::from_value(v.clone()).map_err(|_| reason("reading_range_invalid")))
        .transpose()?
        .unwrap_or_default();
    if input_ranges.len() > MAX_SEGMENTS {
        return Err(reason("reading_range_invalid"));
    }
    let profile =
        language::line_profile(field(v, "profile")?).ok_or_else(|| reason("missing_profile"))?;
    let source_lang = declared_source(p, b, old);
    let speech = selected_language(&profile, &source_lang, LanguageSource::Block);
    if text != b.text && !confirmed {
        return Err(reason("translation_confirmation_required"));
    }
    let cross = language::primary(&source_lang.effective)
        .is_some_and(|tag| !tag.eq_ignore_ascii_case(&profile.id));
    let unsupported_lang = (cross && text == b.text) || !checked_line_script(&profile.id, text);
    let engine = p.engine_of(b);
    let engine_code = crate::engines::get(engine)
        .filter(|_| {
            matches!(
                engine,
                "drama3"
                    | "higgs"
                    | "audio8"
                    | "voxcpm2"
                    | "qwen3-tts"
                    | "qwen3-tts-ru"
                    | "supertonic"
            )
        })
        .filter(|_| engine != "qwen3-tts-ru" || profile.id == "ru")
        .and_then(|e| {
            e.languages
                .iter()
                .copied()
                .find(|code| code.eq_ignore_ascii_case(&speech.effective))
                .or_else(|| e.languages.iter().copied().find(|code| *code == profile.id))
                .or_else(|| (engine == "drama3").then_some(profile.id.as_str()))
        });
    let mut segments = Vec::new();
    for r in input_ranges {
        let profile =
            language::line_profile(&r.profile).ok_or_else(|| reason("missing_profile"))?;
        let lang = selected_language(&profile, &speech, LanguageSource::Segment);
        segments.push(Segment {
            from: r.from,
            to: r.to,
            expected: r.expected,
            text_lang: lang.clone(),
            speech_lang: lang,
            profile,
        });
    }
    let mixed = segments.iter().any(|r| r.profile.id != profile.id);
    let adapter_reason = if mixed {
        Some("mixed_language_unsupported")
    } else if unsupported_lang {
        Some("reading_language_unverified")
    } else if engine_code.is_none() {
        Some("reading_engine_unsupported")
    } else {
        None
    };
    if let Some(code) = adapter_reason.filter(|_| !review) {
        return Err(reason(code));
    }
    let (original, current) = refs(p, b, old)?;
    let selected = if text == b.text {
        original.clone()
    } else if text == current {
        old.reading
            .as_ref()
            .map(|r| r.selected.clone())
            .unwrap_or_else(|| revision(&b.id, text))
    } else {
        revision(&b.id, text)
    };
    // Validate the pure normalization map even for manual ranges that
    // cannot be rendered, so a grouped number cannot be split at whitespace.
    let projection = if !review || !segments.is_empty() {
        Some(
            super::super::jobs::acting::author_projection(
                &api::paths(st),
                p,
                b,
                text,
                engine_code.unwrap_or(profile.id.as_str()),
            )
            .map_err(|_| reason("reading_range_invalid"))?,
        )
    } else {
        None
    };
    let reading = Reading {
        original,
        selected,
        approved: true,
        requires_translation: text != b.text,
        prepared_digest: digest(if review {
            text
        } else {
            projection
                .as_ref()
                .ok_or(Error::Invalid)?
                .pronounced
                .as_str()
        }),
    };
    let mut speech_lang = speech.clone();
    speech_lang.engine_code = if review {
        None
    } else {
        engine_code.map(str::to_owned)
    };
    for segment in &mut segments {
        segment.speech_lang.engine_code = speech_lang.engine_code.clone();
    }
    let plan = LanguagePlan {
        source_lang,
        text_lang: speech,
        speech_lang,
        profile,
        segments,
        voice_ref_lang: old
            .language_plan
            .as_ref()
            .and_then(|p| p.voice_ref_lang.clone())
            .or_else(|| Some(language::language("und", LanguageSource::Unknown))),
        sample_lang: old
            .language_plan
            .as_ref()
            .and_then(|p| p.sample_lang.clone()),
        direction_lang: old
            .language_plan
            .as_ref()
            .and_then(|p| p.direction_lang.clone()),
    };
    let boundaries = crate::performance::alignment::manual_boundaries(text);
    plan.check(text, &reading, &|i| {
        boundaries.get(i as usize) == Some(&true)
            && projection.as_ref().is_none_or(|p| p.permitted(i))
    })
    .map_err(|_| reason("reading_range_invalid"))?;
    let mut next = old.clone();
    next.reading = Some(reading);
    next.language_plan = Some(plan);
    let mut result = view(p, b, &next, text, adapter_reason);
    let id = Uuid::new_v4();
    result["plan_id"] = json!(id.to_string());
    Ok((
        Pending {
            id,
            revision: scope.expected_revision,
            before: old.clone(),
            next,
            original: b.text.clone(),
            selected: text.into(),
        },
        result,
    ))
}

fn insert(
    project: &mut project::SpeechProject,
    revision: &TextRevision,
    text: &str,
) -> Result<(), Error> {
    use std::collections::btree_map::Entry;
    match project
        .reading_revisions
        .entry(format!("{}@{}", revision.id, revision.rev))
    {
        Entry::Vacant(slot) => {
            slot.insert(text.into());
            Ok(())
        }
        Entry::Occupied(slot) if slot.get() == text => Ok(()),
        Entry::Occupied(_) => Err(Error::Conflict),
    }
}

fn replace(project: &mut project::SpeechProject, binding: &BlockBinding) -> Result<(), Error> {
    let old = project
        .performance
        .as_mut()
        .and_then(|p| p.bindings.as_mut())
        .and_then(|b| b.iter_mut().find(|b| b.block_id == binding.block_id))
        .ok_or(Error::Conflict)?;
    *old = binding.clone();
    Ok(())
}

pub(super) fn dispatch(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    op: &str,
    v: &Value,
    p: &project::SpeechProject,
) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let b = p.blocks().find(|b| b.id == bid).ok_or(Error::Missing)?;
    let before = eligible(p, b)?;
    if e.line.lock().map_err(|_| Error::Busy)?.affects(bid, s.expected_revision) {
        return Err(reason("reading_has_anchors"));
    }
    let mut slot = e.reading.lock().map_err(|_| Error::Busy)?;
    match op {
        "reading/view" => Ok(view(p, b, before, &refs(p, b, before)?.1, None)),
        "reading/preview" => {
            let (pending, answer) = proposal(st, p, b, before, s, v)?;
            slot.pending = Some(pending);
            Ok(answer)
        }
        "reading/apply" | "reading/undo" => {
            if v["confirmed"] != true {
                return Err(Error::Forbidden);
            }
            let apply = op == "reading/apply";
            let id = Uuid::parse_str(field(v, if apply { "plan_id" } else { "undo_id" })?)
                .map_err(|_| Error::Invalid)?;
            let rev = s.expected_revision;
            let next_rev = rev.checked_add(1).ok_or(Error::Conflict)?;
            let mut receipt = None;
            let mut failure = None;
            let saved = storage::with_writer(&st.workspace, &s.pid, || {
                let change = (|| {
                    let mut fresh = current(st, s)?;
                    let block = fresh
                        .blocks()
                        .find(|b| b.id == bid)
                        .ok_or(Error::Conflict)?;
                    let binding = eligible(&fresh, block)?;
                    if apply {
                        let pending = slot
                            .pending
                            .as_ref()
                            .filter(|x| {
                                x.id == id
                                    && x.revision == rev
                                    && x.before == *binding
                                    && x.original == block.text
                            })
                            .ok_or(Error::Conflict)?;
                        let reading = pending.next.reading.as_ref().ok_or(Error::Conflict)?;
                        insert(&mut fresh, &reading.original, &pending.original)?;
                        insert(&mut fresh, &reading.selected, &pending.selected)?;
                        replace(&mut fresh, &pending.next)?;
                        receipt = Some(Undo {
                            id: Uuid::new_v4(),
                            revision: next_rev,
                            before: pending.before.clone(),
                            after: pending.next.clone(),
                        });
                    } else {
                        let undo = slot
                            .undo
                            .as_ref()
                            .filter(|x| x.id == id && x.revision == rev && x.after == *binding)
                            .ok_or(Error::Conflict)?;
                        replace(&mut fresh, &undo.before)?;
                    }
                    e.check()?;
                    Ok(fresh)
                })();
                let fresh = change.map_err(|error| {
                    failure = Some(error);
                    "performance: reading check refused".to_owned()
                })?;
                storage::save_checked_revision(&st.workspace, &s.pid, &fresh, rev)
            });
            saved.map_err(|_| failure.unwrap_or(Error::Conflict))?;
            // Older preview and audition credentials must never be rebound.
            slot.pending = None;
            slot.undo = receipt;
            e.clear_audition();
            if let Ok(mut ticket) = e.ticket.lock() {
                *ticket = None;
            }
            Ok(if let Some(undo) = &slot.undo {
                json!({"revision":next_rev,"undo_id":undo.id.to_string()})
            } else {
                json!({"revision":next_rev})
            })
        }
        _ => Err(Error::Missing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    #[test]
    fn availability_indexes_each_retained_reading_once_and_matches_the_write_gate() {
        let mut p = project::from_text("Test", "Original.", "A");
        let bid = p.blocks().next().unwrap().id.clone();
        let mut data: Performance = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/performance-v1/example.json"
        )))
        .unwrap();
        let mut candidate = data.bindings.as_ref().unwrap()[0].clone();
        candidate.block_id = bid.clone();
        candidate.focus = None;
        candidate.pauses = None;
        candidate.intent = None;
        candidate.sample = None;
        let sample = data.samples.as_ref().unwrap()[0].clone();
        let mut reading = data.plans.as_ref().unwrap()[0].snapshot.reading.clone();
        data.samples = Some(
            (0..256)
                .map(|i| {
                    let mut s = sample.clone();
                    s.id = format!("sample-{i}");
                    let r = s.reading.as_mut().unwrap();
                    r.id = if i == 255 {
                        bid.clone()
                    } else {
                        format!("chapter-{i}-reading")
                    };
                    r.rev = 2;
                    s
                })
                .collect(),
        );
        data.bindings = Some(vec![candidate.clone()]);
        p.performance = Some(data);
        {
            let index = Availability::new(&p);
            assert_eq!(index.by_id.len(), 256);
            assert_eq!(index.by_revision.len(), 256);
            let b = p.blocks().next().unwrap();
            assert!(!index.available(b, Some(&candidate)));
            assert!(eligible(&p, b).is_err());
        }
        let refs = p.performance.as_mut().unwrap().samples.as_mut().unwrap();
        refs.pop();
        reading.selected = refs[0].reading.clone().unwrap();
        candidate.reading = Some(reading.clone());
        p.performance.as_mut().unwrap().bindings = Some(vec![candidate.clone()]);
        {
            let index = Availability::new(&p);
            let b = p.blocks().next().unwrap();
            assert!(!index.available(b, Some(&candidate)));
            assert!(eligible(&p, b).is_err());
        }
        reading.selected.rev = 3; // same reading ID, but not the retained revision
        candidate.reading = Some(reading);
        p.performance.as_mut().unwrap().bindings = Some(vec![candidate.clone()]);
        let index = Availability::new(&p);
        let b = p.blocks().next().unwrap();
        assert!(index.available(b, Some(&candidate)));
        assert!(eligible(&p, b).is_ok());
        candidate.mode = Mode::Off;
        assert!(!index.available(b, Some(&candidate)));
    }

    fn setup() -> (
        tempfile::TempDir,
        AppState,
        String,
        String,
        project::SpeechProject,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let pid = Uuid::new_v4().simple().to_string();
        let mut p = project::from_text("Test", "Original.", "A");
        p.settings.lang = "en".into();
        p.settings.engine = "qwen3-tts".into();
        p.settings.auto_stress = false;
        p.chapters[0].blocks[0].takes.push(project::Take {
            n: 1,
            file: "untouched.flac".into(),
            ..Default::default()
        });
        p.chapters[0].blocks[0].active = Some(1);
        let bid = p.chapters[0].blocks[0].id.clone();
        p.performance = Some(
            serde_json::from_value(json!({"schema":1,"bindings":[{
                "schema":1, "blockId":bid, "mode":"inherit"
            }]}))
            .unwrap(),
        );
        storage::save(&st.workspace, &pid, &p).unwrap();
        let p = storage::load(&st.workspace, &pid).unwrap();
        (dir, st, pid, bid, p)
    }

    #[tokio::test]
    async fn exact_reading_anchors_do_not_split_graphemes_numbers_markup_or_words() {
        let (_dir, st, pid, _, p) = setup();
        let b = p.blocks().next().unwrap();
        let old = eligible(&p, b).unwrap();
        let scope = Scope {
            pid,
            owner: Uuid::new_v4(),
            expected_revision: 1,
        };
        for (text, from, to, fragment) in [
            ("а\u{301}б", 1, 2, "\u{301}"),
            ("123,45", 1, 3, "23"),
            ("<pause>привет", 1, 3, "pa"),
            ("привет", 1, 3, "ри"),
        ] {
            let v = json!({"text":text,"profile":"ru@1","annotation_only":true,
                "translation_confirmed":true,"segments":[{"from":from,"to":to,"expected":fragment,"profile":"ru@1"}]});
            assert!(
                matches!(proposal(&st,&p,b,old,&scope,&v),Err(Error::Sample(code)) if code=="reading_range_invalid")
            );
        }
        let mut single = json!({"text":"Привет.","profile":"ru@1","translation_confirmed":false});
        assert!(matches!(
            proposal(&st,&p,b,old,&scope,&single),
            Err(Error::Sample(code)) if code=="translation_confirmation_required"
        ));
        single["translation_confirmed"] = json!(true);
        let (accepted, output) = proposal(&st, &p, b, old, &scope, &single)
            .unwrap_or_else(|error| panic!("checked Russian reading: {error:?}"));
        assert_eq!(output["sourceLanguage"], "en");
        assert_eq!(output["effectiveLanguage"], "ru");
        assert_eq!(output["engineCode"], "ru");
        assert_eq!(output["annotationOnly"], false);
        assert!(accepted.next.reading.unwrap().requires_translation);
    }

    #[tokio::test]
    async fn a_saved_author_direction_still_protects_the_reading() {
        let (_dir, _st, _pid, _, mut p) = setup();
        assert!(eligible(&p, &p.chapters[0].blocks[0]).is_ok());
        p.chapters[0].blocks[0].direction = "Keep the pause".into();
        assert!(matches!(
            eligible(&p, &p.chapters[0].blocks[0]),
            Err(Error::Sample(reason)) if reason == "reading_has_anchors"
        ));
    }

    #[tokio::test]
    async fn routed_reading_is_private_checked_append_only_and_exactly_undoable() {
        let (_dir, st, pid, bid, original) = setup();
        let app = configured(true).with_state(st.clone());
        let uri = format!("/projects/{pid}/performance");
        let window = Uuid::new_v4().to_string();
        let editor = Uuid::new_v4().to_string();
        let request = |method: &str, suffix: &str| {
            Request::builder()
                .method(method)
                .uri(format!("{uri}{suffix}"))
                .header("host", "localhost:8797")
                .header("origin", "http://localhost:8797")
                .header("x-speech-window", &window)
                .header("x-acting-editor", &editor)
        };
        let reply = app
            .clone()
            .oneshot(request("GET", "").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        let read = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
        let opened = read(&to_bytes(reply.into_body(), 65536).await.unwrap());
        assert_eq!(opened["blocks"][&bid]["readingEnabled"], true);
        let nonce = opened["nonce"].as_str().unwrap();
        let mut rev = opened["revision"].as_u64().unwrap();
        let send = |op: &str, mut v: Value, revision: u64, agent: bool| {
            v["request_id"] = json!(Uuid::new_v4().to_string());
            v["expected_revision"] = json!(revision);
            let mut r = request("POST", op)
                .header("x-acting-nonce", nonce)
                .header("content-type", "application/json");
            if agent {
                r = r.header("x-speech-agent", "1");
            }
            app.clone()
                .oneshot(r.body(Body::from(v.to_string())).unwrap())
        };
        let view = || json!({"block":bid});
        let rejected = send("/reading/view", view(), rev, true).await.unwrap();
        assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
        let mut proposal = json!({"block":bid,"text":"Привет 门.","profile":"ru@1",
            "translation_confirmed":true,"segments":[{"from":7,"to":8,"expected":"门","profile":"zh@1"}]});
        let r = send("/reading/preview", proposal.clone(), rev, false)
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            read(&to_bytes(r.into_body(), 65536).await.unwrap())["error"],
            "mixed_language_unsupported"
        );
        proposal["annotation_only"] = json!(true);
        let r = send("/reading/preview", proposal, rev, false)
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let pending = read(&to_bytes(r.into_body(), 65536).await.unwrap());
        assert_eq!(pending["annotationOnly"], true);
        assert_eq!(
            storage::load_with_revision(&st.workspace, &pid).unwrap(),
            (original.clone(), rev)
        );
        let apply = json!({"block":bid,"plan_id":pending["plan_id"],"confirmed":true});
        let r = send("/reading/apply", apply.clone(), rev, false)
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let receipt = read(&to_bytes(r.into_body(), 65536).await.unwrap());
        let previous = rev;
        rev = receipt["revision"].as_u64().unwrap();
        let applied = storage::load(&st.workspace, &pid).unwrap();
        assert_eq!(applied.chapters, original.chapters);
        assert_eq!(applied.reading_revisions.len(), 2);
        let saved = applied
            .performance
            .as_ref()
            .unwrap()
            .bindings
            .as_ref()
            .unwrap()
            .first()
            .unwrap();
        assert!(language::review_only(saved.language_plan.as_ref().unwrap()));
        assert_eq!(
            applied
                .reading_text(&saved.reading.as_ref().unwrap().selected)
                .unwrap(),
            "Привет 门."
        );
        let blocked = send(
            "/line/reading",
            json!({"block":bid,"profile":"ru@1"}),
            rev,
            false,
        )
        .await
        .unwrap();
        assert_eq!(blocked.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(st.jobs.list(None).await.is_empty());
        let stale = send("/reading/apply", apply, previous, false)
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let undo = json!({"block":bid,"undo_id":receipt["undo_id"],"confirmed":true});
        let ok = send("/reading/undo", undo, rev, false).await.unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let restored = storage::load(&st.workspace, &pid).unwrap();
        assert_eq!(restored.chapters, original.chapters);
        assert_eq!(restored.performance, original.performance);
        assert_eq!(restored.reading_revisions, applied.reading_revisions);
    }
}
