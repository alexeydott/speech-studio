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
    pub state: crate::performance::scenes::State,
    pub scene: Option<String>,
}

type SceneRows = std::collections::HashMap<String, crate::performance::scenes::Row>;

fn has_scenes(p: &SpeechProject) -> bool {
    p.performance
        .as_ref()
        .into_iter()
        .flat_map(|p| p.scenes.iter().flatten())
        .next()
        .is_some()
}

fn scene_view(p: &SpeechProject, chapter: &str) -> Option<crate::performance::scenes::Preview> {
    use crate::performance::scenes;
    crate::speech::scene_persistence::read(p, "acting", chapter, 0, |input| {
        let confirmed = input
            .current
            .iter()
            .filter(|s| s.origin == Origin::User)
            .cloned()
            .collect::<Vec<_>>();
        scenes::preview(input, &confirmed)
    })
    .ok()
}

fn base_context<'a>(character: &'a CharacterProfile, b: Option<&BlockBinding>) -> Context<'a> {
    Context {
        character,
        state: crate::performance::scenes::State {
            mood: None,
            style: b
                .and_then(|b| b.style_rev.clone())
                .or_else(|| character.default_style_rev.clone()),
            from_style: None,
            source: None,
            fraction: 1.,
            reset: false,
            transition: None,
        },
        scene: None,
    }
}

fn apply_row<'a>(
    mut context: Context<'a>,
    row: Option<&crate::performance::scenes::Row>,
) -> Option<Context<'a>> {
    if let Some(row) = row {
        if row.character_id != context.character.id {
            return None;
        }
        context.scene = Some(row.scene_id.clone());
        context.state = row.state.clone();
    }
    Some(context)
}

pub(in crate::speech) fn context<'a>(p: &'a SpeechProject, b: &Block) -> Option<Context<'a>> {
    let character = p
        .performance
        .as_ref()?
        .characters
        .as_ref()?
        .iter()
        .find(|c| c.speaker == b.speaker)?;
    let ctx = base_context(character, binding(p, b));
    if !has_scenes(p) {
        return Some(ctx);
    }
    let chapter = p
        .chapters
        .iter()
        .find(|c| c.blocks.iter().any(|x| x.id == b.id))?;
    apply_row(
        ctx,
        scene_view(p, &chapter.id)?
            .rows()
            .iter()
            .find(|r| r.block_id == b.id),
    )
}

/// Scratch index for one immutable walk. No persisted/cross-request cache or
/// lock; an invalid chapter is also memoized and remains fail-closed.
pub(in crate::speech) struct KeyIndex<'a> {
    project: &'a SpeechProject,
    bindings: std::collections::HashMap<&'a str, &'a BlockBinding>,
    roles: std::collections::HashMap<&'a str, &'a CharacterProfile>,
    chapters: Option<std::collections::HashMap<&'a str, &'a str>>,
    #[cfg(test)]
    evaluations: std::cell::Cell<usize>,
    rows: std::cell::RefCell<std::collections::HashMap<&'a str, Option<SceneRows>>>,
}
impl<'a> KeyIndex<'a> {
    pub(in crate::speech) fn new(project: &'a SpeechProject) -> Option<Self> {
        let section = project.performance.as_ref()?;
        let bindings: std::collections::HashMap<_, _> = section
            .bindings
            .iter()
            .flatten()
            .filter(|b| b.mode != Mode::Off)
            .map(|b| (b.block_id.as_str(), b))
            .collect();
        if bindings.is_empty() {
            return None;
        }
        Some(Self {
            project,
            bindings,
            roles: section
                .characters
                .iter()
                .flatten()
                .map(|r| (r.speaker.as_str(), r))
                .collect(),
            chapters: has_scenes(project).then(|| {
                project
                    .chapters
                    .iter()
                    .flat_map(|c| c.blocks.iter().map(move |b| (b.id.as_str(), c.id.as_str())))
                    .collect()
            }),
            #[cfg(test)]
            evaluations: std::cell::Cell::new(0),
            rows: Default::default(),
        })
    }
    pub(in crate::speech) fn binding(&self, b: &Block) -> Option<&'a BlockBinding> {
        self.bindings.get(b.id.as_str()).copied()
    }
    fn context(&self, b: &Block) -> Option<Context<'a>> {
        let ctx = base_context(
            self.roles.get(b.speaker.as_str()).copied()?,
            self.binding(b),
        );
        let Some(chapters) = &self.chapters else {
            return Some(ctx);
        };
        let ch = *chapters.get(b.id.as_str())?;
        let mut rows = self.rows.borrow_mut();
        let views = rows
            .entry(ch)
            .or_insert_with(|| {
                #[cfg(test)]
                self.evaluations.set(self.evaluations.get() + 1);
                scene_view(self.project, ch).map(|view| {
                    view.rows()
                        .iter()
                        .map(|r| (r.block_id.clone(), r.clone()))
                        .collect()
                })
            })
            .as_ref()?;
        apply_row(ctx, views.get(&b.id))
    }
}

fn indexed_binding<'a>(
    p: &'a SpeechProject,
    b: &Block,
    index: Option<&KeyIndex<'a>>,
) -> Option<&'a BlockBinding> {
    match index {
        Some(i) => i.binding(b),
        None => binding(p, b),
    }
}
fn indexed_context<'a>(
    p: &'a SpeechProject,
    b: &Block,
    index: Option<&KeyIndex<'a>>,
) -> Option<Context<'a>> {
    match index {
        Some(i) => i.context(b),
        None => context(p, b),
    }
}

pub(in crate::speech) fn frozen<'a>(
    p: &'a SpeechProject,
    id: &str,
    n: u32,
) -> Option<&'a PerformancePlan> {
    frozen_with_meta(p,id,n).map(|(plan,_)|plan)
}
pub(in crate::speech) fn frozen_with_meta<'a>(p:&'a SpeechProject,id:&str,n:u32)
    ->Option<(&'a PerformancePlan,&'a crate::performance::types::TakePerformance)> {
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
        .map(|plan|(plan,recipe))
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

pub(super) fn compatible_indexed<'p>(
    p: &'p SpeechProject,
    (left, take): Source<'_>,
    right: &Block,
    drama: bool,
    index: Option<&KeyIndex<'p>>,
) -> bool {
    fn test<'p>(
        p: &'p SpeechProject,
        (left, take): Source<'_>,
        right: &Block,
        drama: bool,
        index: Option<&KeyIndex<'p>>,
    ) -> Option<bool> {
        let a = indexed_context(p, left, index)?;
        let b = indexed_context(p, right, index)?;
        let plan = frozen(p, &left.id, take.n)?;
        let past = &plan.snapshot;
        let l = indexed_binding(p, left, index)?;
        let r = indexed_binding(p, right, index)?;
        let review_only = crate::speech::acting::language::review_only;
        if l.language_plan.as_ref().is_some_and(review_only)
            || r.language_plan.as_ref().is_some_and(review_only)
        {
            return Some(false);
        }
        let text = p.reading_text(&past.reading.selected).ok()?;
        let (from, profile) = boundary(&past.language_plan, text.chars().count() as u32, true)?;
        let (to, next) = boundary(r.language_plan.as_ref()?, 0, false)?;
        Some(
            a.character.id == b.character.id
                && a.state.style == b.state.style
                && a.state.mood == b.state.mood
                && a.state.source == b.state.source
                && a.state.fraction == b.state.fraction
                && a.state.transition == b.state.transition
                && a.scene == b.scene
                && plan
                    .provenance
                    .get("character")
                    .is_some_and(|id| *id == b.character.id)
                && plan.provenance.get("scene") == b.scene.as_ref()
                && plan.provenance.get("mood") == b.state.mood.as_ref()
                && plan.provenance.get("epoch") == b.state.source.as_ref()
                && plan.provenance.get("scene_fraction") == Some(&b.state.fraction.to_string())
                && plan.provenance.get("style_rev") == b.state.style.as_ref()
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
    test(p, (left, take), right, drama, index) == Some(true)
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
    continuation_from(p, b, left, None)
}

pub(super) fn continuation_from<'a>(
    p: &'a SpeechProject,
    b: &Block,
    left: &'a Block,
    index: Option<&KeyIndex<'a>>,
) -> Option<Source<'a>> {
    if b.hidden || b.own_ref.is_some() || p.engine_of(b) != "higgs" {
        return None;
    }
    let (_, src) = super::recorded_source(p, left)?;
    compatible_indexed(p, src, b, false, index).then_some(src)
}
pub(in crate::speech) fn annotate(c: &Context<'_>, plan: &mut PerformancePlan) {
    plan.provenance
        .insert("scene_fraction".into(), c.state.fraction.to_string());
    for (k, v) in [
        ("character", Some(c.character.id.as_str())),
        ("scene", c.scene.as_deref()),
        ("mood", c.state.mood.as_deref()),
        ("epoch", c.state.source.as_deref()),
    ] {
        if let Some(v) = v {
            plan.provenance.insert(k.into(), v.into());
        }
    }
}

/// K6 freshness is an input policy, not the concrete seed or ranking targets.
pub(super) fn update_key<'p>(
    h: &mut blake3::Hasher,
    p: &'p SpeechProject,
    b: &Block,
    src: Option<Source<'_>>,
    index: Option<&KeyIndex<'p>>,
) {
    let Some(binding) = indexed_binding(p, b, index) else {
        return;
    };
    let l = binding.language_plan.as_ref();
    let ctx = indexed_context(p, b, index);
    let style = ctx.as_ref().map(|c| (&c.state.style, c.state.fraction));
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

#[cfg(test)]
mod key_index_tests {
    use super::*;
    use crate::performance::types::Performance;
    use serde_json::json;
    #[test]
    fn long_chapter_key_walk_evaluates_each_scene_once_and_matches_direct_keys() {
        let mut p =
            super::super::from_lines("Book", &vec!["Synthetic line."; 5000].join("\n"), "A");
        let ch = &p.chapters[0];
        let mut perf: Performance = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/performance-v1/example.json"
        )))
        .unwrap();
        let mut b = perf.bindings.take().unwrap().remove(0);
        b.language_plan = None;
        b.reading = None;
        b.sample = None;
        b.style_rev = None;
        perf.bindings = Some(
            ch.blocks
                .iter()
                .map(|line| {
                    let mut b = b.clone();
                    b.block_id = line.id.clone();
                    b
                })
                .collect(),
        );
        perf.samples = None;
        perf.plans = None;
        perf.takes = None;
        perf.scenes=Some(vec![serde_json::from_value(json!({
            "id":"scene","chapter":ch.id,"firstBlock":ch.blocks.first().unwrap().id,
            "lastBlock":ch.blocks.last().unwrap().id,"participants":["a"],"addressees":[],
            "intent":"read","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"
        })).unwrap()]);
        p.performance = Some(perf);
        assert_eq!(p.blocks().count(), 5000);
        let index = KeyIndex::new(&p).unwrap();
        fn key<'p>(p: &'p SpeechProject, b: &Block, index: Option<&KeyIndex<'p>>) -> String {
            super::super::indexed_key(
                p, b, super::super::SynthesisInputs { voice_tag: "voice", engine: "engine", ref_limit: 4., prep: "prep" }, None, false, false, index,
            )
        }
        let keys: Vec<_> = p.blocks().map(|b| key(&p, b, Some(&index))).collect();
        assert_eq!(index.evaluations.get(), 1);
        for (n, b) in p.blocks().enumerate().step_by(1301) {
            assert_eq!(
                keys[n],
                super::super::synth_key(&p, b, "voice", "engine", 4., "prep")
            );
            assert!(index.context(b).is_some());
        }
        let mut next = p.clone();
        let first = next.chapters[0].blocks[0].id.clone();
        next.performance.as_mut().unwrap().scenes.as_mut().unwrap()[0].changes.push(
            serde_json::from_value(json!({"blockId":first,"characterId":"a","moodId":"calm","reset":false,"origin":"user"})).unwrap());
        next.performance
            .as_mut()
            .unwrap()
            .characters
            .as_mut()
            .unwrap()[0]
            .moods
            .insert("calm".into(), "contrasting@1".into());
        let fresh = KeyIndex::new(&next).unwrap();
        let b = &next.chapters[0].blocks[1];
        assert_ne!(keys[1], key(&next, b, Some(&fresh)));
        assert_eq!(fresh.evaluations.get(), 1);
        drop(index);
        p.performance = None;
        assert!(KeyIndex::new(&p).is_none());
        let b = &p.chapters[0].blocks[0];
        assert_eq!(
            super::super::synth_key(&p, b, "voice", "engine", 4., "prep"),
            key(&p, b, None)
        );
    }
}
