# Speech Studio tool guide: where to start

English · [Русский](INDEX-ru.md) · [Español](INDEX-es.md) · [Français](INDEX-fr.md) · [Português](INDEX-pt.md) · [简体中文](INDEX-zh.md)

Choose the task, then follow the steps in the editor or the agent route below it. These are quick instructions, not translations of every MCP parameter. The installed server’s `tools/list` gives the exact schemas; copy tool names, not their translations. For the longer MCP instructions call `studio_guide` with the topic in the heading (for example `{"topic":"higgs-lora"}`). The language of each detailed guide is marked explicitly.

[All Speech Studio features and Quick timbre transfer](../../README.md)

[How to compare voice-transfer takes](../VOICE-TRANSFER.md)

## Make and try a custom Higgs voice model · `higgs-lora`

In **Settings → Models → Voice · TTS**, install a Higgs base, select the local LoRA and give the merged model a new name. Merging does not switch models. Wait for success, choose the result and test a fresh sentence. The selection affects all local Higgs jobs; restore the previous model after a temporary comparison.

**MCP:** `higgs_lora_merge` starts the CPU job. Wait with `studio_wait`, verify success in `job_get`, then, if the change was requested, use `settings_get` / `settings_set` to select the output **directory**, not the GGUF file.

[Detailed guide (English)](../CUSTOM-VOICE-LORA.md)

## Add expression, pauses or pace · `tags`

In a speech block, open **How to speak** and select the words you want to direct. Check the tags for the selected engine and voice: a direction another engine supports might be ignored or spoken aloud. Audition a new take and keep the old one for comparison.

**MCP:** Read `engine_tags` for the actual engine before proposing a tag. A direction about delivery is not a replacement for the spoken text.

[Detailed guide (English)](../mcp-skill.md#speech-voicing)

## Write and voice a podcast · `podcast`

In Speech, choose a podcast, set its topic, language and speakers, or paste a dialogue with one `Name: text` line per turn. Review the script and assign a library voice to each speaker before voicing.

**MCP:** `podcast_write` uses the director to create a project. Inspect its lines and cast before starting synthesis; don't place stage directions in the spoken line.

[Detailed guide (English)](../mcp-skill.md#speech-voicing)

## Turn selected book chapters into an audiobook · `audiobook`

Import the book in Speech. Preview the chapters, omit unwanted front matter, then check the narrator, character lines and voices. Listen at the joins before exporting. Choose M4B to preserve chapters.

**MCP:** `book_preview` lists the chapters; `project_create_from_book` imports the chosen ones. `project_cast_characters` splits a chapter into roles; verify it kept the original wording. Use `project_export` after voicing.

[Detailed guide (English)](../USER-GUIDE.md#an-audiobook-from-a-text-file)

## Compare saved project takes with Jev · `jev-clone-selection`

In a speech project's Director review, compare alternate takes of the same block and the same wording. Listen for clarity or accent. This is not the voice library’s Quick transfer comparison. Jev listens to at most the first 24 seconds; incomplete evidence calls for listening, not a winner.

**MCP:** Use the prompt `select_cloned_take_with_jev` or assess each take with `block_director_pronunciation`. The prompt recommends by default. Do not activate a take unless the author explicitly delegated that choice and the comparison passes.

[Detailed guide (English)](../mcp-skill.md#let-jev-select-a-cloned-take)

## Audition one stress or Mandarin reading · `stress-audition`

Start with a saved block and take. For Russian, open **Block properties → How it will be read → Stress audition**; select the exact word and vowel. For Mandarin on a supported Windows Drama 3 build, use **How to pronounce**, select one Han character and enter one syllable plus tone 1–5 (e.g. `hang2` in 银行). Inspect the input and listen to the separate trial. Only the author adopts it; the script is unchanged.

**MCP:** Read `block_stress_words`, then `block_stress_agent_preview`. After the author grants the matching request in the editor, use `block_stress_agent_render` and `block_stress_agent_status`. Recognition does not verify stress or tones.

[Detailed guide (English)](../STRESS-AUDITION.md)

## Annotate one Russian word with IPA · `ipa-annotations`

In **How to speak**, select the whole occurrence, not a similar word elsewhere. On a supported profile, enter IPA or ask for a transcription suggestion. Review the draft, save the note, and start a separate eligible audition to hear it. Ordinary synthesis does not read saved notes; changed text can require re-anchoring.

**MCP:** `block_ipa_suggest_request` requests help for the exact selection. After the editor grants it, `block_ipa_suggest_generate` and `block_ipa_suggest_status` return suggestions. They neither save notes nor synthesize.

[Detailed guide (English)](../IPA-ANNOTATIONS.md)

## Find the cause of a Russian pronunciation error · `russian-voiceover`

Compare the spelling, **How it will be read**, then the actual recording. If preparation is wrong, correct the relevant dictionary rule or mark. If the prepared form is right but the recording wrong, try only that occurrence. For «Хло́пок рос на поле», `ˈxlopək` helped on a Drama 3 trial; this is not a global replacement.

**MCP:** `text_prepare` previews the current preparation; `project_quality` reports checks, not a stress verdict. A recognized acronym or a green result does not prove the desired pronunciation. Listen before choosing.

[Detailed guide (Russian)](../RUSSIAN-VOICEOVER-FAQ.md)
