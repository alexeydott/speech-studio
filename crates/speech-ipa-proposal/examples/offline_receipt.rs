use speech_ipa_proposal::{suggest_block, KindOfPiece, PROVENANCE};
use std::collections::BTreeMap;

// A small mixed, intentionally non-representative coverage sample. We count
// coverage/deferrals, never accuracy and never pronounce whole paragraphs.
const PARAGRAPHS: &[&str] = &[
    "На столе лежали за́мок и засо́в, рядом нашли ключ.",
    "Мука́ рассыпалась по столу, уборка превратилась в му́ку.",
    "Мы смотрим на замо́к у двери, но ключ у хозяина.",
    "Тёплый ве́чер тянулся долго, а потом поднялся ве́тер.",
    "Мать сказала, что́бы дети подождали, и спросила, что́ случилось.",
    "У окна стояла ёлка, а рядом ещё одна игрушка.",
    "Неясно, где поло́к, а где по́лок; одно перенесли утром.",
    "Мальчик съел ири́с, а цветущий и́рис подарили соседям.",
    "На празднике был громкий хлопо́к; утренний хло́пок уже собрали.",
    "На прогулке мама по-новому повторила слово и записала его ещё раз.",
    "Когда со́рок шустрых соро́к уселись на ветку, дерево прогнулось.",
    "На карте я отметил тёмную про́пасть, чтобы не пропа́сть на тропе.",
    "Сверь время 10:30 и отметку A4; на полке лежит замок.",
    "Разобрались с пере-\r\nносом: не путайте его с паузой в записи.",
];

fn main() {
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    let combined = PARAGRAPHS.join("\r\n\r\n");
    let preview = suggest_block(&combined, 0..combined.chars().count(), &[]).unwrap();
    assert_eq!(
        preview
            .pieces
            .iter()
            .map(|p| p.original)
            .collect::<String>(),
        combined
    );
    println!("provenance={PROVENANCE}; paragraphs={}", PARAGRAPHS.len());
    for token in preview.pieces {
        let label = match token.kind {
            KindOfPiece::Gap => continue,
            KindOfPiece::ProtectedAuthorReading => "protected-author-reading",
            KindOfPiece::Proposal(a) => {
                println!("proposal\t{}\t[{}]", token.original, a.ipa);
                "written-accent"
            }
            KindOfPiece::LexicalOption(a) => {
                println!("lexical-option\t{}\t[{}]", token.original, a.ipa);
                "isolated-word-norm"
            }
            KindOfPiece::ContextOption(_) => "context-option",
            KindOfPiece::ConflictingReadings { .. } => "conflict",
            KindOfPiece::NeedsStress { .. } => "needs-author-choice",
            KindOfPiece::ReadManually(reason) => {
                *totals.entry(format!("skip:{reason:?}")).or_default() += 1;
                continue;
            }
        };
        *totals.entry(label.into()).or_default() += 1;
    }
    let total: usize = totals.values().sum();
    let russian_scope = total
        - totals
            .get("skip:DifferentOrMixedLanguage")
            .copied()
            .unwrap_or(0);
    let candidates: usize = ["written-accent", "isolated-word-norm", "context-option"]
        .iter()
        .filter_map(|k| totals.get(*k))
        .sum();
    for (outcome, count) in &totals {
        println!("coverage\t{outcome}\t{count}");
    }
    println!("candidates={candidates}; all_wordlike_tokens={total}; russian_scope={russian_scope}; original_bytes_preserved=true");
    println!("engine_bridge=none");
}
