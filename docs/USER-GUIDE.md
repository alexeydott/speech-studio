# Speech Studio — user guide

Two things people ask about most: how to voice a whole book, and how to connect an agent over MCP.
Both are in this file; the rest of the app follows the same three steps — put text in, give a block
a voice, export the result.

## Install or upgrade the Windows fork

To compare a library voice in another language, review the reference excerpt, listen to the candidates, and save only the one you choose. See [Cross-language voice comparisons](VOICE-TRANSFER.md). For Mandarin, [Test an engine on hard phrases](#test-an-engine-on-hard-phrases) separates practice from acceptance. To try a reading on a single character, see [Mandarin pinyin in How to pronounce](STRESS-AUDITION.md#mandarin-pinyin-in-how-to-pronounce). The experimental trial supports the pinned Windows Drama 3 engine from this fork ([engine-0.3.2-dot.1](https://github.com/alexeydott/drama-rs/releases/tag/engine-0.3.2-dot.1)). Install or update Drama 3 under **Settings → Models → Voice · TTS**. Not every Drama 3 build is supported. Recognition does not verify tones; judge them by listening.

Download [v0.6.1-preview.12](https://github.com/alexeydott/speech-studio/releases/tag/v0.6.1-preview.12). For a single-file installation, run the standalone `speech-studio.exe` in a writable folder with Microsoft Edge WebView2 Runtime installed. The interface and Windows runtime DLLs are embedded; choose the models and engines to download on first run. If the standalone EXE reports that local runtime DLLs differ, it leaves them in place. Use a fresh folder for the EXE, or update your existing installation with its matching package. The NSIS installer with its Tauri updater signature and the complete portable ZIP are still available. Back up your data and close the app before upgrading. For an existing NSIS
installation, use the same install location. To refresh a ZIP-based portable copy, keep a backup and
extract the complete ZIP, not just the EXE. On Windows, locate your data in the app folder
(or in `%LOCALAPPDATA%\Speech Studio` for a non-writable installation). The fork uses its own [Windows update feed](https://raw.githubusercontent.com/alexeydott/speech-studio/windows-updates/latest.json).

In a speech project, select blocks and choose **Spell out numbers** to expand numbers, dates
and degrees using the block or project language. Undo restores the original text. When the
dictionary reports a conflict, choose whether to keep your draft or load the saved rules.
Russian stress (RUAccent) and voice similarity (WeSpeaker) can be enabled together.

### Update the optional Drama 3 engine

On Windows, open **Settings → Models → Voice · TTS** and choose **Update engine** next to Drama 3 when it is offered. Speech Studio checks the files and downloads only missing or changed files. Verified model files, projects and voices stay in place. If the engine is in use, restart the app and update before starting synthesis.

The engine update is separate from the Windows app update. If you have not installed Drama 3, you do not need to download it to use the other engines.

## Test an engine on hard phrases

On the Speech project home, open **More**, choose a **Phrase set**, then select
**Test the engine on hard phrases**. The default is **Hard phrases (Russian)**.
The two optional **Delivery practice** sets contain Russian or Mandarin Chinese
lines. Choose an engine and voice that support the set's language in **Text**
first. If you leave the voice unset, the default hard-phrases test may choose a
library voice for an engine that needs one and has no presets. It prefers the
project's language and, within that, a reference transcript if the engine
needs one. Neither is guaranteed. The optional sets do not auto-select a
library voice. Choose the voice explicitly for a repeatable test. The phrase
set supplies the test text and its language; changing the ordinary project
language in **Text** does not change what this test creates.

Generate audio in the test project and open its quality report. Read which
words the recognizer heard separately from audio warnings and manual approvals.
Even a green summary does not verify stress, tones, accent, or whether the
pauses and delivery suit the line. Listen to the clips for those qualities.

**Russian pronunciation in Drama 3 (experimental, Windows).** Under **Speech → More → Phrase set**, choose
**Russian pronunciation (Drama 3, experimental)**. **Plain text** is the control. The two phonetic modes
use the same test sentences and the same hand-written IPA: **correction off** leaves that notation alone,
while **correction on** adjusts one spelling of the Russian «ч» sound in the engine. Neither mode places
stress for you or converts the `+` signs in a book. Expand a sentence to compare its original wording, the
exact text the app will send, and (with the correction on) the **predicted**, not measured, internal text.

On Windows, create a **separate test project** for each mode. Use the same library voice with an
accurately transcribed Russian recording. The test projects start with the same fixed seed (**74017**);
if you change that number, use the same one in all compared projects. In the editor, open a test block's
properties and expand **How it will be read** to check the saved wording and the exact input for that
preview. If a dictionary rule changes a fixed phrase, the app reports the conflict rather than silently
skipping the rule. Refresh the panel if the project changed. It does not show the audio of a previous take.

For the two phonetic modes, install the optional Windows engine `engine-0.3.2-dot.1` through **Settings → Models → Drama 3**. The older
`engine-0.1.3-dot.1` runs the plain-text control only. A preview does not check the installed engine, start
synthesis, or alter existing takes. An unsupported mode produces an error; it is never retried as plain text.
For a side-by-side comparison, keep the experimental build, model files, voice recording, and settings the same
across all modes. The preview reflects changes made in the running app, not changes another program might make
to files before synthesis.
Tests have shown the stress mark reaching the model without moving the audible stress; results with vowel
changes do not establish a general rule. Listen to the whole sentence for the word itself («вечер» vs «ветер»),
the stressed syllable, and any extra sounds. A correct transcript does not confirm stress.

A portable project keeps the audio you include but not the local record that confirms how the test take
was made. In an audio export report, the source take's checksum identifies the original FLAC, not the
exported WAV. You can listen to old or imported audio, but without its local confirmation it is not a verified test take.

To fix how one character says a word in a book, use [Character pronunciation](#character-pronunciation)
instead of the fixed test set.

In the quality report, open **Compare recognized text** to find saved
substitutions in current takes that passed the ordinary word check. For example,
the recognizer might return 买 where the line says 卖 even though the take passes.
Select the block and listen: the recognizer may be wrong. The view shows only
a limited number of examples from the last saved result loaded in the editor.
It waits for a fresh project view after a refresh or a lost connection. If the
comparison stays unavailable, reopen the project. It does not recheck the audio
file, run recognition again, change the quality result, or edit or approve audio.

Choose **Pauses and sentence stress (Russian)** (**Паузы и фразовые ударения**)
for a short listening check. In «Да какая разница, в общем-то, что я надену?»,
listen for natural phrasing around the aside but no break inside
«общем-то». Listen for the same continuity in «всё-таки» and «кто-нибудь».
Compare «Это я оставила письмо, а не ты» with «Я оставила письмо, а не ключи»:
does the emphasis move from the speaker to what was left? These are listening
prompts, not automatic scores or instructions to insert pauses.

In the Mandarin set, listen for the different tones in 买 (*mǎi*, buy) and 卖
(*mài*, sell). For context-dependent pronunciation, also compare 行 as *háng*
in 银行 and *xíng* in 行走; both are second-tone readings. A matching transcript
can still hide a wrong tone or unnatural phrasing.

Blocks 19–32 are for a native Mandarin listener. Play them in ordinary
speech, without whisper or phonetic prompts. Note what you hear before revealing the target:

| Blocks | Listen for |
|---|---|
| 19–20 | The same ticket order changes only the quantity: 十四 (*shí sì*, 14) or 四十 (*sì shí*, 40). Write down the number, not just “clear”. |
| 21 | In 花儿 (*huār*) the **-r** belongs to the preceding syllable, not a separate *ér*. Score this requested erhua separately from whether a regional reading sounds natural. |
| 22 | In 桌子 (*zhuōzi*) the neutral second syllable is present and light. It has no single required pitch. |
| 23–24 | Compare 买米 and 想买米 in connected, voiced speech. The first of two adjacent third tones within one group rises. A three-tone run depends on phrasing; do not demand three dictionary contours or a fixed pitch curve. |
| 25–28 | In 一杯 and 一次 the dictionary tone of 一 is *yī*; ordinary connected speech often gives *yì bēi* and *yí cì*. Listen to 不会 and 不喝 separately (dictionary *bù*, commonly *bú huì* but *bù hē*). Write what you actually heard; emphasis or a phrase boundary can change it. These are not text-replacement rules. |
| 29–32 | The intended surname 单 is *Shàn* here, versus *dān* in 单人票. Compare 乐 in 音乐 (*yuè*) and 快乐 (*lè*). The author or name bearer, not a generic polyphone rule, settles an unfamiliar name. |

**Acceptance:** before auditioning a new text, record the final engine build, weights,
voice/reference cut, seed, temperature and other sampling settings. In the same
Mandarin set, select **Mandarin: acceptance only** and create a separate four-block
project. Apply the recorded settings before synthesizing; this is a new project,
not a copy of the tuning project. Keep these lines out of tuning; if you change
parameters or try alternative seeds after hearing them, report it as another
experiment, not independent acceptance. This bundled split is held out by
workflow, not a secret or a statistically representative validation corpus.

Keep **content**, **tone/pronunciation**, **naturalness**, and **speaker likeness**
separate. For a clone, compare with an independent, consented clip of the speaker.
If enabled, WeSpeaker's comparison with the synthesis reference is an additional
similarity reading; it does not measure Mandarin tones or certify identity.

To check words in Mandarin, choose an installed recognizer that supports it,
such as CrisperWhisper, in **Settings → Models → Speech · ASR**. GigaAM v4
cannot recognize Mandarin; the test does not fall back to another recognizer
when GigaAM v4 is selected. Changing that setting changes the app's selected
recognizer. Choosing the phrase set does not change it. The **Auto** option in
the voice library applies to reference recordings, not this project's checks.

## Custom Higgs voice from a LoRA

In **Settings → Models → Voice · TTS → Merge a Higgs voice LoRA**, choose an adapter file or folder and an installed Higgs Audio v3 base (Q8_0, Q6_K or Q4_K_M). Enter a new name and choose **Start merge**. Allow 6 GB of free disk space. You can cancel before the new folder is published. See [supported adapters and modes](CUSTOM-VOICE-LORA.md) for details.

After the merge and any active render finish, choose **Use this model**. For a model created separately with `voice-merge`, paste its absolute folder path into **A Higgs model of mine (LoRA merged)** and press **Apply**. Listen to a newly voiced sentence. Choose **Back to the download** to restore the installed model.

For agent control, open `studio://guide/higgs-lora` or call `studio_guide` with `{"topic":"higgs-lora"}`. The guide covers the offline command and `higgs_lora_merge` and the MCP calls to select, verify and restore a model.

## Cross-language voice transfer

Open **Help → Quick voice transfer**, or click **Transfer help** in the transfer dialog. The article works offline in the interface language and opens without closing the comparison or discarding drafts and takes.

Step-by-step instructions for the Voices window: [English](VOICE-TRANSFER.md) · [Русский](VOICE-TRANSFER-RU.md) · [Español](VOICE-TRANSFER-ES.md) · [Français](VOICE-TRANSFER-FR.md) · [Português](VOICE-TRANSFER-PT.md) · [中文](VOICE-TRANSFER-ZH.md).

For a Russian target, choose Qwen3-TTS with the stress adapter when installed. Pass `"engine":"qwen3-tts-ru"` to both `voice_transfer_reference` and `voice_transfer` and use `"lang":"ru"` for synthesis. The clip must fit 10 seconds including padding. Check `ruaccent` for automatic stress. Mark individual words with + before a vowel or a combining acute (U+0301) after it, e.g. `з+амок` and `замо́к`. Manual marks also work without RUAccent. Review `engine_text` and `auto_stress`, then listen. The stored transcript omits the stress marks.

In the voice library, open **Quick voice transfer** on a recording, a ready-made voice or one of its variants. Play the source clip. If it starts or ends mid-sentence, expand **Clip range**, enter start and end times in seconds from the original and prepare a new clip. The library recording stays intact. Check the transcript against exactly what you hear, including the last words. If a cut crosses a word or there are no word timings, you may need to type the transcript.

Choose the target language, engine and a short, natural sentence. **Assistant** is optional. Use a local model or configured text service to translate the source or suggest punctuation in the target text. The shared **Agent (MCP)** provider is unavailable in this window; manual text and the transfer tools through MCP still work. Before sending text to an external service, check the recipient and the text. No audio goes to the text assistant. Review suggestions before using them.

Compare **Audio with transcript** and **Audio only** where available. Keep the same sentence and seed to compare modes. Switch engines without losing the takes. Use **New seed** to test another reading. After revealing a blind comparison, check warnings about different seeds, engines or unverified settings before attributing an improvement to the chosen mode. A higher speaker score may come with a stronger accent. Check timbre, register, pace, stress, pauses and word endings by ear. Select a take, choose a fresh name and save a variant under the original base or an independent voice. Test another sentence in the book before using it for a chapter.

The [agent workflow](VOICE-TRANSFER.md) covers the same steps and includes examples for all five MCP tools.

## An audiobook from a text file

1. **Home → «Новый проект» / New project → «Из текста» / From text.** Paste the text into the field,
   give the project a name and pick how it is split:
   - «По абзацам» (by paragraphs) — a long paragraph is cut at sentences into blocks of about
     400 characters;
   - «Абзац — один блок» (one block per paragraph) — a paragraph between blank lines stays whole,
     which is what a book whose paragraphs are scenes wants;
   - «Каждая строка — клип» (each line is a clip) — one block per non-empty line;
   - «По маркерам глав» (by chapter marks) — a line starting with `#` opens a chapter named by the
     rest of the line, a line of `---` an unnamed one.

   To start from files instead, the **Files** tab takes one or several text files (each file becomes
   a chapter; several files also voice as separate projects), and the **Book** tab opens a book —
   EPUB, FB2, PDF, DOCX, HTML, Markdown or TXT — and shows its chapters before import: choose the
   chapters to voice, correct their titles and give the book one narrator voice.

   A text pasted here becomes one chapter unless «По маркерам глав» opens several; in the **Book**
   tab the chapters come from the book's own headings (a line such as `Глава 1`).
2. **Give the project a voice.** Choose the engine in «Настройки проекта» / Project settings. The
   narrator voice is set in **Cast → Voice of the project** (the Cast panel of the open project; a
   new project can also take a default voice when it is created), and **Project settings → Voices by
   language** sets a voice for one language of a multilingual book; a voice of your own is cloned in
   the voice library. With a cloning engine the reference transcript matters: transcribe it once
   («Распознать текст рефа») — the clone then reads the words of the book, not a guess at them.
3. **Listen to a block before voicing the book.** Open a block, press «Синтез» and check the engine,
   voice, pauses and rate. In the block properties, **How it will be read** shows the current text
   preparation and what marks the engine does not read. It does not play the result or verify a pause.
   See [Character pronunciation](#character-pronunciation) for dictionary rules and a one-word comparison.
4. **Voice the whole project** with «Озвучить» / Voice. Every block gets a take; a take that fails
   or is out of date is shown on the block. If one project becomes too heavy to edit, make several
   projects up front, one per part, and voice each on its own.
5. **Export.** «Экспорт» → format (wav/mp3/flac), quality, and «Частями» for a long voicing:
   a part per chapter or per 1–10 hours. The dialog shows every finished file — and «Сохранить все
   файлы в папку» saves them together, with subtitles when they were asked for.

### Listening and adjusting delivery

During synthesis the status bar shows how many blocks have current audio across the whole
project, even when you start midway through a chapter. Takes with quality warnings count.
Reloading the window reconnects to the running job. The activity log shows individual steps
within that job. Closing the application also stops the local server.

Turn on **Continuous** beside Play and start from a voiced row or the player. Active takes
that failed a quality check still play and keep their warnings. The player follows the project
order, respects pauses and skips hidden blocks and blocks without current audio.
It leaves gaps unvoiced. Turn it off to stop at the end of the current block.

Right-click a block's status or row outside its text field and choose **How to speak…**.
Use a direction for tone or timbre when the voice supports it. These are suggestions to the
engine. Select words to change their rate, or start at the beginning for the whole line.
Add pauses and expression tags, then choose **Apply**. Only that block changes. Render it
again to hear new text, tags or directions. A playback effect works on existing audio.
To smooth a transition in Drama 3, open the second block’s settings and enable **Use the previous block’s voice every time**. You can also match a candidate in the director and listen with both neighbors before accepting it. Acceptance enables the link. When generating both blocks together, Speech Studio finishes the quality check of the first block before voicing the second. To accept an independent take, turn off the link first. The previous visible block must be in the same chapter and use the same speaker, language and voice. With **Auto**, the director uses the script of the spoken text as a hint. For mixed scripts or languages that share a script, set the language explicitly on each block. Choose an up-to-date, untrimmed take without errors or its own match, between 0.5 seconds and the configured reference limit (at most 12 seconds).

After changing the narrator, voice the preceding block first. The next render uses the active recording and its transcript. If the source is unavailable, the studio keeps the existing takes and explains what to fix. Turn off the link to use the block’s own uploaded sample again. Choosing a specific comparison voice overrides the link for that audition only.

Approved blocks are locked. For an older Drama 3 take with an extra syllable before the line,
render the affected block again. Updating the app leaves saved audio intact.

### Seed for one block

Open the block's properties. **Seed** is on the same row as **Own block parameters**, immediately above **Temperature**. Until you edit the field it shows the project seed. Enable the same checkbox to enter a nonnegative integer up to 2,147,483,647; zero is valid. A blank or invalid edit leaves the current value unchanged. Click **Use project seed** to return to the current project value. Turning the checkbox off also clears the block override. The other sampling controls are independent of a seed edit.

The project still decides how to use the number. **Fixed** sends that number in the first ordinary request. **+1** and **−1** use it as the starting number and adjust it by take number (the first take uses the base; later takes wrap at the ends of the range). The separate next-take value comes from the saved project, not a browser estimate. **Random** uses neither the project number nor the block number; its seed is known only after a take is made. Some engines do not support numeric seeds, and **One voice for the whole project** uses the project's sampling. The field explains when it cannot affect a render.

A project made in an older version can keep a different seed inherited from old block or character settings. The field shows this as a previous setting. Opening the panel or enabling block-specific settings just to adjust temperature preserves that older seed. To stop using it, edit the seed, choose **Use project seed**, or turn the checkbox off. Saving does not synthesize anything or change older takes. A new take records its actual first seed; an earlier take still has its own recorded seed. A history repeat takes the earlier seed, not the next ordinary number. If that places it outside the current seed setting, it is added for comparison without replacing the active take. The older inherited settings may still use the normal timeline fitting retries. Use the take comparison to listen before picking a replacement.

### Character pronunciation

**Choose the character's voice first.** In the project's **Cast** panel, choose the voice, engine
and any settings the character needs. A block can override them. Without a block override, its
engine and synthesis settings come from the character, then the project. A voice set under
**Voices by language** for a block's other language takes priority over the character's voice;
an explicit block voice takes priority over both. **One voice for the whole project** uses the
project's voice, engine and synthesis settings without removing the cast or changing a block's
language. For multilingual passages, set the block's language explicitly when needed.

**Choose the smallest pronunciation change.** Use **Dictionary** in the project for a recurring
name or term. Project rules are tried before studio-wide rules. A rule can be restricted by
language, voice and engine, not by character name. Two characters sharing the same voice can
therefore share a matching rule. For a single occurrence, keep the change in that block when
possible rather than changing a term across the book. A match count shows where a pattern was
found; use the block's preparation view to see whether the rule actually applied.

In Russian, **Stress & ё** («Ударения и ё») can propose the spelling and word stress with RUAccent. Review
ambiguous words yourself. In editable text the stress mark `+` goes before the stressed vowel
(`з+амок` vs. `зам+ок`); only engines that support the mark use it. Fix `е` / `ё` first rather
than trying to move stress away from `ё`. These are word-level choices, not instructions about
sentence emphasis, pauses or whether a recording sounds natural. A voice reference's transcript
describes the reference; it does not replace the block's text.

**Check the input before listening.** In **Block properties → How it will be read** («Как прочтёт»)
inspect the current prepared text, dictionary substitutions and marks the selected engine drops.
This is a preparation view, not a reconstruction of the old take's request. If it is hidden, turn
off **Simple mode** in **Settings → Language & sounds**. If the current build
shows **Stress audition** («Проба ударения»), pick the exact occurrence and vowel in a saved Russian
block, then choose **Show engine input**. The trial shows both current preparation without the
trial mark and the exact text for the proposed request. Neither is proof of how the word sounds.

**Get an IPA draft for a Russian Drama 3 block.** Open **How to speak…**, select a complete word in the saved text, and choose **Suggest transcription**. An unlisted word such as «луна́» can get a phonetic draft from the written stress. For «луна» without a mark, choose a vowel and recheck. Review the draft before saving it as a note. Generating or saving the note does not replace a take or change ordinary synthesis. See [saved pronunciation notes](IPA-ANNOTATIONS.md) for limits.

**Compare one word without editing the book.** The [Windows stress-audition pilot](STRESS-AUDITION.md)
is for one eligible saved line and its current take. Supertonic 3 uses its supported text stress
mark. Drama 3 requires the admitted experimental Windows build and explicit, manually supplied
phonemes in IPA (the International Phonetic Alphabet) for that word; it does not convert `+`
automatically. The standard Drama 3 download is not a substitute. The trial keeps the saved take's
voice and seed without replacing the original audio. Listen to both full sides, including the
surrounding words. Choose **Use and approve trial take** only if you want that reading. This makes
the trial audio active, but it does not change the book's text, the dictionary, or how ordinary
future synthesis prepares that line. The original remains in history.
For an engine-wide check independent of a book, use the separate
[Drama 3 difficult-phrase comparison](#test-an-engine-on-hard-phrases).

**Example.** In «Свежая белая мука рассыпалась по столу, и уборка превратилась в настоящую муку»,
**How it will be read** may show the sentence without `+`. That does not tell you what any take
will sound like. Open **Stress audition** below it. Select «муку» near the end (not the earlier
«мука») and choose the first «у»: «му́ку». After checking the exact trial input, make a separate
A/B comparison. Listen to «му́ку» and also to the earlier «мука́» in both takes before choosing.
Matching text or a well-formed mark does not guarantee either stress. The trial does not invent
IPA for the word or change the book's sentence.

**Optional agent help in development builds.** This applies only if the installed build shows
the permission control and advertises the matching tools. The agent uses
`block_stress_agent_preview` to request, not run, one trial. Choose the same occurrence and vowel
in the editor, open **Show engine input** and confirm the matching request yourself. Nothing needs
to be copied from the editor. Until you confirm, the request cannot return trial text, audio or
an assessment. Permission covers only that session, saved block, revision, take and selected
occurrence, not general permission to render or edit.

After that confirmation the agent can preview, render once with `block_stress_agent_render`, check
`block_stress_agent_status` and request optional `block_stress_agent_jev` feedback. The agent does
not receive audio files or private references. If the request expires or the source changes,
start again with the current take. Do not ask the agent to confirm or choose for you. Only the
author chooses and approves the take in the Studio window.

The [optional local Jev model](#optional-jev-assisted-review) can help with a complete A/B pair
up to 24 seconds per side. It may comment on the chosen word's stress, delivery and clarity and
flag possible changes elsewhere;
it does not verify every nearby word. Missing or uncertain feedback is not a failure or a vote.
Recognition can help spot changed words, not confirm stress. Read the [audition steps and limits](STRESS-AUDITION.md)
and [agent guide](mcp-skill.md) for the installed workflow.

**Save a Russian pronunciation without editing the text (development builds).** Open **How to
speak…** for a saved Russian block with a verified compatible local Drama 3 profile. In the block
text field, select one complete word, click **Insert IPA**, enter it and save the note. The preview
is optional; a first take is not required. The note appears over that word in the book, including
while the block properties are open. Copying the script does not include the note. If the saved
line changes, select the word again to reattach the note. **Suggest
transcription** offers partial offline drafts for a selection or block explicitly set to Russian.
Unknown words may be left unmarked. Review and save only the notes you want; the text, dictionary,
and ordinary synthesis do not change. A compatible experimental Drama 3 profile can use one
eligible saved note in a separate audition. An agent can request permission to make a proposal,
but only you save notes and decide whether to use a take. Optional installed dictionary hints list stress and е/ё readings without resolving them by context or changing the script. **Duplicate block** in the context menu carries saved pronunciation notes to the new block without the old takes. The original and the copy can be edited independently. See [Saved pronunciation notes](IPA-ANNOTATIONS.md).

**Download optional Russian stress dictionaries.** In a Windows build with this option, open **Settings → Models → Text preparation · stress** («Подготовка текста · ударения») or follow **Manage optional dictionaries** next to the IPA hint checkbox. Choose **stress-ru**, **RUAccent homographs** or **RUAccent e/ё spellings**. Review the size, source, license and checksum, then select the named **Download** button to start immediately. You can stop it and retry from the beginning. The transcription tool is already built in; these are data files, not models. Installing them changes neither projects nor settings. To see their hints, select **Include hints from installed dictionaries** separately for an IPA preview.

Open **How to speak…** («Как произносить…» opens «Подача блока») from the row menu or block
properties. The two IPA controls are directly beneath the large text field. For suggestions, select
a passage or explicitly choose the whole block. The controls use the saved script only. If you
change the text or add expression tags, the pronunciation tools pause. Revert to the saved text
to resume the IPA draft, or discard that draft, click **Apply** and reopen the dialog to annotate
the new text. Protected blocks still show all their saved notes without editing them.
Saving a note does not apply other delivery edits, change a take, or start synthesis.
For a saved note and an eligible take, **Open stress audition** takes you to the separate comparison
in **Block properties → How it will be read** once you have saved or discarded any open drafts.
It does not synthesize or select a new take.

### Checking and exporting a multilingual book

With one take per block and recognition checks off, Speech Studio can still request a
transcript when a recording sounds unusual. If the selected recognizer cannot handle
the language, the take gets a note asking you to listen. For example, a German line
no longer interrupts a Russian book checked with GigaAM v4. Voice similarity checks
stay enabled if you selected them. Explicit recognition and automatic selection
between multiple takes still need a model that supports the language.

Listen to flagged takes before approving them. A trimmed take is checked only within
the part you kept. The word times still refer to the original recording.

For a single listening level across the book, export the whole book by chapter.
For a separate ACX check and opening and closing room tone on each file, export
one chapter at a time with chapter numbering enabled. Each file keeps the chapter’s
position in the book. The ACX preset measures the average level across the full
recording, pauses included. Review the export report for any remaining warnings.

### How long a book takes

Voicing runs at the speed of the engine, not of the player: on one GPU a cloning engine is roughly
**2–4 times faster than real time** on a modern card and slower on an old one, and the first phrase
of an engine in a process also pays for loading its weights. Four hours of speech in about an hour
and a half (a fourth of real time) is a normal result for a heavy cloning engine on a laptop GPU;
the README's «Measured speed» section has the numbers measured per engine.

What makes a long voicing slower than that:

- **quality checks** — «Проверка качества» / QC: an ASR pass over each take, a similarity check and
  extra takes cost as much as the voicing itself; for a book leave the QC takes at 1 and the ASR
  check off unless you want them per block;
- **a model that does not fit** — an engine whose weights do not fit the card runs partly on the CPU
  and becomes several times slower; «Настройки → Модели» shows the VRAM an engine asks for;
- **background work** — a separation or recognition job in the queue and an open Live session share
  the same GPU; let the queue finish before voicing a book.

RAM and VRAM: a voicing keeps the project, the takes and the audio buffers in memory, and a 450 MB
WAV is what four hours of 24 kHz mono audio weighs; 48 GB of RAM filling up is not expected for that
alone — if it happens, close other apps, keep one engine at a time, and attach the diagnostics with
the report: Settings → Quality → Diagnostics has the report pack («Отчёт») and opens the log folder
(«Логи»), and the status button in the title bar opens the journal. A drop in VRAM alone does not
mean the engine fell back to the CPU: a quality check unloads the voicing model on purpose when it
needs the memory, and the model is loaded again for the next phrase. The device the engine really
ran on is named by the engine line under the block and in the engine log; a model that does not fit,
a driver reset or a thermal limit show there.

### Where the files are

Projects live under the studio root (`SPEECH_STUDIO_ROOT`), takes beside the project, exports in the
project's `exports/` folder. The server is local: `http://127.0.0.1:8797` with the window open.

## Experimental acting tools

The tools are off by default. In a build with the new switch, open
**Settings → Language & sounds → Experimental acting mode**, turn it on and restart
Speech Studio. Turning it off does not delete your work or unlock approved takes.

Open a **Speech** project. Right-click the speaker's name or a blank area of a
block row, then choose **How to speak…**. Do not right-click selected text or a
text field; those open the usual editing menu. The three sliders open **Block
settings**, not the acting editor. Builds with the new shortcut also show
**How to speak…** near the top of Block settings. In **Delivery for block**,
open **Acting style** or **Perform this line** below the text and voice controls.
In preview.8, you can also find a smaller **Acting style** link below **Word
notes** in Block settings when the block supports these tools.

**Using the published preview.8?** That build does not have the switch. Close the
app normally after any jobs finish, then launch it from the same PowerShell
window in which you run these commands. Replace the last path with the path to
your EXE:

```powershell
$env:SPEECH_STUDIO_ACTING = '1'
$env:SPEECH_STUDIO_ACTING_LINE = '1'
& '.\speech-studio.exe'
```

A build with a saved on/off choice uses that choice instead. Back up your project
before trying the tools and don't open the only copy in an older version.

### Style, recordings and storage

1. In **Delivery for block**, open **Acting style**. Keep the style for the
   scene, choose a saved style, or turn the style off for this block. A style is
   a way of speaking, not a voice. The book text and chosen voice stay separate.
   Use **Compare takes** and select **With neighboring lines** to listen in
   context.
2. To demonstrate a style, import a WAV, choose a kept take, or explicitly start
   the microphone. Declare the sample language and grant the intended storage
   permission. Preview and trim before confirming. Imports and recordings are
   limited to 120 seconds and 32 MiB. Recording or using a sample does not add a
   voice to the voice library.
3. **Parameters only** keeps measured settings rather than the recording.
   **Session** keeps audio temporarily within the editor lease. **Project** allows
   the recording to be kept by a later checked assignment; capture confirmation
   alone does not add it to the project. Closing the editor or expiry can discard
   temporary material. Where recording deletion is available, undoing a style
   assignment does not restore deleted audio.
4. Analyze the sound and preview the exact plan. Review which settings the engine
   can use, which it can only assess, and which it cannot transfer. A settings-only
   plan can save a direction but cannot produce an audio trial. Saving a direction
   does not approve a take or regenerate the chapter. An approved or pinned take
   is protected; an unavailable action should show its reason. The feature does
   not download missing models or switch to another engine in the background.
   Local component availability, supported controls and audible quality are
   separate questions.

For a written instruction without a recording, keep **Inherited** selected in
the block editor, type the intent, and confirm that it is in Russian. This
currently works only for Drama 3 with Russian speech; no sample or new voice is
needed. Preview must show the instruction as an engine command before you
audition it. Changing the editor inputs clears the confirmation. The generated
candidate does not replace the active or approved take. Other languages and
unsupported cues remain manual rather than being rendered with a silent fallback.

You can also open **Character styles** from a role's voice picker or from
**Recast** when that role has an eligible block. This opens the same checked
style editor; it does not select a different voice or apply a pending recast.
Preview which blocks would change before saving. To copy an existing manner,
choose another saved role's default or mood and use it in the current draft.
The original role, voice and recordings remain unchanged. To clear a role's
default or one mood, select that action and preview it before saving. A mood
used by a saved scene must be changed in the scene first.

After ten minutes of inactivity, an expired Acting session can be reopened
from the project or the dialog. Unsaved private samples and previews cannot
be recovered. Reopening does not retry the last action or approve a take.

### Edit the reading without replacing the book text

On a block with a saved Acting assignment, open **Reading & language**.
The original stays visible and unchanged. To use different words, enter and
confirm your own checked reading or translation, then choose a Russian or
Mandarin reading profile. This tool does not translate the text. A protected
take or an existing timing anchor can make this editor unavailable.

Select ranges on the chosen reading. Preview the source, effective speech
language and the limits of the selected engine before saving. A language map
the current path cannot render can be saved as an annotation only. It will
not be split automatically, sent to another engine or replaced with the
original text. Saving leaves existing takes and authorizations intact.
Undo is available only in the same editor session and before a later edit.

### Check prosody after a comparison
In builds with this Acting feature, listen before revealing a current
same-wording comparison. Then choose **Check prosody** beside a saved take.
For an eligible new Director take, prosody reuses the local recognition from
**Check text**; it does not run a second recognizer or download models itself.
The ordinary text check may prepare its own components as usual. If it cannot
verify the exact audio and wording, the prosody check is unavailable.
See [prosody review in all six interface languages](acting-prosody.md) for the
timing requirements, what the observations mean and how to listen again.

If a revealed line comparison confirms a quiet break inside a word, **Cue the
original at the pause** opens the raw take at that point, not the A/B timeline.
**Listen to a copy with a shorter pause** opens the temporary edited audio
instead. Press Play when ready. Only the
verified silence inside the word is shortened in that copy. The comma pause,
original file and your take selection are unchanged. Closing or changing
comparisons discards the copy; it cannot be saved as a take or exported.

### Choose how Qwen uses a voice reference

A compatible local Qwen Base block can audition a whole, permitted WAV from
the voice library. In **Acting style**, leave the reference mode automatic
unless you want to test one of these two modes:

- **Audio and exact reference text** uses the recording and its reviewed
  transcript. Listen to the full clip and verify the displayed text before
  confirming. If the transcript is missing or differs, do not use this mode.
- **Voice only** uses the recording without its transcript. It still
  requires listening to the full clip and confirming it. It is not a request
  to copy the reference's pauses, emotion or accent.

The clip's language comes from the voice card, not the interface language.
If the reference changes, review it again. Preview the plan, then explicitly
request an audition. This choice is for the audition only: it is not saved as
the block's reference, does not queue synthesis by itself and cannot replace
an active or approved take. Agents can propose an editor action but cannot
confirm a reference on your behalf.

### Install and update local Acting components

If a tool reports that something is missing, open **Settings → Models** and
install the item named in the message. Under **Speech · ASR**, choose a
recognizer that lists the language of the line. Voice similarity and assisted
listening are optional; you can still listen and compare yourself.

<details>
<summary>Component names for setup and troubleshooting</summary>

**Acting checks (local)** lists WeSpeaker for voice similarity. The runtime it
needs is under **Engines**. For Mandarin recognition, CrisperWhisper Turbo uses
the local audio.cpp engine. Silero VAD requires the local transcribe.cpp engine.
Jev is under **Audio tools**. FFmpeg/FFprobe is under **Engines**. The official
Windows separate EXE already includes the Microsoft libraries it needs to start.

</details>

Check the signed catalogue for updates, then explicitly download the wanted
component or redownload one already installed. No Acting operation installs
models or changes the engine selection. The availability of a setup component
does not certify acting or language quality.

### A small style and scene exercise

Try this in a copy. Give a narrator and a character the same library voice, then
give only the character a restrained style. In **Director review**, preview the
scene and its affected blocks before applying anything. For example, direct
“Leave the letter here” to sound reassuring rather than secretive. On the next
marked turn, preview a brief change in the character's delivery. The narrator
should not inherit it, and neither role should inherit the other role's audio
continuation. A local cue is a proposal, not a change to the scene. Check which
commands reached the selected adapter; if it cannot use a direction, save only
the settings you can review or leave the old plan in place.

To check the same line separately in Russian, try «Я **не** вернусь». Record it as
written, listen to a checked word boundary, then try a deliberately different
recording without «не». The second must not qualify for the same-line trial.
Checking recognized words is not the same as confirming meaning, stress or tone.

### Listen before approving

- A neutral/directed trial is optional and separate from the comparison against the
  book. If the starting conditions differ, you can choose a take you prefer,
  but you cannot tell how much the direction itself changed. One reused result
  is not a pair. A neutral take is for listening, not approval. Choose before
  revealing the sides. A tie,
  both bad or a choice to retain the original is not an approval.
- For the book, compare the directed candidate with the current or approved take
  and its neighbors in **Director review**. If the comparison is current and
  approval is available, use a separate explicit action to approve. A failed
  check, changed reference or stale comparison can leave it listen-only.
  Optional acoustic measurements after the choice do not approve a take.
- With no existing reference, the first usable candidate can be made active
  explicitly **without approval**. That is not a second take for comparison
  and does not mark the block approved.

### Optional Jev assisted review

Where the editor offers Jev assistance, first open a saved generated candidate
with its **current** neighbors comparison. Check the words first. If the app did not recognize them, or they are wrong,
do not use a listening score to excuse the problem. Keep a blind comparison blind: listen and record your preference,
tie or neither **before** seeing assistance. Then open a separate assisted
review of that same candidate and its current reference. A private session
audition, an old comparison, or a source recording is not eligible.

Choose a manual Jev review, or explicitly opt into its technical shortlist
where offered. The shortlist is off by default and requires existing, passed
text checks. It suggests what to listen to, not which take wins. For example,
if you are unsure about the pause after «Я не вернусь», inspect the reported
transition and listen to that exact passage and to its neighbor. The
pronunciation observation applies only to the first up-to-24 seconds of the
kept candidate. Join observations cover eligible adjacent generated passages
at their actual boundaries in the comparison montage; some joins are not
applicable. Neither is a verdict on the full take or chapter.

If Jev is missing, gives no decision, is uncertain or flags a concern despite
an ASR pass, the report says so. Listen yourself; a missing verdict is not a pass.
Accent is not a shortlist criterion, and voice-reference ranking is a separate
tool with different scores. Jev uses only the installed local component; use the
normal Setup/Models flow separately if needed. There is no automatic download,
remote fallback or alternate model. Jev does not switch, pin or approve a take,
change the book's annotations, or certify Russian or Chinese performance quality.

### Chapter trials

Open **Chapter audition batch** in **Director review** when the build has this
capability. Select at most 32 blocks and preview their state and per-block limits.
Current, hidden, protected or unsupported rows are not render grants. Review
each eligible row before selecting it for generation. Candidates are for listening
only; batch completion never changes the active take or its approval. Cancellation
stops subsequent candidates, without removing audio already published. If the
project changes, review a fresh plan; preparing to resume from the next block does
not carry over a previous grant. Local scene suggestions can help review an acting
action, but they do not change a scene or generate sound.

### Experimental line review

Open **Perform this line**, choose **Russian** or **Mandarin Chinese**,
then open the reading. In preview.8, this section also needs the second startup
command above. It is for timing the same spoken words, not for replacing the
voice in the recording.
Check the original, selected and prepared readings separately. Record or import
the selected line and review local recognition, word boundaries and the source
audio. The word preview includes nearby context, and waits for you to press play.
Recognition is a check, not a listening verdict. Listen for the actual words,
language and pronunciation, including Russian stress or Mandarin tones. If a
boundary cannot be established or there is no safe place to put a pause, the
trial stops rather than cutting through speech.

**Different delivery, same character voice:** in builds with timing
calibration, record the same line neutrally and then with the desired delivery.
Check each version. Set the first as the neutral sample and measure the second.
You can preview the measured style on another line in the same project; saving
it is a separate step. An engine that supports the measured pace can use it.
Suggested pauses require review and do not change the audio on their own.

**Change the voice in a recording:** this separate tool would keep the performed
words, pauses and intonation while changing how the voice sounds. It is not
available in this build. A trial of acting style or line timing isn't a
replacement for it.

Word timings come from local recognition. Focus and pause anchors are checked
against the selected reading. If the review explicitly permits a transcript edit,
only equivalent formatting is eligible for a new check: repeated spaces, Russian
letter case or a final full stop. Those edits require fresh confirmation and
clear earlier anchors. A word mismatch, ambiguous timing or changed meaning calls
for a new recording, not a text override.

A session recording is never a saved candidate. If the build offers **Preview
private line audition**, confirm language and pronunciation, then review the plan
and explicitly generate the private preview. The temporary FLAC player does not
autoplay and clears its audio after two minutes or when you leave or edit the review.
It offers no Keep, compare-against-book, approve or promote action. A compatible
playback runtime is required; if it cannot decode the FLAC, no alternate format or
engine is used.

To prepare a saved synthesis candidate, first consent
to project storage and separately save the checked recording and transcript.
That creates a new project revision. Reopen the line and review fresh evidence,
including explicit language and pronunciation confirmation, before preview and
generation. The result is a candidate, not approved audio. The pilot does not
change the voice of a recording (voice conversion), offer arbitrary transcript
or timing edits, or guarantee an audible match on any engine.

### After closing, reopening or moving a book

Where the build offers restored-history review, open a **saved audition** in Compare takes. Ask the editor to verify it again and start
a fresh neighbors comparison with the current reference. Listen, make an explicit
choice, and, only when enabled, use the separate approval action. A saved sound
is not permission to approve it. Failed or unavailable verification leaves the
sound as history, not an adoptable trial. This path does not restore private
session auditions, imported archive approval authority, a neutral comparison
arm, an unpaired first use, or a line review without its current proof.

Use the project's normal export on the version you actually listened to and
approved. Project archives are copies, not transfers of local review authority.
Raw demonstrations are excluded by default. Include recordings only if the editor
offers the choice and you have permission; check the archive's contents before
sharing. A transferred recipe can be non-reproducible without its demonstration.
A previously saved take is distinct from its source recording. Deleting the
source does not undo an already accepted result.

### Missing components and the portable build

An unavailable ASR, voice model, VAD or runtime is a setup decision, not an
instruction to try a cloud service, switch models, or silently accept unchecked
audio. Stop the trial and open **Settings → Models**. Install only the component
shown as missing, or keep the current take. The published Windows preview.8 offers
a [separate EXE](#install-or-upgrade-the-windows-fork), a portable ZIP and an installer.
The EXE can start the app when WebView2 is available; it does not contain the voice
and speech models. Use the app's setup to install required components.

## Connecting an agent (MCP)

For experimental acting, think of an agent request as a **proposal** for the
local editor. If the MCP server advertises acting requests, the agent can target
a role, chapter, line or saved take and tell you what still needs review. It
cannot consent to recording or retention, hear private session audio, choose
for you in a blind trial, or approve a candidate by setting fields. Continue
from the proposal in your own Studio window. The [agent's capability and
authority matrix](mcp-skill.md#acting-editor-boundary) describes the supported
hand-offs and what to do when a build advertises nothing.

For the separate one-word pronunciation trial, see
[Character pronunciation](#character-pronunciation) and its limited, author-granted agent access.

The studio serves an MCP server at `http://127.0.0.1:8797/mcp`; it lives while the studio runs. Any
MCP client — Claude Code, Claude Desktop, Cursor, Codex, your own script — connects to it and gets
the studio's tools: projects, blocks, voicing, the voice library, models, settings. This is what the
window's «Агент (MCP)» panel shows.

1. Open «Агент (MCP)» (in Settings, or the agent button beside the Assistant) and **copy what fits
   your client**:
   - **Claude Code** — the `claude mcp add …` command; run it in a terminal once.
   - **Cursor and other clients that speak streamable HTTP** — the JSON block; put it in the client's
     MCP settings (the address above as a `streamable-http` server).
   - **Claude Desktop** — its configuration takes stdio servers, not this block: add a command server
     that runs `npx -y mcp-remote` with the address the panel shows (by default
     `http://127.0.0.1:8797/mcp`; Node.js is needed for the bridge), then restart Desktop.
2. **Check the connection**: the panel's first dot turns on and the agent's last call is named after
   the agent has called a tool once. The second dot says whether the studio window is connected to
   the agent (it becomes the agent's target when it opens a window through the tools).
3. **Talk to the agent in its own window** — that is where you write the task, for example «озвучь
   проект «Книга», голос Анна, экспорт в mp3 частями по главам». The agent calls the studio's
   tools; the studio does the work and the window shows it.

The server is local only: it binds `localhost`/`127.0.0.1`, answers only that host name and refuses
a foreign `Origin`, so MCP stays on this machine. `SPEECH_STUDIO_API_TOKEN` is not an MCP setting: it
authorises the OpenAI-compatible API (`/v1/...`) and does not open MCP to another machine.
`docs/mcp-skill.md` is the same skill text the server serves as the `studio://skill` resource — give
it to an agent that does not read resources.
