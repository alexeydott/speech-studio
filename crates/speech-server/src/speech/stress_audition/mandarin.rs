//! A human-chosen reading for exactly one Han grapheme. No source or dictionary rewrite.
use serde::{Deserialize, Serialize};
use speech_ipa_proposal::drama3::mandarin_wire;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub start: usize,
    pub end: usize,
    pub literal: String,
    pub pinyin: String,
}

impl Selection {
    pub(super) fn hint(&self,source:&str)->Option<&'static str>{
        options(source).into_iter().find(|v|v.start==self.start && v.end==self.end).and_then(|v|v.suggestion)
    }
    /// Lexical hints and the authored request are not observations of speech.
    pub(super) fn evidence(&self, source: &str) -> serde_json::Value {
        let hint = self.hint(source);
        serde_json::json!({"requested_pinyin":self.pinyin, "lexical_hint":hint,
            "heard_pinyin":null, "heard_tone":null, "assessment":"not_listened"})
    }

    pub(super) fn overlay(&self, source: &str, prepared: &str) -> Option<String> {
        mandarin_wire(source, prepared, self.start, self.end, &self.literal, &self.pinyin)
    }
}

#[derive(Serialize)]
pub(super) struct Character<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    suggestion: Option<&'static str>,
}

pub(super) fn options(source: &str) -> Vec<Character<'_>> {
    let mut start = 0;
    source.grapheme_indices(true).filter_map(|(byte,text)| {
        let at = start;
        start += text.chars().count();
        // Use exactly the pinned profile's script/boundary validation for the picker;
        // the probe syllable is never suggested or sent to the engine.
        if start != at+1 || mandarin_wire(source, source.trim(), at, start, text, "ma1").is_none() {return None;}
        let suggestion = if text == "行" {
            match (source[..byte].ends_with(['银','銀']),source[byte + text.len()..].starts_with('走')) {
                (true,false) => Some("hang2"), (false,true) => Some("xing2"), _ => None,
            }
        } else { None };
        Some(Character{start:at,end:start,text,suggestion})
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_char_only_one_tag_trim_astral_and_conflicts() {
        let s=" 我到银行看他行走。 ";
        let options=options(s);
        let hits:Vec<_>=options.iter().filter(|v|v.text=="行").collect();
        assert_eq!(hits.iter().map(|v|v.suggestion).collect::<Vec<_>>(),[Some("hang2"),Some("xing2")]);
        let a=hits[1];
        let sel=Selection{start:a.start,end:a.end,literal:"行".into(),pinyin:"xing2".into()};
        assert_eq!(sel.overlay(s,s.trim()).as_deref(),Some("我到银行看他<|phoneme_start|>xing2<|phoneme_end|>走。"));
        let evidence=sel.evidence(s);
        assert_eq!(evidence["lexical_hint"],"xing2");
        assert_eq!(evidence["requested_pinyin"],"xing2");
        assert!(evidence["heard_tone"].is_null() && evidence["heard_pinyin"].is_null());
        assert!(super::options("一不很好")[..].iter().all(|v|v.suggestion.is_none()));
        assert!(sel.overlay(s,"我到銀行看他行走。").is_none());
        assert!(Selection{literal:"很".into(),..sel.clone()}.overlay(s,s.trim()).is_none());
        assert!(Selection{end:usize::MAX,..sel.clone()}.overlay(s,s.trim()).is_none());
        for invalid in ["xing0","xíng","XING2","xing2zou3","xing2<|phoneme_end|>","zz2"] {
            assert!(Selection{pinyin:invalid.into(),..sel.clone()}.overlay(s,s.trim()).is_none(),"{invalid}");
        }
        assert_eq!(super::options("银行走。")[1].suggestion,None);
        assert_eq!(super::options("𠮷银行。")[2].start,2);
        let one=|s:&str| super::options(s).into_iter().filter(|o|o.text=="行").count();
        assert_eq!(one("请看《银行》。"),1);
        assert_eq!(one("AI行走。"),1);
        assert_eq!(one("A行\u{fe00}走。"),0);
        assert_eq!(one("A行<|injected|>。"),0);
    }
}
