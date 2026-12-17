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
