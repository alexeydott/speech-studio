# M1 • Style evidence (A10)

The [pure comparator](../crates/speech-server/src/performance/score.rs) consumes local, **post-render** facts, not request DTOs. It does not run inference or adopt takes. Its serializable receipts are for diagnostics **after** blind comparison, never input to K7. Comparable means enough evidence to compare, not a vote, permission, or claim of skill.

1. Use K7’s actual retained interval on both sides; supply its digest as saved, and the digest used by the measurement job as measured. Revalidate project, role, key, WAV, cut and fit_lead at the integration boundary. Pass the same opaque control digest (including text, state, engine, model, reference mode, parameters, seed and neighbors), voice, clone reference hash, cohort and budget for both sides. A changed voice or second-stage WAV is a separate experiment. For EngineAB resolve each voice independently before comparison; an earlier synthetic take is not a voice reference.
2. Supply aligned, prepared spans in source order under the [A02 registry](../crates/speech-server/data/acting/speech-studio-acting-corpora.json). Missing ASR is None, not a successful empty string. Russian word segmentation uses maximal alphanumeric runs after lowercasing and dropping supplied stress (+ or combining acute); ё is distinct. Mandarin uses alphanumeric scalars and combining accents, no simplified/traditional folding. Split foreign insertions into separate spans. No pooling across profiles. Unknown profiles, unsupported script, absent boundaries or empty targets require listening. Use [A02 counters](../scripts/acting-lab/measures.mjs) per profile, not averages of rates. An ASR mismatch raises suspicion only. Record listener-verified errors as events, and check pronunciation (including tones/stress), language, accent and diction separately. For linked transitions text_checked is mandatory even if optional checks were off.
3. Supply local WeSpeaker vectors only for appropriate speech with consent, independent enrollment, common embedding space and a frozen cohort (role, language, duration, engine and extractor). Omit for short/whispered clips. Use no synthetic or conditioning reference as independent evidence. Omit calibration until independently established; cosine alone is not a pass. Same speaker: no demonstrator delta.
4. Use [A05](../crates/speech-server/src/performance/features.rs) on the retained clip. Record comparable pace ratios, confirmed inner pause duration share and focus fractions separately if available. No absolute contour matching. Supply identical requested goals and positive tolerances for both sides. Weighted agreement uses only common axes; coverage uses all requested axes. Below 70%, no common measurements, or unmet mandatory constraints require manual review. Record acoustic and neighbors review separately. Do not treat a missing neighbor review as clean audio.
5. The local comparator caps 64 spans and 256 events per side, 16 KiB per reading, 4 million DP cells per pair and polls cancellation during alignment. It does not schedule models or track their runtime. Caller retains actual G6 resource measurements and enforces render budget. Recheck cancellation before any persistence.

[Tests](../crates/speech-server/src/performance/score_tests.rs): run cargo test --locked -p speech-server --lib performance::score:: after module registration. Fixtures and embeddings are synthetic. No real ASR, speaker accuracy, transition playback, listener approval, model skill, M2 line timing or pilot G1–G6 result is claimed.
## Native K7 evidence

The post-choice service in crates/speech-server/src/speech/acting/evidence.rs reports independently measured diagnostics from the original retained cuts, not the loudness-matched preview or the chapter export. The caller validates the blind comparison and rechecks its live fingerprint before reveal. No comparison evidence is an adoption token.

Each side permits one entire retained window of at most 8 seconds from a source of at most 16 MiB. The service does not silently truncate. The shared raw decoder checks and hashes the bytes of one open file before and after decode, with bounded reads and cancellation. It does not save transcripts, audio, or embeddings.

Legacy and unmatched takes provide only available per-side observations. A comparative report requires both immutable render records, common style_pair_control/style_pair_budget, complementary style_pair_arm values, and concordant engine, voice, reference, seed, neighbors and language. Eligibility on paper does not imply measured acoustic agreement or identity. Missing goals, local ASR, independent speaker evidence and listener checks stay missing; therefore the adapter does not produce an automatic winner, even for a matched pair.

### Проверка референса Qwen

В редакторе манеры можно оставить автоматический выбор. Если блок использует
совместимый локальный Qwen, а выбранный голос имеет разрешённый цельный WAV
в библиотеке, можно явно выбрать «Аудио и точный текст референса» или «Только
голос (x-vector)». Нажмите «Открыть проверенный референс» и прослушайте
запись целиком, не перематывая. В первом режиме сравните её
с показанным текстом и подтвердите совпадение; во втором подтвердите только
запись. Язык берётся из карточки голоса, а не из интерфейса и не вводится
вручную. Затем запросите предварительный план; отдельная кнопка создаёт
проверочный дубль. Ни выбор режима, ни прослушивание не запускают синтез
и не заменяют текущий или утверждённый дубль. Режим не сохраняется в проекте.
