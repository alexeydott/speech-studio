//! Exact scalar ranges for a single, authored Russian-word audition.
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

const ACUTE: char = '\u{301}';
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

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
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

pub(super) fn compatible(source: &str, prepared: &str) -> bool {
    clean(source.trim()) == clean(prepared.trim()) && words(prepared).is_some()
}

fn russian_grapheme(g: &str) -> Option<char> {
    let mut n = g.nfc();
    let c = n.next().filter(|c| ru_letter(*c))?;
    if let Some(mark) = n.next() {
        if mark != ACUTE || !RU_VOWELS.contains(c) || n.next().is_some() {
            return None;
        }
    }
    Some(c)
}

fn word_end(groups: &[(usize, usize, &str)], start: usize) -> Option<usize> {
    let letter = |i: usize| groups.get(i).and_then(|g| russian_grapheme(g.2));
    let plus_vowel = |i: usize| {
        groups.get(i).is_some_and(|g| g.2 == "+")
            && letter(i + 1).is_some_and(|c| RU_VOWELS.contains(c))
    };
    let mut i = start;
    while let Some((_, _, g)) = groups.get(i) {
        if !(letter(i).is_some()
            || plus_vowel(i)
            || g.starts_with(joiner)
                && g.chars().count() == 1
                && i > start
                && letter(i - 1).is_some()
                && (letter(i + 1).is_some() || plus_vowel(i + 1)))
        {
            break;
        }
        i += 1;
    }
    (i > start).then_some(i)
}

pub(super) fn words(text: &str) -> Option<Vec<Word>> {
    let mut scalars = 0;
    let groups: Vec<_> = text
        .grapheme_indices(true)
        .map(|(byte, grp)| {
            let start = scalars;
            scalars += grp.chars().count();
            (byte, start, grp)
        })
        .collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < groups.len() {
        if groups[i].2.chars().all(plain_char) {
            i += 1;
            continue;
        }
        let end = word_end(&groups, i)?;
        let (end_byte, end_scalar) = groups
            .get(end)
            .map_or((text.len(), scalars), |g| (g.0, g.1));
        let word = text[groups[i].0..end_byte].to_owned();
        let vowels = clean(&word)
            .chars()
            .filter(|c| RU_VOWELS.contains(*c))
            .collect();
        out.push(Word {
            start: groups[i].1,
            end: end_scalar,
            text: word,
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

pub(super) struct ListeningTarget {
    pub line: String,
    pub ordinal: usize,
    pub expected: usize,
    pub vowels: usize,
    pub other_words: bool,
}

/// Identifies the authored occurrence without telling the listener its expected stress.
pub(super) fn listening_target(source: &str, selection: &Selection) -> Option<ListeningTarget> {
    let words = words(source)?;
    let at = words.iter().position(|w| w.eligible() && (w.start, w.end) == (selection.start, selection.end))?;
    let word = &words[at];
    word.vowels.get(selection.vowel)?;
    let mut marked = source.to_owned();
    let range = word.range(source);
    marked.insert(range.end, '⟧');
    marked.insert(range.start, '⟦');
    Some(ListeningTarget {
        line: clean(&marked).split_whitespace().collect::<Vec<_>>().join(" "),
        ordinal: at + 1,
        expected: selection.vowel + 1,
        vowels: word.vowels.len(),
        other_words: words.len() > 1,
    })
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
    ipa_shape(value, word, vowel, "")?;
    Some(format!("<|phoneme_start|>{value}<|phoneme_end|>"))
}

fn ipa_shape(value: &str, word: &Word, vowel: usize, extra_phones: &str) -> Option<()> {
    if value.len() > 96
        || value
            .chars()
            .any(|c| !IPA_PHONES.contains(c) && !IPA_VOWELS.contains(c) && !extra_phones.contains(c))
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
                || extra_phones.contains(c)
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
    Some(())
}

/// Linguistic note validation, not the stricter admitted Drama wire profile.
/// The offline proposer writes the hard lateral ɫ, which is safe to preserve
/// in a note but is not on the installed trial profile's allowlist.
pub(super) fn ipa_vowel(literal: &str, ipa: &str) -> Option<usize> {
    let [word]: [Word; 1] = words(literal)?.try_into().ok()?;
    if word.text != literal || literal.contains(joiner) {
        return None;
    }
    let vowel = ipa.split_once('ˈ')?.0.chars().filter(|c| IPA_VOWELS.contains(*c)).count();
    ipa_shape(ipa, &word, vowel, "ɫ")?;
    Some(vowel)
}

pub(super) fn ipa_note_has_admitted_trial(literal: &str, ipa: &str) -> bool {
    let Some(vowel)=ipa_vowel(literal,ipa) else {return false;};
    words(literal).is_some_and(|words|words[0].eligible() &&
        ipa_shape(ipa,&words[0],vowel,"").is_some())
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
    fn manual_ipa_replaces_last_muku_without_an_extra_m_or_changing_early_flour() {
        let source = "Свежая белая мука́ рассыпалась по столу, и уборка превратилась в настоящую муку.";
        let baseline = "Свежая белая мука рассыпалась по столу, и уборка превратилась в настоящую муку.";
        let last = words(source).unwrap().len() - 1;
        let selection = choose(source, last, 0, Some("ˈmukʊ"));
        let exact = overlay(source, baseline, &selection, true).unwrap();
        assert_eq!(exact, "Свежая белая мука рассыпалась по столу, и уборка превратилась в настоящую <|phoneme_start|>ˈmukʊ<|phoneme_end|>.");
        assert_eq!(exact.matches("<|phoneme_start|>").count(), 1);
        assert_eq!(exact.matches("<|phoneme_end|>").count(), 1);
        assert_eq!(exact.replace("<|phoneme_start|>ˈmukʊ<|phoneme_end|>", "муку"), baseline);
        assert!(overlay(source, baseline, &choose(source,last,1,Some("ˈmukʊ")), true).is_none());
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
    fn decomposed_short_i_and_yo_keep_scalar_offsets_and_compound_boundaries() {
        let source = "маи\u{306}ка и все\u{308}\u{301}-таки майка";
        let list = words(source).unwrap();
        assert_eq!(list[0].vowels, ['а', 'а']);
        assert_eq!(list[0].end, 6);
        assert!(!list[2].eligible());
        assert_eq!(list[2].text, "все\u{308}\u{301}-таки");
        assert_eq!(
            overlay(
                source,
                "майка и всё-таки майка",
                &choose(source, 3, 0, None),
                false
            )
            .as_deref(),
            Some("майка и всё-таки м+айка")
        );
        assert_eq!(
            overlay(source, source, &choose(source, 0, 0, None), false).as_deref(),
            Some("м+айка и все\u{308}\u{301}-таки майка")
        );
        assert!(overlay(source, source, &choose(source, 2, 1, None), false).is_none());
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
