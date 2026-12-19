//! Optional broader transcription drafts for the Drama 3 editor only.
//! The fork's Russian profile produces an isolated linguistic reading, never engine tags.
use super::{letter_vowel, russian, KindOfPiece, Piece, Review};
use uccharan::profile::drama3::{preview_russian, RussianPreview, RussianUncertainty, Selection};

/// Produce the native Fish request for exactly one selected Han scalar.
/// Reject stale ranges, markup, text rewrites, non-Han, and invalid tone-number syllables.
pub fn mandarin_wire(
    source: &str, prepared: &str, start: usize, end: usize, literal: &str, reading: &str,
) -> Option<String> {
    use uccharan::profile::drama3::{preview_tagged, Reading};
    if source.trim() != prepared || start.checked_add(1)? != end || literal.chars().count() != 1 {
        return None;
    }
    let begin = source.char_indices().nth(start)?.0;
    let stop = begin.checked_add(literal.len())?;
    if source.get(begin..stop)? != literal { return None; }
    let trim = source.len() - source.trim_start().len();
    let bytes = begin.checked_sub(trim)?..stop.checked_sub(trim)?;
    let syllable=[reading];
    let choose=||Reading::MandarinPinyin(&syllable);
    match preview_tagged(prepared, Selection { bytes:bytes.clone(), expected:literal },choose()) {
        Ok(preview) => Some(preview.tagged_text()),
        Err(uccharan::profile::drama3::PreviewError::IncompleteSelection) => {
            // The pinned profile's boundary list predates Chinese book quotes and compact mixed
            // text. Only extend it for well-defined standalone punctuation/digits/Latin letters;
            // never detach a combining mark, VS or ZWJ, nor bypass the whole-source markup check.
            use unicode_segmentation::UnicodeSegmentation;
            if !prepared.grapheme_indices(true).any(|(i,g)| i==bytes.start && g==literal){return None;}
            let mut copy=prepared.to_string();
            let mut substitutions=Vec::new();
            if let Some((i,c))=prepared[..bytes.start].char_indices().next_back(){substitutions.push((i,c));}
            if let Some(c)=prepared[bytes.end..].chars().next(){substitutions.push((bytes.end,c));}
            if !substitutions.iter().any(|(_,c)|c.is_ascii_alphanumeric() || "《》〈〉【】〔〕".contains(*c)){return None;}
            // Use a one-byte placeholder per original byte to keep the same verified byte range.
            for (i,c) in substitutions.into_iter().rev() {
                if c.is_ascii_alphanumeric() || "《》〈〉【】〔〕".contains(c) {
                    copy.replace_range(i..i+c.len_utf8(), &" ".repeat(c.len_utf8()));
                }
            }
            let vetted=preview_tagged(&copy,Selection{bytes:bytes.clone(),expected:literal},choose()).ok()?;
            let mut exact=prepared.to_string();
            exact.replace_range(bytes,vetted.tagged_replacement());
            Some(exact)
        }
        Err(_) => None,
    }
}

/// Stable API provenance for the separate draft; the dependency revision is in both lockfiles.
pub const PROVIDER: &str = "alexeydott/uccharan/drama3-ru-draft-v1";

pub enum Suggestion {
    Draft { ipa: String, vowel: usize },
    ChooseVowel { count: usize },
}

/// Only supplement an unavailable ordinary reading in a previously checked snapshot.
/// The caller remains responsible for resolving the effective block engine and honoring
/// project revision, the person's grant and any protected annotations before calling here.
pub fn unlisted(
    source: &str,
    piece: &Piece<'_>,
    author_vowel: Option<usize>,
) -> Option<Suggestion> {
    if !matches!(
        piece.kind,
        KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary)
    ) || source.get(piece.range.clone()) != Some(piece.original)
    {
        return None;
    }
    let word = russian(piece.original, None).ok()?;
    // Do not infer acronym expansion or accept a digit/foreign letter, unowned plus,
    // stress disagreement, compound, or case where the written ё marks another vowel.
    if piece.original.chars().filter(|c| c.is_alphabetic()).count() > 1
        && !piece.original.chars().any(char::is_lowercase)
    {
        return None;
    }
    let count = word.spelling.chars().filter(|c| letter_vowel(*c)).count();
    let chosen = author_vowel.or(word.acute);
    if word.yo.iter().any(|&v| Some(v) != chosen)
        || author_vowel.zip(word.acute).is_some_and(|(a, b)| a != b)
    {
        return None;
    }
    let result = preview_russian(
        source,
        Selection {
            bytes: piece.range.clone(),
            expected: piece.original,
        },
        author_vowel,
    )
    .ok()?;
    match result {
        RussianPreview::Draft(d) if chosen == Some(d.vowel_index) => Some(Suggestion::Draft {
            ipa: d.ipa,
            vowel: d.vowel_index,
        }),
        // Even a monosyllabic rule-based draft is not filled in without an
        // author decision. With no mark/choice offer the original vowels, not a guess.
        RussianPreview::Draft(_) | RussianPreview::Uncertain(RussianUncertainty::NeedsStress)
            if chosen.is_none() =>
        {
            Some(Suggestion::ChooseVowel { count })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{suggest_block, RequestError};

    fn outcome(
        source: &str,
        word: &str,
        vowel: Option<usize>,
    ) -> Result<Option<Suggestion>, RequestError> {
        let preview = suggest_block(source, 0..source.chars().count(), &[])?;
        let piece = preview.pieces.iter().find(|p| p.original == word).unwrap();
        Ok(unlisted(source, piece, vowel))
    }

    #[test]
    fn drafts_require_exact_approved_stress_and_keep_other_constraints() {
        assert!(matches!(
            outcome("Светит луна́.", "луна́", None).unwrap(),
            Some(Suggestion::Draft { vowel: 1, .. })
        ));
        assert!(matches!(
            outcome("Светит луна.", "луна", None).unwrap(),
            Some(Suggestion::ChooseVowel { count: 2 })
        ));
        for (source, word, index) in [
            ("Светит луна́.", "луна́", Some(0)),
            ("Светит луна.", "луна", Some(2)),
            ("Светит лун+а.", "лун+а", Some(0)),
            ("Светит лунa.", "лунa", Some(1)),
            ("Светит лу-на.", "лу-на", Some(0)),
            ("Светит ООН.", "ООН", Some(0)),
            ("Сначала муку.", "муку", Some(0)), // audited word: never replace its resolution
            ("Уже коне́чно.", "коне́чно", Some(1)), // separately guarded context-dependent word
            ("Сначала семёнов.", "семёнов", Some(0)), // conflicts with original ё
        ] {
            assert!(outcome(source, word, index).unwrap().is_none(), "{word}");
        }
    }
}
