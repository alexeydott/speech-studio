//! Coordinates for a single requested reading. No byte or UTF-16 offsets cross the wire.
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

use regex::Regex;
use speech_text::{
    adapter::Adapter,
    prep::{self, Opts, Step},
};
use unicode_segmentation::UnicodeSegmentation;

use super::types::{
    digest, Focus, LanguagePlan, MapKind, MapStep, RangeMap, Reading, Status, TextMap,
};
use Status::{Inapplicable, Invalid, Stale};

type Span = [u32; 2];
fn len(s: &str) -> u32 {
    s.chars().count() as u32
}

#[derive(Debug)]
pub struct Projection {
    pub source: String,
    pub normalized: String,
    pub pronounced: String,
    pub engine: String,
    pub map: RangeMap,
    boundaries: Vec<bool>,
    // Only a confirmed Chinese reading permits the recognizer's comma-width variant.
    zh_clause_comma: bool,
    protected_pause_seams: Vec<u32>,
    prepared_pause_seams: [Vec<u32>; 3],
    pub(crate) protected_compounds: Vec<ProtectedCompound>,
}

static ATOM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"<[^<>]*>|\[\[[^\]]*\]\]|\[[^\]]*\]|\p{N}+(?:[.,:/–-]\p{N}+)*|[\p{Latin}\p{Cyrillic}][\p{Latin}\p{Cyrillic}\p{M}]*(?:[+'’‐-][\p{Latin}\p{Cyrillic}\p{M}]+)*"
).expect("reading groups")
});

// Hyphenated Russian lexical words remain continuous even if ASR assigns
// their components separate timestamps. Keep this pause policy separate from
// the general text/focus map and from lexical comparison.
static RU_HYPHENATED: LazyLock<Regex> = LazyLock::new(|| {
    // Start on a letter; + belongs to the first part only after the explicit
    // stress/token-boundary check below (otherwise x+слово-часть could match +).
    Regex::new(r"\b\p{Cyrillic}\p{M}*(?:\+?\p{Cyrillic}\p{M}*)*(?:[-\x{2010}\x{2011}\x{00AD}](?:\+?\p{Cyrillic}\p{M}*)+)+\b")
        .expect("hyphenated Russian reading")
});

#[derive(Debug)]
pub(crate) struct ProtectedCompound {
    pub(crate) source: Span,
    pub(crate) seams: Vec<u32>,
}

/// A word-boundary regex begins at the first letter, not the non-word +.
/// Widen only actual Russian stress spelling at a new token (not a+b or ++).
fn leading_compound_stress(text: &str, letter: usize) -> Option<usize> {
    let plus = letter.checked_sub(1)?;
    if text.as_bytes().get(plus) != Some(&b'+') {
        return None;
    }
    let first = text[letter..].chars().next()?;
    if !"аеёиоуыэюяАЕЁИОУЫЭЮЯ".contains(first)
        || !text[..plus].chars().next_back().is_none_or(|c| {
            c.is_whitespace() || matches!(c, '«' | '“' | '„' | '"' | '(' | '—' | '–')
        })
    {
        return None;
    }
    speech_text::markup::STRESS.find_at(text, plus)
        .filter(|m| m.start() == plus)
        .map(|_| plus)
}

fn protected_compounds(text: &str, ru: bool) -> Vec<ProtectedCompound> {
    let mut compounds = Vec::new();
    if !ru {
        return compounds;
    }
    let (mut byte, mut scalar) = (0, 0);
    for m in RU_HYPHENATED.find_iter(text) {
        let begin = leading_compound_stress(text, m.start())
            .filter(|&plus| byte <= plus)
            .unwrap_or(m.start());
        scalar += len(&text[byte..begin]);
        let start = scalar;
        let mut seams = Vec::new();
        for ch in text[begin..m.end()].chars() {
            if matches!(ch, '-' | '\u{2010}' | '\u{2011}' | '\u{00ad}') {
                seams.push(scalar);
            }
            scalar += 1;
        }
        byte = m.end();
        compounds.push(ProtectedCompound { source: [start, scalar], seams });
    }
    compounds
}

fn boundaries(text: &str, ru: bool) -> Vec<bool> {
    let mut allowed = vec![false; text.len() + 1];
    for (offset, _) in text.grapheme_indices(true) {
        allowed[offset] = true;
    }
    allowed[text.len()] = true;
    for m in ATOM.find_iter(text) {
        allowed[m.start() + 1..m.end()].fill(false);
    }
    if ru {
        for m in speech_text::markup::STRESS.find_iter(text) {
            allowed[m.start() + 1] = false;
        }
    }
    text.char_indices()
        .map(|(i, _)| allowed[i])
        .chain([true])
        .collect()
}

/// Boundaries for manually authored ranges when no synthesis adapter is
/// admitted. Use the stricter stress grouping for both pilot profiles.
pub(crate) fn manual_boundaries(text: &str) -> Vec<bool> {
    boundaries(text, true)
}

#[derive(Default)]
struct Trace(Vec<MapStep>);
impl Trace {
    fn push(&mut self, src: u32, dst: u32, rule: &str, owner: Option<Span>) {
        let (x, y) = self.0.last().map_or((0, 0), |s| (s.src[1], s.dst[1]));
        let kind = match (src, dst) {
            (0, 0) => return,
            (0, _) => MapKind::Insert,
            (_, 0) => MapKind::Delete,
            _ if rule == "copy" => MapKind::Copy,
            _ => MapKind::Replace,
        };
        if kind == MapKind::Copy {
            if let Some(last) = self.0.last_mut().filter(|s| s.kind == MapKind::Copy) {
                last.src[1] += src;
                last.dst[1] += dst;
                return;
            }
        }
        self.0.push(MapStep {
            src: [x, x + src],
            dst: [y, y + dst],
            kind,
            rule: rule.into(),
            owner,
            group: (kind == MapKind::Replace).then(|| format!("{rule}:{x}")),
        });
    }
    fn finish(self, src: &str, dst: &str) -> Result<TextMap, Status> {
        let map = TextMap {
            src_hash: digest(src),
            dst_hash: digest(dst),
            steps: self.0,
        };
        map.check(src, dst)?;
        Ok(map)
    }
}

// Step is ordered by preparation pass, NOT by occurrence. Accept only a unique
// monotone witness consuming the actual changes; never search a nearby word.
fn normalization(src: &str, dst: &str, hits: &[Step]) -> Result<TextMap, Status> {
    let mut rules = HashMap::<char, BTreeMap<(&str, &str, &str, &str), usize>>::new();
    for h in hits {
        if h.from == h.to {
            continue;
        }
        let key = h.from.chars().next().ok_or(Inapplicable)?;
        *rules
            .entry(key)
            .or_default()
            .entry((&h.from, &h.to, h.layer, &h.rule))
            .or_default() += 1;
    }
    let mut trace = Trace::default();
    if src == dst && rules.is_empty() {
        trace.push(len(src), len(dst), "copy", None);
        return trace.finish(src, dst);
    }
    // A node is ambiguous when reached via more than one path. All edges consume source.
    type Pos = (usize, usize);
    type Rule<'a> = (&'a str, &'a str, &'a str, &'a str);
    type Link<'a> = Option<(Pos, Option<Rule<'a>>)>;
    let mut nodes = BTreeMap::<Pos, Link>::from([((0, 0), Some(((0, 0), None)))]);
    let mut budget = 256_000usize;
    for (i, ch) in src.char_indices() {
        let active = nodes
            .range((i, 0)..=(i, dst.len()))
            .map(|(&(_, j), link)| (j, link.is_some()))
            .collect::<Vec<_>>();
        for (j, unique) in active {
            let mut add = |end, rule| {
                nodes
                    .entry(end)
                    .and_modify(|x| *x = None)
                    .or_insert(unique.then_some(((i, j), rule)));
            };
            if dst[j..].starts_with(ch) {
                add((i + ch.len_utf8(), j + ch.len_utf8()), None);
            }
            budget = budget.checked_sub(1).ok_or(Inapplicable)?;
            if let Some(changes) = rules.get(&ch) {
                for &rule in changes.keys() {
                    budget = budget.checked_sub(1).ok_or(Inapplicable)?;
                    if src[i..].starts_with(rule.0) && dst[j..].starts_with(rule.1) {
                        add((i + rule.0.len(), j + rule.1.len()), Some(rule));
                    }
                }
            }
        }
    }
    let mut at = (src.len(), dst.len());
    let mut path = Vec::new();
    while at != (0, 0) {
        let (prev, rule) = nodes.get(&at).copied().flatten().ok_or(Inapplicable)?;
        path.push(rule);
        at = prev;
    }
    for step in path.into_iter().rev() {
        if let Some(rule @ (from, to, layer, name)) = step {
            let count = rules
                .get_mut(&from.chars().next().ok_or(Invalid)?)
                .and_then(|m| m.get_mut(&rule))
                .ok_or(Invalid)?;
            *count = count.checked_sub(1).ok_or(Inapplicable)?;
            trace.push(len(from), len(to), &format!("{layer}:{name}"), None);
        } else {
            trace.push(1, 1, "copy", None);
        }
    }
    if rules.values().any(|m| m.values().any(|&v| v != 0)) {
        return Err(Inapplicable);
    }
    trace.finish(src, dst)
}

fn pronunciation(src: &str, dst: &str, ru: bool) -> Result<TextMap, Status> {
    let mut trace = Trace::default();
    let mut out = dst.chars().peekable();
    let mut author = false;
    for (i, ch) in src.chars().enumerate() {
        if ru
            && !author
            && ch != '+'
            && out.peek() == Some(&'+')
            && "аеёиоуыэюяАЕЁИОУЫЭЮЯ".contains(ch)
        {
            out.next();
            trace.push(0, 1, "stress", Some([i as u32, i as u32 + 1]));
        }
        match out.next() {
            Some(c) if c == ch => trace.push(1, 1, "copy", None),
            Some(c) if ru && matches!((ch, c), ('е', 'ё') | ('Е', 'Ё')) => {
                trace.push(1, 1, "yo", None)
            }
            _ => return Err(Inapplicable),
        }
        author = ch == '+';
    }
    if out.next().is_some() {
        return Err(Inapplicable);
    }
    trace.finish(src, dst)
}

static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:<[^<>]*>|\[[^\[\]]*\])").expect("adapter tag"));

// Only explicit adapter operations can differ. An unsourced lexical edit must
// not make a second identical occurrence take the place of the first.
fn adaptation(src: &str, dst: &str, ru: bool) -> Result<TextMap, Status> {
    let mut trace = Trace::default();
    let (mut a, mut b) = (src, dst);
    let mut offset = 0;
    while !a.is_empty() || !b.is_empty() {
        let x = a.chars().next();
        let y = b.chars().next();
        let (left, right, rule, owner) = if x == y {
            let size = x.ok_or(Invalid)?.len_utf8();
            (size, size, "copy", None)
        } else if ru
            && a.starts_with('+')
            && speech_text::markup::STRESS
                .find(a)
                .is_some_and(|m| m.start() == 0)
        {
            (1, 0, "adapter:stress", None)
        } else if ru
            && y == Some('\u{301}')
            && offset >= 2
            && src[..src.len() - a.len()].chars().rev().nth(1) == Some('+')
        {
            (0, 2, "adapter:acute", Some([offset - 1, offset]))
        } else if let Some(m) = TAG.find(a) {
            (m.end(), 0, "adapter:remove-tag", None)
        } else if let Some(m) = TAG.find(b) {
            (0, m.end(), "adapter:tag", None)
        } else if x.is_some_and(char::is_whitespace) || y.is_some_and(char::is_whitespace) {
            (
                a.len() - a.trim_start().len(),
                b.len() - b.trim_start().len(),
                "adapter:space",
                None,
            )
        } else if x.is_some_and(|c| "“”„‟«»″＂‘’‚‛‹›".contains(c)) && matches!(y, Some('"' | '\''))
        {
            (x.ok_or(Invalid)?.len_utf8(), 1, "adapter:quote", None)
        } else {
            return Err(Inapplicable);
        };
        let advance = len(&a[..left]);
        trace.push(advance, len(&b[..right]), rule, owner);
        offset += advance;
        a = &a[left..];
        b = &b[right..];
    }
    trace.finish(src, dst)
}

fn language(opts: &Opts<'_>) -> &'static str {
    match opts.lang.split('-').next() {
        Some(code) if code.eq_ignore_ascii_case("ru") => "ru",
        Some(code) if code.eq_ignore_ascii_case("zh") => "zh",
        _ => "other",
    }
}

const OPAQUE: &str = "unresolved:normalization";

// Compose A→B and B→C at common B boundaries only. A replacement in either
// pass must stay atomic, including when the second pass consumes several
// tokens produced by the first. Prep never creates a source-less lexical unit.
fn compose(src: &str, dst: &str, first: &TextMap, second: &TextMap) -> Result<TextMap, Status> {
    let split = |map: &TextMap| {
        let mut atoms = Vec::new();
        for step in &map.steps {
            if step.kind == MapKind::Copy {
                atoms.extend((step.src[0]..step.src[1]).map(|_| (1, 1, None)));
            } else {
                atoms.push((
                    step.src[1] - step.src[0],
                    step.dst[1] - step.dst[0],
                    Some(step.rule.clone()),
                ));
            }
        }
        atoms.into_iter()
    };
    let mut left = split(first);
    let mut right = split(second);
    let mut trace = Trace::default();
    while let Some((mut x, mut b, rule)) = left.next() {
        let mut names = Vec::new();
        names.extend(rule);
        let (mut c, mut z) = (0, 0);
        while b != c {
            if b < c {
                let (i, j, name) = left.next().ok_or(Invalid)?;
                x += i;
                b += j;
                names.extend(name);
            } else {
                let (i, j, name) = right.next().ok_or(Invalid)?;
                c += i;
                z += j;
                names.extend(name);
            }
        }
        let rule = if names.is_empty() {
            "copy".to_owned()
        } else {
            names.join(" → ")
        };
        trace.push(x, z, &rule, None);
    }
    if right.next().is_some() {
        return Err(Invalid);
    }
    trace.finish(src, dst)
}

fn draft(source: &str, opts: &Opts<'_>) -> (prep::Draft, Result<TextMap, Status>) {
    // Do not let legacy auto-detection apply Russian rules to an undecided reading.
    let lang = match language(opts) {
        "ru" => "ru",
        _ if matches!(opts.lang, "auto" | "") => "und",
        _ => opts.lang,
    };
    let mut previous = source.to_string();
    let mut chain = normalization(source, source, &[]);
    let d = prep::prepare_observed(source, &Opts { lang, ..*opts }, |output, hits| {
        if previous == output && hits.is_empty() {
            return;
        }
        chain = chain.as_ref().map_err(|err| *err).and_then(|first| {
            let next = normalization(&previous, output, hits)?;
            compose(source, output, first, &next)
        });
        previous.clear();
        previous.push_str(output);
    });
    if matches!(chain, Err(Inapplicable)) {
        // No anchor can be trusted, not even a selection of this whole span.
        let mut trace = Trace::default();
        trace.push(len(source), len(&d.prepared.text), OPAQUE, None);
        chain = trace.finish(source, &d.prepared.text);
    }
    (d, chain)
}

pub fn prepare(
    source: &str,
    opts: &Opts<'_>,
    adapter: Adapter,
    annotate: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Projection, String> {
    let (mut d, sn) = draft(source, opts);
    let normalized = d.prepared.text.clone();
    let lang = language(opts);
    if lang == "ru" {
        d.prepared.text = annotate(&normalized)?;
    }

    let p = d.finish(adapter);
    Projection::build(
        source,
        &normalized,
        &p.text,
        &p.engine_text,
        sn.map_err(|e| format!("normalization: {e:?}"))?,
        lang,
    )
    .map_err(|e| format!("reading projection: {e:?}"))
}

impl Projection {
    pub fn from_prepared(
        source: &str,
        opts: &Opts<'_>,
        pronounced: &str,
        engine: &str,
    ) -> Result<Self, Status> {
        let (d, sn) = draft(source, opts);
        Self::build(
            source,
            &d.prepared.text,
            pronounced,
            engine,
            sn?,
            language(opts),
        )
    }

    fn build(
        source: &str,
        n: &str,
        u: &str,
        e: &str,
        sn: TextMap,
        lang: &str,
    ) -> Result<Self, Status> {
        let ru = lang == "ru";
        sn.check(source, n)?;
        let nu = pronunciation(n, u, ru)?;
        let ue = adaptation(u, e, ru)?;
        let mut boundaries = boundaries(source, ru);
        for step in &sn.steps {
            if step.rule == OPAQUE {
                boundaries.fill(false);
            } else if step.kind != MapKind::Copy && step.src[0] < step.src[1] {
                boundaries[step.src[0] as usize + 1..step.src[1] as usize].fill(false);
            }
        }
        let seams = |compounds: &[ProtectedCompound]| -> Vec<u32> {
            compounds.iter().flat_map(|c| c.seams.iter().flat_map(|&i| [i, i + 1])).collect()
        };
        let prepared_pause_seams = [n, u, e].map(|text| seams(&protected_compounds(text, ru)));
        let protected_compounds = protected_compounds(source, ru);
        let protected_pause_seams = seams(&protected_compounds);
        Ok(Self {
            source: source.into(),
            normalized: n.into(),
            pronounced: u.into(),
            engine: e.into(),
            map: RangeMap {
                version: "1".into(),
                sn,
                nu,
                ue,
            },
            boundaries,
            zh_clause_comma: lang == "zh",
            protected_pause_seams,
            prepared_pause_seams,
            protected_compounds,
        })
    }

    pub fn permitted(&self, offset: u32) -> bool {
        self.boundaries
            .get(offset as usize)
            .copied()
            .unwrap_or(false)
    }
    pub fn check(&self, plan: &LanguagePlan, reading: &Reading) -> Result<(), Status> {
        plan.check(&self.source, reading, &|i| self.permitted(i))?;
        if digest(&self.pronounced) != reading.prepared_digest {
            return Err(Stale);
        }
        for (src, dst, map) in self.stages() {
            map.check(src, dst)?;
        }
        Ok(())
    }
    fn stages(&self) -> [(&str, &str, &TextMap); 3] {
        [
            (&self.source, &self.normalized, &self.map.sn),
            (&self.normalized, &self.pronounced, &self.map.nu),
            (&self.pronounced, &self.engine, &self.map.ue),
        ]
    }
    pub fn focus(&self, f: &Focus) -> Result<[Span; 3], Status> {
        f.check(&self.source)?;
        if !self.permitted(f.from) || !self.permitted(f.to) {
            return Err(Inapplicable);
        }
        let mut span = [f.from, f.to];
        let mut ranges = [[0, 0]; 3];
        for (out, (src, dst, map)) in ranges.iter_mut().zip(self.stages()) {
            span = map.project(src, dst, span)?;
            *out = span;
        }
        Ok(ranges)
    }
    /// The source and the actually pronounced reading must both contain one
    /// phrase. A dictionary can turn one source word into two clauses.
    pub(crate) fn checked_line_focus(&self, f: &Focus) -> Result<(), Status> {
        let [_, pronounced, _] = self.focus(f)?;
        if self.protected_compounds.iter().any(|c| {
            c.source[0] < f.to && f.from < c.source[1]
                && !(f.from <= c.source[0] && c.source[1] <= f.to)
        }) {
            return Err(Inapplicable);
        }
        let phrase = super::types::scalar_slice(&self.pronounced, pronounced)?;
        let chars: Vec<_> = phrase.chars().collect();
        for (i, &ch) in chars.iter().enumerate() {
            if ch.is_alphanumeric() || unicode_normalization::char::is_combining_mark(ch)
                || matches!(ch, ' ' | '\t' | '\u{a0}' | '\u{202f}' | '\u{3000}' | '+'
                    | '-' | '\u{2010}' | '\u{2011}' | '\u{ad}')
            {
                continue;
            }
            // A number from the existing atomic map is not a clause mark.
            if matches!(ch, '.' | ',' | ':' | '/')
                && i.checked_sub(1).and_then(|j| chars.get(j)).is_some_and(|c| c.is_numeric())
                && chars.get(i + 1).is_some_and(|c| c.is_numeric())
            {
                continue;
            }
            return Err(Inapplicable);
        }
        Ok(())
    }
    pub fn pause(&self, mut after: u32) -> Result<u32, Status> {
        if !self.permitted(after) || after == 0 || self.protected_pause_seams.binary_search(&after).is_ok() {
            return Err(Inapplicable);
        }
        for ((src, dst, map), seams) in self.stages().into_iter().zip(&self.prepared_pause_seams) {
            map.check(src, dst)?;
            let edge = map
                .steps
                .iter()
                .find(|s| s.src[0] < after && after <= s.src[1])
                .ok_or(Invalid)?;
            let mut target = match edge.kind {
                MapKind::Copy => edge.dst[0] + (after - edge.src[0]),
                MapKind::Replace if after == edge.src[1] => edge.dst[1],
                _ => return Err(Inapplicable),
            };
            for s in map
                .steps
                .iter()
                .filter(|s| s.kind == MapKind::Insert && s.src[0] == after)
            {
                if let Some([a, b]) = s.owner {
                    if a < after && after < b {
                        return Err(Inapplicable);
                    }
                    if b == after {
                        target = s.dst[1];
                    }
                }
            }
            if seams.binary_search(&target).is_ok() {
                return Err(Inapplicable);
            }
            after = target;
        }
        Ok(after)
    }
}
#[cfg(test)]
#[path = "alignment_tests.rs"]
mod tests;

#[path = "alignment_line.rs"]
pub mod line;
