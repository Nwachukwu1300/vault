//! Local LanceDB index: one `files` row per file (status, hash, errors) and
//! one `chunks` row per chunk, each with its own 768-dim vector. Full-text
//! indexes on chunk text and file names back keyword search.

use arrow_array::{
    Array, ArrayRef, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray, TimestampMillisecondArray, UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef, TimeUnit};
use futures::TryStreamExt;
use lancedb::index::scalar::{FtsIndexBuilder, FullTextSearchQuery};
use lancedb::index::Index;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use lancedb::table::OptimizeAction;
use lancedb::{connect, Table};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::embedding::VECTOR_DIMENSION;

const FILES: &str = "files";
const CHUNKS: &str = "chunks";

pub const STATUS_INDEXED: &str = "indexed";
pub const STATUS_FAILED: &str = "failed";

/// Quote a value for a LanceDB SQL filter. Every filter goes through this.
pub fn sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Stable id for a path, so re-indexing a file replaces its rows.
pub fn file_id(path: &str) -> String {
    format!("{:x}", Sha256::digest(path.as_bytes()))[..32].to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub file_id: String,
    pub file_path: String,
    pub file_name: String,
    pub file_type: String,
    pub extension: String,
    pub size_bytes: i64,
    pub last_modified: i64,
    pub content_hash: String,
    pub indexed_at: i64,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkRow {
    pub chunk_index: u32,
    pub text: String,
    pub page: Option<u32>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub vector: Vec<f32>,
}

/// LanceDB's guidance: below ~100k rows a flat (brute force) vector scan is
/// fast enough; above it, build an ANN index.
const VECTOR_INDEX_MIN_ROWS: usize = 100_000;

/// A chunk returned by keyword or vector search.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkHit {
    pub file_id: String,
    pub chunk_index: u32,
    pub text: String,
    pub page: Option<u32>,
    pub start_ms: Option<i64>,
}

/// File details a search result shows.
#[derive(Debug, Clone, PartialEq)]
pub struct FileInfo {
    pub file_id: String,
    pub file_path: String,
    pub file_name: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub last_modified: i64,
    pub content_hash: String,
}

/// Filter for `path` itself and anything inside it as a folder.
fn under(path: &str) -> String {
    let dir = path.trim_end_matches('/');
    format!(
        "file_path = {} OR file_path LIKE {} ESCAPE '\\'",
        sql_str(path),
        sql_str(&format!("{}/%", like_escape(dir)))
    )
}

/// Escape `%`, `_` and `\` for a LIKE pattern (used with `ESCAPE '\'`).
fn like_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '%' | '_' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}

const FILE_INFO_COLUMNS: [&str; 7] =
    ["file_id", "file_path", "file_name", "file_type", "size_bytes", "last_modified", "content_hash"];
const CHUNK_HIT_COLUMNS: [&str; 5] = ["file_id", "chunk_index", "text", "page", "start_ms"];

/// What the indexer needs to decide whether a file must be redone.
#[derive(Debug, Clone, PartialEq)]
pub struct FileMeta {
    pub file_id: String,
    pub last_modified: i64,
    pub content_hash: String,
    pub status: String,
}

pub struct VectorDatabase {
    files: Table,
    chunks: Table,
    /// The indexer and the folder watcher both call finish_batch; two index
    /// rebuilds at once conflict and one is lost.
    finishing: tokio::sync::Mutex<()>,
}

fn ms() -> DataType {
    DataType::Timestamp(TimeUnit::Millisecond, None)
}

fn vector_field() -> Arc<Field> {
    Arc::new(Field::new("item", DataType::Float32, true))
}

fn files_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("file_id", DataType::Utf8, false),
        Field::new("file_path", DataType::Utf8, false),
        Field::new("file_name", DataType::Utf8, false),
        Field::new("file_type", DataType::Utf8, false),
        Field::new("extension", DataType::Utf8, false),
        Field::new("size_bytes", DataType::Int64, false),
        Field::new("last_modified", ms(), false),
        Field::new("content_hash", DataType::Utf8, false),
        Field::new("indexed_at", ms(), false),
        Field::new("status", DataType::Utf8, false),
        Field::new("error", DataType::Utf8, true),
    ]))
}

fn chunks_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("chunk_id", DataType::Utf8, false),
        Field::new("file_id", DataType::Utf8, false),
        Field::new("file_path", DataType::Utf8, false),
        Field::new("chunk_index", DataType::UInt32, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("page", DataType::UInt32, true),
        Field::new("start_ms", DataType::Int64, true),
        Field::new("end_ms", DataType::Int64, true),
        Field::new(
            "vector",
            DataType::FixedSizeList(vector_field(), VECTOR_DIMENSION as i32),
            false,
        ),
    ]))
}

fn err(what: &str) -> impl Fn(lancedb::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

impl VectorDatabase {
    pub async fn open(db_path: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&db_path).map_err(|e| format!("Failed to create database directory: {e}"))?;
        let conn = connect(&db_path.to_string_lossy())
            .execute()
            .await
            .map_err(err("Failed to connect to LanceDB"))?;
        let names = conn.table_names().execute().await.map_err(err("Failed to list tables"))?;
        let open = async |name: &str, schema: SchemaRef| -> Result<Table, String> {
            if names.iter().any(|n| n == name) {
                conn.open_table(name).execute().await.map_err(err("Failed to open table"))
            } else {
                conn.create_empty_table(name, schema).execute().await.map_err(err("Failed to create table"))
            }
        };
        let files = open(FILES, files_schema()).await?;
        let chunks = open(CHUNKS, chunks_schema()).await?;
        Ok(Self { files, chunks, finishing: tokio::sync::Mutex::new(()) })
    }

    pub async fn get_file(&self, path: &str) -> Result<Option<FileMeta>, String> {
        let batches: Vec<RecordBatch> = self
            .files
            .query()
            .only_if(format!("file_path = {}", sql_str(path)))
            .select(Select::columns(&["file_id", "last_modified", "content_hash", "status"]))
            .limit(1)
            .execute()
            .await
            .map_err(err("Failed to query"))?
            .try_collect()
            .await
            .map_err(err("Failed to collect results"))?;
        let Some(b) = batches.iter().find(|b| b.num_rows() > 0) else {
            return Ok(None);
        };
        Ok(Some(FileMeta {
            file_id: str_col(b, "file_id")?.value(0).to_string(),
            last_modified: col::<TimestampMillisecondArray>(b, "last_modified")?.value(0),
            content_hash: str_col(b, "content_hash")?.value(0).to_string(),
            status: str_col(b, "status")?.value(0).to_string(),
        }))
    }

    /// Replace everything stored for a file: its chunks, then its row.
    /// Chunks go first so a crash in between leaves the old mtime on the
    /// row, and the file is simply redone next run.
    pub async fn replace_file(&self, file: &FileRow, chunks: &[ChunkRow]) -> Result<(), String> {
        self.chunks
            .delete(&format!("file_id = {}", sql_str(&file.file_id)))
            .await
            .map_err(err("Failed to delete old chunks"))?;
        if !chunks.is_empty() {
            self.chunks
                .add(chunks_batch(file, chunks)?)
                .execute()
                .await
                .map_err(err("Failed to insert chunks"))?;
        }
        let batch = files_batch(std::slice::from_ref(file))?;
        let mut merge = self.files.merge_insert(&["file_path"]);
        merge.when_matched_update_all(None).when_not_matched_insert_all();
        merge
            .execute(Box::new(RecordBatchIterator::new(vec![Ok(batch)], files_schema())))
            .await
            .map_err(err("Failed to save file row"))?;
        Ok(())
    }

    /// The file's bytes didn't change, only its mtime: just record the new one.
    pub async fn touch(&self, file_id: &str, last_modified: i64) -> Result<(), String> {
        self.files
            .update()
            .only_if(format!("file_id = {}", sql_str(file_id)))
            .column("last_modified", format!("arrow_cast({last_modified}, 'Timestamp(Millisecond, None)')"))
            .execute()
            .await
            .map_err(err("Failed to update file"))?;
        Ok(())
    }

    /// Mark every file with one of these extensions (only failed ones if
    /// `failed_only`) as out of date, so the next catch-up re-indexes it.
    /// Its old chunks stay searchable until then.
    pub async fn force_reindex(&self, extensions: &[&str], failed_only: bool) -> Result<(), String> {
        let list = extensions.iter().map(|e| sql_str(e)).collect::<Vec<_>>().join(", ");
        let mut filter = format!("file_type IN ({list})");
        if failed_only {
            filter.push_str(&format!(" AND status = {}", sql_str(STATUS_FAILED)));
        }
        self.files
            .update()
            .only_if(filter)
            // An empty hash also skips the "same bytes, just touch it" shortcut.
            .column("content_hash", "''")
            .column("last_modified", "arrow_cast(0, 'Timestamp(Millisecond, None)')")
            .execute()
            .await
            .map_err(err("Failed to mark files for re-indexing"))?;
        Ok(())
    }

    /// Every stored file at or under `path` (a file or a folder), as
    /// path -> last_modified. With no path, every stored file.
    pub async fn files_under(&self, path: Option<&str>) -> Result<HashMap<String, i64>, String> {
        let mut query = self.files.query().select(Select::columns(&["file_path", "last_modified"]));
        if let Some(p) = path {
            query = query.only_if(under(p));
        }
        let mut out = HashMap::new();
        for b in collect(query).await? {
            let (paths, mtimes) = (str_col(&b, "file_path")?, col::<TimestampMillisecondArray>(&b, "last_modified")?);
            for i in 0..b.num_rows() {
                out.insert(paths.value(i).to_string(), mtimes.value(i));
            }
        }
        Ok(out)
    }

    /// Forget a deleted file, or everything under a deleted folder.
    pub async fn delete_under(&self, path: &str) -> Result<(), String> {
        let filter = under(path);
        self.chunks.delete(&filter).await.map_err(err("Failed to delete chunks"))?;
        self.files.delete(&filter).await.map_err(err("Failed to delete file"))?;
        Ok(())
    }

    /// A file or folder was renamed or moved: point its rows at the new
    /// path without re-embedding anything.
    pub async fn move_path(&self, from: &str, to: &str) -> Result<(), String> {
        for old in self.files_under(Some(from)).await?.into_keys() {
            let new = format!("{to}{}", &old[from.len()..]);
            let (old_id, new_id) = (sql_str(&file_id(&old)), file_id(&new));
            let name = std::path::Path::new(&new).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.chunks
                .update()
                .only_if(format!("file_id = {old_id}"))
                .column("file_id", sql_str(&new_id))
                .column("file_path", sql_str(&new))
                .column("chunk_id", format!("concat({}, CAST(chunk_index AS VARCHAR))", sql_str(&format!("{new_id}:"))))
                .execute()
                .await
                .map_err(err("Failed to move chunks"))?;
            self.files
                .update()
                .only_if(format!("file_id = {old_id}"))
                .column("file_id", sql_str(&new_id))
                .column("file_path", sql_str(&new))
                .column("file_name", sql_str(&name))
                .execute()
                .await
                .map_err(err("Failed to move file"))?;
        }
        Ok(())
    }

    pub async fn exists(&self, path: &str) -> Result<bool, String> {
        Ok(self.get_file(path).await?.is_some_and(|f| f.status == STATUS_INDEXED))
    }

    /// Files indexed successfully.
    pub async fn count(&self) -> Result<usize, String> {
        self.files
            .count_rows(Some(format!("status = {}", sql_str(STATUS_INDEXED))))
            .await
            .map_err(err("Failed to count"))
    }

    pub async fn count_chunks(&self) -> Result<usize, String> {
        self.chunks.count_rows(None).await.map_err(err("Failed to count"))
    }

    /// Indexed files whose name contains `query` (case-insensitive).
    pub async fn search_names(&self, query: &str, limit: usize) -> Result<Vec<FileInfo>, String> {
        let pattern = sql_str(&format!("%{}%", like_escape(&query.to_lowercase())));
        let filter = format!(
            "status = {} AND lower(file_name) LIKE {pattern} ESCAPE '\\'",
            sql_str(STATUS_INDEXED)
        );
        let batches = collect(
            self.files.query().only_if(filter).select(Select::columns(&FILE_INFO_COLUMNS)).limit(limit),
        )
        .await?;
        file_infos(&batches)
    }

    /// BM25 keyword search over chunk text. Empty until the first
    /// `finish_batch` has built the text index.
    pub async fn search_text(&self, query: &str, limit: usize) -> Result<Vec<ChunkHit>, String> {
        let indices = self.chunks.list_indices().await.map_err(err("Failed to list indexes"))?;
        if !indices.iter().any(|i| i.columns.iter().any(|c| c == "text")) {
            return Ok(Vec::new());
        }
        let batches = collect(
            self.chunks
                .query()
                .full_text_search(FullTextSearchQuery::new(query.to_string()))
                .select(Select::columns(&CHUNK_HIT_COLUMNS))
                .limit(limit),
        )
        .await?;
        chunk_hits(&batches)
    }

    /// Nearest chunks to a query vector, closest first.
    pub async fn search_vector(&self, vector: &[f32], limit: usize) -> Result<Vec<ChunkHit>, String> {
        let query = self
            .chunks
            .query()
            .nearest_to(vector)
            .map_err(err("Bad query vector"))?
            .select(Select::columns(&CHUNK_HIT_COLUMNS))
            .limit(limit);
        chunk_hits(&collect(query).await?)
    }

    pub async fn files_by_id(&self, ids: &[String]) -> Result<Vec<FileInfo>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let list = ids.iter().map(|i| sql_str(i)).collect::<Vec<_>>().join(", ");
        let batches = collect(
            self.files
                .query()
                .only_if(format!("file_id IN ({list}) AND status = {}", sql_str(STATUS_INDEXED)))
                .select(Select::columns(&FILE_INFO_COLUMNS)),
        )
        .await?;
        file_infos(&batches)
    }

    /// Every chunk's text and vector for these files, as (file_id, text, vector).
    pub async fn chunk_contents(&self, ids: &[String]) -> Result<Vec<(String, String, Vec<f32>)>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let list = ids.iter().map(|i| sql_str(i)).collect::<Vec<_>>().join(", ");
        let batches = collect(
            self.chunks
                .query()
                .only_if(format!("file_id IN ({list})"))
                .select(Select::columns(&["file_id", "text", "vector"])),
        )
        .await?;
        let mut out = Vec::new();
        for b in &batches {
            let (id, text) = (str_col(b, "file_id")?, str_col(b, "text")?);
            let vectors = col::<FixedSizeListArray>(b, "vector")?;
            let values = vectors
                .values()
                .as_any()
                .downcast_ref::<Float32Array>()
                .ok_or("Column vector has the wrong type")?;
            for i in 0..b.num_rows() {
                let start = vectors.value_offset(i) as usize;
                let vector = values.values()[start..start + VECTOR_DIMENSION].to_vec();
                out.push((id.value(i).to_string(), text.value(i).to_string(), vector));
            }
        }
        Ok(out)
    }

    /// After an indexing run: merge the many small writes into larger
    /// fragments, then rebuild the full-text indexes over the new rows.
    pub async fn finish_batch(&self) -> Result<(), String> {
        let _one_at_a_time = self.finishing.lock().await;
        for (table, column) in [(&self.chunks, "text"), (&self.files, "file_name")] {
            table.optimize(OptimizeAction::All).await.map_err(err("Failed to compact table"))?;
            if table.count_rows(None).await.map_err(err("Failed to count"))? == 0 {
                continue;
            }
            table
                .create_index(&[column], Index::FTS(FtsIndexBuilder::default()))
                .replace(true)
                .execute()
                .await
                .map_err(err("Failed to build text index"))?;
        }
        // optimize() above folds new rows into an existing vector index, so
        // it only has to be built once.
        let has_vector_index = self
            .chunks
            .list_indices()
            .await
            .map_err(err("Failed to list indexes"))?
            .iter()
            .any(|i| i.columns.iter().any(|c| c == "vector"));
        if !has_vector_index && self.count_chunks().await? >= VECTOR_INDEX_MIN_ROWS {
            self.chunks
                .create_index(&["vector"], Index::Auto)
                .execute()
                .await
                .map_err(err("Failed to build vector index"))?;
        }
        Ok(())
    }

    /// Eval: every chunk as (file_path, page, start_ms, end_ms, text), in file order.
    #[cfg(test)]
    pub async fn all_chunks(&self) -> Result<Vec<(String, Option<u32>, Option<i64>, Option<i64>, String)>, String> {
        let query = self.chunks.query().select(Select::columns(&["file_path", "chunk_index", "page", "start_ms", "end_ms", "text"]));
        let mut out = Vec::new();
        for b in collect(query).await? {
            let (path, text) = (str_col(&b, "file_path")?, str_col(&b, "text")?);
            let index = col::<UInt32Array>(&b, "chunk_index")?;
            let page = col::<UInt32Array>(&b, "page")?;
            let (start, end) = (col::<Int64Array>(&b, "start_ms")?, col::<Int64Array>(&b, "end_ms")?);
            for i in 0..b.num_rows() {
                out.push((
                    (path.value(i).to_string(), index.value(i)),
                    page.is_valid(i).then(|| page.value(i)),
                    start.is_valid(i).then(|| start.value(i)),
                    end.is_valid(i).then(|| end.value(i)),
                    text.value(i).to_string(),
                ));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out.into_iter().map(|((path, _), page, start, end, text)| (path, page, start, end, text)).collect())
    }

    /// Test setup: many new files in two writes instead of several per file.
    #[cfg(test)]
    pub async fn bulk_insert(&self, files: &[(FileRow, Vec<ChunkRow>)]) -> Result<(), String> {
        let chunks = files.iter().map(|(f, c)| chunks_batch(f, c)).collect::<Result<Vec<_>, _>>()?;
        self.chunks
            .add(chunks)
            .execute()
            .await
            .map_err(err("Failed to insert chunks"))?;
        let rows: Vec<FileRow> = files.iter().map(|(f, _)| f.clone()).collect();
        self.files.add(files_batch(&rows)?).execute().await.map_err(err("Failed to insert files"))?;
        Ok(())
    }
}

async fn collect(query: impl ExecutableQuery) -> Result<Vec<RecordBatch>, String> {
    query
        .execute()
        .await
        .map_err(err("Search failed"))?
        .try_collect()
        .await
        .map_err(err("Failed to read search results"))
}

fn file_infos(batches: &[RecordBatch]) -> Result<Vec<FileInfo>, String> {
    let mut out = Vec::new();
    for b in batches {
        let (id, path, name, ty) =
            (str_col(b, "file_id")?, str_col(b, "file_path")?, str_col(b, "file_name")?, str_col(b, "file_type")?);
        let hash = str_col(b, "content_hash")?;
        let size = col::<Int64Array>(b, "size_bytes")?;
        let mtime = col::<TimestampMillisecondArray>(b, "last_modified")?;
        for i in 0..b.num_rows() {
            out.push(FileInfo {
                file_id: id.value(i).into(),
                file_path: path.value(i).into(),
                file_name: name.value(i).into(),
                file_type: ty.value(i).into(),
                size_bytes: size.value(i),
                last_modified: mtime.value(i),
                content_hash: hash.value(i).into(),
            });
        }
    }
    Ok(out)
}

fn chunk_hits(batches: &[RecordBatch]) -> Result<Vec<ChunkHit>, String> {
    let mut out = Vec::new();
    for b in batches {
        let (id, text) = (str_col(b, "file_id")?, str_col(b, "text")?);
        let index = col::<UInt32Array>(b, "chunk_index")?;
        let page = col::<UInt32Array>(b, "page")?;
        let start = col::<Int64Array>(b, "start_ms")?;
        for i in 0..b.num_rows() {
            out.push(ChunkHit {
                file_id: id.value(i).into(),
                chunk_index: index.value(i),
                text: text.value(i).into(),
                page: page.is_valid(i).then(|| page.value(i)),
                start_ms: start.is_valid(i).then(|| start.value(i)),
            });
        }
    }
    Ok(out)
}

pub(crate) fn col<'a, T: 'static>(b: &'a RecordBatch, name: &str) -> Result<&'a T, String> {
    b.column_by_name(name)
        .ok_or_else(|| format!("Column {name} missing"))?
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| format!("Column {name} has the wrong type"))
}

pub(crate) fn str_col<'a>(b: &'a RecordBatch, name: &str) -> Result<&'a StringArray, String> {
    col::<StringArray>(b, name)
}

fn batch_err(e: arrow_schema::ArrowError) -> String {
    format!("Failed to build record batch: {e}")
}

fn files_batch(rows: &[FileRow]) -> Result<RecordBatch, String> {
    let s = |f: fn(&FileRow) -> &str| -> ArrayRef { Arc::new(StringArray::from_iter_values(rows.iter().map(f))) };
    let columns: Vec<ArrayRef> = vec![
        s(|r| &r.file_id),
        s(|r| &r.file_path),
        s(|r| &r.file_name),
        s(|r| &r.file_type),
        s(|r| &r.extension),
        Arc::new(Int64Array::from_iter_values(rows.iter().map(|r| r.size_bytes))),
        Arc::new(TimestampMillisecondArray::from_iter_values(rows.iter().map(|r| r.last_modified))),
        s(|r| &r.content_hash),
        Arc::new(TimestampMillisecondArray::from_iter_values(rows.iter().map(|r| r.indexed_at))),
        s(|r| &r.status),
        Arc::new(StringArray::from_iter(rows.iter().map(|r| r.error.as_deref()))),
    ];
    RecordBatch::try_new(files_schema(), columns).map_err(batch_err)
}

fn chunks_batch(file: &FileRow, chunks: &[ChunkRow]) -> Result<RecordBatch, String> {
    if let Some(c) = chunks.iter().find(|c| c.vector.len() != VECTOR_DIMENSION) {
        return Err(format!("Chunk {} has a {}-dim vector", c.chunk_index, c.vector.len()));
    }
    let n = chunks.len();
    let same = |v: &str| -> ArrayRef { Arc::new(StringArray::from_iter_values(std::iter::repeat_n(v, n))) };
    let vectors = Float32Array::from_iter_values(chunks.iter().flat_map(|c| c.vector.iter().copied()));
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            chunks.iter().map(|c| format!("{}:{}", file.file_id, c.chunk_index)),
        )),
        same(&file.file_id),
        same(&file.file_path),
        Arc::new(UInt32Array::from_iter_values(chunks.iter().map(|c| c.chunk_index))),
        Arc::new(StringArray::from_iter_values(chunks.iter().map(|c| c.text.as_str()))),
        Arc::new(UInt32Array::from_iter(chunks.iter().map(|c| c.page))),
        Arc::new(Int64Array::from_iter(chunks.iter().map(|c| c.start_ms))),
        Arc::new(Int64Array::from_iter(chunks.iter().map(|c| c.end_ms))),
        Arc::new(
            FixedSizeListArray::try_new(vector_field(), VECTOR_DIMENSION as i32, Arc::new(vectors), None)
                .map_err(batch_err)?,
        ),
    ];
    RecordBatch::try_new(chunks_schema(), columns).map_err(batch_err)
}

/// `~/Library/Application Support/com.vault.app/lancedb` on macOS.
pub fn get_database_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.vault.app")
        .join("lancedb")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn file_row(path: &str, mtime: i64, hash: &str) -> FileRow {
        FileRow {
            file_id: file_id(path),
            file_path: path.into(),
            file_name: path.rsplit('/').next().unwrap().into(),
            file_type: "md".into(),
            extension: "md".into(),
            size_bytes: 10,
            last_modified: mtime,
            content_hash: hash.into(),
            indexed_at: 1,
            status: STATUS_INDEXED.into(),
            error: None,
        }
    }

    pub fn chunk_row(i: u32, text: &str) -> ChunkRow {
        let mut vector = vec![0.0; VECTOR_DIMENSION];
        vector[i as usize % VECTOR_DIMENSION] = 1.0;
        ChunkRow { chunk_index: i, text: text.into(), page: Some(i + 1), start_ms: None, end_ms: None, vector }
    }

    #[test]
    fn sql_str_escapes_quotes() {
        assert_eq!(sql_str("O'Brien's notes"), "'O''Brien''s notes'");
        assert_eq!(file_id("/a").len(), 32);
        assert_ne!(file_id("/a"), file_id("/b"));
    }

    #[tokio::test]
    async fn replace_touch_delete_with_awkward_paths() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        let path = "/Users/me/Documents/O'Brien – café 日本/it's.md";

        assert_eq!(db.get_file(path).await.unwrap(), None);
        db.replace_file(&file_row(path, 100, "h1"), &[chunk_row(0, "a"), chunk_row(1, "b"), chunk_row(2, "c")])
            .await
            .unwrap();
        let meta = db.get_file(path).await.unwrap().unwrap();
        assert_eq!((meta.last_modified, meta.content_hash.as_str()), (100, "h1"));
        assert_eq!((db.count().await.unwrap(), db.count_chunks().await.unwrap()), (1, 3));

        // Re-indexing with fewer chunks leaves no stale ones, and one file row.
        db.replace_file(&file_row(path, 200, "h2"), &[chunk_row(0, "a2")]).await.unwrap();
        assert_eq!((db.count().await.unwrap(), db.count_chunks().await.unwrap()), (1, 1));

        db.touch(&file_id(path), 300).await.unwrap();
        let meta = db.get_file(path).await.unwrap().unwrap();
        assert_eq!((meta.last_modified, meta.content_hash.as_str()), (300, "h2"));

        // A different file with a similar path is untouched by the delete.
        db.replace_file(&file_row("/Users/me/it's.md", 1, "x"), &[chunk_row(0, "z")]).await.unwrap();
        db.delete_under(path).await.unwrap();
        assert_eq!(db.get_file(path).await.unwrap(), None);
        assert_eq!((db.count().await.unwrap(), db.count_chunks().await.unwrap()), (1, 1));
    }

    #[tokio::test]
    async fn failed_files_are_not_counted() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        let mut row = file_row("/scan.pdf", 1, "h");
        row.status = STATUS_FAILED.into();
        row.error = Some("No text found (needs OCR)".into());
        db.replace_file(&row, &[]).await.unwrap();
        assert_eq!(db.count().await.unwrap(), 0);
        assert!(!db.exists("/scan.pdf").await.unwrap());
        assert_eq!(db.get_file("/scan.pdf").await.unwrap().unwrap().status, STATUS_FAILED);
    }

    #[tokio::test]
    async fn force_reindex_marks_only_listed_types() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        for (path, ext) in [("/a/scan.pdf", "pdf"), ("/a/photo.jpg", "jpg"), ("/a/notes.md", "md")] {
            let mut row = file_row(path, 100, "h");
            row.file_type = ext.into();
            db.replace_file(&row, &[chunk_row(0, "kept")]).await.unwrap();
        }
        for (path, status) in [("/a/he_aac.m4a", STATUS_FAILED), ("/a/memo.m4a", STATUS_INDEXED)] {
            let mut row = file_row(path, 100, "h");
            (row.file_type, row.status) = ("m4a".into(), status.into());
            db.replace_file(&row, &[chunk_row(0, "kept")]).await.unwrap();
        }
        db.force_reindex(&["pdf", "jpg"], false).await.unwrap();
        db.force_reindex(&["m4a"], true).await.unwrap();
        let mtimes = db.files_under(None).await.unwrap();
        assert_eq!((mtimes["/a/scan.pdf"], mtimes["/a/photo.jpg"], mtimes["/a/notes.md"]), (0, 0, 100));
        assert_eq!((mtimes["/a/he_aac.m4a"], mtimes["/a/memo.m4a"]), (0, 100));
        assert_eq!(db.get_file("/a/scan.pdf").await.unwrap().unwrap().content_hash, "");
        assert_eq!(db.get_file("/a/notes.md").await.unwrap().unwrap().content_hash, "h");
        // Old chunks stay searchable until each file is redone.
        assert_eq!(db.count_chunks().await.unwrap(), 5);
    }

    #[tokio::test]
    async fn search_queries() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        db.replace_file(&file_row("/d/Q3_budget.md", 1, "a"), &[chunk_row(0, "quarterly budget for lagos"), chunk_row(1, "hiring")])
            .await
            .unwrap();
        db.replace_file(&file_row("/d/Q3xbudget.md", 1, "b"), &[chunk_row(2, "unrelated notes")]).await.unwrap();
        let mut failed = file_row("/d/budget_scan.pdf", 1, "c");
        failed.status = STATUS_FAILED.into();
        db.replace_file(&failed, &[]).await.unwrap();

        // No text index yet: keyword search is empty, not an error.
        assert!(db.search_text("budget", 10).await.unwrap().is_empty());
        db.finish_batch().await.unwrap();

        // `_` is literal, not a wildcard; failed files never show up.
        let names: Vec<String> = db.search_names("q3_", 10).await.unwrap().into_iter().map(|f| f.file_name).collect();
        assert_eq!(names, vec!["Q3_budget.md"]);
        assert_eq!(db.search_names("BUDGET", 10).await.unwrap().len(), 2);
        assert!(db.search_names("it's", 10).await.unwrap().is_empty());

        let hits = db.search_text("lagos", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].file_id.as_str(), hits[0].page), (file_id("/d/Q3_budget.md").as_str(), Some(1)));

        // chunk_row(2) has a one-hot vector at index 2.
        let mut q = vec![0.0; VECTOR_DIMENSION];
        q[2] = 1.0;
        assert_eq!(db.search_vector(&q, 1).await.unwrap()[0].file_id, file_id("/d/Q3xbudget.md"));

        let infos = db.files_by_id(&[file_id("/d/Q3_budget.md"), file_id("/d/budget_scan.pdf")]).await.unwrap();
        assert_eq!(infos.len(), 1);
    }

    #[tokio::test]
    async fn move_and_delete_paths() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        for (p, i) in [("/d/a/one.md", 0), ("/d/a/sub/two.md", 1), ("/d/ab/three.md", 2), ("/d/it's.md", 3)] {
            db.replace_file(&file_row(p, 1, p), &[chunk_row(i, "text")]).await.unwrap();
        }

        // Folder rename moves everything inside, but not the "/d/ab" sibling.
        db.move_path("/d/a", "/d/b").await.unwrap();
        let mut paths: Vec<_> = db.files_under(None).await.unwrap().into_keys().collect();
        paths.sort();
        assert_eq!(paths, ["/d/ab/three.md", "/d/b/one.md", "/d/b/sub/two.md", "/d/it's.md"]);
        let moved = db.get_file("/d/b/sub/two.md").await.unwrap().unwrap();
        assert_eq!(moved.file_id, file_id("/d/b/sub/two.md"));
        // Its chunk followed it: vector search finds it under the new id.
        let mut q = vec![0.0; VECTOR_DIMENSION];
        q[1] = 1.0;
        assert_eq!(db.search_vector(&q, 1).await.unwrap()[0].file_id, moved.file_id);
        db.finish_batch().await.unwrap();
        assert_eq!(db.search_names("two", 5).await.unwrap()[0].file_path, "/d/b/sub/two.md");

        // Single-file rename with a quote in the name.
        db.move_path("/d/it's.md", "/d/its.md").await.unwrap();
        assert!(db.get_file("/d/its.md").await.unwrap().is_some());

        db.delete_under("/d/b").await.unwrap();
        db.delete_under("/d/its.md").await.unwrap();
        assert_eq!(db.files_under(None).await.unwrap().into_keys().collect::<Vec<_>>(), ["/d/ab/three.md"]);
        assert_eq!(db.count_chunks().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn finish_batch_on_empty_and_full_tables() {
        let dir = tempfile::tempdir().unwrap();
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        db.finish_batch().await.unwrap();
        db.replace_file(&file_row("/n.md", 1, "h"), &[chunk_row(0, "quarterly budget")]).await.unwrap();
        db.finish_batch().await.unwrap();
        // Reopening sees the same data.
        drop(db);
        let db = VectorDatabase::open(dir.path().join("db")).await.unwrap();
        assert_eq!(db.count_chunks().await.unwrap(), 1);
    }

    /// The indexer and watcher can finish batches at the same moment.
    #[tokio::test(flavor = "multi_thread")]
    async fn concurrent_finish_batches_both_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let db = std::sync::Arc::new(VectorDatabase::open(dir.path().join("db")).await.unwrap());
        for round in 0..5 {
            db.replace_file(&file_row(&format!("/f{round}.md"), 1, "h"), &[chunk_row(0, "quarterly budget")]).await.unwrap();
            let (a, b) = (db.clone(), db.clone());
            let (ra, rb) = tokio::join!(tokio::spawn(async move { a.finish_batch().await }), tokio::spawn(async move { b.finish_batch().await }));
            ra.unwrap().unwrap();
            rb.unwrap().unwrap();
        }
        assert_eq!(db.search_text("quarterly", 10).await.unwrap().len(), 5);
    }
}
