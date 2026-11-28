//! Indexing queue and pipeline
//!
//! This module manages the file indexing queue with priority-based processing.
//! Files are processed in order: Documents first, then Images, then Audio/Video.

use crate::database::{file_id, ChunkRow, FileRow, VectorDatabase, STATUS_FAILED, STATUS_INDEXED};
use crate::embedding::Embedder;
use crate::chunker::{chunk, TARGET_TOKENS};
use crate::extract::extract;
use crate::files;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify, RwLock};
use tokio::time::sleep;

/// Priority levels for processing (lower = higher priority)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Document = 0,
    Image = 1,
    Audio = 2,
    Video = 3,
}

/// File category for tracking progress
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileCategory {
    Documents,
    Images,
    Audio,
    Videos,
}

impl FileCategory {
    fn from_priority(priority: Priority) -> Self {
        match priority {
            Priority::Document => FileCategory::Documents,
            Priority::Image => FileCategory::Images,
            Priority::Audio => FileCategory::Audio,
            Priority::Video => FileCategory::Videos,
        }
    }
}

/// A file queued for indexing
#[derive(Debug, Clone)]
pub struct QueuedFile {
    pub path: PathBuf,
    pub priority: Priority,
    pub file_type: String, // Extension like "pdf", "jpg", etc.
}

/// Current indexing progress
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexingProgress {
    pub is_indexing: bool,
    pub is_paused: bool,
    /// Paused automatically because the Mac is on battery.
    pub paused_on_battery: bool,
    pub current_category: Option<FileCategory>,
    pub documents_total: u32,
    pub documents_done: u32,
    pub images_total: u32,
    pub images_done: u32,
    pub audio_total: u32,
    pub audio_done: u32,
    pub videos_total: u32,
    pub videos_done: u32,
    pub current_file: Option<String>,
    pub last_error: Option<String>,
}

impl Default for IndexingProgress {
    fn default() -> Self {
        Self {
            is_indexing: false,
            is_paused: false,
            paused_on_battery: false,
            current_category: None,
            documents_total: 0,
            documents_done: 0,
            images_total: 0,
            images_done: 0,
            audio_total: 0,
            audio_done: 0,
            videos_total: 0,
            videos_done: 0,
            current_file: None,
            last_error: None,
        }
    }
}

impl IndexingProgress {
    pub fn total_files(&self) -> u32 {
        self.documents_total + self.images_total + self.audio_total + self.videos_total
    }

    pub fn done_files(&self) -> u32 {
        self.documents_done + self.images_done + self.audio_done + self.videos_done
    }
}

/// Commands sent to the indexer
pub enum IndexerCommand {
    Pause,
    Resume,
    Stop,
}

/// The main indexer that manages the embedding pipeline
pub struct Indexer {
    database: Arc<VectorDatabase>,
    embedder: Arc<Embedder>,
    progress: Arc<RwLock<IndexingProgress>>,
    command_tx: Option<mpsc::Sender<IndexerCommand>>,
    queue: Arc<RwLock<VecDeque<QueuedFile>>>,
    /// Wakes the idle worker when files are queued.
    wake: Arc<Notify>,
}

impl Indexer {
    /// Create a new indexer
    pub fn new(database: Arc<VectorDatabase>, embedder: Arc<Embedder>) -> Self {
        Self {
            database,
            embedder,
            progress: Arc::new(RwLock::new(IndexingProgress::default())),
            command_tx: None,
            queue: Arc::new(RwLock::new(VecDeque::new())),
            wake: Arc::new(Notify::new()),
        }
    }

    /// Get the current progress
    pub async fn get_progress(&self) -> IndexingProgress {
        self.progress.read().await.clone()
    }

    /// Bring the index in line with the folders: queue files that are new
    /// or whose mtime changed, and forget files that are gone or no longer
    /// inside a selected folder. Catches changes made while Vault was closed.
    pub async fn reconcile(&self, folders: &[String]) -> Result<(), String> {
        let (queued, gone) = out_of_date(&self.database, folders).await?;
        for path in &gone {
            self.database.delete_under(path).await?;
        }
        if !gone.is_empty() {
            self.database.finish_batch().await?;
        }
        self.enqueue(queued).await;
        Ok(())
    }

    /// Add files to the queue in priority order and wake the worker.
    /// Files already waiting are not added twice.
    pub async fn enqueue(&self, files: Vec<QueuedFile>) {
        if files.is_empty() {
            return;
        }
        let mut queue = self.queue.write().await;
        let mut progress = self.progress.write().await;
        if !progress.is_indexing {
            // A fresh run: count from zero so "N files left" is right.
            *progress = IndexingProgress {
                is_paused: progress.is_paused,
                paused_on_battery: progress.paused_on_battery,
                ..Default::default()
            };
        }
        let mut waiting: HashSet<PathBuf> = queue.iter().map(|f| f.path.clone()).collect();
        for file in files {
            if !waiting.insert(file.path.clone()) {
                continue;
            }
            match file.priority {
                Priority::Document => progress.documents_total += 1,
                Priority::Image => progress.images_total += 1,
                Priority::Audio => progress.audio_total += 1,
                Priority::Video => progress.videos_total += 1,
            }
            queue.push_back(file);
        }
        // Stable sort keeps arrival order within a priority.
        queue.make_contiguous().sort_by_key(|f| f.priority);
        progress.is_indexing = true;
        drop((queue, progress));
        self.wake.notify_one();
    }

    /// Start the indexing process
    pub fn start(&mut self) -> mpsc::Receiver<IndexingProgress> {
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<IndexerCommand>(10);
        let (progress_tx, progress_rx) = mpsc::channel::<IndexingProgress>(100);

        self.command_tx = Some(cmd_tx);

        let database = self.database.clone();
        let embedder = self.embedder.clone();
        let progress = self.progress.clone();
        let queue = self.queue.clone();
        let wake = self.wake.clone();

        tokio::spawn(async move {
            let mut paused = false;
            let mut last_priority = None;
            // Something was written since the last finish_batch.
            let mut dirty = false;
            let mut pending: Option<IndexerCommand> = None;

            loop {
                // Check for commands (non-blocking), or one received while idle.
                match pending.take().map(Ok).unwrap_or_else(|| cmd_rx.try_recv()) {
                    Ok(IndexerCommand::Pause) => {
                        paused = true;
                        let mut p = progress.write().await;
                        p.is_paused = true;
                        let progress_clone = p.clone();
                        drop(p);
                        let _ = progress_tx.send(progress_clone).await;
                    }
                    Ok(IndexerCommand::Resume) => {
                        paused = false;
                        let mut p = progress.write().await;
                        p.is_paused = false;
                        p.paused_on_battery = false;
                        let progress_clone = p.clone();
                        drop(p);
                        let _ = progress_tx.send(progress_clone).await;
                    }
                    Ok(IndexerCommand::Stop) => {
                        if dirty {
                            if let Err(e) = database.finish_batch().await {
                                eprintln!("Failed to finalize index: {e}");
                            }
                        }
                        let mut p = progress.write().await;
                        p.is_indexing = false;
                        let progress_clone = p.clone();
                        drop(p);
                        let _ = progress_tx.send(progress_clone).await;
                        break;
                    }
                    Err(_) => {}
                }

                if paused {
                    sleep(Duration::from_millis(100)).await;
                    continue;
                }

                // Get next file from queue
                let next_file = {
                    let mut q = queue.write().await;
                    q.pop_front()
                };

                match next_file {
                    Some(file) => {
                        // A category just finished: rebuild the keyword index so
                        // documents are searchable before slow media is done.
                        if dirty && last_priority.is_some_and(|p| p != file.priority) {
                            if let Err(e) = database.finish_batch().await {
                                eprintln!("Failed to finalize index: {e}");
                            }
                        }
                        last_priority = Some(file.priority);
                        dirty = true;

                        // Update current file in progress
                        {
                            let mut p = progress.write().await;
                            p.current_category = Some(FileCategory::from_priority(file.priority));
                            p.current_file = file.path.file_name()
                                .and_then(|n| n.to_str())
                                .map(|s| s.to_string());
                        }

                        // Process the file
                        println!("Indexing: {}", file.path.display());
                        let result = process_file(&file, &embedder, &database).await;
                        if result.is_ok() {
                            println!("  ✓ Success");
                        }

                        // Update progress
                        let progress_clone = {
                            let mut p = progress.write().await;
                            match file.priority {
                                Priority::Document => p.documents_done += 1,
                                Priority::Image => p.images_done += 1,
                                Priority::Audio => p.audio_done += 1,
                                Priority::Video => p.videos_done += 1,
                            }

                            if let Err(e) = result {
                                eprintln!("Failed to index {}: {}", file.path.display(), e);
                                p.last_error = Some(format!("{}: {}", file.path.display(), e));
                            }

                            p.clone()
                        };

                        let _ = progress_tx.send(progress_clone).await;
                    }
                    None => {
                        // Queue is empty: compact and rebuild text indexes
                        // so search sees everything just added.
                        if dirty {
                            if let Err(e) = database.finish_batch().await {
                                eprintln!("Failed to finalize index: {e}");
                            }
                            dirty = false;
                        }
                        last_priority = None;
                        let progress_clone = {
                            let mut p = progress.write().await;
                            p.is_indexing = false;
                            p.current_category = None;
                            p.current_file = None;
                            p.clone()
                        };
                        let _ = progress_tx.send(progress_clone).await;
                        // Idle until the watcher queues files or a command arrives.
                        tokio::select! {
                            _ = wake.notified() => {}
                            cmd = cmd_rx.recv() => pending = Some(cmd.unwrap_or(IndexerCommand::Stop)),
                        }
                    }
                }
            }
        });

        progress_rx
    }

    /// Pause indexing
    pub async fn pause(&self) -> Result<(), String> {
        if let Some(tx) = &self.command_tx {
            tx.send(IndexerCommand::Pause)
                .await
                .map_err(|_| "Failed to send pause command".to_string())
        } else {
            Err("Indexer not running".to_string())
        }
    }

    /// Pause when `on_battery` says so, and resume only pauses made here, so
    /// a manual pause survives plugging in.
    pub async fn apply_battery_pause(&self, pause: bool) -> Result<(), String> {
        let mut p = self.progress.write().await;
        if pause && !p.is_paused {
            p.paused_on_battery = true;
            drop(p);
            self.pause().await
        } else if !pause && p.paused_on_battery {
            drop(p);
            self.resume().await
        } else {
            Ok(())
        }
    }

    /// Resume indexing
    pub async fn resume(&self) -> Result<(), String> {
        if let Some(tx) = &self.command_tx {
            tx.send(IndexerCommand::Resume)
                .await
                .map_err(|_| "Failed to send resume command".to_string())
        } else {
            Err("Indexer not running".to_string())
        }
    }

    /// Stop indexing
    pub async fn stop(&self) -> Result<(), String> {
        if let Some(tx) = &self.command_tx {
            tx.send(IndexerCommand::Stop)
                .await
                .map_err(|_| "Failed to send stop command".to_string())
        } else {
            Err("Indexer not running".to_string())
        }
    }
}

/// Chunks embedded per model call; bigger batches pad more for little gain on CPU.
const EMBED_BATCH: usize = 16;

/// Index one file. Unchanged files are skipped; a file whose bytes didn't
/// change but whose mtime did only gets its mtime updated. Failures are
/// recorded on the file's row so they show up later and aren't retried
/// until the file changes.
async fn process_file(
    file: &QueuedFile,
    embedder: &Arc<Embedder>,
    database: &VectorDatabase,
) -> Result<(), String> {
    let path = &file.path;
    let path_str = path.to_string_lossy().into_owned();
    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        // Deleted while it waited in the queue; the watcher removes its rows.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Failed to read metadata: {e}")),
    };
    let last_modified = mtime_ms(path).unwrap_or_else(|| Utc::now().timestamp_millis());

    let existing = database.get_file(&path_str).await?;
    if existing.as_ref().is_some_and(|e| e.last_modified == last_modified) {
        return Ok(());
    }
    let content_hash = hash_file(path).await?;
    if let Some(e) = &existing {
        if e.content_hash == content_hash && e.status == STATUS_INDEXED {
            return database.touch(&e.file_id, last_modified).await;
        }
    }

    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut row = FileRow {
        file_id: file_id(&path_str),
        file_path: path_str,
        file_name: file_name.clone(),
        file_type: file.file_type.clone(),
        extension: path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(),
        size_bytes: metadata.len() as i64,
        last_modified,
        content_hash,
        indexed_at: Utc::now().timestamp_millis(),
        status: STATUS_INDEXED.into(),
        error: None,
    };

    match embed_file(file, &file_name, embedder).await {
        Ok(chunks) => database.replace_file(&row, &chunks).await,
        Err(e) => {
            row.status = STATUS_FAILED.into();
            row.error = Some(e.clone());
            database.replace_file(&row, &[]).await?;
            Err(e)
        }
    }
}

/// Extract, chunk and embed. Images become a single chunk with no text.
async fn embed_file(file: &QueuedFile, file_name: &str, embedder: &Arc<Embedder>) -> Result<Vec<ChunkRow>, String> {
    let extracted = extract(&file.path, file.priority).await?;
    let is_image = file.priority == Priority::Image;
    if extracted.segments.is_empty() && !is_image {
        return Err(match file.priority {
            Priority::Audio | Priority::Video => "No speech found".into(),
            _ if extracted.needs_ocr => "No text found (needs OCR)".into(),
            _ => "No text found".into(),
        });
    }

    let embedder = embedder.clone();
    let path = file.path.clone();
    let title = file_name.to_string();
    // Inference is CPU-bound; keep it off the async runtime.
    tokio::task::spawn_blocking(move || {
        if is_image {
            let vector = embedder.embed_image(&path)?;
            return Ok(vec![ChunkRow {
                chunk_index: 0,
                text: String::new(),
                page: None,
                start_ms: None,
                end_ms: None,
                vector,
            }]);
        }
        let chunks = chunk(&extracted.segments, &|t| embedder.count_tokens(t), TARGET_TOKENS);
        let mut rows = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(EMBED_BATCH) {
            let docs: Vec<(Option<&str>, &str)> = batch.iter().map(|c| (Some(title.as_str()), c.text.as_str())).collect();
            let vectors = embedder.embed_documents(&docs)?;
            rows.extend(batch.iter().zip(vectors).map(|(c, vector)| ChunkRow {
                chunk_index: c.index,
                text: c.text.clone(),
                page: c.page,
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                vector,
            }));
        }
        Ok(rows)
    })
    .await
    .map_err(|e| format!("Indexing task failed: {e}"))?
}

/// Files on disk that aren't stored with a matching mtime (new, changed, or
/// never finished because the app quit), and stored paths no longer on disk.
/// This is what makes indexing resume after a restart without a saved queue.
async fn out_of_date(database: &VectorDatabase, folders: &[String]) -> Result<(Vec<QueuedFile>, Vec<String>), String> {
    let mut stored = database.files_under(None).await?;
    let mut queued = Vec::new();
    for folder in files::roots(folders) {
        for (path, priority, file_type) in files::walk(&folder) {
            let key = path.to_string_lossy().into_owned();
            let unchanged = stored.remove(&key).is_some_and(|mtime| Some(mtime) == mtime_ms(&path));
            if !unchanged {
                queued.push(QueuedFile { path, priority, file_type });
            }
        }
    }
    // Whatever is left in `stored` wasn't found on disk.
    Ok((queued, stored.into_keys().collect()))
}

async fn hash_file(path: &Path) -> Result<String, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use sha2::{Digest, Sha256};
        let mut f = std::fs::File::open(&path).map_err(|e| format!("Failed to open file: {e}"))?;
        let mut hasher = Sha256::new();
        std::io::copy(&mut f, &mut hasher).map_err(|e| format!("Failed to read file: {e}"))?;
        Ok(format!("{:x}", hasher.finalize()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A file's modification time in Unix milliseconds, as stored in the index.
fn mtime_ms(path: &std::path::Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quit after 2 of 4 files: the next launch queues only the other 2.
    #[tokio::test]
    async fn restart_resumes_unfinished_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        // Rows are stored under real paths, as the scan writes them.
        let docs = std::fs::canonicalize(dir.path().join("docs")).unwrap();
        for name in ["a.md", "b.md", "c.md", "d.md"] {
            std::fs::write(docs.join(name), "hello").unwrap();
        }
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        for name in ["a.md", "b.md"] {
            let path = docs.join(name).to_string_lossy().into_owned();
            let last_modified = mtime_ms(&docs.join(name)).unwrap();
            let row = FileRow { file_id: file_id(&path), file_path: path, last_modified, ..row_template() };
            db.replace_file(&row, &[]).await.unwrap();
        }
        // A file indexed earlier and since deleted is reported as gone.
        let ghost = docs.join("e.md").to_string_lossy().into_owned();
        let row = FileRow { file_id: file_id(&ghost), file_path: ghost.clone(), last_modified: 1, ..row_template() };
        db.replace_file(&row, &[]).await.unwrap();

        let (queued, gone) = out_of_date(&db, &[docs.to_string_lossy().into_owned()]).await.unwrap();
        let mut names: Vec<_> = queued.iter().map(|f| f.path.file_name().unwrap().to_owned()).collect();
        names.sort();
        assert_eq!(names, ["c.md", "d.md"]);
        assert_eq!(gone, [ghost]);
    }

    fn row_template() -> FileRow {
        FileRow {
            file_id: String::new(),
            file_path: String::new(),
            file_name: "e.md".into(),
            file_type: "md".into(),
            extension: "md".into(),
            size_bytes: 5,
            last_modified: 1,
            content_hash: "x".into(),
            indexed_at: 1,
            status: STATUS_INDEXED.into(),
            error: None,
        }
    }
}
