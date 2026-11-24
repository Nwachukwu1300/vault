# Vault: build stages

The original Stages 1 to 4 built the app shell, onboarding, the folder scanner and a cloud-based indexer (Gemini embeddings). The local-first rework replaced that with the twelve phases below. All are done; each is one or more commits on `rework/local-first`.

| Phase | Goal | What was built | Commit |
|---|---|---|---|
| 1. Foundations | Current LanceDB and Arrow, safe schema changes | LanceDB 0.41, Arrow 58. `schema_version` in `config.json`; an older index is cleared on start and the user is offered a rebuild. | `f02ffa3` |
| 2. Local embedding model | No cloud embeddings | EmbeddingGemma 2 q8 ONNX via `ort`, CPU only. Text and image embeddings in one 768-dim space, prompts from the model card. | `ac616d8` |
| 3. Model download | Weights not bundled in the installer | `models.rs`: pinned URLs, progress events, resume, retry, SHA256 check, cancel. Commands `get_model_status`, `download_models`, `cancel_model_download`. | `0b0b8fc` |
| 4. Transcription without user installs | No `whisper-cli` or ffmpeg on the user's Mac | `whisper-rs` linked in, `symphonia` decoding, `rubato` resampling, bounded memory. No sidecar binaries. | `39ed987`, `8acab12` |
| 5. Extraction and chunking | Text with positions, chunks that fit the model | `extract.rs` (PDF per page, DOCX via `quick-xml`, TXT/MD, transcripts with times), `chunker.rs` (about 450 tokens, 15% overlap). PDFs parsed in a timed helper process. | `971a95f`, `99b1a2e` |
| 6. Two-table schema | Many vectors per file, stored text | `files` and `chunks` tables, full-text indexes, mtime plus SHA256 skip rules, one write per file, compaction after each run, escaped filters. | `8982b8b` |
| 7. Hybrid search | Search that exists and is fast | `search` command: filename, BM25 and vector search in parallel, Reciprocal Rank Fusion, exact filename first, snippets with page or time. `open_file`, `reveal_in_finder`. | `61dab89` |
| 8. Search UI | Use search from the app | Debounced search with a stale-response guard, category filters, keyboard navigation, preview panel. 10k-file latency benchmark (151 to 164 ms medians). | `1c56411` |
| 9. Onboarding without a key | No API key anywhere | Welcome, folders, model download, estimate (local time and index size), indexing. Documents first so the first search comes early. | `4668df2` |
| 10. Folder watcher | Index stays fresh | 2 s debounced watcher: add, update, delete, rename without re-embedding. Launch reconcile. Shared skip rules in `files.rs`. "Index up to date" / "Indexing N files". | `4668df2`, `971e985` |
| 11. Laptop friendly | Doesn't drain the battery or freeze the UI | Pause on battery (default on), half the cores for inference, resume after restart via the launch reconcile. | `5c4e85c` |
| 12. Tests and docs | Proof and documentation | `tests/fixtures` (real PDF, DOCX, MD, JPEG, M4A, MP4), real-model test `search::tests::fixtures_end_to_end`, rewritten docs, `README.md`. | Phase 12 commit |

## Known gaps

- **OCR:** scanned PDF pages and text in images are not read yet. Pages without a text layer are skipped, and a PDF with no text at all is recorded as failed with "No text found (needs OCR)".
- **Ask feature:** answering questions over the index (with an optional API key) is out of scope for this rework.
- **Windows:** macOS only for now (`pmset`, `sips` and the app data paths are macOS specific).
- **HE-AAC audio** isn't decoded by symphonia; such files are recorded as failed.
