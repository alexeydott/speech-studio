# Selected chapter renders: V1 handoff

`speech::chapter_batch` is a checked review coordinator, not a bulk inference endpoint.
It lists exactly explicitly requested stable block IDs, in chapter order, up to 256
per request. A resume point is an existing visible row's ID and never a saved revision
or a numeric offset. It recomputes the full role trajectory, then marks the selected
earlier IDs as before-resume. A deleted ID or stale revision forces a new review.

A12 may mount it under `speech.rs` via
`#[path = "performance/chapter_batch.rs"] pub(crate) mod chapter_batch;`.
Keep the Batch and Prepared instances in the authenticated editor; do not deserialize
freshness evidence from the UI. Scope them to workspace, project, chapter, actor and editor lease.
Only positively accepted durable block bindings are eligible. Missing recipes, hidden,
approved/pinned, manual lock, outside-scene and incompatible joins remain visible
but not actionable. Recipe compilation must be installed-only and read-only.

Integration with A09/A12:

1. Read one exact project revision and generate `Goal`s using the accepted binding
   (no overlay/draft or inferred acceptance). For an already-existing candidate,
   evaluate its retained seed when rebuilding the fresh recipe, not a newly picked
   next-take seed. If preparation can't reconstruct the same route and metadata,
   do not claim the old candidate is current. A09's runtime artifact and
   snapshot checks are authoritative.
2. Call `review` with explicit stable IDs and a local take verification callback.
   Resolve the expected FLAC under the existing project takes directory using the
   standard safe path logic, hash the actual bytes and return None for missing or
   unreadable files. The coordinator checks current render inputs and target,
   immutable snapshot except global revision, recipe/take provenance and digest.
   A verified existing result remains available with its actual QC status
   (including failed/unavailable) and is not silently retried.
3. Display Ready costs/losses and blocked/current reasons. Rebuild immediately
   before dispatch; `Batch::authorize` rejects changed inputs, losses or selection
   and authorizes at most the first eligible Ready block. Debit existing budget,
   verify actor and lease, and run one existing K7 single-arm candidate ticket via
   JobQueue with its original expected revision and exact accepted losses. Require
   installed components; do not use a legacy download/retry path. The coordinator
   deliberately does not admit pairs, TTS line or R1 without their separate
   confirmation/receipt semantics. It does not call runtime, enqueue, commit or approve.
4. Cancellation prevents another dispatch. Any already-committed candidate remains
   available with QC in project history. Existing K7 code handles staged file rollback
   and commit cancellation; never delete already-published takes after cancel.
   Publication advances the project revision. To continue, explicitly choose
   the resume ID against a fresh project/review; reissue only the next fresh K7
   ticket. Do not refresh old expectedRevision values on retained tickets or infer
   next-step authorization from a successful prior render.

Still needed for product integration: route and UI ownership, authenticated editor
token and stable seed reuse in accepted A09 preparation, installed-only JobQueue
admission and final K7/cancellation tests through the real queue. Synthetic tests
exercise scope, stale inputs, durability by reopen, and candidate-reuse evidence.

## Bounded queue supervisor

Mount `mod batch;` under `speech/acting_api.rs` as well. The route keeps the reviewed
Batch in its authenticated editor, checks current actor and project/revision,
and consumes one Proof issued for up to 32 explicitly selected Ready blocks
with exact per-block loss arrays. No client may construct Proof, Child, or
Refresh. Keep a Cancel handle linked to the editor/request; session close
cancels further dispatch.

Run the supervisor outside JobQueue. For each NextInput, obtain a fresh installed-only
recipe and single-row review for exactly that block at the given revision.
Construct Child only from the existing candidate-worker builder, with the same
check_components/tts_present preflight and on-worker budget/lease/revision checks
used by the K7 single-candidate route. Keep that builder shared; the supervisor
does not replace or waive any of those checks. Preparation and refresh are not
render requests. Only one existing candidate JobFn is enqueued at a time, under
the original actor and using its normal commit/cancellation handling.

The only automatic revision advance is the exact +1 returned by that child
after its own successful publication. The scope and immutable semantic recipe
are rechecked before each dispatch; any other drift stops. Explicit installed
pair/line/R1 and retry remain outside this proof. Cancellation asks the currently
queued/running child to cancel; if already committing, await its receipt and
preserve the published listening candidate. A fresh review is required to resume.
Never delete/approve/select retained candidates from the supervisor.

The HTTP/MCP editor adapter must still pass installed-only fresh Prepared tickets
and share the single-candidate JobFn construction before exposing a batch endpoint.
The real-queue fake-worker test is present for the integrated gate; tests without
the application crate provide only sequencing evidence.
