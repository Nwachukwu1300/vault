# Decisions

Short records of choices made during the local first rework. Newest at the bottom.

## Schema versioning: wipe, don't migrate (Phase 1)

- `config.json` stores a `schema_version`. If it is older than `SCHEMA_VERSION` in `lib.rs`, `init_database` deletes the index and the existing scan and estimate flow rebuilds it. The index is a cache of the user's files, so rebuilding is always possible and migrations aren't worth their code.
- LanceDB went from 0.5 to 0.41 and Arrow from 51 to 58.

## Embedding runtime: ONNX Runtime via `ort` (Phase 2)

- **Model:** `google/embeddinggemma-2` (Apache 2.0). Text, images, video and audio share one 768-dim space, so a text query can match a photo directly.
- **Export:** `onnx-community/embeddinggemma-2-ONNX`. It ships separate graphs: `model` (text, which also takes the media features), `vision_encoder` and `audio_encoder`.
- **Runtime:** `ort = 2.0.0-rc.15` (ONNX Runtime 1.31), CPU only. `candle` and a `llama.cpp` sidecar weren't needed because a working official ONNX export exists.
- **No CoreML:** measured on an M-series Mac in a release build, the CoreML provider took 10.5 s for the first image and 119 s for the second (it recompiles for each input shape). CPU took 6 s and 5 s at budget 280. CoreML also rejects the text model's empty media inputs. `ort` turns on ONNX Runtime's auto device policy by default, which quietly picks CoreML on macOS, so sessions set `AutoDevicePolicy::PreferCPU` explicitly.
- **Vision token budget 140** (the model allows 70 to 1120, default 280). Cats example scores on CPU:

  | Budget | 2nd image | cats / speech / turtle |
  |---|---|---|
  | 280 | 5.1 s | 0.744 / 0.460 / 0.497 |
  | 140 | 2.1 s | 0.742 / 0.481 / 0.519 |
  | 70 | 1.0 s | 0.754 / 0.479 / 0.520 |

  140 keeps a clear margin and is the model's own default for video frames. It's a single constant (`MAX_SOFT_TOKENS`) if photo quality needs more.
- **Verified:** the text reference (Mars doc) scores 0.853 here against 0.854 on the card.
- **Quantization:** q8 (`*_quantized.onnx`). Text is 314 MB and vision 195 MB, with 0.9997 worst-case similarity to fp32 per the export's card. q4 loses more (0.975). fp16 isn't used because the base model card warns it produces NaNs.
- **Prompts:** these come from the model card. Queries use `task: search result | query: {q}`. Documents use `title: {file name} | text: {chunk}`. Images take no prefix.
- **Image preprocessing:** reimplemented in Rust from transformers.js `Gemma4ImageProcessor`:
  - aspect-preserving resize to sides that are multiples of 48 px, within the patch budget (budget x 9 patches)
  - rescale to 0..1, with no mean/std normalization
  - cut into 16x16 patches in HWC order, with (col, row) position ids padded with -1
  - the text model then gets `<|image>` + N x `<|image|>` + `<image|>`, where N = patches / 9
  - resizing uses Catmull-Rom (bicubic); the reference uses PIL bicubic, so scores can differ slightly
- **HEIC:** the `image` crate can't decode it, so HEIC files are converted with macOS's built-in `/usr/bin/sips` first. This only works on macOS.
- **Audio encoder:** not used. Audio and video go through Whisper, and the transcript is embedded as text. That keeps timestamps for snippets, avoids a 340 MB download, and gets past the audio encoder's short input window.

## Model download (Phase 3)

- **Not bundled:** weights (about 690 MB: EmbeddingGemma 2 q8 text and vision graphs, tokenizer, Whisper base) are downloaded on first launch into `~/Library/Application Support/com.vault.app/models`, so the installer stays small.
- **Pinned:** every URL in `models::MANIFEST` names a Hugging Face commit, so the SHA256 values stay valid if the repos change.
- **Robust:** each file streams into `<name>.part`, resumes with an HTTP Range request (a server that ignores Range sends the whole file and it starts over), retries 3 times with backoff, and is renamed into place only after its SHA256 matches. A bad checksum deletes the partial file. Cancel is a flag checked between chunks.
- **No scripts:** there are no model fetch scripts for developers either; dev builds use the same in-app download.

## Transcription: whisper-rs + symphonia, no sidecars (Phase 4)

- **Whisper** is linked in through `whisper-rs 0.16` (whisper.cpp, Metal), with the `ggml-base.bin` model from the models dir. This replaces the rework doc's "bundle whisper-cli and ffmpeg as sidecars": there are no extra binaries to ship or sign, and no fetch script. Building needs `cmake`, which GitHub's macOS runners already have.
- **Decoding** is done by `symphonia 0.6` (wav, mp3, AAC in m4a/mp4/mov, FLAC, Ogg Vorbis, AIFF), with a mono downmix and `rubato 5` FFT resampling to 16 kHz. This replaces ffmpeg. Anything symphonia can't read (such as ALAC) falls back to macOS `afconvert` (see roadmap item 3 below).
- **Bounded memory:** audio is resampled to 16 kHz in 30-second blocks while decoding, transcription stops at 2 hours of audio, and sample rates outside 8 to 192 kHz (or changing mid-stream) are rejected. Before this, a long or malformed file could use gigabytes of RAM.
- **Whisper is loaded per file, not cached.** A context kept alive until exit makes ggml's Metal teardown abort (`GGML_ASSERT` in `ggml-metal-device.m`), which would crash the app on quit. Loading takes well under a second, so it's small next to transcription.
- **Verified:** speech made with macOS `say` was transcribed word for word from both WAV (44.1 kHz) and AAC/m4a, with segment timestamps.

## Extraction and chunking (Phase 5)

- **PDF text:** `pdf-extract 0.12`, one segment per page so results can say "page 4". A page with no text layer marks the file `needs_ocr` (OCR comes later). PDFs over 200 MB are skipped, because pdf-extract loads the whole file into memory.
- **PDF helper process:** pdf-extract can loop, overflow its stack or balloon on a crafted PDF, and the size cap doesn't bound the decompressed size. So the app re-runs its own binary with `--extract-pdf <path>` as a one-shot child that prints the pages as JSON. A crash, or a hang past 60 seconds, fails that one file; the child is killed. This replaced an earlier blocking-thread version, which caught panics but not stack overflows or hangs. Known limit: no memory cap (macOS ignores `RLIMIT_AS`), so a memory bomb is only stopped by the timeout.
- **Chunks:** about 450 tokens, measured with the embedding model's own tokenizer, with 15% overlap. Text is split at paragraphs first, then sentences, then words, so a chunk never cuts a sentence unless the sentence alone is too long. A chunk never spans two PDF pages, so a hit always reports the right page; this was caught by the end-to-end test, where two short pages merged and a page-2 match said page 1. Transcript chunks do span segments, and keep the timestamps from their first to their last segment.
- **Until Phase 6:** the indexer embeds only the first chunk per file, because the old one-row-per-file table can't hold more.
- **Build:** dependencies are compiled without debug info (`[profile.dev.package."*"] debug = false`). With it, the debug cache reached 25 GB, and linking stalled for 20+ minutes on a USB drive.

## Two-table index (Phase 6)

- **`files`:** one row per file, holding size, mtime, SHA256 content hash, status (`indexed`/`failed`) and the error. Failed files are kept, so they can be shown later and aren't retried until the file changes. **`chunks`:** one row per chunk, with its text, page, timestamps and a 768-dim vector. An image is a single chunk with empty text and its image vector.
- **Skip rules:** a file is skipped if its mtime is unchanged. If the mtime changed but the hash didn't, only the mtime is updated (`touch`).
- **Writes:** each file deletes its old chunks, adds the new ones in one batch, then upserts its `files` row (`merge_insert` on `file_path`). Chunks are written first, so a crash in between just redoes the file next run.
- **Instead of a 64-chunk write buffer:** each file is one write, and after every indexing run `finish_batch` compacts the tables (`optimize`) and rebuilds the full-text indexes on `chunks.text` and `files.file_name`. That gets the same end state, few large fragments, without carrying a cross-file buffer that a stop or crash could lose.
- **Filters:** every SQL filter value goes through `sql_str()`, which doubles single quotes. Tested with quotes, accents and CJK characters in paths.

## Hybrid search (Phases 7 and 8)

- **Three lists in parallel:** full-text search over `files.file_name`, BM25 over `chunks.text`, and vector search over `chunks.vector`. Each list fetches 4x the requested limit so type filtering and grouping by file still leave enough results.
- **Fusion:** Reciprocal Rank Fusion with k = 60 (the standard value), counting each file once per list at its best rank. RRF needs no score calibration between BM25 and cosine distances, which aren't comparable.
- **Exact filename first:** a query equal to a file's name, with or without its extension and ignoring case, always ranks that file first.
- **Vector index threshold:** an ANN index is built only once `chunks` reaches 100,000 rows, following LanceDB's guidance; below that a flat scan is fast enough and exact.
- **Latency:** a release-build benchmark on 10,000 files (80,000 chunks, just under the threshold, so the slowest flat-scan case) measured 151 to 164 ms medians against the 300 ms target (`search::tests::search_latency_10k_files`).
- **Snippets** are HTML-escaped with matches in `<mark>`, and the UI renders them as React text instead of `innerHTML`.
- **Stale responses:** the search bar debounces at 200 ms and ignores any response that isn't for the latest query, so results never flash out of order.

## Onboarding and estimate without a key (Phase 9)

- Flow: Welcome, folders, model download, estimate, indexing. The Gemini key step and its commands are gone; "reset" still clears a key saved by older versions from the keychain.
- The estimate shows local indexing time and index size on disk, from fixed per-type rates in `scan_folders` (about 3 s per document or image, 5 s per MB of media). They are rough by design.
- The keyword index is rebuilt each time a category finishes (documents, then images, then media), so documents are keyword-searchable before slow media is done.

## Folder watcher and reconcile (Phase 10)

- `notify-debouncer-full`, 2 s debounce. New and changed files are queued (the normal mtime and hash skip rules apply), deleted files lose their rows, and a rename re-points the rows without re-embedding. A rename to or from a type Vault doesn't index counts as a delete or a new file.
- On launch, `Indexer::reconcile` queues every file whose stored mtime doesn't match and removes rows for files that are gone, so changes made while the app was closed are caught.
- Skip rules and file types live once in `files.rs`. The chosen folder itself is never skipped, even if its name is on the skip list.
- **Real paths:** macOS reports events by real path, so a folder chosen through a symlink (for example `/var` to `/private/var`) had every change ignored. `files::roots` resolves the chosen folders once, and the scan, stored rows and watcher all use that form.
- **One rebuild at a time:** the indexer and watcher could run `finish_batch` at once and lose a full-text index rebuild, leaving new files out of keyword search. `finish_batch` is now serialized with a lock.

## Laptop friendly indexing (Phase 11)

- **Pause on battery**, on by default. Power comes from `pmset -g batt` every 30 s and when indexing starts; a failed read counts as AC so indexing never gets stuck. Only battery pauses resume automatically, so a manual pause survives plugging in, and pressing Resume while on battery sticks until the Mac is next plugged in.
- **Threads:** ONNX and Whisper use half the cores, and ONNX threads sleep instead of spinning when idle. This replaced the idea of a separate job limit: one file at a time already bounds the work.
- **Resume after restart** comes from the launch reconcile (every file without a matching stored mtime is queued again) instead of a persisted queue file, so there is no second source of truth to keep in sync.

## Tests and fixtures (Phase 12)

- **Fixtures** live in `tests/fixtures` at the repo root, about 260 KB in total. All are generated with macOS tools (`cupsfilter`, `textutil`, `say`) and ffmpeg, except the photo, which is a public-domain NIH image. Sources and commands are in `tests/fixtures/README.md`. The PDF is made by a real PDF writer rather than our hand-written `test_pdf`, so a real-world layout is exercised.
- **Location:** the real-model test is an ignored unit test inside the crate (`search::tests::fixtures_end_to_end`), not a file in `src-tauri/tests/`. In an integration test the library is built without `cfg(test)`, so PDF parsing would spawn `current_exe()`, which is the test binary, as the helper and fail. The helper itself is covered by `src-tauri/tests/pdf_helper.rs`. It is ignored by default because it needs the downloaded models.
- **Fair queries:** none of the text fixtures contain "team" or "dinner", so the photo can only match "team dinner" by meaning. The README is left out of the indexed copy because it names the files and phrases.
- **Assertions:** each query must put its file in the top 3 (the exact filename query must be first), with `page == Some(12)` for the PDF phrase and a `start_ms` for the transcript phrases.

## OCR with Apple Vision (roadmap item 1)

- **Vision, not Tesseract or a model download.** `VNRecognizeTextRequest` is built into macOS, runs on device, handles many languages and needs no extra download, so the app stays offline and the 690 MB model download doesn't grow. It's called from Rust through `objc2-vision`, the same `objc2` family Tauri already uses, so there's no Swift helper to build.
- **OCR runs in a helper process too.** Rendering a hostile PDF (CoreGraphics) or decoding a hostile image (ImageIO) is as risky as parsing a PDF, so `--ocr <path>` (an image, 30 s timeout) and `--ocr <path> <pages>` (PDF pages, 30 s plus 5 s per page) run in a child process that is killed on timeout. Only pages with no text layer are OCR'd, up to 300 per file. If OCR fails, the pages that have text still index.
- **Images:** ImageIO reads JPEG, PNG, WebP, HEIC, GIF, TIFF, BMP and camera RAW directly. The picture vector stays chunk 0 and OCR text is chunked and embedded after it, so search needs no changes. Lines below 0.5 confidence are dropped, and a result with fewer than 4 letters or digits is treated as noise (a sign in the background of a photo).
- **Upgrade:** `SCHEMA_VERSION` 4. An index at version 3 isn't wiped. `force_reindex` marks only images and PDFs as out of date (mtime 0, empty hash), so the launch catch-up re-reads them while documents, audio and video (the slow part) are kept. Old chunks stay searchable until each file is redone.

## Plain text formats (roadmap item 2)

- **10 MB cap.** Plain-text folders are where logs, data dumps and lock files live. A 10 MB file is about 5,000 chunks, minutes of CPU embedding, so bigger ones fail with "Text file too large to index" instead of stalling the queue. Lock files and minified `.js` and `.css` are skipped outright as machine output. If users ask, index the first part of a big file instead.
- **Binary and UTF-16 checks.** A NUL byte in the first 8 KB means the file isn't text (a binary file with a `.log` name, or a `.ts` video). A UTF-16 byte-order mark is checked first, because old Windows Notepad files are full of NUL bytes and would otherwise be rejected or read as garbage.
- **Lenient `quick_xml` for HTML, not `textutil`.** `quick_xml` is already used for DOCX. `textutil` loads HTML through WebKit, which is slow and heavier than a parser for files from anywhere. Real HTML is rarely valid XML, so end-tag checks are off, a bare `&` is allowed and a parse error keeps the text read so far.
- **Filter by category on the backend.** The frontend sends `category` ("documents", "images", ...) and `files::extensions` turns it into extensions, so the extension lists live only in `files.rs` and new formats show up under the Documents filter with no frontend change.
- **No schema bump.** The launch catch-up queues every file that isn't stored yet, so newly supported files are indexed on the next launch.

## More photo and audio formats (roadmap item 3)

- **Photos through sips.** The `image` crate reads JPEG, PNG and WebP. HEIC, GIF, TIFF, BMP and camera RAW (DNG, CR2, NEF) go through `/usr/bin/sips`, already used for HEIC, which converts them to a temporary JPEG with macOS's own decoders (RAW through the system RAW engine, GIF as its first frame). No new dependency, and a bad file crashes `sips`, not Vault. OCR needed no change, since ImageIO reads all of these.
- **Audio: symphonia first, afconvert as the fallback.** symphonia's `flac`, `ogg`, `vorbis` and `aiff` features cover those formats in-process. When symphonia can't read a file at all (ALAC has no decoder there; HE-AAC decodes as its AAC core layer, which loses the high band but is enough for speech), `transcription::decode_audio` runs `/usr/bin/afconvert` to make a 16 kHz mono WAV and decodes that. afconvert has no length limit, so it is watched while it runs and killed if its WAV passes the 2 hour cap (about 230 MB) or it takes over 5 minutes: a huge or crafted file can't fill the disk or hold the queue. Known limit: a fallback file over 2 hours fails instead of indexing its first 2 hours. Ogg Opus isn't decoded by either.
- **Upgrade:** `SCHEMA_VERSION` 5. Files with new extensions were never indexed, so the launch catch-up finds them on its own. Audio that failed before (such as ALAC) was stored as failed and would never be retried, so `force_reindex(.., failed_only: true)` marks only failed `aac m4a mp4 mov` rows as out of date. Working audio and video are not transcribed again.

## Version stacks (roadmap item 5)

- **Grouped at search time, not stored.** Grouping runs over the candidates search already fetched (`limit * 4` per list), so there's no schema change, no `SCHEMA_VERSION` bump and no reindex. Versions of one document share words and meaning, so they almost always come back together. Known limit: a version that doesn't match the query at all isn't shown in the stack. If that matters, store a name key per file and look siblings up by it.
- **Name first, then content.** Content alone would stack any two files on one topic, and names alone would stack every `notes.txt`. So a name match (version words stripped, nonempty) in a nearby folder (two steps at most) makes a candidate pair, and the contents have to agree: cosine of the summed chunk vectors ≥ 0.90, or word Jaccard ≥ 0.5. The summed vector points the same way as the mean, and it's computed only for files in candidate pairs, so a whole-file vector didn't need storing. Dates and plain numbers aren't stripped, so `IMG_4821` and `IMG_4822`, and monthly reports, stay apart.
- **Exact duplicates ignore names and folders.** The same content hash is the same bytes, so those always stack and are labelled "Exact duplicate".
- **Manual splits and merges live in the config**, as path pairs (`version_links`), not in LanceDB: there are only a handful, and the config already has a read and write path. A newer link for the same pair replaces the older one. Known limit: renaming a file drops its links; rewrite them in `move_path` if that bites.
- **Newest leads.** The stack takes the rank of its best-matching member but shows the newest file, since that's usually the one you want to open.

## Search quality eval (roadmap item 6)

- **Public files, downloaded, not committed.** Real files test real extraction (Gutenberg's HTML, USGS PDF layouts, LibriVox recordings, Commons photos), and every one has a clear licence. They come to 155 MB, so `sources.tsv` pins each by URL and SHA256 and `fetch.sh` fails loudly if a source changes. Wikimedia throttles bulk downloads of original photos, so photos come as its standard 1280 px thumbnails, which is still more than the vision model uses.
- **Strict hits.** A query names its file, and its page or moment when that's the point. A result on the right file but the wrong page counts as a miss, because jumping to the page is a feature Vault claims.
- **Moments come from Vault's own transcripts.** No independent transcriber runs on this Mac. The expected moment is the middle of a chunk that no other chunk overlaps, so the check measures whether search lands on the right stretch of a recording, not Whisper's accuracy.
- **Measure, don't gate.** The test asserts nothing about the scores. It needs the downloads and the models, so it can't run in CI, and a threshold would get loosened the first time it failed. The numbers go in the README instead.
- **No search changes in this item.** The weak spots it found (photos ranked below text, underscores in file names) are left for a later change, so these numbers describe the search as it shipped.

## More office formats (roadmap item 7)

- **textutil for DOC, RTF and ODT, not a Rust parser.** macOS already ships a converter for all three, so there's no new dependency. It runs as a child process with a timeout, so a crafted file can hang or crash `textutil` but not Vault. The input format is pinned from the extension (`-format doc`). Left to sniff, `textutil` opens HTML renamed to `.doc` with WebKit, which can fetch remote images, so indexing a file could reveal your IP address to whoever made it.
- **PPTX, XLSX and EPUB read straight from the zip** with `zip` and `quick_xml`, which DOCX already used. Order comes from the main part and its `.rels` (or the EPUB spine), not file names: PowerPoint keeps `slide1.xml` as the name of a slide that was moved to the end.
- **The position goes in `page`.** Slide, sheet and chapter numbers reuse the existing page field, so search, the chunker and the index need no change. The preview panel picks the word ("Slide", "Sheet", "Chapter") from the file type.
- **Size limits that hold for crafted files.** These formats are zips from anywhere, and a few kilobytes can inflate to gigabytes. There are four limits:
  - **Per part:** each part is capped at 50 MB unpacked. The read itself is capped too, since a zip's declared size can lie.
  - **Per document:** a whole document may unpack at most 200 MB, so a deck listing one huge slide a thousand times stops early. Bytes from a refused part count too. Parts and chapters listed twice (by path) are read once.
  - **Text:** a document's text stops at the 10 MB plain-text limit, checked cell by cell in spreadsheets, where many cells can point at one huge shared string.
  - **Child processes:** `textutil` and the PDF helper have their output capped as it arrives, and are killed past it. Their stderr is drained separately, so a chatty child can't stall.

  DOCX now goes through the same checks.
- **iWork: first page only for newer files.** Since 2013, Pages, Keynote and Numbers store text in Apple's private binary format. The only readable content is `preview.jpg` (page 1), so that gets OCR. iWork '09 files still carry `QuickLook/Preview.pdf` and are read in full. Exporting through the apps with AppleScript would read everything, but needs the apps installed and an Automation permission, so it was left out.
- **`.key` is also a common name for private keys.** A PEM key isn't a zip, so it fails as "Not a valid KEY" without being read into the index.
- **No schema bump.** Files with the new extensions were never stored, so the launch catch-up indexes them on its own.

## Distribution (unsigned for now)

- **GitHub Releases, not the App Store.** The App Store sandbox conflicts with watching any chosen folder, re-running the app as the PDF helper, and calling `pmset` and `sips`.
- **Ad-hoc signed, not notarized** (`bundle.macOS.signingIdentity: "-"`), so there's no $99 Apple Developer fee yet. Testers clear Apple's "could not verify" warning once with **Open Anyway** in Privacy & Security. With no signature at all, Apple Silicon Macs call a downloaded app "damaged" and offer no way past it. To notarize later, add the `APPLE_*` secrets listed in `release.yml`; nothing else changes.
- **Tag-driven drafts:** pushing `vX.Y.Z` builds on GitHub's macOS runner and attaches the `.dmg` to a draft release, so nothing goes public until it's published by hand. The workflow refuses a tag that doesn't match `version` in `tauri.conf.json`.
- **macOS 13.4 or later** (`bundle.macOS.minimumSystemVersion`): the prebuilt ONNX Runtime library is compiled for 13.4, so the app can't run on anything older. Without a value, Tauri builds for 10.13 and whisper.cpp fails to compile (`std::filesystem` needs 10.15). CI sets the same `MACOSX_DEPLOYMENT_TARGET` so this is caught on pull requests.
- **Apple Silicon only:** GitHub's `macos-latest` runner is arm64 and Vault hasn't been tested on Intel Macs.
- **Content security policy:** `default-src 'self' ipc: http://ipc.localhost`, so the window can only load the app's own files and talk to its backend. The frontend loads nothing external. `devCsp` is off so Vite's dev server keeps working.
- **Not yet:** auto-updates, Intel or universal builds, a Homebrew cask.
