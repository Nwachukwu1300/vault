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

/// A file's priority and extension, or None if Vault doesn't index it.
/// Image extensions Vault indexes (by look, and by text through OCR).
pub const IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "heic"];

pub fn categorize_file(path: &Path) -> Option<(Priority, String)> {
    // Office writes "~$name.docx" lock files while a document is open; they aren't documents.
    if path.file_name()?.to_str()?.starts_with("~$") {
        return None;
    }
    let extension = path.extension()?.to_str()?.to_lowercase();
    let priority = match extension.as_str() {
        "pdf" | "txt" | "md" | "docx" => Priority::Document,
        e if IMAGE_EXTENSIONS.contains(&e) => Priority::Image,
        "mp3" | "wav" | "m4a" | "aac" => Priority::Audio,
        "mp4" | "mov" => Priority::Video,
        _ => return None,
    };
    Some((priority, extension))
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
