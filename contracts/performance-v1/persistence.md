# Acting V1: project and archive boundary

The optional `SpeechProject.performance` is the frozen V1 DTO. The adjacent
`reading_revisions` is a map from `<TextRevision.id>@<positive revision>` to the exact UTF-8
original or selected text, without newline conversion. It is omitted when empty. Never use it for
recording transcripts, prepared engine text, notes or temporary audio. References are verified
against SHA-256 on open, edit and package import. Preserve old entries, style revisions, plans
and take recipes; to change a style or text append a revision and change its selection. Undo
changes the selection, not the historical revision. An absent section leaves legacy keys and
JSON alone. An empty section is omitted. Reject invalid or newer data instead of re-saving it.

## Editor and routes

- A11/A12: send the whole updated document under the current project revision, never a legacy
  replacement lacking performance. Do not mutate the frozen recipe or plan on a live rename.
  For a role rename keep the character id, update its speaker and update cast/blocks in one
  transaction. Match a block by its stable id, not by similar text. On text change include
  the new original revision, update (or explicitly remove) the binding and recheck selections,
  segment boundaries and pronunciation. Do not transfer a line automatically. On split,
  copy or merge avoid inheriting a neighboring link, take, approval or recording on a new id.
  An explicit style copy may share the immutable style revision; never copy the recorded asset
  or its consent. Undo restores the old selection and links, never a revoked recording.
- A12: map stale revisions and `performance: conflict:` errors to a recoverable conflict
  (409), re-read and offer a new plan. Reject malformed ids, invalid ranges and obsolete
  schemas without committing a revision. Do not authorize uploads, acceptance or deletion
  via arbitrary project PUT. Do not expose sample transcripts in logs, MCP or previews.
- Capture: inside `with_writer` re-read and check the revision and authorization, then call
  `storage::save_samples(workspace,pid,&updated,&[(&sample,wav)])`. The project must already
  contain each supplied record. Only consented project recordings are accepted. Session data
  never belongs in this document, including an `Available` sample with a session ID.
  A12 must resolve session samples from A04's authorized in-memory capture for an immediate
  plan or analysis, and must not write that reference as a persistent project sample. To
  persist the result without the recording, save detached parameters instead. Use
  `storage::delete_sample(workspace,pid,id,expected_revision)` outside the writer; it takes
  the lock itself. Preserve the resulting tombstone, accepted WAV, plan and nonreproducibility.
  A committed deletion with pending file cleanup is not a rejected edit. Re-read the new
  revision and retry deletion of the same ID after closing the file holder. Open and export
  also retry cleanup, but may read/export tombstoned metadata if the file is still locked.
  A private receipt in the performance directory records only this operation's asset IDs,
  and is never included in a package or sent to clients.
- A09: snapshot the live adjacent block separately from recorded alignment. The historical
  project id and selection in imported plans remain provenance, not a current authority
  to accept a candidate. Always re-resolve on import or after changing the project.

## Export and rollback

`package::pack` and `unpack` exclude raw acting samples and transcripts by default, even with
ordinary takes enabled. To include recordings, A12 must preview the dependency list, resolve
conflicts and obtain per-id confirmation for this exact revision or archive digest before
calling `pack_reviewed(...,Some(revision))` or `unpack_reviewed(...,Some(archive_sha256))`.
A mismatch is a recoverable 409, never a silent downgrade. Do not hold the writer during export. Do not turn a global audio flag into consent.
The archive limit for acting recordings is 128 MiB in total. Audio hashes are SHA-256 over
`pcm_s16le_mono`, one zero byte, little-endian u32 sample rate and the full decoded little-endian
i16 stream. The trim uses half-open frame indices. No path is a wire field.

Before upgrading a saved legacy project, the server writes `project.before-performance-v1.json`
with its contemporaneous dictionary. If a refused migration left an older snapshot, the new
copy is suffixed with its SHA-256 instead of overwriting the earlier one. Never downgrade in place. For a complete portable copy
with current audio and dictionary, call `pack_reviewed(paths,pid,true,&[],true,None)` and import it
as a new project. This intentionally removes performance and the reading store, not approved
takes. For a historical rollback, restore the snapshot and its matching media in a separate
workspace (remove the later dictionary side file in that copy). The snapshot alone is not a
media backup. Never publish user projects as test fixtures.
