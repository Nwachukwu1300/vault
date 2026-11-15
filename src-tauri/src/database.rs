//! Local LanceDB index: one `files` row per file (status, hash, errors) and
//! one `chunks` row per chunk, each with its own 768-dim vector. Full-text
//! indexes on chunk text and file names back keyword search.

use arrow_array::{
    Array, ArrayRef, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray, TimestampMillisecondArray, UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef, TimeUnit};
use futures::TryStreamExt;
use lancedb::index::scalar::FtsIndexBuilder;
use lancedb::index::Index;
use lancedb::query::{ExecutableQuery, QueryBase, Select};
use lancedb::table::OptimizeAction;
use lancedb::{connect, Table};
use sha2::{Digest, Sha256};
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
        Ok(Self { files, chunks })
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

    pub async fn delete_file(&self, path: &str) -> Result<(), String> {
        let id = sql_str(&file_id(path));
        self.chunks.delete(&format!("file_id = {id}")).await.map_err(err("Failed to delete chunks"))?;
        self.files.delete(&format!("file_id = {id}")).await.map_err(err("Failed to delete file"))?;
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

    /// After an indexing run: merge the many small writes into larger
    /// fragments, then rebuild the full-text indexes over the new rows.
    pub async fn finish_batch(&self) -> Result<(), String> {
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
        Ok(())
    }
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
        db.delete_file(path).await.unwrap();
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
}
