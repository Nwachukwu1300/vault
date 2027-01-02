<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/vault-logo-horizontal-white.svg">
    <img src="docs/brand/vault-logo-horizontal-artifact.svg" alt="Vault" width="300">
  </picture>
</h1>

**Find any file by describing what's inside it.**

Type *"team dinner"* and get the photo called `IMG_4821.jpg`.<br>
Type *"the clause about late fees"* and land on page 12 of the contract.<br>
Type *"when Priya mentioned ramen"* and jump to 12:34 in the recording.

[![Latest release](https://img.shields.io/github/v/release/Nwachukwu1300/vault?label=download&color=3B1A6B)](https://github.com/Nwachukwu1300/vault/releases/latest)
[![CI](https://github.com/Nwachukwu1300/vault/actions/workflows/ci.yml/badge.svg)](https://github.com/Nwachukwu1300/vault/actions/workflows/ci.yml)
![macOS 13.4+ on Apple Silicon](https://img.shields.io/badge/macOS-13.4%2B%20%C2%B7%20Apple%20Silicon-black?logo=apple)
![100% on-device](https://img.shields.io/badge/AI-100%25%20on--device-3B1A6B)
[![MIT licence](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/search-dark.png">
  <img src="docs/screenshots/search-light.png" alt="Vault searching for 'team dinner': a photo, page 12 of a PDF, a moment in a recording and a video all match" width="860">
</picture>

<sub>The real app, searching sample files.</sub>

</div>

---

## Why Vault

Finder search only knows file names. You don't remember file names. You remember **what was in the file**.

| | |
|---|---|
| 🔍 **Search by meaning** | Describe it in your own words. Vault matches the idea, not just the letters, so "team dinner" finds a photo of people eating together even with no words in common. |
| 🖼️ **Sees your photos** | Images are matched by what they show. No tags, no captions, no albums. |
| 🔤 **Reads scans and screenshots** | Text inside photos, screenshots and scanned PDFs is read on device with Apple's built-in OCR, so it's searchable like any document. |
| 🎙️ **Hears your recordings** | Audio and video are transcribed on your Mac, and results jump to the exact moment something was said. |
| 📄 **Knows the page** | PDF results tell you which page matched, not just which file. |
| 🗂️ **Stacks versions** | `report_v2.docx`, `report_final.docx` and a stray copy show up as one result, newest first, with the others a click away. |
| 🔒 **Nothing leaves your Mac** | No account, no API key, no cloud, no telemetry. After a one-time model download it works with Wi-Fi off. |
| ⚡ **Fast and always current** | Results while you type (151 to 164 ms on a 10,000-file index). A folder watcher picks up new, changed and deleted files on its own. |
| 🔋 **Laptop friendly** | Indexing pauses on battery and uses half your cores, so your Mac stays quiet and responsive. |

**Understands:** PDF · Word (DOCX, DOC) · RTF · ODT · PowerPoint (PPTX) · Excel (XLSX) · EPUB · Pages, Keynote and Numbers (first page) · HTML · plain text, Markdown, CSV, JSON and code · JPEG · PNG · WebP · HEIC · GIF · TIFF · BMP · camera RAW (DNG, CR2, NEF) · MP3 · WAV · M4A (including HE-AAC) · AAC · FLAC · Ogg Vorbis · AIFF · MP4 · MOV

## Install

> **Requires** a Mac with Apple Silicon (M1 or newer) and macOS 13.4 Ventura or later.

### 1. Download and install

1. Download `Vault.dmg` from the [latest release](https://github.com/Nwachukwu1300/vault/releases/latest).
2. Open the `.dmg` and drag **Vault** into **Applications**.
3. Eject the Vault disk image in Finder.

### 2. Open it the first time

macOS blocks Vault the first time you open it (see [why](#why-macos-warns-you)). You let it through once, and after that it opens like any other app.

**macOS 15 Sequoia and later**

1. Double-click **Vault** in Applications. macOS says it *could not verify* that Vault is free of malware. Click **Done** (not Move to Trash).
2. Open **System Settings → Privacy & Security** and scroll down to **Security**. You'll see *"Vault" was blocked to protect your Mac*.
3. Click **Open Anyway** and confirm with your password or Touch ID.
4. In the dialog that appears, click **Open Anyway** again. Vault starts.

If **Open Anyway** isn't there, double-click Vault once more and go straight back to Privacy & Security: the button only shows for about an hour after macOS blocks the app.

**macOS 13 Ventura and 14 Sonoma**

1. In Applications, Control-click (or right-click) **Vault** and choose **Open**.
2. Click **Open** in the dialog. Vault starts.

The Sequoia steps above work on these versions too.

<details>
<summary>Prefer the terminal?</summary>

This removes the "downloaded from the internet" flag, so macOS opens Vault without asking. It does the same as the steps above:

```sh
xattr -dr com.apple.quarantine /Applications/Vault.app
```
</details>

#### Why macOS warns you

macOS only trusts apps that are signed and notarized with a paid Apple Developer certificate. Vault isn't, so Gatekeeper can't vouch for who made it. The warning is about the missing signature, not about anything macOS found in the app. Everything Vault runs is in this repo, the release `.dmg` is built by GitHub Actions from a tagged commit ([`release.yml`](.github/workflows/release.yml)), and you can build it yourself with the [Development](#development) steps.

### 3. First run: setting up Vault

1. **Choose folders to index.** Click **Add Folder** for each folder you want searchable (× removes one), then click **Get Started**.
2. **Download search models.** Click **Download**. This is a one-time download of about 690 MB. **Cancel** stops it, and **Resume download** picks up where it left off. After this Vault works with Wi-Fi off.
3. **Ready to index your files.** Vault counts your documents, images, audio and videos and shows the estimated time and the index size on disk. Click **Start Indexing**.
4. **Indexing.** Documents become searchable first, then photos, then audio and video. You can search straight away; until indexing finishes, results say *Still indexing, results may be incomplete*. Big jobs show a progress bar with a **Pause** button. Keep Vault open while it works. If your folders hold nothing Vault can read, it says **No supported files found**.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/estimate-dark.png">
  <img src="docs/screenshots/estimate-light.png" alt="Vault's indexing estimate: file counts by type, estimated time and index size" width="640">
</picture>
</div>

### 4. Using Vault

- **Search** by describing what's inside a file: "team dinner", "invoice from the plumber", "where we talked about the kiln". Narrow it down with **All Files, Images, Videos, Audio** and **Documents** in the sidebar.
- **Keys:** **↑ / ↓** move through results, **Enter** opens the file, **⌘ Enter** reveals it in Finder, **Esc** clears the search. The preview panel also has **Open** and **Reveal in Finder** buttons.
- PDF results tell you the page that matched, and audio and video results the moment it was said.
- **Versions and copies** of one file are stacked into one result led by the newest. Click **3 versions** (or **Duplicate ×2**) to see the rest. If Vault got it wrong, select a file and choose **Not a version of the others**, or stack a lone file with another through **Group with…** in the preview panel.
- **Staying current:** while Vault is open it picks up new, changed and deleted files on its own. Changes made while it was closed are caught up the next time you open it.
- **Settings** (the gear at the top right):
  - **Pause indexing on battery** (on by default) waits until you plug in.
  - **Re-index files** clears the index and builds it again.
  - **Reset Vault** clears your settings and index. Your files are never touched. To change which folders Vault searches, use **Reset Vault** and pick them again.

## How it works

```mermaid
flowchart TB
    subgraph IDX["Indexing: in the background, on your Mac"]
        direction LR
        F["📁 Your folders"] --> X{"Extract"}
        X -->|"PDF pages, DOCX, text"| C["Text chunks"]
        X -->|"Audio, video"| W["Whisper transcript"] --> C
        X -->|"Photos"| E["EmbeddingGemma 2"]
        C --> E
        E --> DB[("LanceDB")]
    end
    subgraph SRCH["Searching: as you type"]
        direction LR
        Q["⌨️ Your query"] --> N["Filename"] & K["Keyword"] & M["Meaning"] --> R["Rank fusion"] --> OUT["Results with<br/>page or timestamp"]
    end
    IDX --> SRCH
```

1. **Extract.** PDFs are read page by page, PowerPoint by slide, Excel by sheet and EPUB by chapter, other documents (Word, RTF, ODT, HTML, and plain text such as TXT, Markdown, CSV, JSON, logs and code) as text, and audio and video are transcribed by Whisper with timestamps.
2. **Embed.** Text is split into chunks of about 450 tokens that never span two PDF pages. Each chunk, and each photo, becomes a 768-number "meaning vector" from [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) running on your CPU. Text and images share the same space, so words can match pictures.
3. **Store.** Everything lives in a local [LanceDB](https://lancedb.com) database: one table of files and one of chunks, with vectors and a full-text index.
4. **Search.** Every query runs three searches at once (file name, keywords and meaning) and merges them with [Reciprocal Rank Fusion](https://plg.uwaterloo.ca/~gvcormac/cormacksigir09-rrf.pdf). An exact file name always comes first.
5. **Stay in sync.** A folder watcher updates the index within seconds of a change, and a catch-up pass on launch handles anything that changed while Vault was closed.

### Built with

| Layer | Tech |
|---|---|
| App shell | [Tauri 2](https://tauri.app) (Rust) |
| Interface | React, TypeScript, Tailwind CSS |
| Embeddings | EmbeddingGemma 2, q8 ONNX via [`ort`](https://ort.pyke.io) (ONNX Runtime, CPU) |
| Transcription | [whisper.cpp](https://github.com/ggml-org/whisper.cpp) via `whisper-rs` (Metal), audio decoded by `symphonia` |
| Database | LanceDB: vector search plus BM25 full-text search |
| PDF text | `pdf-extract`, run in a separate helper process |

The full architecture is in [`docs/context.md`](docs/context.md), the build history in [`docs/stages.md`](docs/stages.md), and the reasoning behind every choice in [`docs/decisions.md`](docs/decisions.md).

## Search quality

Measured on 191 public files and 104 queries with known answers (details in [`tests/eval`](tests/eval/README.md)):

- **Files:** books as text, HTML and DOCX, USGS fact sheets, photos, scans, CSV and JSON, recordings and videos.
- **The test:** a query counts only if Vault returns the right file. When the query names one, the result must also be on the right PDF page or jump to the right moment in a recording.
- **Run on:** an M1 MacBook with 8 GB of RAM.

| Queries | Count | Recall@1 | Recall@5 | MRR | Median latency |
|---|---|---|---|---|---|
| Rare words (keyword) | 20 | 0.80 | 0.95 | 0.88 | 83 ms |
| Described in other words (meaning) | 29 | 0.62 | 0.86 | 0.74 | 90 ms |
| Part of the file name | 11 | 0.45 | 1.00 | 0.73 | 79 ms |
| What a photo shows | 16 | 0.00 | 0.19 | 0.12 | 84 ms |
| Text in a scan (OCR) | 8 | 1.00 | 1.00 | 1.00 | 88 ms |
| The right PDF page | 11 | 0.82 | 0.82 | 0.82 | 90 ms |
| The right moment in audio or video | 9 | 0.78 | 0.89 | 0.81 | 90 ms |
| **All** | **104** | **0.61** | **0.80** | **0.71** | **86 ms** |

Recall@k is the share of queries whose answer is in the top k results. MRR (mean reciprocal rank) averages 1/rank, so 1.0 means always first.

Two weak spots stand out:

- **Photos rank low**: only 3 of 16 reach the top 5, and 4 miss the top 10. Text files match a query by both keyword and meaning, so they outrank images, which can only match by meaning.
- **File names with underscores** (`chamber_music.docx`) don't count as an exact match for "chamber music", so a file whose contents mention those words can come first.

Run it yourself with `bash tests/eval/fetch.sh`, then `cargo test --release --lib eval_search_quality -- --ignored --nocapture` in `src-tauri`.

## Privacy

Vault makes exactly one kind of network request: downloading its model files from Hugging Face on first launch. Each URL is pinned to a fixed commit and every file is checked against a SHA256 hash. After that, indexing and search never touch the network. Your files, the index and your searches stay in `~/Library/Application Support/com.vault.app`. **Reset** in Settings deletes the index and settings (your files are never touched).

## Development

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

<details open>
<summary><b>Roadmap</b></summary>

Planned work, in order. Each item names the files it touches so it can be picked up on its own.

**Next up**

1. [x] **OCR for images and scanned PDFs.** Scanned PDFs fail today, the scanned pages of partly scanned PDFs are skipped silently, and words inside photos and screenshots can't be searched. Run Apple's built-in Vision OCR (`VNRecognizeTextRequest`) through the `objc2-vision` crate or a small Swift helper, called the way `sips` is for HEIC, and store the found text as chunks next to the image vector. *Touches:* `extract.rs` (`pdf_pages`, the `needs_ocr` flag), `indexer.rs` (`embed_file`), `Cargo.toml`, a scanned PDF and a photo of text in `tests/fixtures`.
2. [x] **Plain text formats.** CSV, JSON, logs, TeX, Org, YAML and code are all plain text but aren't indexed. Add them to the `txt` and `md` branch, and strip tags from HTML with `quick_xml`. *Touches:* `extract.rs` (`document_text`), `files.rs` (`categorize_file`).
3. [x] **More photo and audio formats.** Convert GIF, TIFF, BMP and camera RAW (DNG, CR2, NEF) through `sips`, as HEIC already is. Turn on symphonia's `flac`, `ogg` and `aiff` features, and fall back to `/usr/bin/afconvert` when symphonia can't decode a file, such as ALAC. HE-AAC turned out to decode in symphonia as its AAC core layer. *Touches:* `files.rs`, `embedding.rs` (`load_rgb`), `transcription.rs` (`decode_mono_16k`), `Cargo.toml`.
4. [x] **Clearer install steps for an unsigned app.** Vault stays unsigned (no paid Apple Developer account), so the README walks through opening it on macOS 15 and on 13/14, keeps the `xattr` Terminal command as the fast option, explains why macOS shows the warning, and adds a first-run guide and a short "Using Vault" section. *Touches:* `README.md`.

**Stand out**

5. [x] **Version stacks.** `report_v2.docx` and `report_final.docx` are one result, newest first, with a control to see the other versions. Files stack when their names match with words like v2, final and draft stripped, they sit in the same or a nearby folder, and their mean chunk vectors or words agree; identical content hashes always stack and get an "exact duplicate" label, and the user can split or merge stacks by hand. Grouping runs at search time over the candidates, so nothing new is stored and no reindex is needed. *Touches:* new `versions.rs`, `search.rs`, `database.rs` (`chunk_contents`), `lib.rs` (`link_versions`, `version_links` in the config), `SearchResults.tsx`, `PreviewPanel.tsx`, `MainContent.tsx`, `types.ts`.
6. [x] **Search quality eval with published numbers.** 191 public files (downloaded and checked against SHA256 hashes by `tests/eval/fetch.sh`) and 104 queries with their expected file, page and moment. The ignored `eval_search_quality` test reports Recall@1, Recall@5, MRR and median latency per kind of query, published under [Search quality](#search-quality). *Touches:* `tests/eval` (sources, licences, queries, fetch script), `search.rs`, `database.rs` (`all_chunks`, test only), `README.md`.

**Later**

7. [x] **More office formats.**
   - **DOC, RTF and ODT:** macOS's `textutil` converts them, in a child process.
   - **PPTX, XLSX and EPUB:** read straight from the zip, in document order, with the slide, sheet or chapter number in the `page` field. Sheet names are kept, and the preview panel says "Slide 7", "Sheet 2" or "Chapter 3".
   - **Pages, Keynote and Numbers:** iWork '09 files are read through their preview PDF. Newer files only carry a JPEG of the first page, so only page 1 is searchable (read with OCR).

   *Touches:* `extract.rs`, `files.rs`, `PreviewPanel.tsx`.
8. [ ] **Videos with no speech.** Screen recordings and silent clips fail with "No speech found". Take a frame every few seconds with AVFoundation's `AVAssetImageGenerator`, embed it with the vision model and store it with its `start_ms`; a smaller first step is one thumbnail per video with `qlmanage`. *Touches:* `extract.rs`, `indexer.rs` (`embed_file`), `embedding.rs` (embed an image from memory), `Cargo.toml`.
9. [ ] **Load models from a folder.** Without internet on first launch Vault can't start. Add a button that imports model files copied from a USB stick and checks them against the SHA256 values in `models::MANIFEST`. *Touches:* `models.rs`, `lib.rs` (a new command), `ModelDownload.tsx`.

**Launch**

10. [ ] **Demo and launch.** Record a 30 second demo, then post a Show HN and launch on Product Hunt, explaining the PDF helper process and the hybrid search. *Touches:* `README.md` (the demo at the top), `docs/`.

</details>

<details>
<summary><b>Releasing</b></summary>

1. Bump `version` in `src-tauri/tauri.conf.json` (and `package.json` and `Cargo.toml`, to match) and commit it to `main`.
2. Tag and push: `git tag v0.3.0 && git push origin v0.3.0`. The tag must be `v` plus that version, or the workflow stops.
3. `.github/workflows/release.yml` builds the app on GitHub's Apple Silicon runner and attaches `Vault.dmg` to a **draft** release (about 40 minutes).
4. Check the draft on the Releases page, then click **Publish**.

Releases are ad-hoc signed, not notarized. Adding the `APPLE_*` secrets listed in `release.yml` would make macOS open Vault with no warning at all.
</details>

## The logo

<img src="docs/brand/vault-construction.gif" alt="The Vault mark being constructed: a V with a keyhole cut from its centre, drawn on a 9:8 grid" width="360">

A V with a keyhole cut through it, built on a 9:8 grid. The full animation, the construction drawing and every logo file are in [`docs/brand`](docs/brand) ([watch the video](docs/brand/vault-keyhole-symbol-poster-clean.mp4)).

## Licence

[MIT](LICENSE). The AI models are downloaded from their publishers and come with their own licences: see the [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) and [Whisper](https://github.com/openai/whisper) pages.
