# How Vault works

1. **Extract.** PDFs are read page by page, PowerPoint by slide, Excel by sheet and EPUB by chapter, other documents (Word, RTF, ODT, HTML, and plain text such as TXT, Markdown, CSV, JSON, logs and code) as text, and audio and video are transcribed by Whisper with timestamps.
2. **Embed.** Text is split into chunks of about 450 tokens that never span two PDF pages. Each chunk, and each photo, becomes a 768-number "meaning vector" from [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) running on your CPU. Text and images share the same space, so words can match pictures.
3. **Store.** Everything lives in a local [LanceDB](https://lancedb.com) database: one table of files and one of chunks, with vectors and a full-text index.
4. **Search.** Every query runs three searches at once (file name, keywords and meaning) and merges them with [Reciprocal Rank Fusion](https://plg.uwaterloo.ca/~gvcormac/cormacksigir09-rrf.pdf). An exact file name always comes first.
5. **Stay in sync.** A folder watcher updates the index within seconds of a change, and a catch-up pass on launch handles anything that changed while Vault was closed.

## Built with

| Layer | Tech |
|---|---|
| App shell | [Tauri 2](https://tauri.app) (Rust) |
| Interface | React, TypeScript, Tailwind CSS |
| Embeddings | EmbeddingGemma 2, q8 ONNX via [`ort`](https://ort.pyke.io) (ONNX Runtime, CPU) |
| Transcription | [whisper.cpp](https://github.com/ggml-org/whisper.cpp) via `whisper-rs` (Metal), audio decoded by `symphonia` |
| Database | LanceDB: vector search plus BM25 full-text search |
| PDF text | `pdf-extract`, run in a separate helper process |

The full architecture is in [`context.md`](context.md), the build history in [`stages.md`](stages.md), and the reasoning behind every choice in [`decisions.md`](decisions.md).
