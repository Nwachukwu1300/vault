# Development

You need Rust (stable), Node.js 22, and `brew install cmake protobuf`.

```sh
npm install
npm run tauri dev      # run the app with hot reload
npm run build          # typecheck and build the frontend only
npm run tauri build    # release app bundle and .dmg
```

The first Rust build is slow: LanceDB, ONNX Runtime and whisper.cpp are big. Development builds download the models through the same in-app flow as releases, so there are no setup scripts.

<details>
<summary><b>The model download</b></summary>

Model weights aren't in the repo or the installer. On first launch the app downloads them itself (`src-tauri/src/models.rs`):

| File | Size |
|---|---|
| EmbeddingGemma 2 text model, q8 ONNX (`model_quantized.onnx` + `_data`) | 314 MB |
| EmbeddingGemma 2 vision encoder, q8 ONNX | 195 MB |
| EmbeddingGemma 2 tokenizer | 32 MB |
| Whisper base (`ggml-base.bin`) | 148 MB |

They go to `~/Library/Application Support/com.vault.app/models`. Each URL is pinned to a Hugging Face commit and each file has a SHA256 in `models::MANIFEST`. A download streams into a `.part` file, resumes after a network error or a quit, retries 3 times, and is only moved into place once its checksum matches.
</details>

<details>
<summary><b>The PDF helper process</b></summary>

A malformed or hostile PDF can make a parser hang, crash or eat memory, so Vault never parses PDFs in the app process. For each PDF it re-runs its own binary as a short-lived helper:

```sh
vault --extract-pdf /path/to/file.pdf   # prints the pages as a JSON array of strings
```

`main.rs` handles that argument before starting the app. If the helper crashes or runs past 60 seconds it's killed, and only that file is marked as failed. PDFs over 200 MB are skipped. There's no separate binary to ship or sign: it's the same executable.
</details>

<details>
<summary><b>Tests</b></summary>

From `src-tauri/`:

```sh
cargo test --lib              # unit tests, no models needed
cargo test --test pdf_helper  # runs the real app binary as the PDF and OCR helpers
cargo test                    # both
cargo clippy
```

Tests that need the downloaded models, or are slow, are `#[ignore]`d. Run each by name:

```sh
cargo test --lib <name> -- --ignored --nocapture
```

| Test | What it checks |
|---|---|
| `fixtures_end_to_end` | Indexes the real files in `tests/fixtures` and checks that an exact file name, a keyword, a meaning-only query ("team dinner" finds `IMG_4821.jpg`), a phrase from page 12 of a PDF (reported as page 12) phrases spoken in an audio clip and a video (with timestamps), text in a screenshot and a phrase on the scanned page 2 of a PDF (both read by OCR), a phrase from an HTML page and a CSV row each find the right file in the top 3. A word that appears only in the HTML page's `<script>` must not match it by keyword. |
| `end_to_end_search` | A small generated set of files through the whole pipeline. Set `VAULT_TEST_IMAGE` to a cat photo to add an image check. |
| `watcher_battery_and_restart_end_to_end` | Folder watcher: new, renamed and deleted files, ignored folders, battery pause and resume, changes made while closed. |
| `transcribes_wav_and_m4a` | Whisper on speech made with macOS `say`, as WAV, AAC and HE-AAC (symphonia decodes HE-AAC's AAC core layer). |
| `matches_model_card_reference` | Embedding scores match the model card's reference values. |
| `real_manifest_downloads` | Downloads every model file and checks its SHA256 (about 690 MB). |
| `search_latency_10k_files` | Search speed on a 10,000-file index. Run in release mode: `cargo test --release --lib search_latency_10k_files -- --ignored --nocapture` |

The fixtures, their sources and licences are listed in [`tests/fixtures/README.md`](tests/fixtures/README.md). CI runs `npm run build`, `cargo test` and `cargo clippy` on macOS for every pull request. Ignored tests don't run in CI.
</details>

<details>
<summary><b>Releasing</b></summary>

1. Bump `version` in `src-tauri/tauri.conf.json` (and `package.json` and `Cargo.toml`, to match) and commit it to `main`.
2. Tag and push: `git tag v0.3.0 && git push origin v0.3.0`. The tag must be `v` plus that version, or the workflow stops.
3. `.github/workflows/release.yml` builds the app on GitHub's Apple Silicon runner and attaches `Vault.dmg` to a **draft** release (about 40 minutes).
4. Check the draft on the Releases page, then click **Publish**.

Releases are ad-hoc signed, not notarized. Adding the `APPLE_*` secrets listed in `release.yml` would make macOS open Vault with no warning at all.
</details>
