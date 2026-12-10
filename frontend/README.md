# Speech Studio frontend

This React and TypeScript interface runs in the Tauri desktop shell. Vite serves the development UI. The Rust service serves the production bundle and handles model downloads, projects, synthesis and MCP.

## Run locally

Start the service from the repository root. By default it listens on `127.0.0.1:8797` and uses the working directory for application data.

```powershell
cargo run --locked -p speech-server --bin speech-server
```

In another terminal, use Node.js 24 to install and start the UI.

```powershell
cd frontend
npm ci
npm run dev
```

Open `http://localhost:5173`. If the service uses another port, set `VITE_API` to its base URL before starting Vite. See the build requirements and steps for packaging the desktop app. [Desktop build instructions](../desktop/src-tauri/STAGING.md)

## Director review and voice references

The web UI calls REST endpoints for the following features. Agents can access the same operations with the listed MCP tools.

- The review panel displays the tempo map and join previews. MCP tools are `project_director_analyze` and `project_director_report`. [Director review panel](src/components/speech/DirectorReviewPanel.tsx)
- Tempo marks and the review queue correspond to `project_director_tempo_mark_set`, `project_director_tempo_mark_delete` and `project_director_issue_set`. Chapter snapshots correspond to `project_director_baseline_get` and `project_director_baseline_set`. [Annotations](src/components/speech/DirectorReviewAnnotations.tsx) · [Chapter snapshots](src/components/speech/DirectorChapterBaseline.tsx)
- Pronunciation checks show recognized text and Jev assessments, available through `block_director_pronunciation`. The A/B controls generate, compare and approve takes, like `block_director_candidate`, `block_director_compare` and `block_director_accept`. [Pronunciation](src/components/speech/DirectorPronunciation.tsx) · [A/B](src/components/speech/DirectorCompare.tsx)
- The voice editor shortlists clips and saves a separate reference, corresponding to `voice_ref_select` and `voice_ref_keep`. [Voice editor](src/components/voices/VoiceEditor.tsx)

Install **Qwen-Audio-Jev Tiny (GGUF Q8_0)** under **Settings → Models → Audio tools** to enable listening assessments. Agents can run the MCP prompt `select_cloned_take_with_jev` to recommend a cloned take or apply the choice when explicitly requested and the evidence meets the selection criteria. [MCP examples](../docs/mcp-skill.md#director-review) · [REST and SSE contract](../docs/PORT-CONTRACT.md#director-review)

## Checks

From `frontend/` run `npm run build`, `npm run lint` and `npm test`. Keep user-facing text in all six locale files. [Locales](src/locales) · [Project setup and models](../README.md)
