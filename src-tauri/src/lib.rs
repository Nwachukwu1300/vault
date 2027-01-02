mod chunker;
mod database;
mod embedding;
mod extract;
mod files;
mod indexer;
mod models;
mod ocr;
mod power;
mod search;
#[cfg(test)]
mod test_pdf;
mod transcription;
mod versions;
mod watcher;

use database::{get_database_path, VectorDatabase};
use embedding::Embedder;
pub use extract::{pdf_helper_main, PDF_HELPER_ARG};
pub use ocr::{ocr_helper_main, OCR_HELPER_ARG};
use indexer::{Indexer, IndexingProgress, Priority};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{OnceCell, RwLock};

/// Bump whenever the on-disk index layout changes; older indexes are wiped and rebuilt.
const SCHEMA_VERSION: u32 = 5;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppConfig {
    pub folders: Vec<String>,
    pub onboarding_complete: bool,
    /// Missing in configs written before versioning existed, which reads as 0.
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default = "default_true")]
    pub pause_on_battery: bool,
    /// Version stacks the user split or merged by hand.
    #[serde(default)]
    pub version_links: Vec<versions::VersionLink>,
}

fn default_true() -> bool {
    true
}

/// Results from scanning folders for supported files
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ScanResult {
    pub documents: u32,
    pub images: u32,
    pub audio: u32,
    pub videos: u32,
    pub total: u32,
    pub estimated_time: String,
    pub estimated_index_bytes: u64,
}

/// Application state for managing indexer and database
pub struct AppState {
    database: Arc<RwLock<Option<Arc<VectorDatabase>>>>,
    indexer: Arc<RwLock<Option<Indexer>>>,
    /// Loaded on first use and kept warm so searches don't pay the load cost.
    embedder: OnceCell<Arc<Embedder>>,
    cancel_download: Arc<AtomicBool>,
    /// Watches the selected folders while the indexer runs; dropping it stops watching.
    watcher: std::sync::Mutex<Option<watcher::FolderWatcher>>,
    battery_override: Arc<AtomicBool>,
}

impl AppState {
    /// Stop the folder watcher and the indexer, e.g. before the index is deleted.
    async fn stop_background(&self) {
        self.watcher.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(indexer) = self.indexer.write().await.take() {
            let _ = indexer.stop().await;
        }
    }

    async fn embedder(&self) -> Result<Arc<Embedder>, String> {
        self.embedder
            .get_or_try_init(|| async {
                tokio::task::spawn_blocking(|| Embedder::load(&models::models_dir()).map(Arc::new))
                    .await
                    .map_err(|e| e.to_string())?
            })
            .await
            .cloned()
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            onboarding_complete: false,
            schema_version: SCHEMA_VERSION,
            pause_on_battery: true,
            version_links: Vec::new(),
        }
    }
}

fn get_config_path() -> PathBuf {
    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.vault.app");

    fs::create_dir_all(&config_dir).ok();
    config_dir.join("config.json")
}

/// Older versions saved a Gemini key in the Keychain; reset still removes it.
fn get_keyring_entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new("com.vault.app", "gemini-api-key")
        .map_err(|e| format!("Failed to access keyring: {}", e))
}

/// Delete the legacy API key from secure storage
async fn delete_optional_api_key() -> Result<(), String> {
    let entry = get_keyring_entry()?;
    match entry.delete_credential() {
        Ok(_) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()), // Already deleted
        Err(e) => Err(format!("Failed to delete API key: {}", e)),
    }
}

/// Reset the app - clear config, API key, and database
#[tauri::command]
async fn reset_app(state: tauri::State<'_, AppState>) -> Result<(), String> {
    // Delete API key
    let _ = delete_optional_api_key().await;
    state.stop_background().await;

    // Delete config file
    let config_path = get_config_path();
    if config_path.exists() {
        fs::remove_file(&config_path)
            .map_err(|e| format!("Failed to delete config: {}", e))?;
    }

    // Clear database reference
    *state.database.write().await = None;

    // Delete database directory
    let db_path = get_database_path();
    if db_path.exists() {
        fs::remove_dir_all(&db_path)
            .map_err(|e| format!("Failed to delete database: {}", e))?;
    }

    Ok(())
}

/// Clear just the index database (keep config)
#[tauri::command]
async fn clear_index(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.stop_background().await;
    // Clear database reference
    *state.database.write().await = None;

    // Delete database directory
    let db_path = get_database_path();
    if db_path.exists() {
        fs::remove_dir_all(&db_path)
            .map_err(|e| format!("Failed to delete database: {}", e))?;
    }

    // Re-initialize the database
    let db = VectorDatabase::open(db_path).await?;
    *state.database.write().await = Some(Arc::new(db));

    Ok(())
}

#[tauri::command]
async fn save_config(folders: Vec<String>) -> Result<(), String> {
    // Keep other settings, like pause_on_battery.
    let config = load_config().await?.unwrap_or_default();
    write_config(&AppConfig { folders, onboarding_complete: true, schema_version: SCHEMA_VERSION, ..config })
}

#[tauri::command]
async fn set_pause_on_battery(enabled: bool, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let config = load_config().await?.unwrap_or_default();
    write_config(&AppConfig { pause_on_battery: enabled, ..config })?;
    check_power(&state.indexer, &state.battery_override).await;
    Ok(())
}

/// Pause the indexer on battery (if the setting is on) and resume it on AC.
/// `battery_override` is set when the user resumes anyway, until plugged in.
async fn check_power(indexer: &RwLock<Option<Indexer>>, battery_override: &AtomicBool) {
    let on_battery = tokio::task::spawn_blocking(power::on_battery).await.unwrap_or(false);
    if !on_battery {
        battery_override.store(false, Ordering::Relaxed);
    }
    let setting = load_config().await.ok().flatten().map_or(true, |c| c.pause_on_battery);
    let pause = on_battery && setting && !battery_override.load(Ordering::Relaxed);
    if let Some(indexer) = indexer.read().await.as_ref() {
        if let Err(e) = indexer.apply_battery_pause(pause).await {
            eprintln!("Battery pause failed: {e}");
        }
    }
}

fn write_config(config: &AppConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Failed to serialize config: {}", e))?;

    fs::write(get_config_path(), json)
        .map_err(|e| format!("Failed to write config file: {}", e))
}

#[tauri::command]
async fn load_config() -> Result<Option<AppConfig>, String> {
    let config_path = get_config_path();

    if !config_path.exists() {
        return Ok(None);
    }

    let contents = fs::read_to_string(&config_path)
        .map_err(|e| format!("Failed to read config file: {}", e))?;

    let config: AppConfig = serde_json::from_str(&contents)
        .map_err(|e| format!("Failed to parse config file: {}", e))?;

    Ok(Some(config))
}

#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();

    app.dialog()
        .file()
        .pick_folder(move |folder_path| {
            let _ = tx.send(folder_path);
        });

    match rx.recv() {
        Ok(Some(path)) => Ok(Some(path.to_string())),
        Ok(None) => Ok(None),
        Err(_) => Err("Failed to receive folder selection".to_string()),
    }
}

/// Format seconds into human-readable time string
fn format_time(total_seconds: f64) -> String {
    let hours = (total_seconds / 3600.0).floor() as u32;
    let minutes = ((total_seconds % 3600.0) / 60.0).floor() as u32;

    if hours > 0 {
        if minutes > 0 {
            format!("{}h {}min", hours, minutes)
        } else {
            format!("{}h", hours)
        }
    } else if minutes > 0 {
        format!("{}min", minutes)
    } else {
        "< 1min".to_string()
    }
}

/// Scan folders and return file counts, estimated indexing time and index size
#[tauri::command]
async fn scan_folders(folders: Vec<String>) -> Result<ScanResult, String> {
    let mut documents: u32 = 0;
    let mut images: u32 = 0;
    let mut audio: u32 = 0;
    let mut videos: u32 = 0;
    // Transcription time and transcript length scale with media length, so track bytes.
    let mut media_bytes: u64 = 0;

    for folder in folders {
        let folder_path = PathBuf::from(&folder);

        if !folder_path.exists() {
            continue;
        }

        for (path, priority, _) in files::walk(&folder_path) {
            match priority {
                Priority::Document => documents += 1,
                Priority::Image => images += 1,
                Priority::Audio | Priority::Video => {
                    if priority == Priority::Audio { audio += 1 } else { videos += 1 }
                    media_bytes += fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                }
            }
        }
    }

    let total = documents + images + audio + videos;

    // shortcut: rough rates measured on a first real index (debug build, M-series),
    // per file for documents and images, per MB for audio and video. Recalibrate
    // from `indexed_at` gaps in the files table once release builds are indexed.
    const SECS_PER_DOCUMENT: f64 = 3.0;
    const SECS_PER_IMAGE: f64 = 3.0;
    const SECS_PER_MEDIA_MB: f64 = 5.0;
    // About 5 KB on disk per chunk (768 float vector plus text and metadata).
    const BYTES_PER_CHUNK: f64 = 5_000.0;
    const CHUNKS_PER_DOCUMENT: f64 = 13.0;
    const CHUNKS_PER_IMAGE: f64 = 1.0;
    const CHUNKS_PER_MEDIA_MB: f64 = 0.3;

    let media_mb = media_bytes as f64 / 1_000_000.0;
    let estimated_seconds = documents as f64 * SECS_PER_DOCUMENT
        + images as f64 * SECS_PER_IMAGE
        + media_mb * SECS_PER_MEDIA_MB;
    let estimated_time = format_time(estimated_seconds);
    let estimated_index_bytes = ((documents as f64 * CHUNKS_PER_DOCUMENT
        + images as f64 * CHUNKS_PER_IMAGE
        + media_mb * CHUNKS_PER_MEDIA_MB)
        * BYTES_PER_CHUNK) as u64;

    Ok(ScanResult {
        documents,
        images,
        audio,
        videos,
        total,
        estimated_time,
        estimated_index_bytes,
    })
}

#[tauri::command]
async fn search(
    query: String,
    category: Option<String>,
    limit: Option<usize>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<search::SearchResult>, String> {
    let file_types: Option<Vec<String>> = match category {
        Some(c) => Some(files::extensions(&c).ok_or_else(|| format!("Unknown category: {c}"))?.into_iter().map(String::from).collect()),
        None => None,
    };
    let db = state.database.read().await.clone().ok_or("Database not initialized")?;
    let embedder = state.embedder().await?;
    let links = load_config().await?.map(|c| c.version_links).unwrap_or_default();
    search::search(&db, embedder, &query, file_types.as_deref(), &links, limit.unwrap_or(30).min(200)).await
}

/// Take `path` out of the version stack it shares with `others`
/// (`together: false`), or stack it with them (`true`).
#[tauri::command]
async fn link_versions(path: String, others: Vec<String>, together: bool) -> Result<(), String> {
    let mut config = load_config().await?.unwrap_or_default();
    versions::set_links(&mut config.version_links, &path, &others, together);
    write_config(&config)
}

/// Only paths Vault has indexed may be opened, so the frontend can't be
/// used to launch arbitrary apps or URLs through `open`.
async fn indexed_path(path: &str, state: &AppState) -> Result<(), String> {
    let db = state.database.read().await.clone().ok_or("Database not initialized")?;
    if !std::path::Path::new(path).is_absolute() || db.get_file(path).await?.is_none() {
        return Err("Not an indexed file".into());
    }
    Ok(())
}

fn run_open(args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .args(args)
        .status()
        .map_err(|e| format!("Failed to run open: {e}"))?;
    status.success().then_some(()).ok_or_else(|| "Could not open the file".into())
}

#[tauri::command]
async fn open_file(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    indexed_path(&path, &state).await?;
    run_open(&[&path])
}

#[tauri::command]
async fn reveal_in_finder(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    indexed_path(&path, &state).await?;
    run_open(&["-R", &path])
}

#[tauri::command]
fn get_model_status() -> models::ModelStatus {
    models::status(&models::models_dir(), models::MANIFEST)
}

/// Download missing model files, emitting `model-download-progress` events.
#[tauri::command]
async fn download_models(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.cancel_download.store(false, Ordering::Relaxed);
    models::download_all(&models::models_dir(), models::MANIFEST, &state.cancel_download, |p| {
        let _ = app.emit("model-download-progress", p);
    })
    .await
}

#[tauri::command]
fn cancel_model_download(state: tauri::State<'_, AppState>) {
    state.cancel_download.store(true, Ordering::Relaxed);
}

/// Initialize the database
#[tauri::command]
async fn init_database(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let db_path = get_database_path();

    // An index built before schema 3 can't be read; wipe it so the
    // frontend sees 0 indexed files and offers a rebuild via the estimate screen.
    let mut upgrade_from = None;
    if let Some(config) = load_config().await? {
        if config.schema_version < SCHEMA_VERSION {
            if config.schema_version < 3 && db_path.exists() {
                fs::remove_dir_all(&db_path)
                    .map_err(|e| format!("Failed to clear old index: {}", e))?;
            }
            upgrade_from = Some(config);
        }
    }

    let db = VectorDatabase::open(db_path).await?;
    if let Some(mut config) = upgrade_from {
        // Schema 4 added OCR: only images and PDFs have new text to find.
        if config.schema_version == 3 {
            let mut types = files::IMAGE_EXTENSIONS.to_vec();
            types.push("pdf");
            db.force_reindex(&types, false).await?;
        }
        // Schema 5 added the afconvert fallback: retry media that failed (ALAC and the like).
        if config.schema_version >= 3 {
            db.force_reindex(&["aac", "m4a", "mp4", "mov"], true).await?;
        }
        config.schema_version = SCHEMA_VERSION;
        write_config(&config)?;
    }
    *state.database.write().await = Some(Arc::new(db));
    Ok(())
}

/// Start indexing files
#[tauri::command]
async fn start_indexing(
    folders: Vec<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    // Ensure database is initialized
    let db = {
        let db_guard = state.database.read().await;
        db_guard.clone().ok_or("Database not initialized")?
    };

    // Replace any indexer and watcher from an earlier call (e.g. folders changed).
    state.stop_background().await;
    let embedder = state.embedder().await?;
    let mut indexer = Indexer::new(db.clone(), embedder);
    let mut progress_rx = indexer.start();
    // Queue what changed since the last run before watching for new changes.
    indexer.reconcile(&folders).await?;
    *state.indexer.write().await = Some(indexer);
    let folder_watcher = watcher::start(&folders, state.indexer.clone(), db)?;
    *state.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(folder_watcher);
    check_power(&state.indexer, &state.battery_override).await;

    // Spawn a task to emit progress events to the frontend
    let app_handle = app.clone();
    tokio::spawn(async move {
        while let Some(progress) = progress_rx.recv().await {
            // Emit progress to frontend
            let _ = app_handle.emit("indexing-progress", &progress);

            // If indexing is complete, send notification
            if !progress.is_indexing && progress.done_files() > 0 {
                let _ = app_handle.emit("indexing-complete", ());
            }
        }
    });

    Ok(())
}

/// Pause indexing
#[tauri::command]
async fn pause_indexing(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let indexer_guard = state.indexer.read().await;
    if let Some(indexer) = indexer_guard.as_ref() {
        indexer.pause().await
    } else {
        Err("No indexing in progress".to_string())
    }
}

/// Resume indexing
#[tauri::command]
async fn resume_indexing(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let indexer_guard = state.indexer.read().await;
    if let Some(indexer) = indexer_guard.as_ref() {
        // Resuming a battery pause means "keep going on battery this time".
        if indexer.get_progress().await.paused_on_battery {
            state.battery_override.store(true, Ordering::Relaxed);
        }
        indexer.resume().await
    } else {
        Err("No indexing in progress".to_string())
    }
}

/// Stop indexing
#[tauri::command]
async fn stop_indexing(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let indexer_guard = state.indexer.read().await;
    if let Some(indexer) = indexer_guard.as_ref() {
        indexer.stop().await
    } else {
        Err("No indexing in progress".to_string())
    }
}

/// Get current indexing progress
#[tauri::command]
async fn get_indexing_progress(state: tauri::State<'_, AppState>) -> Result<IndexingProgress, String> {
    let indexer_guard = state.indexer.read().await;
    if let Some(indexer) = indexer_guard.as_ref() {
        Ok(indexer.get_progress().await)
    } else {
        Ok(IndexingProgress::default())
    }
}

/// Get count of indexed files
#[tauri::command]
async fn get_indexed_count(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let db_guard = state.database.read().await;
    if let Some(db) = db_guard.as_ref() {
        db.count().await
    } else {
        Ok(0)
    }
}

/// Check if a file is indexed
#[tauri::command]
async fn is_file_indexed(
    file_path: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let db_guard = state.database.read().await;
    if let Some(db) = db_guard.as_ref() {
        db.exists(&file_path).await
    } else {
        Ok(false)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState {
            database: Arc::new(RwLock::new(None)),
            indexer: Arc::new(RwLock::new(None)),
            embedder: OnceCell::new(),
            cancel_download: Arc::new(AtomicBool::new(false)),
            watcher: std::sync::Mutex::new(None),
            battery_override: Arc::new(AtomicBool::new(false)),
        })
        .setup(|app| {
            let state = app.state::<AppState>();
            let (indexer, battery_override) = (state.indexer.clone(), state.battery_override.clone());
            // shortcut: polls every 30s; use an IOKit power-source notification if the delay matters.
            tauri::async_runtime::spawn(async move {
                loop {
                    check_power(&indexer, &battery_override).await;
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            search,
            link_versions,
            open_file,
            reveal_in_finder,
            get_model_status,
            download_models,
            cancel_model_download,
            reset_app,
            clear_index,
            save_config,
            set_pause_on_battery,
            load_config,
            pick_folder,
            scan_folders,
            init_database,
            start_indexing,
            pause_indexing,
            resume_indexing,
            stop_indexing,
            get_indexing_progress,
            get_indexed_count,
            is_file_indexed,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_config_without_schema_version_needs_rebuild() {
        let old: AppConfig =
            serde_json::from_str(r#"{"folders":["/tmp"],"onboarding_complete":true}"#).unwrap();
        assert_eq!(old.schema_version, 0);
        assert!(old.schema_version < SCHEMA_VERSION);
        // Configs from before the setting existed pause on battery.
        assert!(old.pause_on_battery);
        assert!(old.version_links.is_empty());
    }
}
