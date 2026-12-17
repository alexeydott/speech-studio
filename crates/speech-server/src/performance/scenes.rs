//! Pure chapter planning. No I/O, no inference, no implicit changes to a project.
//! A local director may only return a Cue; never parse reading text as instructions.
use super::types::{
    digest, CharacterProfile, Focus, LanguagePlan, LanguageSource, Origin, Reading,
    SceneAction as Action, ScenePlan, SceneTransition, Status,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use Status::{Inapplicable, Invalid, Stale};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Dialogue,
    Narration,
    Aside,
    Thought,
    Unknown,
}

/// Resolved by the host from the same snapshot; role is NOT a voice or speaker name.
#[derive(Clone, Copy, Serialize)]
pub struct LineInput<'a> {
    pub id: &'a str,
    pub role: &'a str,
    pub part: Part,
    pub original: &'a str,
    pub selected: &'a str,
    pub reading: Option<&'a Reading>,
    pub languages: Option<&'a LanguagePlan>,
    pub hidden: bool,
    pub protected: bool,
    pub manual: bool,
    pub linked: bool,
    pub style_override: Option<&'a str>,
}

#[derive(Clone, Copy, Serialize)]
pub struct TempoInput<'a> {
    pub id: &'a str,
    pub chapter: &'a str,
    pub first: &'a str,
    pub last: &'a str,
    /// Digest of the entire existing Director mark, not a new rate instruction.
    pub fingerprint: &'a str,
}

#[derive(Serialize)]
pub struct ChapterInput<'a> {
    pub project: &'a str,
    pub revision: u64,
    pub id: &'a str,
    pub lines: &'a [LineInput<'a>],
    pub characters: &'a [CharacterProfile],
    pub marks: &'a [TempoInput<'a>],
    /// Existing user decisions for this chapter, used to guard replacement.
    pub current: &'a [ScenePlan],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Cue {
    pub block_id: String,
    pub character_id: String,
    pub context: String,
    pub revision: u64,
    pub language: String,
    pub evidence: Focus,
    pub action: Action,
    pub addressee: Option<String>,
    pub strength: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub mood: Option<String>,
    pub style: Option<String>,
    pub from_style: Option<String>,
    pub source: Option<String>,
    pub fraction: f64,
    pub reset: bool,
    pub transition: Option<SceneTransition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Off,
    NoNeighbor,
    SceneChanged,
    RoleChanged,
    StateChanged,
    UnknownLanguage,
    LanguageChanged,
    /// Not permission to render. A09 must verify the frozen take and all K5 constraints.
    NeedsRecipe,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub block_id: String,
    pub scene_id: String,
    pub character_id: String,
    pub part: Part,
    pub state: State,
    pub intent: String,
    pub protected: bool,
    pub manual: bool,
    pub link: Link,
    pub previous_visible: Option<String>,
    pub tempo_marks: Vec<String>,
    pub window: Vec<String>,
    pub context: String,
    pub suggestion: Option<Cue>,
}

/// Retain server-side. Never trust a plan posted back by a caller.
#[derive(Debug, Serialize)]
pub struct Preview {
    rows: Vec<Row>,
    snapshot: String,
    scenes: Vec<ScenePlan>,
}

fn hash(value: &impl Serialize) -> Result<String, Status> {
    Ok(digest(&serde_json::to_string(value).map_err(|_| Invalid)?))
}

fn valid_language(lang: &str) -> bool {
    !matches!(lang.trim(), "" | "auto" | "und" | "unknown")
}

fn language<'a>(line: &LineInput<'a>, offset: u32) -> Option<&'a str> {
    let lang = line.languages?.speech_at(offset);
    (lang.source != LanguageSource::Unknown && valid_language(&lang.effective))
        .then_some(lang.effective.as_str())
}

fn join(
    previous: Option<(&LineInput<'_>, Option<&Row>)>,
    line: &LineInput<'_>,
    scene: &str,
    state: &State,
) -> Link {
    if !line.linked {
        return Link::Off;
    }
    let Some((left, row)) = previous else {
        return Link::NoNeighbor;
    };
    let Some(row) = row.filter(|r| r.scene_id == scene) else {
        return Link::SceneChanged;
    };
    if left.role != line.role {
        return Link::RoleChanged;
    }
    if state.reset
        || state.style != row.state.style
        || state.mood != row.state.mood
        || state.fraction != row.state.fraction
        || state.source != row.state.source
    {
        return Link::StateChanged;
    }
    let Some(end) = left.selected.trim_end().chars().count().checked_sub(1) else {
        return Link::UnknownLanguage;
    };
    let Some(start) = line.selected.chars().position(|ch| !ch.is_whitespace()) else {
        return Link::UnknownLanguage;
    };
    let (Some(a), Some(b)) = (language(left, end as u32), language(line, start as u32)) else {
        return Link::UnknownLanguage;
    };
    if a != b {
        return Link::LanguageChanged;
    }
    Link::NeedsRecipe
}

fn validate_line(line: &LineInput<'_>) -> Result<(), Status> {
    if line.id.trim().is_empty() || line.selected.len() > u32::MAX as usize {
        return Err(Invalid);
    }
    if let Some(r) = line.reading {
        if digest(line.original) != r.original.digest || digest(line.selected) != r.selected.digest
        {
            return Err(Stale);
        }
        if (r.original != r.selected && !r.approved)
            || (r.requires_translation && r.original == r.selected)
        {
            return Err(Inapplicable);
        }
        if let Some(l) = line.languages {
            l.check(line.selected, r, &|_| true)?;
        }
    } else if line.original != line.selected || line.languages.is_some() {
        return Err(Stale);
    }
    Ok(())
}

fn suggest(line: &LineInput<'_>, context: &str, revision: u64) -> Option<Cue> {
    let text = line.selected.trim_end();
    let last = text.chars().next_back()?;
    let action = match last {
        '?' | '？' => Action::Ask,
        '!' | '！' => Action::Exclaim,
        '—' | '…' => Action::Interrupt,
        _ => return None,
    };
    let to = text.chars().count() as u32;
    Some(Cue {
        block_id: line.id.to_owned(),
        character_id: line.role.to_owned(),
        context: context.to_owned(),
        revision,
        language: language(line, to - 1)?.to_owned(),
        evidence: Focus {
            from: to - 1,
            to,
            expected: last.to_string(),
        },
        action,
        addressee: None,
        strength: 0.5,
    })
}

#[derive(Clone)]
struct Track<'a> {
    mood: Option<&'a str>,
    from_style: Option<String>,
    source: &'a str,
    reset: bool,
    step: u32,
    details: Option<&'a SceneTransition>,
    until: usize,
}

fn style(role: &CharacterProfile, mood: Option<&str>) -> Result<Option<String>, Status> {
    match mood {
        Some(m) => Ok(Some(role.moods.get(m).ok_or(Invalid)?.clone())),
        None => Ok(role.default_style_rev.clone()),
    }
}

fn unique(ids: &[String]) -> bool {
    ids.iter().all(|id| !id.trim().is_empty())
        && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
}

/// Scenes may cover a subrange. Hidden blocks do not advance a transition. A hidden
/// change anchor is a conflict, not an instruction to move a cue to the next line.
pub fn preview(input: &ChapterInput<'_>, scenes: &[ScenePlan]) -> Result<Preview, Status> {
    if input.project.trim().is_empty() || input.id.trim().is_empty() {
        return Err(Invalid);
    }
    let mut positions = BTreeMap::new();
    for (i, line) in input.lines.iter().enumerate() {
        if line.id.trim().is_empty() || positions.insert(line.id, i).is_some() {
            return Err(Invalid);
        }
    }
    let at = |id: &str| positions.get(id).copied().ok_or(Stale);
    let roles: BTreeMap<_, _> = input
        .characters
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let marks: BTreeMap<_, _> = input.marks.iter().map(|m| (m.id, m)).collect();
    if roles.len() != input.characters.len() || marks.len() != input.marks.len() {
        return Err(Invalid);
    }
    let mut ranges = Vec::new();
    let mut ids = BTreeSet::new();
    for scene in scenes {
        if scene.chapter != input.id
            || scene.id.trim().is_empty()
            || !ids.insert(&scene.id)
            || scene.intent.trim().is_empty()
            || !unique(&scene.participants)
            || !unique(&scene.addressees)
            || !unique(&scene.tempo_marks)
            || !unique(&scene.transitions)
            || scene
                .participants
                .iter()
                .chain(&scene.addressees)
                .any(|id| !roles.contains_key(id.as_str()))
        {
            return Err(Invalid);
        }
        // Proposed states are never part of the effective trajectory.
        if scene.origin != Origin::User {
            return Err(Inapplicable);
        }
        let first = at(&scene.first_block)?;
        let last = at(&scene.last_block)?;
        if last < first || input.lines[first].hidden || input.lines[last].hidden {
            return Err(Stale);
        }
        ranges.push((first, last, scene));
    }
    ranges.sort_by_key(|r| r.0);
    let ordered = ranges.iter().map(|(_, _, s)| (*s).clone()).collect();
    let mut prior_end = None;
    let mut tracks: BTreeMap<&str, Track<'_>> = BTreeMap::new();
    let mut rows: Vec<Row> = Vec::new();
    for (first, last, scene) in ranges {
        if prior_end.is_some_and(|end| first <= end) {
            return Err(Invalid);
        }
        let participants: BTreeSet<_> = scene.participants.iter().map(String::as_str).collect();
        if scene.reset {
            tracks.clear();
        } else {
            // Explicit carry is only meaningful from an adjacent, known scene.
            if prior_end != first.checked_sub(1) || first == 0 {
                return Err(Inapplicable);
            }
            tracks.retain(|id, t| participants.contains(id) && t.until == usize::MAX);
        }
        prior_end = Some(last);
        scene.check_transitions(|id| positions.get(id).copied())?;
        let mut details = BTreeMap::new();
        for d in scene.transition_details.iter().flatten() {
            if details.insert(d.block_id.as_str(), d).is_some() {
                return Err(Invalid);
            }
        }
        let mut changes = BTreeMap::new();
        let mut prev = None;
        for c in &scene.changes {
            let i = at(&c.block_id)?;
            if i < first
                || i > last
                || prev.is_some_and(|p| p >= i)
                || input.lines[i].role != c.character_id
                || !participants.contains(c.character_id.as_str())
                || c.reset == c.mood_id.is_some()
            {
                return Err(Invalid);
            }
            if input.lines[i].hidden || c.origin != Origin::User {
                return Err(Inapplicable);
            }
            changes.insert(i, c);
            prev = Some(i);
        }
        if details
            .keys()
            .any(|id| !changes.contains_key(&positions[*id]))
        {
            return Err(Invalid);
        }
        let mut tempos: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        let mut expired: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for id in &scene.tempo_marks {
            let m = marks.get(id.as_str()).ok_or(Stale)?;
            let a = at(m.first)?;
            let b = at(m.last)?;
            if m.chapter != input.id || m.fingerprint.is_empty() || b < a || b < first || a > last {
                return Err(Stale);
            }
            tempos.entry(a.max(first)).or_default().push(m.id);
            expired.entry(b + 1).or_default().push(m.id);
        }
        let mut active = BTreeSet::new();
        let mut left = input.lines[..first].iter().rposition(|l| !l.hidden);
        let start = rows.len();
        let mut hashes = Vec::new();
        for i in first..=last {
            for id in expired.get(&i).into_iter().flatten() {
                active.remove(id);
            }
            for id in tempos.get(&i).into_iter().flatten() {
                active.insert(*id);
            }
            let line = &input.lines[i];
            if line.hidden {
                continue;
            }
            validate_line(line)?;
            if !participants.contains(line.role) {
                return Err(Stale);
            }
            let role = roles[line.role];
            if tracks.get(line.role).is_some_and(|t| t.until < i) {
                tracks.remove(line.role);
            }
            if let Some(c) = changes.get(&i) {
                let extra = details.get(line.id).copied();
                let until = extra
                    .and_then(|d| d.until_block.as_deref())
                    .map(at)
                    .transpose()?
                    .unwrap_or(usize::MAX);
                let from_style = style(role, tracks.get(line.role).and_then(|t| t.mood))?;
                tracks.insert(
                    line.role,
                    Track {
                        mood: c.mood_id.as_deref(),
                        from_style,
                        source: line.id,
                        reset: c.reset,
                        step: 0,
                        details: extra,
                        until,
                    },
                );
            }
            let mut state = State {
                mood: None,
                style: role.default_style_rev.clone(),
                from_style: None,
                source: None,
                fraction: 1.,
                reset: false,
                transition: None,
            };
            if let Some(t) = tracks.get_mut(line.role) {
                let n = t.details.map_or(1, |d| d.steps);
                t.step = t.step.saturating_add(1).min(n);
                state = State {
                    mood: t.mood.map(str::to_owned),
                    style: style(role, t.mood)?,
                    from_style: t.from_style.clone(),
                    source: Some(t.source.to_owned()),
                    fraction: f64::from(t.step) / f64::from(n),
                    reset: t.reset && line.id == t.source,
                    transition: t.details.cloned(),
                };
            }
            if let Some(style) = line.style_override {
                state.style = Some(style.to_owned());
            }
            let prev_row = rows
                .last()
                .filter(|r| left.is_some_and(|idx| input.lines[idx].id == r.block_id));
            let link = join(
                left.map(|j| (&input.lines[j], prev_row)),
                line,
                &scene.id,
                &state,
            );
            let mut row = Row {
                block_id: line.id.to_owned(),
                scene_id: scene.id.clone(),
                character_id: line.role.to_owned(),
                part: line.part,
                state,
                intent: scene.intent.clone(),
                protected: line.protected,
                manual: line.manual,
                link,
                previous_visible: left.map(|j| input.lines[j].id.to_owned()),
                tempo_marks: active.iter().map(|m| (*m).to_owned()).collect(),
                window: Vec::new(),
                context: String::new(),
                suggestion: None,
            };
            // Only direct dependencies feed a context digest; do not recursively
            // invalidate the entire chapter when a neighbor changes.
            row.context = hash(&(
                line,
                &row,
                row.tempo_marks
                    .iter()
                    .map(|id| marks[id.as_str()].fingerprint)
                    .collect::<Vec<_>>(),
            ))?;
            hashes.push(row.context.clone());
            rows.push(row);
            left = Some(i);
        }
        let local = &mut rows[start..];
        let scope = hash(&(
            input.project,
            input.id,
            &scene.id,
            &scene.participants,
            &scene.addressees,
        ))?;
        for i in 0..local.len() {
            let bounds = i.saturating_sub(2)..(i + 3).min(local.len());
            let window = local[bounds.clone()]
                .iter()
                .map(|r| r.block_id.clone())
                .collect();
            let row = &mut local[i];
            row.window = window;
            row.context = hash(&(&row.block_id, &hashes[bounds], &scope))?;
            if !row.protected && !row.manual {
                row.suggestion = suggest(
                    &input.lines[at(&row.block_id)?],
                    &row.context,
                    input.revision,
                );
            }
        }
    }
    Ok(Preview {
        rows,
        snapshot: hash(input)?,
        scenes: ordered,
    })
}

impl Preview {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Return only immediate work for this revision. Recompute the whole
    /// trajectory first so that resuming never loses the previous role state.
    pub fn resume(&self, block_id: &str) -> Result<&[Row], Status> {
        let i = self
            .rows
            .iter()
            .position(|r| r.block_id == block_id)
            .ok_or(Stale)?;
        Ok(&self.rows[i..])
    }

    /// Check a batch from the local director against this exact view. A shared
    /// window never grants write authority over another block.
    pub fn check_cues(&self, input: &ChapterInput<'_>, cues: &[Cue]) -> Result<(), Status> {
        if self.snapshot != hash(input)? {
            return Err(Stale);
        }
        let rows: BTreeMap<_, _> = self.rows.iter().map(|r| (r.block_id.as_str(), r)).collect();
        let lines: BTreeMap<_, _> = input.lines.iter().map(|r| (r.id, r)).collect();
        let scenes: BTreeMap<_, _> = self.scenes.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut seen = BTreeSet::new();
        for c in cues {
            let r = rows.get(c.block_id.as_str()).ok_or(Invalid)?;
            if !seen.insert(&c.block_id) || !(0.0..=1.0).contains(&c.strength) {
                return Err(Invalid);
            }
            if c.revision != input.revision
                || c.character_id != r.character_id
                || c.context != r.context
            {
                return Err(Stale);
            }
            let scene = scenes[r.scene_id.as_str()];
            if r.manual
                || r.protected
                || c.addressee.as_ref().is_some_and(|a| {
                    !scene.participants.contains(a) && !scene.addressees.contains(a)
                })
            {
                return Err(Inapplicable);
            }
            let l = lines[c.block_id.as_str()];
            c.evidence.check(l.selected)?;
            // A quote spanning two spoken languages needs two observations.
            let f = &c.evidence;
            if language(l, f.from) != Some(&c.language)
                || l.languages.is_some_and(|p| {
                    p.segments
                        .iter()
                        .flat_map(|s| [s.from, s.to])
                        .any(|i| i > f.from && i < f.to && language(l, i) != Some(&c.language))
                })
            {
                return Err(Stale);
            }
        }
        Ok(())
    }

    /// One transaction for the selected scene replacements. This method does
    /// not save, generate, clear links, edit bindings or change approved audio.
    /// Unselected scenes remain intact. Re-check selection-dependent carry.
    pub fn apply(
        &self,
        input: &ChapterInput<'_>,
        selected: &[String],
    ) -> Result<Vec<ScenePlan>, Status> {
        if self.snapshot != hash(input)? {
            return Err(Stale);
        }
        if selected.is_empty() || !unique(selected) {
            return Err(Invalid);
        }
        let ids: BTreeSet<_> = selected.iter().collect();
        let mut replacements: BTreeMap<_, _> = self
            .scenes
            .iter()
            .filter(|s| ids.contains(&s.id))
            .map(|s| (&s.id, s))
            .collect();
        if replacements.len() != ids.len() {
            return Err(Invalid);
        }
        let mut out = Vec::new();
        for old in input.current {
            let new = replacements.remove(&old.id).unwrap_or(old);
            // V1 opaque transition IDs may be owned by a different editor.
            if old.transitions.iter().any(|id| {
                !new.transitions.contains(id)
                    && !old.transition_details.iter().flatten().any(|d| d.id == *id)
            }) {
                return Err(Inapplicable);
            }
            out.push(new.clone());
        }
        out.extend(replacements.into_values().cloned());
        let actual = preview(input, &out)?;
        let reviewed: BTreeMap<_, _> = self.rows.iter().map(|r| (r.block_id.as_str(), r)).collect();
        let prior = preview(input, input.current)?;
        let previous: BTreeMap<_, _> = prior
            .rows
            .iter()
            .map(|r| (r.block_id.as_str(), r))
            .collect();
        let now: BTreeMap<_, _> = actual
            .rows
            .iter()
            .map(|r| (r.block_id.as_str(), r))
            .collect();
        for line in input.lines {
            let before = previous.get(line.id).copied();
            let after = now.get(line.id).copied();
            if after.is_some_and(|r| ids.contains(&r.scene_id))
                && reviewed.get(line.id).copied() != after
            {
                return Err(Stale);
            }
            fn target(r: &Row) -> (&str, &State, &str, &[String]) {
                (&r.scene_id, &r.state, &r.intent, &r.tempo_marks)
            }
            if before.map(target) != after.map(target) {
                if line.protected || line.manual {
                    return Err(Inapplicable);
                }
                if before.is_some_and(|r| !ids.contains(&r.scene_id))
                    || after.is_some_and(|r| !ids.contains(&r.scene_id))
                {
                    return Err(Stale);
                }
            }
        }
        Ok(actual.scenes)
    }
}

#[cfg(test)]
#[path = "scenes_tests.rs"]
mod tests;
