# Vault

Vault is a macOS app that finds files by what is inside them. Type what you remember ("team dinner", "the clause about late fees", "when Sam talked about the budget") and Vault finds the photo, the PDF page or the moment in a recording, whatever the file is called.

Everything runs on your Mac: no account, no API key, no cloud. After a one-time model download, search works offline.

- **Documents:** PDF (per page), DOCX, TXT, Markdown
- **Images:** JPEG, PNG, WebP, HEIC, matched by what they show
- **Audio and video:** MP3, WAV, M4A, AAC, MP4, MOV, transcribed on device and matched by what is said, with a timestamp

How it works in one paragraph: files are split into text chunks (or embedded directly, for images), turned into vectors by EmbeddingGemma 2 running locally, and stored in LanceDB with a full-text index. A search runs filename, keyword and meaning search at once and merges them, with an exact filename match always first. A folder watcher keeps the index up to date. Details are in [`docs/context.md`](docs/context.md), the build history in [`docs/stages.md`](docs/stages.md), and the reasons behind choices in [`docs/decisions.md`](docs/decisions.md).

## Install

Download the latest `.dmg` from [Releases](https://github.com/Nwachukwu1300/vault/releases). Vault runs on Macs with Apple Silicon (M1 or newer) and macOS 13.4 Ventura or later.

1. Open the `.dmg` and drag Vault into Applications.
2. Open Vault. macOS says it "could not verify" the app, because Vault isn't signed with a paid Apple certificate yet. Click Done.
3. Go to System Settings > Privacy & Security, scroll down, click **Open Anyway** next to Vault, and confirm with your password. You only do this once.

Terminal alternative to steps 2 and 3: `xattr -dr com.apple.quarantine /Applications/Vault.app`.

On first launch Vault downloads its models (about 690 MB). After that it works offline.

## Releasing

1. Bump `version` in `src-tauri/tauri.conf.json` and commit it to `main`.
2. Tag and push: `git tag v0.2.0 && git push origin v0.2.0` (the tag must be `v` plus that version, or the workflow stops).
3. `.github/workflows/release.yml` builds the app and attaches `Vault_<version>_aarch64.dmg` to a **draft** release (about 30 to 40 minutes).
4. Check the draft on GitHub's Releases page, then click Publish.

## Requirements

- macOS (developed and tested on Apple Silicon)
- [Rust](https://rustup.rs) (stable) and Node.js 22
- `cmake` (builds whisper.cpp) and `protoc` (LanceDB code generation): `brew install cmake protobuf`
- About 1 GB of free space for the models

## Run in development

```sh
npm install
npm run tauri dev
```

The first Rust build takes a while (LanceDB, ONNX Runtime and whisper.cpp are large). `npm run build` typechecks and builds the frontend only. `npm run tauri build` makes a release app bundle.

## First launch and the model download

Model weights are not in the repo or the installer. On first launch, after you pick folders, the app downloads them itself (`src-tauri/src/models.rs`). There are no download scripts; development builds use the same in-app flow.

| File | Size |
|---|---|
| EmbeddingGemma 2 text model, q8 ONNX (`model_quantized.onnx` + `_data`) | 314 MB |
| EmbeddingGemma 2 vision encoder, q8 ONNX | 195 MB |
| EmbeddingGemma 2 tokenizer | 32 MB |
| Whisper base (`ggml-base.bin`) | 148 MB |

They go to `~/Library/Application Support/com.vault.app/models`. Each URL is pinned to a Hugging Face commit and each file has a SHA256 in `models::MANIFEST`. A download streams into a `.part` file, resumes from where it stopped after a network error or a quit, retries 3 times, and is only moved into place once its checksum matches. Once all files are present, Vault never needs the network again.

The index is stored in `~/Library/Application Support/com.vault.app/lancedb` and settings in `config.json` next to it. "Reset" in Settings deletes the settings and the index but keeps the downloaded models.

## The PDF helper process

A malformed or hostile PDF can make a parser hang, crash or use huge amounts of memory. So Vault never parses PDFs in the app process. For each PDF it re-runs its own binary as a short-lived helper:

```sh
vault --extract-pdf /path/to/file.pdf   # prints the pages as a JSON array of strings
```

`main.rs` handles that argument before starting the app. If the helper crashes or runs past 60 seconds it is killed and only that file is marked failed. PDFs over 200 MB are skipped. There is no separate sidecar binary to ship or sign: it's the same executable.

## Tests

From `src-tauri/`:

```sh
cargo test --lib              # unit tests, no models needed
cargo test --test pdf_helper  # runs the real app binary as the PDF helper
cargo test                    # both
cargo clippy
```

Some tests need the downloaded models (run the app once, or `real_manifest_downloads` below) or are slow, so they are `#[ignore]`d. Run each by name:

```sh
cargo test --lib <name> -- --ignored --nocapture
```

| Test | What it checks |
|---|---|
| `fixtures_end_to_end` | Indexes the real files in `tests/fixtures` and checks that an exact filename, a keyword, a meaning-only query ("team dinner" finds `IMG_4821.jpg`), a phrase from page 12 of a PDF (reported as page 12) and phrases spoken in an audio clip and a video (with timestamps) each find the right file in the top 3. |
| `end_to_end_search` | A small generated corpus through the whole pipeline. Set `VAULT_TEST_IMAGE` to a cat photo to add an image check. |
| `watcher_battery_and_restart_end_to_end` | Folder watcher: new, renamed and deleted files, ignored folders, battery pause and resume, changes made while closed. |
| `transcribes_wav_and_m4a` | Whisper on speech made with macOS `say`. |
| `matches_model_card_reference` | Embedding scores match the model card's reference values. |
| `real_manifest_downloads` | Downloads every model file and checks its SHA256 (about 690 MB). |
| `search_latency_10k_files` | Search speed on a 10,000-file index. Run in release mode: `cargo test --release --lib search_latency_10k_files -- --ignored --nocapture` |

The fixtures, their sources and licences are listed in [`tests/fixtures/README.md`](tests/fixtures/README.md).

CI (`.github/workflows/ci.yml`) runs `npm run build`, `cargo test` and `cargo clippy` on macOS for every pull request. Ignored tests don't run in CI.
