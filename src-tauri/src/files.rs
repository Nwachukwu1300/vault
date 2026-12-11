//! Which files Vault indexes. Shared by the folder scan, the indexer and the
//! folder watcher so all three agree.

use crate::indexer::Priority;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Folders never indexed, besides hidden ones.
const SKIP_DIRECTORIES: &[&str] = &[
    "venv", "node_modules", "__pycache__", "target", "build", "dist", "vendor", "Pods", "Library",
];

/// True for a hidden or known-junk folder name. The scanner applies it to file
/// names as well, so hidden files are skipped too.
fn is_skipped_name(name: &str) -> bool {
    (name.starts_with('.') && name != "." && name != "..") || SKIP_DIRECTORIES.contains(&name)
}

pub fn should_skip_dir(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(is_skipped_name)
}

/// Image extensions Vault indexes (by look, and by text through OCR).
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "heic", "gif", "tif", "tiff", "bmp", "dng", "cr2", "nef"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "aif", "aiff"];
const VIDEO_EXTENSIONS: [&str; 2] = ["mp4", "mov"];
/// Plain-text documents, read as they are: notes, data and source code.
pub const TEXT_EXTENSIONS: &[&str] = &[
    // data and notes
    "txt", "md", "csv", "tsv", "json", "jsonl", "log", "tex", "org", "yaml", "yml", "toml", "ini",
    // code
    "rs", "py", "js", "ts", "jsx", "tsx", "go", "java", "kt", "swift", "c", "h", "cpp", "hpp", "cs", "rb", "php",
    "sh", "zsh", "sql", "css", "scss", "r", "lua", "dart",
];
pub const HTML_EXTENSIONS: [&str; 2] = ["html", "htm"];
/// Office, e-book and iWork documents, read in extract.rs.
const OFFICE_EXTENSIONS: [&str; 10] = ["docx", "doc", "rtf", "odt", "pptx", "xlsx", "epub", "pages", "key", "numbers"];
/// Machine-written files that would bury real results.
const GENERATED_FILES: [&str; 3] = ["package-lock.json", "yarn.lock", "pnpm-lock.yaml"];

/// A file's priority and extension, or None if Vault doesn't index it.
pub fn categorize_file(path: &Path) -> Option<(Priority, String)> {
    let name = path.file_name()?.to_str()?;
    // Office writes "~$name.docx" lock files while a document is open; they aren't documents.
    if name.starts_with("~$") || GENERATED_FILES.contains(&name) || name.ends_with(".min.js") || name.ends_with(".min.css") {
        return None;
    }
    let extension = path.extension()?.to_str()?.to_lowercase();
    let priority = match extension.as_str() {
        e if e == "pdf" || OFFICE_EXTENSIONS.contains(&e) => Priority::Document,
        e if TEXT_EXTENSIONS.contains(&e) || HTML_EXTENSIONS.contains(&e) => Priority::Document,
        e if IMAGE_EXTENSIONS.contains(&e) => Priority::Image,
        e if AUDIO_EXTENSIONS.contains(&e) => Priority::Audio,
        e if VIDEO_EXTENSIONS.contains(&e) => Priority::Video,
        _ => return None,
    };
    Some((priority, extension))
}

/// The extensions in a sidebar category, for the search filter.
pub fn extensions(category: &str) -> Option<Vec<&'static str>> {
    Some(match category {
        "documents" => [&["pdf"][..], &OFFICE_EXTENSIONS, TEXT_EXTENSIONS, &HTML_EXTENSIONS].concat(),
        "images" => IMAGE_EXTENSIONS.to_vec(),
        "audio" => AUDIO_EXTENSIONS.to_vec(),
        "videos" => VIDEO_EXTENSIONS.to_vec(),
        _ => return None,
    })
}

/// Inside one of `roots`, with no hidden or skipped component below the root.
/// Works for files and folders, and for paths that no longer exist.
/// The chosen folders as real paths (symlinks resolved), skipping missing
/// ones. macOS reports file events by real path, so the scan, the stored
/// rows and the watcher must all use the same form.
pub fn roots(folders: &[String]) -> Vec<PathBuf> {
    folders.iter().filter_map(|f| std::fs::canonicalize(f).ok()).collect()
}

pub fn in_scope(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| {
        path.strip_prefix(root)
            .is_ok_and(|rest| !rest.components().any(|c| c.as_os_str().to_str().is_none_or(is_skipped_name)))
    })
}

/// Every indexable file at or under `path` (a file or a folder).
pub fn walk(path: &Path) -> impl Iterator<Item = (PathBuf, Priority, String)> {
    WalkDir::new(path)
        .follow_links(true)
        .into_iter()
        // The chosen folder itself is never skipped, only folders inside it.
        .filter_entry(|e| e.depth() == 0 || !should_skip_dir(e.path()))
        .filter_map(|e| e.ok())
        .filter(|e| !e.file_type().is_dir())
        .filter_map(|e| categorize_file(e.path()).map(|(p, t)| (e.into_path(), p, t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_lock_files_are_skipped() {
        assert!(categorize_file(Path::new("/a/~$CV.docx")).is_none());
        assert!(categorize_file(Path::new("/a/CV.docx")).is_some());
    }

    #[test]
    fn text_formats_are_documents_and_generated_files_skipped() {
        for f in ["/a/orders.csv", "/a/MAIN.RS", "/a/page.html"] {
            assert_eq!(categorize_file(Path::new(f)).map(|(p, _)| p), Some(Priority::Document), "{f}");
        }
        assert!(categorize_file(Path::new("/a/package-lock.json")).is_none());
        assert!(categorize_file(Path::new("/a/app.min.js")).is_none());
        assert!(categorize_file(Path::new("/a/app.js")).is_some());
        assert_eq!(categorize_file(Path::new("/a/IMG_0001.CR2")).map(|(p, _)| p), Some(Priority::Image));
    }

    #[test]
    fn category_extensions_match_categorize_file() {
        assert!(extensions("documents").unwrap().contains(&"py"));
        assert!(extensions("nope").is_none());
        for (category, priority) in [
            ("documents", Priority::Document),
            ("images", Priority::Image),
            ("audio", Priority::Audio),
            ("videos", Priority::Video),
        ] {
            for e in extensions(category).unwrap() {
                let p = PathBuf::from(format!("/a/file.{e}"));
                assert_eq!(categorize_file(&p).map(|(p, _)| p), Some(priority), "{e}");
            }
        }
    }

    #[test]
    fn scope_respects_roots_and_skip_rules() {
        let roots = [PathBuf::from("/Users/me/Docs")];
        assert!(in_scope(Path::new("/Users/me/Docs/a/notes.md"), &roots));
        assert!(in_scope(Path::new("/Users/me/Docs/a"), &roots));
        // The root itself may sit under a skipped name such as Library.
        let icloud = [PathBuf::from("/Users/me/Library/Mobile Documents")];
        assert!(in_scope(Path::new("/Users/me/Library/Mobile Documents/x.pdf"), &icloud));
        assert!(!in_scope(Path::new("/Users/me/Other/notes.md"), &roots));
        assert!(!in_scope(Path::new("/Users/me/Docs/app/node_modules/x/readme.md"), &roots));
        assert!(!in_scope(Path::new("/Users/me/Docs/.git/notes.md"), &roots));
        assert!(!in_scope(Path::new("/Users/me/Docs/.hidden.md"), &roots));
        // A prefix that isn't a whole path component doesn't count.
        assert!(!in_scope(Path::new("/Users/me/DocsOld/notes.md"), &roots));
    }

    #[test]
    fn walk_finds_indexable_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("sub/node_modules")).unwrap();
        std::fs::create_dir_all(d.join(".hidden")).unwrap();
        for f in ["a.md", "sub/b.pdf", "sub/c.exe", "sub/node_modules/d.md", ".hidden/e.md", "~$f.docx"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let mut found: Vec<_> = walk(d).map(|(p, _, _)| p.strip_prefix(d).unwrap().to_owned()).collect();
        found.sort();
        assert_eq!(found, [PathBuf::from("a.md"), PathBuf::from("sub/b.pdf")]);
    }
}
