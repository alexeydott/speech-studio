//! A bounded, read-only Russian word-IPA proposal. This is not a renderer.
//!
//! The caller owns the target language, project revision, exact original text
//! and any explicit stress decisions. No part of the output is a TTS command.

use std::{collections::BTreeMap, ops::Range};
use uccharan::cyr::{self, Kind, Style};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};
use unicode_segmentation::UnicodeSegmentation;

pub mod drama3;
pub mod stress_ru;

pub const PROVENANCE: &str = "uccharan-1.2.2/audited-ru-word-ipa-v1";
pub const MAX_SOURCE_BYTES: usize = 128 * 1024;
pub const MAX_SELECTION_BYTES: usize = 16 * 1024;
pub const MAX_WORDS: usize = 256;
const MAX_WORD_BYTES: usize = 96;
const ACUTE: char = '\u{0301}';
const PRIMARY: char = 'ˈ';

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    WrittenAcute,
    WrittenPlus,
    AuthorChoice,
    AcceptedDictionary,
    /// An independently checked isolated-word norm, not sentence emphasis.
    AuditedWord,
    /// Closed-list reranking or a separately checked context hint, not a choice.
    ContextReview,
}

/// A checked external choice, not a bare integer emitted by a model.
/// The application must resolve an accepted dictionary result back to this
/// source range, not reuse UTF-16 or prepared/norm-text offsets.
#[derive(Clone, Debug)]
pub struct StressChoice<'a> {
    pub range: Range<usize>,
    pub exact: &'a str,
    pub vowel: usize,
    pub origin: Origin,
}

/// Same verified choice, addressed by the application's original Unicode
/// scalar coordinates. These are not JavaScript UTF-16 indices.
#[derive(Clone, Debug)]
pub struct ScalarStressChoice<'a> {
    pub range: Range<usize>,
    pub exact: &'a str,
    pub vowel: usize,
    pub origin: Origin,
}

/// Receipt from the application's existing stress parser. All coordinates
/// refer to the original block. The ordinary preview never discovers a '+'.
#[derive(Clone, Debug)]
pub struct ParsedPlus<'a> {
    pub word: Range<usize>,
    pub exact: &'a str,
    pub plus_scalar: usize,
}

/// An existing author-controlled annotation. A token touching this exact
/// original range gets no generated reading; its current IPA is not input.
#[derive(Clone, Debug)]
pub struct ProtectedSpan<'a> {
    pub range: Range<usize>,
    pub exact: &'a str,
}

#[derive(Default)]
pub struct ProposalInputs<'a> {
    pub choices: &'a [ScalarStressChoice<'a>],
    pub parsed_plus: &'a [ParsedPlus<'a>],
    pub protected: &'a [ProtectedSpan<'a>],
}

struct CheckedPlus<'a> {
    word: Range<usize>,
    exact: &'a str,
    plus_byte: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    TooLarge,
    InvalidSelection,
    SplitWord,
    UnsafeMarkup,
    InvalidChoiceAnchor,
    DuplicateChoice,
    InvalidPlusAnchor,
    InvalidProtectedAnchor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Review {
    DifferentOrMixedLanguage,
    LiteralPlus,
    CompoundOrLineHyphen,
    InvalidMark,
    ConflictingStress,
    ContextDependentReading,
    OutsideAuditedVocabulary,
    StressNotAudited,
    PhoneticContractMismatch,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    /// Word only, no brackets and no engine-specific tokens. Phrases do not
    /// become continuous IPA here: cross-word assimilation is not modelled.
    pub ipa: String,
    pub stressed_vowel: usize,
    pub canonical_spelling: String,
    pub origin: Origin,
    pub uses_orthoepic_exception: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KindOfPiece {
    Gap,
    ProtectedAuthorReading,
    Proposal(Candidate),
    LexicalOption(Candidate),
    ContextOption(Candidate),
    ConflictingReadings {
        written: Candidate,
        alternative: Candidate,
    },
    NeedsStress {
        vowel_choices: Vec<usize>,
    },
    ReadManually(Review),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece<'a> {
    /// Half-open UTF-8 bytes in the original snapshot, never normalized-text offsets.
    pub range: Range<usize>,
    pub scalar_range: Range<usize>,
    pub original: &'a str,
    pub kind: KindOfPiece,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview<'a> {
    pub selected: Range<usize>,
    pub selected_scalars: Range<usize>,
    pub pieces: Vec<Piece<'a>>,
}

#[derive(Clone, Copy)]
enum Start {
    Initial,
    CheckedOnset(&'static str),
}

#[derive(Clone, Copy)]
struct Checked {
    word: &'static str,
    vowel: usize,
    start: Start,
    sht: bool,
    tie_ch: bool,
}

const fn word(word: &'static str, vowel: usize, start: Start) -> Checked {
    Checked {
        word,
        vowel,
        start,
        sht: false,
        tie_ch: false,
    }
}

use Start::{CheckedOnset, Initial};

// Independently scoped orthography, word pronunciation and onset fixtures;
// this is intentionally not an automatic dictionary of Russian. Adding a
// spelling or a second pronunciation requires its own pronunciation checks.
const CHECKED: &[Checked] = &[
    word("замок", 0, Initial),
    word("замок", 1, CheckedOnset("m")),
    word("мука", 0, Initial),
    word("мука", 1, CheckedOnset("k")),
    word("муку", 0, Initial),
    word("муку", 1, CheckedOnset("k")),
    Checked {
        sht: true,
        ..word("что", 0, Initial)
    },
    Checked {
        sht: true,
        ..word("чтобы", 0, Initial)
    },
    Checked {
        tie_ch: true,
        ..word("вечер", 0, Initial)
    },
    word("ветер", 0, Initial),
    word("мат", 0, Initial),
    word("мать", 0, Initial),
    word("ёлка", 0, Initial),
    word("ещё", 1, CheckedOnset("ɕː")),
    word("ирис", 0, Initial),
    word("ирис", 1, CheckedOnset("rʲ")),
    word("хлопок", 0, Initial),
    word("хлопок", 1, CheckedOnset("p")),
    word("мама", 0, Initial),
    word("стол", 0, Initial),
    word("слово", 0, Initial),
    word("дом", 0, Initial),
    word("река", 1, CheckedOnset("k")),
    word("книга", 0, Initial),
];

// Do not accept every word that has only one listed test or one vowel as
// unambiguous. These complete, independently checked ordinary forms only
// get a low-commitment isolated-word suggestion, not sentence approval.
const CHECKED_UNAMBIGUOUS: &[&str] = &[
    "вечер",
    "ветер",
    "мат",
    "мать",
    "ёлка",
    "мама",
    "стол",
    "слово",
    "дом",
    "река",
    "книга",
];

/// Distinct independently audited spelling/stress pairs, for coverage checks
/// by callers. This inventory is not a list of renderer capabilities.
pub fn audited_readings() -> impl Iterator<Item = (&'static str, usize)> {
    CHECKED.iter().map(|reading| (reading.word, reading.vowel))
}

fn ru_letter(c: char) -> bool {
    ('а'..='я').contains(&c) || c == 'ё'
}

fn letter_vowel(c: char) -> bool {
    "аеёиоуыэюя".contains(c)
}

fn ipa_vowel(c: char) -> bool {
    "aɐɑæeɛəɘɨiɪoɔɵuʊʉyɯ".contains(c)
}

fn hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}' | '\u{00ad}')
}

fn token_member(cluster: &str) -> bool {
    cluster.chars().next().is_some_and(|c| {
        c.is_alphanumeric()
            || is_combining_mark(c)
            || hyphen(c)
            || matches!(c, '_' | '+' | '\'' | '’' | '\u{200c}' | '\u{200d}')
    })
}

fn tokens(text: &str) -> (Vec<Range<usize>>, Vec<usize>) {
    let mut groups = Vec::new();
    let mut start = None;
    let mut boundaries = Vec::new();
    for (offset, g) in text.grapheme_indices(true) {
        boundaries.push(offset);
        if token_member(g) {
            start.get_or_insert(offset);
        } else if let Some(first) = start.take() {
            groups.push(first..offset);
        }
    }
    if let Some(first) = start {
        groups.push(first..text.len());
    }
    boundaries.push(text.len());
    (groups, boundaries)
}

/// A lexical boundary in the unmodified UTF-8 input, shared with the manual
/// author editor. This does not claim that the token is supported by a profile.
pub fn is_complete_token(original: &str, byte_span: Range<usize>) -> bool {
    original.len() <= MAX_SOURCE_BYTES
        && tokens(original)
            .0
            .into_iter()
            .any(|token| token == byte_span)
}

fn wrapped_hyphen(text: &str, before: &Range<usize>, after: &Range<usize>) -> bool {
    let gap = &text[before.end..after.start];
    text[before.clone()].chars().next_back().is_some_and(hyphen)
        && gap.bytes().filter(|b| *b == b'\n').count() == 1
        && gap.chars().all(char::is_whitespace)
        && text[after.clone()]
            .chars()
            .flat_map(char::to_lowercase)
            .next()
            .is_some_and(ru_letter)
}

struct WordMarks {
    spelling: String,
    acute: Option<usize>,
    plus: Option<usize>,
    yo: Vec<usize>,
}

fn russian(surface: &str, owned_plus: Option<usize>) -> Result<WordMarks, Review> {
    if surface.len() > MAX_WORD_BYTES {
        return Err(Review::OutsideAuditedVocabulary);
    }
    if surface.chars().any(hyphen) {
        return Err(Review::CompoundOrLineHyphen);
    }
    let (source, plus) = if let Some(at) = owned_plus {
        let (left, right) = surface.split_at_checked(at).ok_or(Review::InvalidMark)?;
        let tail = right.strip_prefix('+').ok_or(Review::InvalidMark)?;
        if left.contains('+')
            || tail.contains('+')
            || !tail
                .nfc()
                .flat_map(char::to_lowercase)
                .next()
                .is_some_and(letter_vowel)
        {
            return Err(Review::InvalidMark);
        }
        let vowel = left
            .nfc()
            .flat_map(char::to_lowercase)
            .filter(|c| letter_vowel(*c))
            .count();
        (
            std::borrow::Cow::Owned(format!("{left}{tail}")),
            Some(vowel),
        )
    } else {
        if surface.contains('+') {
            return Err(Review::LiteralPlus);
        }
        (std::borrow::Cow::Borrowed(surface), None)
    };
    let canonical: String = source.nfc().flat_map(char::to_lowercase).nfc().collect();
    let mut spelling = String::new();
    let mut previous_is_vowel = false;
    let mut vowels = 0usize;
    let mut accent = None;
    let mut yo = Vec::new();
    for c in canonical.chars() {
        if c == ACUTE {
            if !previous_is_vowel || accent.is_some() {
                return Err(Review::InvalidMark);
            }
            accent = Some(vowels - 1);
            previous_is_vowel = false;
        } else if ru_letter(c) {
            previous_is_vowel = letter_vowel(c);
            if c == 'ё' {
                yo.push(vowels);
            }
            vowels += usize::from(previous_is_vowel);
            spelling.push(c);
        } else if is_combining_mark(c) {
            return Err(Review::InvalidMark);
        } else {
            return Err(Review::DifferentOrMixedLanguage);
        }
    }
    if vowels == 0 {
        return Err(Review::OutsideAuditedVocabulary);
    }
    Ok(WordMarks {
        spelling,
        acute: accent,
        plus,
        yo,
    })
}

fn accent_word(spelling: &str, stressed: usize) -> String {
    let mut v = 0usize;
    let mut out = String::with_capacity(spelling.len() + 2);
    for c in spelling.chars() {
        out.push(c);
        if letter_vowel(c) {
            if v == stressed && c != 'ё' {
                out.push(ACUTE);
            }
            v += 1;
        }
    }
    out
}

fn ipa_at_checked_onset(rule: &Checked, marked: &str) -> Option<String> {
    // cyr::mark_name returns raw marked words before ordinary lexical respell.
    // In this pilot only the two enumerated ordinary forms whitelist /ʂt/.
    let prepared = if rule.sht {
        marked.replacen('ч', "ш", 1)
    } else {
        marked.to_owned()
    };
    let raw = cyr::read(Kind::Ru, &prepared, Style::Improved);
    let (left, right) = raw.split_once(PRIMARY)?;
    if !right.chars().next().is_some_and(ipa_vowel)
        || right.contains(PRIMARY)
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, 'ˌ' | '<' | '>' | '|'))
    {
        return None;
    }
    let mut ipa = match rule.start {
        Initial if !left.chars().any(ipa_vowel) => format!("{PRIMARY}{left}{right}"),
        CheckedOnset(onset) => {
            let prefix = left.strip_suffix(onset)?;
            if !prefix.chars().any(ipa_vowel) {
                return None;
            }
            format!("{prefix}{PRIMARY}{onset}{right}")
        }
        _ => return None,
    };
    // This is a deliberately enumerated word-internal affricate, not a
    // replacement across morpheme/word boundaries or an engine projection.
    if rule.tie_ch {
        if ipa.matches("tɕ").count() != 1 {
            return None;
        }
        ipa = ipa.replacen("tɕ", "t͡ɕ", 1);
    }
    Some(ipa)
}

fn checked_candidate(
    allowed: &[&Checked],
    word: &WordMarks,
    vowel: usize,
    origin: Origin,
) -> Result<Candidate, Review> {
    if word.yo.iter().any(|p| *p != vowel) {
        return Err(Review::ConflictingStress);
    }
    let rule = allowed
        .iter()
        .find(|r| r.vowel == vowel)
        .ok_or(Review::StressNotAudited)?;
    let marked = accent_word(&word.spelling, vowel);
    let ipa = ipa_at_checked_onset(rule, &marked).ok_or(Review::PhoneticContractMismatch)?;
    Ok(Candidate {
        ipa,
        stressed_vowel: vowel,
        canonical_spelling: marked,
        origin,
        uses_orthoepic_exception: rule.sht,
    })
}

fn propose_word(
    surface: &str,
    choice: Option<&StressChoice<'_>>,
    owned_plus: Option<usize>,
) -> KindOfPiece {
    let word = match russian(surface, owned_plus) {
        Ok(parts) => parts,
        Err(reason) => return KindOfPiece::ReadManually(reason),
    };
    if word.spelling == "конечно" {
        return KindOfPiece::ReadManually(Review::ContextDependentReading);
    }
    let allowed: Vec<&Checked> = CHECKED.iter().filter(|r| r.word == word.spelling).collect();
    if allowed.is_empty() {
        return KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary);
    }
    let written = match (word.acute, word.plus) {
        (Some(a), Some(p)) if a != p => {
            return KindOfPiece::ReadManually(Review::ConflictingStress)
        }
        (Some(a), _) => Some((a, Origin::WrittenAcute)),
        (None, Some(p)) => Some((p, Origin::WrittenPlus)),
        (None, None) => None,
    };
    if let (Some((v, src)), Some(choice)) = (written, choice) {
        if v != choice.vowel {
            return match (
                checked_candidate(&allowed, &word, v, src),
                checked_candidate(&allowed, &word, choice.vowel, choice.origin),
            ) {
                (Ok(written), Ok(alternative)) => KindOfPiece::ConflictingReadings {
                    written,
                    alternative,
                },
                _ => KindOfPiece::ReadManually(Review::ConflictingStress),
            };
        }
    }
    // Even spelling with ё alone is not expanded into an application's
    // dictionary or assumed to identify the sole stress of any Russian word.
    let known = (allowed.len() == 1 && CHECKED_UNAMBIGUOUS.contains(&word.spelling.as_str()))
        .then(|| (allowed[0].vowel, Origin::AuditedWord));
    let Some((vowel, origin)) = written.or(choice.map(|c| (c.vowel, c.origin))).or(known) else {
        return KindOfPiece::NeedsStress {
            vowel_choices: allowed.iter().map(|r| r.vowel).collect(),
        };
    };
    match checked_candidate(&allowed, &word, vowel, origin) {
        Ok(c) if c.origin == Origin::ContextReview => KindOfPiece::ContextOption(c),
        Ok(c) if c.origin == Origin::AuditedWord => KindOfPiece::LexicalOption(c),
        Ok(c) => KindOfPiece::Proposal(c),
        Err(reason) => KindOfPiece::ReadManually(reason),
    }
}

/// Build a lossless preview of one word or several selected paragraphs.
/// This API has no path, synth, write, online resource, or model argument.
/// For unsupported words the original bytes are retained and labelled.
pub fn propose<'a>(
    original: &'a str,
    selection: Range<usize>,
    choices: &[StressChoice<'_>],
) -> Result<Preview<'a>, RequestError> {
    if original.len() > MAX_SOURCE_BYTES {
        return Err(RequestError::TooLarge);
    }
    propose_with_offsets(
        original,
        selection,
        choices,
        &[],
        &[],
        &scalar_offsets(original),
    )
}

fn scalar_offsets(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(offset, _)| offset)
        .chain([text.len()])
        .collect()
}

fn bytes_of_scalars(offsets: &[usize], at: &Range<usize>) -> Option<Range<usize>> {
    if at.start >= at.end {
        return None;
    }
    Some(*offsets.get(at.start)?..*offsets.get(at.end)?)
}

/// Adapter for the editor's draft layer. The caller must pass the confirmed
/// language and exact immutable block snapshot, and bind to its own revision
/// and hash; this pure Rust function does not open or modify that block.
pub fn suggest_block<'a>(
    original: &'a str,
    selection: Range<usize>,
    choices: &[ScalarStressChoice<'_>],
) -> Result<Preview<'a>, RequestError> {
    suggest_block_with_parsed_plus(original, selection, choices, &[])
}

/// Opt-in to exact parser receipts. They are never inferred from arbitrary
/// project text. A caller may explicitly supply a reviewed context choice via
/// the choice input (including in `propose`); it remains a non-authoritative option.
pub fn suggest_block_with_parsed_plus<'a>(
    original: &'a str,
    selection: Range<usize>,
    choices: &[ScalarStressChoice<'_>],
    parsed_plus: &[ParsedPlus<'_>],
) -> Result<Preview<'a>, RequestError> {
    suggest_with(
        original,
        selection,
        ProposalInputs {
            choices,
            parsed_plus,
            protected: &[],
        },
    )
}

/// Read-only full interface. Protected spans take precedence before any
/// linguistic candidate is generated; rejected or conflicting data never
/// changes the saved text or its reading.
pub fn suggest_with<'a>(
    original: &'a str,
    selection: Range<usize>,
    input: ProposalInputs<'_>,
) -> Result<Preview<'a>, RequestError> {
    let ProposalInputs {
        choices,
        parsed_plus,
        protected,
    } = input;
    if original.len() > MAX_SOURCE_BYTES
        || choices.len() > MAX_WORDS
        || parsed_plus.len() > MAX_WORDS
        || protected.len() > MAX_WORDS
    {
        return Err(RequestError::TooLarge);
    }
    let offsets = scalar_offsets(original);
    let bytes = bytes_of_scalars(&offsets, &selection).ok_or(RequestError::InvalidSelection)?;
    let choices = choices
        .iter()
        .map(|choice| {
            Ok(StressChoice {
                range: bytes_of_scalars(&offsets, &choice.range)
                    .ok_or(RequestError::InvalidChoiceAnchor)?,
                exact: choice.exact,
                vowel: choice.vowel,
                origin: choice.origin,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let plus = parsed_plus
        .iter()
        .map(|p| {
            let word =
                bytes_of_scalars(&offsets, &p.word).ok_or(RequestError::InvalidPlusAnchor)?;
            let plus_byte = *offsets
                .get(p.plus_scalar)
                .ok_or(RequestError::InvalidPlusAnchor)?;
            Ok(CheckedPlus {
                word,
                exact: p.exact,
                plus_byte,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let protected = protected
        .iter()
        .map(|anchor| {
            let at = bytes_of_scalars(&offsets, &anchor.range)
                .ok_or(RequestError::InvalidProtectedAnchor)?;
            if original.get(at.clone()) != Some(anchor.exact) {
                return Err(RequestError::InvalidProtectedAnchor);
            }
            Ok(at)
        })
        .collect::<Result<Vec<_>, _>>()?;
    propose_with_offsets(original, bytes, &choices, &plus, &protected, &offsets)
}

fn propose_with_offsets<'a>(
    original: &'a str,
    selection: Range<usize>,
    choices: &[StressChoice<'_>],
    parsed_plus: &[CheckedPlus<'_>],
    protected: &[Range<usize>],
    offsets: &[usize],
) -> Result<Preview<'a>, RequestError> {
    if original.len() > MAX_SOURCE_BYTES
        || selection.end.saturating_sub(selection.start) > MAX_SELECTION_BYTES
        || choices.len() > MAX_WORDS
    {
        return Err(RequestError::TooLarge);
    }
    let selected = original
        .get(selection.clone())
        .ok_or(RequestError::InvalidSelection)?;
    if selected.is_empty() {
        return Err(RequestError::InvalidSelection);
    }
    // The full surrounding block is required to avoid proposing text within
    // raw engine markup whose opening tag is outside the selection.
    if original.contains("<|phoneme_") {
        return Err(RequestError::UnsafeMarkup);
    }
    let (words, graphemes) = tokens(original);
    if graphemes.binary_search(&selection.start).is_err()
        || graphemes.binary_search(&selection.end).is_err()
    {
        return Err(RequestError::InvalidSelection);
    }
    let mut selected_words = Vec::new();
    let mut by_start = BTreeMap::new();
    for (i, range) in words.iter().enumerate() {
        if range.end <= selection.start || range.start >= selection.end {
            continue;
        }
        if range.start < selection.start || range.end > selection.end {
            return Err(RequestError::SplitWord);
        }
        if selected_words.len() == MAX_WORDS {
            return Err(RequestError::TooLarge);
        }
        by_start.insert(range.start, (range.end, None, None));
        selected_words.push((i, range));
    }
    for choice in choices {
        let Some((end, saved, _)) = by_start.get_mut(&choice.range.start) else {
            return Err(RequestError::InvalidChoiceAnchor);
        };
        if choice.range.end != *end
            || original.get(choice.range.clone()) != Some(choice.exact)
            || matches!(
                choice.origin,
                Origin::WrittenAcute | Origin::WrittenPlus | Origin::AuditedWord
            )
        {
            return Err(RequestError::InvalidChoiceAnchor);
        }
        if saved.replace(choice).is_some() {
            return Err(RequestError::DuplicateChoice);
        }
    }
    for mark in parsed_plus {
        let Some((end, _, saved)) = by_start.get_mut(&mark.word.start) else {
            return Err(RequestError::InvalidPlusAnchor);
        };
        if mark.word.end != *end
            || !mark.word.contains(&mark.plus_byte)
            || original.get(mark.word.clone()) != Some(mark.exact)
            || original.as_bytes().get(mark.plus_byte) != Some(&b'+')
            || saved.replace(mark.plus_byte - mark.word.start).is_some()
        {
            return Err(RequestError::InvalidPlusAnchor);
        }
    }

    let mut pieces = Vec::with_capacity(2 * selected_words.len() + 1);
    let to_scalar = |range: &Range<usize>| {
        offsets
            .binary_search(&range.start)
            .expect("anchored UTF-8 start")
            ..offsets
                .binary_search(&range.end)
                .expect("anchored UTF-8 end")
    };
    let mut push = |range: Range<usize>, kind| {
        pieces.push(Piece {
            original: &original[range.clone()],
            scalar_range: to_scalar(&range),
            range,
            kind,
        });
    };
    let mut cursor = selection.start;
    for (i, range) in selected_words {
        if cursor < range.start {
            push(cursor..range.start, KindOfPiece::Gap);
        }
        let from_previous = i
            .checked_sub(1)
            .is_some_and(|p| wrapped_hyphen(original, &words[p], range));
        let joins_next = words
            .get(i + 1)
            .is_some_and(|n| wrapped_hyphen(original, range, n));
        let state = if protected
            .iter()
            .any(|r| r.start < range.end && range.start < r.end)
        {
            KindOfPiece::ProtectedAuthorReading
        } else if from_previous || joins_next {
            KindOfPiece::ReadManually(Review::CompoundOrLineHyphen)
        } else {
            let (_, choice, plus) = by_start[&range.start];
            propose_word(&original[range.clone()], choice, plus)
        };
        push(range.clone(), state);
        cursor = range.end;
    }
    if cursor < selection.end {
        push(cursor..selection.end, KindOfPiece::Gap);
    }
    Ok(Preview {
        selected_scalars: to_scalar(&selection),
        selected: selection,
        pieces,
    })
}
