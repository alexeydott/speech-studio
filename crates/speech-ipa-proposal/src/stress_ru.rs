//! Exact, local uccharan stress data. Raw dictionary evidence only; never
//! call the phonemizer or its implicit pack/download logic for these hints.

pub const SOURCE: &str = "uccharan_stress_ru";
pub const MODELS_REL: &str = "uccharan/stress-ru.ucd";
pub const VERSION: &str = "1.2.2";
pub const SHA256: &str = "20eb24d983ce75ffe6bef09a872d777ae74a4f3ec5987ae241e750e512530daa";
pub const LICENSE: &str = "CC-BY-SA-4.0";
pub const BYTES: usize = 5_523_390;
const VOWELS: &str = "аеёиоуыэюя";

/// Zero-based vowel ordinals in the exact orthographic word. Spelling with
/// ё is separate from the position of primary stress.
#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Reading {
    pub vowel: Option<usize>,
    pub yo: Vec<usize>,
}

/// The caller must verify the pinned bytes before parsing. The explicit
/// identity check here is additional to, not a replacement for, that check.
pub struct StressRu(uccharan::data::Data);

impl StressRu {
    pub fn from_verified_image(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() != BYTES {
            return None;
        }
        let data = uccharan::data::Data::from_vec(bytes).ok()?;
        (data.meta("lang") == Some("stress-ru") && data.meta("license") == Some(LICENSE))
            .then_some(Self(data))
    }

    /// The released compiler normally keeps only one reading per spelling;
    /// having one code is not proof that the word is unambiguous.
    pub fn evidence(&self, bare: &str) -> Vec<Reading> {
        let mut code = String::new();
        if bare.chars().all(|c| ('а'..='я').contains(&c)) && self.0.lookup(bare, &mut code) {
            parse_readings(bare, &code).unwrap_or_default()
        } else {
            Vec::new()
        }
    }
}

fn parse_readings(bare: &str, code: &str) -> Option<Vec<Reading>> {
    if code.len() > 128 {
        return None;
    }
    let vowels: Vec<_> = bare.chars().filter(|&c| VOWELS.contains(c)).collect();
    let mut readings = Vec::new();
    let parse_index = |raw: &str| {
        if raw.is_empty()
            || raw.len() > 2
            || raw.starts_with('0')
            || !raw.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        raw.parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&n| n < vowels.len())
    };
    for choice in code.split('|') {
        let mut parts = choice.split('.');
        let vowel = parse_index(parts.next()?)?;
        let mut yo = Vec::new();
        for part in parts {
            let pos = parse_index(part)?;
            if vowels[pos] != 'е' || yo.last().is_some_and(|&prior| prior >= pos) {
                return None;
            }
            yo.push(pos);
        }
        let reading = Reading {
            vowel: Some(vowel),
            yo,
        };
        if !readings.contains(&reading) {
            readings.push(reading);
        }
        if readings.len() > 8 {
            return None;
        }
    }
    Some(readings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_keeps_all_valid_fields_and_never_guesses_after_malformed_evidence() {
        let result = parse_readings("стекла", "2|1.1|2").unwrap();
        assert_eq!(
            result[0],
            Reading {
                vowel: Some(1),
                yo: vec![]
            }
        );
        assert_eq!(
            result[1],
            Reading {
                vowel: Some(0),
                yo: vec![0]
            }
        );
        assert_eq!(result.len(), 2);
        for bad in [
            "", "3", "1.", "2|", "2|9", "1.2", "2.1.1", "02", "-1", "1.+1",
        ] {
            assert!(parse_readings("стекла", bad).is_none(), "{bad}");
        }
    }
}
