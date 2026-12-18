//! Exact scalar ranges for a single, authored Russian-word audition.
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

const ACUTE: char = '\u{301}';
const DIAERESIS: char = '\u{308}';
const RU_VOWELS: &str = "аеёиоуыэюяАЕЁИОУЫЭЮЯ";
const IPA_VOWELS: &str = "aeiouɐɑəɪʊɨɵɛʉɔɘ";
const IPA_PHONES: &str = "pbtdkgɡfvszxɣrlmnjŋʂʐʃʒɕɟçʑʲːˈ͡";

fn ru_letter(c: char) -> bool {
    matches!(c, 'А'..='я' | 'ё' | 'Ё')
}

#[derive(Debug, Serialize)]
pub(super) struct Word {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub vowels: Vec<char>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub start: usize,
    pub end: usize,
    pub vowel: usize,
    pub ipa: Option<String>,
}

fn plain_char(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            ',' | '.' | '!' | '?' | ':' | ';' | '…' | '«' | '»' | '„' | '“' | '"' | '—' | '–'
        )
}

fn joiner(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(*c, '+' | ACUTE))
        .collect::<String>()
        .nfc()
        .collect()
}

fn consume_word(cs: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < cs.len() {
        let c = cs[i];
        let before = i.checked_sub(1).and_then(|j| cs.get(j)).copied();
        let after = cs.get(i + 1).copied();
        if !(ru_letter(c)
            || c == '+' && after.is_some_and(|v| RU_VOWELS.contains(v))
            || c == ACUTE && before.is_some_and(|v| RU_VOWELS.contains(v) || v == DIAERESIS)
            || c == DIAERESIS && matches!(before, Some('е' | 'Е'))
            || joiner(c)
                && before.is_some_and(ru_letter)
                && after.is_some_and(|x| ru_letter(x) || x == '+'))
        {
            break;
        }
        i += 1;
    }
    (i > start).then_some(i)
}

pub(super) fn words(text: &str) -> Option<Vec<Word>> {
    let cs: Vec<_> = text.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < cs.len() {
        if plain_char(cs[i]) {
            i += 1;
            continue;
        }
        let end = consume_word(&cs, i)?;
        let text: String = cs[i..end].iter().collect();
        let vowels = clean(&text)
            .chars()
            .filter(|c| RU_VOWELS.contains(*c))
            .collect();
        out.push(Word {
            start: i,
            end,
            text,
            vowels,
        });
        i = end;
    }
    (!out.is_empty()).then_some(out)
}

impl Word {
    pub fn eligible(&self) -> bool {
        self.vowels.len() >= 2 && !self.text.contains(joiner)
    }

    fn same_written(&self, other: &Self) -> bool {
        clean(&self.text) == clean(&other.text)
    }

    fn range(&self, line: &str) -> Range<usize> {
        let mut offsets = line.char_indices().map(|(i, _)| i).chain([line.len()]);
        let start = offsets.nth(self.start).unwrap();
        start..offsets.nth(self.end - self.start - 1).unwrap()
    }
}

fn explicit(word: &Word, vowel: usize) -> Option<String> {
    let c = *word.vowels.get(vowel)?;
    if !matches!(c, 'ё' | 'Ё') && word.vowels.iter().any(|v| matches!(v, 'ё' | 'Ё')) {
        return None;
    }
    let mut result = String::new();
    let mut n = 0;
    for c in clean(&word.text).chars() {
        if RU_VOWELS.contains(c) {
            if n == vowel && !matches!(c, 'ё' | 'Ё') {
                result.push('+');
            }
            n += 1;
        }
        result.push(c);
    }
    Some(result)
}

fn manual_ipa(value: &str, word: &Word, vowel: usize) -> Option<String> {
    if value.len() > 96
        || value
            .chars()
            .any(|c| !IPA_PHONES.contains(c) && !IPA_VOWELS.contains(c))
    {
        return None;
    }
    let (before, after) = value.split_once('ˈ')?;
    let count = |s: &str| s.chars().filter(|c| IPA_VOWELS.contains(*c)).count();
    if after.contains('ˈ')
        || count(before) != vowel
        || count(after) == 0
        || count(value) != word.vowels.len()
        || !after.starts_with(|c| {
            IPA_VOWELS.contains(c) || IPA_PHONES.contains(c) && !matches!(c, 'ʲ' | 'ː' | '͡')
        })
    {
        return None;
    }
    if word.vowels.get(vowel).is_none()
        || word.vowels.iter().any(|c| matches!(c, 'ё' | 'Ё'))
            && !matches!(word.vowels[vowel], 'ё' | 'Ё')
    {
        return None;
    }
    Some(format!("<|phoneme_start|>{value}<|phoneme_end|>"))
}

/// All visibly written words, punctuation and spacing must survive preparation.
/// Never apply a raw offset to a normalized result or guess by searching text.
pub(super) fn overlay(
    source: &str,
    prepared: &str,
    selection: &Selection,
    ipa: bool,
) -> Option<String> {
    let a = words(source)?;
    let b = words(prepared)?;
    if clean(source.trim()) != clean(prepared.trim())
        || a.len() != b.len()
        || !a.iter().zip(&b).all(|(x, y)| x.same_written(y))
    {
        return None;
    }
    let pos = a
        .iter()
        .position(|w| w.eligible() && (w.start, w.end) == (selection.start, selection.end))?;
    let word = &b[pos];
    let replacement = match (ipa, selection.ipa.as_deref()) {
        (false, None) => explicit(word, selection.vowel)?,
        (true, Some(value)) => manual_ipa(value, word, selection.vowel)?,
        _ => return None,
    };
    let mut out = prepared.to_owned();
    out.replace_range(word.range(prepared), &replacement);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(text: &str, word: usize, vowel: usize, ipa: Option<&str>) -> Selection {
        let words = words(text).unwrap();
        Selection {
            start: words[word].start,
            end: words[word].end,
            vowel,
            ipa: ipa.map(str::to_owned),
        }
    }

    #[test]
    fn only_selected_occurrence_changes_and_offsets_are_unicode_scalars() {
        let source = "«За́мок и замок».";
        let select = choose(source, 2, 1, None);
        assert_eq!(
            overlay(source, "«З+амок и з+амок».", &select, false).as_deref(),
            Some("«З+амок и зам+ок».")
        );
        assert!(overlay(source, "«З+амок и замки».", &select, false).is_none());
        assert!(overlay(
            source,
            source,
            &Selection {
                end: select.end - 1,
                ..select
            },
            false
        )
        .is_none());
        assert_eq!(source, "«За́мок и замок».");
    }

    #[test]
    fn preserves_yo_and_never_implicitly_rewrites_e_or_another_word() {
        let source = "се\u{308}ла села";
        let second = choose(source, 1, 1, None);
        assert_eq!(
            overlay(source, "сёла с+ела", &second, false).as_deref(),
            Some("сёла сел+а")
        );
        assert!(overlay(source, "села села", &second, false).is_none());
        assert!(overlay(source, "сёла села", &choose(source, 0, 1, None), false).is_none());
    }

    #[test]
    fn rejects_injection_mode_mismatch_unsafe_context_and_wrong_ipa_stress() {
        let s = "В этот тёплый весенний вечер мы решили отправиться на творческий вечер.";
        let selection = choose(s, 4, 0, Some("ˈvʲeːtʃʲər"));
        assert_eq!(overlay(s, s, &selection, true).as_deref(), Some("В этот тёплый весенний <|phoneme_start|>ˈvʲeːtʃʲər<|phoneme_end|> мы решили отправиться на творческий вечер."));
        assert!(overlay(s, s, &selection, false).is_none());
        for content in [
            "ˈvʲeː<tʃʲər",
            "vʲeːˈtʃʲər",
            "ˈvʲetʃʲær",
            "ˈvʲeːtʃʲˈər",
            "ˈvʲeːtʃʲər [emphasis]",
        ] {
            assert!(
                overlay(s, s, &choose(s, 4, 0, Some(content)), true).is_none(),
                "{content}"
            );
        }
        for text in [
            "Замок <tag> замок",
            "Замок 2 раза",
            "[emphasis] замок",
            "audio замок",
        ] {
            assert!(words(text).is_none(), "{text}");
        }
        assert!(!words("всё-таки замок").unwrap()[0].eligible());
    }
}
