# M2 line editor transport seam

This branch only installs the editor for an optional ActingScope.line. There is no
registered M2 REST adapter. The viewer must never manufacture a LineScope for a
legacy project or capability-off server. R1 voice conversion is not part of this path.

A12 binds the line-only CaptureDriver, current project/owner/snapshot, current voice
fingerprint and server-selected reading revision. Supply original, selected and
prepared text separately with resolved language spans. Capture always sends purpose
line plus the exact TextRevision. Do not switch it to style or register a voice.

- analyze returns server-validated, local ASR timing evidence and stable lexical
  group IDs in prepared Unicode scalar coordinates. Audio boundaries are native
  half-open frame coordinates. A blocked result may be displayed; ASR metrics do
  not certify language, content, tone, stress or names.
- listen accepts only the scoped review ID and exact verified range, returning audio
  constrained to that range. Only the named local component handles PCM. The browser
  prepares a word plus short context, and the operator separately presses play.
- recheck validates transcript corrections and manually chosen focus/pause anchors
  against the canonical prepared range map and actual recorded speech. Never
  accept arbitrary text as a way around a mismatch. On edited or uncertain ranges,
  verify each required group and replay protection; return a new immutable review.
- preview requires checked evidence plus explicit user pronunciation and language
  confirmations. It is read-only and must not insert a take or replace words/voice.
  Validate line purpose, link to exact selected reading, scope revision, voice
  fingerprint and plan route tts_line. If a line fails, ask for a new capture or
  offer a distinct style-only preview. previewStyle is optional and read-only.
- No synthesis or acceptance is wired from this branch. Future A09/A12 wiring may
  put confirmed candidates in K7 review with a real server-issued receipt and no
  implicit adoption. This branch does not certify a live model, R1 or A06/A09 gates.

Rollback is to omit ActingScope.line. Existing M1 style, paired auditions and
project formats remain unchanged. Use only synthetic test fixtures.
