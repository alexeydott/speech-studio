# Custom voice from a LoRA

Use the downloaded **Higgs Audio v3 Q8_0** package and an adapter trained for the same 4B model. Start with a fresh output folder and at least 6 GB of free disk space. Keep the original package and the adapter for future merges.

## Build and merge

From the Speech Studio source root in PowerShell, build the tool once with stable Rust. Cargo may fetch dependencies during the build. The command itself works offline on the CPU.

```powershell
cargo build --locked --release -p voice-merge
.\target\release\voice-merge.exe --family higgs_tts --base ".\models\higgs-q8_0\q8_0.gguf" --adapter "D:\adapters\my-voice" --output "D:\voices\Demo" --name Demo --scale 1 --mode delta_f32 --lang en
```

Replace the paths with your own. The command reports its inputs, progress and target count. A successful run creates `D:\voices\Demo\merged-Demo.gguf` and copies the package's `config.json`, `tokenizer.json`, `tokenizer_config.json`, `chat_template.jinja` and, when present, `higgs_audio_v2_tokenizer_config.json`. The name accepts 1–80 ASCII letters, digits, hyphens or underscores.

Open **Settings → Models → Voicing → A Higgs model of mine (LoRA merged)**. Paste the absolute **folder** path printed by the tool and choose **Apply**. Synthesize a new short line with Higgs. **Back to the download** restores the installed quantization. An unavailable custom choice blocks Higgs until you fix or clear it.

To try a different scale, merge again from the original model. Use a new folder, or stop using the previous model and add `--overwrite` with the same folder and name. The latter replaces only the GGUF and requires identical sidecars and no extra files. A failed merge leaves the previous model in place. No selection is changed by the command.

## Agent control

1. Call `studio_status`, `studio_paths`, `models_status` and `settings_get`. Record `settings.higgs_model` and check whether Studio is busy. Use `models_dir` from `studio_paths` to locate the installed `higgs-q8_0/q8_0.gguf`. Wait for active synthesis to finish before switching models.
2. If a merge is needed, run the local command above from a checkout of the fork. A client with only MCP access can select an existing folder. The merge is a separate offline process. Check the exit code and output before changing any setting. On failure, report the diagnostic and keep the existing selection.
3. For a requested switch, call `settings_set` with `{"key":"higgs_model","value":"D:/voices/Demo"}`, replacing the example with the absolute output **directory**. This setting applies to all local Higgs jobs. Read `settings_get` again and check `settings.higgs_model`. Use a fresh test phrase to verify synthesis. A saved path alone does not prove the model loads.
4. To restore the download, call `settings_set` with `{"key":"higgs_model","value":"none"}`. For a temporary comparison, restore the original setting instead, using `none` if it was unset. Check the current setting before restoring to avoid undoing a concurrent user change. Verify the result with `settings_get`.

Agents can retrieve this guide with `studio_guide` and `{"topic":"higgs-lora"}` or read `studio://guide/higgs-lora`. The CLI and this guide ship in the fork source tree. Older installed builds may lack them.

## Supported inputs

- PEFT folder with `adapter_model.safetensors` and `adapter_config.json`, or a Kohya file with `.lora_down.weight`, `.lora_up.weight` and per-target `.alpha` or a compatible config.
- Native `lora_weights.safetensors` beside `lora_config.json`, with `r` or `rank` and `alpha` or `lora_alpha`. A nested `lora_config` object is accepted.
- Little-endian GGUF v3 LoRA with Higgs architecture, `general.type=adapter`, `adapter.type=lora`, F32 `adapter.lora.alpha` and paired `<target>.weight.lora_a` and `.lora_b` matrices. Use Higgs tensor names, for example `body.layers.0.self_attn.q_proj.weight`. The PEFT equivalent starts with `base_model.model.model.layers.0.self_attn.q_proj`.

Adapters up to 1 GiB may contain F32, F16 or BF16 matrix factors. Unknown or ambiguous targets, missing pairs, shape mismatches, DoRA and unsupported updates stop the entire operation. If the tool reports an unsupported GGML type, select Q8_0. Q4_K_M and Q6_K bases are unsupported. The merger preserves GGUF metadata and untouched tensor bytes. **Quantized weights lose precision** when dequantized and requantized, and small updates can disappear.

## Options and reproducibility

- `--scale` accepts finite values from −2 to 2, default 1. Zero keeps the base bytes unchanged.
- `--mode delta_f32` computes `W + scale × (alpha/r) × (B × A)` in host F32. `rankwise_f32` adds each rank directly to W. `rounded_bf16_delta` rounds the scaled delta and the sum to BF16. For rsLoRA the divisor is √r.
- `--lang` accepts `en`, `ru`, `zh`, `es`, `fr` and `pt`. Diagnostics include the original file, tensor or system error.
- Speech Studio's Rust converter `voice-merge` 0.6.1-preview.2 uses safetensors 0.7.0. It converts each pair to an in-memory F32 GGUF v3 LoRA so targets can have distinct alpha values. The reference implementations are audio.cpp `200c5fe5ca2cc7eec1b77e164024d0e9ba29b6b9` (`weight_adapter_source.cpp`) and its GGML tree `b64822486f1606b6544b775ae87b8e191a5913da` (Q8_0). No llama.cpp executable, Python converter or runtime adapter option is used.

Run `cargo test --locked -p voice-merge` for synthetic checks. To exercise the installed engine, set `HIGGS_BASE` and `HIGGS_MERGED` to the absolute input and output folders, `SPEECH_STUDIO_AUDIOCPP_SERVER` to the installed executable, and add its runtime DLL directory to `PATH`. Use a temporary directory on the same volume as the base for the test's hard links.

```powershell
cargo test --locked -p speech-server --lib higgs_real_merged_voice_round_trip -- --ignored --nocapture
```

For a reproducible check, use the [pinned Q8_0 package](https://huggingface.co/drbaph/Higgs-Audio-v3-Studio/tree/c6e9db5a2062c15accc1b9bfa54d927bbdb124dc/models/higgs-q8_0) and the adapter config and safetensors from [this Higgs v3 PEFT checkpoint](https://huggingface.co/BNarayanaReddy/higgs-telugu-female-attn-lora/tree/fe9d4028266692a21b1da6a0572cb9fb7390506b). The command above binds 252 targets. With audio.cpp `server-b257ecbf`, render “Hello from Higgs Audio.” at seed 123 and top_k 1 before selecting the output, after selecting it and after clearing it. Check that the merged output is audible and different, and that the restored model reproduces the original under deterministic settings. Listen for pronunciation, clipping and voice consistency before using it for a book.
