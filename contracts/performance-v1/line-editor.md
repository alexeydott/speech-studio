# M2 line editor transport seam

The live editor installs only when the server explicitly returns lineEnabled:true.
The viewer does not manufacture a LineScope for a legacy project or capability-off server.
R1 voice conversion is not part of this path.

A12 binds the line-only CaptureDriver, current project/owner/snapshot, current voice
fingerprint and server-selected reading revision. Supply original, selected and
prepared text separately with resolved language spans. Capture always sends purpose
line plus the exact TextRevision. Do not switch it to style or register a voice.

- analyze returns server-validated, local ASR timing evidence and stable lexical
  group IDs in selected-source Unicode scalar coordinates. Audio boundaries are native
  half-open frame coordinates. A blocked result may be displayed; ASR metrics do
  not certify language, content, tone, stress or names.
- listen accepts only the scoped review ID and exact verified range, returning audio
  constrained to that range. Only the named local component handles PCM. The browser
  prepares a word plus short context, and the operator separately presses play.
- recheck validates transcript corrections and manually chosen focus/pause anchors
  against the canonical selected-to-prepared range map and actual recorded speech. Live
  per-word timings stay read-only. A focus can span consecutive whole, exactly
  matched timing groups within one phrase of the selected and prepared reading.
  The chosen frame must lie in a reported word interval in one of those groups,
  not at its exclusive end or in an intervening
  gap. Do not split a multi-character ASR word, bridge a clause mark, or use the
  time of a different occurrence of the same word. An accepted anchor records
  where the operator pointed, not speech activity on each frame or whether a listener
  heard the intended emphasis. Reopening a retained recording does not reapprove its
  old focus: explicitly select the phrase on the new review.
  For a recorded pause, first establish two distinct adjacent observed words.
  The marked native frame must lie inside a single quiet core shared by the
  three existing relative loudness masks, wholly inside that exact word gap.
  Both neighboring words need measured activity. A loud gap, competing quiet
  intervals, clipping, an exclusive right edge, or absent evidence does not
  establish a pause. `source_pause_unverified` means listen, choose another
  point or remove it; the audio and saved decisions have not changed. The
  previous provisional render ticket no longer applies. The naturally
  measured target comes from the quiet core, not the length between ASR
  timestamps. Explicit authored durations remain distinct; a marked comma
  or compound never authorizes shortening the source. This check does not
  verify the rendered take, stress, tone or the listener's judgment.
  A review may explicitly advertise
  canEditTranscript:true for lexical-equivalent formatting corrections before
  retention only. Submit original timing rows and an empty anchor list.
  Only a newly checked review clears the old anchors and makes the corrected
  transcript visible; never certify language or pronunciation from the edit. Never
  accept arbitrary text as a way around a mismatch. On edited or uncertain ranges,
  verify each required group and replay protection; return a new immutable review.
- preview requires checked evidence plus explicit user pronunciation and language
  confirmations. It is read-only and must not insert a take or replace words/voice.
  Validate line purpose, link to exact selected reading, scope revision, voice
  fingerprint and plan route tts_line. If a line fails, ask for a new capture or
  offer a distinct style-only preview. previewStyle is optional and read-only.
- Session-only samples cannot generate a take. The explicit Project retention step
  saves the confirmed transcript, invalidates the old review and requires reopening
  the retained sample at the new revision. After reanalysis and a successful
  preview, variant=line/budget=1 creates an audition, not an accepted take.
  Adoption still requires the separate K7 route and no line UI can change active audio.
- Retrying a stored-sample line plan with the same request ID rechecks the current
  recording, voice and dictionary contents; a timestamp or matching file size is
  not evidence. If its verified dictionary rules have left memory, the old request
  returns a conflict. Make a fresh plan instead. No rules are rebuilt for that
  retry, and it neither edits the recording/project nor revokes a separate valid
  render. This guarantee concerns a retry, not every external edit to project files.

Rollback is to leave SPEECH_STUDIO_ACTING_LINE unset and omit ActingScope.openLine. Existing M1 style, paired auditions and
project formats remain unchanged. Use only synthetic test fixtures.

When GET explicitly includes linePrivateAuditionEnabled:true, a consented Session
draft may offer a separate private preview after a current line review and explicit
language and pronunciation confirmation. This is not a take. The client uses
/line/audition/plan, /line/audition/start (variant=line, budget=1), and
/line/audition/listen with the opaque result ID. It never calls /candidate,
writes a project, offers Keep, or enters K7 for this sound. Project-intent drafts
still use retention and reopen. The FLAC player never autoplays; it discards its
local URL after two minutes or immediately on review/edit/scope changes or close.

A Chinese recognizer may return one separately timed ASCII comma for one
full-width comma, or vice versa, between the same two exact words. This rule
is only for a separate punctuation token; it does not invent a token or a
timestamp when the recognizer omits the mark or attaches it to a word. The saved and prepared texts must
agree with each other. This does not change the text or treat an enumeration
comma, repeated mark or hyphen as the same boundary; the pause still needs
independent evidence in the recording.

For a pause, use an interval of low energy relative to **both neighboring
words**, not a distance between recognizer timestamps. All three existing
10-ms masks must agree inside the same lexical gap. A separate ASR clause
mark is admissible only when it matches the punctuation in both saved and
pronounced text. A dictionary-created hyphenated word still cannot be split.
A clip longer than 24 seconds, clipped samples, or a disputed gap permit
listening, not a pause claim. `source_pause_unverified` revokes its transient plan;
it does not modify the recording or approve an alternative.

For a generated line, remeasure the decoded native samples of the exact
staged FLAC. A natural pause needs the same acoustic evidence even when no
edit is needed. Insert digital silence only within the verified low-energy
core; retain the ordinary quality gates and recheck any insertion on the
final FLAC. An observation is not a verdict on lexical stress, Mandarin
tone, phrase focus, or listener preference.

For long intentional insertions the ordinary recognition checks receive only
the duration actually inserted at the exact rechecked gap. The final FLAC is
held to the acoustic target; the recognition clock is compared only with its
own earlier envelope plus that insertion. Other long gaps and ordinary
quality flags remain visible. New retained plans identify these measurements
as `native_flac_neighbor_core_v2`. Older projects remain readable and are
not retrospectively described as having acoustic evidence.
