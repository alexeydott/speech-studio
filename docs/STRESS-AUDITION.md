# Audition stress on one Russian word

Save a plain Russian line and select its current take. In **Block properties → How it will be read → Stress audition**, choose the word by its position and select its stressed vowel. If the same word occurs twice, each occurrence has its own choice. Expand the input preview before making the trial.

- **Supertonic 3 and Qwen3-TTS with Russian stress:** the studio sends the engine's usual text stress mark. This is not an IPA transcription or an assurance that the engine will follow it.
- **Drama 3 (Windows):** enter the IPA phonemes for just that word, with `ˈ` before the stressed syllable. Do not enter tags. The studio checks the local experimental engine and shows the exact tags that it will send, with adaptation off. It does not turn `+` into phonemes, generate IPA automatically, or use a note like `[emphasis]` instead. The regular `engine-0.1.3-dot.1` download does not support this audition; the normal updater's stable download is unchanged.

Listen to the current and trial takes before using the trial. The trial uses the same voice and seed from the current take; it does not try to find a seed that happens to work. A well-formed input is not proof of audible stress or that the word itself stayed intact. For example, a direct native trial with `ˈvʲeːtʃʲər` in the first «вечер» worked in a particular sentence, but does not establish a general transcription rule.

The audition does not edit the block, the dictionary or the current take. **Use trial take** selects and approves the separate take; the original stays in the block's history, and the book exports the selected audio. If you change the line, voice or current take in another window, start a fresh audition. Draft audition audio expires and cannot be recovered after the studio restarts.

This first version is for one plain untimed line. It refuses blocks with directions, continuation, an overridden reference, or a dictionary or normalizer change that changes the written words. It does not change `е`/`ё` and refuses to move stress away from `ё`. Agents can read this guide with the MCP tool `studio_guide` and topic `stress-audition`. Suggest the exact occurrence and let the author listen and choose in the editor. Do not insert tags in the source or simulate adoption with a project update.
