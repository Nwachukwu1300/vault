# Vault: project context

## What Vault is

Vault is a macOS desktop app that finds files by what is inside them. You describe a file in plain words and Vault finds it, even if you don't remember its name. A photo of people at a meal comes up for "team dinner" even when it is called `IMG_4821.jpg`. A phrase from page 12 of a PDF brings up that PDF, open at page 12. A sentence someone said in a voice memo brings up the memo at that moment.

Everything runs on the Mac. There is no API key and no cloud service. The only network use is a one-time model download on first launch; after that Vault works with WiFi off.

## Stack

- **App shell:** Tauri 2. Rust backend in `src-tauri/`, React + TypeScript + Tailwind frontend in `src/`.
- **Embeddings:** EmbeddingGemma 2 (Google, Apache 2.0), q8 ONNX export, run on the CPU with ONNX Runtime through the `ort` crate. Text and images share one 768-dimension vector space, so a text query can match a photo directly.
- **Transcription:** Whisper (`ggml-base.bin`) linked in through `whisper-rs` (whisper.cpp with Metal). Audio is decoded with `symphonia` and resampled with `rubato`; no ffmpeg.
- **Storage:** LanceDB, embedded, a folder on disk. Holds vectors and a full-text (BM25) index.
- **PDF text:** `pdf-extract`, run in a separate helper process.

## Where data lives

All under `~/Library/Application Support/com.vault.app/`:

- `models/`: downloaded model files (about 690 MB).
- `lancedb/`: the index.
- `config.json`: chosen folders, onboarding state, "pause on battery", and a schema version. If the stored schema version is older than the app's (`SCHEMA_VERSION` in `lib.rs`), the old index is deleted on start and the user is offered a rebuild.

## First run

1. **Welcome and folders** (`Onboarding.tsx`): the user picks one or more folders.
2. **Model download** (`ModelDownload.tsx`, `models.rs`): the files in `models::MANIFEST` are fetched from Hugging Face at pinned revisions. Each file downloads to a `.part` file, resumes with an HTTP range request after a failure, retries up to 3 times, and is checked against its SHA256 before it is renamed into place. The download can be cancelled and picked up later.
3. **Estimate** (`EstimateScreen.tsx`, `scan_folders` in `lib.rs`): file counts per type, a rough local indexing time and the index size on disk.
4. **Indexing**, then search.

## How a file is indexed

`files.rs` decides what is indexed: by extension (documents `pdf`, the office list `docx doc rtf odt pptx xlsx epub pages key numbers`, `html htm` and the plain-text list `TEXT_EXTENSIONS`: `txt md csv tsv json jsonl log tex org yaml yml toml ini` plus common code files, images `jpg jpeg png webp heic gif tif tiff bmp dng cr2 nef`, audio `mp3 wav m4a aac flac ogg oga aif aiff`, video `mp4 mov`), skipping hidden files, Office `~$` lock files, generated files (`package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `*.min.js`, `*.min.css`) and folders like `node_modules`. `files::extensions` gives the extensions of a sidebar category, which the `search` command uses for its filter. Chosen folders are resolved to real paths (`files::roots`) because macOS reports file events by real path.

The indexer (`indexer.rs`) works through a priority queue: documents first, then images, then audio and video, so the fast, common files become searchable first. For each file:

1. **Extract** (`extract.rs`):
   - PDF: one text segment per page. Parsed in a helper process (see below). Pages with no text layer (scans) are read with OCR (`ocr.rs`, Apple's Vision framework), also in a helper process, up to 300 pages per file. A PDF with no text even after OCR is recorded as failed with "No text found".
   - DOCX: text from `word/document.xml`.
   - DOC, RTF, ODT: `/usr/bin/textutil -convert txt -stdout` in a child process (`run_capped`, 60 s timeout, killed on drop). Over 10 MB of text fails.
   - PPTX: one segment per slide, `page` = slide number, in the order of `ppt/presentation.xml` resolved through its `.rels` (`ordered_parts`). Speaker notes aren't read.
   - XLSX: one segment per sheet, `page` = sheet number, starting `Sheet: <name>`, then a line per row with tab-separated cells (shared strings, inline strings, numbers, booleans; the values Excel saved, not formulas).
   - EPUB: one segment per readable spine document (`META-INF/container.xml`, then the OPF spine), each through `html_text`, numbered as chapters.
   - Pages, Keynote, Numbers: `QuickLook/Preview.pdf` through `pdf_pages` when present (iWork '09), otherwise `preview.jpg` through OCR as page 1. Zip parts are read through `zip_entry`, which refuses parts over 50 MB unpacked and stops a document past 200 MB unpacked in total. PPTX, XLSX and EPUB text stops at 10 MB (`check_text_budget`, and per cell in `sheet_rows`).
   - Plain text (`TEXT_EXTENSIONS`): read as text (`read_text`). Files over 10 MB fail with "Text file too large to index", a NUL byte in the first 8 KB fails with "Not a text file", and a UTF-16 byte-order mark is decoded as UTF-16; anything else is lossy UTF-8.
   - HTML: `read_text`, then `html_text` with a lenient `quick_xml` reader. Text in `script`, `style`, `noscript`, `template` and `svg` is dropped, block tags start a new line and HTML entities are resolved. On a parse error the text read so far is kept.
   - Audio and video: transcribed by Whisper into segments with start and end times (`transcription.rs`). Bounded to 2 hours and decoded in 30-second blocks so memory stays small.
   - Images: the image itself is embedded (chunk 0), and any text Vision OCR finds in it becomes normal text chunks after it, so words in screenshots and photos are searchable by keyword and meaning. Image OCR also runs in the helper process (`--ocr <path>`, 30 second timeout), since ImageIO decoding a crafted file carries the same risk as parsing a PDF.
2. **Chunk** (`chunker.rs`): about 450 tokens per chunk (measured with the model's tokenizer), 15% overlap, split at paragraphs, then sentences, then words. A chunk never spans two PDF pages, so a hit always reports the right page. Transcript chunks keep the time of their first segment.
3. **Embed** (`embedding.rs`): documents as `title: {file name} | text: {chunk}`, queries as `task: search result | query: {q}`, images through the vision encoder with a 140-token budget. HEIC, GIF, TIFF, BMP and camera RAW are converted to JPEG with macOS `sips` first (`SIPS_EXTENSIONS`).
4. **Store** (`database.rs`): the file's old chunks are deleted, the new chunks written in one batch, then the `files` row is upserted.

After a run (and at each category boundary, so documents are searchable before media finishes) `finish_batch` compacts the tables and rebuilds the full-text indexes. Only one `finish_batch` runs at a time.

Files whose modification time hasn't changed are skipped. If the time changed but the SHA256 content hash didn't, only the time is updated. Files that fail are stored with status `failed` and their error, and aren't retried until they change.

### The PDF helper process

PDFs come from anywhere and a crafted one can make a parser loop, overflow its stack or use huge amounts of memory. So the app re-runs its own binary with `--extract-pdf <path>` (`PDF_HELPER_ARG`, handled in `main.rs`). The child prints the pages as a JSON array and exits. If it crashes, or takes longer than 60 seconds, only that file fails; the child is killed and the app carries on. PDFs over 200 MB are skipped because pdf-extract loads the whole file. Inside unit tests the parse runs in-process instead, since the test binary can't act as the helper; `src-tauri/tests/pdf_helper.rs` tests the real helper.

## The index: two tables

**`files`**, one row per file:

| Column | Meaning |
|---|---|
| `file_id` | first 32 hex chars of SHA256 of the path |
| `file_path`, `file_name`, `file_type`, `extension` | where and what it is |
| `size_bytes`, `last_modified` | from the file system |
| `content_hash` | SHA256 of the contents |
| `indexed_at` | when it was indexed |
| `status`, `error` | `indexed` or `failed`, and why |

**`chunks`**, one row per chunk:

| Column | Meaning |
|---|---|
| `chunk_id`, `file_id`, `file_path`, `chunk_index` | which file and which piece |
| `text` | the chunk text (empty for an image's picture chunk) |
| `page` | PDF page, 1-based |
| `start_ms`, `end_ms` | position in audio or video |
| `vector` | 768 floats |

Full-text indexes cover `chunks.text` and `files.file_name`. A vector (ANN) index is only built once `chunks` has 100,000 rows; below that a flat scan is fast enough. Every value put into a SQL filter goes through `sql_str()`, which escapes quotes.

## Search

`search.rs` runs three searches at the same time:

1. **Filename:** full-text search over `files.file_name`.
2. **Keyword:** BM25 full-text search over `chunks.text`.
3. **Meaning:** the query is embedded and the nearest chunk vectors are found.

The three ranked lists are merged with Reciprocal Rank Fusion (each list adds `1 / (60 + rank)` to a file's score), one result per file. An exact filename match (with or without extension, ignoring case) always ranks first. Each result carries the best chunk's snippet with matching words in `<mark>` (HTML-escaped, rendered as React text), plus its page or timestamp, and `match_kind` says which lists found it (for example `keyword+semantic`). Results can be filtered by file type (the sidebar categories).

**Version stacks** (`versions.rs`): after fusion, the candidates are grouped. Identical `content_hash` always stacks. Otherwise two files stack when their `name_key` matches (lowercase stem with v2, final, draft, copy, `(1)` and the like stripped), their folders are at most two steps apart, and their contents agree (cosine of summed chunk vectors ≥ 0.90 or word Jaccard ≥ 0.5, from `database::chunk_contents`). The user's splits and merges (`version_links` in the config, written by the `link_versions` command) override both. Each stack is led by its newest file, takes the place of its best-ranked member, and carries the rest in `versions` (`same_content` marks exact duplicates). `limit` counts stacks.

On a 10,000-file index (80,000 chunks, flat vector scan) search takes 151 to 164 ms median in a release build, against a 300 ms target.

## Staying in sync

- **Watcher** (`watcher.rs`): notify events debounced for 2 seconds. New and changed files are queued, deleted files are removed from both tables, and renamed files have their rows re-pointed without re-embedding.
- **Launch catch-up** (`Indexer::reconcile` and `out_of_date` in `indexer.rs`): on start, every file whose stored modification time doesn't match is queued and rows for missing files are removed. This also resumes an indexing run that was interrupted by quitting, so no separate queue file is kept.

## Laptop friendly

- **Pause on battery** (on by default, in Settings): `power.rs` reads `pmset -g batt` every 30 seconds and when indexing starts. A failed read counts as AC power. Only battery pauses resume automatically, so a manual pause survives plugging in.
- Inference uses half the CPU cores (ONNX and Whisper), and idle ONNX threads sleep instead of spinning.

## Frontend

`src/App.tsx` switches between onboarding, model download, estimate and the main view. The main view has a sidebar of categories (`Sidebar.tsx`), a debounced search bar (`SearchBar.tsx`), results with snippets, page or time badges and expandable version stacks (`SearchResults.tsx`), a preview panel with Open, Reveal in Finder and the split and merge controls (`PreviewPanel.tsx`), and an indexing status in the header. Progress arrives as Tauri events from the indexer.
