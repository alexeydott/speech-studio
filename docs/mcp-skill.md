---
name: speech-studio
description: Drive Speech Studio on this computer through its MCP server - voice texts, scripts, podcasts and books (Higgs Audio, Drama 3, Supertonic, Qwen3-TTS, OpenRouter, Gemini, fal, Runware) with stress marks, normalisation and a pronunciation dictionary, recognise recordings with speakers and word times (Parakeet, Nemotron 3.5, Whisper, OpenRouter), edit them by text, check voicing against a text, manage the voice library and models, and work the studio's window while the user watches. Use whenever the user asks for anything the studio does.
---

For a localized index of author and agent workflows, read `studio://guide/tools-index/en` or call `studio_guide` with `{"topic":"tools-index/en"}`. Replace `en` with ru, es, fr, pt or zh. The returned guide labels the language of longer source material.

# Speech Studio through MCP

Speech Studio serves MCP at `http://127.0.0.1:8797/mcp` while it is open (Streamable HTTP, stateless JSON-RPC). Every
tool runs the same code as a control of the studio, through the routes its window calls.

## Connect

```bash
claude mcp add --transport http speech-studio http://127.0.0.1:8797/mcp
```

Other clients: `{ "mcpServers": { "speech-studio": { "type": "streamable-http", "url": "http://127.0.0.1:8797/mcp" } } }`.
Only agents on this computer and the studio's own window may connect. Settings, **Agent (MCP)** shows whether an agent is
connected and the address to paste.

The limit for a single POST to /mcp is 64 MiB, including the JSON-RPC envelope.

Read `result.structuredContent` for complete JSON from tools. This includes full chapter baselines and director reports
when the text preview reaches its length limit.

## Custom Higgs voice from a LoRA

Start with `studio_status` and call `studio_guide` with `{"topic":"higgs-lora"}` or read `studio://guide/higgs-lora`. The [offline guide](https://github.com/alexeydott/speech-studio/blob/main/docs/CUSTOM-VOICE-LORA.md) is also available in the fork checkout.

Use `studio_paths`, `models_status` and `settings_get` to find an installed Higgs base and record the current choice. Call `higgs_lora_merge` with `{"quant":"q6_k","adapter":"D:/adapters/voice","name":"Demo","scale":1,"mode":"delta_f32"}`. Valid bases are `q8_0`, `q6_k` and `q4_k_m`. Wait with `studio_wait` using the returned `job_id`, or stop with `job_cancel`. Read `job_get` for the final result. Only use `result.path` after success. Keep the selection unchanged on failure or cancellation. The offline `voice-merge` CLI is also available. Use `file_pick` for a local GGUF or safetensors dialog and `folder_pick` for a directory when the user is present. Wait for synthesis to finish before a requested switch.

Call `settings_set` with `{"key":"higgs_model","value":"D:/voices/Demo"}`, substituting the absolute output directory. Verify with `settings_get` and a short new synthesis. Use `{"key":"higgs_model","value":"none"}` for the downloaded model. For a temporary comparison, restore the previous choice if the selection still points to your test model.

## Update Drama 3 on Windows

`models_status` reports `engineUpdateAvailable` on `drama3` when its existing Windows engine can be updated without any known missing model files. Do not start an optional update without the user's approval. Once approved, use `models_download` with `{"ids":["drama3"]}` and `studio_wait` with `{"until":"download"}`. The standard component check reuses verified files and downloads only missing or changed files. Verify `active.status` is `completed` and `drama3.installed` is true in `models_status`. If Windows reports the engine is in use, ask the user to restart and update before synthesizing. Do not delete the old DLL or reinstall the model to work around a locked file.

## Compare pronunciation on Drama 3

**Experimental Russian pronunciation check (Windows).** Use `drama_ipa_preview`
with `mode: "plain" | "ipa" | "compat"` to inspect the **stock test set** without loading a model.
`source` is the displayed sentence, `engine_text` is the input the app will send, and
`expected_effective_text` predicts the optional engine-side rewrite; it is not observed output.
`wire_sha256` hashes the UTF-8 input without a trailing NUL. `supported_platform` reports whether the
server runs on Windows, not whether the right DLL is installed; `requires_optional_export` is a
requirement, not a detection result. On Windows create a distinct test project for each mode with
`project_create`:

~~~json
{"corpus":"ru_drama_ipa","engine":"drama3","lang":"ru","drama_ipa_mode":"plain","seed":74017}
~~~

Use the same explicit library voice with a transcribed Russian reference and the same seed (default
`74017`) for comparable `project_synth` runs. For a saved or reopened test block get the block's exact
words from `project_get` and its saved `rev` from `project_dictionary_get`. Call `text_prepare` with
`pid`, `block`, `text`, and `expected_revision` equal to that `rev`, without language or engine
overrides. Read `prepared.engine_text` for the exact input in that preview. In `drama_ipa`, `revision`
names the saved project snapshot and `expected_effective_text` is a prediction only. On `project_changed`,
reread the project and try again. If current pronunciation rules changed the fixture, the preview stops and
explains the conflict; do not change a dictionary or retry with different rules without the author's instruction.
The refresh tracks project and dictionary changes in the running app. It is not an attestation against external
file edits or changes after the preview; synthesis validates its own inputs again.

For the two phonetic modes, install the optional Windows Drama 3 engine `engine-0.3.2-dot.1` through **Settings → Models**. The older
`engine-0.1.3-dot.1` runs the plain-text control only. `"ipa"` requests no rewrite; `"compat"` asks only
for the narrow correction to the spelling of «ч». Compare the modes on the same verified experimental DLL,
unchanged weights, the same reference recording, and the same settings. Do not compare compatibility on and off
across different builds. Never silently retry in another mode. Leave the normal
`ru_hard` check and the author's project untouched. The stress marker may reach the model without moving
the stress; changing a vowel may affect some recordings but is not an automatic rule. For a local record
of the synthesis input, read `project_get.status[block_id].drama_ipa_evidence`: `recorded_input` applies to the
verified original audio, `unverified_audio` is not a verified trial, and `no_take` means there is no active take.
A ready/green quality summary or a manual approval is not a substitute for that record. `project_quality`
reports word checks and audio warnings, not lexical stress. Listen blind and score the word, the stressed
syllable, and any extra sounds separately. The tool neither transcribes arbitrary text nor converts `+` to IPA.

If an audio export's recipe includes `drama_ipa_source_sha256`, it identifies the locally verified source
take's original FLAC, **not** a hash of the final WAV. A portable project archive can carry the included
audio but does not transfer the local proof of the synthesis request. Audio without a receipt, including a
playable old or imported take, is not a verified test result. The receipt binds the DLL, reference audio and
text, and request; it does not hash the model weights.

## Mandarin listening cases

Create a new built-in practice project with `project_create` and
`{"corpus":"zh_acting","engine":"drama3"}`; add the author's chosen library voice
explicitly when testing a clone. Existing projects are not rewritten. On a fresh
project, blocks 19–24 cover 十四/四十, 花儿, neutral 子 in 桌子 and the voiced
买米/想买米 third-tone pair/chain; 25–32 cover 一/不, the surname 单 and other
polyphone contrasts. Record dictionary tone separately from what was heard.
After freezing the engine, weights, reference cut, seed and sampling, use the
**same** `project_create` with `corpus:"zh_acting_holdout"` to select only the
four withheld lines. Use a fresh project/key for this stage; reapply the fixed
voice and settings before rendering. Do not tune on it or mix trials.
First generate the plain readings, without whispers;
do not send the answer key to synthesis. See the [listener's targets](USER-GUIDE.md#test-an-engine-on-hard-phrases).

Keep separate records for ASR **content**, native Mandarin **pronunciation**,
**naturalness**, and **speaker likeness**. CER in the Mandarin acting profile counts
character insertions/deletions/substitutions, not tone errors. The normal project
quality response exposes generic take QC (`text_checked`, `heard`, `wer`): for
Han text its units are individual characters, but Latin spans use different
segmentation. Do not treat this as a tone score or pool it with the acting-profile CER.
For optional voice verification enable the normal clone similarity check:
`qc.similarity` on a checked take is a WeSpeaker cosine against the synthesis
reference, not independent enrollment. Jev pronunciation hints are not a native
listener or speaker verification. Compare cloned speech separately against an
independent, consented recording; mark unavailable or uncertain evidence as such.

[PolyBench](https://www.isca-archive.org/interspeech_2026/lu26_interspeech.html)
distinguishes character recognition from the realized pronunciation;
[g2pW](https://www.isca-archive.org/interspeech_2022/chen22d_interspeech.html)
predicts a contextual reading from text, not what the listener heard. A
[cross-language TTS experiment](https://www.isca-archive.org/interspeech_2020/liu20n_interspeech.html)
also measures target accent and speaker similarity separately. None validates
a particular Drama 3 DLL, voice or seed.

## Ground rules

- **Start with `studio_status`**: what runs now, what finished last, whether the required models are there.
  `studio_system` (the graphics card, its memory and load, RAM), `studio_capabilities`, `studio_paths` (where the data,
  projects and models are), `studio_health` (the service's version and folder), `agent_status` (this connection as
  the settings show it).
- **Long work is a job**: `studio_wait` with its `job_id` (or `until: download | idle`) instead of polling; it returns
  within a minute with how far the work got - call it again. `jobs_list` (`pid` narrows it), `job_get`, `job_cancel`,
  `job_events` (every stage and percent of a job in order, for some seconds).
- **Several calls at once**: `studio_batch` runs a list of tools in order in one call and answers each one's result.
- **Guides before writing**: `studio_guide` with `tags`, `podcast` or `audiobook` (the same texts are the resources
  `studio://guide/<topic>`); prompts `write_podcast` and `make_audiobook` start those tasks with their guides.
- **Files come back as paths**: a tool that answers sound (`voice_sample`, `project_take_file`, `project_export_file`,
  `listen_audio`, `openai_api_speech`...) writes it into the studio's `agent-files` folder and answers its path, type
  and size; the folder keeps a file for a day, so copy what you keep longer. A picture (`voice_photo_get`) comes as an
  image.
- **Models**: `models_status` lists every component with its size and state, `models_download` fetches by id in the
  background (resumable, every file checked against its pinned SHA-256), `models_cancel_download` pauses,
  `models_import` takes files already on disk, `models_select` picks a quantisation, `models_remove` frees disk space,
  `engine_presets_get` / `engine_preset_apply` set everything for this computer's card or for the cloud at once.
  `models_folder_open` shows the models folder to the user, `models_import_pick` lets them choose a folder to import.
- **Settings**: `settings_get`, `settings_set` (one key to a value), `studio_language_set` (the language of the
  studio's messages). Proxy: `proxy_settings_get`, `proxy_settings_set`, `proxy_test`.
- **Keys never come back**: `openrouter_status`, `google_status`, `local_server_key_status`, `cloud_keys` and
  `openai_api_status` say only whether a key is set and where it comes from. OpenRouter: `openrouter_set_key`,
  `openrouter_delete_key`, `openrouter_verify`, `openrouter_models` (llm, vision, tts, asr), `openrouter_voices`,
  `openrouter_catalog`, `openrouter_catalog_refresh`. Google Gemini: `google_set_key`, `google_delete_key`,
  `google_models`. A local OpenAI-compatible server: `local_server_models`, `local_server_key_set`,
  `local_server_key_delete`. fal and Runware: `cloud_catalog`, `cloud_catalog_refresh`, `cloud_model_form` (the settings
  a model takes), `cloud_estimate` (its price before a run, nothing paid), `cloud_set_key`, `cloud_delete_key`,
  `cloud_spend` (what was paid, the daily limit).
- **Voices**: `voices_list` (`brief` for names, kind, language and gender only), `voices_catalog` (the cloud voice
  library), `voice_download`, `voices_download_pack` (the starter pack), `voice_import`, `voices_import_zip`,
  `voices_export`, `voice_rename`, `voice_delete`, `voice_card_set`, `voice_photo_set`, `voice_transcribe`,
  `voice_transcript_set`; a voice from the user's microphone is recorded by the person in the voice library (no tool
  turns the microphone on): `voice_record_devices`, `voice_record_level` while it records, `voice_record_stop` keeps
  it. Cleaning a reference: `voice_clean` (voice from music, Roformer),
  `voice_denoise` (noise, DPDFNet, `db` limits how far), `voice_level` (its loudness; a quiet one, under -26 LUFS, is
  brought to -20 so its clones are not quiet), `voice_restore`; its best piece: `voice_ref_candidates`,
  `voice_ref_apply`, or the source-aware `voice_ref_select` workflow below. A voice from a description: `voice_design` (description best in English or Chinese, a sample text,
  1-6 candidates; a job), `voice_design_sample` (a candidate as a file), then `voice_design_keep` (one candidate into the
  library). `voice_sample` gives a voice's reference as a file (`original` - before cleaning), `voice_photo_get` its photo.
  To offer another recording of the same speaker, set `variant_of` (the main library voice), `variant` (the display label)
  and `lang` (the recording's language) with `voice_card_set`. The block panel promotes variants whose `lang` matches the
  block language or its inherited project language. In automatic mode it offers the alternate references without ranking by language.
  Choosing a variant sets the voice for subsequent synthesis. Existing takes retain their audio. In cross-language cloning the target
  remains the block or project language. To test the effect on accent and clarity, use a candidate with another reference and compare it in A/B.
  Drama 3 and Audio8 require the transcript. Check `engines_list` for project engines and the transfer reference response for transfer modes.
- **Cross-language voice transfer**. Read `studio://guide/voice-transfer` or `studio_guide` with `{"topic":"voice-transfer"}`. For localized instructions append `/en`, `/ru`, `/es`, `/fr`, `/pt` or `/zh` to the resource URI or topic (e.g. `voice-transfer/zh`). The blind listener sees the original and shuffled, lettered takes; choosing a letter is not a library save.
  In the app, the author can open the same offline article via **Help → Quick voice transfer** without closing an open comparison.
  Call `voice_transfer_reference` on the exact library voice or variant. Listen via `voice_transfer_sample`. Optionally provide
  `start` and `end` in original seconds with the source `audio_revision` to prepare a complete sentence. Check the matching source text.
  Optional `voice_transfer_suggest` requests a translation or punctuation from a ready local or configured text service.
  The shared Agent (MCP) provider is unavailable for this transfer helper; ordinary MCP transfer tools still accept reviewed text.
  With an external service, show the named recipient and exact text and obtain permission covering both. Use `assistant_revision` from the current clip and `confirm_send:true` only with that permission. A revision or access to the tools is not consent.
  If the person cancels, call `job_cancel`. The studio stops waiting and does not resend; text already sent cannot be recalled. The person decides whether to use a draft.
  For Russian with Qwen use `"engine":"qwen3-tts-ru"` when installed on both reference and synthesis calls. Keep the clip within 10 seconds. Check `ruaccent`, explicit + before a vowel or U+0301 after it, then `engine_text` and `auto_stress`.
  Run `voice_transfer` for each mode with the same reviewed clip, target text and seed. Wait for each job with `studio_wait`.
  Play the generated IDs via `voice_transfer_sample`. Never infer approval from similarity, pitch, ASR or a suggestion.
  Only after the person chooses one, call `voice_transfer_keep` with its ID, a fresh name and `selected_by_user:true`.
  Supply a `variant` label to group it with the base. Omit it for a separate voice. See [payload examples](VOICE-TRANSFER.md).
- **Create a reference from a recording**. If needed, import the original with `voice_import`. Call `voice_ref_select` with `{"name":"Narrator","source":"auto","jev":true}` and wait with `studio_wait`. `auto` uses the current recording after cleanup or denoising. Otherwise it prefers the preserved original when available. Use `original` to require it or `current` to select from the edited reference. The job uses the chosen source's word timings, or recognizes that source if timings are missing, and shortlists up to five clips. Jev Tiny listens for a clear single voice and signs of background music, noise or overlapping voices when installed. Read `jev.status`, `method`, `selected` and candidate evidence. If Jev is absent or the evaluation is incomplete, the report states that the choice comes from audio measurements. Clips with clipping are excluded from the automatic recommendation. Play the selected range of the corresponding `voice_sample` when reviewing it manually.
  Voice reference transcription and any necessary fresh candidate analysis use compatible installed local models. `voice_asr_options` with `{name}` lists the available choices for the voice card's language. Omit `asr` or set `"auto"` to use automatic selection; an explicit returned ID requests only that model and fresh recognition for `voice_ref_select`. No installer runs. A fresh job result identifies the model used in `asr`; reused timings do not. If language detection cannot determine the language, set the voice card's spoken language before retrying.
  Call `voice_ref_keep` with `{"job_id":"selection-job","name":"Narrator — reference"}` to save the recommended clip as a separate library variant. Pass `index` to choose a different returned candidate explicitly. If the recording, transcript or word timings changed, run `voice_ref_select` again before keeping a clip. If `selected` is null, review the candidates. The saved variant keeps the trimmed audio and matching transcript and word timings. Then use the variant as a clone reference and, when appropriate, compare the generated takes with `select_cloned_take_with_jev`.
- **By link**: `url_probe` (title, length, qualities, the site's subtitles; `url_probe_cookies_text` with a cookies.txt
  given as text), `project_create_from_url` (downloads into a new Listening recording in the background),
  `url_fetches_list`, `url_fetch_get`, `url_fetch_cancel`, `url_fetch_resume`, `url_fetch_delete`, `url_tool_status`,
  `url_tool_update`.
- **Dialogs for the user**: `folder_pick` (a folder they choose), `project_export_save_as` (where to save an export),
  `models_import_pick`; `project_export_reveal`, `diagnostics_report_reveal`, `diagnostics_logs_reveal` and
  `models_folder_open` show a file or folder in Explorer.
- **The window**: `ui_screenshot`, `ui_read_page`, `ui_click`, `ui_type`, `ui_select`, `ui_press_key`, `ui_scroll`,
  `ui_navigate`, `ui_open_settings`, `ui_open_help`, `ui_notify`, `ui_console` work in the studio's window in front of
  the user; a key or password field reads only as filled or empty. `editor_open` opens a project in the window,
  `editor_state` says what is open (its blocks or lines, what is selected and playing), `editor_select` shows the user a
  block or a line. With several windows open: `windows_watch` (the windows and what the studio tells them),
  `window_focus` (which one the ui_* tools work in), `window_command_drop` (give up a command no window answered).
- **The player**, for the user to hear in the window: `player_play` (a block's take, or with `on` everything from that
  block on, voicing what is missing; a Listening line or a moment; `voice` a library voice's sample; with none of
  them it goes on after a pause; `take` plays another take of the block and, while the block plays, switches to it from
  the same moment, an A/B of two takes), `player_pause`, `player_seek`, `player_set` (volume, speed and, in a Listening recording, `loop`: the phrase under the playhead round and round), `player_state`.
  `ui_press_key` Ctrl+K opens the command palette: every action of the window by name.
- A take with `qc.notes` containing `unsupported_language` needs listening. Optional recognition could not check that language. Keep the user's model selection and verify the audio before requesting approval. Explicit `project_check_takes` still requires a compatible recognizer.
- Run `project_export_check` before a complete export. For individual ACX reports with the ACX preset selected, call `project_export` once per chapter with `{"pid":"project","chapter":"chapter_id","format":"mp3","per_chapter":true}`. Wait with `studio_wait`, verify `result.skipped` is zero and inspect `result.acx.checks`. Match `result.marks` and the recipe to the chapter’s block IDs in order. Omit `chapter` to level the book as a whole and split it into files.
- To play existing audio only, use `editor_open`, `editor_select` and `ui_read_page`. Use `ui_click` to enable **Continuous** if needed and press Play. Verify progress with `editor_state`. Takes with quality errors play without clearing the errors. Gaps are skipped. For one block use `player_play` without `on`. Only use `on=true` when synthesis of missing blocks is wanted.
- For **How to speak…**, read `studio_guide` with `{"topic":"tags"}` and fetch `project_get`. Edit the requested unapproved block's `direction` for supported voices and its `text` for expression, pause and rate tags. Preserve other blocks and takes. Send the whole project with `project_update`. On `project_changed` read it again and reconcile the edit. Render changed speech separately when requested.
- **The journal**: every change you make to projects, recordings, voices, models, keys and settings is written into the
  window's activity log with the name of what it changed, and stays there after a restart. `journal_get` reads it,
  `journal_note` writes a line for the user, `journal_delete` removes one, `journal_clear` empties it.
- **Diagnostics**: `diagnostics_get` (version, system, card, components, the engines' DLLs, the latest log lines),
  `diagnostics_report` (a ZIP for a bug report, keys masked).
- **The Assistant panel**: `assistant_models` (the models it can work with), `assistant_chat` (talk to it as the user
  does; it pays from the user's OpenRouter key).
- **Being the assistant**: when the user chose «Agent (MCP)» as the assistant (Settings, Agent), what they write in the
  Assistant panel waits for you: `assistant_requests_wait`, do what the request asks with the tools (the panel shows each
  call), then `assistant_request_answer` with your answer in words, in the language the request names.
- **Being the studio's model**: when the user chose «Agent (MCP)» as the script assistant's model (Settings, Models,
  instead of Gemma, a local server or OpenRouter), the studio's own model work - the podcast script, the characters of a
  book, punctuation, enrichment - comes to you through the same `assistant_requests_wait` as kind `studio_model`, with
  the `instructions` and the `request` its model would get and the `answer_schema` its answer must match. Write it
  yourself as that model would and answer with `assistant_request_answer`: the JSON object of the schema (or plain text
  without one); the job goes on with it. The job waits for you up to 9.5 minutes; keep calling while one runs.


## Speech: voicing

In the hard-phrase workflow a green `project_quality` summary does not rule out
substitutions in the saved recognition result. Use the per-take `qc` data already
available from `project_get` under existing permissions, and report substitutions
as what the recognizer heard, not confirmed pronunciation errors. A person can open
**Compare recognized text** in the desktop quality report without starting any new
check. This view adds no MCP data or permission to edit or approve a take.

### Russian pronunciation: from source to take

Use this workflow with any voice. Keep the author's voice and engine choices; only markup support varies by engine. For common problems and fixes read the [Russian voiceover FAQ](studio://guide/russian-voiceover) or call `studio_guide` with `{"topic":"russian-voiceover"}`. Both work offline without a source checkout.

1. Read the exact block and its effective engine, voice and language with `project_get`. Keep the author's spelling and punctuation. Restore an unambiguous missing **ё** when correcting the text (e.g. «Ёжик нёс … тёмный лес», «Мы ещё … ушёл», «уйдёт»); do not globally replace **е** with **ё**. For dates, times and phone numbers, preview Russian normalization first; keep digits in the source if it already reads correctly.
2. For a pronunciation-only change, prefer a narrow project dictionary rule to rewriting the displayed text or changing the global dictionary. For a unique uppercase abbreviation, match the whole word and case; if it recurs, check every match before saving. Read all pages with `project_dictionary_get`, edit only the intended entry, and save with `project_dictionary_set` at the same revision. On a conflict, reread and reconcile.
3. Call `text_prepare` with `pid`, `block`, `text` and `expected_revision`. Inspect `structuredContent.prepared.engine_text`, the dictionary steps and ignored marks. The collapsed block row shows the source; **How it will be read** («Как прочтёт») shows the engine input. Verify the actual engine input rather than assuming that `+`, an acute accent, or IPA survives adapter preparation. A mark reaching the model is not proof it was followed.
4. Review the saved take separately from the preview: in `project_get`, the take's `spoken` records its input, while `qc.heard` is ASR output. WER can penalize written abbreviations versus expanded letter names, or Latin spellings, and cannot certify Russian stress or vowel length. An acoustic edge note is a separate check. Listen to the target word in the sentence; use Jev as a hint, not approval. Keep the old take, compare a separate candidate with one change at a time (same voice, engine and seed where supported), and leave selection or approval to the author. Do not waive QC or retry indefinitely because of spelling alone.

**Example: «Он учился в МГУ, а она работает в ООН.»** In the Higgs test, the preview expanded `МГУ` to `эм гэ у` and initially expanded `ООН` to `о о эн`, which the listener also heard. A project-only rule `ООН → оон` removed `эн` from the input, but the two vowels could sound separated. The revised rule `ООН → оо́н` reached the engine unchanged. It did not guarantee the target in audio: the listener reported a short «он» in one take and a closer result in another, whose ASR spelled the ending `Own`. The target here is a smoothly joined, audible «оо» with stress on the second **о**, ending in **н** without a preceding **э**. If experimenting with vowel duration, edit a copy and touch only the identified vowel; do not turn one adjustment into a default or mislabel edited audio as engine output.

**Drama 3 example, confirmed by a listener:** for «Хлопок рос на поле», `+` did not reach the engine; an acute accent did, but the take still stressed the last syllable. A manual IPA trial (`ˈxlopək`, first vowel, first occurrence only) helped. Use `block_stress_words` for the current exact word range and follow `studio_guide` topic `stress-audition` for the author-approved A/B trial. If an IPA note lost its anchor after a text edit, reselect the current whole word, including the accent. Do not assume the saved note applies to ordinary synthesis or generalize one successful trial.

### Acting editor boundary

Start with `studio_status`. Inspect the live MCP tool listing
(`tools/list`) and each relevant tool's schema. An advertised tool is not evidence
that a given project, engine, model, locale or editor lease supports the mode.
In builds exposing only `project_performance_status`, it is a read-only saved summary
(revision, assignment modes, counts, take QC), not a way to run acting. If a mode
is absent, disabled, stale or missing prerequisites, explain why and offer the
[local editor path](USER-GUIDE.md#experimental-acting-tools). Do not invent an
endpoint or use a generic tool to simulate an acting capability.

Missing local assets are a user setup step, not agent approval to download.
Point the operator to **Settings → Models → Models by task → Acting checks
(local)** for WeSpeaker, **Speech · ASR** for a compatible local recognizer and
Silero VAD, **Audio tools** for optional Jev, and the **Engines** tab for their
local engines and runtimes. The operator can check the signed catalogue and
explicitly download or redownload components. A proposed Acting hand-off does
not install them, switch the engine or make a failed QC result eligible.

**Call sequence (only for tools present in the live listing):**

1. Read `project_performance_status {"pid":"book17"}` for the saved `revision`
   and relevant saved bindings or take numbers. Prefer IDs from the current
   editor or the user's selection. If you must use `project_get` to resolve
   an ID, remember that it still includes ordinary book text and saved-take
   metadata. In privacy-aware builds the MCP view omits the private
   `performance` and `reading_revisions` sections. Read it only when needed
   and authorized; do not forward book text or retained metadata.
   `book17`, revision 12
   and the block IDs below are synthetic; use the IDs returned by your studio.
2. Call `project_performance_capabilities` with
   `{"pid":"book17","expected_revision":12,"bid":"b17"}`. Check `modes`,
   `execution:"user_editor"`, and the specific selection. `bid` is optional.
   `source_assets:"not_shared"` and `voice_conversion:"unavailable"` are not
   requests to look for an alternative source or model.
3. Call `project_performance_preview` with the exact scoped selection:

   ```json
   {"pid":"book17","expected_revision":12,"target":{"mode":"style","bid":"b17"}}
   ```

   `eligible:true` and `writes_project:false` mean the hand-off can be
   proposed, not that the model, audio, or authority is ready. Respect
   `protected:true`. A scene preview may report a row count; a batch preview
   may return rows. Neither can grant rendering.
4. If the person wants the hand-off, send `project_performance_request` with
   the same `pid`, `expected_revision`, `target`, and a newly generated UUID
   v4 `request_id`:

   ```json
   {"pid":"book17","expected_revision":12,"target":{"mode":"style","bid":"b17"},"request_id":"c292b9e9-10ff-4776-a4b6-23a54f9937be"}
   ```

   Reuse the ID **only** for an identical transport retry. Keep the returned
   `proposal_id` locally for the next call, not the submit UUID. It is not
   a job, an audio locator, an editor nonce or a right to apply.
5. Use `project_performance_request_status` with `{pid,proposal_id}`.
   `awaiting_user` means the proposal is pending. `opened` only means the
   person opened its editor and the same live editor acknowledged the handoff;
   an abandoned handoff stays pending while its project revision is current.
   Opening does not mean a model ran or that a take was approved. Respect `declined`, `cancelled`, `expired`, `stale` and
   `editor_closed`. If asked to withdraw a **pending** proposal, use
   `project_performance_request_cancel` with the same two fields. This
   cannot cancel or undo a job started separately by the person. Check the
   returned status rather than assuming it withdrew anything. Restart and
   revision changes require a fresh read; do not replay an old decision.

Pass only the fields listed for the chosen `target.mode`; never attach text,
settings edits, audio, paths, consent or approval flags:

| Mode | Required fields inside `target` besides `mode` |
|---|---|
| `style`, `role`, `paired_style`, `reading`, `prosody` | `bid` |
| `scenes` | `chapter` |
| `cue` | `chapter`, `bid` in that chapter |
| `line`, `line_private` | `bid`, explicit `profile:"ru@1"` or `"zh@1"` |
| `batch` | `chapter`, `selected_ids` containing 1–32 distinct visible block IDs in it |
| `blind`, `restored_history`, `evidence` | `bid`, positive saved candidate `take` distinct from the current reference |

For example, to prepare a Russian same-line rehearsal of «Я не вернусь», preview
`{"pid":"book17","expected_revision":12,"target":{"mode":"line_private","bid":"b17","profile":"ru@1"}}`
only if `line_private` was advertised for that exact block (include `bid` in
capabilities). The person reviews the negation in the editor. A block bound to
a retained Line source can only reopen it; private audition is unavailable
(`line_private_retained_source`), even if the saved source no longer passes its
checks. For an already consented **Project**-retained eligible recording with
the requested profile, use `line`. Do not substitute private mode to salvage
a retained-source approval or offer either as a voice conversion.

For `prosody`, ask only for the advertised block-scoped handoff. Its destination
is an unselected comparison, not a take, report, job or recording. The person
chooses the takes, listens before revealing them, and invokes the read-only
check. Do not call an undocumented route, reuse a comparison token as editor
authority, or infer readiness from an `opened` proposal. The agent does not
receive the prosody observations or the optional temporary audio copy. Preparing
or playing that copy is a person-only action, not an MCP tool or audio resource.
See the [six-language review guide](acting-prosody.md). In the Windows preview, the quality report's **Compare recognized text** is a local view of differences already saved by recognition. It does not authorize a fresh check or adoption, or establish stress, tones, accent or delivery.

When the operator wants to compare two recordings of the same words to capture
pace and pauses, open the delivery tools with a `style` or `line_private`
proposal only if the needed mode is advertised. The person records, listens to,
and confirms both readings in the editor. A measured style and any suggested
pauses are drafts, not edits or accepted takes. Do not equate `paired_style`
with measuring recordings: it selects the paired style comparison workflow.
There is no MCP call to collect recordings, calculate these measurements,
confirm pronunciation, or choose a take for the person.

On `acting_conflict`, reread the project and discuss changes before proposing
again. `acting_missing` means the feature or target is unavailable in that
scope. `acting_invalid` means the input shape or IDs need correction;
`acting_busy` is not permission to bypass the queue. A result such as
`line_retention_required`, `line_private_retained_source`, `missing_profile`, `unsupported_mode` or
`comparison_unavailable` should be explained, not converted to another action.

An acting request, when supported, queues a **proposal** for the local editor. It
does not queue synthesis, control a microphone, authorize storage, write a
scene, or approve a take. A timing or style proposal is not an acoustic-quality
pass. The person completes the relevant checked workflow in the editor:

For a written Drama 3 cue in a Russian block, the person can confirm the cue
language in the editor without recording or inventing a measured style. The
agent cannot submit that confirmation or the cue on the person's behalf.

| Task | What the agent can propose when advertised | What remains in the editor |
|---|---|---|
| Role and style | Open a relevant role or style workflow; identify a block using stable IDs. | Pick a voice independently, choose or revise style, confirm its losses, and explicitly apply if desired. |
| Reading and language | Check capabilities for the exact saved block and propose only `{"mode":"reading","bid":"b17"}` if advertised. | Opening the proposal only focuses **Open reading settings**. The person separately opens the private reading, confirms alternate text, previews, saves or undoes. No manuscript, profile, confirmation or reading plan is sent through this hand-off. |
| Scene and cue | Target a chapter or block for review. | Review scene bounds, affected roles, transitions and cue; do not silently accept a suggestion. |
| Recording and storage | Explain the options and open an appropriate review, not a recording. | Start the mic, import or select a take, declare consent and choose **Session**, **Project** or **Parameters only** as supported. |
| Private same-line audition | Prepare an editor hand-off if the private line mode is advertised. | Capture and confirm the exact line, language, pronunciation and timing, then explicitly audition. Nothing becomes a take. The agent does not get the temporary FLAC, transcript, anchors or result handle. |
| Retained line candidate | Request review of an eligible retained line source and profile when offered. | Reopen and recheck fresh evidence, accept losses, generate, then listen. Saved source and saved candidate are different; neither is approval. |
| Blind and paired style trials | Target an eligible trial or comparison. | Listen before revealing identities, choose a side, tie or neither; choose separately whether to approve a non-neutral eligible candidate. |
| Chapter batch | Propose an explicit chapter and set of blocks. | Verify exact ready rows, costs and losses; grant start, stop or review a fresh resume. Batch results do not choose the active take. |
| Restored history and evidence | Target an eligible local saved candidate for review. | Verify and compare fresh neighbors, then choose. No old token, imported archive or private preview restores authority. Evidence is never acceptance. |
| Jev listening assistance | Propose the existing `evidence` workflow when advertised. No agent tool runs this advisory. | In the separate assisted view, after any blind vote, explicitly run local Jev on the same current saved candidate and neighbors context. |
| Change the voice in a recording | No working conversion should be inferred from line timing, Qwen cloning or informational UI. | Report unavailable unless the live build separately advertises the approved conversion handler. No substitution. |

**Negative authority examples:** “approve take 3” does not justify calling legacy
`block_director_accept`, setting `active` or `approved_take` with `project_update`,
or synthesizing a missing checked candidate on another engine. “Record now”
does not justify clicking the mic in UI automation or constructing local editor
headers/nonces over HTTP. “Export the demo” does not justify retrieving private
audio through `project_take_file`, printing transcripts or exporting a package as
a workaround. Only fetch the normal saved material explicitly needed for a
separate, authorized reading or export task. Do not serialize editor nonces,
proofs, model data, raw audio or transcripts into tool results or diagnostics.
If a component is missing, say which one. Acting does not download or fall back
to cloud. Use the standard Setup/Models workflow only with explicit permission.

With no existing take, a person's checked **Use** can set a saved candidate active
without approval. Do not offer that action for a private rehearsal, a neutral
arm, or an unverified history row. Ordinary non-acting Director workflows remain
separate.

### Optional Jev assisted review of a saved acting candidate

1. Verify that the saved generated candidate and its current comparison
   reference are still the ones the person intends to listen to. Ask them to
   confirm the text checks before relying on any assistance. Do not reveal
   model names, scores or observations to a blind listener before their vote.
2. If `evidence` is advertised and the person wants a hand-off, use the
   normal preview/proposal flow with
   `{"pid":"book17","expected_revision":12,"target":{"mode":"evidence","bid":"b17","take":3}}`.
   Supply real IDs and revision. This selects a review, **not** Jev or any
   approval action; do not send an `advisory` argument through MCP or call the
   editor's HTTP routes to start the job. Ask the person to open the separate
   assisted review after listening.
3. Explain what the report can and cannot mean. Manual Jev reviews the kept
   candidate's first up-to-24 seconds for pronunciation and eligible
   generated joins at the real montage boundaries. Only an explicit opt-in
   requests technical shortlisting, with an existing strict ASR text-check
   pass. This is categorical listening advice on that comparison, not an
   automatically selected winner, and it ignores accent. Do not combine it
   with voice-reference ranking scores.
4. A missing local runtime is a stop, not a fallback. An unavailable or
   partial result, missing decision, insufficient evidence or ASR/Jev
   disagreement calls for listening. No annotation, selection, pin,
   approval, retry/render or installation follows automatically. Do not
   claim Russian or Chinese acceptance from these observations.

### Director review

Use these tools after voicing when the listener wants to check the pace or an edit. Call `project_get` for chapter and block IDs. Give playback URLs to the user's Studio window or use them with a local player. Run queued operations to completion with `studio_wait`. Use `job_cancel` if the listener stops an analysis.

Check `models_status` for the optional Jev Tiny model. To install it, call `models_download` with `{"ids":["qwen-audio-jev"]}` and wait with `studio_wait` using `{"until":"download"}`. Measurements, playback and manual A/B are available before installation.

1. Call `project_director_analyze` with `{"pid":"project","chapter":"chapter","tempo_threshold":20}`, then `project_director_report` with `{"pid":"project"}`. The report gives ASR-based block and articulation rates, missing timings, and adjacent joins. Use `project_check_takes` for active takes that still need recognition.
2. Call `project_director_analyze` with `{"pid":"project","joins":[{"left":"b1","right":"b2"}],"jev":true}` for the same voice montage on both the preview and Jev input. Use `jev:false` for audio only. Treat the result as a suggestion to listen. Complex overlaps, planned interruptions, chapter boundaries and joins with intervening unvoiced blocks are listed with their eligibility.
3. Save a pace target with `project_director_tempo_mark_set` and `{"pid":"project","id":"slow-ending","chapter":"chapter","start_block":"b1","end_block":"b3","kind":"slow_down","max_wpm":120}`. The report includes the mark and its validity. Remove it with `project_director_tempo_mark_delete` and `{"pid":"project","id":"slow-ending"}`.
4. Use `project_director_issue_set` after a listening decision, for example `{"pid":"project","id":"issue","status":"accepted","remark":"Deliberate pause","expected_fingerprint":"from-report"}`. A conflict means the listener needs the updated analysis. The queue status is independent of block approval.
5. To smooth a Drama 3 join, use `block_director_candidate` with `{"pid":"project","bid":"b2","match_previous":{"block":"b1","take":3}}` instead of specifying a voice or rate. Use the immediately preceding visible block in the same chapter, same speaker, language and library voice. Its active take must be untrimmed, without defects or a previous match, and between 0.5 seconds and the reference limit (at most 12 seconds). Timeline cues and interruptions are excluded. The tool reuses the recorded transcript, checks the resulting take, and returns `matched_rate`. Tempo correction is limited to 8% in either direction and skipped for short lines and explicit pauses. Compare with neighbors. A failed check or changed source makes the comparison listen-only. Accepting a matched take sets the block field `match_previous: true`. Each render uses the preceding visible block’s current take in place of `own_ref`. After changing voices, render the source first. An unavailable or stale source stops the render. Set the field to `false` to unlink. Unlink before accepting an unrelated candidate. During batch synthesis the source completes quality checks and retries before the linked line is rendered.
6. Call `block_director_candidate` with `{"pid":"project","bid":"b2","check":true}` to save a new candidate with optional QC. Compare it or an existing take with `block_director_compare` and `{"pid":"project","bid":"b2","candidate_take":2,"mode":"neighbors"}`. Present the sides without revealing take numbers until the listener has heard them. After explicit acceptance, pass the returned `approved_take`, `candidate_take`, `mode`, `fingerprint`, and `comparison` with `pid` and `bid` to `block_director_accept`. Keeping the approval or declaring a tie requires no write. Run a new comparison if the acceptance conflicts.
7. Read `project_director_baseline_get` with `{"pid":"project","chapter":"chapter"}` and pass its revision to `project_director_baseline_set`, for example `{"pid":"project","chapter":"chapter","name":"First edit","expected_revision":5,"allow_missing":true}`. Future reads compare the chapter by block ID. To hear a changed block against the saved chapter take, add `"baseline_chapter":"chapter"` to `block_director_compare`. Only a comparison with `can_accept:true` can be used to change approval.

#### Correct a jump in pace or unclear pronunciation

1. In `project_director_report`, inspect `joins[].pace` for the before and after rates. A large change between adjacent blocks of the same speaker and language enters the relisten queue. Play the join first to check whether the change fits the story.
2. Call `block_director_pronunciation` with `{"pid":"project","bid":"b10"}`. Wait with `studio_wait`. Examine the saved recognized words and error rate separately from Jev's perceived accent and clarity labels. Correctly recognized words can still sound accented. Listen to confirm.
3. Save a candidate with `block_director_candidate` and `{"pid":"project","bid":"b10","voice":"Gong Jun RU Narrator","rate":0.9,"check":true}`. Omit `voice` for a tempo-only experiment. Choose the library reference with speech in the target language and use `rate` for the opening pace. Existing inline rate tags continue to apply where they occur.
4. Use `block_director_compare` with the new take and `"mode":"neighbors"`. You can assess the candidate again by passing its take number to `block_director_pronunciation`. Accept only after listening. For a current unapproved reference, pass `reference_take` from the comparison as `approved_take` in the accept call.

**Mandarin pinyin (Drama 3).** Read `block_stress_words` for Han occurrences, then propose `selection:{start,end,literal,pinyin}` via `block_stress_agent_preview` (one 行, half-open scalar offsets, e.g. `hang2` in 银行 or `xing2` in 行走). Ask the author to approve the matching preview in **How to pronounce**. A trial does not adopt itself. The Russian stress Jev tool cannot certify Mandarin tones.

**One written word's stress.** Read `studio://guide/stress-audition` (or `studio_guide`, topic `stress-audition`) and call `block_stress_words` for the saved occurrence and vowel positions. `block_stress_agent_preview` accepts `pid,bid,revision,take,selection` and returns a pending request ID and a public display code. Tell the author only the display code so they can match and approve the exact preview. After approval, use the same snapshot with `request_id` in `block_stress_agent_preview`, `block_stress_agent_render`, optional `block_stress_agent_jev` and `block_stress_agent_status`. Keep the request ID private. Jev reports separate suggestions about the whole A/B line. An intelligible word can still have an added or missing sound, and Jev can be wrong about stress. Only the author can listen to and choose the take in the editor. Do not store IPA in the script, change the engine, or simulate approval.

**Partial Russian IPA suggestions, not a trial.** For an otherwise unlisted Russian word in a Drama 3 block, `profile_draft` means an untagged proposal from the fork, not engine input or a newly selected take. A vowel choice or manual IPA may still be needed. Read `studio://guide/ipa-annotations` where advertised. Use `block_ipa_suggest_request` with the saved `pid,bid,revision` and exact `selection:{start,end,source}` in Unicode scalar offsets. Tell the author only the display code. In **How to speak…**, they select the exact saved range, open **Suggest transcription**, run **Generate suggestions**, and choose **Find assistant requests** to check and authorize that code. Use the same scope and private request ID in `block_ipa_suggest_generate` once, then `block_ipa_suggest_status`. The offline proposer may return options or leave some words unmarked. Only the author can opt into extra local dictionary hints on that exact grant. `stress_hint` and its source-tagged lexical options are not context decisions, engine input or an invitation to rewrite the word; keep author marks and leave unresolved readings unresolved. Keep that uncertainty: the drafts are not exact engine input and do not run synthesis, accept a take or save a note. Do not treat authorization to suggest as permission to change the project or reveal the existing author layer. To copy blocks with the author's saved IPA notes, the author must use **Duplicate block** in the editor. Generic project updates can create ordinary blocks but do not copy these private notes.

**Optional Russian stress dictionary setup.** If advertised, `ipa_dictionary_status` only reports the pinned fork packages, local states and download progress. It cannot install, stop or authorize a download. Do not pass these component IDs to `models_download` or start a download through generic window tools. In **Settings → Models → Text preparation · stress**, the author reviews the chosen source, size, license and checksum, then selects its named **Download** button locally to start the download. A successful install is not permission to enable hints on any proposal or grant. Ordinary offline proposals remain available without the dictionaries.

#### Let Jev select a cloned take

Use the MCP prompt `select_cloned_take_with_jev` or `studio_guide` with `{"topic":"jev-clone-selection"}`. Jev assesses the audio of each take separately with the same questions on perceived accent and clarity. Run the following steps when the user delegates listening to Jev. Keep `apply` off by default. Change the active take only when the user explicitly requests application and `apply:true` is set for this run.

1. Read `project_get` and resolve the block and saved takes. Use the valid approved take as the reference, or the active take if none is approved. Compare only alternate takes of the same block and text. To prepare candidates, use `block_director_candidate` with `check:true` and a verified reference voice from `voices_list`. Keep rate, engine and wording consistent when testing a change of reference. Wait for each job with `studio_wait`. Use `project_check_takes` for an active reference without recognition QC.
2. Call `block_director_pronunciation` with `{"pid":"project","bid":"b10","take":2}` separately for the reference and each candidate. Read the finished job's `result`, including `qc`, `audio_seconds`, `duration`, `lang`, `question_version` and both `jev.*.decision.probabilities` maps. Read complete MCP results from `structuredContent`. Require both decision maps, recognition QC with `text_checked:true` and `passed:true`, a finite WER and an assessment covering the whole take. This tool listens to at most the first 24 seconds. Use results from the same language and question version. If the reference cannot be assessed under these conditions, return `needs_review`.
3. Read probabilities for the favorable labels. For Russian use `произношение близко к нейтральному русскому` and `слова произнесены отчётливо`. For other languages use `pronunciation close to native` and `words pronounced clearly`. The uncertainty label is `недостаточно данных` or `insufficient evidence`. For automatic choice, require its probability to be at most 0.25 on both questions on the reference and every candidate being ranked. Exclude candidates whose WER exceeds the reference by more than 0.05. If any requested take lacks usable Jev evidence, return `needs_review` and name the take.
4. For `accent`, rank by the probability of pronunciation close to native and use clarity as the secondary metric. For `clarity`, swap the metrics. A candidate wins when its favorable primary label has the highest probability in its own decision, its primary score beats the reference by at least **0.12**, its secondary score is within **0.05** of the reference or better, and it leads the next eligible candidate by at least **0.05** on the primary metric. Return `keep_reference` when the reference leads or no candidate meets the margin. Return `needs_review` when two eligible candidates tie within the 0.05 margin. These are editorial margins on model outputs. Report the numbers and the selected take or reason for keeping the reference.
5. For a winner run `block_director_compare` with `mode:"neighbors"` against the same reference. Require `can_accept:true`, `text_changed:false`, and matching reference and candidate take numbers. Keep the result as a recommendation unless this run explicitly delegates application. When applying, use the returned `mode`, `fingerprint` and `comparison` with `block_director_accept`, along with `candidate_take` and `approved_take` from the comparison. If there was no approved take, send the returned `reference_take` as `approved_take`. Read `project_get` to confirm activation. On a conflict, discard the result and reassess the refreshed takes before applying. Leave the active take, approval and pin alone for `keep_reference` or `needs_review`.

Example MCP prompt parameters for a report on saved takes 2 and 3:

```json
{"name":"select_cloned_take_with_jev","arguments":{"pid":"project","bid":"b10","takes":"2,3","goal":"accent"}}
```

For a delegated selection and activation use the same call with `"apply":"true"`. Prompt arguments are strings. If `takes` is omitted, use the block's saved director candidates besides the reference.

- **One call**: `speak_text` (text, voice, engine, lang, format, direction) gives an audio file; the same arguments
  again answer with the same file at once. Longer work answers `done: false` with its job: `studio_wait`, then call
  again.
- **Speak aloud as you write** (a voice for an agent, heard from the studio): `say_start` (voice, engine - default
  qwen3-tts, first sound in about 0.1 s - lang, direction) opens a session; send your answer with `say_text` while you
  write it, a few words at a time, without waiting for the end: each finished phrase is voiced at once and plays from
  the studio's window, the next one ready before the last stops; `end: true` with the last piece says the rest.
  `say_stop` falls silent at once (the person speaks over you), `say_state` shows each phrase and how soon it was
  heard. It needs the studio's window open; a session is a Speech project, kept with its takes.
- **Talk with a person by voice** (the studio as an agent's walkie-talkie): only the person turns the microphone on,
  with Live's button in the window - no tool and no `ui_*` click or key does, and the window shows while it is on
  (`mic_state`, with the recogniser that hears now). With no window of the studio open for a few seconds it turns off by itself. `voice_listen_start` joins
  the conversation the person started (mic_off: ask them to press Live; its `engine` changes the recogniser of the
  running conversation at once); `voice_listen` (after the last `heard`) waits
  for their next phrase; answer with `say_start` / `say_text` as you write; listen again. A line with `echo: true` is
  the studio's own voice heard back through the microphone: do not answer it. The setting `live_echo_guard` keeps the
  studio from hearing itself: `duplex` (the default) does not hear the microphone while the studio's sound is louder
  than it, `gate` adds the owner's voice gate, `text` only marks echo.
  When the person speaks over the studio (two words or more, not a backchannel or a cough), `voice_floor` tells it as
  an event. By the setting `live_interrupt` (`agent` by default) the studio goes on about 18 dB quieter and you
  decide: `say_stop` gives them the floor, `say_continue` goes on; with no word from you within `live_interrupt_ms`
  (1200 ms) it stops by itself and the event says `auto`. `always` stops it at once, `never` never does.
  How the person speaks, counted by the studio from the recogniser's word timings: `voice_metrics` (from, to: line
  numbers of `voice_listen`) gives words a minute, the pauses of 500 ms and 1000 ms, filler words with where they
  were (a lower bound: recognition drops 'эээ' and 'um'), how soon they answered the studio and their speech and
  silence; `voice_lines` gives their lines with each word's time, to quote them. Quote these numbers, never count
  yourself. To compare two attempts or two engines, `live_bench` measures and keeps each run as a JSON file in the
  studio's `bench` folder (the answer has its path): `latency` — the median and 95th percentile of the waits of the
  last conversation steps; `floor` — phrases marked as an interruption or not against the rule that raises one;
  `asr` — the word error rate on `bench/asr.json` (recordings with their texts). Roles make Live a trainer for
  any conversation: `live_role_list` gives the ready ideas of who you play (interviewer, investor, client, skeptic,
  boss, difficult colleague, audience, language partner, debate opponent, and the person's own — each a file in the
  studio's `roles` folder: name, goal, persona, `opens`, turns, difficulty, checks, notes), `live_role_set` takes one
  (`id`), changes it for this conversation (`role` fields over it) or takes a role of your own with no file (`role`
  alone; `save` keeps it as a file, `remove` bins one) — make new ones up with the person by talking: a hard
  conversation, a diction or language drill, an improvisation, a scene of a play. A role is a suggestion, never a
  frame; the person may pick one in Live's window, and `studio_status` shows it as `live_role`. It works best when you
  open with `opens`, ask one thing per turn in at most two sentences and stop after about `turns` turns. When the
  conversation is over, `live_role_review` (your `quotes`, `fixes`, `goal`) gives the person's numbers under the role
  and how they moved since their last review of it; tell them. You may turn the microphone down, never up: `voice_listen_mute` mutes it,
  `voice_listen_stop` ends the conversation. A phrase the person types in Live (`voice_listen_type` puts one in) comes
  from `voice_listen` like a spoken one. `say_silence` stops everything said aloud, in every session. The person's
  microphone test in Live: `voice_record_level` while it runs, `mic_test_stop`, `mic_test_audio` for what it heard.
  To compare engines with the person, `studio_timings` tells how long each step took: each phrase recognised (the
  recogniser, recognise_ms, after_speech_ms), each phrase said aloud (heard_ms from its text to its first sound,
  first_ms, synth_ms) and each engine loaded; `say_state` with `last` gives a session's latest phrases.
  The voice the person chose in Live (`say_voice`, set with `say_voice_set`) is what `say_start` speaks with when you
  give no engine or voice: leave them out unless the person asks for another.
- **Voice gate** (Live starts a conversation only on the owner's own voice, and, when set, a wake word; off by default): `voice_gate` reads the settings and whether the owner has enrolled a voice; `voice_gate_set` turns it on and sets the threshold, the wake word (or none) and autostart; `voice_gate_enroll` learns the owner's voice from the last microphone test recording (run the mic test first); `voice_gate_forget` drops it; `voice_gate_test` turns the live voice check on or off, `voice_gate_score` reads its live match against the enrolled voice, and `voice_gate_wake_score` reads how strongly the configured wake phrase was recognised in the same check (say the phrase and watch). While the gate is on, only the owner's phrases reach you from `voice_listen`.
- **Projects**: `projects_list`, `project_create` (paragraphs become blocks; "Anna: ..." lines become a dialogue; use `corpus: "ru_hard"` instead of text for the default engine check, `ru_acting` or `zh_acting` for synthetic Russian or Mandarin spoken lines, or `ru_prosody` for five Russian listening prompts about pauses and sentence stress. Omit `lang` to keep the corpus default and choose a compatible engine and voice explicitly. Supplying `lang` changes the project language, not the stock text. Optional sets do not auto-select a library voice. `ru_hard` may pick one if the engine needs one and has no presets; a matching language and the needed reference transcript are preferences, not guarantees. With `zh_acting`, an active GigaAM v4 will not recognize Mandarin or fall back. Ask the user to select an installed Mandarin recognizer such as CrisperWhisper in **Settings → Models → Speech · ASR**; do not change the app-wide selection just to test a set. For `zh_acting`, listen for the tones in 买 (*mǎi*) and 卖 (*mài*); for `ru_prosody`, listen for unbroken hyphenated words, pauses around the aside, and whether the focus moves between speaker and object),
  `project_restore` (take back a project deleted to the recycle bin, as the window's Undo), `project_get` (a project comes without its pronunciation dictionary: `project_dictionary_get` reads its rules), `project_update` (send the whole project back with your edits, its dictionary untouched - those rules are changed with `project_dictionary_set`; changed blocks go stale; a block's `lang` marks a passage in another language, and `settings.lang_voices` gives each such language a voice; `settings.normalize_off` leaves groups of normalisation as written; `settings.one_voice` voices every block with the project's engine, voice and sampling, the cast kept; `characters` gives each character a gender and age; a take's `cut` [start, end] in seconds is the part of it the project plays and exports, the file staying whole; a block's `fx` and a character's `cast_fx` set a voice effect carried over from Game Dub - radio, phone or loudspeaker (`none` on a block takes its character's off) - applied at export and when the window plays the take, the take itself staying raw; a block's `mix` is its clip's montage from the track editor - `gain_db` (-40..24), `fade_in` and `fade_out` in seconds over the part of the take its `cut` keeps - applied after the effect and the even level at export and when the window plays the take; `settings.export_name` and `settings.clip_name` name the export's files and the per-block files by a template - {project}, {chapter}, {n}, {date}, and for blocks also {speaker}, {text}, {block}; empty keeps the studio's names, and several files need {n} or {chapter}; `settings.level_pieces` (on by default) brings every take to one loudness before the mix, as Dub levels its phrases, so quiet and loud pieces and voices sound alike, the export preset then setting the whole file's loudness; `settings.qc.heuristics` lists the checks of each new take's sound carried over from Game Dub - defect, clipping, length, edge, long_pause, little_speech, loudness, pause_noise (on by default), audio_repeat, whistle (costly, off): a defect redoes the take, a suspect is recognised by Parakeet and Whisper and redone on a repeat or mush, the rest are notes on the take's qc), `project_auto_cast` (library voices for the characters without one, by gender, age and language),
  `project_synth` (new and stale blocks, or `ids`, `force`, `from`), `project_export_check` (what keeps the export back:
  missing, stale, failed, a take file changed after voicing, a take longer than its cue), `project_quality` (active take summary: passed includes manual approvals; acoustic or voice-similarity failures can appear without a word check. Read `text_checked`, `heard` and `wer` on the take in `project_get` separately from `issues` and `notes`, including listening requests. The summary light cannot verify stress, tones, accent, intended pauses, or acting), `block_fix` (mend a failed take in place: the sentences gone wrong voiced again alone and spliced in, a tail or a long gap cut; a whole-sound defect or a one-sentence block voiced again whole; the new take wins only if it checks better), `project_block_fragment` (voice again only the words of a char range of one block and splice them over those words of its active take), `block_ab` (a blind comparison of two local engines on a block: a take each, the active one kept; the pick is a `project_update` of the block's engine, voice, active take and its `ab` votes), `project_check_takes` (check ready takes by recognition now - the unchecked ones or `ids` - whatever the project's settings), `project_enrich` (the director suggests expression tags by meaning, or with `mode` punctuation the punctuation for reading aloud, words kept; apply the after texts with `project_update`), `block_ref_set` (a block's own reference clip and its text instead of a voice; `whole` continues that clip's speech), `project_export` (one file
  with subtitles in SRT, VTT, ASS and LRC and a table of its lines in CSV (result `table`: time, chapter, speaker, text, take, engine, voice) and a `sha256sum` manifest of every file it built (result `manifest`), M4B with chapters, `part_minutes` for long books, `per_chapter` for a file per chapter levelled as one book (the chapters keep their levels against each other), `stems` for a ZIP beside it with a FLAC track per speaker that add up to the file (result `stems`), or `per_block`; `allow_duration` lets only the
  too-long takes through), `project_lint` (before voicing: what would go wrong block by block, errors and warnings), `project_exports`, `project_exports_all` (every built audio file of every project, newest first, with its recipe: how it was made), `project_timeline` (blocks on the export's time scale with overlaps; a
  block's `cut_previous` cuts the reply it interrupts, a previous block's `pause_ms` of 0 joins them), `project_delete`.
  To change a block's numeric seed with the owner's agreement, call project_get and pass its exact top-level rev as a separate project_update argument. In the full project edit only the target block's seed_override to an integer 0–2147483647 (requires its own params), or null to follow the project. An omitted field on a legacy block keeps its previous behavior. Keep all existing takes, approval, voice, text and other sampling unchanged. The project mode still governs the number: Fixed uses it verbatim, +1/−1 treat it as the base for the take number, and Random ignores it. With one_voice, unsupported engines or the controlled Drama 3 phrase set, do not use a per-block number. On project_changed get the current revision and reconcile the authorized edit. Saving does not render. For +1/−1 modes, status[block_id].next_seed in project_get comes from the saved block and identifies the first request for the next ordinary take, not Random, a timeline retry or a history repeat. Review the old and new take seeds separately rather than calling them the same seed.
  A block's `pause_ms` is the pause after it; a negative one makes the next block interrupt. Inside a block, `[pause 500ms]` and `[rate:0.9]` work with every engine, and a pasted SSML subset turns into them (`<break>`, `<prosody rate>`, `<sub alias>`, `<say-as interpret-as="characters">`; `text_prepare` shows how). While a voicing runs:
  `project_queue`, `project_queue_remove`, `project_queue_clear`; `speech_live_watch` hears the blocks as they are
  voiced (each block's sound as a WAV file). `history_list` lists the takes voiced lately.
- **Projects from files**: `project_create_from_subtitles` (SRT, VTT, ASS), `book_preview` + `book_chapter` +
  `project_create_from_book` (an audiobook of the chosen chapters; `dialogue` puts direct speech under its own speaker; `into` rebuilds a project from the edited book keeping the voiced blocks of unchanged paragraphs, `dry_run` counts first), `project_package` / `project_import_package` (one
  `.speechproj` file to move a project), `listen_to_speech` (a recording's transcript).
- **Tracks of a book or play** (music, sounds, ambience beside the voices): `project_track_import` (sound files and
  folders of this computer onto a track, copied into the project's media, one after another), `project_track_upload`
  (one file by upload, as the window does), `project_media_file` and `project_media_peaks` (a clip's sound and its
  waveform), `music_studios` and `project_track_music` (music made in YuE2, MiniMax or ACE-Step Studio on this
  computer by its own song form, a job; the song stays in that studio's library and comes onto a track). The project's `tracks` - each with `id`, `name`, `gain_db`, `muted` and `clips` (`file`, `label`, `start`
  in seconds on the export's scale, `duration`, `cut`, `mix`) - are edited with `project_update`; the export mixes every
  track that is not muted under the voices (not when one chapter is exported alone), and the tracks by speaker give each
  track its own stem. No ducking: the levels are set by the tracks' and clips' gains.
- **Takes and exports as files**: `project_take_file`, `project_take_peaks` (a take's waveform, 25 peaks a second, as the track editor draws it), `project_export_file`, `project_export_save` (copy to a path),
  `project_exports_to_folder`, `project_export_reveal`, `project_export_save_as`.
- **Expression tags differ per engine** (take them from `engine_tags` or `engines_list`, never across engines):
  - `higgs`: `<|category:value|>`, 43 tags (`PROMPTING.md` of the model). Emotion, style and prosody speed, pitch and
    expressiveness go at the start of the sentence: `<|emotion:sadness|>Ну что, начнём.`; pause and sound go at the spot,
    a sound glued to its onomatopoeia with no space: `<|sfx:laughter|>Ха-ха, привет!`. Unknown tags are cut and named.
  - `drama3`: free text in square brackets at the spot (`[laughs]`, `[sighs]`, `[clears throat]`), a span in angle
    brackets (`<whisper>не говори ей</whisper>`, `<slow>`, `<emphasis>`); the block's `direction` becomes the line's
    style prefix. Its tags and directions work poorly in Russian.
  - `supertonic`: `<laugh>`, `<breath>`, `<sigh>` at the spot (the model card names these; it has ten, unpublished).
  - `qwen3-tts`: no tags — they would be read aloud and are cut; write laughter as onomatopoeia in the text (`ха-ха`),
    the delivery as the block's `direction`, which reaches only the model's own nine voices.
  - Pauses `[pause 500ms]` and tempo `[rate:1.2]` work with every engine.
- **Engines**: `engines_list` says what each engine understands (languages, sampling, tags, cloning, `needs_voice`) and
  why one is not available here (Drama 3 needs a 6 GB card, and 32 GB of RAM when the card is under 24 GB or the studio setting `drama_vram_gb` is below the whole model). Local engines: `higgs`, `drama3`, `supertonic` (its own ten
  voices), `qwen3-tts` (nine named voices, cloning, the block's direction as its instruction) and `qwen3-tts-ru` (Russian
  stress marks, a library voice of at most 10 s). A speaker's engine (`cast_engines`) and a block's (`engine`) override
  the project's; cloud engines are set for the whole project only. Cloud engines cost money: `openrouter`, `google` (Gemini; the project's
  `cloud_model` and `cloud_voice`; the studio setting `google_tts_mode`: `standard` - direct requests,
  `or_concurrency` at a time; `batch` - the whole job as one half-price batch that can take hours, safe to restart: a
  batch already sent is found again, not paid twice; `auto` - direct up to 10 phrases, batch from 11;
  `project_google_report` shows the batch waiting, the last job's result with each failed phrase and Google's reason,
  and past batches), `fal`, `runware`. Ask the user before a paid run.
- **Text**: `text_spell_numerals` spells numbers, dates and degrees in editable blocks for Russian, English, Spanish, French, Portuguese and Chinese. Pass the user's locale, each block's effective language and engine. Results stay in request order; unsupported languages return `null`. The tool does not save or synthesize: use `project_update` for accepted changes. `text_prepare` shows how a text will be read (dictionary, Russian normalisation, stress marks, the engine's
  prepared text, not a promise of the raw model payload). If you pass `block`, it must name an existing project block;
  omit it for a project-level or global preview. A fixed Drama trial or its own stress-audition input has a separate exact
  tagged preview: the engine's effective text is still a prediction. `expected_revision` identifies the saved project,
  not a global dictionary revision. `text_stress` gives stress marks and ё with unsure homographs, `text_direct_speech` cuts direct speech (a
  dialogue dash, quotations) apart from the author's words, `dictionary_get` / `dictionary_set` /
  `dictionary_import` (Balabolka .dic, .rex, .bxd), `dictionary_try` + `dictionary_try_file` (hear a rule before saving
  it), `project_dictionary_get` / `project_dictionary_set` (the rules of one project: a project is read without them, so
  change them with these, not with `project_update`; both read whole and save whole, and a large dictionary is read in
  pages - `total`, `next` and `more` say where to continue, and every page carries `rev`, the revision it was read at:
  pass it to the next page and to the set, which then refuses a list whose content changed meanwhile with
  `project_changed` instead of replacing what it never read. `project_dictionary_set` requires the saved integer
  project `rev` and `dictionary_set` requires the unmodified nonblank string `rev` from `dictionary_get`. Scope rules by
  language, voice or engine, not by character identity: two characters using the same voice can share these rules.
  `project_dictionary_counts` counts potential matches in the original text, including hidden blocks, before any scope
  checks or preceding replacements. Inspect an actual block with `text_prepare`. `project_unknown_words` (the words no dictionary knows),
  `project_block_fragment` (voice again only the
  selected words of one block and put them in place of those in its take), `project_text_replace` (replace a project's whole
  text by the same split modes `project_create` takes, or clear the project with an empty text: its name, settings and
  cast stay).
- **Director model**: `podcast_write` (topic and speakers with their manner -> a new project), inside a project
  `project_extend` (what comes next in its script for the speakers it has; the result is lines to add) and
  `project_enrich` with mode `rewrite` and an `instruction` (the chosen blocks worded anew; the result is before and
  after) - neither changes the project, you apply what you accept with `project_update`;
  `project_cast_characters` (one chapter split into the narrator and characters word for word).

## Listening: recognition

- **One call**: `transcribe_file` (path, format text/srt/vtt/ass/json, lang, speakers), `verify_speech` (path and the
  text it should say -> word error rate and each missed, extra or replaced word), `separate_file` (voice and music apart).
- **Recognition settings** (in `listen_update`): `engine` ("" as in Settings, `parakeet` - 25 European languages, and
  `nemotron` - Nemotron 3.5 ASR, 28 languages with punctuation, Chinese and Japanese among them, both on transcribe.cpp
  after `models_download` of `transcribe-engine` and `parakeet` (or `parakeet-ultra`) or `asr-gguf-nemotron`,
  `whisper`, `openrouter`, `fal`), `prompt` (a hint Whisper takes, with the corrections' spellings), `denoise` and
  `denoise_db` (DPDFNet before recognition), `vad` (Silero VAD cuts a long recording for Parakeet and Nemotron at
  pauses: `threshold`, `hysteresis`, `min_speech_ms`, `min_silence_ms`, `pad_ms`).
- **Projects**: `listen_create_from_file` (`listen_upload` uploads a copy),
  `listen_watch_start` / `listen_watch_status` / `listen_watch_stop` (a folder of recordings recognised in the background into files, once or watching it for new ones, going on after a restart), `listen_record_live` (what is heard, phrase by phrase, while the person records from the microphone in the window; the phrases become the recording's first transcript), `listen_record_stop` (ends that recording), `listen_audio` (its sound as a file), `listen_get`, `listen_update` (rename speakers, edit or hide lines, mark
  words `cut`, recognition settings, corrections), `listen_transcribe`, `listen_cut` (a new recording without the
  marked words), `listen_stats` (who speaks how much: talk time, share, words, pace, longest stretch), `listen_export` (with `digits` numbers said in words come out as digits - "двадцать пять" as 25, "сорок пятом" as 45-м - in ru, en, es, fr, pt, de, it, nl, da, the transcript itself unchanged; with `rules`, a broadcaster's subtitle rules from `listen_subtitle_rules`, srt, vtt and ass go onto screens by its line length, lines and longest showing; without it the lines are exported as recognised), `listen_check`, `listen_align` (the reference text laid over the recording, each word
  at the time it was heard; put the lines back with `listen_update`), `listen_to_speech` (the transcript as a Speech project),
  `listen_voices` (each speaker's best clean speech into the voice library). Who a speaker is, by voice:
  `listen_speakers_match` (the most alike named speaker or library voice, with its score and whether it is the same
  person), `listen_speaker_remember` (keep a speaker's voice print under its name so later recordings recognise the
  person), `speaker_profiles_list`, `speaker_profile_delete`.

## OpenAI-compatible API

The studio's own tools for it: `openai_api_status`, `openai_api_key_create` (a new key, shown once),
`openai_api_key_delete`, `openai_api_log`, `openai_api_log_clear`, and `openai_api_models`, `openai_api_speech`,
`openai_api_transcribe` to call it as a program would.

Programs that speak OpenAI's audio API can use the studio directly: `POST http://127.0.0.1:8797/v1/audio/speech`
(`model` tts-1 / higgs / drama3, `voice` a voice name of the library, `instructions`, `speed`, `response_format` mp3,
wav, flac, aac, pcm; beyond OpenAI's fields the project settings of the engine, each over its default: `seed`,
`temperature`, `top_k`, `top_p`, `max_tokens`, `steps` for Supertonic, `loudness` off, video, podcast, acx), `POST /v1/audio/transcriptions` (multipart `file`, `model` whisper-1, `language`,
`response_format` json, text, srt, vtt, verbose_json) and `GET /v1/models`. With a key (`SPEECH_STUDIO_API_TOKEN`, or
one the user made in Settings, API) send `Authorization: Bearer <key>`. Settings, API also shows examples and the latest
requests with their answers (`ui_open_settings` with section api).

For optional acting workflows use the [acting capability and authority matrix](#acting-editor-boundary).
In privacy-aware builds ordinary MCP project replies strip the private
`performance` and `reading_revisions` sections; an ordinary
`project_update` on that projected view preserves the saved private section
under the writer and still rejects stale or conflicting edits. Do not insert
or clear hidden metadata. Use the acting summary to inspect supported fields.

MCP `project_package` makes a separate legacy-compatible archive, with requested
ordinary rendered audio if enabled, but without acting samples, private
reading revisions or local review proof. Agent export operations do not
expose private acting archives as a download or reveal workaround. This does
not disable the person's authorized desktop export with its own retention
choices and checks. Use the editor when a user intentionally needs a reviewed
acting archive; do not try to build it by copying private data through MCP.
