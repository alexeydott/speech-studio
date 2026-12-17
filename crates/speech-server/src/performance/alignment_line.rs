//! M2: line matching, independent of style. Inputs use Check.timed after
//! place_checked_words; no time is shifted or rescaled here.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Match,
    Replace,
    Omit,
    Insert,
    Repeat,
}

#[derive(Debug)]
pub struct Change {
    pub edit: Edit,
    pub source: Option<Span>,
    pub expected: Option<String>,
    pub heard: Option<String>,
    pub word: Option<usize>,
}

#[derive(Debug)]
pub struct Comparison {
    pub changes: Vec<Change>,
    pub ambiguous: bool,
    times: Vec<[f64; 2]>,
    cut: Option<[f64; 2]>,
    boundaries: Vec<bool>,
    protected_pause_seams: Vec<u32>,
    source_hash: String,
    pronounced_hash: String,
}

/// Whole WAV frames lying inside an ASR-reported [start,end) interval. Snap
/// machine roundoff only at an integer frame; never widen for ASR uncertainty.
pub(crate) fn reported_frames([start, end]: [f64; 2], rate: u32) -> Option<[u32; 2]> {
    let snap = |s: f64| {
        let x = s * f64::from(rate);
        if (x - x.round()).abs() <= 4. * f64::EPSILON * x.abs().max(1.) { x.round() } else { x }
    };
    let from = snap(start).ceil();
    let to = snap(end).floor();
    (rate > 0 && start >= 0. && start < end && from < to && to <= f64::from(u32::MAX))
        .then_some([from as u32, to as u32])
}

static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"<[^<>]*>|\[[^\]]*\]|\p{Han}\p{M}*|(?:\+?\p{Cyrillic}\p{M}*)+|[\p{Latin}\p{M}]+|\p{N}+|[\p{L}]"
).expect("line unit")
});
fn units(s: &str) -> Vec<(Span, String)> {
    let mut offset = 0;
    let mut pos = 0;
    let mut out = Vec::new();
    for m in UNIT.find_iter(s) {
        pos += len(&s[offset..m.start()]);
        let end = pos + len(m.as_str());
        if !m.as_str().starts_with(['<', '[']) {
            out.push(([pos, end], m.as_str().replace('+', "").to_lowercase()));
        }
        pos = end;
        offset = m.end();
    }
    out
}

fn lexical_units(input:&str,russian_stress_marks:bool)->Vec<(Span,String)>{
    let mut result=units(input);
    if russian_stress_marks {
        for (_,word) in &mut result {
            if word.chars().any(|c|matches!(c,'а'..='я'|'ё')){word.retain(|c|c!='\u{0301}');}
        }
    }
    result
}
/// Text-only transport captions, not performance control. Use the same lexical
/// units as the line matcher; preserve Russian ё, numbers and word boundaries.
pub(crate) fn caption_units(s:&str)->Vec<String>{
    use unicode_normalization::UnicodeNormalization;
    lexical_units(&s.nfc().collect::<String>(),true).into_iter().map(|(_,word)|word).collect()
}

// Reverse a lexical unit to all contributing source scalars. A word inside
// an expansion belongs to the entire atomic source expression.
fn origin(map: &TextMap, [a, b]: Span) -> Result<Span, Status> {
    let mut source = None;
    for s in &map.steps {
        let [x, y] = s.dst;
        if b <= x || y <= a || x == y {
            continue;
        }
        let [u, v] = match s.kind {
            MapKind::Copy => [s.src[0] + (a.max(x) - x), s.src[0] + (b.min(y) - x)],
            MapKind::Replace => s.src,
            MapKind::Insert => s.owner.ok_or(Inapplicable)?,
            MapKind::Delete => continue,
        };
        source.get_or_insert([u, v])[1] = v;
    }
    source.ok_or(Inapplicable)
}

pub fn compare(
    p: &Projection,
    checked: &[(String, f64, f64)],
    checked_cut: Option<[f64; 2]>,
    current_cut: Option<[f64; 2]>,
) -> Result<Comparison, Status> {
    compare_until(p, checked, checked_cut, current_cut, false, &|| false)
}

/// Read-only observation can tolerate a handwritten Russian stress mark in ASR.
/// The mutable M2 line path continues to use compare with its original strict policy.
pub(crate) fn compare_observation_until(
    p: &Projection,
    checked: &[(String, f64, f64)],
    checked_cut: Option<[f64; 2]>,
    current_cut: Option<[f64; 2]>,
    language: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<Comparison, Status> {
    compare_until(p, checked, checked_cut, current_cut, language == "ru", cancelled)
}

/// Written Russian stress alone is not audible as a separate character. This
/// freeze check keeps all other scalars, including ё and non-Russian marks.
pub(crate) fn same_frozen_reading(a: &str, b: &str, language: &str) -> bool {
    if language == "ru" {
        fn stressless(s: &str) -> impl Iterator<Item = char> + '_ {
            let mut russian_base = false;
            s.chars().filter(move |&c| {
                if unicode_normalization::char::is_combining_mark(c) {
                    return c != '\u{0301}' || !russian_base;
                }
                russian_base = matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё');
                true
            })
        }
        stressless(a).eq(stressless(b))
    } else {
        a == b
    }
}

fn compare_until(
    p: &Projection,
    checked: &[(String, f64, f64)],
    checked_cut: Option<[f64; 2]>,
    current_cut: Option<[f64; 2]>,
    russian_stress_marks: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<Comparison, Status> {
    let lexical_units=|input:&str|lexical_units(input,russian_stress_marks);
    if cancelled() {
        return Err(Stale);
    }
    if checked_cut != current_cut {
        return Err(Stale);
    }
    let [start, end] = checked_cut.unwrap_or([0., f64::MAX]);
    if !start.is_finite() || !end.is_finite() || start < 0. || end <= start {
        return Err(Invalid);
    }
    if p.map.sn.steps.iter().any(|s| s.rule == OPAQUE) {
        return Err(Inapplicable);
    }
    p.map.sn.check(&p.source, &p.normalized)?;
    p.map.nu.check(&p.normalized, &p.pronounced)?;
    let mut times = Vec::new();
    let mut got = Vec::new();
    let mut prev = start;
    for (i, (s, a, b)) in checked.iter().enumerate() {
        if cancelled() {
            return Err(Stale);
        }
        if !a.is_finite() || !b.is_finite() || *a < prev || b <= a || *b > end {
            return Err(Invalid);
        }
        if s.contains(['<', '[']) {
            return Err(Inapplicable);
        }
        times.push([*a, *b]);
        got.extend(lexical_units(s).into_iter().map(|(_, u)| (i, u)));
        prev = *b;
    }
    let want = lexical_units(&p.pronounced);
    let (mut i, mut j) = (want.len(), got.len());
    let width = j + 1;
    let size = (i + 1)
        .checked_mul(width)
        .filter(|&n| n <= 1_000_000)
        .ok_or(Inapplicable)?;
    let mut cost = vec![0usize; size];
    for r in 0..=i {
        if cancelled() {
            return Err(Stale);
        }
        for c in 0..=j {
            let k = r * width + c;
            cost[k] = if r == 0 || c == 0 {
                r + c
            } else {
                (cost[k - 1] + 1)
                    .min(cost[k - width] + 1)
                    .min(cost[k - width - 1] + usize::from(want[r - 1].1 != got[c - 1].1))
            };
        }
    }
    let mut changes = Vec::new();
    let mut ambiguous = false;
    while i > 0 || j > 0 {
        if cancelled() {
            return Err(Stale);
        }
        let k = i * width + j;
        let equal = i > 0 && j > 0 && want[i - 1].1 == got[j - 1].1;
        let both = i > 0 && j > 0 && cost[k] == cost[k - width - 1] + usize::from(!equal);
        let omit = i > 0 && cost[k] == cost[k - width] + 1;
        let insert = j > 0 && cost[k] == cost[k - 1] + 1;
        ambiguous |= usize::from(both) + usize::from(omit) + usize::from(insert) > 1;
        let edit = if both {
            if equal {
                Edit::Match
            } else {
                Edit::Replace
            }
        } else if omit {
            Edit::Omit
        } else if (j >= 2 && got[j - 2].1 == got[j - 1].1)
            || (j < got.len() && got[j].1 == got[j - 1].1)
        {
            Edit::Repeat
        } else {
            Edit::Insert
        };
        let (source, expected) = if both || omit {
            i -= 1;
            let span = origin(&p.map.nu, want[i].0)?;
            (Some(origin(&p.map.sn, span)?), Some(want[i].1.clone()))
        } else {
            (None, None)
        };
        let (word, heard) = if edit != Edit::Omit {
            j -= 1;
            (Some(got[j].0), Some(got[j].1.clone()))
        } else {
            (None, None)
        };
        changes.push(Change {
            edit,
            word,
            source,
            expected,
            heard,
        });
    }
    changes.reverse();
    Ok(Comparison {
        changes,
        ambiguous,
        times,
        cut: checked_cut,
        boundaries: p.boundaries.clone(),
        protected_pause_seams: p.protected_pause_seams.clone(),
        source_hash: digest(&p.source),
        pronounced_hash: digest(&p.pronounced),
    })
}

pub struct Review<'a> {
    pub languages: &'a [&'a str],
    pub pronunciation_confirmed: bool,
    pub anchors: &'a [(u32, Option<f64>)],
    pub current_cut: Option<[f64; 2]>,
}

impl Comparison {
    /// Lexical comparison only. Neither stress, tone nor language is established by ASR.
    pub fn exact(&self) -> bool {
        !self.ambiguous
            && !self.changes.is_empty()
            && self.changes.iter().all(|c| c.edit == Edit::Match)
    }

    /// Source spans and clicked samples have different coordinate systems.
    /// Freeze the same native-frame groups here as in the sealed receipt.
    pub(crate) fn contains_focus(&self, f: &Focus, rate: u32, clicked: u32) -> bool {
        self.exact() && rate != 0 && super::super::focus_range::covers(
            self.changes.iter().filter_map(|c| {
                let word = c.word?;
                let frames = reported_frames(*self.times.get(word)?, rate).unwrap_or([0, 0]);
                Some((c.source?, frames, word))
            }),
            f,
            Some(clicked),
        )
    }

    /// This only licenses presentation edits to an already exact timed reading.
    /// Unit normalization strips '+' for ASR, so we additionally compare actual
    /// spelling, stress, tones, signs, punctuation and script without that loss.
    pub(crate) fn presentation_edit(&self, old: &str, new: &str) -> bool {
        fn shape(text: &str) -> String {
            let text = text.trim_matches(' ');
            let body = text
                .strip_suffix(['.', '\u{3002}'])
                .filter(|base| base.trim_end_matches(' ').ends_with(char::is_alphabetic))
                .unwrap_or(text);
            let mut out = String::new();
            for c in body.trim_end_matches(' ').chars() {
                if c == ' ' && out.ends_with(' ') {
                    continue;
                }
                // Do not reinterpret Latin abbreviations or pinyin.
                if matches!(c, '\u{410}'..='\u{42f}' | '\u{401}') {
                    out.extend(c.to_lowercase());
                } else {
                    out.push(c)
                }
            }
            out
        }
        if !self.exact()
            || new.len() > 65536
            || old.contains(['<', '['])
            || new.contains(['<', '['])
            || shape(old) != shape(new)
        {
            return false;
        }
        [old, new].into_iter().all(|text| {
            units(text)
                .iter()
                .map(|(_, u)| u.as_str())
                .eq(self.changes.iter().filter_map(|c| c.heard.as_deref()))
        })
    }

    /// A caller must obtain these confirmations from the reviewed recording,
    /// not from an ASR score. Languages are the confirmed runs, in spoken order.
    pub fn confirm(
        &self,
        p: &Projection,
        plan: &LanguagePlan,
        reading: &Reading,
        review: Review<'_>,
    ) -> Result<Vec<f64>, Status> {
        let Review {
            languages: reviewed_languages,
            pronunciation_confirmed,
            anchors,
            current_cut,
        } = review;
        p.check(plan, reading)?;
        if self.source_hash != digest(&p.source)
            || self.pronounced_hash != digest(&p.pronounced)
            || self.cut != current_cut
        {
            return Err(Stale);
        }
        if !self.exact() || !pronunciation_confirmed {
            return Err(Inapplicable);
        }
        let mut languages = Vec::new();
        for change in &self.changes {
            let [a, b] = change.source.ok_or(Invalid)?;
            let segment = plan.segments.iter().find(|s| s.from <= a && a < s.to);
            let profile = segment.map_or(&plan.profile, |s| &s.profile);
            let lang = plan.speech_at(a).effective.as_str();
            let base = lang.split('-').next().ok_or(Invalid)?;
            if !matches!(base, "ru" | "zh")
                || profile.id != base
                || profile.version != "1"
                || plan
                    .segments
                    .iter()
                    .any(|s| (a < s.from && s.from < b) || (a < s.to && s.to < b))
            {
                return Err(Inapplicable);
            }
            if languages.last() != Some(&lang) {
                languages.push(lang);
            }
        }
        if languages != reviewed_languages {
            return Err(Inapplicable);
        }
        let mut result = Vec::new();
        let mut previous = 0;
        for &(after, t) in anchors {
            let at = self.boundary(after, t, current_cut)?;
            if after <= previous || result.last().is_some_and(|&x| x >= at) {
                return Err(Invalid);
            }
            result.push(at);
            previous = after;
        }
        Ok(result)
    }

    fn pause_permitted(&self, after: u32) -> bool {
        self.boundaries.get(after as usize) == Some(&true)
            && self.protected_pause_seams.binary_search(&after).is_err()
    }

    /// Gap at two distinct adjacent recognized words. An ASR word may cover
    /// multiple lexical units; that does not establish an internal gap.
    fn gap_words(&self, after: u32) -> Result<(usize, usize), Status> {
        if !self.exact() || !self.pause_permitted(after) {
            return Err(Inapplicable);
        }
        let i = self.changes.iter().rposition(|c| c.source.is_some_and(|s| s[1] == after)).ok_or(Inapplicable)?;
        let left = self.changes[i].word.ok_or(Invalid)?;
        let right = self.changes.get(i + 1).and_then(|c| c.word).filter(|&x| x != left).ok_or(Inapplicable)?;
        Ok((left, right))
    }

    /// Read-only observation between the exact components of a protected
    /// compound. This never grants an authored pause boundary or allowance.
    pub(crate) fn observe_compound_words(&self, after: u32, compound: Span) -> Option<[[f64; 2]; 2]> {
        if !self.exact() || self.protected_pause_seams.binary_search(&after).is_err() {
            return None;
        }
        let mut ends = self.changes.iter().enumerate()
            .filter(|(_, c)| c.source.is_some_and(|s| s[1] == after));
        let (i, left) = ends.next()?;
        if ends.next().is_some() {
            return None;
        }
        let right = self.changes.get(i + 1)?;
        let [left_from, _] = left.source?;
        let [right_from, right_to] = right.source?;
        if left_from < compound[0] || right_from != after.checked_add(1)? || right_to > compound[1] {
            return None;
        }
        self.observed_adjacent(left.word?, right.word?)
    }

    /// Punctuation is a separate observation at a permitted lexical edge.
    pub(crate) fn observe_punctuation_words(&self, after: u32) -> Option<[[f64; 2]; 2]> {
        let (left, right) = self.gap_words(after).ok()?;
        self.observed_adjacent(left, right)
    }

    /// Exact lexical neighbors. An independently timed clause mark is not an
    /// additional word, but it may be skipped only when the very same marks
    /// exist in both saved and pronounced text, at this one source position.
    pub(crate) fn pause_word_frames(
        &self,
        p: &Projection,
        rows: &[(String, f64, f64)],
        after: u32,
        rate: u32,
    ) -> Option<([u32; 2], [u32; 2], [u32; 2])> {
        p.pause(after).ok()?;
        let (l, r) = self.gap_words(after).ok()?;
        if rows.len() != self.times.len() || r <= l {
            return None;
        }
        if r != l + 1 {
            let marks = rows
                .get(l + 1..r)?
                .iter()
                .map(|(s, _, _)| match s.trim() {
                    "," => Some(','),
                    ";" => Some(';'),
                    "，" => Some('，'),
                    "、" => Some('、'),
                    "；" => Some('；'),
                    _ => None,
                })
                .collect::<Option<String>>()?;
            let i = self.changes.iter().rposition(|c| c.word == Some(l))?;
            let left = self.changes.get(i)?.source?;
            let right = self.changes.get(i + 1)?.source?;
            if left[1] != after || right[0] < after {
                return None;
            }
            let pronounced = |span: Span| -> Option<Span> {
                let f = Focus {
                    from: span[0],
                    to: span[1],
                    expected: super::super::types::scalar_slice(&p.source, span)
                        .ok()?
                        .into(),
                };
                Some(p.focus(&f).ok()?[1])
            };
            let observed = |text: &str, span: Span| -> Option<String> {
                Some(
                    super::super::types::scalar_slice(text, span)
                        .ok()?
                        .chars()
                        .filter(|c| !matches!(c, ' ' | '\t' | '\u{a0}' | '\u{202f}' | '\u{3000}'))
                        .collect(),
                )
            };
            let saved = observed(&p.source, [after, right[0]])?;
            let spoken = observed(&p.pronounced, [pronounced(left)?[1], pronounced(right)?[0]])?;
            // A Mandarin recognizer may return one ASCII comma for one full-width
            // comma (or vice versa). Never normalize text, another mark, a compound,
            // repeated punctuation, or a difference between saved and spoken text.
            let same_comma = p.zh_clause_comma
                && matches!((saved.as_str(), marks.as_str()), ("，", ",") | (",", "，"));
            if saved != spoken || (saved != marks && !same_comma) {
                return None;
            }
        }
        Some((
            reported_frames(self.times[l], rate)?,
            reported_frames(self.times[r], rate)?,
            reported_frames([self.times[l][1], self.times[r][0]], rate)?,
        ))
    }

    fn observed_adjacent(&self, left: usize, right: usize) -> Option<[[f64; 2]; 2]> {
        if left.checked_add(1)? != right {
            return None;
        }
        Some([*self.times.get(left)?, *self.times.get(right)?])
    }

    /// A timing allowance can change only one actual adjacent ASR word gap.
    pub(crate) fn adjacent_gap_index(&self, after: u32) -> Result<usize, Status> {
        let (left, right) = self.gap_words(after)?;
        if left.checked_add(1) != Some(right) {
            return Err(Inapplicable);
        }
        Ok(left)
    }

    pub(crate) fn gap(&self, after: u32) -> Result<[f64; 2], Status> {
        let (left, right) = self.gap_words(after)?;
        let gap = [self.times[left][1], self.times[right][0]];
        if gap[1] < gap[0] { return Err(Inapplicable); }
        Ok(gap)
    }

    /// Manual times are in original file seconds; they cannot rescue lexical
    /// errors, a stale cut, or a point inside a normalization group. No
    /// interpolation within an ASR word, even when several Han units match.
    pub fn boundary(
        &self,
        after: u32,
        manual: Option<f64>,
        current_cut: Option<[f64; 2]>,
    ) -> Result<f64, Status> {
        if current_cut != self.cut {
            return Err(Stale);
        }
        if !self.exact() || !self.pause_permitted(after) {
            return Err(Inapplicable);
        }
        let k = self
            .changes
            .iter()
            .rposition(|c| c.source.is_some_and(|s| s[1] == after))
            .ok_or(Inapplicable)?;
        let left = self.changes[k].word.ok_or(Invalid)?;
        let right = self.changes.get(k + 1).and_then(|c| c.word);
        if let Some(t) = manual {
            let min = self.times[left][0];
            let max = right.map_or_else(
                || self.cut.map_or(self.times[left][1], |c| c[1]),
                |r| self.times[r][1],
            );
            if !t.is_finite() || t <= min || t > max {
                return Err(Invalid);
            }
            return Ok(t);
        }
        if right == Some(left) {
            return Err(Inapplicable);
        }
        Ok(self.times[left][1])
    }
}

use super::super::types::{Availability, PerformanceSample, Purpose};

/// Produced by the server when the checked words are bound to the recording.
/// Not a client DTO. The caller must verify the original WAV's hash before
/// creating this value, and again when consuming the result.
pub struct CheckedLine<'a> {
    pub sample: &'a PerformanceSample,
    pub reading: &'a Reading,
    pub words: &'a [(String, f64, f64)],
    pub cut: Option<[f64; 2]>,
}

/// Reviews of corrected text must also have reviewed word intervals.
/// The ordinary ASR output may be used unchanged only if it still matches
/// the confirmed transcript; a text-only correction does not fix timings.
pub fn preflight(
    projection: &Projection,
    plan: &LanguagePlan,
    reading: &Reading,
    sample: &PerformanceSample,
    checked: CheckedLine<'_>,
    review: Review<'_>,
) -> Result<Vec<f64>, Status> {
    let comparison = compare(projection, checked.words, checked.cut, review.current_cut)?;
    preflight_checked(
        projection,
        plan,
        reading,
        sample,
        checked,
        review,
        &comparison,
    )
}

fn preflight_checked(
    projection: &Projection,
    plan: &LanguagePlan,
    reading: &Reading,
    sample: &PerformanceSample,
    checked: CheckedLine<'_>,
    review: Review<'_>,
    check: &Comparison,
) -> Result<Vec<f64>, Status> {
    projection.check(plan, reading)?;
    sample.check()?;
    if checked.sample != sample || checked.reading != reading {
        return Err(Stale);
    }
    if sample.purpose != Purpose::Line
        || sample.availability != Availability::Available
        || !sample.consent
    {
        return Err(Inapplicable);
    }
    if sample.reading.as_ref() != Some(&reading.selected) {
        return Err(Stale);
    }
    let transcript = sample
        .transcript
        .as_ref()
        .filter(|t| t.confirmed && t.rev > 0)
        .ok_or(Inapplicable)?;
    let rate = f64::from(sample.audio.sample_rate);
    if rate == 0.0 {
        return Err(Invalid);
    }
    let time = |frame: u32| f64::from(frame) / rate;
    let bounds = [time(sample.audio.from), time(sample.audio.to)];
    // None denotes the whole file, so it cannot certify a nonzero-start slice.
    if review.current_cut.is_some_and(|cut| cut != bounds)
        || (review.current_cut.is_none() && sample.audio.from != 0)
    {
        return Err(Stale);
    }
    if !check.exact() || transcript.text.contains(['<', '[']) {
        return Err(Inapplicable);
    }
    let transcript_units = units(&transcript.text);
    if !transcript_units
        .iter()
        .map(|(_, u)| u.as_str())
        .eq(check.changes.iter().filter_map(|c| c.heard.as_deref()))
    {
        return Err(Inapplicable);
    }
    // Each lexical unit needs a confirmed audio-language span, not merely
    // a block-level language label. Two languages in one ASR word need
    // finer confirmed timings rather than sub-word interpolation.
    for c in &check.changes {
        let [from, to] = check.times[c.word.ok_or(Invalid)?];
        let lang = &plan.speech_at(c.source.ok_or(Invalid)?[0]).effective;
        if from < bounds[0]
            || to > bounds[1]
            || !sample.segments.iter().any(|s| {
                s.confirmed && &s.sample_lang == lang && time(s.from) <= from && to <= time(s.to)
            })
        {
            return Err(Inapplicable);
        }
    }
    check.confirm(projection, plan, reading, review)
}

use super::super::types::{
    line_language_plan_digest, LineAnchor, LineLexicalUnit, LineReviewContext, LineReviewEvidence,
    LineReviewOutcome, LineReviewReceipt, LineReviewStatus, Version,
};

pub(crate) struct WitnessInput<'a> {
    pub projection: &'a Projection,
    pub plan: &'a LanguagePlan,
    pub reading: &'a Reading,
    pub sample: &'a PerformanceSample,
    pub context: &'a LineReviewContext,
    pub checked_context: &'a LineReviewContext,
    pub checked: CheckedLine<'a>,
    pub review: Review<'a>,
    pub wav: &'a [u8],
}

#[derive(Debug)]
pub(crate) struct WitnessFailure {
    pub status: Status,
    pub outcome: LineReviewOutcome,
}

fn failure(status: Status, reason: LineReviewStatus) -> WitnessFailure {
    let reason = if status == Stale {
        LineReviewStatus::Stale
    } else {
        reason
    };
    WitnessFailure {
        status,
        outcome: LineReviewOutcome {
            schema: Version,
            status: reason,
        },
    }
}

pub(crate) fn witness(
    input: WitnessInput<'_>,
) -> Result<(LineReviewEvidence, LineReviewReceipt), WitnessFailure> {
    witness_checked(input, |sample, wav| {
        wav.len() <= crate::performance::capture::MAX_BYTES
            && crate::speech::storage::check_wav(sample, wav).is_ok()
    })
}

pub(super) fn witness_checked(
    input: WitnessInput<'_>,
    verify_wav: impl FnOnce(&PerformanceSample, &[u8]) -> bool,
) -> Result<(LineReviewEvidence, LineReviewReceipt), WitnessFailure> {
    use LineReviewStatus::{
        AmbiguousAlignment, LexicalMismatch, PronunciationRequired, Unavailable,
    };
    let WitnessInput {
        projection,
        plan,
        reading,
        sample,
        context,
        checked_context,
        checked,
        review,
        wav,
    } = input;
    let unavailable = |status| failure(status, Unavailable);
    if context != checked_context
        || sample != checked.sample
        || reading != checked.reading
        || context.audio != sample.audio
        || context.sample_id != sample.id
        || context.sample_rev != sample.rev
        || context.original != reading.original
        || context.selected != reading.selected
        || context.prepared_digest != reading.prepared_digest
        || context.language_plan_digest != line_language_plan_digest(plan).map_err(unavailable)?
    {
        return Err(unavailable(Stale));
    }
    if context.project_id.trim().is_empty() || context.block_id.trim().is_empty() {
        return Err(unavailable(Invalid));
    }
    projection.check(plan, reading).map_err(unavailable)?;
    sample.check().map_err(unavailable)?;
    if sample.purpose != Purpose::Line
        || sample.availability != Availability::Available
        || !sample.consent
    {
        return Err(unavailable(Inapplicable));
    }
    if sample.reading.as_ref() != Some(&reading.selected) {
        return Err(unavailable(Stale));
    }
    let transcript = sample
        .transcript
        .as_ref()
        .filter(|t| t.confirmed && t.rev > 0)
        .ok_or_else(|| unavailable(Inapplicable))?;
    if context.transcript_rev != transcript.rev
        || context.transcript_digest != digest(&transcript.text)
    {
        return Err(unavailable(Stale));
    }
    if !verify_wav(sample, wav) {
        return Err(unavailable(Stale));
    }
    let comparison =
        compare(projection, checked.words, checked.cut, review.current_cut).map_err(unavailable)?;
    let ts = units(&transcript.text);
    if comparison.ambiguous {
        return Err(failure(Inapplicable, AmbiguousAlignment));
    }
    if checked.words.is_empty() || ts.is_empty() {
        return Err(unavailable(Inapplicable));
    }
    if !comparison.exact()
        || transcript.text.contains(['<', '['])
        || !ts
            .iter()
            .map(|(_, s)| s.as_str())
            .eq(comparison.changes.iter().filter_map(|c| c.heard.as_deref()))
    {
        return Err(failure(Inapplicable, LexicalMismatch));
    }
    if !review.pronunciation_confirmed {
        return Err(failure(Inapplicable, PronunciationRequired));
    }
    for &(after, manual) in review.anchors {
        comparison
            .boundary(after, manual, review.current_cut)
            .map_err(|status| failure(status, AmbiguousAlignment))?;
    }
    let anchors = review.anchors;
    let seconds = preflight_checked(
        projection,
        plan,
        reading,
        sample,
        checked,
        review,
        &comparison,
    )
    .map_err(unavailable)?;
    let to_frame = |sec: f64| -> Result<u32, WitnessFailure> {
        let n = (sec * f64::from(sample.audio.sample_rate)).round();
        if !n.is_finite() || n < f64::from(sample.audio.from) || n > f64::from(sample.audio.to) {
            return Err(unavailable(Invalid));
        }
        Ok(n as u32)
    };
    let word_groups = comparison.changes.iter().map(|c| c.word.ok_or_else(|| unavailable(Invalid)))
        .collect::<Result<Vec<_>, _>>()?;
    let units = comparison
        .changes
        .into_iter()
        .zip(ts)
        .map(|(c, (transcript, _))| {
            let source = c.source.ok_or_else(|| unavailable(Invalid))?;
            let [a, b] = comparison.times[c.word.ok_or_else(|| unavailable(Invalid))?];
            Ok(LineLexicalUnit {
                source,
                transcript,
                frames: reported_frames([a,b], sample.audio.sample_rate)
                    .ok_or_else(|| unavailable(Inapplicable))?,
                speech_lang: plan.speech_at(source[0]).effective.clone(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let anchors = anchors
        .iter()
        .zip(seconds)
        .map(|(&(after, _), at)| {
            Ok(LineAnchor {
                after,
                frame: to_frame(at)?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let receipt = LineReviewReceipt {
        schema: Version,
        context: context.clone(),
        units,
        pronunciation_confirmed: true,
        anchors,
    };
    let evidence = LineReviewEvidence::from_recognized_review(receipt.clone(), word_groups)
        .map_err(unavailable)?;
    Ok((evidence, receipt))
}
