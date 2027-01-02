# Search quality eval

About 200 public files and about 100 queries, used to measure how well Vault finds things. The numbers are published in [`docs/search-quality.md`](../../docs/search-quality.md).

## Run it

```sh
bash tests/eval/fetch.sh     # downloads ~155 MB into tests/eval/files (not committed)
cd src-tauri
cargo test --release --lib eval_search_quality -- --ignored --nocapture
```

The models must be installed (run the app once). The first run indexes everything into `files/.index`, which takes a while because of the audio and video. After that, runs only search. Set `VAULT_EVAL_DUMP=/some/file.txt` to write every indexed chunk out, with its page and time. That is how the page and time answers below were found.

## Files

`sources.tsv` lists every file:

- where it is saved
- its URL
- its SHA256
- its licence
- the copy made from it

`fetch.sh` refuses a file whose bytes changed ("source changed"). If that happens, re-check the queries that point at it and update the hash.

| Folder | Count | What | Source and licence |
|---|---|---|---|
| `texts/` | 52 | Poems, stories and essays as plain text, with the Gutenberg licence text stripped | Project Gutenberg, public domain in the USA |
| `html/` | 13 | Poetry books as Gutenberg's HTML | Project Gutenberg |
| `docs/` | 12 | Poems and stories converted to DOCX with `textutil` | Project Gutenberg |
| `pdfs/` | 30 | USGS fact sheets (two near-identical "3D Elevation Program" summaries on purpose) | USGS, public domain |
| `photos/` | 36 | Wildlife, landscapes, space, people at work (1280 px thumbnails) | Wikimedia Commons, public domain |
| `scans/` | 7 | A telegram, newspapers, a menu, a broadside, a poster, a patent drawing (read by OCR) | Wikimedia Commons, public domain |
| `data/` | 16 | CSV series and their `datapackage.json` | github.com/datasets, ODC-PDDL or CC-BY-4.0 |
| `notes/` | 4 | Markdown lists | sindresorhus/awesome*, CC0 |
| `audio/` | 16 | Poems and short stories read aloud | LibriVox, public domain |
| `video/` | 5 | NASA ScienceCasts episodes | NASA, public domain |

`.raw/` holds the Gutenberg originals the `.txt` and `.docx` copies are made from. Vault skips hidden folders, so it doesn't index them twice.

## Queries

`queries.tsv` has one query per line, with these columns:

- the query
- the expected file
- the expected page, or `-`
- the expected moment as `m:ss`, or `-`
- its kind

A query is answered at rank N when the Nth result (or a file stacked inside it) is the expected file. It must also be on the expected page, and its chunk must span the expected moment, when the query names those. Ranks past 10 count as misses.

| Kind | What it tests |
|---|---|
| keyword | Rare words that appear in the file (names, coined words, exact lines) |
| meaning | A description of the content with none of its distinctive words |
| filename | Part of the file name |
| photo | What a photo shows, in plain words |
| ocr | Words that exist only as pixels in a scan |
| page | A passage in a PDF; the result must point at its page |
| timestamp | Something said in a recording; the result must jump to that moment |

Recall@k is the share of queries answered in the top k. MRR is the mean of 1/rank (0 for a miss). Latency is the median time of one `search` call on a warm index, from query text to ranked results.

The moments were read from Vault's own transcripts, so `timestamp` measures whether search lands on the right part of a recording, not how accurate Whisper is.
