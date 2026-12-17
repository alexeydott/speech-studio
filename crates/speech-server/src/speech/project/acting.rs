//! One predicate for direct, indexed, preview and live-link resolution.
//! Never use mutable labels as proof of a previous take's recipe.
use super::{Block, Source, SpeechProject};
use crate::performance::types::{
    BlockBinding, CharacterProfile, LanguagePlan, Mode, Origin, PerformancePlan, ReadingProfile,
    Source as Input,
};

pub(in crate::speech) fn binding<'a>(p: &'a SpeechProject, b: &Block) -> Option<&'a BlockBinding> {
    p.performance
        .as_ref()?
        .bindings
        .as_ref()?
        .iter()
        .find(|x| x.block_id == b.id && x.mode != Mode::Off)
}

pub(in crate::speech) struct Context<'a> {
    pub character: &'a CharacterProfile,
    pub mood: Option<&'a str>,
    pub scene: Option<&'a str>,
    pub style: Option<&'a str>,
    epoch: Option<&'a str>,
}

pub(in crate::speech) fn context<'a>(p: &'a SpeechProject, b: &Block) -> Option<Context<'a>> {
    let perf = p.performance.as_ref()?;
    let character = perf
        .characters
        .as_ref()?
        .iter()
        .find(|c| c.speaker == b.speaker)?;
    let chapter = p
        .chapters
        .iter()
        .find(|c| c.blocks.iter().any(|x| x.id == b.id))?;
    let at = |id: &str| chapter.blocks.iter().position(|x| x.id == id);
    let i = at(&b.id)?;
    let mut scenes = perf.scenes.iter().flatten().filter(|s| {
        s.origin != Origin::Proposed
            && s.chapter == chapter.id
            && at(&s.first_block).is_some_and(|j| j <= i)
            && at(&s.last_block).is_some_and(|j| i <= j)
    });
    let mut mood = None;
    let mut epoch = None;
    let scene = scenes.next();
    if scenes.next().is_some() {
        return None;
    }
    if let Some(s) = scene {
        for change in &s.changes {
            if change.origin == Origin::Proposed
                || change.character_id != character.id
                || at(&change.block_id)? > i
            {
                continue;
            }
            if change.reset || change.mood_id.as_deref() != mood {
                epoch = Some(change.block_id.as_str());
            }
            mood = change.mood_id.as_deref();
        }
    }
    let style = binding(p, b)
        .and_then(|x| x.style_rev.as_deref())
        .or_else(|| mood.and_then(|m| character.moods.get(m).map(String::as_str)))
        .or(character.default_style_rev.as_deref());
    Some(Context {
        character,
        mood,
        scene: scene.map(|s| s.id.as_str()),
        style,
        epoch,
    })
}

pub(in crate::speech) fn frozen<'a>(
    p: &'a SpeechProject,
    id: &str,
    n: u32,
) -> Option<&'a PerformancePlan> {
    let perf = p.performance.as_ref()?;
    let recipe = perf
        .takes
        .as_ref()?
        .iter()
        .find(|t| t.block_id == id && t.take == n)?;
    perf.plans
        .as_ref()?
        .iter()
        .find(|plan| plan.id == recipe.plan_id && plan.snapshot.block_id == id)
}
pub(in crate::speech) fn boundary(
    l: &LanguagePlan,
    len: u32,
    end: bool,
) -> Option<(&str, &ReadingProfile)> {
    let i = if end { len.checked_sub(1)? } else { 0 };
    let lang = l.speech_at(i);
    if matches!(lang.effective.as_str(), "" | "und" | "auto") {
        return None;
    }
    let profile = l
        .segments
        .iter()
        .find(|s| s.from <= i && i < s.to)
        .map_or(&l.profile, |s| &s.profile);
    Some((&lang.effective, profile))
}

pub(super) fn compatible(
    p: &SpeechProject,
    (left, take): Source<'_>,
    right: &Block,
    drama: bool,
) -> bool {
    fn test(
        p: &SpeechProject,
        (left, take): Source<'_>,
        right: &Block,
        drama: bool,
    ) -> Option<bool> {
        let a = context(p, left)?;
        let b = context(p, right)?;
        let plan = frozen(p, &left.id, take.n)?;
        let past = &plan.snapshot;
        let l = binding(p, left)?;
        let r = binding(p, right)?;
        let text = p.reading_text(&past.reading.selected).ok()?;
        let (from, profile) = boundary(&past.language_plan, text.chars().count() as u32, true)?;
        let (to, next) = boundary(r.language_plan.as_ref()?, 0, false)?;
        Some(
            a.character.id == b.character.id
                && a.style == b.style
                && a.mood == b.mood
                && a.epoch == b.epoch
                && a.scene == b.scene
                && plan
                    .provenance
                    .get("character")
                    .is_some_and(|id| *id == b.character.id)
                && plan.provenance.get("scene").map(String::as_str) == b.scene
                && plan.provenance.get("mood").map(String::as_str) == b.mood
                && plan.provenance.get("epoch").map(String::as_str) == b.epoch
                && plan.provenance.get("style_rev").map(String::as_str) == b.style
                && from == to
                && profile.id == next.id
                && profile.version == next.version
                && l.reading.as_ref() == Some(&past.reading)
                && l.language_plan.as_ref() == Some(&past.language_plan)
                && p.reading_text(&past.reading.original).ok()? == left.text
                && plan.engine == p.engine_of(right)
                && plan.engine == p.engine_of(left)
                && p.voice_of(right).as_ref() == Some(&plan.voice_id)
                && p.voice_of(left) == p.voice_of(right)
                && take.voice == plan.voice_id
                && take.source == "acting"
                && take.cut.is_none()
                && take.alignment.is_none()
                && !take.spoken.trim().is_empty()
                && take.flawed.is_empty()
                && take.qc.as_ref().is_none_or(|q| q.ok())
                && past.transition.source == Input::Library
                && (drama || left.pinned == Some(take.n) || left.approved_take == Some(take.n)),
        )
    }
    test(p, (left, take), right, drama) == Some(true)
}

pub(super) fn continuation<'a>(p: &'a SpeechProject, b: &Block) -> Option<Source<'a>> {
    if b.hidden || b.own_ref.is_some() || p.engine_of(b) != "higgs" {
        return None;
    }
    let chapter = p
        .chapters
        .iter()
        .find(|c| c.blocks.iter().any(|x| x.id == b.id))?;
    let mut prev = chapter.blocks.iter().rev();
    prev.find(|x| x.id == b.id)?;
    // Do not search through a same-role language/mood break for an older anchor.
    let left = prev.find(|x| !x.hidden && x.speaker == b.speaker)?;
    let (_, src) = super::recorded_source(p, left)?;
    compatible(p, src, b, false).then_some(src)
}

pub(in crate::speech) fn annotate(c: &Context<'_>, plan: &mut PerformancePlan) {
    for (k, v) in [
        ("character", Some(c.character.id.as_str())),
        ("scene", c.scene),
        ("mood", c.mood),
        ("epoch", c.epoch),
    ] {
        if let Some(v) = v {
            plan.provenance.insert(k.into(), v.into());
        }
    }
}

/// K6 freshness is an input policy, not the concrete seed or ranking targets.
pub(super) fn update_key(
    h: &mut blake3::Hasher,
    p: &SpeechProject,
    b: &Block,
    src: Option<Source<'_>>,
) {
    let Some(binding) = binding(p, b) else { return };
    let l = binding.language_plan.as_ref();
    let ctx = context(p, b);
    let style = ctx.as_ref().and_then(|c| c.style);
    let controls = binding
        .axes
        .iter()
        .flat_map(|a| a.iter())
        .filter(|(axis, _)| axis.contains(':') || *axis == "pace_ratio")
        .collect::<Vec<_>>();
    let previous = src.map(|(prev, t)| (&prev.id, t.n, &t.key, t.cut, &t.spoken));
    let spoken = l.map(|l| {
        (
            &l.speech_lang,
            &l.profile.pronunciation,
            l.segments
                .iter()
                .map(|s| (s.from, s.to, &s.speech_lang, &s.profile.pronunciation))
                .collect::<Vec<_>>(),
        )
    });
    let data = (
        style,
        spoken,
        &binding.reading,
        binding.reference_mode,
        &binding.intent,
        binding.intensity,
        controls,
        &binding.locks,
        previous,
    );
    h.update(b"acting-v1\x1f");
    h.update(&serde_json::to_vec(&data).expect("serializable acting binding"));
}
