# Scene planning in the Rust host

This is a pure review boundary, not another book store or rendering API.
Register `performance::scenes` after the optional V1 `ScenePlan.transitionDetails`
extension. When acting is disabled, don't call it, change a project, or resolve a link.

1. Under one project/dictionary revision, construct `ChapterInput` for one project
   and chapter **ID**, never title. Supply every block in chapter order, including
   hidden ones, all validated character profiles, accepted scenes from that chapter
   and valid Director marks in stable ID order. Map each existing tempo mark's
   id/chapter/start_block/end_block and digest of the serialized mark including
   its reference, bounds and comment. Exclude invalid marks; never guess a BPM,
   copy a rate or send a mark twice.
2. Map block ID, hidden, match_previous, exact text, explicitly resolved character
   ID (never cast voice), part or Unknown. A confirmed A03 role mapping is required:
   don't infer character identity from a shared voice. Set protected for approved
   review, approved take or protected/pinned recording. Set manual for authored
   direction, locks, off or explicit binding. Supply any resolved block style
   override. Preserve existing manual bindings, original text, audio and approval.
   Resolve the exact original and selected revisions using the validated reading
   store. Supply A06-confirmed language and segment boundaries only, or leave
   languages absent. Without reading metadata use original bytes twice and no
   language plan. Unknown speech does not authorize an automatic suggestion.
3. Call `preview(&input, &desired_chapter_scenes)`. This is the full proposed
   **human** trajectory. Use Origin::User only after an explicit choice.
   An incoming scene resets by default; reset=false explicitly carries shared
   roles from an adjacent scene. Within the scene each change sets either a known
   mood or reset, on the speaking role's block. An optional transition ID references
   one change; steps count only visible own turns; untilBlock is inclusive.
   Otherwise the state lasts to the next change or scene end. Legacy transition
   IDs with no typed detail do not imply curves. No text, focus offset or audio
   propagates with a role. Always replan from the chapter start; use
   `Preview::resume(block_id)` to select work, not as a substitute for replanning.
4. Keep the preview server-side; show `rows()` alongside the current trajectory.
   A window contains the owner and at most two visible neighbors each side
   inside the scene. Only the owner is writable. Use its state, source ID, allowed
   participants, text and context for an explicitly requested local K8 pass.
   A Cue is an untrusted proposal (including punctuation hints), not a command.
   Deserialize strictly, enforce the requested owner ID for each response, call
   `check_cues` on the batch, report invalid responses separately. Quote offsets
   are Unicode scalars of that reading only. On acceptance map the chosen action
   and role target to a user decision and preview again. An evidence quote isn't
   an implicit focus instruction. Never log private windows or send them remotely.
5. For the explicitly selected **scene IDs** call `Preview::apply` with a fresh
   input under the existing writer. The return value replaces only that chapter's
   scenes, preserving other chapters. Missing selections never delete scenes.
   To approve one change, build the desired scene with just that change and all
   unchanged prior decisions. Reject conflicts atomically, then re-preview.
   Revalidate the project and revision before saving. Cancellation discards the
   preview; undo is a fresh reviewed change against the latest revision, never
   restoration of an entire stale project. No generation or link clearing on save.
6. Compare row context for planning invalidation only. It is **not** a render,
   ranking, or transition key. A09 must check the actual immediate visible take,
   confirmed spoken boundaries, pronunciation profile, voice, recipe, hash and
   K5 predicates. NeedsRecipe is not authorization. A blocked explicit link needs
   a separate user decision before synthesis. Re-check at publication.

Synthetic tests: `cargo test --locked -p speech-server --lib performance::scenes::tests`.
These do not establish sound quality, persistence through HTTP, or local model behavior.
