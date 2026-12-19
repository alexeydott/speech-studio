# Acting pilot laboratory (A02)

Developer-only, offline Node 22+ scripts. No production route or runtime changes.
The four JSON files under crates/speech-server/data/acting are the synthetic v1.4 inputs
(research cards S02/S04/S09/S12/S14/S17–19; implementation constraints L01–03).
They are internal answer sheets, **not** listener packets or request payloads. Send
only the approved reading for each case to text preparation. The unit tests
check Unicode anchors and simulated transformations, not pronunciation.

Run from the repository root. On Windows follow AGENTS.md for an isolated run directory
and both root variables. Write manifests, recordings, listener packets and logs only
to local, access-controlled storage outside version control.

    node --test scripts/acting-lab/lab.test.mjs
    node scripts/acting-lab/cli.mjs plan style > plan.json

Use separate plans for style, line, VC and rank_only. A plan contains U01–U08
setups and actions, b1–b6, contrasts, K9 HTTP expectations for A12, the complete
B/P/U receipt template, Drama controls, Qwen neutral reference pairs and two
96-condition pilots. The receipt template starts empty: attach actual evidence
and SHA rather than treating a generated plan as an engine test. Record device,
model and build hashes, language plan, segmentation, dictionary and normalization
versions, voice origin, sampling, seed, recording conditions, render counts including
retries, first and best output, and why any route is unavailable. Control IDs are
reuse candidates **within one plan and configuration**; reuse only identical requests.
A/B/C/D/E = ordinary / manual instruction / compiled demonstration / ranked /
approved conversion. No fourth hidden render: split comparisons into separate jobs.
A planned VC comparison does not authorize adding a handler. Reference changes and
delivery effects are distinct. Compare Qwen neutral modes first, then vary delivery
within one mode. Validate the two actual request receipts with verifyPair in plan.mjs.
Compare both modes on the same exact audio segment, then separately compare using a
same-language reference. Do not submit a translated transcript. The new-anchor
stage requires explicit prior approval via approveAnchor; retain the returned
approval receipt **before** hearing RU22 or ZH18. Never tune on held-out lines.
Keep this stage separate and skip it without approval. A09 must replay the Higgs
contract cases on the real single and batch paths; they are not Drama rules.

## Blind audition

For Mandarin ZH19–ZH32, record the engine build, settings, seed, reference language
and exact reference cut on the private manifest/receipt. Use ordinary speaking
voice for both arms; vary only the declared control. If comparing native-ZH with
RU/EN clone references, report each speaker and reference language separately.
Keep A/B on the same sentence; ZH19 and ZH20 are separate trials. Use `words`
for a transcript or number, then `mandarin_pronunciation` for a native listener's
short account of what each side sounded like (`leftText` and `rightText` required
for any non-skip; “unclear” is valid). The existing `lexical_tone` instrument is
an alternative for tone alone. Run `naturalness` and `identity` separately. Never reveal the case notes or
reference text before a vote. For identity supply a separate, consented recording
of the speaker, not the conditioning sample. See the [target key](../../docs/USER-GUIDE.md#test-an-engine-on-hard-phrases);
a tie, “both bad”, disagreement or missing native listener must not be reported
as passing. A CER of zero is compatible with a tone error. “Not assessed” is valid.

For the four disjoint ZHA01–ZHA04 rows, use `zh_acting_holdout` instead of
`zh_acting` in the same project creation flow. Lock the settings before opening
or rendering them; if the evaluator already tuned on these public fixtures,
record the loss of independence and use different material. Blind packet
manifests for this split must set `"stage":"holdout"` and `"frozenSettings"` to
the ID/digest of the actual saved settings receipt; the harness rejects mixed
splits but cannot attest when parameters were locked. Only the private key and
journal include the receipt ID. Keep the target's dictionary reading separate
from the listener's account, particularly for 一/不 and three-tone sequences.
The older ZH18 still serves its separate Qwen reference-mode control.

Prepare one local manifest per fluent listener, session, profile, route, engine,
mode, stage and question. Use a fresh private seed for each session. Example shape
(paths relative to current directory, no recordings shipped):

    {"seed":34139351,"lang":"ru","fluent":"Русский","question":"manner",
     "pairs":[{"id":"RU03","a":"control.wav","b":"candidate.wav","demo":"show.wav",
               "consent":true,"repeat":true}]}

For Mandarin use zh / 普通话 as described by the registry (the exact variant
string for the manifest is "Путунхуа"). Require consent for all included audio,
match loudness and use canonical mono PCM16 WAV with no metadata chunks.
Include separate natural control pairs marked natural:true and repeated trials.
Never distribute the manifest, source files, seed, key or internal plans.

    node scripts/acting-lab/cli.mjs packet manifest.json new-session
    node scripts/acting-lab/cli.mjs journal new-session/key.json answers.json > journal.json

Give only listener.json to the listener via a private local player. Its left,
right and optional context fields are base64 WAV. Collect a JSON array such as
[{"code":"…","choice":"tie"}]. Choices: left, right, tie, both_bad, skip.
Missing answers count as skips. Ask separately:

* identity: which matches the independent clip (field independent)? Use an
  unseen target clip, not the cloning reference, plus distractor trials. Record
  speaker identifications per side and demonstrator leakage separately. Without
  independent evidence G2 is untested, not a win.
* manner: closest to demo. Ties score half, both_bad zero, skipped trials not scored.
* naturalness without a cue, then context with neighbor. Include integer leftScore
  and rightScore (1–5). Collect meaning changes and timestamps as notes.
* words and focus: write leftText and rightText (transcription or selected group)
  without seeing target words. Judge language, accent, stress (ru) or lexical_tone
  (zh) in separate rounds. Check names, numbers, negation and inserted commands.

For content use reviewed alignments, not punctuation-based tokenization:

    node scripts/acting-lab/cli.mjs content rows.json > rates.json

Each row in the array names profile, metric (WER for ru, CER for zh), engine,
route, mode, arm, status (measured, rejected, missing), and measured counts
(errors, units). Report natural controls and repeats separately. For timing
record confirmed pauses ≥200 ms, median and P90 absolute error, recall and extras.
For continuity listen to ≥10 minutes, compare beginning/middle/end and final
offline export, log first role/attention failure by voice. Keep identity, manner,
content, timing and continuity independent. No gate is granted by these scripts:
require independent listeners and scenes and the §9 pilot analysis before claims.

## M0 boundary

Synthetic checks only. The noise and whisper-proxy signals are deterministic
stress inputs, not human whispers. No consented speech recordings, model inference,
listening outcomes, actual HTTP results or real-project acceptance are claimed.
Do not report unrun audio modes as passed. Keep the supplied local smoke corpus
separate from any closed evaluation set.
