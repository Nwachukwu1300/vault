//! Version stacks: search results that are versions or copies of one
//! document (report_v2.docx, report_final.docx) are shown as one result.

use crate::database::FileInfo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Mean chunk vectors at least this close count as the same document.
const MIN_COSINE: f32 = 0.90;
/// Or at least this share of their words in common (Jaccard).
const MIN_WORD_OVERLAP: f32 = 0.5;
/// Same folder, parent and child, or sibling folders (Drafts/ and Final/).
const MAX_FOLDER_STEPS: usize = 2;
/// Name words that mark a version rather than a different document.
const VERSION_WORDS: [&str; 13] =
    ["v", "ver", "version", "rev", "final", "draft", "copy", "old", "new", "latest", "edited", "revised", "backup"];

/// A pair the user split (`together: false`) or merged (`true`) by hand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionLink {
    pub a: String,
    pub b: String,
    pub together: bool,
}

/// What two files' contents are compared by.
#[derive(Debug, Default)]
pub struct Content {
    /// Sum of the chunk vectors: same direction as their mean.
    vector: Vec<f32>,
    words: HashSet<String>,
}

/// Record a split or merge of `path` with each of `others`, replacing any
/// earlier link for the same pair.
pub fn set_links(links: &mut Vec<VersionLink>, path: &str, others: &[String], together: bool) {
    for other in others.iter().filter(|o| o.as_str() != path) {
        links.retain(|l| !((l.a == path && l.b == *other) || (l.a == *other && l.b == path)));
        links.push(VersionLink { a: path.to_string(), b: other.clone(), together });
    }
}

/// The file name with version words stripped: "Report_v2 (1).docx" and
/// "report final.docx" are both "report". Empty when nothing is left.
pub fn name_key(file_name: &str) -> String {
    let lower = file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem).to_lowercase();
    // Finder and browsers add " (1)" to a second download.
    let stem = match lower.strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
        Some((head, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => head,
        _ => lower.as_str(),
    };
    let mut kept: Vec<&str> = Vec::new();
    let mut after_version_word = false;
    for token in stem.split(|c: char| c.is_whitespace() || "_-.()[]".contains(c)).filter(|t| !t.is_empty()) {
        let is_number = token.chars().all(|c| c.is_ascii_digit());
        let tagged = |prefix: &str| {
            token.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        };
        let version_word = VERSION_WORDS.contains(&token) || tagged("v") || tagged("rev");
        if !(version_word || (is_number && after_version_word)) {
            kept.push(token);
        }
        after_version_word = version_word;
    }
    kept.join(" ")
}

/// Steps between the folders two paths are in.
fn folder_steps(a: &str, b: &str) -> usize {
    let dirs = |p: &str| -> Vec<String> {
        Path::new(p)
            .parent()
            .map(|d| d.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    };
    let (a, b) = (dirs(a), dirs(b));
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    a.len() + b.len() - 2 * common
}

/// Pairs (indexes into `files`) whose names and folders say they may be
/// versions of one document; their contents still have to agree.
pub fn name_pairs(files: &[FileInfo]) -> Vec<(usize, usize)> {
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let key = name_key(&f.file_name);
        if !key.is_empty() {
            by_key.entry(key).or_default().push(i);
        }
    }
    let mut pairs = Vec::new();
    for group in by_key.values() {
        for (n, &i) in group.iter().enumerate() {
            for &j in &group[n + 1..] {
                if folder_steps(&files[i].file_path, &files[j].file_path) <= MAX_FOLDER_STEPS {
                    pairs.push((i, j));
                }
            }
        }
    }
    pairs
}

/// Per file: summed vector and word set, from (file_id, text, vector) chunks.
pub fn contents(chunks: Vec<(String, String, Vec<f32>)>) -> HashMap<String, Content> {
    let mut out: HashMap<String, Content> = HashMap::new();
    for (id, text, vector) in chunks {
        let c = out.entry(id).or_default();
        if c.vector.is_empty() {
            c.vector = vector;
        } else {
            c.vector.iter_mut().zip(&vector).for_each(|(s, v)| *s += v);
        }
        c.words.extend(text.split(|ch: char| !ch.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase));
    }
    out
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norms = a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norms == 0.0 { 0.0 } else { dot / norms }
}

fn word_overlap(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    let union = a.union(b).count();
    if union == 0 { 0.0 } else { a.intersection(b).count() as f32 / union as f32 }
}

fn same_document(a: Option<&Content>, b: Option<&Content>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => cosine(&a.vector, &b.vector) >= MIN_COSINE || word_overlap(&a.words, &b.words) >= MIN_WORD_OVERLAP,
        _ => false,
    }
}

/// Group `files` (in rank order) into stacks of indexes. Each stack lists
/// the newest file first; stacks come in the order of their best-ranked
/// member. Identical bytes always stack, name pairs stack if their contents
/// agree, and the user's links override both.
pub fn stacks(
    files: &[FileInfo],
    name_pairs: &[(usize, usize)],
    contents: &HashMap<String, Content>,
    links: &[VersionLink],
) -> Vec<Vec<usize>> {
    let link = |i: usize, j: usize| {
        let (a, b) = (&files[i].file_path, &files[j].file_path);
        links.iter().find(|l| (l.a == *a && l.b == *b) || (l.a == *b && l.b == *a)).map(|l| l.together)
    };

    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut by_hash: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if !f.content_hash.is_empty() {
            by_hash.entry(f.content_hash.as_str()).or_default().push(i);
        }
    }
    for group in by_hash.values() {
        for (n, &i) in group.iter().enumerate() {
            pairs.extend(group[n + 1..].iter().map(|&j| (i, j)));
        }
    }
    pairs.extend(name_pairs.iter().copied().filter(|&(i, j)| {
        same_document(contents.get(&files[i].file_id), contents.get(&files[j].file_id))
    }));
    let index: HashMap<&str, usize> = files.iter().enumerate().map(|(i, f)| (f.file_path.as_str(), i)).collect();
    pairs.extend(links.iter().filter(|l| l.together).filter_map(|l| Some((*index.get(l.a.as_str())?, *index.get(l.b.as_str())?))));

    // Union-find over the pairs the user hasn't split.
    let mut parent: Vec<usize> = (0..files.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, j) in pairs {
        if link(i, j) != Some(false) {
            let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
            parent[ri.max(rj)] = ri.min(rj);
        }
    }

    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for i in 0..files.len() {
        let r = root(&mut parent, i);
        let s = *slot.entry(r).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[s].push(i);
    }
    for stack in &mut out {
        stack.sort_by_key(|&i| (std::cmp::Reverse(files[i].last_modified), i));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, hash: &str, mtime: i64) -> FileInfo {
        let name = path.rsplit('/').next().unwrap();
        FileInfo {
            file_id: path.into(),
            file_path: path.into(),
            file_name: name.into(),
            file_type: name.rsplit('.').next().unwrap().into(),
            size_bytes: 1,
            last_modified: mtime,
            content_hash: hash.into(),
        }
    }

    fn chunk(path: &str, text: &str, vector: [f32; 2]) -> (String, String, Vec<f32>) {
        (path.into(), text.into(), vector.to_vec())
    }

    fn run(files: &[FileInfo], chunks: Vec<(String, String, Vec<f32>)>, links: &[VersionLink]) -> Vec<Vec<usize>> {
        stacks(files, &name_pairs(files), &contents(chunks), links)
    }

    #[test]
    fn name_key_strips_version_words() {
        for name in ["report.docx", "Report_v2.docx", "report final.pdf", "report (1).docx", "report copy 2.docx", "report-FINAL-final.docx", "report rev3.docx"] {
            assert_eq!(name_key(name), "report", "{name}");
        }
        assert_eq!(name_key("final.docx"), "");
        assert_eq!(name_key("IMG_4821.jpg"), "img 4821");
        assert_eq!(name_key("budget 2024.xlsx"), "budget 2024");
        assert_eq!(name_key("vat return.pdf"), "vat return");
    }

    #[test]
    fn folder_steps_counts_moves_between_folders() {
        assert_eq!(folder_steps("/a/x.md", "/a/y.md"), 0);
        assert_eq!(folder_steps("/a/x.md", "/a/old/y.md"), 1);
        assert_eq!(folder_steps("/a/Drafts/x.md", "/a/Final/y.md"), 2);
        assert_eq!(folder_steps("/a/b/c/x.md", "/a/y.md"), 2);
        assert_eq!(folder_steps("/home/x.md", "/work/deep/y.md"), 3);
    }

    #[test]
    fn versions_and_duplicates_stack_newest_first() {
        let files = [
            file("/d/report_v1.docx", "h1", 100),
            file("/d/notes.md", "h2", 100),
            file("/d/old/report_final.docx", "h3", 300),
            file("/elsewhere/far/away/copy_of_notes.md", "h2", 50),
        ];
        let chunks = vec![
            chunk("/d/report_v1.docx", "quarterly plan alpha", [1.0, 0.1]),
            chunk("/d/old/report_final.docx", "quarterly plan beta", [1.0, 0.0]),
        ];
        assert_eq!(run(&files, chunks, &[]), vec![vec![2, 0], vec![1, 3]]);
    }

    #[test]
    fn same_name_needs_matching_content_and_a_nearby_folder() {
        let files = [file("/d/notes.md", "h1", 1), file("/d/notes_old.md", "h2", 2), file("/x/y/z/notes.md", "h3", 3)];
        let chunks = vec![
            chunk("/d/notes.md", "groceries eggs milk", [1.0, 0.0]),
            chunk("/d/notes_old.md", "tax return deadline", [0.0, 1.0]),
            chunk("/x/y/z/notes.md", "groceries eggs milk", [1.0, 0.0]),
        ];
        assert_eq!(run(&files, chunks, &[]), vec![vec![0], vec![1], vec![2]]);
    }

    #[test]
    fn word_overlap_alone_is_enough() {
        let files = [file("/d/essay.txt", "h1", 1), file("/d/essay draft.txt", "h2", 2)];
        let chunks = vec![
            chunk("/d/essay.txt", "the river runs past the old mill at dawn", [1.0, 0.0]),
            chunk("/d/essay draft.txt", "the river runs past the mill at dawn", [0.0, 1.0]),
        ];
        assert_eq!(run(&files, chunks, &[]), vec![vec![1, 0]]);
    }

    #[test]
    fn user_links_split_and_merge() {
        let files = [file("/d/a.md", "h", 1), file("/d/b.md", "h", 2), file("/d/c.md", "h3", 3)];
        let mut links = Vec::new();
        set_links(&mut links, "/d/a.md", &["/d/b.md".into()], false);
        set_links(&mut links, "/d/c.md", &["/d/a.md".into()], true);
        assert_eq!(run(&files, vec![], &links), vec![vec![2, 0], vec![1]]);
        // A later merge of the same pair replaces the split.
        set_links(&mut links, "/d/b.md", &["/d/a.md".into()], true);
        assert_eq!(links.len(), 2);
        assert_eq!(run(&files, vec![], &links), vec![vec![2, 1, 0]]);
    }
}
