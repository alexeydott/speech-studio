# Acting V1: detached wire contract

This is an extension of the existing editor, not a second project format. No new HTTP handlers,
engine capabilities, reading rules or project writes are enabled here.

**Authoritative field table:** [generate.mjs](generate.mjs) lists each wire field, enum and
the primitive Rust/TS/JSON Schema mappings. Run `node contracts/performance-v1/generate.mjs`
from the repository root after a contract edit. Add `--check` to verify generated files without
writing. [schema.json](schema.json) (draft 2020-12) describes the optional performance section;
use its $defs for individual DTOs. The Rust entry point is
`crates/speech-server/src/performance/types.rs` (re-exports dto.rs); TS types and DOM offsets
are in `frontend/src/lib/performance/`. The generator is build-time only.

## Reading and preserving data

| Wire | Rust | TypeScript | Contract |
|---|---|---|---|
| schema | Version | 1 | Mandatory at versioned roots. Reject unknown versions, keys and enum values. Never overwrite a newer project. |
| key? | Option<T> | key?: T | Omit if absent. Explicit null is invalid inside V1. Existing nullable legacy fields are unchanged. |
| string, hash | String | string | Nonblank. Hash is lowercase SHA-256 hex; exact UTF-8 without normalization for text; decoded PCM plus format for audio. |
| uint, positive | u32 | number | Integer ≥ 0 or ≥ 1 respectively. Take numbers start at 1. |
| revision | u64 | number | Existing project revisions, 0…9007199254740991. |
| seed | String | string | Canonical unsigned decimal u64, not a lossy JS number. Rust checks overflow. Legacy Take.seed is unchanged. |
| number, unit | f64 | number | Finite number; unit in [0,1]. A missing measurement is not a zero. |
| pair, T[], T{} | [u32; 2], Vec<T>, BTreeMap<String,T> | [number, number], T[], Record<string,T> | Half-open bounds, ordered list, stable-ID map. No filenames or vectors. |

A03: use `Option<Performance>` with `default`, `deserialize_with="types::present"`,
`skip_serializing_if="types::omit_performance"` as tested on [legacy.json](legacy.json).
In disabled mode keep K1/K5/K6 untouched, including continuation across roles sharing an
effective voice and across chapter boundaries. For A00's synthetic baseline at a1170e1b the
individual and batch keys were b0=a3a6c59fdc009651d819, b1=aa0857782cf038fc52e9,
b2=4064669c2b589bb63516. The detached test verifies JSON omission, not application key computation.
Keep immutable style revisions and frozen plans reachable from takes. Store original and
approved reading texts in their own revision store, not normalized text in the book.
A deleted sample keeps permitted provenance only; remove asset and transcript, invalidate
analysis and mark affected takes nonreproducible without deleting accepted sound. Export
a detached profile by default. Review package dependencies, conflicts and consent before
including any permitted sample; no raw sample, transcript, private path or biometric vector
by default. A03 owns referential integrity, chapter order, deletion, copy-before-upgrade,
archive checks and cleanup.

## Reading, projection and performance

- A06: resolve explicit segment > block (including K1 manual) > character > project.
  Without new settings use K1. Resolve auto from selected text/markup; require confirmation
  for ambiguity. Preserve BCP 47 tags, independent original, text, speech, timbre reference,
  sample and instruction languages. Do not infer from UI, writing system or timbre. Voice
  unknown may use und. No translation implied. `LanguagePlan::check` takes a trusted boundary
  predicate; the caller checks graphemes, numbers, reading groups and markup, validated
  tag/profile capabilities and pronunciation. Reject unresolved readings before rendering.
  Gaps inherit the block. Switching language invalidates both adjacent links; UI-only changes
  never enter keys. Intentional foreign segments are not language leakage.
- S (selected original or approved reading) → N (markup/dictionary/normalization) → U
  (pronunciation) → E (actual engine chunk). Validate all maps against both exact strings,
  including unchanged stages. Scalar offsets include CRLF and count supplementary scalars
  once. `ranges.ts` rejects split graphemes and converts UTF-16 at the DOM boundary.
  Use one atomic replace per indivisible expansion and optional group for provenance.
  An insert can explicitly own a source unit via `owner:[from,to]` including either edge;
  do not assign whitespace or tags. Unowned inserts at edges stay outside the target;
  internal ambiguous inserts block projection. Rebuild mappings after relevant edits,
  never search for an alternative occurrence. A06 owns actual mapping, pause projection
  and preflight of indivisible groups; test doubles do not establish pronunciation quality.
- A07/A09: choose engine and effective target voice separately from style or line. Commands
  follow project < character < accepted scene < block < selection; author locks prevail,
  conflicts must be shown. At intensity zero add no new style command. A07 owns capability,
  language, engine, axis and lock resolution. `tts_style` uses independent style; `tts_line`
  requires the selected reading. `voice_conversion` requires a complete confirmed line,
  bounds in samples, consent, revision and distinct library target. Do not pass K5 TTS controls
  or linked audio. Disable without an approved local converter; never resynthesize as fallback.
- Call `prepare_reference` **after** selecting the exact clip. Missing request = auto (legacy
  K1 preprocessing, no new key). Explicit x_vector_only must skip transcript-only ASR,
  never erase the card, and omit ref_text even if recognition completed. In_context
  requires the precise excerpt text and no x_vector_only_mode option. Only Qwen clones
  support explicit mode. Freeze identical PCM, rate and bounds across pairs, verify
  actual submitted text hash and audio before accepting. Do not send directions to clones.
- Distinguish `Candidate.match_previous={block,take}` from live `Block.match_previous:bool`
  and historical `Take.alignment={block,take,fingerprint,rate}`; none is a text map.
  Resolve explicit/live matching > own_ref > ordinary continuation > library anew for
  each job. A live Drama link requires the immediate visible neighbor in chapter, previous
  recipe, matching language/profile, scene, character, mood, style and voice; report
  incompatibility instead of fallback. Do not clear the live flag or own recording.
  Freeze the source take and PCM hash. A predecessor edit can change the dependent block
  key. Render key includes effective controls, audio inputs, artifact versions, actual seed,
  projection, and actual fit exactly once. A target-only change updates targetKey, not audio.
  Do not infer a measured match from factor 1. Keep original, proposed and render keys distinct.

### Scene transitions (K8 / §6.4)

`ScenePlan.transitions` keeps the existing string IDs. Optional `transitionDetails` adds
execution metadata by ID; an absent or empty list leaves ID-only scenes unchanged and
an absent field stays omitted on serialization. A detail's `blockId` anchors it to the
chapter; the planner uses the associated role/state change for the previous and target
states. `steps` counts that role's eligible blocks, starting at the anchor (1 = immediate).
An optional `untilBlock` is the inclusive outer limit, otherwise the scene end; the
planner also stops on a new change or reset. Intervening roles do not advance the
ramp. `strength` is a unit interval independent of duration; zero is valid.
`action` is a closed semantic enum, not quoted directions or file paths. The explicit
value `unknown` adds no automatic action. An unrecognized future enum value is not
silently rewritten to `unknown`. `addressee` names a declared character ID, not dialogue.
No engine capabilities, audio links or K8 tempo/marker storage are changed.

Resolve `ScenePlan::check_transitions` with a fresh block-ID-to-index lookup scoped to
the chapter. Invalid intervals or duplicate/undeclared transition IDs return 400,
missing block IDs 409, and an undeclared addressee 422. The planner still checks role,
state, capabilities and overlap and K8 retains existing tempo-mark IDs.

### M2 reviewed line evidence (§5.3 / §7.2)

A lexical ASR match is not permission to run line mode. The server constructs
`LineReviewEvidence` only after checking the current decoded recording, consent, A06
line preflight, and independent pronunciation/language review. A browser can never mint
evidence by supplying a receipt, a status, a boolean or an ASR score. The detached
`LineReviewReceipt` describes verified metadata, not a new project field or HTTP request;
keep it inside the server review store. Frontends may use the versioned
`LineReviewOutcome`; future apply routes must resolve an opaque, scoped review ID
against authoritative server state, not round-trip this receipt. Neither goes into
package manifests or normal logs. Do not archive raw transcript, audio, embeddings or
human review notes by attaching them to this contract.

The receipt binds the project, block, sample ID/revision and SHA-256 of the recording,
with the reviewed cut expressed as half-open absolute original-file PCM frames plus
sample rate/format. It also binds the transcript revision/SHA-256, original and selected
reading revisions/digests, prepared reading digest and the language plan revision/digest.
Use `line_language_plan_digest` (SHA-256 of the compact Rust V1 LanguagePlan JSON with
stable field and segment order) to compute and recheck a plan digest from trusted state.
Each confirmed lexical unit carries half-open source and transcript Unicode scalar ranges,
a half-open original frame range and confirmed speech language; no text. A single original
expression can own several units after expansion. Units in one confirmed ASR word can share
an interval, but that does not permit boundary interpolation.
Independent pronunciation confirmation is required; a confirmed anchor has an explicit
source scalar boundary and absolute original frame. Anchors strictly increase in both
coordinates. The producer remains responsible for A06 checking the units, source limits,
normalization groups and unambiguous transcript, and must not replace that with a shape check.
Apply and publish revalidate exact context and sound/consent again within checked writes.

Stable outcomes: `lexical_mismatch`, `ambiguous_alignment`, `pronunciation_required`,
and `unavailable` block with 422. `stale` is 409 and requires a fresh review; no retry
may accept stale line evidence. Invalid payload shape is 400 rather than a review outcome.
A `confirmed` result is descriptive, not a capability token. See the synthetic
[line-review example](line-review-example.json). Existing style/M1 JSON is unchanged.

## Proposed REST boundary, not registered

P = /projects/{pid}, B = P/blocks/{bid}. Keep K7 legacy bodies when performance is absent.
Mutations carry request_id and expected_revision. Idempotency scope: project and operation;
reject a reused ID with changed content. Long jobs use existing job_id/SSE/cancellation.

| Operation | Request → response |
|---|---|
| POST P/performance/record/start, stop, cancel | User only: device and purpose → session_id → temporary asset_id or discard. |
| POST P/performance/samples, samples/{id}/analyze; DELETE samples/{id} | One upload, asset or take plus trim, purpose and consent → sample_id and quality; analysis → job; review dependencies before explicit deletion. |
| GET P/performance; PUT P/performance/styles/{id} | Performance; immutable revision from base_rev → impacted IDs. |
| POST P/performance/plan, apply | Block scope and readings → plan_id, diff, limits, protected blocks and losses without edits. Apply selected IDs and accepted losses atomically → undo_id; revision-check undo. |
| POST B/director-review/candidate, compare, accept | Candidate.performance binds plan and budget; Compare keeps line/neighbors and baseline; Accept requires fresh selection, matching plan, QC and confirmation. |

With neither active nor approved take, K5 generates an audition. Explicit use_first sets
active only, without fabricated approval. Subsequent comparison uses K7; explicit approve
requires the actual reference take, comparison and fingerprint. Listen-only never accepts.
A09/A12 must recompute snapshots and validate real comparison tokens and QC inside the
checked edit, handling the job's own new candidate, cancellation and rollback. DTO checks
cannot authorize an operation, certify audio, enforce storage policy or replace those checks.

Failure v1 = {schema:1,status,reason,blockId?,range?}. 400 malformed shape, version or
conflicting request fields; 409 stale text, neighbor, reference or snapshot; 422 unsupported
operation, unsafe selection, partial replacement or missing prerequisite. Report only
reason IDs and relevant ranges, not raw private text. Rust serde validates wire shape;
call the relevant check methods for cross-field semantics. TS interfaces are not parsers.

## Checks

- `node contracts/performance-v1/generate.mjs --check`
- `cargo test --locked -p speech-server --test performance_contract`
- In frontend: `npm test -- tests/performanceContract.test.ts`
- Validate [example.json](example.json) with a draft 2020-12 validator.
- A02 data/acting fixtures are required. These checks are offline DTO tests, not engine,
  speech-quality, persistence integration or end-user acceptance tests.
