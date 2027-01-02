<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/vault-logo-horizontal-white.svg">
    <img src="docs/brand/vault-logo-horizontal-artifact.svg" alt="Vault" width="300">
  </picture>
</h1>

### Find any file by describing what's inside it.

Private, on-device search for your Mac.

<a href="https://github.com/Nwachukwu1300/vault/releases/latest/download/Vault.dmg">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/download-dark.svg">
    <img src="docs/readme/download-light.svg" alt="Download Vault for Mac" width="260">
  </picture>
</a>

<sub>Free · Apple Silicon (M1 or newer) · macOS 13.4+</sub><br>
<sub>macOS blocks the first launch. <a href="#install">Here's how to open it.</a></sub>

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme/hero-dark.webp">
  <img src="docs/readme/hero-light.webp" alt="Vault searching for 'team dinner': a photo, a PDF, a moment in a recording and a video all match" width="100%">
</picture>

<sub>The real app, searching sample files.</sub>

[![Latest release](https://img.shields.io/github/v/release/Nwachukwu1300/vault?label=release&color=3B1A6B)](https://github.com/Nwachukwu1300/vault/releases/latest)
[![CI](https://github.com/Nwachukwu1300/vault/actions/workflows/ci.yml/badge.svg)](https://github.com/Nwachukwu1300/vault/actions/workflows/ci.yml)
[![MIT licence](https://img.shields.io/badge/licence-MIT-3B1A6B)](LICENSE)

</div>

## You remember what was in it, not what it was called

| You type | Vault opens |
|---|---|
| *the clause about late fees* | the contract, on **page 12** |
| *when Priya mentioned ramen* | the recording, at **12:34** |
| *invoice from the plumber* | the scan you never renamed |

- **Searches by meaning.** Describe it in your own words. They don't have to match the words in the file.
- **Reads scans and screenshots.** Text inside images and scanned PDFs is searchable.
- **Hears your recordings.** Audio and video are transcribed on your Mac, and results jump to the moment something was said.
- **Stacks versions.** `report_v2.docx` and `report_final.docx` show up as one result, newest first.
- **Keeps up by itself.** New, changed and deleted files are picked up while Vault is open. Indexing pauses on battery.

<details>
<summary><b>Every file type Vault reads</b></summary>

| | |
|---|---|
| **Documents** | PDF, Word (DOCX, DOC), RTF, ODT, PowerPoint (PPTX), Excel (XLSX), EPUB, HTML, plain text, Markdown, CSV, JSON and code. Pages, Keynote and Numbers: first page. |
| **Photos** | JPEG, PNG, WebP, HEIC, GIF, TIFF, BMP, camera RAW (DNG, CR2, NEF) |
| **Audio and video** | MP3, WAV, M4A, AAC, FLAC, Ogg Vorbis, AIFF, MP4, MOV (by what is said in them) |

</details>

## How it works

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme/how-it-works-dark.svg">
  <img src="docs/readme/how-it-works-light.svg" alt="Documents, scans, photos and recordings flow into Vault on your Mac. Each search checks file name, keyword and meaning together, and answers with the file plus its page or moment." width="100%">
</picture>

Vault reads your files in the background and stores what they mean in a database on your Mac. Every search looks at file names, keywords and meaning at once, then merges the three into one list. [See the details](docs/how-it-works.md).

On a test of 104 searches over 191 public files, the right answer was in the top 5 for 80% of them, in a median of 86 ms on an M1 with 8 GB of RAM. Finding photos by what they show is the weakest part. [Read the full results](docs/search-quality.md).

## Install

1. **[Download Vault.dmg](https://github.com/Nwachukwu1300/vault/releases/latest/download/Vault.dmg)**, open it and drag **Vault** into **Applications**.
2. Open Vault. macOS says it could not verify the app. Click **Done**.
3. Go to **System Settings → Privacy & Security**, scroll down, click **Open Anyway** and confirm. You only do this once.

macOS shows this warning because Vault isn't signed with Apple's paid developer certificate. [Read why, and how to check the app yourself](docs/install.md#why-macos-warns-you).

On first launch, choose your folders and let Vault download its AI models (about 690 MB, once). The [full guide](docs/install.md) covers setup, keyboard shortcuts and settings.

## Private by design

No account, no cloud, no tracking. Vault makes one kind of network request: downloading its AI models from Hugging Face on first launch, each checked against a known SHA256 hash. After that, indexing and search never touch the network.

Your index and settings stay in `~/Library/Application Support/com.vault.app`. **Reset Vault** in Settings deletes them and never touches your files.

## More

[Install and use](docs/install.md) · [How it works](docs/how-it-works.md) · [Search quality](docs/search-quality.md) · [Build it yourself](CONTRIBUTING.md) · [Roadmap](docs/roadmap.md) · [The logo](docs/brand/README.md)

Built with [Tauri](https://tauri.app), React, [LanceDB](https://lancedb.com), [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) and [whisper.cpp](https://github.com/ggml-org/whisper.cpp).

## Licence

[MIT](LICENSE). The AI models come with their own licences: see [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) and [Whisper](https://github.com/openai/whisper).
