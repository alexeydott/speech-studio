//! Selected, resumable review of accepted chapter bindings. A batch is not a
//! partially authorized series of render jobs: it can authorize only its next
//! reviewed K7 ticket, then the caller must review the new durable revision.
use super::{
    project::{Block, SpeechProject, Take},
    scene_persistence, storage,
};
use crate::performance::{
    scenes::{self, ChapterInput, Link},
    types::{digest, BlockBinding, Mode, PerformancePlan, Qc, Route, Status, TakePerformance},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) const MAX_SELECTED: usize = 256;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Blocked {
    Hidden,
    OutsideScene,
    NoAcceptedBinding,
    Manual,
    Protected,
    BeforeResume,
    NeedsFreshRecipe,
    BrokenLink,
    UnsupportedRoute,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum State {
    Blocked {
        reason: Blocked,
    },
    Current {
        take: u32,
        qc: Qc,
    },
    Ready {
        plan_id: String,
        losses: Vec<String>,
        cost: u32,
    },
}
impl From<Blocked> for State {
    fn from(reason: Blocked) -> Self {
        Self::Blocked { reason }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub block_id: String,
    pub stale_history: bool,
    pub outcome: State,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Batch {
    pub revision: u64,
    pub chapter_id: String,
    pub rows: Vec<Entry>,
    review_key: String,
    scope_key: String,
    recipes: BTreeMap<String, String>,
}

/// Produced only by trusted calling code from the exact current A09 Prepared
/// input. A loss, paid call count or compile status is not supplied by the UI.
pub(crate) struct Goal<'a> {
    pub plan: &'a PerformancePlan,
    pub binding: &'a BlockBinding,
    pub cost: u32,
}
pub(crate) struct Next<'a> {
    pub block_id: &'a str,
    pub plan_id: &'a str,
    pub losses: &'a [String],
    pub cost: u32,
}
impl Batch {
    #[cfg(test)]
    pub(crate) fn synthetic(revision: u64, rows: Vec<Entry>) -> Self {
        let recipes = rows
            .iter()
            .map(|r| (r.block_id.clone(), format!("recipe:{}", r.block_id)))
            .collect();
        Self {
            revision,
            chapter_id: "chapter".into(),
            rows,
            review_key: String::new(),
            scope_key: "scope".into(),
            recipes,
        }
    }
    pub(crate) fn scope_key(&self) -> &str {
        &self.scope_key
    }
    pub(crate) fn recipe(&self, block: &str) -> Option<&str> {
        self.recipes.get(block).map(String::as_str)
    }
    /// Call with a newly reviewed batch from the same input. A match grants at
    /// most the next Ready row, not permission to skip ahead. Debit/dispatch
    /// through the existing K7 quota and one-use ticket owned by the caller.
    pub(crate) fn authorize<'a>(
        &'a self,
        fresh: &Batch,
        block: &str,
        losses: &[String],
    ) -> Result<Next<'a>, Status> {
        if self != fresh {
            return Err(Status::Stale);
        }
        let entry = self
            .rows
            .iter()
            .find(|r| matches!(r.outcome, State::Ready { .. }))
            .ok_or(Status::Inapplicable)?;
        let State::Ready {
            plan_id,
            losses: expected,
            cost,
        } = &entry.outcome
        else {
            unreachable!()
        };
        if entry.block_id != block || expected.as_slice() != losses {
            return Err(Status::Inapplicable);
        }
        Ok(Next {
            block_id: &entry.block_id,
            plan_id,
            losses: expected,
            cost: *cost,
        })
    }
}

fn hash(v: &impl Serialize) -> Result<String, Status> {
    Ok(digest(
        &serde_json::to_string(v).map_err(|_| Status::Invalid)?,
    ))
}

fn current(
    goal: &PerformancePlan,
    old: &PerformancePlan,
    meta: &TakePerformance,
    take: &Take,
    verify_file: &mut dyn FnMut(&Take) -> Option<String>,
) -> bool {
    let mut frozen = old.snapshot.clone();
    frozen.revision = goal.snapshot.revision;
    if frozen != goal.snapshot
        || old.engine != goal.engine
        || old.adapter_version != goal.adapter_version
        || old.voice_id != goal.voice_id
        || old.voice_kind != goal.voice_kind
        || old.route != goal.route
        || old.reference_policy != goal.reference_policy
        || old.sample != goal.sample
        || old.range_map != goal.range_map
        || old.commands != goal.commands
        || old.constraints != goal.constraints
        || old.losses != goal.losses
        || old.targets != goal.targets
        || !meta.reproducible
        || meta.evaluator_version != "k7-v1"
        || meta.reasons != goal.losses
        || meta.seed != Some(take.seed.to_string())
        || take.n == 0
        || take.source != "acting_candidate"
        || take.key != format!("audition:{}", old.id)
    {
        return false;
    }
    for k in ["input_key", "target_key", "model", "artifacts", "seed"] {
        if !goal.provenance.contains_key(k) || old.provenance.get(k) != goal.provenance.get(k) {
            return false;
        }
    }
    if old.provenance.get("target_key") != Some(&meta.target_key)
        || old.provenance.get("take") != hash(take).ok().as_ref()
    {
        return false;
    }
    let Some(expected) = old.provenance.get("output_sha256") else {
        return false;
    };
    verify_file(take).is_some_and(|actual| {
        &actual == expected
            && hash(&(&meta.render_key, &actual)).as_ref().ok() == Some(&meta.recipe_hash)
    })
}

fn prepared<'a>(
    input: &ChapterInput<'_>,
    project: &SpeechProject,
    selected: &[String],
    resume: Option<&str>,
    goals: &BTreeMap<&str, Goal<'a>>,
    mut verify_file: impl FnMut(&Take) -> Option<String>,
) -> Result<Batch, Status> {
    if selected.is_empty()
        || selected.len() > MAX_SELECTED
        || selected.iter().any(|id| id.trim().is_empty())
    {
        return Err(Status::Invalid);
    }
    let selected: BTreeSet<_> = {
        let unique: BTreeSet<_> = selected.iter().map(String::as_str).collect();
        if unique.len() != selected.len() {
            return Err(Status::Invalid);
        }
        unique
    };
    let view = scenes::preview(input, input.current)?;
    if let Some(id) = resume {
        view.resume(id)?;
    }
    let p = project.performance.as_ref().ok_or(Status::Inapplicable)?;
    let bindings: BTreeMap<_, _> = p
        .bindings
        .iter()
        .flatten()
        .map(|b| (b.block_id.as_str(), b))
        .collect();
    let plan_by_id: BTreeMap<_, _> = p
        .plans
        .iter()
        .flatten()
        .map(|v| (v.id.as_str(), v))
        .collect();
    let mut history: BTreeMap<&str, Vec<&TakePerformance>> = BTreeMap::new();
    for m in p
        .takes
        .iter()
        .flatten()
        .filter(|t| selected.contains(t.block_id.as_str()))
    {
        history.entry(&m.block_id).or_default().push(m);
    }
    let chapter = project
        .chapters
        .iter()
        .find(|c| c.id == input.id)
        .ok_or(Status::Stale)?;
    let by_id: BTreeMap<_, _> = chapter.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let known: BTreeMap<_, _> = view
        .rows()
        .iter()
        .map(|r| (r.block_id.as_str(), r))
        .collect();
    let mut after = resume.is_none();
    let mut entries = Vec::new();
    let mut evidence = Vec::new();
    let mut recipes = BTreeMap::new();
    for line in input.lines {
        if resume == Some(line.id) {
            after = true;
        }
        if !selected.contains(line.id) {
            continue;
        }
        let b = by_id.get(line.id).ok_or(Status::Stale)?;
        let met = history.get(line.id).map(Vec::as_slice).unwrap_or_default();
        let row = known.get(line.id).copied();
        let decide = || -> Option<Blocked> {
            if line.hidden {
                Some(Blocked::Hidden)
            } else if line.protected {
                Some(Blocked::Protected)
            } else if !after {
                Some(Blocked::BeforeResume)
            } else if row.is_none() {
                Some(Blocked::OutsideScene)
            } else if line.manual {
                Some(Blocked::Manual)
            } else if bindings.get(line.id).is_none_or(|p| p.mode == Mode::Off) {
                Some(Blocked::NoAcceptedBinding)
            } else if row.is_some_and(|r| !matches!(r.link, Link::Off | Link::NeedsRecipe)) {
                Some(Blocked::BrokenLink)
            } else {
                None
            }
        };
        let mut stale_history = false;
        let outcome = if let Some(reason) = decide() {
            reason.into()
        } else if let Some(g) = goals.get(line.id) {
            let binding = bindings[line.id];
            let mut authorized = binding.clone();
            if let (Some(original), Some(prepared)) = (&mut authorized.reading, &g.binding.reading)
            {
                original.prepared_digest = prepared.prepared_digest.clone();
            }
            if &authorized != g.binding {
                return Err(Status::Stale);
            }
            if g.plan.snapshot.project_id != input.project
                || g.plan.snapshot.block_id != line.id
                || g.plan.snapshot.revision != input.revision
                || binding.reading.as_ref().is_none_or(|r| {
                    let mut source = r.clone();
                    source.prepared_digest = g.plan.snapshot.reading.prepared_digest.clone();
                    source != g.plan.snapshot.reading
                })
                || binding.language_plan.as_ref() != Some(&g.plan.snapshot.language_plan)
                || !matches!(g.cost, 1 | 2)
            {
                return Err(Status::Stale);
            }
            evidence.push(hash(&(binding, g.plan, g.cost))?);
            let mut recipe = g.plan.clone();
            recipe.snapshot.revision = 0;
            recipe.id.clear();
            recipes.insert(line.id.to_owned(), hash(&(binding, recipe, g.cost))?);
            if g.plan.route != Route::TtsStyle
                || g.cost != 1
                || g.plan.provenance.contains_key("style_pair_mode")
            {
                State::from(Blocked::UnsupportedRoute)
            } else if row.is_some_and(|r| r.link == Link::NeedsRecipe)
                && (g.plan.snapshot.transition.unavailable.is_some()
                    || g.plan
                        .snapshot
                        .transition
                        .previous
                        .as_ref()
                        .map(|t| t.block.as_str())
                        != row.and_then(|r| r.previous_visible.as_deref()))
            {
                Blocked::BrokenLink.into()
            } else if let Some(m) = locate_current(g, met, b, &plan_by_id, &mut verify_file) {
                State::Current {
                    take: m.take,
                    qc: m.qc,
                }
            } else {
                stale_history = !met.is_empty();
                State::Ready {
                    plan_id: g.plan.id.clone(),
                    losses: g.plan.losses.clone(),
                    cost: g.cost,
                }
            }
        } else {
            stale_history = !met.is_empty();
            Blocked::NeedsFreshRecipe.into()
        };
        entries.push(Entry {
            block_id: line.id.into(),
            outcome,
            stale_history,
        });
    }
    if entries.len() != selected.len() {
        return Err(Status::Stale);
    }
    // Include accepted source, text/reading/language, states, ordered hidden
    // inputs, tempo and previous-neighbor changes in the bound review.
    let review_key = hash(&(input, &selected, resume, evidence, &entries))?;
    let scope_key = hash(&(
        input.project,
        input.id,
        input.lines,
        input.characters,
        input.marks,
        input.current,
    ))?;
    Ok(Batch {
        revision: input.revision,
        chapter_id: input.id.into(),
        rows: entries,
        review_key,
        scope_key,
        recipes,
    })
}

fn locate_current<'a>(
    goal: &Goal<'_>,
    meta: &[&'a TakePerformance],
    block: &Block,
    plans: &BTreeMap<&str, &PerformancePlan>,
    verify_file: &mut dyn FnMut(&Take) -> Option<String>,
) -> Option<&'a TakePerformance> {
    // A pair cannot be proven from a single arm. Retain its history, but no
    // automatic reuse or dispatch without an exact K7 two-arm waiter.
    if goal.cost != 1 {
        return None;
    }
    let takes: BTreeMap<_, _> = block.takes.iter().map(|t| (t.n, t)).collect();
    meta.iter()
        .copied()
        .filter(|t| {
            let Some(old) = plans.get(t.plan_id.as_str()) else {
                return false;
            };
            let Some(take) = takes.get(&t.take) else {
                return false;
            };
            current(goal.plan, old, t, take, verify_file)
        })
        .max_by_key(|t| t.take)
}

/// Never holds a writer across preparation; render admission must call again
/// with fresh goals before dispatch. A09 must recheck at execution/publication.
pub(crate) fn review<'a>(
    workspace: &Path,
    pid: &str,
    chapter: &str,
    expected: u64,
    selected: &[String],
    resume: Option<&str>,
    goals: &BTreeMap<&str, Goal<'a>>,
    verify_file: impl FnMut(&Take) -> Option<String>,
) -> Result<Batch, scene_persistence::SceneError> {
    let (p, rev) = storage::load_with_revision(workspace, pid)
        .map_err(scene_persistence::SceneError::Storage)?;
    if rev != expected {
        return Err(Status::Stale.into());
    }
    scene_persistence::read(&p, pid, chapter, rev, |input| {
        prepared(input, &p, selected, resume, goals, verify_file)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::types::{Origin, Performance, ScenePlan};
    fn fixture(n: usize) -> (SpeechProject, PerformancePlan) {
        let mut p = super::super::project::from_lines("Book", &vec!["Слово."; n].join("\n"), "A");
        let mut perf: Performance = serde_json::from_str(include_str!(
            "../../../../contracts/performance-v1/example.json"
        ))
        .unwrap();
        let ch = &mut p.chapters[0];
        ch.id = "chapter".into();
        for (i, block) in ch.blocks.iter_mut().enumerate() {
            block.id = format!("b{}", i + 1);
        }
        let scene = ScenePlan {
            id: "scene".into(),
            chapter: ch.id.clone(),
            first_block: ch.blocks[0].id.clone(),
            last_block: ch.blocks[n - 1].id.clone(),
            participants: vec!["a".into()],
            addressees: vec![],
            intent: "test".into(),
            changes: vec![],
            tempo_marks: vec![],
            transitions: vec![],
            transition_details: None,
            reset: true,
            origin: Origin::User,
        };
        let mut plan = perf.plans.take().unwrap().remove(0);
        plan.id = "prepared".into();
        plan.route = Route::TtsStyle;
        plan.snapshot.project_id = "pid".into();
        plan.snapshot.revision = 7;
        plan.snapshot.block_id = "b3".into();
        let r = hash(&"unused").unwrap();
        let text = ch.blocks[2].text.clone();
        plan.snapshot.reading.original.digest = digest(&text);
        plan.snapshot.reading.selected = plan.snapshot.reading.original.clone();
        p.reading_revisions.insert(
            format!(
                "{}@{}",
                plan.snapshot.reading.selected.id, plan.snapshot.reading.selected.rev
            ),
            text,
        );
        plan.provenance = BTreeMap::from([
            ("target_key".into(), r.clone()),
            ("input_key".into(), r.clone()),
            ("model".into(), r.clone()),
            ("artifacts".into(), r),
            ("seed".into(), "42".into()),
        ]);
        let mut binding = perf.bindings.take().unwrap().remove(0);
        binding.block_id = "b3".into();
        binding.mode = Mode::Inherit;
        binding.locks = None;
        binding.focus = None;
        binding.pauses = None;
        binding.sample = None;
        binding.reading = Some(plan.snapshot.reading.clone());
        binding.language_plan = Some(plan.snapshot.language_plan.clone());
        perf.bindings = Some(vec![binding]);
        perf.samples = None;
        perf.scenes = Some(vec![scene]);
        perf.takes = None;
        p.performance = Some(perf);
        (p, plan)
    }
    fn run(
        p: &SpeechProject,
        plan: &PerformancePlan,
        rev: u64,
        selected: &[String],
        resume: Option<&str>,
        verify: impl FnMut(&Take) -> Option<String>,
    ) -> Result<Batch, scene_persistence::SceneError> {
        let goals = BTreeMap::from([(
            "b3",
            Goal {
                plan,
                binding: &p.performance.as_ref().unwrap().bindings.as_ref().unwrap()[0],
                cost: 1,
            },
        )]);
        scene_persistence::read(p, "pid", "chapter", rev, |input| {
            prepared(input, p, selected, resume, &goals, verify)
        })
    }
    fn ids(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn resume_keeps_scope_and_protection_across_reopen() {
        let (mut p, plan) = fixture(6);
        p.chapters[0].blocks[3].hidden = true;
        p.chapters[0].blocks[4].review = "approved".into();
        p.chapters[0].blocks[5].direction = "Keep author cue".into();
        let want = ids(&["b6", "b3", "b1", "b5", "b4"]);
        let batch = run(&p, &plan, 7, &want, Some("b3"), |_| {
            panic!("no file to hash")
        })
        .unwrap();
        assert_eq!(
            batch
                .rows
                .iter()
                .map(|r| r.block_id.as_str())
                .collect::<Vec<_>>(),
            ["b1", "b3", "b4", "b5", "b6"]
        );
        assert_eq!(batch.rows[0].outcome, Blocked::BeforeResume.into());
        assert_eq!(batch.rows[2].outcome, Blocked::Hidden.into());
        assert_eq!(batch.rows[3].outcome, Blocked::Protected.into());
        assert_eq!(batch.rows[4].outcome, Blocked::Manual.into());
        let reopened = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        let fresh = run(&reopened, &plan, 7, &want, Some("b3"), |_| None).unwrap();
        assert_eq!(batch, fresh);
        let next = batch.authorize(&fresh, "b3", &plan.losses).unwrap();
        assert_eq!(
            (next.block_id, next.plan_id, next.cost),
            ("b3", "prepared", 1)
        );
        assert_eq!(next.losses, plan.losses);
        assert!(matches!(
            batch.authorize(&fresh, "b4", &plan.losses),
            Err(Status::Inapplicable)
        ));
        assert!(matches!(
            batch.authorize(&fresh, "b3", &ids(&["unexpected"])),
            Err(Status::Inapplicable)
        ));
        p.chapters[0].blocks[1].text = "Changed context".into();
        let fresh = run(&p, &plan, 7, &want, Some("b3"), |_| None).unwrap();
        assert!(matches!(
            batch.authorize(&fresh, "b3", &plan.losses),
            Err(Status::Stale)
        ));
        assert!(run(&p, &plan, 7, &want, Some("b4"), |_| None).is_err());
        assert!(run(&p, &plan, 7, &ids(&["b7"]), None, |_| None).is_err());
    }

    #[test]
    fn verified_existing_candidate_is_not_redone_even_if_qc_is_unavailable() {
        let (mut p, mut goal) = fixture(6);
        let mut old = goal.clone();
        old.id = "persisted".into();
        old.snapshot.revision = 6;
        let mut take = Take {
            n: 4,
            key: "audition:persisted".into(),
            source: "acting_candidate".into(),
            seed: 42,
            ..Default::default()
        };
        take.text = p.chapters[0].blocks[2].text.clone();
        let output = digest("fake test audio");
        old.provenance
            .insert("output_sha256".into(), output.clone());
        old.provenance.insert("take".into(), hash(&take).unwrap());
        let render_key = digest("test-render");
        let mut meta: TakePerformance = serde_json::from_str::<Performance>(include_str!(
            "../../../../contracts/performance-v1/example.json"
        ))
        .unwrap()
        .takes
        .unwrap()
        .remove(0);
        meta.plan_id = old.id.clone();
        meta.block_id = "b3".into();
        meta.take = 4;
        meta.seed = Some("42".into());
        meta.recipe_hash = hash(&(&render_key, &output)).unwrap();
        meta.render_key = render_key;
        meta.target_key = goal.provenance["target_key"].clone();
        meta.reasons = goal.losses.clone();
        meta.qc = Qc::Unavailable;
        meta.reproducible = true;
        meta.evaluator_version = "k7-v1".into();
        p.chapters[0].blocks[2].takes.push(take);
        p.performance.as_mut().unwrap().plans = Some(vec![old]);
        p.performance.as_mut().unwrap().takes = Some(vec![meta]);
        let want = ids(&["b3"]);
        let good = run(&p, &goal, 7, &want, None, |_| Some(output.clone())).unwrap();
        assert_eq!(
            good.rows[0].outcome,
            State::Current {
                take: 4,
                qc: Qc::Unavailable
            }
        );
        let fault = run(&p, &goal, 7, &want, None, |_| Some(digest("edited file"))).unwrap();
        assert!(fault.rows[0].stale_history);
        goal.snapshot.neighbors_hash = digest("different neighbor");
        let stale = run(&p, &goal, 7, &want, None, |_| {
            panic!("dependencies changed before file hash")
        })
        .unwrap();
        assert!(stale.rows[0].stale_history);
        assert!(matches!(stale.rows[0].outcome, State::Ready { .. }));
        assert_eq!(p.chapters[0].blocks[2].takes.len(), 1);
    }

    #[test]
    fn long_book_review_is_bounded_and_never_selects_unasked_rows() {
        let (p, plan) = fixture(5000);
        let batch = run(&p, &plan, 7, &ids(&["b4500", "b3"]), Some("b3"), |_| None).unwrap();
        assert_eq!(batch.rows.len(), 2);
        assert_eq!(batch.rows[1].outcome, Blocked::NoAcceptedBinding.into());
        let huge: Vec<_> = (1..=MAX_SELECTED + 1).map(|i| format!("b{i}")).collect();
        assert!(matches!(
            run(&p, &plan, 7, &huge, None, |_| None),
            Err(scene_persistence::SceneError::Plan(Status::Invalid))
        ));
        assert!(run(&p, &plan, 7, &ids(&["b3", "b3"]), None, |_| None).is_err());
    }
}
