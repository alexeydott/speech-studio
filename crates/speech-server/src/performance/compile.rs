//! Pure M1 compiler. Only call after K1 resolution and A06 preparation, never
//! for legacy jobs. The host, not this module, applies drama_prompt and fit.
//! Capability evidence, accepted layers, protected voice and K5 source facts
//! are SERVER inputs, never deserialized client claims.
//!
//! Integration contract for K5/K7:
//! * Use reference_mode() before ASR (timing is independent). Pin a single
//!   decoded PCM slice for paired variants after K5 selection, recompute its
//!   hash from content, and populate snapshot.references. profile in each
//!   FrozenTake is "id@version" for the last spoken segment.
//! * Compile one prepared chunk; blocked splits are not an invitation to
//!   choose another engine. Require explicit acknowledgement of every loss.
//!   Submit Compiled.text verbatim, instruction only through Call.instruct,
//!   clip.transcript as the sole ref_text, speed only as native speed.
//!   Do NOT parse commands back into text or reapply a speed/alignment.
//! * Keep actual seed, chunking, artifact/adapter, effective controls, audio,
//!   postprocess and fit in the render key; scoring-only targets belong to
//!   the target key. Hash settings by relevant effective values, not labels.
//! * Revalidate under revision lock against actual submission + current
//!   immutable facts. Never reselect a rotated clip or rerun ASR at accept.
//!   Reevaluate invalidates comparisons, not the WAV. A different revision
//!   still requires a fresh snapshot even if the render key allows reuse.
use super::{alignment::Projection, types::*};
use crate::engines::{self, Engine};
use std::collections::BTreeMap;
use Reason::*;
use Status::*;

type Result<T> = std::result::Result<T, Failure>;

/// Ask this before any transcript-only ASR. Timing for choosing the
/// shared excerpt is independent and must not change between variants.
pub fn needs_transcript(mode: Requested) -> bool {
    mode != Requested::XVectorOnly
}

pub fn reference_mode(layers: &[Option<&BlockBinding>; 5], default: Requested) -> Requested {
    layers
        .iter()
        .rev()
        .flatten()
        .find_map(|b| b.reference_mode)
        .unwrap_or(default)
}

#[derive(Clone, Copy)]
pub struct Clip<'a> {
    pub audio: &'a AudioSlice,
    pub transcript: Option<&'a str>,
}

pub struct Previous<'a> {
    pub take: &'a FrozenTake,
    pub engine: &'a str,
    pub transcript: &'a str,
    /// K5 verified chapter, source visibility, duration, active/pinned take,
    /// immediate neighbor for Drama, no reset / intervening state for Higgs.
    pub eligible: bool,
}

#[derive(Default)]
pub struct Sources<'a> {
    pub explicit: Option<&'a MatchPrevious>,
    pub live: bool,
    pub own: Option<Clip<'a>>,
    pub continuation: bool,
    pub library: Option<Clip<'a>>,
    pub previous: Option<Previous<'a>>,
    pub character: &'a str,
    pub scene: Option<&'a str>,
    pub mood: Option<&'a str>,
    /// True if authored rate, cue, pauses or scene conflict with Drama fit.
    pub fit_conflict: bool,
}

#[derive(Default)]
pub struct Style<'a> {
    /// Exactly project, character, accepted scene, block, selection.
    /// Never include unconfirmed automatic suggestions.
    pub layers: [Option<&'a BlockBinding>; 5],
    /// Immutable revisions indexed by the full id@rev, never names.
    pub revisions: &'a [StyleRevision],
    pub baseline: BTreeMap<String, f64>,
    pub required: &'a [&'a str],
    pub author_locks: &'a [&'a str],
    pub direction: Option<&'a str>,
    pub locked_voice: Option<&'a str>,
    pub sample: Option<&'a PerformanceSample>,
}

/// Trial must be explicitly requested. A checked capability means the exact
/// adapter/model/voice kind/speech and reference language combination.
#[derive(Clone, Copy, PartialEq)]
pub enum Evidence {
    Checked,
    Trial,
    Unknown,
    Unsupported,
}

pub struct Input<'a> {
    pub id: &'a str,
    pub route: Route,
    pub engine: &'a str,
    pub version: &'a str,
    pub base_speed: f64,
    pub kind: VoiceKind,
    pub voice: &'a str,
    pub synthesis: Evidence,
    pub instruction_language_checked: bool,
    pub projection: &'a Projection,
    pub snapshot: JobSnapshot,
    pub sources: Sources<'a>,
    pub style: Style<'a>,
}

/// Only request fields; does not certify listening quality. Do not persist
/// transcripts or feed commands back into text. A09 checks losses and
/// compares the freshly compiled plan before spending budget and accepting.
pub struct Compiled<'a> {
    pub plan: PerformancePlan,
    pub text: String,
    pub instruction: Option<String>,
    pub clip: Option<Clip<'a>>,
    pub speed: Option<f64>,
}

fn error(status: Status, reason: Reason) -> Failure {
    Failure {
        schema: Version,
        status,
        reason,
        block_id: None,
        range: None,
    }
}

fn validate(req: &Input<'_>) -> Result<Engine> {
    if req.route == Route::VoiceConversion {
        return Err(error(Inapplicable, UnavailableHandler));
    }
    let engine = engines::get(req.engine).ok_or(error(Inapplicable, MissingModel))?;
    if !matches!(
        req.engine,
        "drama3" | "higgs" | "audio8" | "voxcpm2" | "qwen3-tts" | "qwen3-tts-ru" | "supertonic"
    ) || engine.unavailable.is_some()
        || req.version.trim().is_empty()
    {
        return Err(error(Inapplicable, MissingModel));
    }
    if req.voice.trim().is_empty() || req.style.locked_voice.is_some_and(|v| v != req.voice) {
        return Err(error(Inapplicable, MissingVoice));
    }
    match req.kind {
        VoiceKind::Clone if engine.clone != "none" => {}
        VoiceKind::Preset if engine.presets.iter().any(|v| v.id == req.voice) => {}
        VoiceKind::VoiceDesign
            if req.engine == "qwen3-tts"
                && req.style.direction.is_some_and(|s| !s.trim().is_empty()) => {}
        _ => return Err(error(Inapplicable, UnsupportedMode)),
    }
    let snap = &req.snapshot;
    let lang = &snap.language_plan;
    req.projection.check(lang, &snap.reading).map_err(|s| {
        error(
            s,
            if snap.reading.requires_translation {
                MissingTranslation
            } else {
                AmbiguousRange
            },
        )
    })?;
    if snap.map_version != req.projection.map.version {
        return Err(error(Stale, StaleSource));
    }
    for l in std::iter::once(&lang.speech_lang).chain(lang.segments.iter().map(|s| &s.speech_lang))
    {
        let code = l
            .engine_code
            .as_deref()
            .ok_or(error(Inapplicable, AmbiguousLanguage))?;
        if matches!(code, "" | "auto" | "und")
            || matches!(l.effective.as_str(), "" | "auto" | "und")
        {
            return Err(error(Inapplicable, AmbiguousLanguage));
        }
        if (!engine.languages.is_empty() && !engine.languages.contains(&code))
            || (req.engine == "qwen3-tts-ru"
                && !l
                    .effective
                    .split('-')
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ru")))
            || l.engine_code != lang.speech_lang.engine_code
        {
            // Never silently split a mixed block or substitute a language.
            return Err(error(Inapplicable, WrongLanguage));
        }
    }
    match req.synthesis {
        Evidence::Unknown => return Err(error(Inapplicable, MissingProfile)),
        Evidence::Unsupported => return Err(error(Inapplicable, UnsupportedMode)),
        _ => {}
    }
    Ok(engine)
}

fn choose<'a>(
    req: &Input<'a>,
    engine: &Engine,
    plan: &mut PerformancePlan,
    style: Option<&str>,
) -> Result<Option<Clip<'a>>> {
    let s = &req.sources;
    let link = s.explicit.is_some() || s.live;
    let mut t = TransitionSnapshot {
        mode: LinkMode::Off,
        source: Source::Library,
        previous: None,
        style_source: plan.sample.as_ref().map(|p| p.id.clone()),
        unavailable: None,
    };
    let mut clip = s.own.or(s.library);
    if s.own.is_some() {
        t.source = Source::OwnRef
    }
    if link && (engine.id != "drama3" || req.kind != VoiceKind::Clone) {
        return Err(error(Inapplicable, UnsupportedMode));
    }
    if link
        && (s.fit_conflict
            || plan.targets.contains_key("pace")
            || plan.targets.contains_key("pace_ratio")
            || plan.targets.keys().any(|k| k.starts_with("pause:")))
    {
        return Err(error(Inapplicable, ManualConflict));
    }
    if link || (s.own.is_none() && s.continuation && engine.continuation) {
        let lang = &req.snapshot.language_plan;
        let first = lang.segments.first().filter(|seg| seg.from == 0);
        let profile = first.map_or(&lang.profile, |seg| &seg.profile);
        let compatible = s.previous.as_ref().filter(|p| {
            let f = p.take;
            p.eligible
                && p.engine == engine.id
                && f.block != req.snapshot.block_id
                && !s.character.is_empty()
                && f.character_id == s.character
                && f.scene_id.as_deref() == s.scene
                && f.style_rev.as_deref() == style
                && f.mood_id.as_deref() == s.mood
                && f.voice_fingerprint == req.snapshot.voice_fingerprint
                && f.speech_lang == lang.speech_at(0).effective
                && f.profile == format!("{}@{}", profile.id, profile.version)
                && !p.transcript.trim().is_empty()
        });
        if let Some(p) = compatible {
            if s.explicit
                .is_some_and(|m| m.block != p.take.block || m.take != p.take.take)
            {
                return Err(error(Stale, ChangedNeighbor));
            }
            t.previous = Some(p.take.clone());
            (t.source, t.mode) = if link {
                (
                    Source::MatchPrevious,
                    if s.explicit.is_some() {
                        LinkMode::Explicit
                    } else {
                        LinkMode::Live
                    },
                )
            } else {
                (Source::Continuation, LinkMode::Automatic)
            };
            clip = Some(Clip {
                audio: &p.take.audio,
                transcript: Some(p.transcript),
            });
            if s.own.is_some() {
                plan.constraints.push("own_ref_overridden".into())
            }
        } else if link {
            return Err(error(Inapplicable, IncompatibleRecipe));
        } else {
            plan.losses.push("continuation:incompatible_recipe".into())
        }
    }
    if req.kind != VoiceKind::Clone && clip.is_some() {
        return Err(error(Inapplicable, ManualConflict));
    }
    if req.kind == VoiceKind::Clone && clip.is_none() {
        return Err(error(Inapplicable, MissingSource));
    }
    if let Some(c) = clip {
        if c.audio.from >= c.audio.to
            || c.audio.sample_rate == 0
            || !plan.snapshot.references.contains(&c.audio.hash)
        {
            return Err(error(Stale, StaleSource));
        }
        if req
            .style
            .sample
            .is_some_and(|x| x.audio.hash == c.audio.hash)
        {
            return Err(error(Inapplicable, ManualConflict));
        }
        if engine.ref_max_secs.is_some_and(|limit| {
            f64::from(c.audio.to - c.audio.from)
                > limit * f64::from(c.audio.sample_rate) + 0.5 * f64::from(c.audio.sample_rate)
        }) {
            return Err(error(Inapplicable, UnsupportedMode));
        }
        if engine.ref_text_required && c.transcript.is_none_or(|x| x.trim().is_empty()) {
            return Err(error(Inapplicable, MissingText));
        }
        plan.provenance.insert(
            "clip".into(),
            serde_json::to_string(c.audio).map_err(|_| error(Invalid, MissingSource))?,
        );
    }
    let mode = plan.snapshot.reference_mode;
    let prepared = prepare_reference(
        engine.id,
        req.kind,
        Some(mode),
        clip.and_then(|c| c.transcript),
    )
    .map_err(|status| {
        error(
            status,
            if mode == Requested::InContext
                && req.kind == VoiceKind::Clone
                && matches!(engine.id, "qwen3-tts" | "qwen3-tts-ru")
            {
                MissingText
            } else {
                UnsupportedMode
            },
        )
    })?;
    if let (Some(sent), Some(c)) = (prepared, &mut clip) {
        c.transcript = sent.ref_text;
        let lang = &plan.snapshot.language_plan;
        let policy = ReferencePolicy {
            requested: mode,
            effective: sent.effective,
            source: t.source,
            audio: c.audio.clone(),
            voice_ref_lang: lang
                .voice_ref_lang
                .as_ref()
                .ok_or(error(Inapplicable, AmbiguousLanguage))?
                .effective
                .clone(),
            speech_lang: lang.speech_lang.effective.clone(),
            transcript_hash: sent.ref_text.map(digest),
        };
        policy
            .check(&sent, c.audio)
            .map_err(|s| error(s, StaleSource))?;
        plan.reference_policy = Some(policy);
    }
    if let Some(text) = clip.and_then(|c| c.transcript) {
        plan.provenance
            .insert("transcript_hash".into(), digest(text));
    }
    plan.snapshot.transition = t;
    Ok(clip)
}

#[derive(Default)]
struct Resolved<'a> {
    revision: Option<&'a str>,
    intent: Option<&'a str>,
    intensity: Option<f64>,
    axes: BTreeMap<String, (f64, usize, bool)>,
    focus: &'a [Focus],
    pauses: &'a [Pause],
    sample: Option<&'a SampleRef>,
}

fn resolve<'a>(req: &Input<'a>, plan: &mut PerformancePlan) -> Result<Resolved<'a>> {
    let mut state = Resolved::default();
    plan.snapshot.reference_mode = reference_mode(&req.style.layers, req.snapshot.reference_mode);
    for (i, binding) in req.style.layers.iter().enumerate() {
        let Some(b) = *binding else { continue };
        if i >= 3 && b.block_id != req.snapshot.block_id {
            return Err(error(Stale, StaleSource));
        }
        if b.language_plan
            .as_ref()
            .is_some_and(|l| l != &req.snapshot.language_plan)
            || b.reading
                .as_ref()
                .is_some_and(|r| r != &req.snapshot.reading)
        {
            return Err(error(Stale, StaleSource));
        }

        if let Some(locks) = &b.locks {
            plan.constraints.extend_from_slice(locks)
        }
        if b.mode == Mode::Off {
            state = Resolved::default();
            continue;
        }
        if let Some(id) = b.style_rev.as_deref() {
            let rev = req
                .style
                .revisions
                .iter()
                .find(|r| format!("{}@{}", r.id, r.rev) == id)
                .ok_or(error(Stale, StaleSource))?;
            if rev.purpose != Purpose::Style {
                return Err(error(Inapplicable, UnsupportedMode));
            }
            state.revision = Some(id);
            for (axis, f) in &rev.features {
                let relative = axis == "pace_ratio"
                    && crate::performance::features::relative_rhythm_version(&rev.analyzer_version);
                if relative && rev.sample_lang != req.snapshot.language_plan.speech_lang.effective
                {
                    loss(plan, axis, "manual", "pace_requires_language_calibration");
                    continue;
                }
                if f.origin == Origin::Proposed || f.confidence == 0. || f.low > f.high {
                    loss(plan, axis, "manual", "unconfirmed_feature");
                    continue;
                }
                state
                    .axes
                    .insert(axis.clone(), (f.low * 0.5 + f.high * 0.5, i, relative));
            }
        }
        state.intent = b.intent.as_deref().or(state.intent);
        state.intensity = b.intensity.or(state.intensity);
        state.sample = b.sample.as_ref().or(state.sample);
        if let Some(focus) = &b.focus {
            state.focus = focus
        }
        if let Some(pauses) = &b.pauses {
            state.pauses = pauses
        }
        for (name, target) in b.axes.iter().flatten() {
            state.axes.insert(name.clone(), (*target, i, false));
        }
    }
    plan.constraints.sort();
    plan.constraints.dedup();
    plan.sample = state.sample.cloned();
    if let Some(reference) = state.sample {
        let s = req.style.sample.ok_or(error(Inapplicable, MissingSource))?;
        if s.id != reference.id || s.purpose != reference.purpose {
            return Err(error(Stale, StaleSource));
        }
        if req
            .snapshot
            .language_plan
            .sample_lang
            .as_ref()
            .is_none_or(|l| l.effective != s.sample_lang)
        {
            return Err(error(Inapplicable, WrongLanguage));
        }
        if !s.consent {
            return Err(error(Inapplicable, MissingConsent));
        }
        if s.availability != Availability::Available {
            return Err(error(Inapplicable, MissingSource));
        }
        plan.provenance
            .insert("sample_revision".into(), s.rev.to_string());
        plan.provenance
            .insert("sample_hash".into(), s.audio.hash.clone());
    }
    if let Some(revision) = state.revision {
        plan.provenance.insert("style_rev".into(), revision.into());
    }
    Ok(state)
}

fn loss(plan: &mut PerformancePlan, axis: &str, status: &str, reason: &str) {
    plan.provenance
        .insert(format!("axis:{axis}"), status.into());
    plan.losses.push(format!("{axis}:{reason}"));
}

/// Only a catalogued sentence instruction at the start of this chunk.
/// Never insert SFX or free text. Maintain exact U→E coverage for A06.
fn prefix(plan: &mut PerformancePlan, text: &mut String, tag: &str) -> Result<()> {
    let token = format!("{tag} ");
    let n = token.chars().count() as u32;
    let ue = &mut plan.range_map.ue;
    for step in &mut ue.steps {
        for pos in &mut step.dst {
            *pos = pos.checked_add(n).ok_or(error(Invalid, AmbiguousRange))?
        }
    }
    ue.steps.insert(
        0,
        MapStep {
            src: [0, 0],
            dst: [0, n],
            kind: MapKind::Insert,
            rule: "acting:sentence_tag".into(),
            group: None,
            owner: None,
        },
    );
    text.insert_str(0, &token);
    ue.dst_hash = digest(text);
    plan.commands.push(format!("markup:{tag}"));
    Ok(())
}

fn controls(
    req: &Input<'_>,
    state: &Resolved<'_>,
    engine: &Engine,
    out: &mut Compiled<'_>,
) -> Result<()> {
    let plan = &mut out.plan;
    let alpha = state.intensity.unwrap_or(1.);
    if !(0.0..=1.).contains(&alpha) {
        return Err(error(Invalid, UnsupportedMode));
    }
    plan.provenance
        .insert("intensity".into(), alpha.to_string());
    let direction =
        engine.direction && (!engine.direction_presets_only || req.kind != VoiceKind::Clone);
    let has_markup = req.projection.source.contains(['<', '[']) || out.text.contains(['<', '[']);
    if let Some(author) = req.style.direction.filter(|d| !d.trim().is_empty()) {
        if direction {
            out.instruction = Some(author.into())
        } else {
            loss(plan, "author_direction", "blocked", "unsupported_direction")
        }
    }
    if alpha > 0. {
        if let Some(intent) = state.intent {
            if !direction {
                loss(plan, "direction", "manual", "unsupported_direction")
            } else if out.instruction.is_some()
                || has_markup
                || plan.constraints.iter().any(|s| s == "direction")
            {
                loss(plan, "direction", "blocked", "author_constraint")
            } else if !req.instruction_language_checked
                || plan
                    .snapshot
                    .language_plan
                    .direction_lang
                    .as_ref()
                    .is_none_or(|l| matches!(l.effective.as_str(), "und" | "auto" | ""))
            {
                loss(
                    plan,
                    "direction",
                    "manual",
                    "unverified_instruction_language",
                )
            } else if intent.trim().is_empty()
                || intent.chars().count() > 120
                || intent.contains(['[', ']', '<', '>', '\n', '\r'])
            {
                return Err(error(Invalid, UnsupportedMode));
            } else {
                out.instruction = Some(intent.into());
                plan.provenance
                    .insert("axis:direction".into(), "native".into());
                if alpha < 1. {
                    plan.losses.push("direction:no_gradation".into())
                }
            }
        }
        for (axis, &(target, layer, relative)) in &state.axes {
            if axis.starts_with("pause:")
                || axis.starts_with("focus:")
                || matches!(
                    axis.as_str(),
                    "direction" | "pause" | "focus" | "voice" | "words" | "rate"
                )
            {
                return Err(error(Invalid, UnsupportedMode));
            }
            let locked = plan.constraints.iter().any(|s| {
                s == axis || (axis == "pace_ratio" && matches!(s.as_str(), "rate" | "pace"))
            });
            if locked {
                if layer >= 3 {
                    return Err(error(Inapplicable, ManualConflict));
                }
                loss(plan, axis, "blocked", "author_constraint");
                continue;
            }
            let tempo = axis == "pace_ratio";
            let base = req
                .style
                .baseline
                .get(axis)
                .copied()
                .unwrap_or(if tempo { 1. } else { 0. });
            let x = if relative {
                if !req.base_speed.is_finite() || req.base_speed <= 0. || target <= 0. {
                    return Err(error(Invalid, UnsupportedMode));
                }
                req.base_speed * target.powf(alpha)
            } else if tempo {
                if base <= 0. || target <= 0. {
                    return Err(error(Invalid, UnsupportedMode));
                }
                (base.ln() + alpha * (target.ln() - base.ln())).exp()
            } else {
                base + alpha * (target - base)
            };
            if !x.is_finite() {
                return Err(error(Invalid, UnsupportedMode));
            }
            plan.targets.insert(axis.clone(), x);
            plan.provenance.insert(
                format!("origin:{axis}"),
                ["project", "character", "scene", "block", "selection"][layer].into(),
            );
            if axis.starts_with("rhythm_") {
                loss(plan, axis, "manual", "no_verified_rhythm_control");
            } else if tempo
                && engine.id == "supertonic"
                && engine
                    .params
                    .iter()
                    .any(|p| p.key == "speed" && (p.min..=p.max).contains(&x))
            {
                out.speed = Some(x);
                plan.commands.push(format!("native_speed:{x}"));
                plan.provenance
                    .insert(format!("axis:{axis}"), "native".into());
            } else if let Some((category, value)) = axis.split_once(':') {
                let known = engine.id == "higgs"
                    && engine
                        .tags
                        .iter()
                        .any(|(k, v)| *k == category && v.contains(&value))
                    && (engine.sentence_tags.contains(&category)
                        || engine.sentence_tags.contains(&value));
                if !known {
                    loss(plan, axis, "blocked", "unsupported_tag")
                } else if has_markup
                    || req.style.direction.is_some()
                    || plan.constraints.iter().any(|s| s == category)
                {
                    loss(plan, axis, "blocked", "author_constraint")
                } else if x < 0.5 {
                    loss(plan, axis, "manual", "no_weak_tag")
                } else {
                    if plan
                        .commands
                        .iter()
                        .any(|c| c.starts_with(&format!("markup:<|{category}:")))
                    {
                        return Err(error(Inapplicable, ManualConflict));
                    }
                    prefix(plan, &mut out.text, &format!("<|{axis}|>"))?;
                    plan.provenance
                        .insert(format!("axis:{axis}"), "markup".into());
                }
            } else {
                loss(plan, axis, "rank_only", "no_direct_control")
            }
        }
    }
    if let Some(d) = &out.instruction {
        plan.commands.push(format!("instruction:{d}"))
    }
    if out.text.trim().is_empty() || out.text.chars().count() > engine.max_chars {
        return Err(error(Inapplicable, UnsupportedMode));
    }
    plan.range_map
        .ue
        .check(&req.projection.pronounced, &out.text)
        .map_err(|s| error(s, AmbiguousRange))?;
    Ok(())
}

fn anchors(req: &Input<'_>, state: &Resolved<'_>, out: &mut Compiled<'_>) -> Result<()> {
    let plan = &mut out.plan;
    let offset = (out.text.chars().count() - req.projection.engine.chars().count()) as u32;
    let at = |status, range| Failure {
        range: Some(range),
        ..error(status, AmbiguousRange)
    };
    for f in state.focus {
        let [a, b] = req.projection.focus(f).map_err(|s| at(s, [f.from, f.to]))?[2];
        plan.targets
            .insert(format!("focus:{}:{}", a + offset, b + offset), 1.);
        plan.provenance
            .insert("axis:focus".into(), "rank_only".into());
    }
    for p in state.pauses {
        let point = req
            .projection
            .pause(p.after)
            .map_err(|s| at(s, [p.after, p.after]))?
            + offset;
        if plan
            .targets
            .insert(format!("pause:{point}"), p.ms.into())
            .is_some_and(|old| old != f64::from(p.ms))
        {
            return Err(Failure {
                range: Some([p.after, p.after]),
                ..error(Inapplicable, ManualConflict)
            });
        }
        // No blind insertion. K5 must measure a safe residual first.
        plan.provenance.insert("axis:pause".into(), "timing".into());
    }
    for axis in req.style.required {
        if !matches!(
            plan.provenance
                .get(&format!("axis:{axis}"))
                .map(String::as_str),
            Some("native" | "markup" | "timing" | "rank_only")
        ) {
            return Err(error(Inapplicable, UnsupportedMode));
        }
    }
    Ok(())
}

pub fn compile(req: Input<'_>) -> Result<Compiled<'_>> {
    compile_inner(&req).map_err(|e| Failure {
        block_id: Some(req.snapshot.block_id),
        ..e
    })
}

fn compile_inner<'a>(req: &Input<'a>) -> Result<Compiled<'a>> {
    let engine = validate(req)?;
    if req.id.trim().is_empty() {
        return Err(error(Invalid, MissingSource));
    }
    let mut plan = PerformancePlan {
        schema: Version,
        id: req.id.into(),
        route: req.route,
        snapshot: req.snapshot.clone(),
        engine: req.engine.into(),
        voice_id: req.voice.into(),
        voice_kind: req.kind,
        adapter_version: req.version.into(),
        reference_policy: None,
        range_map: req.projection.map.clone(),
        sample: None,
        conversion: None,
        commands: vec![],
        targets: BTreeMap::new(),
        constraints: req
            .style
            .author_locks
            .iter()
            .map(|s| s.to_string())
            .collect(),
        losses: vec![],
        provenance: BTreeMap::new(),
    };
    if req.synthesis == Evidence::Trial {
        plan.losses.push("synthesis:unverified_trial".into())
    }
    let state = resolve(req, &mut plan)?;
    let mut out = Compiled {
        plan,
        text: req.projection.engine.clone(),
        instruction: None,
        clip: None,
        speed: None,
    };
    controls(req, &state, &engine, &mut out)?;
    anchors(req, &state, &mut out)?;
    out.clip = choose(req, &engine, &mut out.plan, state.revision)?;
    out.plan
        .check(state.sample.and(req.style.sample))
        .map_err(|s| error(s, IncompatibleRecipe))?;
    Ok(out)
}

#[derive(Debug, PartialEq)]
pub enum Freshness {
    Identical,
    Reevaluate,
}

/// A09: compare to current immutable facts under the project revision check.
/// Do not reselect clips or run recognition. Current must use the actual
/// submitted slice/hash, effective instruction and submitted text hash.
/// Compare accepted style IDs, not mutable display labels. Handle own newly
/// written candidate/revision before calling this function. Reevaluate means
/// retain WAV but invalidate the old comparison/approval and recompute QC.
pub fn revalidate(plan: &PerformancePlan, current: &PerformancePlan) -> Result<Freshness> {
    let a = &plan.snapshot;
    let b = &current.snapshot;
    let stale = |reason| Failure {
        block_id: Some(a.block_id.clone()),
        ..error(Stale, reason)
    };
    if a.neighbors_hash != b.neighbors_hash || a.transition.previous != b.transition.previous {
        return Err(stale(ChangedNeighbor));
    }
    if a.selected != b.selected {
        return Err(stale(ProtectedBlock));
    }
    if a.reading != b.reading
        || a.references != b.references
        || plan.reference_policy != current.reference_policy
        || ["clip", "transcript_hash", "sample_hash", "sample_revision"]
            .iter()
            .any(|k| plan.provenance.get(*k) != current.provenance.get(*k))
    {
        return Err(stale(StaleSource));
    }
    if plan.conversion != current.conversion
        || a != b
        || plan.route != current.route
        || plan.engine != current.engine
        || plan.adapter_version != current.adapter_version
        || plan.voice_kind != current.voice_kind
        || plan.voice_id != current.voice_id
        || plan.commands != current.commands
        || plan.range_map != current.range_map
        || plan.sample != current.sample
        || plan.constraints != current.constraints
        || plan.provenance.get("style_rev") != current.provenance.get("style_rev")
        || plan
            .targets
            .iter()
            .filter(|(k, _)| k.starts_with("pause:"))
            .ne(current
                .targets
                .iter()
                .filter(|(k, _)| k.starts_with("pause:")))
    {
        return Err(stale(IncompatibleRecipe));
    }
    Ok(
        if plan.targets == current.targets && plan.losses == current.losses {
            Freshness::Identical
        } else {
            Freshness::Reevaluate
        },
    )
}

#[cfg(test)]
#[path = "compile_tests.rs"]
mod tests;
