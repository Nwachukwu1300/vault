# Search quality

Measured on 191 public files and 104 queries with known answers (details in [`tests/eval`](../tests/eval/README.md)):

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
