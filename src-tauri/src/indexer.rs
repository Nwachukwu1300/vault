//! Indexing queue and pipeline
//!
//! This module manages the file indexing queue with priority-based processing.
//! Files are processed in order: Documents first, then Images, then Audio/Video.

use crate::database::{file_id, ChunkRow, FileRow, VectorDatabase, STATUS_FAILED, STATUS_INDEXED};
use crate::embedding::Embedder;
use crate::chunker::{chunk, TARGET_TOKENS};
use crate::extract::extract;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, RwLock};
use tokio::time::sleep;
use walkdir::WalkDir;

/// Directories to skip during indexing
const SKIP_DIRECTORIES: &[&str] = &[
    ".venv",
    "venv",
    "node_modules",
    ".git",
    ".svn",
    "__pycache__",
    ".cache",
    ".npm",
    ".cargo",
    "target",
    "build",
    "dist",
    ".next",
    ".nuxt",
    "vendor",
    "Pods",
    ".gradle",
    ".idea",
    ".vscode",
    "Library",
    ".Trash",
];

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
        }
    }

    /// Get the current progress
    pub async fn get_progress(&self) -> IndexingProgress {
        self.progress.read().await.clone()
    }

    /// Scan folders and build the queue
    pub async fn scan_and_queue(&self, folders: &[String]) -> Result<(), String> {
        let mut documents = Vec::new();
        let mut images = Vec::new();
        let mut audio = Vec::new();
        let mut videos = Vec::new();

        for folder in folders {
            let folder_path = PathBuf::from(folder);
            if !folder_path.exists() {
                continue;
            }

            for entry in WalkDir::new(&folder_path)
                .follow_links(true)
                .into_iter()
                .filter_entry(|e| !should_skip_dir(e.path()))
                .filter_map(|e| e.ok())
            {
                let path = entry.path();
                if path.is_dir() {
                    continue;
                }

                if let Some((priority, file_type)) = categorize_file(path) {
                    let queued = QueuedFile {
                        path: path.to_path_buf(),
                        priority,
                        file_type,
                    };

                    match priority {
                        Priority::Document => documents.push(queued),
                        Priority::Image => images.push(queued),
                        Priority::Audio => audio.push(queued),
                        Priority::Video => videos.push(queued),
                    }
                }
            }
        }

        // Update progress totals
        {
            let mut progress = self.progress.write().await;
            progress.documents_total = documents.len() as u32;
            progress.images_total = images.len() as u32;
            progress.audio_total = audio.len() as u32;
            progress.videos_total = videos.len() as u32;
        }

        // Build queue in priority order
        {
            let mut queue = self.queue.write().await;
            queue.clear();
            queue.extend(documents);
            queue.extend(images);
            queue.extend(audio);
            queue.extend(videos);
        }

        Ok(())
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

        tokio::spawn(async move {
            let mut paused = false;

            // Set indexing started
            {
                let mut p = progress.write().await;
                p.is_indexing = true;
                p.is_paused = false;
            }

            loop {
                // Check for commands (non-blocking)
                match cmd_rx.try_recv() {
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
                        let progress_clone = p.clone();
                        drop(p);
                        let _ = progress_tx.send(progress_clone).await;
                    }
                    Ok(IndexerCommand::Stop) => {
                        if let Err(e) = database.finish_batch().await {
                            eprintln!("Failed to finalize index: {e}");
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
                        if let Err(e) = database.finish_batch().await {
                            eprintln!("Failed to finalize index: {e}");
                        }
                        let progress_clone = {
                            let mut p = progress.write().await;
                            p.is_indexing = false;
                            p.current_category = None;
                            p.current_file = None;
                            p.clone()
                        };
                        let _ = progress_tx.send(progress_clone).await;
                        break;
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
    let metadata = std::fs::metadata(path).map_err(|e| format!("Failed to read metadata: {e}"))?;
    let last_modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or_else(|| Utc::now().timestamp_millis());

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

/// Categorize a file and return its priority and type
fn categorize_file(path: &Path) -> Option<(Priority, String)> {
    // Office writes "~$name.docx" lock files while a document is open; they aren't documents.
    if path.file_name()?.to_str()?.starts_with("~$") {
        return None;
    }
    let extension = path.extension()?.to_str()?.to_lowercase();

    match extension.as_str() {
        // Documents
        "pdf" | "txt" | "md" | "docx" => Some((Priority::Document, extension)),
        // Images
        "jpg" | "jpeg" | "png" | "webp" | "heic" => Some((Priority::Image, extension)),
        // Audio
        "mp3" | "wav" | "m4a" | "aac" => Some((Priority::Audio, extension)),
        // Video
        "mp4" | "mov" => Some((Priority::Video, extension)),
        // Skip everything else
        _ => None,
    }
}

/// Check if a directory should be skipped during indexing
fn should_skip_dir(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        // Skip hidden directories (starting with .)
        if name.starts_with('.') && name != "." && name != ".." {
            return true;
        }
        // Skip known directories that shouldn't be indexed
        if SKIP_DIRECTORIES.contains(&name) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_lock_files_are_skipped() {
        assert!(categorize_file(Path::new("/a/~$CV.docx")).is_none());
        assert!(categorize_file(Path::new("/a/CV.docx")).is_some());
    }
}
