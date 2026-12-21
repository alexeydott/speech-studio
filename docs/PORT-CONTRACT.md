# Port contract
`POST /text/spell-numerals` takes `{locale, blocks: [{text, lang, engine}]}` and returns `{blocks: (string | null)[]}` in request order. Pass each block's effective language or project language as `lang` and the user's locale as `locale` for automatic language and regional conventions. `null` indicates an unsupported language. The operation expands numerals, calendar dates and degrees for the editor; it does not write the project or run synthesis.

The HTTP surface of the studio: the routes the window and the local agents call. The map is not the code: the router
is `build_router` in `crates/speech-server/src/app/router.rs`, re-exported as `speech_server::build_router`; it merges
the routers of `crates/speech-server/src/app/text_api.rs` (imported there as `dict_api`) and
`crates/speech-server/src/app/hub.rs`, and declares the rest itself.

A new route is added in the same change as its row here. The test `crates/speech-server/src/app/tools/tests.rs` reads
the routes of `build_router` from its source to check the tools it exposes, so the router is readable by a test — this
document is kept in step by hand, with that list as the reference when it is unclear.

## Access

The studio listens on `127.0.0.1` only. Every request must carry a local `Host` (`localhost`, `127.0.0.1`, `[::1]`,
`tauri.localhost`); a request with a foreign `Origin` is refused unless it is an `application/json` request. This
origin check does not use `SPEECH_STUDIO_API_TOKEN`. A refusal is the plain text "This studio answers only its own window
and agents on this computer." with status 403.

Errors are JSON in every route: {"error": "<code>", "detail": "<human text>"} with 400, 404, 409 or 500. A stale
save answers 409 with `error` = `project_changed`: a whole-project PUT and the project dictionary PUT carry
`X-Project-Rev`, the revision their state was read at, and the studio refuses them when another window, an agent or a
job saved that project after it, so the window must read it again before saving.

## Server-sent events

| Method | Path | What streams |
| --- | --- | --- |
| GET | /jobs/{job_id}/events | progress of one job until it ends |
| GET | /speech/live | live voicing of a phrase while it is being made |
| GET | /mcp/window | what the window should know about the studio: changes, jobs, hints |

/chat answers with an event stream as well when it is called with streaming enabled.

## Routes

### app

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /app/paths | router.rs |

### books

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /books/{id}/chapters/{index} | router.rs |
| POST | /books/preview | router.rs |
| POST | /books/imports/{id}/cancel | router.rs |

`POST /books/preview` and `POST /projects/from-book` optionally accept the UUID header
`x-book-import-id`. Use a different UUID for each preview, creation or rebuild request.
`POST /books/imports/{id}/cancel` returns `{"cancelled":true}` when cancellation was accepted.
An accepted cancellation prevents publication of the preview or project. If saving has begun,
the route returns `409 book-import-committing` and the original request completes normally.
A request that is no longer active returns `404 book-import-missing`.
`POST /projects/from-book` accepts `summary_only: true` to omit the full project from
the response while keeping its ID and, for a rebuild, its counts and backup path.

### chat

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /chat | router.rs |
| GET | /chat/models | router.rs |

### cloud

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /cloud/catalog | router.rs |
| POST | /cloud/catalog/refresh | router.rs |
| POST | /cloud/estimate | router.rs |
| GET | /cloud/form | router.rs |
| GET | /cloud/keys | router.rs |
| DELETE, PUT | /cloud/keys/{provider} | router.rs |
| GET | /cloud/spend | router.rs |

### diagnostics

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /diagnostics | router.rs |
| POST | /diagnostics/logs/reveal | router.rs |
| POST | /diagnostics/report | router.rs |
| POST | /diagnostics/report/reveal | router.rs |

### dictionary

| Method | Path | Declared in |
| --- | --- | --- |
| GET, PUT | /dictionary | text_api.rs |
| POST | /dictionary/import | text_api.rs |

The dictionary routes carry the same envelope in and out: `{"entries": [...]}`, the rules in the order they apply; a
PUT replaces the whole list. The project's rules are not part of `project.json`: `GET /projects/{pid}` answers
`dictionary: []`, and `GET /projects/{pid}/dictionary` answers the rules of the project folder's `dictionary.json`.
`PUT /projects/{pid}/dictionary` replaces that list whole — an empty list clears the project's rules — and an
ordinary whole-project `PUT /projects/{pid}` carries no dictionary, so an empty `dictionary` array in it leaves the
stored rules as they are.

The MCP dictionary setters always require `rev` from their matching MCP getter. Project `rev` is an integer from 0 to 9,007,199,254,740,991; global `rev` is an opaque nonblank string. Neither token can substitute for the other. `project_dictionary_counts` counts potential matches in original text, including hidden blocks, without pronunciation-rule scope or prior substitutions; it is not a counter of actual applications.

### engine

For a local LoRA merge, `POST /engine/higgs/merge` (MCP `higgs_lora_merge`) accepts exactly `{"quant":"q4_k_m","adapter":"D:/adapters/voice","name":"Demo","scale":1,"mode":"delta_f32"}`. Use an installed `q8_0`, `q6_k` or `q4_k_m`, a local absolute adapter directory or .safetensors/.gguf file, a new portable name (1–80 ASCII letters, digits, hyphens or underscores, excluding Windows devices), scale −2…2 and `delta_f32`, `rankwise_f32` or `rounded_bf16_delta`. Invalid requests fail with 4xx. The response contains `job_id`. The cancellable `higgs_merge` job reports base, adapter, binding, merge (bytes done/total and pct) and publish stages. Success returns `{path,tensors}` with the absolute directory under `models_dir/higgs-custom/<name>` and number of bound tensors. Existing folders and active settings are left intact. A storage move and a merge cannot run at the same time. During a merge, `POST /setup/storage/move` returns HTTP 409. Studio-managed storage links keep the returned model path valid when the directory is moved back.

For a custom Higgs voice, `POST /engine/select` takes `{"key":"higgs_model","value":"D:/voices/Demo"}` with an absolute directory containing one GGUF, `config.json` and `tokenizer.json`. Use `"none"` to clear it. Invalid folders return HTTP 400. Verify `selection.higgs_model` in `GET /engine/capabilities`. The matching MCP tools are `settings_set` and `settings_get` (field `settings.higgs_model`). The [offline merge guide](CUSTOM-VOICE-LORA.md) is available through `studio://guide/higgs-lora` and `studio_guide` with `{"topic":"higgs-lora"}`.

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /engine/capabilities | router.rs |
| GET | /engine/google/models | router.rs |
| DELETE, GET, PUT | /engine/google/settings | router.rs |
| POST | /engine/higgs/merge | router.rs |
| GET | /engine/openrouter/catalog | router.rs |
| POST | /engine/openrouter/catalog/refresh | router.rs |
| GET | /engine/openrouter/models | router.rs |
| DELETE, GET, PUT | /engine/openrouter/settings | router.rs |
| POST | /engine/openrouter/verify | router.rs |
| GET | /engine/openrouter/voices | router.rs |
| POST | /engine/preset | router.rs |
| GET | /engine/presets | router.rs |
| GET, PUT | /engine/proxy/settings | router.rs |
| POST | /engine/proxy/test | router.rs |
| POST | /engine/select | router.rs |
| DELETE, GET, PUT | /engine/server/key | router.rs |
| GET | /engine/server/models | router.rs |
| GET | /engine/tags | router.rs |

### engines

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /engines | router.rs |

### health

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /health | router.rs |

### history

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /history | router.rs |

### hw

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /hw/snapshot | router.rs |

### Audio tools

| Method | Path | Request and response |
| --- | --- | --- |
| POST | /audio-tools/fish/batch | JSON `{requests:[{text,voice?,seed?}]}`. One to four texts, up to 1200 characters each. `voice` is a library name. Requires CUDA. Streams `task.batch.result` with the original `index` and Base64 WAV in `result.audio`, then `task.batch.done` and `[DONE]`. |
| POST | /audio-tools/jev | Multipart `audio` (a recording up to 60 seconds) and `request` (JSON `{question,decision_type,criteria?,stream?}`). `decision_type` is `noul`, `choice`, or `score`. Choice and score require ordered `criteria`. In streaming mode, the uploaded recording feeds 160 ms windows and events include decision artifacts. Both modes end with `task.stream.done` and `[DONE]`. |

Install the optional `fish-audio` and `qwen-audio-jev` components through `/setup/download`. Select the device and runtime options with `/engine/select` using `fish_audio_backend`, `fish_audio_codec_window`, `fish_audio_cache`, `audio_jev_backend`, or `audio_jev_context`. Inference failures after the event stream opens arrive as an `error` event with `error.message`.

### Director review

| Method | Path | Request and response |
| --- | --- | --- |
| POST | /projects/{pid}/director-review/analyze | Accepts `{chapter?, ids?, tempo_threshold?, joins?:[{left,right}], jev?}` and returns `job_id`. Records local pace change under `joins[].pace` for comparable adjacent blocks. Use `joins` for up to 16 preview windows in one job. `jev:true` also rates the chosen eligible joins with the optional Qwen-Audio-Jev Tiny model. |
| GET | /projects/{pid}/director-review | Returns the latest `schema`, `fingerprint`, `stale`, `blocks`, `joins`, `annotations` and model status. Before analysis it returns `status:not_analyzed` and the saved annotations. |
| GET | /projects/{pid}/director-review/audio/{token} | Seekable WAV from the report or comparison job. The JSON response contains the loopback-relative `audio_url`. |
| PUT | /projects/{pid}/director-review/tempo-marks/{id} | Saves `{id,chapter,start_block,end_block,kind,comment?,min_wpm?,max_wpm?,reference_block?,reference_take?,join_left?,join_right?}`. The supported kinds are `slow_down`, `build`, `pause_before_climax` and `note`. A planned pause on a join needs both `join_left` and `join_right`. |
| DELETE | /projects/{pid}/director-review/tempo-marks/{id} | Removes the saved mark and returns updated annotations. |
| PUT | /projects/{pid}/director-review/issues/{id} | Stores `{status,remark?,expected_fingerprint}` against one signal. A stale report or issue returns HTTP 409. The update leaves the block's review and QC independent. |
| GET | /projects/{pid}/director-review/chapters/{cid}/baseline | Returns the project `revision`, saved control version if present, current metrics, changes, summarized shifts, and unavailable reference audio. |
| PUT | /projects/{pid}/director-review/chapters/{cid}/baseline | Saves `{name,expected_revision,allow_missing?,replace?}`. A revision mismatch or an existing version without explicit replacement returns HTTP 409. The snapshot retains measurements when its reference audio becomes unavailable. |
| POST | /projects/{pid}/blocks/{bid}/director-review/candidate | Accepts `{check?,voice?,rate?,match_previous?:{block,take}}` and returns a job ID. `voice` names an alternate library reference. `rate` sets the opening pace from 0.7 to 1.3. For Drama 3, supply the preceding block ID and its active take number in `match_previous` instead of `voice` and `rate`. This forces recognition QC and saves an independent take with `alignment` metadata. The result includes `candidate_take`, `approved_take`, `reference_take`, `matched_rate` (tempo multiplier or null) and `qc_error`. Director acceptance requires passing QC and an unchanged source recording. The job keeps the active take, pinned take and approval. Accepting a matched take sets the block field `match_previous: true`. Each render uses the preceding visible block’s current take in place of `own_ref`. After changing voices, render the source first. An unavailable or stale source stops the render. Set the field to `false` to unlink. For voiced blocks with automatic language selection, project responses include `status[bid].review_lang`, a script-based director hint. A missing hint or `auto` cannot establish a match. Explicit block or project languages take precedence. |
| POST | /projects/{pid}/blocks/{bid}/director-review/pronunciation | Accepts `{take?}` (defaults to the active take) and returns a job ID. Reads saved QC and requests Jev clarity and perceived-accent hints on the first 24 seconds. Results include the assessed duration and explicit per-question or model errors. |
| POST | /projects/{pid}/blocks/{bid}/director-review/compare | Accepts `{candidate_take,mode?,baseline_chapter?}`; `mode` is `line` or `neighbors`. The job returns two randomly ordered playback URLs, anchors, saved QC, `identical_audio` (byte-identical rendered previews), and an acceptance token when applicable. If `can_accept` is false the comparison is for listening only. |
| POST | /projects/{pid}/blocks/{bid}/director-review/accept | Accepts `{approved_take,candidate_take,mode,fingerprint,comparison}` from the comparison. Supply the `reference_take` number as `approved_take` for a current unapproved reference. On success updates active, approval, review and any pin together. A stale comparison returns HTTP 409. For linked blocks only candidates matched to the current preceding take can be accepted. Unlink explicitly to accept an independent recording. |

Tempo is measured from complete words with ASR timings after trim and voice montage. The report gives words per minute of the effective clip and words per minute of speech after excluding interword gaps of at least 250 ms. Voice-only join previews cover up to two seconds on each side before master processing. The optional Jev response is attached to the measured join with a question version and is a hint for listening. The report, preview files and Jev responses are derived data. Saved approvals, marks, decisions and control versions are part of the project.

### One-word stress audition

The editor routes require the same `x-speech-window` UUID and return no cacheable audio. The MCP word list (`block_stress_words`) is read-only and uses the current saved snapshot when the body is empty. The four limited MCP audition tools also require an exact preview explicitly approved by the author before they can access the trial. The current block and take remain unchanged until the author's adoption.

| Method | Path suffix under `/projects/{pid}/blocks/{bid}/stress-audition` | Contract |
| --- | --- | --- |
| POST | `/words` | `{revision,take}` returns the saved `source`, `mode` and eligible word occurrences, each with a half-open Unicode-scalar `[start,end)` range and the ordered `vowels`. |
| POST | `/preview` | `{snapshot:{revision,take},selection:{start,end,vowel,ipa?}}` returns `{token,current_preparation,wire,original_audio_origin:"saved_take",mode,seed,voice,revision,take}`. `current_preparation` is calculated now, not the historical input of the saved original. The vowel index starts at zero. `ipa` is only legal in `drama_ipa` mode, and must be an untagged word transcription. A preview revokes this window's previous trial for the block. |
| POST | `/render` | `{token}` starts a single local synthesis job. The private result is a short-lived audition, not a project take. A successful job returns `{ready:true}`. |
| GET | `/{token}/audio/{side}` | `original` or `candidate` FLAC for the current window; source revision, settings and original audio are checked before delivery. |
| POST | `/jev` | Optional `{token}` asks installed local Jev to review the complete rendered pair. Returns `{status:"queued",job_id,run}`, or `{status:"unavailable"}` without downloading anything. A successful common job result is only `{ready:true}`. |
| POST | `/jev/result` | `{token,run}` returns the session-only `{token,run,revision,take,report}` to the original editor window. The fixed-choice observations for both sides are separate (stress, prominence, word clarity, and others). Missing, uncertain or overlong audio is never interpreted as a pass. The report is not an adoption credential. |
| POST | `/agent/pending` | The owner sends `{token}` and sees only matching proposals' public IDs and display codes. The corresponding opaque MCP request IDs are not returned. |
| POST | `/agent/allow` | The owner explicitly approves `{token,public_id}` for this exact preview. Does not return a transferable credential. `/agent/revoke` accepts `{token,public_id?}`: supply the public ID to revoke that exact grant or still-pending matching proposal, including when the approval acknowledgement was lost. `/agent/owner-state` tells the window whether its A/B can be loaded. |
| POST | `/agent` | In-process access only through the four MCP tools. `{operation:"preview",revision,take,selection}` creates a short-lived proposal; subsequent calls use `request_id` instead of `selection`. Pending access reveals only the proposal's status and display code. Approved access is scoped to the exact saved snapshot and preview and runs at most one render and Jev job. Read the cached session-only typed A/B advice through the private status while the grant is current; this response is not HTTP-cacheable. No audio, arbitrary paths, GUI tokens, or adoption. |
| POST | `/adopt` | Explicit `{token}` selects and approves the candidate, returning `{take}`. Saves with a checked project revision and keeps the previous take. Expired, cross-window or stale tokens do not save a change. |

### jobs

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /jobs | router.rs |
| GET | /jobs/{job_id} | router.rs |
| POST | /jobs/{job_id}/cancel | router.rs |
| GET | /jobs/{job_id}/events | router.rs |

### journal

| Method | Path | Declared in |
| --- | --- | --- |
| DELETE, GET, POST | /journal | router.rs |
| DELETE | /journal/{id} | router.rs |

### listen

| Method | Path | Declared in |
| --- | --- | --- |
| GET, PUT | /listen/{pid} | router.rs |
| POST | /listen/{pid}/aligned | router.rs |
| GET | /listen/{pid}/audio | router.rs |
| POST | /listen/{pid}/check | router.rs |
| POST | /listen/{pid}/cut | router.rs |
| POST | /listen/{pid}/export | router.rs |
| POST | /listen/{pid}/speakers/match | router.rs |
| POST | /listen/{pid}/speakers/remember | router.rs |
| GET | /listen/{pid}/stats | router.rs |
| POST | /listen/{pid}/to-speech | router.rs |
| POST | /listen/{pid}/transcribe | router.rs |
| POST | /listen/{pid}/voices | router.rs |
| POST | /listen/from-path | router.rs |
| GET | /listen/record/live | router.rs |
| POST | /listen/record/start | router.rs |
| POST | /listen/record/stop | router.rs |
| GET | /listen/subtitle-rules | router.rs |
| POST | /listen/upload | router.rs |
| GET, POST | /listen/watch | router.rs |
| POST | /listen/watch/stop | router.rs |

### mcp

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /mcp | router.rs (JSON-RPC request body up to 64 MiB) |
| POST | /mcp/agent-llm/v1/chat/completions | router.rs |
| GET | /mcp/status | router.rs |
| GET | /mcp/window | router.rs |
| POST | /mcp/window/focus | router.rs |
| POST | /mcp/window/result | router.rs |

### mic

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /mic/state | router.rs |

### music

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /music/studios | router.rs |

### openai

| Method | Path | Declared in |
| --- | --- | --- |
| DELETE, POST | /openai/key | router.rs |
| DELETE, GET | /openai/log | router.rs |
| GET | /openai/settings | router.rs |

### pick-file

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /pick-file | router.rs |

Send `{}` to open a local LoRA file dialog (MCP `file_pick`). The response is `{"file":"D:/adapters/voice.gguf"}` or `{"file":null}` on dismissal.

### pick-folder

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /pick-folder | router.rs |

Send `{}` to choose a local directory, including a LoRA adapter folder. The response is `{"dir":"D:/adapters/voice"}` or `{"dir":null}` on dismissal. If the dialog task fails, the server returns HTTP 500.

### projects

| Method | Path | Declared in |
| --- | --- | --- |
| GET, POST | /projects | router.rs |
| DELETE, GET, PUT | /projects/{pid} | router.rs |
| GET | /projects/{pid}/auto-cast | router.rs |
| POST | /projects/{pid}/blocks/{bid}/ab | Both sides of a blind comparison use the same source snapshot. The completed job returns the two take numbers together. A failed or stale comparison leaves the active take and history intact. |
| POST | /projects/{pid}/blocks/{bid}/fix | router.rs |
| POST | /projects/{pid}/blocks/{bid}/fragment | router.rs |
| POST | /projects/{pid}/blocks/{bid}/ref | router.rs |
| POST | /projects/{pid}/cast | router.rs |
| POST | /projects/{pid}/check | router.rs |
| GET, PUT | /projects/{pid}/dictionary | text_api.rs |
| POST | /projects/{pid}/dictionary/try | router.rs |
| GET | /projects/{pid}/dictionary-counts | text_api.rs |
| POST | /projects/{pid}/enrich | router.rs |
| POST | /projects/{pid}/export | router.rs |
| GET | /projects/{pid}/export-check | router.rs |
| GET | /projects/{pid}/exports | router.rs |
| GET | /projects/{pid}/exports/{file} | router.rs |
| POST | /projects/{pid}/exports/{file}/reveal | router.rs |
| POST | /projects/{pid}/exports/{file}/save-as | router.rs |
| POST | /projects/{pid}/exports-to-folder | router.rs |
| POST | /projects/{pid}/extend | router.rs |
| GET | /projects/{pid}/google | router.rs |
| GET | /projects/{pid}/lint | router.rs |
| GET | /projects/{pid}/media/{file} | router.rs |
| GET | /projects/{pid}/media/{file}/peaks | router.rs |
| POST | /projects/{pid}/package | router.rs |
| GET | /projects/{pid}/quality | router.rs |
| DELETE, GET | /projects/{pid}/queue | router.rs |
| DELETE | /projects/{pid}/queue/{n} | router.rs |
| POST | /projects/{pid}/restore | router.rs |
| POST | /projects/{pid}/save-export | router.rs |
| POST | /projects/{pid}/synth | router.rs |
| GET | /projects/{pid}/takes/{file} | router.rs |
| GET | /projects/{pid}/takes/{file}/peaks | router.rs |
| POST | /projects/{pid}/text | router.rs |
| GET | /projects/{pid}/timeline | router.rs |
| POST | /projects/{pid}/tracks/import | router.rs |
| POST | /projects/{pid}/tracks/music | router.rs |
| POST | /projects/{pid}/tracks/upload | router.rs |
| GET | /projects/{pid}/tries/{file} | router.rs |
| GET | /projects/{pid}/unknown-words | text_api.rs |
| POST | /projects/from_url | router.rs |
| POST | /projects/from-book | router.rs |
| POST | /projects/from-subtitles | router.rs |
| POST | /projects/podcast | router.rs |

`POST /projects/{pid}/text` replaces the whole text of the project: the blocks of the old text go away (an empty
`text` clears the project), while the name, settings, cast, characters and book metadata stay; the takes of the
removed blocks stay on disk. `split` is `paragraphs` (the default), `blank` (one block per paragraph between blank
lines) or `lines` (one block per line, a `Name:` line being that speaker's part). `narrator` names the speaker of
the unlabelled prose and defaults to the studio's narrator, never to the first dialogue speaker.
#### Block fragment

`POST /projects/{pid}/blocks/{bid}/fragment` takes `{"from": <number>, "to": <number>, "text": "<phrase>"}`: `from` and
`to` are Unicode scalar indices into the block's text, widened to whole words when they cut through one; `text` replaces
those characters of the block's text, is voiced again in the block's voice and direction, and the job puts it in place
of those words in the active take. The answer is `{"job_id": "<id>"}`; the finished job answers
`{"mode": "fragment", "take": <n>, "active": <n|null>, "adopted": <bool>, "passed": <bool>, "from": <seconds>,
"to": <seconds>}`, where `adopted` is false when the take in place was kept and the block's text was left as it was. A
text, voice or take the block gained meanwhile is not overwritten: the job answers `speech-fragment-edited` and changes
nothing. A window that measured the range on a block it read earlier also sends `"expect_text": "<block text>"` and
`"expect_take": <n|null>`; a block whose text or active take changed while the job waited in the queue answers
`speech-fragment-edited` instead of replacing the words the offsets no longer name. An agent sends neither: the request
snapshots the block's text and active take as it is when the request arrives, and a block changed while the job waited in
the queue answers `speech-fragment-edited` all the same.

The words are placed by the block's prepared projection: a word a dictionary rule or the number normalizer expands
(`NYC` read as `New York City`) keeps the source characters it stands for, so selecting it replaces the whole sound of
that source word, while a literal word with the same spelling keeps its own sound. The phrase is voiced with the delivery
the prepared block gives the replacement at that place and at the source take's stored `native_speed` (the engine tempo it
was written at, a multiple of the normal one) together with its `fit_stretch`, so the new sound is at the pace of the
audio retained beside it; a whole-take replacement starts its own fit budget. A trim moved while the phrase was voiced
answers `speech-fragment-edited` instead of saving a take fitted for other audio.

#### Block recording

`POST /projects/{pid}/blocks/{bid}/ref` is a multipart form: the `file` field is the clip and `text` its transcript (empty —
recognised). `whole` uses the entire clip as the synthesis context (without it only its beginning, up to the reference
length limit, is used); it does not change the block's script. `keep` puts the clip itself into the block as a take of the
text it brings: the take's key names the block's new text, that transcript becomes the block's text, and a phrase voiced
later goes over the kept recording. The extraction and recognition take a while and the editor stays writable: a block whose text, active take
or key changed meanwhile is refused with `speech-recording-edited` instead of overwritten. The kept take is written and
recognised in the global job worker, which owns the models, so an upload beside a running synthesis cannot unload its
engine; the POST answers when that job is done, and a failed keep answers `bad_ref` with the job's error.

### record

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /record/devices | router.rs |
| GET | /record/level | router.rs |
| POST | /record/start | router.rs |
| POST | /record/stop | router.rs |
| POST | /record/test | router.rs |
| GET | /record/test/audio | router.rs |
| POST | /record/test/stop | router.rs |

### renders

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /renders | router.rs |

### separate

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /separate | router.rs |

### settings

| Method | Path | Declared in |
| --- | --- | --- |
| PUT | /settings/ui-lang | router.rs |

### setup

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /setup/browse | router.rs |
| POST | /setup/cancel | router.rs |
| POST | /setup/download | router.rs |
| POST | /setup/import | router.rs |
| POST | /setup/open-models | router.rs |
| POST | /setup/remove | router.rs |
| GET | /setup/status | router.rs |
| GET | /setup/ipa-dictionaries | ipa_annotations/dictionary_download.rs |
| POST | /setup/ipa-dictionaries/download | ipa_annotations/dictionary_download.rs |
| POST | /setup/ipa-dictionaries/cancel | ipa_annotations/dictionary_download.rs |

On Windows **Settings → Models → Text preparation · stress** exposes the optional
data-only dictionary catalog. `GET /setup/ipa-dictionaries` (MCP
`ipa_dictionary_status`) returns `{canDownload,components,active}`: each component
has `id,name,size,sha256,source,sourceUrl,license,licenseUrl,status`
(`missing|installed|blocked|unavailable`); `active` is the existing download
job shape or null. This GET never contacts the source, does not disclose the
models path, and returns `canDownload:false` to MCP.

Only the trusted desktop window may `POST /setup/ipa-dictionaries/download`
with `{id}`, or `POST /setup/ipa-dictionaries/cancel` with `{id:download.id}`.
Both require the private per-launch desktop credential and exact origin.
The named **Download** button starts its job on a trusted author action without
a separate dialog; stop and retry remain author-only.
Download replies with `{download}`, cancel with `{paused}`. The accepted IDs are:

- `ipa-stress-ru`: uccharan stress dictionary data (CC-BY-SA-4.0), no separate
  CLI, DLL or model.
- `ipa-ruaccent-homographs`: RUAccent homograph dictionary (MIT).
- `ipa-ruaccent-yo-homographs`: RUAccent е/ё variants dictionary (MIT).

All three are individually optional and use only immutable URLs in the
`alexeydott/uccharan` fork. The files retain their normal paths under
`models/uccharan` and `models/ruaccent/dictionary` respectively. The RUAccent
rows do not install a full RUAccent model or alter the generic RUAccent
installer's behavior. The job is independent of `/setup/download`; it never
resumes a partial file or starts from launch, catalog refresh, a render, a
project or an MCP tool. Downloading data never enables suggestions or changes
existing text. No mirrors, model proxies or redirected URLs are used. After
checking the exact length and SHA-256, the unpublished file is atomically moved
within the pinned local models directory without replacing any existing file.
An already verified copy needs no transfer; an incompatible existing file or
unsafe destination is refused. `{paused:true}` acknowledges a stop request;
poll while `active.status="downloading"` and `active.phase="stopping"`. A clean
stop becomes `paused` only after the temporary file is deleted and the worker
and component reservation are released. A new start checks that the prior
worker has stopped, and any retry begins from scratch. Once publication is
claimed, cancellation is no longer possible.

`GET /setup/status` includes `downloadDependencies` for Supertonic 3 and Qwen3-TTS. The map lists the components for the configured voicing device and, for the Russian stress adapter, the active Qwen talker quantization. `POST /setup/download` includes missing dependencies in the background job. If the request also names a Qwen talker quantization, that explicit choice takes precedence. Model status, completed files, resumable downloads and selection use `SPEECH_STUDIO_MODELS_ROOT` when set. ONNX Runtime, CUDA/cuDNN, and bundled VC++ libraries remain in the application installation. The setup form installs and checks these runtime components at the same paths the loader uses.

### speaker-profiles

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /speaker-profiles | router.rs |
| DELETE | /speaker-profiles/{name} | router.rs |

### speech

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /speech/bench | router.rs |
| DELETE, POST | /speech/listen | router.rs |
| GET | /speech/listen/floor | router.rs |
| GET | /speech/listen/lines | router.rs |
| GET | /speech/listen/metrics | router.rs |
| POST | /speech/listen/mute | router.rs |
| GET | /speech/listen/next | router.rs |
| POST | /speech/listen/text | router.rs |
| GET | /speech/live | router.rs |
| POST | /speech/role | router.rs |
| POST | /speech/role/review | router.rs |
| GET | /speech/roles | router.rs |
| DELETE, POST | /speech/say | router.rs |
| DELETE, GET, POST | /speech/say/{session} | router.rs |
| POST | /speech/say/{session}/continue | router.rs |
| GET, POST | /speech/say/voice | router.rs |

### speechproj

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /speechproj/import | router.rs |

### text

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /text/direct-speech | router.rs |
| POST | /text/prepare | text_api.rs |
| POST | /text/stress | router.rs |
| GET | /tools/drama-ipa/preview | text_api.rs |

`POST /text/prepare` still previews draft text for ordinary projects; the prepared text is not a guarantee of the raw model payload. A supplied nonexistent `block` returns **404 `block_missing`**, rather than falling back to the project defaults. The Windows Russian Drama 3 experiment
requires `pid`, the saved `block`, and its exact `text`, with no language or engine override. To pin a saved
project snapshot, include `expected_revision`; a mismatch returns **409 `project_changed`**. A refusal (including
rules that change a stock phrase) contains no substituted preview. A successful response names that revision in
`drama_ipa.revision`, gives the request in `prepared.engine_text` and a predicted internal text in
`drama_ipa.expected_effective_text`. For the fixture-only preview, use `mode=plain`, `mode=ipa` or `mode=compat`.
The fixture and saved-block previews do not load or attest a DLL.

### timings

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /timings | router.rs |

### url

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /url/fetches | router.rs |
| DELETE, GET | /url/fetches/{id} | router.rs |
| POST | /url/fetches/{id}/cancel | router.rs |
| POST | /url/fetches/{id}/resume | router.rs |
| GET, POST | /url/probe | router.rs |
| GET | /url/tool | router.rs |
| POST | /url/tool/update | router.rs |

### v1

| Method | Path | Declared in |
| --- | --- | --- |
| POST | /v1/audio/speech | router.rs |
| POST | /v1/audio/transcriptions | router.rs |
| GET | /v1/models | router.rs |

### voice-gate

| Method | Path | Declared in |
| --- | --- | --- |
| GET, POST | /voice-gate | router.rs |
| POST | /voice-gate/enroll | router.rs |
| DELETE | /voice-gate/owner | router.rs |
| GET | /voice-gate/score | router.rs |
| POST | /voice-gate/test | router.rs |
| GET | /voice-gate/wake-score | router.rs |

### voices

`GET /voices/catalog` returns a `revision` and entries tagged with that same revision. `POST /voices/get` accepts `{name, revision?}`; older clients may omit `revision`. When a supplied revision is no longer current, the response includes `refresh_catalog: true` and leaves installed files unchanged.

| Method | Path | Declared in |
| --- | --- | --- |
| GET | /voices | router.rs |
| POST | /voices/card | router.rs |
| GET | /voices/catalog | router.rs |
| POST | /voices/clean | router.rs |
| POST | /voices/delete | router.rs |
| POST | /voices/denoise | router.rs |
| POST | /voices/design | router.rs |
| POST | /voices/design/keep | router.rs |
| GET | /voices/design/sample | router.rs |
| POST | /voices/download-pack | router.rs |
| POST | /voices/export | router.rs |
| POST | /voices/get | router.rs |
| POST | /voices/import | router.rs |
| POST | /voices/import-zip | router.rs |
| POST | /voices/level | Accepts `{name,measure?:boolean}`. Returns `{name,lufs,quiet,voice}` with the current audio revision after measurement or normalization. |
| GET, POST | /voices/photo | router.rs |
| POST | /voices/ref-apply | Accepts `{name,start,end,source_hash?,source_revision?,audio_revision?}` in seconds. Pass both source fields from the selection to detect changed audio, word timings, text or card. For manual trimming pass the displayed voice’s `audio_revision`. Out-of-range or stale edits fail without replacing the recording. |
| POST | /voices/ref-candidates | router.rs |
| POST | /voices/ref-select | Starts an analyze job from `{name,source?:"auto"|"original"|"current",jev?:boolean,asr?}`. The result includes actual `source`, `source_hash` (audio SHA-256), `source_revision` (opaque selection token), candidate ranges, transcripts, `selected` (a zero-based index or null), `method`, and `jev.status` plus per-candidate evidence. `auto` (default) uses the current audio for cleaned voices and otherwise prefers the preserved original. Uses Jev when installed. |
| POST | /voices/ref-keep | Saves a new voice variant from `{job_id,name,index?}`. It uses the recommended index when omitted, verifies that the recording still matches the selection, and returns `{voice}`. |
| POST | /voices/rename | router.rs |
| POST | /voices/restore | router.rs |
| GET | /voices/sample | Exact library name, optional `original=1`. Use `profile=1` for at most 12 seconds of 16 kHz mono PCM WAV. Normal playback supports Range, `Cache-Control: no-store`. `GET /voices` exposes `audio_revision` for refreshing players after equal-size edits. |
| GET | /voices/asr-options?name=… | Returns `{language,models:[{id,label}],preferred}` with installed compatible models for the card language. `language` and `preferred` can be null. |
| POST | /voices/transcribe | Starts local recognition for `{name,asr?}` using the spoken language from the voice card or installed language detection. |
| POST | /voices/transcript | Requires `{name,text}` with a string. An empty string clears the transcript, including voice-pack aliases. |

Voice reference transcription and candidate analysis (when they need fresh
recognition) prefer the selected local recognizer if it supports the voice
card's language and is installed, otherwise an installed compatible local
recognizer. For Chinese, the installed alternatives are Nemotron or CrisperWhisper.
Omit `asr` or use `"auto"` for that policy; use a model ID from `asr-options` for an
exact local choice. An explicit choice is not replaced by an alternate and
requests fresh candidate analysis, not reuse of saved words. Results report
`asr:{id,label,language}` only when recognition actually ran successfully.
These operations do not download ASR components, use a cloud recognizer, or
change global settings.
If the recording's language cannot be detected locally, set it on the voice
card. Automatic detection ranks all languages independently of the project
language or recognizer and declines an ambiguous result.

# Signed component catalogue

`GET /setup/catalogue` returns the state of the signed component channel: `revision`, `updated_at`, `source` (`built-in` or `downloaded`), `can_rollback`, `status`, and `overrides_count`. The catalogue overrides the pinned `url`, `size` and `sha256` of component files used by the setup manifest.

`POST /setup/catalogue/refresh` downloads `docs/components/1/components.json` and its minisign signature from the published channel addresses. The new catalogue is installed only when its signature verifies for Speech Studio, `product` is `speech-studio`, `schema` is `1`, and `revision` is strictly newer than the active one. On success the replaced verified snapshot is retained as `components.previous.snapshot`. A bad signature, another product, or a stale revision is an explicit error and leaves the active catalogue unchanged.

The Windows fork pins `models/drama-engine/drama_engine.dll` from the [fork's versioned Windows build](https://github.com/alexeydott/drama-rs/releases/tag/engine-0.3.2-dot.1) in the application, not in the upstream catalogue. Neither a newly fetched nor a cached or rolled-back catalogue can change its source or checksum; the existing signed catalogue rules still apply to all other files, including Drama 3 weights and the Linux `.so`. `GET /setup/status` reports `engineUpdateAvailable` on `drama3` when the only missing or unverified component file is an existing Windows DLL. Settings → Models offers an optional **Update engine** action, even if the current GPU has too little video memory to run Drama 3. It verifies the whole Drama 3 component as usual, reuses files whose bytes match the pins, and verifies the replacement DLL separately before replacing the old file. The startup neighbor importer never replaces an existing Windows Drama DLL; a manual import must match the pinned digest. This does not make Drama 3 a first-run requirement. If Windows reports the file in use, restart the application and update before starting synthesis.

`POST /setup/catalogue/rollback` restores the verified `components.previous.snapshot`. The snapshot being replaced becomes the previous one, so the rollback itself can be rolled back.

# Speech export

`POST /projects/{pid}/export` returns a job ID. By default it exports the entire project. Pass `chapter` for a chapter, `ids` for a set of block IDs, or both for their intersection. Blocks follow project order. Hidden and non-speaking blocks are skipped. Additional timeline tracks are included only in whole-project exports.

For multi-file audio exports, each entry in `parts` includes file-local marks, duration, LUFS before and after levelling, and an ACX report when requested. Marks in the top-level result use the concatenated output timeline. The top-level ACX report is the first failed report, or the first report if all passed. Each ACX file has its own opening and closing room tone.

With `per_block: true`, the job encodes each take as its own file. An optional `folder` names an existing absolute destination directory, typically obtained via `POST /pick-folder`. Each run creates a new subfolder there and publishes finished files individually. The terminal result gives that subfolder and its relative `files` and `recipe`. When `folder` is omitted, the existing project export directory and result paths still apply.

Both filename templates (`export_name` and `clip_name`) accept a width from 1 to 20 after `n`. For the first file, `{n3}` gives `001` and `{n5}` gives `00001`. The width is a minimum. Plain `{n}` uses two digits for joined exports and three for separate clips.

`GET /jobs/{job_id}/events` streams progress and the terminal result. Separate-file progress includes the output `folder` and a `saved` count. `POST /jobs/{job_id}/cancel` requests cancellation. Files that have already been saved remain in the output directory.

# Voice library transfer

`GET /voices/transfer/guide?lang=ru` returns `{lang,text}` with the local Markdown workflow for authors and agents. UI locale is independent of synthesis language. The six languages (en, ru, es, fr, pt, zh) also have matching MCP resources and tool topics, e.g. `studio://guide/voice-transfer/ru` and `studio_guide {"topic":"voice-transfer/ru"}`. The HTTP view uses the primary language for regional tags and defaults to English for unsupported or omitted locales. Reading a guide does not touch voices, models or the network.

`POST /voices/transfer/reference` takes `{source, engine?, audio_revision?, start?, end?}`. The source is an existing library voice or variant. Omit both bounds for automatic selection, or supply both in seconds from the original clip (at least 0.5 seconds, within the selected engine’s maximum, including padding: 10 seconds for the Russian stress adapter, otherwise 12). Returns `{id,base,transcript,audio_revision,origin_revision,start,end,duration,limit,engines,assistant,ruaccent}`. `origin_revision` identifies the verified source, its parent and the exact prepared reference audio. Do not reuse old takes after it changes. A manual partial-word cut has no proposed transcript. Recheck even automatic transcripts. Each engine lists `id, name, languages, max_chars, requires_text, max_reference_secs, unavailable`. For Russian stress specify `qwen3-tts-ru` on both requests. Its 10 s maximum includes padding. `ruaccent` reports automatic stress availability. Manual + before a Russian vowel and U+0301 after it are supported with or without RUAccent. Empty languages means detection from text. The optional helper destination is `{label,external,revision,ready,unavailable_reason?}`. The shared Agent (MCP) provider is not available as the transfer helper. This does not restrict MCP transfer operations that supply their own text.

`POST /voices/transfer` accepts the legacy `{source,lang,text}` for Qwen3-TTS Base audio-only cloning. For reviewed transfer add `engine`, `reference_id`, `reference_mode` and optional nonnegative integer `seed`. Use the engine's language and character limits. `with_transcript` requires `reference_text` matching the clip in the source language (up to 1024 characters). `audio_only` forbids it. Engines are `qwen3-tts`, `qwen3-tts-ru`, `higgs`, `voxcpm2`, `audio8`, `drama3` and `fish-audio`; check the current `engines` list. Audio8, Drama 3 and Fish Audio S2 Pro require transcripts. The native Higgs, Drama 3 and Fish adapters rely on the text for the spoken language; the language field still describes the target and is used by the studio. A missing engine returns 409 `transfer_model_missing`. No automatic engine switch.

The response is `{job_id}` for a `voice_transfer` job. Generation returns `{id,engine,reference_mode,seed,metrics,engine_text,auto_stress,config_revision?}`. `config_revision` is an opaque comparison of recorded model settings, when available, not proof of identical weights, byte-identical synthesis or pronunciation. For reviewed clips, metrics can include `reference` and `sample` objects with `seconds`, `quiet_ms` (sum of internal gaps of at least 200 ms) and nullable `pitch` containing `median_hz`, `span_st` (P10 to P90 in semitones) and `coverage` (fraction of active frames with a pitch estimate). WeSpeaker cosine `similarity` and measurement errors are optional. Legacy metrics are null. Scores are advisory. Each reviewed generation makes one synthesis attempt; when the caller omits the seed, keep the actual returned seed to compare modes. Failed attempts do not select replacements.

For an optional text-only suggestion at the same endpoint add `assistant_revision` and `action`. Use `draft` with `with_transcript` and `reference_text` to translate, or `phrase` with `audio_only` and `text` to adjust punctuation. No synthesis runs. External requests require `confirm_send:true` covering the submitted text and the reviewed destination at `assistant_revision`. Returns a job whose result is `{draft}`. A changed destination invalidates a pending request. Cancel via `POST /jobs/{job_id}/cancel`; the studio stops waiting and does not resend. Cancellation cannot recall a payload already sent or guarantee a remote service stops processing it.

`GET /voices/transfer/sample?id=...` serves reference or sample audio with range support. `POST /voices/transfer/keep` takes `{id,name,variant?}` and returns `{voice}`. Only a generated ID is eligible. The source and its parent must still match. Audio, text and target language are published together under a fresh name. An optional variant label (1–32 characters) groups it under the base. Previews older than a day are pruned on the next preparation or generation. [MCP equivalents](VOICE-TRANSFER.md) additionally require explicit selection for saving.

# Project dictionary

`GET /projects/{pid}/dictionary` returns `{entries: [...]}`: the project's own pronunciation rules, in the order they apply, before the studio's global dictionary (`GET /dictionary`). A large dictionary is read in pages: `from` is the entry to start at, and the answer's `total`, `next` and `more` say where to continue. `PUT /projects/{pid}/dictionary` replaces them whole with `{entries: [...]}`. A project is read without its dictionary (it lives in `workspace/<pid>/dictionary.json`, not in `project.json`), so changing rules uses these routes, not `PUT /projects/{pid}`. A whole-project PUT that sends an empty `dictionary` keeps the stored rules. `PUT /projects/{pid}/dictionary` answers with the `X-Project-Rev` header the window's next save is based on.

# Project text

`POST /projects/{pid}/text` replaces the whole text of the project: the blocks of the old text go away (an empty `text` clears the project), while the name, settings, cast, characters and book metadata stay; the takes of the removed blocks stay on disk. The body is `{text, split?, narrator?}`; the answer is the project itself with its `X-Project-Rev` header, so the window's next save is based on that revision. `split` is `paragraphs` (the default, a long paragraph cut at sentences), `blank` (one block per paragraph between blank lines, however long), `lines` (one block per non-empty line, a `Name:` line being that speaker's part) or `markers` (a line starting with `#` opens a named chapter, a line of `---` an unnamed one). `narrator` names the speaker of the unlabelled prose and defaults to the studio's narrator, never to the first dialogue speaker. A missing `text` or an unknown `split` is a 400 `bad_project`.

# Block takes and fragments

`POST /projects/{pid}/blocks/{bid}/fragment` accepts `{from, to, text, expect_text?, expect_take?}` and returns `{job_id}`. The character range is counted in Unicode scalar values. `text` replaces those characters of the block's text and is voiced in the block's context, then spliced over the corresponding words of the active take by the recognition check's word timings. `expect_text` and `expect_take` name the state the range was measured on; a block changed meanwhile is refused. The job result names the new `take`, whether it became `active`, whether it was `adopted`, and whether it `passed` the check.

`POST /projects/{pid}/blocks/{bid}/ref` is multipart with `file`, optional `text`, `whole` and `keep`. The file is converted into the project's `refs/`. With `keep`, the recording itself is written as a take of the block, its recognised or given text becomes the block's text, and the take is checked before the request answers. If the block changed during the upload or the mandatory check cannot run, nothing is kept.

# Studio Hub news

`POST /v1/hub/telemetry` verifies persistence before enabling reports. A failed save returns HTTP 500 and disables reporting for this session. Revoking consent interrupts outstanding report requests.

`GET /v1/hub/state?lang=…` includes `externalNews` (boolean, default false).
`POST /v1/hub/external-news` accepts `{"enabled":true}` or `{"enabled":false}` and returns
`{"externalNews":…}` after saving the choice. Enabling starts a background refresh.
Disabling cancels pending feed requests, hides cached notices and source metadata,
and makes `POST /v1/hub/refresh` and `GET /v1/hub/media/{key}` return 403.
Statistics require separate consent. Both permissions start off on first migration.
Bundled release news and GitHub updates do not use this API.

# Problem reports through the hub

`POST /hub/report-problem` files a problem report through the Studio Hub so a person without a GitHub account can report one: the hub makes an issue in the program's repository and answers `{number, url}`. The route is served only while the studio hub is running; when it is not, the router has no such route and answers 404. The body is `{kind: "bug" | "idea" | "question", what, steps?, expected?, models?, log?}`; `what` needs at least 10 characters, `log` is the tail of the engine log and is scrubbed of paths, addresses and ids before it leaves. The report works with telemetry off; the install id goes along only while telemetry is on. Refusals come back as HTTP errors with a code and reason: `400 report_refused`, `429 report_rate_limited` (with `retry_after_s`), `503 hub_not_configured | hub_busy`, `502 hub_unreachable`.

# Text spelling

`POST /text/spell-numerals` takes `{locale, blocks: [{text, lang, engine}]}` and returns `{blocks: (string | null)[]}` in request order. Pass each block's effective language or project language as `lang` and the user's locale as `locale` for automatic language and regional conventions. `null` indicates an unsupported language. The operation expands numerals, calendar dates and degrees for the editor; it does not write the project or run synthesis.

## Acting editor (opt-in, local, v1)

The tools are off by default. `GET /settings/acting` returns
`{enabled, partial, active, lineActive, restartRequired, canWrite}` (booleans).
`enabled` means both experimental gates are configured for the next start;
`partial` means legacy launch settings configure only the basic editor.
`active` and `lineActive` report the running editor and line tools, separately.
`canWrite` describes whether the service supports desktop writes, not whether
the requesting client is authorized. The desktop main window reads and writes
only its own origin. `PUT /settings/acting` accepts exactly `{enabled: boolean}`
and returns the same status; it is restricted to the owning desktop window,
not agents or MCP. A saved choice takes effect only after restart and overrides
the legacy launch flags. Without a saved choice, `SPEECH_STUDIO_ACTING=1` enables
the basic editor. When disabled, reserved editor paths return 404, not the
desktop HTML fallback.
This is a trial UI, not a quality certification. Saved performance metadata and checked-take guards remain
in force when disabled. An incompatible client must refresh or open a separate compatible copy, never strip metadata.

`POST /projects` also accepts the embedded spoken-only corpora `ru_acting` (24 blocks), `zh_acting` (32 practice blocks),
`zh_acting_holdout` (the separate four-line acceptance split of the same Mandarin fixture),
and `ru_prosody` (five Russian listening prompts, one per block).
The prosody prompts are fixed literal text, with server-owned case IDs remaining outside project output.
Registered corpora ignore caller `text` and `files`. The corpus supplies the default project language
and the GUI uses it; an explicit API `lang` keeps its existing override behavior and does not change the embedded text.
The sets enable the ordinary word check; they do not change the app's recognizer. An explicitly
selected GigaAM v4 is not replaced for `zh`: choose an installed compatible recognizer in Settings.
In `/projects/{pid}/quality`, manual approval can count as passed and a sound or voice-similarity
defect can count as failed without checked words. Inspect each take's recognition fields (`text_checked`,
`heard`, `wer`) separately from `issues`, `notes` and manual review. A green summary is not a finding
about tones, stress, accent, intended pauses, or delivery.
The optional fixtures do not auto-select a library voice. The unchanged `ru_hard` can use the
legacy `default_voice` for engines that require a voice and have no presets. A language match
and a reference transcript if needed are ranking preferences, not prerequisites for selection;
set `voice` explicitly when a particular voice is needed. Unknown nonempty IDs return 400.

The desktop's opt-in **Compare recognized text** section reads only saved substitution
examples from actively selected, current takes that passed. It uses the already loaded
acknowledged project snapshot and status, hides examples during a refresh, and does not
independently reverify the audio bytes. A known connection gap withholds earlier observations
until an existing project read begun after the gap returns. No new response field, request,
API, MCP tool, or additional recognition is involved. It does not modify the standard quality
result or any review state.

Let P be `/projects/{pid}/performance`. Enabled editor responses are no-store. The existing origin guard applies.
Only the local editor opens a lease with GET P, the window UUID header `x-speech-window` and a fresh
`x-acting-editor` UUID. The response contains revision, styles, block scopes and a process-local nonce.
Pass it back as `x-acting-nonce`. Never put it in URLs, reports or logs. Window IDs correlate requests;
they are not credentials. Local native clients with OS access are not sandboxed by this protocol.
MCP may read GET P/status (saved counts, assignment modes and take QC). Builds
that advertise acting proposals also expose [separately scoped MCP tools](mcp-skill.md#acting-editor-boundary);
they submit selections for a person to review, not browser headers, and cannot acquire
a recording, retention, render or approval lease.

Each editor action is POST relative to P unless stated otherwise. Include `request_id` (new UUID) and
`expected_revision` (exact project revision) in JSON. Reuse the same ID and payload only to retry the
same action. In-flight, differently scoped or mismatched retries conflict; completed actions replay their
original receipt within the lease. Keys are scoped by project and operation. Per-process limits: 32 leases,
512 receipts per lease, 8,192 project-operation reservations (24-hour retention before pressure eviction).
Unknown fields or mixed operations are rejected. After restart or expiration, reload the project before
deciding on any new action. Pulse, listen and post-choice evidence are
live reads, not replayed. The idle lease expires after ten minutes. An authenticated GET P with
`x-acting-nonce` reads the existing editor without creating or extending its lease. A missing
lease returns `409 acting_lease_expired` (distinct from a revision conflict). The editor clears
temporary authority and offers a person-only new session. Unsaved private samples and previews
do not carry forward; saved changes and published listening candidates are kept. POST /close
drops that editor's temporary data even after a revision change. No automatic approval,
retry, keepalive or model download.

* /record/start accepts intent (style purpose, sampleLang, storage and explicit consent) plus optional device;
  /record/pulse and /record/stop use session. /record/cancel takes token. The microphone requires a person.
* /upload multipart: first meta (UTF-8 JSON with intent and both request fields), then file (WAV, up to 32 MiB,
  120 s). /stage takes intent, block and take, never a client file path. /listen accepts asset and returns WAV.
* /samples takes asset, trim in native samples [from,to) and consent:true. The result is a draft sample_id.
  /samples/{sample_id}/analyze returns job_id. Follow the standard job events; the terminal result contains
  a measured style. Project retention publishes the raw recording only via a checked explicit block assignment.
  Session and parameter-only analysis never put raw audio into project JSON. DELETE /samples/{id} requires
  confirmed:true and the same request fields. Deleted audio is not restored by assignment undo.
* /plan accepts block and edit (StyleEdit), or chapter and scenes (ScenePlan array). A manual plan has manual:true,
  scope, opaque id and losses, no authority to render. Trial render eligibility is returned separately.
  An exact duplicate of a successful ordinary /plan with `canAudition:true` returns
  `409 acting_plan_refresh_required`, even if the project has not changed. Do not retry
  that ID or start a render automatically. Preview again with a new request ID and the
  current revision. This response does not change a ticket, project or job. Previews without
  audition permission and completed /apply receipts retain their existing replay behavior.
  Review affected and blocked IDs. /apply takes plan_id, selected_ids and accepted_losses (including empty lists).
  For scenes, selected_ids are scene IDs. To undo that assignment, send undo_id instead, with the current
  revision and a new request ID. No whole-project rollback or implicit audio deletion.
  For a block's new written Drama 3 intent, an optional local editor
  `instruction_language: "ru"` confirms the language of that exact cue.
  The server checks the effective Russian speech language and cue; absent or
  invalid new confirmation yields a manual, non-auditionable preview. Inherited
  mode can use a written cue without a recording or measured style. The proof
  is scoped to this plan and editor lease, not a saved consent, and may not be
  supplied by MCP, candidate bodies or scene plans.
* For a single local Qwen Base audition with a whole, permitted WAV library clone,
  set an explicit reference mode through the same editor lease. POST
  /reference/review with block and reference_mode (in_context or x_vector_only)
  returns proof, audioRevision, voice, language, and transcript only when needed.
  POST /reference/audio with the same block, mode and proof returns bounded WAV
  after rechecking the bytes and card. Listen to the complete clip and explicitly
  confirm it. In context mode also verify the exact displayed transcript.
  Add reference_mode and reference_review (proof, audioRevision, consent:true,
  and transcriptDigest only for in_context) to the block /plan request. The
  transcript digest is lowercase SHA-256 of the displayed UTF-8 after trimming.
  Automatic mode omits both fields. A changed reference, metadata or permission
  requires a fresh review rather than fallback. The choice is not saved and cannot
  be supplied by MCP, a batch or a scene plan. Do not log or persist the proof.
* /suggest accepts chapter and block. This explicit, local-only request returns job_id for an analysis job.
  The terminal result contains cue (possibly null). An unavailable local component reports missing_model,
  not a remote fallback. Reviewing a cue never writes a scene, assignment or take.
* /candidate takes block, plan_id and accepted_losses. Follow job_id to candidate_take. A first candidate
  is not approved: POST /accept with block, plan_id, candidate_take, selection:use_first and confirmed:true,
  never a fake reference. Otherwise use the existing block director comparison in neighbors mode, then
  POST /accept with selection:approve, confirmed:true, mode, fresh comparison and fingerprint plus
  approved_take (current comparison reference). Neither a prior comparison nor a generic PUT authorizes this.
  Changed revisions, recipes, sources and previews require a fresh plan. Remain in listen-only mode when unsure.
* For a neutral/style trial supply both `"variant":"pair"` and `"budget":2` on the block /plan and again
  on /candidate. Omit both for a single style trial. Each prepared plan can be submitted once; use the same
  request ID for transport retries. Reservations across previews in a lease cost at most three calls per
  block and revision, including failed attempts. Check style_pair_mode and renders in the job result.
  A reused neutral_take is the same take, not two independent observations. A distinct neutral_take
  is listen-only. A rank_only pair is not evidence for a matched comparison.
* /evidence is a read-only post-choice operation. Send the same proof fields as the neighbors /accept
  request, including selection:approve and confirmed:true, **to /evidence**, not /accept. The response
  describes retained audio only after rechecking the live pair against its fingerprint. It does not
  authorize adoption. Only a separate explicit /accept can change project state.

Before a candidate enters the queue, the editor checks the selected local ASR engine, VAD and TTS
weights/runtime. Missing components return HTTP 503 with `acting_asr_unavailable`,
`acting_vad_unavailable` or `missing_model`; the editor does not run the legacy installer. The user
must install missing components separately. A later engine, QC, alignment or storage failure is a job
error with a stage code, never a transcript or local path. A failed audition does not authorize a take.

### Optional Jev assisted audition advisory

Where the build offers it, an explicit local editor action can start Jev on an
existing saved candidate and current neighbors comparison. This is an
asynchronous read-only use of `POST P/evidence`, not a new render, a changed
comparison, an accept operation or a new MCP tool. Send the current scoped
request envelope and exact `block`, `plan_id`, `candidate_take`, reference
`approved_take`, `mode:"neighbors"`, `fingerprint`, `comparison` and
`restored_proof` if applicable. Set `view:"assisted"` and
`advisory:"jev"` (manual) or `"jev_auto"` (explicit technical shortlist).
Omit `selection` and `confirmed`; never call it from the blind view. A
private session audition cannot supply this saved comparison proof.

The result is a `job_id`. Terminal `advisory` reports `engine:"audio_jev"`,
`question_version:1`, `mode`, and status `evaluated`, `partial`,
`unavailable` or `not_applicable`. Pronunciation and join decisions are
limited to their returned windows; the server determines the coordinates.
A keep-window pronunciation check covers at most the first 24 seconds,
not all of the take. The technical shortlist abstains without existing strict
ASR text QC, does not use accent and does not grant adoption. A
`needs_review` reason can flag a clarity concern despite ASR success. Missing
or unclear decisions do not approve a take. Local installation is separate;
no downloads, model fallback or saved annotation result originate here.

### Chapter audition batch

GET P advertises `batchEnabled:true` for a compatible enabled editor. The batch
execution routes are editor-only. A separate MCP proposal or dry run can identify
the selection but cannot start or resume a batch. They use the same lease headers and
common request fields.

| POST relative to P | Fields and result |
|---|---|
| /batch/preview | `chapter`, `selected_ids` (1–32 stable block IDs), optional `resume` (visible block ID). Read-only project preview returns `batch_plan_id`, `revision`, and per-block `rows` with `staleHistory` and a `blocked`, `current` or `ready` outcome. A ready row carries exact ordered losses and its render cost. |
| /batch/start | `batch_plan_id`, `accepted` rows `{block,losses}` from that exact preview, at its revision. The user explicitly grants a nonempty subset of ready rows. Returns `batch_id`. Use the same request ID and payload for a transport retry. |
| /batch/status, /batch/cancel | `batch_id`; returns `running`, `cancel_requested`, and a nullable terminal `outcome`. Keep the same editor lease, issue a fresh request ID for each poll, and keep the preview revision across the job's own revision changes. Neither call allocates a replay slot or renews the editor lease. The original owner/nonce, batch ID and start revision remain required after the editor expires. |

The terminal outcome contains the stop reason, revision, published take receipts,
already current block IDs, and `nextBlock` (possibly null). The explicit batch grant
has an absolute two-hour deadline (including queue time), independent of the ten-minute
private editor lease. A maximum of 64 scoped receipts is retained, through 30 minutes
after that deadline; a new batch in the same editor replaces its prior receipt.
Polling never preserves the microphone, private samples or other editor permissions.
Cancellation and explicit project/window close stop future candidates without deleting
published audio. Idle expiry alone does not cancel the batch. Results are listen-only.
A next block is only a resume point: preview it against the new revision and
obtain a fresh grant. No batch route changes active takes or approves them.

### Experimental line review (separately opt-in)

An enabled desktop setting enables line review as well. For the older startup
path with no saved choice, set both `SPEECH_STUDIO_ACTING=1` and
`SPEECH_STUDIO_ACTING_LINE=1`. GET P adds `lineEnabled:true` when that part is
available. Every command below uses POST relative to P,
the existing local editor lease, UUID request ID and expected revision. A line is a demonstration
of timing, not a new character voice or a voice conversion input. A listening-quality pass is
not implied; these trials do not enable automatic adoption.

1. /line/reading takes block and an explicitly selected profile (ru@1 or zh@1). Returns
   {reading:{reading,original,selected,prepared,languages},voiceFingerprint}. The inner reading
   is the selected TextRevision. Text offsets below are Unicode scalar offsets into **selected**,
   not bytes, UTF-16 code units or indices into the normalized engine prompt.
2. Capture exactly as above but set intent.purpose to line, intent.reading to that TextRevision,
   intent.sampleLang to the declared speech language and storage to session or project. Include
   target_block on /upload (meta), /stage, /record/start, /record/stop and /samples. The source
   take in /stage is independent of the target. A confirmed draft is not a retention grant.
3. /line/analyze takes block, profile and sample_id. For an already retained block source use
   /line/reopen with the same fields. The analyze job returns only {review} (private review ID),
   never the recorded words or audio. /line/result takes block and review; the response includes
   id, reading, projectId, blockId, revision, audio, transcript, timings and issues. Word timings
   and /line/listen {block,review,from,to} use absolute sample frames in the original recording
   (half-open); the latter returns WAV. Never interpolate a position inside a shared word.
4. /line/recheck takes block, review, transcript, timings [{id,from,to}] and anchors
   [{kind,selection,audioFrame}], where kind is pause or focus and selection is a Focus.
   A successful recheck returns an updated review with a fresh ID. Client timing rows are not
   ASR proof. Offer a transcript edit only for canEditTranscript:true on this private review.
   Before retention only, a text change requires anchors:[] and identical timing
   rows. Russian letter case, repeated spaces and a final full stop can be reviewed only if
   both texts exactly align with every recognized unit without changing stress or tone.
   Clear previous confirmations and review the replacement ID. Other edits require a new
   recording or independent realignment (transcription_requires_recheck), not a checkbox.
   Reopening never changes the stored transcript and always checks fresh ASR evidence.
   Recheck retries hold only an opaque receipt, not transcript or timing payloads. The
   same request returns the current checked view, or 409 once the review is superseded.
5. /line/retain takes block, review, language:true, pronunciation:true and confirmed:true.
   This is a separate project edit, only for a project-consented source. The returned revision
   invalidates the old review. Reopen the retained source and check it again before preview.
   Session-only material remains private and never enters retained candidate history.
   An import does not transfer approval.
6. /line/plan takes block, review, language:true and pronunciation:true for a retained source
   with a newly checked transcript, an unchanged reading and manually reviewed anchors.
   Returns {plan,limitations,canAudition}. Only after review, send /candidate with block, plan_id,
   accepted_losses, variant:line and budget:1. The same K7 comparison and separate /accept rules
   apply. Missing models, unsupported profiles or ambiguous anchors cannot trigger another route.

### Measuring delivery and suggesting pauses (local editor only)

When /line/reading returns `styleMeasureEnabled:true`, the operator can review
two distinct Session recordings of the same selected words, spoken by the same
person: a neutral reading and the preferred delivery. POST /line/style-measure
with `block`, `review`, `language:true`, `pronunciation:true`,
`same_speaker:true`, and `role:"neutral"` for the first review. It responds with
`status:"neutral_ready"`. Make and verify the second recording under the same editor
scope and project revision before using `role:"demonstrated"`. The reply
`{status:"measured",style,analysis}` is a draft for explicit preview and apply.
It represents relative pace and pause classes, not recorded audio, absolute
timestamps or the actor's pitch. It does not replace the assigned voice or approve a take.

POST /line/rhythm-proposals with `block` and `style_rev` to request pause suggestions
for a target line in the current editor. The server uses verified timing of a current
neutral target take when available and returns either `{status:"ready",suggestions}`
or `{status:"unavailable",suggestions:[],reason}`. A suggestion never modifies
audio or project state. Preview the changes separately; the editor can add selected
suggestions to the draft before any explicit apply. Do not reuse suggestions from
another project revision, style choice, or target block.

For Russian Supertonic presets only, a row can also carry an opaque editor-local
`trial` token. A person may select **one** such row to audition a longer pause.
Only a profile measured in this local editor on different words can authorize
the trial. Reopening or importing a profile alone does not restore that authority.
Keep the ordinary block edit free of pause markers and pass the one-use
`rhythm_trial: {format: "target-quiet-v1", token: "<row token>"}` on `/plan`.
This authorizes trying a new take, not changing the current take or saving
the edit with `/apply`. Neither a duration supplied by a caller nor an ordinary
pause marker is evidence. Pair auditions, translations, Mandarin, cloned
voices and shortening are not supported by this control.

With voice-similarity QC enabled the preset has no suitable reference: eligible
suggestions remain readable but have no token, and the response reports
`trialReason: "acting_similarity_reference_required"`. No settings are changed.
A long quiet can trigger ordinary pause QC and may require two distinct installed
recognizers to confirm the same text; a stubbed-PCM fixture is not a live proof
of that condition. No acoustic or recognition threshold is relaxed.

The baseline is the target character’s current neutral take at that word
boundary, not a timestamp, pitch or voice from the demonstration. A successful
candidate returns `style_quiet_result` with neutral target, requested, new dry
and final measured durations plus the number of inserted samples. The
post-choice evidence for this exact locally witnessed take includes
`measuredQuiet`; neither choosing the take nor reopening it writes an ordinary
block pause. Chapter audio, subtitle placement and per-clip exports keep that
verified quiet instead of shortening it with the default cleanup. Only
the checked new take records `status: "applied"`. Ambiguous timing, breath,
an unverified word, a failed ordinary quality check or a changed baseline
stops the audition without publishing it. Compare and choose the take manually.
No microphone, audition or acceptance authority is granted to MCP.

These are editor routes. Agents can propose opening an editor but cannot use it as
a route to private recordings, substitute human attestations or apply/generate on a
person's behalf. The agent does not receive the underlying recordings or timing data.

### Private session line audition (when advertised)

GET P advertises `linePrivateAuditionEnabled:true` only for an implementation with
this editor path enabled. It is not available through MCP. The three calls below are
POSTs under the existing scope, nonce, exact revision and request ID:

| Operation | Additional fields and result |
|---|---|
| /line/audition/plan | `block`, `review`, `language:true`, `pronunciation:true`. A consented, unretained Session source with current server-checked timing is required. Returns a safe plan summary, losses, `canAudition:true` and `listenOnly:true`, not a retained proof. |
| /line/audition/start | `block`, `plan_id`, exact `accepted_losses`, `variant:"line"`, `budget:1`. Returns `job_id`; the terminal job result is `{audition_id,listen_only:true}`. This is an opaque owner-scoped locator, never a take number or an approval token. |
| /line/audition/listen | `block`, `audition_id`. Returns bounded nonempty `audio/flac` with `Cache-Control: no-store` for the same live scope. Do not put the nonce or locator in URLs, logs or reports. |

Do not use `/candidate`, `/accept`, `/evidence`, generic take-file reads or a legacy
Director operation with this result. There is no save-generated-only promotion in
this path. A replaced review, changed source or project revision, expired lease, close
or restart removes authority. A stale or cancelled plan does not resume rendering
on a different lease. Backend output is limited to 8 MiB/90 seconds; the private
player should revoke its temporary object URL. Starting and playback never write a
sample, take or transcript into the project; retained candidate workflows above are
separate. The result uses the assigned voice, never the demonstrator as a clone input.

### Private block reading and language review

When a block advertises readingEnabled, the local editor may read /reading/view
with block in its normal nonce/revision scope. The response distinguishes
sourceText from selectedText and reports language, profile, segments and
annotationOnly. No synthetic voices or original texts are changed.

POST /reading/preview takes block, text, profile (ru@1 or zh@1),
translation_confirmed, optional annotation_only and segments. Each segment
takes from, to, expected and profile, against the selected text using
Unicode scalar offsets. The server verifies exact substrings, safe
boundaries, non-overlap and the chosen profile. A draft can request
annotation-only storage; when the route cannot execute the map, it does not
prepare or submit a render. The response carries plan_id. Save with
/reading/apply (block, plan_id, confirmed:true); use /reading/undo (block,
undo_id, confirmed:true) in the same session at the current revision.
Both are independent of take selection or approval. No generic project PUT,
agent credential or MCP proposal can author or confirm the reading.

### Reopen a local acting candidate (U08)
With acting enabled, a history row may advertise canReattest:true (advisory). Explicitly
POST /reattest with {block,plan_id,candidate_take,expected_revision,request_id} under the
current local editor lease. This is a read-only verification of a style candidate and its
server-local witness, not of an import, a line sample, a neutral arm or an unpaired first use.
On success {plan_id,take,restored:true} changes only the in-memory ticket. The editor row
advertises reattested:true and cannot render this ticket. POST /reattest/compare separately
with the same shape and a new UUID. Its job rechecks the saved snapshot, computes the normal
neighbors comparison and issues restored_proof only on verified current inputs. After explicit
listening choice, send this token alongside the exact comparison fields to /evidence and/or
/accept. Ordinary comparison receipts, other leases and superseded comparisons do not qualify.

### Private compound-gap audition

For a current same-wording Director line comparison, the authenticated editor's
read-only `POST /projects/{pid}/performance/prosody/check` can report
`compound.seams[].preview = {key, fromMs, toMs}` for a single eligible seam.
The millisecond coordinates are the cut endpoints in the original untrimmed
take, not positions in a stitched A/B montage. Samples before the cut keep
that clock in the temporary copy; later samples move earlier. The surrounding
punctuation pause is not a seam candidate. A missing descriptor means a preview
is unavailable, including protected, clipped or ambiguous takes, stereo, or source
precision beyond exact mono f32 WAV / <=24-bit integer WAV or FLAC. Native-band
peak and short-window energy must both stay safely below their audition-deletion
limits across the cut and its guard windows; the native splice jump is capped.
Activity hidden by resampling vetoes the copy. These are conservative abstention
checks, not pause/stress grading, loudness gain, or automatic editing. Outside the
exclusive cut, the preview preserves the native decoded f32 mono frames (not the
original container encoding); the source file stays unchanged.

The editor can explicitly request `POST /projects/{pid}/performance/prosody/preview`
with the same live editor headers, `request_id`, `expected_revision`,
`block`, `take` and `comparison`, plus the seam's `seam_after` and
`preview_key` and explicit `side` (`original` or `shortened`). It must not send
coordinates or file references. Each side is encoded from the same authenticated
native PCM: the original keeps all frames and the shorter one removes only the
checked range. Both requests use the same preview key. The comparison, source
and exact local timing proof are rechecked for each response. No recognizer,
remote model, or new job is run. The service returns a bounded native-rate mono
WAV (`audio/wav`, `Cache-Control: no-store`, maximum 8 MiB) only to that editor.
A changed source or stale scope gives a conflict, not a fallback to an ordinary
take URL; unsupported evidence gives an unavailable response. The existing `prosody/cancel` targets the request
ID in the same scope. No preview is persisted or presented as a take, an
adoption receipt, an export, or an MCP/legacy audio asset.
