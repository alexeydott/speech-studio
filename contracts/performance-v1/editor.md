# A11 · M1 editor integration boundary

The opt-in provider is `ActingContext` in `frontend/src/lib/performance/editor.ts`.
ProjectEditor installs a provider only after a successful server discovery, with the current pid and a map of stable
block IDs to ActingScope. A missing provider, wrong project or missing entry keeps
the existing editor. Do not install a speculative route or construct a scope from browser
locale. Use the server's actual resolution. Scope keys must change on editor instance,
revision, recipe, text, reference, take or neighbor changes. Keep callbacks and capture
driver stable within the scope. Invalidate it immediately on local edits, not only after PUT.
The UI aborts pending work and drops late results on invalidation. Cancel outstanding
server jobs on abort; reload the true project if a commit raced cancellation.

- Resolve binding, character style, inherited effective style, source, linked take and
  localized unavailability per block. Provide style revisions, never transcripts,
  paths or private audio. A locked or unsupported action needs a visible reason.
- Supply the A04 CaptureDriver only where enabled. Its saveSample confirms the trim,
  purpose, permission and retention in an isolated draft. analyze reads only this
  draft, returning an immutable measured style, not a replacement voice. Honor the
  chosen lifetime; discard temporary PCM after analysis for parameters-only.
- preview is read-only. Bind the exact edit to a fresh plan id, including affected IDs,
  locks, protected takes, actual source after optional unlink, losses, axes and languages.
  Reject stale scopes and unresolved selections. Character edits target the speaker's
  stable character id, default or named mood, sharing an immutable style revision only.
  Block edits target the current id and preserve unrelated settings. Addressing belongs
  to scene data; do not silently ignore unsupported controls. Preview must explicitly
  block an unrepresentable edit. Changes to role, cast, bindings and readings must be
  atomic per [persistence](persistence.md). Do not clear own_ref, voice or approvals.
- apply and audition are separate revision-checked actions with exact plan id and
  accepted losses. Apply refreshes the saved document. Audition returns only the new
  take number; route to DirectorCompare, then
  expose the refreshed takes and capability map. No operation synthesizes acceptance.
- Register **all** performance pairs in pairs, including historical/listen-only entries.
  Use reason and omit approve when acceptance is blocked. K7 compare uses neighbors
  initially for a new audition. approve must bind the fresh comparison and fingerprint,
  plan_id, expected_revision, approved_take, selection=approve and confirmed=true.
  Revalidate server-side and refresh the whole document instead of patching a stale copy.
  For an unpaired candidate, only supply first when the server returned first=true and
  both reference and approved are absent. first.use submits use_first with confirmed=true,
  plan_id, candidate and expected_revision; no comparison, fingerprint or approval.
  The server sets active only. No live microphone or human acceptance is tested here.

Rollback: remove the provider to disable entry points. Keep project compatibility and
server guards on historical takes. Never overwrite or downgrade saved projects in place.
The mounted tests use mock adapters or HTTP fixtures, not a project reopen, real analyzer, synthesis,
or end-to-end P06/U01 certification.

## Windows editor transport

Feature detection is GET /projects/{pid}/performance with a window-scoped editor id.
A 404 is legacy mode. Never ask for microphone access during capability discovery.
The discovery body must match the revision of the installed document, not a global API
cache. Lock protected blocks out of both apply buttons but allow preview and comparison.
See frontend/src/lib/performance/transport.ts for the agreed request and response fields.
Scopes are invalidated on every editor snapshot replacement and pending saves disable
them. Mutations reload the actual server document, including when a cancellation races
completion. Await returned job ids even if the user aborts while the initial HTTP request
is pending; cancel that job rather than abandoning it. Token cleanup uses original
credentials on scope loss; the server remains responsible for expiry and revocation.

A paired style audition requires a blind preference before reveal. Tie, both bad, or a
preference for the current take cannot enable approval. The separate approval action
still needs valid server evidence and is allowed only on a trusted person gesture.
Approved project audio is unchanged until the server accepts a valid explicit choice.
When the server offers a manual plan, it supplies its exact plan id, project/block
ids and revision. Show that it saves settings only and never promise an audio trial.
Scene edits in Director Review send the whole desired chapter layout for read-only
preview, then selected stable scene ids only for Apply. The receipt is retained
in this editor and valid only at its returned revision; do not use editor-wide
undo for these writes. Preserve server-protected/manual rows and unchanged
scene details. Closing or leaving the project revokes only its exact editor
nonce; refreshing the project revision does not revoke that lease.

K8 suggestions are requested from a saved scene by a trusted click. Review the source
quote, language and proposed action. Copying a suggestion populates draft controls
only; stage the transition and review the full scene plan before applying anything.

Paired auditions are opt-in and send the same variant=pair, budget=2 on plan and render.
Matched, rank-only and reused cases are distinct; reused has one take, not an independent
control. The neutral/directed screen is listen-only. To adopt a directed take, compare it
against the current book take via the normal K7 path. Do not treat neutral preference,
tie or both bad as acceptance. Any post-choice acoustic evidence from K7 is diagnostic
only, and cannot authorize adoption.

## Chapter audition batch

The chapter panel consumes only GET capability batchEnabled:true. Preview accepts
at most 32 distinct stable block IDs and an optional visible resume point. Preview
does not grant synthesis. Every Ready row starts unchecked; a trusted click grants
only the checked rows, with each row's exact ordered losses. The start request
reuses its UUID only for the identical grant if transport failed. The active
handle polls/cancels with its original editor lease across its own revision bumps.
Cancellation stops future candidates and never deletes published takes.

A completed grant is not carried into a fresh batch. The next block is a starting
point, not authorization: explicit selection, read-only preview and fresh grant
are all required again. Published results can be heard without changing active
audio, pinning, approval or project text.

For a previously saved style audition, never derive adoption authority from the
history entry or a stored comparison. Only candidates that the live editor
explicitly advertises as eligible can be rechecked. The trusted UI action first
reattests the exact take, then runs a fresh neighbors comparison in the same
lease. Only that comparison's opaque proof may accompany a separate approval or
post-choice evidence request. Closing or changing the comparison discards the
local proof. Imported, neutral, and unpaired first-use history are not eligible.

MCP proposals are navigation only. When GET explicitly advertises agentProposalsEnabled:true,
the focused project editor reads its scoped
pending proposals through /agent/list on open or focus. performance_requests events only wake that
read. There is no interval or recording lease keepalive. A proposal does not carry editor credentials or permission to execute a
workflow. After an explicit Open or Decline, /agent/respond consumes a matching
request at the current revision. Only an exact, valid Open receipt can open the
corresponding existing editor panel. No capture, synthesis, request to Jev,
retention, adoption, or export is initiated. A different revision or closed
editor discards the pending response and cannot navigate the new editor.

### Human-only reviewed Qwen reference

Only the editor capability `referenceReviewEnabled: true` exposes the explicit
selector for eligible committed whole-library references. Automatic mode sends
neither review field. Under the existing editor nonce and project revision,
POST /reference/review with block and reference_mode (in_context or
x_vector_only). The selected eligible voice returns proof, audioRevision,
voice, language and, for in_context only, the exact transcript. POST
/reference/audio with block, mode and proof gets the checked WAV for full
playback. Skipping to the end does not count. Do not put the proof in a URL or save it. A human who confirmed
that playback can request a single style audition preview with top-level
reference_mode and reference_review: {proof, audioRevision, consent:true,
transcriptDigest?}. The digest is lowercase SHA-256 of exact UTF-8 shown after
trimming Unicode whitespace, required for in_context and omitted for
x_vector_only. The server verifies permission, current card metadata and
the actual opened WAV bytes at playback and rendering; a mismatch is stale,
never an automatic retry. An explicit reference
choice is not a saved assignment or adoption. Automation/MCP may not supply
this attestation, start playback, or infer consent. Standard audition and
human adoption checks still apply.
