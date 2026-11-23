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

    let roots = files::roots(folders);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedding::Embedder;
    use std::time::Instant;

    async fn wait_for(what: &str, mut check: impl AsyncFnMut() -> bool) {
        let start = Instant::now();
        while !check().await {
            assert!(start.elapsed() < Duration::from_secs(90), "timed out waiting for: {what}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        println!("{what}: {:.1}s", start.elapsed().as_secs_f32());
    }

    async fn stored(db: &VectorDatabase, path: &Path) -> bool {
        db.files_under(None).await.unwrap().contains_key(&*path.to_string_lossy())
    }

    /// Start an indexer (draining its progress so the worker never blocks)
    /// plus a watcher, as `start_indexing` does.
    async fn launch(
        folder: &Path,
        db: &Arc<VectorDatabase>,
        embedder: &Arc<Embedder>,
    ) -> (Arc<RwLock<Option<Indexer>>>, FolderWatcher) {
        let folders = [folder.to_string_lossy().into_owned()];
        let mut indexer = Indexer::new(db.clone(), embedder.clone());
        let mut rx = indexer.start();
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        indexer.reconcile(&folders).await.unwrap();
        let indexer = Arc::new(RwLock::new(Some(indexer)));
        let watcher = start(&folders, indexer.clone(), db.clone()).unwrap();
        (indexer, watcher)
    }

    /// Real model, real watcher, real files. Needs the downloaded models.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn watcher_battery_and_restart_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        // The temp dir is under /var, a symlink to /private/var: launch with the
        // symlinked path, expect rows under the real one.
        let real = std::fs::canonicalize(&docs).unwrap();
        assert_ne!(real, docs, "test needs a symlinked temp dir to be meaningful");
        let p = |name: &str| real.join(name);
        std::fs::write(p("a.md"), "The quarterly budget for the Lisbon offsite.").unwrap();

        let db = Arc::new(VectorDatabase::open(dir.path().join("db")).await.unwrap());
        let embedder = Arc::new(Embedder::load(&crate::models::models_dir()).unwrap());
        let (indexer, watcher) = launch(&docs, &db, &embedder).await;
        wait_for("existing file indexed on launch", async || stored(&db, &p("a.md")).await).await;

        std::fs::write(p("b.md"), "Notes from the team dinner in Porto.").unwrap();
        wait_for("new file indexed", async || stored(&db, &p("b.md")).await).await;

        std::fs::rename(p("b.md"), p("c.md")).unwrap();
        wait_for("rename moves the row", async || {
            stored(&db, &p("c.md")).await && !stored(&db, &p("b.md")).await
        })
        .await;
        let hits = db.search_names("c.md", 5).await.unwrap();
        assert!(hits.iter().any(|f| f.file_path == p("c.md").to_string_lossy()), "renamed file not searchable");

        std::fs::remove_file(p("c.md")).unwrap();
        wait_for("deleted file forgotten", async || !stored(&db, &p("c.md")).await).await;

        std::fs::create_dir_all(p("node_modules")).unwrap();
        std::fs::write(p("node_modules/x.md"), "ignored").unwrap();
        std::fs::write(p(".hidden.md"), "ignored").unwrap();
        std::fs::write(p("d.md"), "marker written after the ignored files").unwrap();
        wait_for("marker indexed", async || stored(&db, &p("d.md")).await).await;
        assert!(!stored(&db, &p("node_modules/x.md")).await, "node_modules was indexed");
        assert!(!stored(&db, &p(".hidden.md")).await, "hidden file was indexed");

        // Battery: auto pause, auto resume, and a manual pause survives plugging in.
        let progress = async || indexer.read().await.as_ref().unwrap().get_progress().await;
        indexer.read().await.as_ref().unwrap().apply_battery_pause(true).await.unwrap();
        wait_for("battery pause", async || {
            let p = progress().await;
            p.is_paused && p.paused_on_battery
        })
        .await;
        std::fs::write(p("e.md"), "written while paused on battery").unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(!stored(&db, &p("e.md")).await, "indexed while paused on battery");
        indexer.read().await.as_ref().unwrap().apply_battery_pause(false).await.unwrap();
        wait_for("plug in resumes and catches up", async || stored(&db, &p("e.md")).await).await;
        assert!(!progress().await.paused_on_battery);

        indexer.read().await.as_ref().unwrap().pause().await.unwrap();
        wait_for("manual pause", async || progress().await.is_paused).await;
        indexer.read().await.as_ref().unwrap().apply_battery_pause(false).await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(progress().await.is_paused, "plugging in undid a manual pause");

        // Quit, change files while closed, relaunch.
        drop(watcher);
        indexer.write().await.take().unwrap().stop().await.unwrap();
        std::fs::write(p("f.md"), "added while Vault was closed").unwrap();
        std::fs::remove_file(p("a.md")).unwrap();
        let (_indexer, _watcher) = launch(&docs, &db, &embedder).await;
        wait_for("changes made while closed are picked up", async || {
            stored(&db, &p("f.md")).await && !stored(&db, &p("a.md")).await
        })
        .await;
    }
}
