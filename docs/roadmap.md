# Roadmap

Planned work, in order. Each item names the files it touches so it can be picked up on its own.

**Next up**

1. [x] **OCR for images and scanned PDFs.** Scanned PDFs fail today, the scanned pages of partly scanned PDFs are skipped silently, and words inside photos and screenshots can't be searched. Run Apple's built-in Vision OCR (`VNRecognizeTextRequest`) through the `objc2-vision` crate or a small Swift helper, called the way `sips` is for HEIC, and store the found text as chunks next to the image vector. *Touches:* `extract.rs` (`pdf_pages`, the `needs_ocr` flag), `indexer.rs` (`embed_file`), `Cargo.toml`, a scanned PDF and a photo of text in `tests/fixtures`.
2. [x] **Plain text formats.** CSV, JSON, logs, TeX, Org, YAML and code are all plain text but aren't indexed. Add them to the `txt` and `md` branch, and strip tags from HTML with `quick_xml`. *Touches:* `extract.rs` (`document_text`), `files.rs` (`categorize_file`).
3. [x] **More photo and audio formats.** Convert GIF, TIFF, BMP and camera RAW (DNG, CR2, NEF) through `sips`, as HEIC already is. Turn on symphonia's `flac`, `ogg` and `aiff` features, and fall back to `/usr/bin/afconvert` when symphonia can't decode a file, such as ALAC. HE-AAC turned out to decode in symphonia as its AAC core layer. *Touches:* `files.rs`, `embedding.rs` (`load_rgb`), `transcription.rs` (`decode_mono_16k`), `Cargo.toml`.
4. [x] **Clearer install steps for an unsigned app.** Vault stays unsigned (no paid Apple Developer account), so the README walks through opening it on macOS 15 and on 13/14, keeps the `xattr` Terminal command as the fast option, explains why macOS shows the warning, and adds a first-run guide and a short "Using Vault" section. *Touches:* `README.md`.

**Stand out**

5. [x] **Version stacks.** `report_v2.docx` and `report_final.docx` are one result, newest first, with a control to see the other versions. Files stack when their names match with words like v2, final and draft stripped, they sit in the same or a nearby folder, and their mean chunk vectors or words agree; identical content hashes always stack and get an "exact duplicate" label, and the user can split or merge stacks by hand. Grouping runs at search time over the candidates, so nothing new is stored and no reindex is needed. *Touches:* new `versions.rs`, `search.rs`, `database.rs` (`chunk_contents`), `lib.rs` (`link_versions`, `version_links` in the config), `SearchResults.tsx`, `PreviewPanel.tsx`, `MainContent.tsx`, `types.ts`.
6. [x] **Search quality eval with published numbers.** 191 public files (downloaded and checked against SHA256 hashes by `tests/eval/fetch.sh`) and 104 queries with their expected file, page and moment. The ignored `eval_search_quality` test reports Recall@1, Recall@5, MRR and median latency per kind of query, published under [Search quality](search-quality.md). *Touches:* `tests/eval` (sources, licences, queries, fetch script), `search.rs`, `database.rs` (`all_chunks`, test only), `README.md`.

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
