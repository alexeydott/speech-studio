//! M1: side-effect-free evidence for comparing *kept* style renders. No adoption authority.
//! Inputs are local job facts, not fields to accept from a client. See docs/acting-score.md.
use super::features::StyleReport;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    Budget,
    DifferentControl,
    InvalidGoal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Metric {
    #[serde(rename = "WER")]
    Wer,
    #[serde(rename = "CER")]
    Cer,
}

/// The locked A02 pilots. Mixed speech is an ordered sequence of independently aligned spans.
pub struct Span<'a> {
    pub profile: &'a str,
    pub prepared: &'a str,
    pub heard: Option<&'a str>,
    pub aligned: bool,
}
#[derive(Debug, PartialEq, Serialize)]
pub struct Errors {
    pub profile: &'static str,
    pub metric: Metric,
    pub units: usize,
    pub errors: usize,
    pub rate: f64,
}

fn units(text: &str, metric: Metric) -> Vec<String> {
    match metric {
        // Preserve ё. Do not collapse всё/все or treat a supplied stress mark as a word break.
        Metric::Wer => text
            .to_lowercase()
            .replace(['+', '\u{301}'], "")
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        // Prepared scalar reading, not bytes, graphemes, whitespace words or a script conversion.
        Metric::Cer => text
            .chars()
            .filter(|c| c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(c))
            .map(|c| c.to_string())
            .collect(),
    }
}

fn reading(
    span: &Span<'_>,
    remaining: &mut usize,
    cancel: &impl Fn() -> bool,
) -> Result<Option<Errors>, Stop> {
    let (profile, metric) = match span.profile {
        "ru-pilot-1" => ("ru-pilot-1", Metric::Wer),
        "zh-mandarin-pilot-1" => ("zh-mandarin-pilot-1", Metric::Cer),
        _ => return Ok(None),
    };
    let Some(heard) = span.heard.filter(|_| span.aligned) else {
        return Ok(None);
    };
    if span.prepared.len() > 16384 || heard.len() > 16384 {
        return Err(Stop::Budget);
    }
    // A foreign insertion needs its own aligned profile. Don't silently grant a pilot score.
    if span.prepared.chars().any(|c| c.is_alphabetic() && !match metric {
        Metric::Wer=>matches!(c, 'а'..='я'|'А'..='Я'|'ё'|'Ё'),
        Metric::Cer=>matches!(c, '\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}'|'\u{20000}'..='\u{323af}'),
    }) {return Ok(None);}
    let target = units(span.prepared, metric);
    if target.is_empty() {
        return Ok(None);
    }
    let got = units(heard, metric);
    *remaining = remaining
        .checked_sub(target.len() * (got.len() + 1))
        .ok_or(Stop::Budget)?;
    let mut row: Vec<_> = (0..=got.len()).collect();
    for (i, word) in target.iter().enumerate() {
        if cancel() {
            return Err(Stop::Cancelled);
        }
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, other) in got.iter().enumerate() {
            let before = row[j + 1];
            row[j + 1] = (diagonal + usize::from(word != other)).min(1 + before.min(row[j]));
            diagonal = before;
        }
    }
    let errors = row[got.len()];
    Ok(Some(Errors {
        profile,
        metric,
        units: target.len(),
        errors,
        rate: errors as f64 / target.len() as f64,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Axis {
    PaceRatio,
    PauseShare,
    SpanSt,
    ContrastDb,
    Focus,
}
impl Axis {
    fn weight(self) -> u32 {
        match self {
            Self::PaceRatio => 25,
            Self::PauseShare => 30,
            Self::SpanSt => 20,
            Self::ContrastDb => 10,
            Self::Focus => 15,
        }
    }
}
pub struct Goal {
    pub low: f64,
    pub high: f64,
    pub tolerance: f64,
    pub required: bool,
}

#[derive(Default)]
pub struct Observations(BTreeMap<Axis, f64>);
impl Observations {
    /// Use A05's relative measurements, not absolute pitch or sample time series.
    pub fn from_style(report: &StyleReport) -> Self {
        let mut out = Self::default();
        for (axis, name) in [(Axis::SpanSt, "span_st"), (Axis::ContrastDb, "contrast_db")] {
            if let Some(f) = report
                .features
                .get(name)
                .filter(|f| f.low == f.high && f.confidence > 0. && f.confidence <= 1.)
            {
                out.record(axis, f.low);
            }
        }
        out
    }
    /// Only supply confirmed, comparable measurements. Focus and inner pause share are fractions.
    pub fn record(&mut self, axis: Axis, value: f64) {
        self.0.remove(&axis);
        if value.is_finite()
            && match axis {
                Axis::PaceRatio => value > 0.,
                Axis::PauseShare | Axis::Focus => (0.0..=1.).contains(&value),
                _ => value >= 0.,
            }
        {
            self.0.insert(axis, value);
        }
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub missing: Vec<Axis>,
    pub outside_common: Vec<Axis>,
    pub distances: BTreeMap<Axis, f64>,
    pub coverage: Option<f64>,
    pub match_score: Option<f64>,
    pub mandatory_failure: bool,
}
fn style(
    goals: &BTreeMap<Axis, Goal>,
    own: &Observations,
    other: &Observations,
) -> Result<Style, Stop> {
    let mut out = Style::default();
    let (mut total, mut common, mut loss) = (0, 0, 0.);
    for (&axis, g) in goals {
        if ![g.low, g.high, g.tolerance].iter().all(|x| x.is_finite())
            || g.low > g.high
            || g.tolerance <= 0.
        {
            return Err(Stop::InvalidGoal);
        }
        total += axis.weight();
        let Some(x) = own.0.get(&axis) else {
            out.missing.push(axis);
            out.mandatory_failure |= g.required;
            continue;
        };
        let distance = ((g.low - x).max(x - g.high).max(0.) / g.tolerance).min(1.);
        out.distances.insert(axis, distance);
        out.mandatory_failure |= g.required && distance > 0.;
        if other.0.contains_key(&axis) {
            common += axis.weight();
            loss += distance * f64::from(axis.weight());
        } else {
            out.outside_common.push(axis);
            out.mandatory_failure |= g.required;
        }
    }
    if total > 0 {
        out.coverage = Some(f64::from(common) / f64::from(total));
    }
    if common > 0 {
        out.match_score = Some(1. - loss / f64::from(common));
    }
    Ok(out)
}

#[derive(Clone, Copy)]
pub struct Reference<'a> {
    pub wav_hash: &'a str,
    pub vector: &'a [f32],
    pub independent: bool,
}
#[derive(Clone, Copy)]
pub struct Calibration<'a> {
    /// Frozen on a disjoint calibration set for this exact cohort, before opening test data.
    pub cohort: &'a str,
    pub min_target: f64,
    pub min_delta: f64,
}
pub struct Identity<'a> {
    /// Caller supplies vectors from one WeSpeaker space for independent, consented recordings.
    pub target: Reference<'a>,
    pub actor: Option<Reference<'a>>,
    pub same_speaker: bool,
    pub calibration: Option<Calibration<'a>>,
}

pub(crate) fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() || a.len() > 4096 {
        return None;
    }
    let (mut aa, mut bb, mut ab) = (0., 0., 0.);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        aa += x * x;
        bb += y * y;
        ab += x * y;
    }
    let c = ab / (aa * bb).sqrt();
    c.is_finite().then(|| c.clamp(-1., 1.))
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Voice {
    pub target: Option<f64>,
    pub actor: Option<f64>,
    pub delta: Option<f64>,
    pub passes_calibration: Option<bool>,
    pub same_speaker: bool,
}
fn voice(id: &Identity<'_>, t: &Take<'_>) -> Voice {
    let mut v = Voice {
        same_speaker: id.same_speaker,
        ..Voice::default()
    };
    let Some(vector) = t.embedding else { return v };
    fn similarity(t: &Take<'_>, vector: &[f32], r: Reference<'_>) -> Option<f64> {
        if !r.independent
            || r.wav_hash.trim().is_empty()
            || [t.control.reference, t.saved].contains(&r.wav_hash)
        {
            None
        } else {
            cosine(vector, r.vector)
        }
    }
    v.target = similarity(t, vector, id.target);
    if !id.same_speaker {
        v.actor = id
            .actor
            .filter(|a| a.wav_hash != id.target.wav_hash)
            .and_then(|r| similarity(t, vector, r));
        v.delta = v.target.zip(v.actor).map(|(x, y)| x - y);
    }
    if let (Some(c), Some(s)) = (
        id.calibration.filter(|c| {
            c.cohort == t.control.cohort
                && (-1.0..=1.).contains(&c.min_target)
                && (-2.0..=2.).contains(&c.min_delta)
        }),
        v.target,
    ) {
        v.passes_calibration = if id.same_speaker {
            Some(s >= c.min_target)
        } else {
            v.delta.map(|d| s >= c.min_target && d >= c.min_delta)
        };
    }
    v
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Control<'a> {
    /// Opaque digest of role, prepared input, state, engine, model, parameters, seed and context.
    pub base: &'a str,
    pub voice: &'a str,
    pub reference: &'a str,
    pub cohort: &'a str,
    pub render_budget: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Event {
    Negation,
    Number,
    Name,
    Repeat,
    SpokenDirection,
    DemoWords,
    LanguageSwitch,
    LostStart,
    LostEnd,
    Meaning,
    Accent,
    Stress,
    Tone,
    Diction,
    Intonation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Review {
    Missing,
    Suspected,
    ConfirmedDefect,
    Clear,
}

/// Independent listening tasks. A zero transcription error does not supply any of these facts.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Listening {
    pub language: Review,
    pub accent: Review,
    pub pronunciation: Review,
    pub diction: Review,
    pub neighbors: Review,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub acoustic: Review,
    pub fresh: bool,
    pub text_checked: bool,
    pub linked_transition: bool,
}

pub struct Take<'a> {
    pub control: Control<'a>,
    /// Digest of actual retained WAV incl. native cut. Every measurement must bind to it.
    pub saved: &'a str,
    pub measured: &'a str,
    pub spans: &'a [Span<'a>],
    pub events: &'a [(Event, Review)],
    /// Omit for whisper, short speech, wrong embedding space or missing consent.
    pub embedding: Option<&'a [f32]>,
    pub quality: Quality,
    pub listening: Listening,
    pub observations: Observations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Reason {
    MissingReading,
    TranscriptionMismatch,
    Listening,
    Defect,
    IncompleteTransition,
    InsufficientIdentity,
    IdentityRisk,
    LowCoverage,
    MandatoryGoal,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Advice {
    Excluded,
    Listen,
    Comparable,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt<'a> {
    pub version: &'static str,
    pub base: &'a str,
    pub saved: &'a str,
    pub reading: Vec<Option<Errors>>,
    pub render_budget: u32,
    pub cohort: &'a str,
    pub events: &'a [(Event, Review)],
    pub quality: Quality,
    pub listening: Listening,
    pub identity: Voice,
    pub style: Style,
    pub reasons: Vec<Reason>,
    pub advice: Advice,
    /// Not a K7 comparison token, listener vote or approval.
    pub authorizes_adoption: bool,
}

fn receipt<'a>(
    t: &Take<'a>,
    style: Style,
    identity: Voice,
    reading: Vec<Option<Errors>>,
) -> Receipt<'a> {
    let q = t.quality;
    let l = t.listening;
    let mut reasons = Vec::new();
    if !q.fresh {
        reasons.push(Reason::Stale);
    }
    if q.linked_transition && !q.text_checked {
        reasons.push(Reason::IncompleteTransition);
    }
    if reading.is_empty() || reading.iter().any(Option::is_none) {
        reasons.push(Reason::MissingReading);
    }
    if reading.iter().flatten().any(|m| m.errors > 0) {
        reasons.push(Reason::TranscriptionMismatch);
    }
    let checks = [
        q.acoustic,
        l.language,
        l.accent,
        l.pronunciation,
        l.diction,
        l.neighbors,
    ];
    let mut reviews = checks.into_iter().chain(t.events.iter().map(|e| e.1));
    if reviews.clone().any(|x| x == Review::ConfirmedDefect) {
        reasons.push(Reason::Defect);
    }
    if reviews.any(|x| matches!(x, Review::Missing | Review::Suspected)) {
        reasons.push(Reason::Listening);
    }
    match identity.passes_calibration {
        None => reasons.push(Reason::InsufficientIdentity),
        Some(false) => reasons.push(Reason::IdentityRisk),
        _ => {}
    }
    if style.coverage.is_none_or(|x| x < 0.70) {
        reasons.push(Reason::LowCoverage);
    }
    if style.mandatory_failure {
        reasons.push(Reason::MandatoryGoal);
    }
    let advice = if reasons.iter().any(|r| {
        matches!(
            r,
            Reason::Defect | Reason::Stale | Reason::IncompleteTransition
        )
    }) {
        Advice::Excluded
    } else if reasons.is_empty() {
        Advice::Comparable
    } else {
        Advice::Listen
    };
    Receipt {
        version: "style-evidence-v1",
        base: t.control.base,
        saved: t.saved,
        render_budget: t.control.render_budget,
        cohort: t.control.cohort,
        reading,
        events: t.events,
        quality: q,
        listening: l,
        identity,
        style,
        reasons,
        advice,
        authorizes_adoption: false,
    }
}

/// One matched A/B pair. A different WAV/mode/voice needs a separate trial, not a style win.
/// No transcript, raw embeddings, local paths or sample audio in the receipts.
pub fn compare<'a>(
    a: &Take<'a>,
    b: &Take<'a>,
    id: &Identity<'_>,
    goals: &BTreeMap<Axis, Goal>,
    cancel: impl Fn() -> bool,
) -> Result<[Receipt<'a>; 2], Stop> {
    if cancel() {
        return Err(Stop::Cancelled);
    }
    let c = a.control;
    if [id.target.wav_hash, id.actor.map_or("", |r| r.wav_hash)]
        .iter()
        .any(|h| !h.is_empty() && [a.saved, b.saved].contains(h))
    {
        return Err(Stop::DifferentControl);
    }
    if [a, b].iter().any(|t| {
        t.spans.len() > 64
            || t.events.len() > 256
            || t.spans.iter().any(|s| {
                s.prepared.len() > 16384
                    || s.profile.len() > 128
                    || s.heard.is_some_and(|v| v.len() > 16384)
            })
    }) {
        return Err(Stop::Budget);
    }
    if c != b.control
        || c.render_budget == 0
        || [c.voice, c.reference, c.base, c.cohort, a.saved, b.saved]
            .iter()
            .any(|s| s.trim().is_empty())
        || a.saved != a.measured
        || b.saved != b.measured
        || a.spans.len() != b.spans.len()
        || a.spans
            .iter()
            .zip(b.spans)
            .any(|(x, y)| x.profile != y.profile || x.prepared != y.prepared)
    {
        return Err(Stop::DifferentControl);
    }
    let mut remaining = 4_000_000;
    let mut side = |t: &Take<'a>, other: &Take<'a>| {
        let style = style(goals, &t.observations, &other.observations)?;
        let readings = t
            .spans
            .iter()
            .map(|s| reading(s, &mut remaining, &cancel))
            .collect::<Result<Vec<_>, _>>()?;
        if cancel() {
            return Err(Stop::Cancelled);
        }
        Ok(receipt(t, style, voice(id, t), readings))
    };
    Ok([side(a, b)?, side(b, a)?])
}

#[cfg(test)]
#[path = "score_tests.rs"]
mod tests;
