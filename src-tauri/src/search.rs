//! Hybrid search: filename, keyword (BM25) and semantic (vector) results
//! merged with Reciprocal Rank Fusion, one result per file.

use crate::database::{ChunkHit, FileInfo, VectorDatabase};
use crate::embedding::Embedder;
use crate::versions::{self, VersionLink};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;

/// Standard RRF constant: damps the gap between rank 1 and rank 2.
const RRF_K: f32 = 60.0;
const SNIPPET_CHARS: usize = 200;
/// How far before the first match the snippet starts.
const SNIPPET_LEAD: usize = 60;

#[derive(Debug, Clone, Serialize)]
pub struct SearchResult {
    pub file_path: String,
    pub file_name: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub last_modified: i64,
    pub score: f32,
    /// "filename", "keyword", "semantic", or a mix like "keyword+semantic".
    pub match_kind: String,
    /// HTML-escaped text with matching words in `<mark>`; safe to render.
    pub snippet: String,
    pub page: Option<u32>,
    pub start_ms: Option<i64>,
    /// Other versions and copies of this file, newest first.
    pub versions: Vec<SearchResult>,
    /// A version with the same bytes as the file it is listed under.
    pub same_content: bool,
}

#[derive(Debug, Default)]
struct Fused {
    score: f32,
    exact_name: bool,
    by_name: bool,
    by_keyword: bool,
    by_vector: bool,
    best: Option<ChunkHit>,
}

pub async fn search(
    db: &VectorDatabase,
    embedder: Arc<Embedder>,
    query: &str,
    file_types: Option<&[String]>,
    links: &[VersionLink],
    limit: usize,
) -> Result<Vec<SearchResult>, String> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    // Candidates per list; extra room for type filtering and grouping.
    let pool = limit * 4;
    let q = query.to_string();
    let semantic = async {
        let vector = tokio::task::spawn_blocking(move || embedder.embed_query(&q))
            .await
            .map_err(|e| format!("Embedding task failed: {e}"))??;
        db.search_vector(&vector, pool).await
    };
    let (names, keyword, semantic) =
        tokio::join!(db.search_names(query, pool), db.search_text(query, pool), semantic);
    let (names, keyword, semantic) = (names?, keyword?, semantic?);

    let fused = fuse(query, &names, &keyword, &semantic);
    let ids: Vec<String> = fused.iter().map(|(id, _)| id.clone()).collect();
    let infos: HashMap<String, FileInfo> =
        db.files_by_id(&ids).await?.into_iter().map(|f| (f.file_id.clone(), f)).collect();

    let (files, mut fused): (Vec<FileInfo>, Vec<Option<Fused>>) = fused
        .into_iter()
        .filter_map(|(id, f)| infos.get(&id).map(|info| (info.clone(), Some(f))))
        .filter(|(info, _)| file_types.is_none_or(|t| t.iter().any(|t| t.eq_ignore_ascii_case(&info.file_type))))
        .unzip();

    // Versions of one document share words and meaning, so they are almost
    // always among the candidates. shortcut: a version that doesn't match the
    // query isn't stacked; store a name key per file if that matters.
    let pairs = versions::name_pairs(&files);
    let mut ids: Vec<String> = pairs.iter().flat_map(|&(a, b)| [files[a].file_id.clone(), files[b].file_id.clone()]).collect();
    ids.sort();
    ids.dedup();
    let contents = versions::contents(db.chunk_contents(&ids).await?);
    let stacks = versions::stacks(&files, &pairs, &contents, links);

    let mut result = |i: usize| fused[i].take().map(|f| to_result(files[i].clone(), f, query));
    Ok(stacks
        .into_iter()
        .take(limit)
        .filter_map(|stack| {
            let mut lead = result(stack[0])?;
            let hash = &files[stack[0]].content_hash;
            lead.versions = stack[1..]
                .iter()
                .filter_map(|&i| {
                    let mut r = result(i)?;
                    r.same_content = !hash.is_empty() && files[i].content_hash == *hash;
                    Some(r)
                })
                .collect();
            Some(lead)
        })
        .collect())
}

fn is_exact_name(query: &str, name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    name.eq_ignore_ascii_case(query) || stem.eq_ignore_ascii_case(query)
}

/// RRF over the three lists, grouped by file: a file's rank in a list is
/// where it first appears. Exact filename matches always come first.
fn fuse(query: &str, names: &[FileInfo], keyword: &[ChunkHit], semantic: &[ChunkHit]) -> Vec<(String, Fused)> {
    let mut by_file: HashMap<String, Fused> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    fn entry<'a>(by_file: &'a mut HashMap<String, Fused>, order: &mut Vec<String>, id: &str) -> &'a mut Fused {
        if !by_file.contains_key(id) {
            order.push(id.to_string());
        }
        by_file.entry(id.to_string()).or_default()
    }

    // Names: exact, then prefix, then shorter names first.
    let mut names: Vec<&FileInfo> = names.iter().collect();
    let q = query.to_lowercase();
    names.sort_by_key(|f| {
        let n = f.file_name.to_lowercase();
        (!is_exact_name(query, &f.file_name), !n.starts_with(&q), n.len())
    });
    for (rank, f) in names.iter().enumerate() {
        let e = entry(&mut by_file, &mut order, &f.file_id);
        e.score += 1.0 / (RRF_K + rank as f32 + 1.0);
        e.by_name = true;
        e.exact_name |= is_exact_name(query, &f.file_name);
    }

    for (list, is_keyword) in [(keyword, true), (semantic, false)] {
        let mut rank = 0;
        for hit in list {
            let e = entry(&mut by_file, &mut order, &hit.file_id);
            let seen = if is_keyword { e.by_keyword } else { e.by_vector };
            if seen {
                continue; // grouped: only a file's first chunk in a list counts
            }
            e.score += 1.0 / (RRF_K + rank as f32 + 1.0);
            rank += 1;
            if is_keyword {
                e.by_keyword = true;
            } else {
                e.by_vector = true;
            }
            // The keyword list runs first, so a file found by keyword shows
            // the chunk with the matched words.
            if e.best.is_none() {
                e.best = Some(hit.clone());
            }
        }
    }

    let mut out: Vec<(String, Fused)> =
        order.into_iter().filter_map(|id| by_file.remove(&id).map(|f| (id, f))).collect();
    out.sort_by(|a, b| b.1.exact_name.cmp(&a.1.exact_name).then(b.1.score.total_cmp(&a.1.score)));
    out
}

fn to_result(info: FileInfo, f: Fused, query: &str) -> SearchResult {
    let kinds: Vec<&str> = [(f.by_name, "filename"), (f.by_keyword, "keyword"), (f.by_vector, "semantic")]
        .into_iter()
        .filter_map(|(on, k)| on.then_some(k))
        .collect();
    let (snippet, page, start_ms) = match &f.best {
        Some(c) => (snippet(&c.text, query), c.page, c.start_ms),
        None => (String::new(), None, None),
    };
    SearchResult {
        file_path: info.file_path,
        file_name: info.file_name,
        file_type: info.file_type,
        size_bytes: info.size_bytes,
        last_modified: info.last_modified,
        score: f.score,
        match_kind: kinds.join("+"),
        snippet,
        page,
        start_ms,
        versions: Vec::new(),
        same_content: false,
    }
}

fn terms(query: &str) -> Vec<Vec<char>> {
    query
        .split_whitespace()
        .map(|t| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<Vec<_>>())
        .filter(|t| t.len() >= 2)
        .collect()
}

/// Length in chars of a whole-word term matching case-insensitively at
/// `chars[i..]` ("on" must not light up inside "Lisbon").
fn match_len(chars: &[char], i: usize, terms: &[Vec<char>]) -> Option<usize> {
    if i > 0 && chars[i - 1].is_alphanumeric() {
        return None;
    }
    terms
        .iter()
        .filter(|t| {
            chars.len() - i >= t.len()
                && chars.get(i + t.len()).is_none_or(|c| !c.is_alphanumeric())
                && chars[i..i + t.len()].iter().zip(t.iter()).all(|(a, b)| {
                let mut l = a.to_lowercase();
                l.next() == Some(*b) && l.next().is_none()
            })
        })
        .map(|t| t.len())
        .max()
}

fn escape_into(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        c if c.is_whitespace() => out.push(' '),
        c => out.push(c),
    }
}

/// ~200 chars around the first query term, HTML-escaped, terms in <mark>.
fn snippet(text: &str, query: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let terms = terms(query);
    let first = (0..chars.len()).find(|&i| match_len(&chars, i, &terms).is_some());
    let mut start = first.map_or(0, |i| i.saturating_sub(SNIPPET_LEAD));
    // Don't start mid-word.
    while start > 0 && start < chars.len() && !chars[start - 1].is_whitespace() {
        start -= 1;
        if first.is_some_and(|f| f - start > SNIPPET_LEAD + 20) {
            break;
        }
    }
    let end = (start + SNIPPET_CHARS).min(chars.len());

    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let mut i = start;
    while i < end {
        if let Some(n) = match_len(&chars, i, &terms) {
            out.push_str("<mark>");
            chars[i..i + n].iter().for_each(|&c| escape_into(&mut out, c));
            out.push_str("</mark>");
            i += n;
        } else {
            escape_into(&mut out, chars[i]);
            i += 1;
        }
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, name: &str) -> FileInfo {
        FileInfo {
            file_id: id.into(),
            file_path: format!("/d/{name}"),
            file_name: name.into(),
            file_type: "md".into(),
            size_bytes: 1,
            last_modified: 1,
            content_hash: id.into(),
        }
    }

    fn hit(id: &str, idx: u32, text: &str) -> ChunkHit {
        ChunkHit { file_id: id.into(), chunk_index: idx, text: text.into(), page: Some(idx + 1), start_ms: None }
    }

    #[test]
    fn exact_filename_beats_everything() {
        let names = [info("b", "budget-2023.md"), info("a", "budget.md")];
        let kw = [hit("c", 0, "budget"), hit("c", 1, "budget again")];
        let sem = [hit("c", 0, "budget")];
        let f = fuse("budget", &names, &kw, &sem);
        assert_eq!(f[0].0, "a");
        assert!(f[0].1.exact_name);
        // c is in two lists, b only in one, so c outranks b.
        assert_eq!(f[1].0, "c");
        assert_eq!(f[2].0, "b");
    }

    #[test]
    fn grouping_counts_each_file_once_per_list() {
        let kw = [hit("x", 0, "a"), hit("x", 1, "a"), hit("x", 2, "a"), hit("y", 0, "a")];
        let f = fuse("zzz", &[], &kw, &[]);
        assert_eq!(f.len(), 2);
        // y is the second file in the list, so rank 2, not rank 4.
        let y = &f.iter().find(|(id, _)| id == "y").unwrap().1;
        assert!((y.score - 1.0 / (RRF_K + 2.0)).abs() < 1e-6);
        // x keeps its first (best-ranked) chunk.
        assert_eq!(f[0].1.best.as_ref().unwrap().chunk_index, 0);
    }

    #[test]
    fn keyword_chunk_wins_snippet_over_semantic() {
        let sem = [hit("x", 5, "meaning")];
        let kw = [hit("x", 2, "word")];
        let f = fuse("q", &[], &kw, &sem);
        assert_eq!(f[0].1.best.as_ref().unwrap().chunk_index, 2);
        let r = to_result(info("x", "n.md"), f.into_iter().next().unwrap().1, "q");
        assert_eq!(r.match_kind, "keyword+semantic");
        assert_eq!(r.page, Some(3));
    }

    #[test]
    fn snippet_marks_terms_and_escapes_html() {
        let s = snippet("Notes: <script>alert(1)</script> the Budget & plan", "budget plan");
        assert_eq!(s, "Notes: &lt;script&gt;alert(1)&lt;/script&gt; the <mark>Budget</mark> &amp; <mark>plan</mark>");
    }

    #[test]
    fn snippet_windows_long_text_at_word_boundary() {
        let text = format!("{} needle {}", "word ".repeat(100), "tail ".repeat(100));
        let s = snippet(&text, "needle");
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert!(s.contains("<mark>needle</mark>"));
        assert!(s.trim_start_matches('…').starts_with("word"), "{s}");
        assert!(s.chars().count() < SNIPPET_CHARS + 40);
    }

    /// Index `folder` with the real models into a database at `db_dir`.
    async fn index_folder(folder: &std::path::Path, db_dir: &std::path::Path) -> (Arc<VectorDatabase>, Arc<Embedder>) {
        let db = Arc::new(VectorDatabase::open(db_dir.to_path_buf()).await.unwrap());
        let embedder = Arc::new(Embedder::load(&crate::models::models_dir()).unwrap());
        let mut indexer = crate::indexer::Indexer::new(db.clone(), embedder.clone());
        indexer.reconcile(&[folder.to_string_lossy().into_owned()]).await.unwrap();
        let mut rx = indexer.start();
        while let Some(p) = rx.recv().await {
            assert!(p.last_error.is_none(), "{:?}", p.last_error);
            if !p.is_indexing {
                break;
            }
        }
        (db, embedder)
    }

    async fn print_search(db: Arc<VectorDatabase>, embedder: Arc<Embedder>, q: &str) -> Vec<SearchResult> {
        let start = std::time::Instant::now();
        let r = search(&db, embedder, q, None, &[], 10).await.unwrap();
        println!("{q:?} ({:?}):", start.elapsed());
        for x in &r {
            println!(
                "  {} [{}] p{:?} t{:?} {:.4} {}",
                x.file_name, x.match_kind, x.page, x.start_ms, x.score, x.snippet
            );
        }
        r
    }

    /// Phase 12: the committed files in tests/fixtures, indexed with the real
    /// models. Each query must put the right file in the top 3.
    /// Run with `cargo test --lib fixtures_end_to_end -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn fixtures_end_to_end() {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("fixtures");
        std::fs::create_dir(&folder).unwrap();
        // The README names the files and the query phrases, so it stays out.
        for entry in std::fs::read_dir(&fixtures).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap();
            if name != "README.md" {
                std::fs::copy(&path, folder.join(name)).unwrap();
            }
        }
        // Version stacks: an older edit nearby, and the same bytes under another name.
        let bike = std::fs::read_to_string(folder.join("bike_repair.md")).unwrap();
        let older = folder.join("old/bike_repair_v1.md");
        let copy = folder.join("archive/2023/notes_bike.md");
        for (path, text, secs) in [(&older, bike.replace("80 psi", "85 psi"), 1_600_000_000), (&copy, bike.clone(), 1_500_000_000)] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
        }
        let (db, embedder) = index_folder(&folder, &dir.path().join("db")).await;
        let run = |q: &'static str| print_search(db.clone(), embedder.clone(), q);
        // A file counts if its stack is in the top 3 (voice_memo.m4a and .ogg stack).
        let top3 = |r: &[SearchResult], name: &str| -> SearchResult {
            r.iter()
                .take(3)
                .flat_map(|x| std::iter::once(x).chain(&x.versions))
                .find(|x| x.file_name == name)
                .unwrap_or_else(|| panic!("{name} not in top 3"))
                .clone()
        };

        let r = run("garden_plan.docx").await;
        assert_eq!(r[0].file_name, "garden_plan.docx");
        assert!(r[0].match_kind.starts_with("filename"));

        let hit = top3(&run("derailleur").await, "bike_repair.md");
        assert!(hit.snippet.contains("<mark>derailleur</mark>"), "{}", hit.snippet);
        let stacked: Vec<(&str, bool)> = hit.versions.iter().map(|v| (v.file_name.as_str(), v.same_content)).collect();
        assert_eq!(stacked, [("bike_repair_v1.md", false), ("notes_bike.md", true)]);

        // No shared words: the photo has no text, so only its meaning matches.
        top3(&run("team dinner").await, "IMG_4821.jpg");

        let hit = top3(&run("copper weathervane").await, "lighthouse_log.pdf");
        assert_eq!(hit.page, Some(12));

        let hit = top3(&run("water the orchids").await, "voice_memo.m4a");
        assert!(hit.start_ms.is_some());
        let hit = top3(&run("glaze the blue vases").await, "pottery_clip.mp4");
        assert!(hit.start_ms.is_some());

        // OCR: words that exist only as pixels.
        let hit = top3(&run("saffron delivery van").await, "screenshot_0914.png");
        assert!(hit.snippet.contains("<mark>saffron</mark>"), "{}", hit.snippet);
        let hit = top3(&run("brass telescope").await, "scanned_letter.pdf");
        assert_eq!(hit.page, Some(2));

        // Plain text formats: html body text (not its script) and a csv row.
        let hit = top3(&run("Knead the dough").await, "cardamom_buns.html");
        assert!(hit.snippet.contains("<mark>Knead</mark>"), "{}", hit.snippet);
        // Semantic search always returns neighbours, so only a keyword hit would be wrong.
        let r = run("zephyrmarmot").await;
        assert!(!r.iter().any(|x| x.file_name == "cardamom_buns.html" && x.match_kind.contains("keyword")));
        let hit = top3(&run("Fennel & Thyme ceramic mugs").await, "orders.csv");
        assert!(hit.snippet.contains("<mark>ceramic</mark>"), "{}", hit.snippet);
    }

    /// Roadmap item 6: about 200 public files (fetched by tests/eval/fetch.sh)
    /// and the queries in tests/eval/queries.tsv. Prints Recall@1, Recall@5,
    /// MRR and median latency as Markdown for docs/search-quality.md. A hit must be the
    /// right file, on the right page and at the right moment when the query
    /// names them. The index is kept in files/.index, so re-runs only search.
    /// Set VAULT_EVAL_DUMP=<path> to write every chunk out for writing queries.
    /// Run with `cargo test --release --lib eval_search_quality -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn eval_search_quality() {
        let eval = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/eval");
        let files = eval.join("files");
        assert!(files.join("texts").is_dir(), "run tests/eval/fetch.sh first");

        // Like index_folder, but a public file that fails is reported, not fatal.
        let db = Arc::new(VectorDatabase::open(files.join(".index")).await.unwrap());
        let embedder = Arc::new(Embedder::load(&crate::models::models_dir()).unwrap());
        let mut indexer = crate::indexer::Indexer::new(db.clone(), embedder.clone());
        indexer.reconcile(&[files.to_string_lossy().into_owned()]).await.unwrap();
        let started = std::time::Instant::now();
        let mut rx = indexer.start();
        let mut errors = std::collections::BTreeSet::new();
        while let Some(p) = rx.recv().await {
            errors.extend(p.last_error);
            if !p.is_indexing {
                break;
            }
        }
        println!("Indexed {} files in {:?}. Errors: {errors:#?}", db.count().await.unwrap(), started.elapsed());

        let chunks = db.all_chunks().await.unwrap();
        if let Ok(path) = std::env::var("VAULT_EVAL_DUMP") {
            let out: String = chunks
                .iter()
                .map(|(file, page, start, end, text)| format!("=== {file} p{page:?} t{start:?}-{end:?}\n{text}\n"))
                .collect();
            std::fs::write(path, out).unwrap();
        }

        search(&db, embedder.clone(), "warm up", None, &[], 10).await.unwrap();
        let mut rows: Vec<(String, Option<usize>, std::time::Duration)> = Vec::new();
        let mut misses = Vec::new();
        let queries = std::fs::read_to_string(eval.join("queries.tsv")).unwrap();
        for line in queries.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let [q, expected, page, at, kind] = line.split('\t').collect::<Vec<_>>()[..] else {
                panic!("not 5 columns: {line}")
            };
            assert!(files.join(expected).is_file(), "{expected} is not in tests/eval/files");
            let page: Option<u32> = (page != "-").then(|| page.parse().unwrap());
            let at: Option<i64> = (at != "-").then(|| {
                let (m, s) = at.split_once(':').unwrap();
                (m.parse::<i64>().unwrap() * 60 + s.parse::<i64>().unwrap()) * 1000
            });
            let start = std::time::Instant::now();
            let r = search(&db, embedder.clone(), q, None, &[], 10).await.unwrap();
            let took = start.elapsed();
            let hit = |x: &SearchResult| {
                x.file_path.ends_with(&format!("/{expected}"))
                    && page.is_none_or(|p| x.page == Some(p))
                    && at.is_none_or(|t| {
                        chunks.iter().any(|(file, _, s, e, _)| {
                            *file == x.file_path && *s == x.start_ms && s.is_some_and(|s| s <= t) && e.is_some_and(|e| t <= e)
                        })
                    })
            };
            // A file inside a version stack counts at the stack's rank.
            let rank = r.iter().position(|x| std::iter::once(x).chain(&x.versions).any(hit)).map(|i| i + 1);
            if rank != Some(1) {
                let top = r.first().map_or(String::new(), |x| format!("{} p{:?} t{:?}", x.file_name, x.page, x.start_ms));
                misses.push(format!("| {kind} | {q} | {expected} | {} | {top} |", rank.map_or("-".into(), |r| r.to_string())));
            }
            rows.push((kind.to_string(), rank, took));
        }
        if rows.is_empty() {
            return;
        }

        let report = |name: &str, rows: Vec<&(String, Option<usize>, std::time::Duration)>| {
            let n = rows.len() as f32;
            let recall = |k: usize| rows.iter().filter(|r| r.1.is_some_and(|x| x <= k)).count() as f32 / n;
            let mrr = rows.iter().map(|r| r.1.map_or(0.0, |x| 1.0 / x as f32)).sum::<f32>() / n;
            let mut times: Vec<_> = rows.iter().map(|r| r.2).collect();
            times.sort();
            println!(
                "| {name} | {} | {:.2} | {:.2} | {:.2} | {} ms |",
                rows.len(),
                recall(1),
                recall(5),
                mrr,
                times[times.len() / 2].as_millis()
            );
        };
        println!("\n| Queries | Count | Recall@1 | Recall@5 | MRR | Median latency |\n|---|---|---|---|---|---|");
        let mut kinds: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        kinds.sort();
        kinds.dedup();
        for kind in kinds {
            report(kind, rows.iter().filter(|r| r.0 == kind).collect());
        }
        report("**All**", rows.iter().collect());
        println!("\nNot at rank 1:\n\n| Kind | Query | Expected | Rank | Top result |\n|---|---|---|---|---|");
        for m in &misses {
            println!("{m}");
        }
    }

    /// Full pipeline with the real models: index a folder, then search it.
    /// Run with `cargo test --release end_to_end -- --ignored --nocapture`.
    /// Set VAULT_TEST_IMAGE to a cat photo to include the image check.
    #[tokio::test]
    #[ignore]
    async fn end_to_end_search() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        std::fs::write(docs.join("groceries.txt"), "Buy eggs, spinach, oat milk and coffee beans on Saturday.").unwrap();
        std::fs::write(
            docs.join("trip.md"),
            "# Lisbon\n\nWe walked up to the castle at sunset and ate grilled sardines by the river.",
        )
        .unwrap();
        crate::test_pdf::write_test_pdf(
            &docs.join("report.pdf"),
            &["Quarterly revenue summary", "Zanzibar warehouse expansion approved"],
        );
        if let Ok(img) = std::env::var("VAULT_TEST_IMAGE") {
            std::fs::copy(img, docs.join("photo.jpg")).unwrap();
        }

        let (db, embedder) = index_folder(&docs, &dir.path().join("db")).await;
        let run = |q: &'static str| print_search(db.clone(), embedder.clone(), q);

        let r = run("trip").await;
        assert_eq!(r[0].file_name, "trip.md");
        assert!(r[0].match_kind.starts_with("filename"));

        let r = run("zanzibar").await;
        assert_eq!((r[0].file_name.as_str(), r[0].page), ("report.pdf", Some(2)));
        assert!(r[0].snippet.contains("<mark>Zanzibar</mark>"));

        // No shared words with the note: only the meaning matches.
        let r = run("seafood dinner on holiday in Portugal").await;
        assert_eq!(r[0].file_name, "trip.md");

        if std::env::var("VAULT_TEST_IMAGE").is_ok() {
            let r = run("cats sleeping").await;
            assert_eq!(r[0].file_name, "photo.jpg");
        }

        let r = search(&db, embedder.clone(), "eggs", Some(&["pdf".to_string()]), &[], 10).await.unwrap();
        assert!(r.iter().all(|x| x.file_type == "pdf"));
    }

    /// Phase 7 latency target: under 300ms on a 10,000 file index. 8 chunks
    /// per file gives 80k chunks, just under VECTOR_INDEX_MIN_ROWS, so the
    /// vector search is a flat scan: the slowest case. Needs the real model.
    /// Run with `cargo test --release search_latency -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn search_latency_10k_files() {
        use crate::database::{file_id, ChunkRow, FileRow, STATUS_INDEXED};
        use crate::embedding::VECTOR_DIMENSION;
        use std::time::{Duration, Instant};

        // xorshift: deterministic filler without a rand dependency.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(VectorDatabase::open(dir.path().join("db")).await.unwrap());
        let setup = Instant::now();
        for batch in 0..10 {
            let files: Vec<(FileRow, Vec<ChunkRow>)> = (batch * 1000..(batch + 1) * 1000)
                .map(|i| {
                    let path = format!("/bench/folder{}/note_{i}.md", i % 50);
                    let file = FileRow {
                        file_id: file_id(&path),
                        file_name: format!("note_{i}.md"),
                        file_path: path,
                        file_type: "md".into(),
                        extension: "md".into(),
                        size_bytes: 4096,
                        last_modified: 1,
                        content_hash: i.to_string(),
                        indexed_at: 1,
                        status: STATUS_INDEXED.into(),
                        error: None,
                    };
                    let chunks = (0..8)
                        .map(|c| {
                            // ~300 words from a 5,000 word vocabulary.
                            let text = (0..300).map(|_| format!("w{}", next() % 5000)).collect::<Vec<_>>().join(" ");
                            let mut vector: Vec<f32> =
                                (0..VECTOR_DIMENSION).map(|_| (next() % 2001) as f32 / 1000.0 - 1.0).collect();
                            let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
                            vector.iter_mut().for_each(|x| *x /= norm);
                            ChunkRow { chunk_index: c, text, page: Some(c + 1), start_ms: None, end_ms: None, vector }
                        })
                        .collect();
                    (file, chunks)
                })
                .collect();
            db.bulk_insert(&files).await.unwrap();
        }
        db.finish_batch().await.unwrap();
        assert_eq!(db.count_chunks().await.unwrap(), 80_000);
        println!("setup: {:?}", setup.elapsed());

        let embedder = Arc::new(Embedder::load(&crate::models::models_dir()).unwrap());
        let start = Instant::now();
        embedder.embed_query("warm up").unwrap();
        println!("first embed (warm-up): {:?}", start.elapsed());

        let mut worst_median = Duration::ZERO;
        for q in ["note_4821", "w17 w423", "budget for the team offsite in lisbon"] {
            search(&db, embedder.clone(), q, None, &[], 30).await.unwrap(); // warm caches
            let mut times = Vec::new();
            for _ in 0..20 {
                let s = Instant::now();
                search(&db, embedder.clone(), q, None, &[], 30).await.unwrap();
                times.push(s.elapsed());
            }
            times.sort();
            println!("{q:?}: median {:?}, p95 {:?}", times[10], times[19]);
            worst_median = worst_median.max(times[10]);
        }
        assert!(worst_median < Duration::from_millis(300), "median {worst_median:?} over 300ms target");
    }

    #[test]
    fn snippet_marks_whole_words_only() {
        assert_eq!(
            snippet("Lisbon sardines on Sunday", "dinner on holiday in Portugal"),
            "Lisbon sardines <mark>on</mark> Sunday"
        );
        assert_eq!(snippet("plans, plan.", "plan"), "plans, <mark>plan</mark>.");
    }

    #[test]
    fn snippet_without_match_is_text_start() {
        assert_eq!(snippet("café menu", "zzz"), "café menu");
        assert_eq!(snippet("", "x"), "");
    }
}
