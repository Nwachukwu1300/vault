//! Keeps the index in sync with the selected folders while Vault runs.
//! Events are debounced for 2 seconds, then new and changed files are queued,
//! deleted ones forgotten, and renamed ones re-pointed without re-embedding.

use crate::database::VectorDatabase;
use crate::files;
use crate::indexer::{Indexer, QueuedFile};
use notify_debouncer_full::notify::event::{EventKind, ModifyKind, RenameMode};
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, RwLock};

/// Watching stops when this is dropped.
pub type FolderWatcher = Debouncer<RecommendedWatcher, RecommendedCache>;

pub fn start(
    folders: &[String],
    indexer: Arc<RwLock<Option<Indexer>>>,
    db: Arc<VectorDatabase>,
) -> Result<FolderWatcher, String> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut debouncer = new_debouncer(Duration::from_secs(2), None, move |result: DebounceEventResult| {
        let _ = tx.send(result);
    })
    .map_err(|e| format!("Failed to start folder watcher: {e}"))?;

    let roots: Vec<PathBuf> = folders.iter().map(PathBuf::from).filter(|f| f.exists()).collect();
    for root in &roots {
        debouncer
            .watch(root, RecursiveMode::Recursive)
            .map_err(|e| format!("Failed to watch {}: {e}", root.display()))?;
    }

    // Ends when the debouncer is dropped and closes the channel.
    tokio::spawn(async move {
        while let Some(result) = rx.recv().await {
            let events = match result {
                Ok(events) => events,
                Err(errors) => {
                    errors.iter().for_each(|e| eprintln!("Folder watcher error: {e}"));
                    continue;
                }
            };
            let mut queue = Vec::new();
            let mut changed_rows = false;
            for event in events {
                let results = match (event.kind, event.paths.as_slice()) {
                    (EventKind::Access(_), _) => continue,
                    (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to]) => {
                        vec![renamed(from, to, &roots, &db, &mut queue).await]
                    }
                    (kind, paths) => {
                        let mut results = Vec::new();
                        for path in paths {
                            results.push(appeared_or_gone(path, &kind, &roots, &db, &mut queue).await);
                        }
                        results
                    }
                };
                for result in results {
                    match result {
                        Ok(changed) => changed_rows |= changed,
                        Err(e) => eprintln!("Folder watcher: {e}"),
                    }
                }
            }
            if changed_rows {
                if let Err(e) = db.finish_batch().await {
                    eprintln!("Failed to finalize index: {e}");
                }
            }
            if let Some(indexer) = indexer.read().await.as_ref() {
                indexer.enqueue(queue).await;
            }
        }
    });
    Ok(debouncer)
}

/// Returns whether stored rows changed (so the text index needs a rebuild).
async fn renamed(
    from: &Path,
    to: &Path,
    roots: &[PathBuf],
    db: &VectorDatabase,
    queue: &mut Vec<QueuedFile>,
) -> Result<bool, String> {
    let (from_in, to_in) = (files::in_scope(from, roots), files::in_scope(to, roots));
    // A file renamed to a type Vault doesn't index (or the reverse) is a delete (or a new file).
    let same_kind = to.is_dir() || files::categorize_file(from).map(|c| c.0) == files::categorize_file(to).map(|c| c.0);
    if from_in && to_in && same_kind {
        db.move_path(&from.to_string_lossy(), &to.to_string_lossy()).await?;
        return Ok(true);
    }
    let mut changed = false;
    if from_in {
        db.delete_under(&from.to_string_lossy()).await?;
        changed = true;
    }
    if to_in {
        queue_all(to, queue);
    }
    Ok(changed)
}

async fn appeared_or_gone(
    path: &Path,
    kind: &EventKind,
    roots: &[PathBuf],
    db: &VectorDatabase,
    queue: &mut Vec<QueuedFile>,
) -> Result<bool, String> {
    if !files::in_scope(path, roots) {
        return Ok(false);
    }
    if !path.exists() {
        db.delete_under(&path.to_string_lossy()).await?;
        return Ok(true);
    }
    // A folder's own modify events fire whenever anything inside changes;
    // the files report themselves, so only walk folders that just appeared.
    if path.is_file() || matches!(kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))) {
        queue_all(path, queue);
    }
    Ok(false)
}

fn queue_all(path: &Path, queue: &mut Vec<QueuedFile>) {
    queue.extend(files::walk(path).map(|(path, priority, file_type)| QueuedFile { path, priority, file_type }));
}
