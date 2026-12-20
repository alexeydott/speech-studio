# Speech IPA proposal

Pure Rust Russian pronunciation **preview**, not a synthesizer adapter. The
current audited inventory is small. A selection can span several paragraphs,
but unverified tokens retain their original text and an explicit reason; this
is not a complete phonetic transcription of arbitrary prose.

## Integration boundary

Use `suggest_with(original_block, start..end, ProposalInputs { .. })`. Every
input and output scalar range is half-open and refers to the same original
Unicode snapshot. Byte ranges are additionally returned for native callers.
The host must verify its project/block revision and exact text hash, retain
effective spoken language, and translate DOM UTF-16 indices explicitly.
Do not pass positions from prepared/normalized text directly to the crate.

- `Proposal`: reading from a written accent or an explicitly accepted choice.
- `LexicalOption`: separately checked, isolated common word, not sentence
  emphasis. `ContextOption`: a supplied closed-list suggestion, not approval.
- `ConflictingReadings`: preserve/present both the original and the alternative.
  The comparator validates both vetted pronunciations; it does not determine
  what the meaning of the paragraph should be.
- `NeedsStress`, `ReadManually` and `ProtectedAuthorReading`: no generated
  reading for the span. Original punctuation, whitespace and content are
  retained. There is no operation to change a project or save an annotation.

Only the existing markup parser can supply `ParsedPlus` bound to the exact
original word and the absolute original scalar of the plus. Without that
receipt, every plus stays literal. For a known word the result may display how
that written mark would read, but original text and author decisions are not
replaced. Supply authoritative existing annotations as `ProtectedSpan` to
exclude any overlapping word **before** pronunciation generation.

The app should expose this as a separate read-only preview. Do not copy its
IPA, syllable markers or affricate tie bar into any engine's wire format.
This crate neither prepares nor tests Drama 3. No automatic apply or synth.

## Build and evidence

Speech Studio builds the exact reviewed commit of the [uccharan fork](https://github.com/alexeydott/uccharan)
specified by `rev` in Cargo.toml, with `default-features = false`. Ordinary vetted readings use
`cyr::read`. For a Russian Drama 3 block, the editor can **supplement an unavailable reading**
with the fork's `profile::drama3::preview_russian`. A written acute or author-chosen vowel can yield
an untagged `profile_draft`. An unmarked word may require a choice; uncertainty stays unresolved.
This does not affect other engines, normal synthesis, protected notes or approved takes.
The module is linked at build time; no runtime CLI, extra DLL or model download is needed.

```powershell
cargo fmt --all -- --check
cargo test --locked --offline --all-targets
cargo clippy --locked --offline --all-targets -- -D warnings
cargo run --locked --offline --example offline_receipt
```

In the 14-example, non-representative corpus, 16 of 129 Russian-scope
word-like positions got a displayed reading (12 explicit and 4 checked
ordinary-word options). 106 were outside the audited vocabulary, four needed
an explicit choice and three were hyphenated/wrapped. Three other tokens were
mixed script or numeric. That is coverage, not an estimate of stress accuracy.
Tests also demonstrate ambiguous `мука/муку`, the retained written `+` compared
against independently supplied alternatives, and priority of protected spans.

The release receipt EXE built from clean target and an empty registry under
`CARGO_HOME` using a local source vendor; it ran as the only file in its folder
with only Windows System32 on PATH, no UCCHARAN_DATA_DIR content.

## Import into the app

Copy this library's Cargo.toml, src, tests and third-party notices to a C:
integration checkout. If it is a separate workspace member, put its dependency
under the server or text crate and update both workspace and independent
desktop lockfiles. Do not enable uccharan's default features elsewhere in the
same build; confirm with `cargo tree -e features -i uccharan` on both manifests.
Keep the reviewed fork revision identical in the manifest and both lockfiles, or generate a complete
vendor via `cargo vendor --locked` from an authorized build cache. Bundling
build-time Rust sources is not a runtime asset and is not required in the EXE
installation. Keep the original [license and notices](third_party/uccharan-1.2.2).

The selected Russian rules are Apache-2.0. No `stress-ru`, `wikipron-*`,
`download`, `bundle`, `uccharan-data` or optional language tables are enabled
or consulted here. The full upstream notices distinguish languages and data
sets; audit any future bundled assets separately rather than applying the
crate's implementation license to the whole catalogue.
