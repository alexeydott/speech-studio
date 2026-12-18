# Saved pronunciation notes

An author can save a manual Russian IPA transcription for one exact occurrence of a whole word. The note is separate from the script. It does not alter the written word, original pause and delivery markup, a dictionary, a previous take, or the text used for ordinary synthesis. Other occurrences of the same word are not changed.

Choose a complete word, not part of a word, a compound split by a hyphen, a directive or several words. The selected letters must be the original script as shown, including any combining marks contained in the word. Enter one untagged IPA word with an explicit primary stress mark. The editor does not infer IPA from , guess the pronunciation of unknown words, or divide a pasted transcription across several words.

The note belongs to the complete saved version of this line. If the line changes, the note stays available but must be anchored again. The program never moves it to a nearby identical word. To do that yourself, select the desired current occurrence and edit the existing note. If the exact old line returns, its original anchor is valid again. Choosing another engine alone does not erase a note.

**Preview** checks the selected occurrence and IPA structure. This is not proof that the transcription is linguistically correct. The experimental local Windows Drama 3 profile also shows the exact input for the existing separate **Stress audition** when the installed engine, saved take, settings and line all pass that tool's admission. The verified input does not prove what the engine will pronounce. Other engines or lines may show the note without making it engine-ready. One audition uses one note; the program does not promise to combine all the notes in a block.

**Try this saved IPA** opens the standard comparison with that exact saved note already selected. Starting a render and keeping its result are separate author decisions. The current take remains unchanged until the author chooses the alternative. Jev advice is optional and is not an automatic check or acceptance.

An author-exported project archive carries the notes separately from the prose. Exported audio, subtitles and copied script use the same text or selected audio as before. A project export made by MCP omits the private notes. Undo and redo for the pronunciation layer use the current editor session and do not travel with an archive.

## Editor/server contract

Routes under `/projects/{pid}/blocks/{bid}/ipa-annotations` are scoped to the editor window. They return `Cache-Control: no-store`. They do not create a renderer on their own.

| Route | Request and result |
| --- | --- |
| GET base | `{revision,source,annotations,capability}`. Annotation: `{id,start,end,source,ipa,language,notation,state,vowel,trial_eligible}`. `language:"ru"` and `notation:"ipa"` are independent typed fields. A stale anchor is `needs_reanchor` with no valid vowel ordinal. `trial_eligible` excludes notes the single-word Stress audition cannot use, such as a one-syllable word. `capability.status` is `experimental_trial` or `unsupported`. |
| POST `/preview` | `{revision,start,end,source,ipa,language?,notation?}`. The ranges are half-open Unicode scalar offsets into the exact saved line. Returns `linguistic_only` for a valid draft without a verified engine path. Only an eligible exact trial can return `experimental_trial` with `wire,current_preparation,profile`. No cache token is reserved and no project is changed. |
| POST `/change` | `{revision,change:{op:"set",id?,start,end,source,ipa,language?,notation?}}` or `{revision,change:{op:"remove",id}}`. An overlapping new note is refused; pass the existing ID to edit or re-anchor that particular note. Returns the new snapshot and, on an actual change, an `undo_token`. Use `{op:"undo",token}` or `{op:"redo",token}` with the exact revision and returned next token. Tokens are bounded, scoped, short-lived and one-directional until consumed. They cannot restore another editor's changed note or line. |
| POST `/trial` | `{revision,id,take}` uses one current saved note at its exact anchor and only the verified local Drama 3 IPA path. Returns the standard Stress audition preview plus `selection:{start,end,vowel,ipa}`. Rendering, Jev and keeping a take use the existing gated tools. |

The editor's ordinary project response includes a sparse `ipa_annotations[blockId]:{source,annotations}` projection so reopening does not scan or request every block. Whole-project edits do not accept this projection as data and cannot submit the private persisted selection fields. The ordinary MCP project response does not include it. The existing protected MCP Stress audition request/approval can assist a trial after the author opens it; none of these editor routes grants an agent read/write access to the saved pronunciation layer.
