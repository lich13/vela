//! Complete upstream errors, kept outside the small journal index.
//!
//! They live in one private SQLite file, a row per error. A row holds what
//! used to be one file per error, compressed: a line of JSON for the headers
//! and the body after it.
use crate::{errors::code, storage};
use base64::{engine::general_purpose::STANDARD, Engine};
use parking_lot::RwLock;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, BufRead, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

const MEMORY: usize = 2 * 1024 * 1024;
const META_LIMIT: u64 = 16 * 1024 * 1024;
const READ_SAFETY_LIMIT: usize = 1024 * 1024 * 1024;
const SPILL_DIR_NAME: &str = "event-raw-spill";
const SPILL_PREFIX: &str = "vela-error-raw.";
/// Rows written in one transaction when the files of an earlier version move in.
const ADOPTED: usize = 512;
type Failure = Box<dyn std::error::Error>;

static SPILL_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

fn clean_spill_dir(dir: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let matches_prefix = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(SPILL_PREFIX));
            if matches_prefix
                && entry
                    .file_type()
                    .is_ok_and(|t| !t.is_symlink() && t.is_file())
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn set_spill_dir(data_dir: &Path) {
    let dir = data_dir.join(SPILL_DIR_NAME);
    clean_spill_dir(&dir);
    #[cfg(not(test))]
    {
        *SPILL_DIR.write() = Some(dir);
    }
}

fn open_spill_tempfile_in(spill_dir: Option<&Path>) -> io::Result<tempfile::NamedTempFile> {
    if let Some(dir) = spill_dir {
        let Some(parent) = dir.parent() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid spill directory",
            ));
        };
        if !parent.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "spill parent directory unavailable",
            ));
        }
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "spill directory is a symlink or non-directory",
                ));
            }
            Ok(meta) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if meta.permissions().mode() & 0o777 != 0o700 {
                        storage::protect(dir, true).map_err(|e| io::Error::other(e.message))?;
                    }
                }
                #[cfg(not(unix))]
                {
                    let _ = meta;
                    storage::protect(dir, true).map_err(|e| io::Error::other(e.message))?;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                storage::private_dir(dir).map_err(|e| io::Error::other(e.message))?;
            }
            Err(e) => return Err(e),
        }
        return storage::private_tempfile_prefix(dir, SPILL_PREFIX)
            .map_err(|e| io::Error::other(e.message));
    }
    #[cfg(test)]
    {
        storage::private_tempfile_prefix(&std::env::temp_dir(), SPILL_PREFIX)
            .map_err(|_| io::Error::other("error capture unavailable"))
    }
    #[cfg(not(test))]
    {
        Err(io::Error::other("spill directory not initialized"))
    }
}

fn open_spill_tempfile() -> io::Result<tempfile::NamedTempFile> {
    let configured = SPILL_DIR.read().clone();
    open_spill_tempfile_in(configured.as_deref())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub base64: bool,
}
pub fn headers(values: &hyper::HeaderMap) -> Vec<Header> {
    values
        .iter()
        .map(|(name, value)| Header {
            name: name.to_string(),
            value: value
                .to_str()
                .map(str::to_owned)
                .unwrap_or_else(|_| STANDARD.encode(value.as_bytes())),
            base64: value.to_str().is_err(),
        })
        .collect()
}

/// Headers named here say when an answer was given, how long it took or
/// which one of many it was.
const PER_ANSWER: [&str; 20] = [
    "date",
    "age",
    "expires",
    "set-cookie",
    "server-timing",
    "report-to",
    "reporting-endpoints",
    "cf-ray",
    "x-amz-cf-id",
    "x-azure-ref",
    "x-cloud-trace-context",
    "traceparent",
    "tracestate",
    "x-vercel-id",
    "x-timer",
    "x-runtime",
    "x-response-time",
    "x-process-time",
    "x-envoy-upstream-service-time",
    "openai-processing-ms",
];

/// Whether a header may differ between two answers that tell the same
/// failure: the ones above, the ID of the request or of its trace, and how
/// much of an allowance was left or when it is given again. A header that
/// says what was refused is none of them.
fn per_answer(name: &str) -> bool {
    PER_ANSWER.contains(&name)
        || [
            "request-id",
            "requestid",
            "trace-id",
            "traceid",
            "correlation-id",
            "logid",
            "log-id",
        ]
        .iter()
        .any(|id| name.ends_with(id))
        || name.ends_with("-latency")
        || name == "x-codex-credits-balance"
        || name
            .split('-')
            .any(|word| matches!(word, "remaining" | "reset" | "utilization" | "percent"))
}

#[derive(Default)]
pub struct Capture {
    memory: Vec<u8>,
    prefix: Vec<u8>,
    disk: Option<std::io::BufWriter<tempfile::NamedTempFile>>,
    problem: Option<String>,
    #[cfg(test)]
    spill_dir: Option<PathBuf>,
}
impl Capture {
    #[cfg(test)]
    pub(crate) fn with_spill_dir(dir: PathBuf) -> Self {
        Self {
            spill_dir: Some(dir),
            ..Self::default()
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.problem.is_some() {
            return;
        }
        if self.write(bytes).is_err() {
            self.problem = Some("错误原文暂存失败，内容不完整".into());
        }
    }
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.disk.is_none() && self.memory.len().saturating_add(bytes.len()) > MEMORY {
            #[cfg(test)]
            let opened = if let Some(dir) = self.spill_dir.as_deref() {
                open_spill_tempfile_in(Some(dir))
            } else {
                open_spill_tempfile()
            };
            #[cfg(not(test))]
            let opened = open_spill_tempfile();
            let file = match opened {
                Ok(file) => file,
                Err(err) => {
                    if self.memory.len() < 512 {
                        let take = (512 - self.memory.len()).min(bytes.len());
                        self.memory.extend_from_slice(&bytes[..take]);
                    }
                    return Err(err);
                }
            };
            let mut writer = std::io::BufWriter::new(file);
            writer.write_all(&self.memory)?;
            self.prefix
                .extend_from_slice(&self.memory[..self.memory.len().min(512)]);
            self.memory = Vec::new();
            self.disk = Some(writer);
        }
        if let Some(writer) = &mut self.disk {
            if self.prefix.len() < 512 {
                let take = (512 - self.prefix.len()).min(bytes.len());
                self.prefix.extend_from_slice(&bytes[..take]);
            }
            writer.write_all(bytes)
        } else {
            self.memory.extend_from_slice(bytes);
            Ok(())
        }
    }
    pub fn prefix(&self) -> &[u8] {
        if self.disk.is_some() {
            &self.prefix
        } else {
            &self.memory[..self.memory.len().min(512)]
        }
    }
    pub fn reset(&mut self) {
        self.disk = None;
        self.problem = None;
        self.prefix.clear();
        self.memory.clear();
        if self.memory.capacity() > 64 * 1024 {
            self.memory.shrink_to(16 * 1024);
        }
    }
    pub fn text(&mut self) -> io::Result<std::borrow::Cow<'_, str>> {
        if let Some(err) = &self.problem {
            return Err(io::Error::other(err.clone()));
        }
        if let Some(writer) = &mut self.disk {
            writer.flush()?;
            let mut text = String::new();
            io::BufReader::new(writer.get_ref().reopen()?).read_to_string(&mut text)?;
            Ok(std::borrow::Cow::Owned(text))
        } else {
            std::str::from_utf8(&self.memory)
                .map(std::borrow::Cow::Borrowed)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
    }
    pub fn reader(&mut self) -> io::Result<CaptureReader<'_>> {
        if let Some(err) = &self.problem {
            return Err(io::Error::other(err.clone()));
        }
        if let Some(writer) = &mut self.disk {
            writer.flush()?;
            Ok(CaptureReader::Disk(BufReader::new(
                writer.get_ref().reopen()?,
            )))
        } else {
            Ok(CaptureReader::Memory(io::Cursor::new(&self.memory)))
        }
    }
    pub fn value(&mut self) -> Option<serde_json::Value> {
        if self.problem.is_some() {
            return None;
        }
        if let Some(writer) = &mut self.disk {
            writer.flush().ok()?;
            serde_json::from_reader(io::BufReader::new(writer.get_ref().reopen().ok()?)).ok()
        } else {
            serde_json::from_slice(&self.memory).ok()
        }
    }
    pub fn finish(mut self, headers: Vec<Header>, event: Option<String>) -> Raw {
        let body = if let Some(mut writer) = self.disk.take() {
            if writer.flush().is_err() {
                self.problem = Some("错误原文暂存失败，内容不完整".into());
            }
            match writer.into_inner() {
                Ok(file) => Body::Disk(Arc::new(file)),
                Err(_) => {
                    self.problem = Some("错误原文暂存失败，内容不完整".into());
                    Body::Memory(Arc::new(Vec::new()))
                }
            }
        } else {
            Body::Memory(Arc::new(self.memory))
        };
        Raw {
            headers,
            event,
            incomplete: self.problem,
            body,
            digest: Arc::new(OnceLock::new()),
        }
    }
}
#[derive(Clone, Debug)]
enum Body {
    Memory(Arc<Vec<u8>>),
    Disk(Arc<tempfile::NamedTempFile>),
    #[cfg(test)]
    FailOnPack {
        bytes: Arc<Vec<u8>>,
        read_once: Arc<std::sync::atomic::AtomicBool>,
    },
}
#[derive(Clone, Debug)]
pub struct Raw {
    pub headers: Vec<Header>,
    pub event: Option<String>,
    pub incomplete: Option<String>,
    body: Body,
    digest: Arc<OnceLock<std::result::Result<String, ()>>>,
}
impl PartialEq for Raw {
    fn eq(&self, other: &Self) -> bool {
        self.headers == other.headers
            && self.event == other.event
            && self.incomplete == other.incomplete
            && matches!((self.digest(), other.digest()), (Ok(a), Ok(b)) if a == b)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub id: String,
    pub digest: String,
    pub incomplete: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub headers: Vec<Header>,
    pub event: Option<String>,
    pub body: String,
    pub base64: bool,
    pub incomplete: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Meta {
    headers: Vec<Header>,
    event: Option<String>,
    incomplete: Option<String>,
}
impl Raw {
    pub fn bytes(bytes: &[u8], headers: Vec<Header>, event: Option<String>) -> Self {
        let mut capture = Capture::default();
        capture.feed(bytes);
        capture.finish(headers, event)
    }
    #[cfg(test)]
    pub(crate) fn fail_on_pack_for_test(bytes: &[u8]) -> Self {
        Self {
            headers: Vec::new(),
            event: None,
            incomplete: None,
            body: Body::FailOnPack {
                bytes: Arc::new(bytes.to_vec()),
                read_once: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
            digest: Arc::new(OnceLock::new()),
        }
    }
    fn reader(&self) -> io::Result<Box<dyn Read + '_>> {
        match &self.body {
            Body::Memory(bytes) => Ok(Box::new(io::Cursor::new(bytes.as_slice()))),
            Body::Disk(file) => Ok(Box::new(io::BufReader::new(file.reopen()?))),
            #[cfg(test)]
            Body::FailOnPack { bytes, read_once } => {
                if read_once.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "simulated missing spill file",
                    ))
                } else {
                    Ok(Box::new(io::Cursor::new(bytes.as_slice())))
                }
            }
        }
    }
    fn copy_to(&self, writer: &mut impl Write) -> io::Result<u64> {
        io::copy(&mut self.reader()?, writer)
    }
    #[cfg(test)]
    pub fn value(&self) -> Option<serde_json::Value> {
        serde_json::from_reader(self.reader().ok()?).ok()
    }
    pub fn text(&self) -> io::Result<String> {
        let mut text = String::new();
        self.reader()?.read_to_string(&mut text)?;
        Ok(text)
    }
    fn digest(&self) -> &std::result::Result<String, ()> {
        self.digest.get_or_init(|| {
            let mut hash = Sha256::new();
            self.copy_to(&mut hash).map_err(|_| ())?;
            Ok(format!("{:x}", hash.finalize()))
        })
    }
    fn incomplete(&self) -> Option<String> {
        if self.digest().is_err() {
            Some("错误原文读取失败，内容不完整".into())
        } else {
            self.incomplete.clone()
        }
    }
    /// Names the error kept under `id`. The digest is the same for an answer
    /// that differs only in what every answer brings anew, so that the
    /// journal counts the failure once more and keeps the first answer.
    pub fn reference(&self, id: &str) -> Reference {
        let telling: Vec<_> = self
            .headers
            .iter()
            .filter(|header| !per_answer(&header.name))
            .collect();
        let mut hash = Sha256::new();
        hash.update(self.digest().as_deref().unwrap_or_default().as_bytes());
        hash.update(serde_json::to_vec(&telling).unwrap_or_default());
        hash.update(self.event.as_deref().unwrap_or_default().as_bytes());
        Reference {
            id: id.into(),
            digest: format!("{:x}", hash.finalize()),
            incomplete: self.incomplete(),
        }
    }
    #[cfg(test)]
    pub fn save(&self, store: &Path, id: &str) -> storage::Result<()> {
        let mut writer = StoreWriter::new(store.to_path_buf());
        writer.save(self, id)
    }
    fn write_packed_stream_from_reader(
        &self,
        conn: &Connection,
        id: &str,
        mut reader: Box<dyn Read + '_>,
    ) -> Result<(), Failure> {
        const CHUNK_SIZE: usize = 256 * 1024;
        struct SqliteChunkWriter<'a> {
            conn: &'a Connection,
            id: &'a str,
            buf: Vec<u8>,
            seq: i64,
        }
        impl SqliteChunkWriter<'_> {
            fn flush_chunk(&mut self) -> io::Result<()> {
                if self.buf.is_empty() && self.seq > 0 {
                    return Ok(());
                }
                if self.seq == 0 {
                    self.conn
                        .prepare_cached("DELETE FROM error_chunks WHERE id=?1")
                        .and_then(|mut stmt| stmt.execute([self.id]))
                        .map_err(io::Error::other)?;
                    self.conn
                        .prepare_cached("INSERT OR REPLACE INTO errors(id,body) VALUES(?1,?2)")
                        .and_then(|mut stmt| stmt.execute((self.id, self.buf.as_slice())))
                        .map_err(io::Error::other)?;
                } else {
                    self.conn
                        .prepare_cached(
                            "INSERT OR REPLACE INTO error_chunks(id,seq,chunk) VALUES(?1,?2,?3)",
                        )
                        .and_then(|mut stmt| stmt.execute((self.id, self.seq, self.buf.as_slice())))
                        .map_err(io::Error::other)?;
                }
                self.seq += 1;
                self.buf.clear();
                Ok(())
            }
        }
        impl Write for SqliteChunkWriter<'_> {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                let mut rest = data;
                while !rest.is_empty() {
                    let room = CHUNK_SIZE.saturating_sub(self.buf.len());
                    if room == 0 {
                        self.flush_chunk()?;
                        continue;
                    }
                    let take = room.min(rest.len());
                    self.buf.extend_from_slice(&rest[..take]);
                    rest = &rest[take..];
                    if self.buf.len() >= CHUNK_SIZE {
                        self.flush_chunk()?;
                    }
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let meta = Meta {
            headers: self.headers.clone(),
            event: self.event.clone(),
            incomplete: self.incomplete(),
        };
        let writer = SqliteChunkWriter {
            conn,
            id,
            buf: Vec::with_capacity(64 * 1024),
            seq: 0,
        };
        let mut packed = zstd::Encoder::new(writer, zstd::DEFAULT_COMPRESSION_LEVEL)?;
        serde_json::to_writer(&mut packed, &meta)?;
        packed.write_all(b"\n")?;
        io::copy(&mut reader, &mut packed)?;
        let mut writer = packed.finish()?;
        writer.flush_chunk()?;
        Ok(())
    }
}

fn has_chunks_table(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='error_chunks')",
        [],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

fn reclaim_pages(conn: &Connection) -> Result<(), Failure> {
    let mode: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
    let free: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
    if free > 0 {
        if mode == 2 {
            let mut stmt = conn.prepare("PRAGMA incremental_vacuum")?;
            let mut rows = stmt.query([])?;
            while rows.next()?.is_some() {}
        } else {
            conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;")?;
        }
    }
    Ok(())
}

pub struct StoreWriter {
    path: PathBuf,
    connection: Option<Connection>,
    in_tx: bool,
}

impl StoreWriter {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            connection: None,
            in_tx: false,
        }
    }
    pub fn close(&mut self) {
        self.in_tx = false;
        self.connection = None;
    }
    fn conn(&mut self, create: bool) -> Result<Option<&mut Connection>, Failure> {
        if !create && !self.path.exists() {
            self.close();
            return Ok(None);
        }
        if self.connection.is_none() {
            self.connection = Some(open(&self.path, create)?);
            self.in_tx = false;
        }
        Ok(self.connection.as_mut())
    }
    fn begin(&mut self, create: bool) -> Result<Option<&mut Connection>, Failure> {
        let needs_begin = !self.in_tx;
        let Some(conn) = self.conn(create)? else {
            return Ok(None);
        };
        if needs_begin {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            self.in_tx = true;
        }
        Ok(self.connection.as_mut())
    }
    #[cfg(test)]
    pub fn save(&mut self, raw: &Raw, id: &str) -> storage::Result<()> {
        let reader = raw
            .reader()
            .map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))?;
        let result = (|| -> Result<(), Failure> {
            let conn = self.begin(true)?.expect("created connection");
            raw.write_packed_stream_from_reader(conn, id, reader)?;
            conn.execute_batch("COMMIT;")?;
            self.in_tx = false;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result.map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))
    }
    pub fn in_transaction(&self) -> bool {
        self.in_tx
    }
    pub fn save_in_batch(&mut self, raw: &Raw, id: &str) -> storage::Result<()> {
        // Open the attachment source before entering SQLite so a missing/broken
        // spill file never closes or rolls back earlier committed-in-batch rows.
        let reader = raw
            .reader()
            .map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))?;
        let result = (|| -> Result<(), Failure> {
            let conn = self.begin(true)?.expect("created connection");
            raw.write_packed_stream_from_reader(conn, id, reader)?;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result.map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))
    }
    pub fn commit(&mut self) -> storage::Result<()> {
        if !self.in_tx {
            return Ok(());
        }
        let result = (|| -> Result<(), Failure> {
            if let Some(conn) = self.connection.as_mut() {
                conn.execute_batch("COMMIT;")?;
            }
            self.in_tx = false;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result.map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))
    }
    pub fn delete_ids(&mut self, ids: &[String]) -> storage::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.commit()?;
        let result = (|| -> Result<(), Failure> {
            let Some(conn) = self.begin(false)? else {
                return Ok(());
            };
            let chunks = has_chunks_table(conn);
            {
                let mut del = conn.prepare_cached("DELETE FROM errors WHERE id=?1")?;
                for id in ids {
                    del.execute([id])?;
                }
            }
            if chunks {
                let mut del_chunks = conn.prepare_cached("DELETE FROM error_chunks WHERE id=?1")?;
                for id in ids {
                    del_chunks.execute([id])?;
                }
            }
            conn.execute_batch("COMMIT;")?;
            reclaim_pages(conn)?;
            self.in_tx = false;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result.map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文清理失败"))
    }
    pub fn retain(&mut self, retained: &HashSet<String>) -> storage::Result<()> {
        self.commit()?;
        let result = (|| -> Result<(), Failure> {
            let Some(conn) = self.begin(false)? else {
                return Ok(());
            };
            let chunks = has_chunks_table(conn);
            if retained.is_empty() {
                conn.execute("DELETE FROM errors", [])?;
                if chunks {
                    conn.execute("DELETE FROM error_chunks", [])?;
                }
            } else {
                let ids_json = serde_json::to_string(retained)?;
                conn.execute(
                    "DELETE FROM errors WHERE id NOT IN (SELECT value FROM json_each(?1))",
                    [&ids_json],
                )?;
                if chunks {
                    conn.execute(
                        "DELETE FROM error_chunks WHERE id NOT IN (SELECT value FROM json_each(?1))",
                        [&ids_json],
                    )?;
                }
            }
            conn.execute_batch("COMMIT;")?;
            reclaim_pages(conn)?;
            self.in_tx = false;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result.map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文清理失败"))
    }
}

fn open(store: &Path, create: bool) -> Result<Connection, Failure> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let connection = Connection::open_with_flags(store, flags)?;
    connection.busy_timeout(std::time::Duration::from_secs(3))?;
    connection.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA cache_size=-1000;")?;
    if create {
        storage::protect(store, false)?;
        // Set before the table exists, incremental vacuum reclaims freed pages
        // in batches after deletions without shuffling pages on every statement.
        connection.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA auto_vacuum=INCREMENTAL;
             CREATE TABLE IF NOT EXISTS errors(id TEXT PRIMARY KEY,body BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS error_chunks(id TEXT NOT NULL,seq INTEGER NOT NULL,chunk BLOB NOT NULL,PRIMARY KEY(id,seq)) WITHOUT ROWID;",
        )?;
    }
    Ok(connection)
}

pub enum CaptureReader<'a> {
    Memory(io::Cursor<&'a [u8]>),
    Disk(BufReader<std::fs::File>),
}

impl Read for CaptureReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Memory(cursor) => cursor.read(buf),
            Self::Disk(reader) => reader.read(buf),
        }
    }
}

impl io::BufRead for CaptureReader<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        match self {
            Self::Memory(cursor) => cursor.fill_buf(),
            Self::Disk(reader) => reader.fill_buf(),
        }
    }
    fn consume(&mut self, amt: usize) {
        match self {
            Self::Memory(cursor) => cursor.consume(amt),
            Self::Disk(reader) => reader.consume(amt),
        }
    }
}

struct ChunkReader<'a> {
    conn: &'a Connection,
    id: &'a str,
    buf: Vec<u8>,
    pos: usize,
    next_seq: i64,
    has_tail: bool,
}

impl Read for ChunkReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos < self.buf.len() {
                let take = (self.buf.len() - self.pos).min(out.len());
                out[..take].copy_from_slice(&self.buf[self.pos..self.pos + take]);
                self.pos += take;
                return Ok(take);
            }
            if !self.has_tail {
                return Ok(0);
            }
            let next: Option<Vec<u8>> = self
                .conn
                .prepare_cached("SELECT chunk FROM error_chunks WHERE id=?1 AND seq=?2")
                .and_then(|mut stmt| {
                    use rusqlite::OptionalExtension;
                    stmt.query_row((self.id, self.next_seq), |r| r.get(0))
                        .optional()
                })
                .map_err(io::Error::other)?;
            match next {
                Some(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                    self.next_seq += 1;
                }
                None => {
                    self.has_tail = false;
                    return Ok(0);
                }
            }
        }
    }
}

fn verify_packed_reader(input: impl Read) -> Result<(), Failure> {
    let decoder = zstd::stream::read::Decoder::new(input)?;
    let mut reader = BufReader::new(decoder);
    let mut meta_line = Vec::new();
    let n = (&mut reader)
        .take(META_LIMIT + 1)
        .read_until(b'\n', &mut meta_line)?;
    if n == 0 || meta_line.len() as u64 > META_LIMIT || !meta_line.ends_with(b"\n") {
        return Err("error header invalid or exceeds limit".into());
    }
    let _: Meta = serde_json::from_slice(&meta_line)?;
    let mut total = 0usize;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buf)?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count)
            .filter(|&len| len <= READ_SAFETY_LIMIT)
            .ok_or("error body exceeds safety limit")?;
    }
    Ok(())
}

fn verify_packed(packed: &[u8]) -> Result<(), Failure> {
    verify_packed_reader(packed)
}

fn verify_stored(conn: &Connection, id: &str) -> Result<(), Failure> {
    let first: Vec<u8> = conn.query_row("SELECT body FROM errors WHERE id=?1", [id], |row| {
        row.get(0)
    })?;
    let has_tail = has_chunks_table(conn);
    verify_packed_reader(ChunkReader {
        conn,
        id,
        buf: first,
        pos: 0,
        next_seq: 1,
        has_tail,
    })
}

pub fn read(store: &Path, id: &str) -> storage::Result<View> {
    let configured = SPILL_DIR.read().clone();
    let derived = store.parent().map(|dir| dir.join(SPILL_DIR_NAME));
    read_in(store, id, configured.as_deref().or(derived.as_deref()))
}

fn read_in(store: &Path, id: &str, spill_dir: Option<&Path>) -> storage::Result<View> {
    let read = || -> Result<View, Failure> {
        let conn = open(store, false)?;
        let first: Vec<u8> =
            conn.query_row("SELECT body FROM errors WHERE id=?1", [id], |row| {
                row.get(0)
            })?;
        let has_tail = has_chunks_table(&conn);
        let chunk_reader = ChunkReader {
            conn: &conn,
            id,
            buf: first,
            pos: 0,
            next_seq: 1,
            has_tail,
        };
        let decoder = zstd::stream::read::Decoder::new(chunk_reader)?;
        let mut reader = BufReader::new(decoder);
        let mut meta_line = Vec::new();
        let n = (&mut reader)
            .take(META_LIMIT + 1)
            .read_until(b'\n', &mut meta_line)?;
        if n == 0 || meta_line.len() as u64 > META_LIMIT || !meta_line.ends_with(b"\n") {
            return Err("error header exceeds limit".into());
        }
        let meta: Meta = serde_json::from_slice(&meta_line)?;

        let mut memory = Vec::new();
        let mut spilled: Option<std::io::BufWriter<tempfile::NamedTempFile>> = None;
        let mut total = 0usize;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total = total
                .checked_add(n)
                .filter(|&len| len <= READ_SAFETY_LIMIT)
                .ok_or("error body exceeds safety limit")?;
            if spilled.is_none() && memory.len().saturating_add(n) > MEMORY {
                let file = open_spill_tempfile_in(spill_dir)?;
                let mut writer = std::io::BufWriter::new(file);
                writer.write_all(&memory)?;
                memory = Vec::new();
                spilled = Some(writer);
            }
            if let Some(writer) = &mut spilled {
                writer.write_all(&buf[..n])?;
            } else {
                memory.extend_from_slice(&buf[..n]);
            }
        }

        let (body, base64) = if let Some(mut writer) = spilled {
            writer.flush()?;
            let mut file = writer.into_inner()?;
            file.rewind()?;
            let mut text = String::with_capacity(total);
            if BufReader::new(&mut file).read_to_string(&mut text).is_ok() {
                (text, false)
            } else {
                drop(text);
                file.rewind()?;
                let mut encoded = String::with_capacity(total.div_ceil(3) * 4);
                {
                    let mut b64 =
                        base64::write::EncoderStringWriter::from_consumer(&mut encoded, &STANDARD);
                    io::copy(&mut BufReader::new(&mut file), &mut b64)?;
                    b64.into_inner();
                }
                (encoded, true)
            }
        } else {
            match String::from_utf8(memory) {
                Ok(text) => (text, false),
                Err(e) => (STANDARD.encode(e.into_bytes()), true),
            }
        };
        Ok(View {
            headers: meta.headers,
            event: meta.event,
            body,
            base64,
            incomplete: meta.incomplete,
        })
    };
    read().map_err(|_| storage::AppError::new(code::LOG_READ, "错误原文读取失败或已过期"))
}
/// Deletes every stored error that `retained` does not name.
#[cfg(test)]
pub fn retain(store: &Path, retained: &HashSet<String>) -> storage::Result<()> {
    let mut writer = StoreWriter::new(store.to_path_buf());
    writer.retain(retained)
}
/// Moves the errors an earlier version kept as one file each into the store.
/// A file is deleted once its row is committed, so an interrupted move
/// continues at the next start.
pub fn adopt(store: &Path, directory: &Path) -> storage::Result<()> {
    let adopt = || -> Result<(), Failure> {
        let dir_meta = match std::fs::symlink_metadata(directory) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            return Err("legacy diagnostic directory is invalid".into());
        }
        let entries = std::fs::read_dir(directory)?;
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".error")) else {
                continue;
            };
            let ft = entry.file_type()?;
            if uuid::Uuid::parse_str(id).is_ok() && !ft.is_symlink() && ft.is_file() {
                files.push((id.to_owned(), entry.path()));
            }
        }
        let mut verification_failed = false;
        if !files.is_empty() {
            let mut connection = open(store, true)?;
            for batch in files.chunks(ADOPTED) {
                let mut candidates = Vec::with_capacity(batch.len());
                let tx = connection.transaction()?;
                {
                    let mut del_chunks = tx.prepare("DELETE FROM error_chunks WHERE id=?1")?;
                    let mut upsert =
                        tx.prepare("INSERT OR REPLACE INTO errors(id,body) VALUES(?1,?2)")?;
                    for (id, path) in batch {
                        let already_valid = verify_stored(&tx, id).is_ok();
                        if already_valid {
                            candidates.push((id.as_str(), path.as_path()));
                            continue;
                        }
                        let packed = zstd::encode_all(
                            std::fs::File::open(path)?,
                            zstd::DEFAULT_COMPRESSION_LEVEL,
                        )?;
                        if verify_packed(&packed).is_err() {
                            verification_failed = true;
                            continue;
                        }
                        del_chunks.execute([id])?;
                        upsert.execute((id, packed))?;
                        candidates.push((id.as_str(), path.as_path()));
                    }
                }
                tx.commit()?;
                for (id, path) in candidates {
                    if verify_stored(&connection, id).is_ok() {
                        std::fs::remove_file(path)?;
                    } else {
                        verification_failed = true;
                    }
                }
            }
        }
        // Whatever else is in the directory was not written here and keeps it.
        let _ = std::fs::remove_dir(directory);
        if verification_failed {
            return Err("legacy error file failed verification".into());
        }
        Ok(())
    };
    adopt().map_err(|_| storage::AppError::new(code::LOG_WRITE, "错误原文保存失败"))
}

/// How many errors the store holds.
#[cfg(test)]
pub fn stored(store: &Path) -> usize {
    open(store, false)
        .unwrap()
        .query_row("SELECT count(*) FROM errors", [], |row| row.get(0))
        .unwrap()
}

/// Whether the current process holds any open file descriptor for `path`.
#[cfg(all(test, unix))]
pub(crate) fn has_open_fd(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let cpath = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut target = std::mem::MaybeUninit::<libc::stat>::uninit();
    assert_eq!(
        unsafe { libc::stat(cpath.as_ptr(), target.as_mut_ptr()) },
        0
    );
    let target = unsafe { target.assume_init() };
    let fd_dir = if Path::new("/proc/self/fd").is_dir() {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    std::fs::read_dir(fd_dir)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::c_int>().ok())
        .any(|fd| {
            let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
            // SAFETY: `fstat` only inspects kernel descriptor metadata; concurrent close yields -1/EBADF.
            if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
                return false;
            }
            let st = unsafe { st.assume_init() };
            (st.st_mode & libc::S_IFMT) == libc::S_IFREG
                && (st.st_dev, st.st_ino) == (target.st_dev, target.st_ino)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stored_error_reads_back_whole_and_the_file_shrinks_when_rows_leave() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fixture.sqlite");
        assert!(read(&store, "fixture").is_err());
        retain(&store, &HashSet::new()).unwrap();
        assert!(
            !store.exists(),
            "reading and pruning do not create the store"
        );
        let header = Header {
            name: "x-fixture".into(),
            value: "kept".into(),
            base64: false,
        };
        // Bytes that do not compress, so the size of the file follows the rows.
        let noise: Vec<u8> = (0..64)
            .flat_map(|_| *uuid::Uuid::new_v4().as_bytes())
            .collect();
        for n in 0..200 {
            Raw::bytes(&noise, vec![header.clone()], Some("error".into()))
                .save(&store, &format!("fixture-{n}"))
                .unwrap();
        }
        Raw::bytes(b"fixture text", vec![], None)
            .save(&store, "fixture-text")
            .unwrap();
        let view = read(&store, "fixture-7").unwrap();
        assert_eq!(view.headers, vec![header]);
        assert_eq!(view.event.as_deref(), Some("error"));
        assert!(view.base64);
        assert_eq!(STANDARD.decode(view.body).unwrap(), noise);
        let text = read(&store, "fixture-text").unwrap();
        assert_eq!((text.body.as_str(), text.base64), ("fixture text", false));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&store).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let full = std::fs::metadata(&store).unwrap().len();
        retain(&store, &HashSet::from(["fixture-text".to_owned()])).unwrap();
        assert_eq!(stored(&store), 1);
        assert!(read(&store, "fixture-7").is_err());
        assert_eq!(read(&store, "fixture-text").unwrap().body, "fixture text");
        assert!(std::fs::metadata(&store).unwrap().len() < full / 4);
    }
    #[test]
    fn files_of_an_earlier_version_move_into_the_store_and_leave_the_rest_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fixture.sqlite");
        let files = dir.path().join("fixture-files");
        adopt(&store, &files).unwrap();
        assert!(!store.exists(), "nothing to move creates nothing");
        std::fs::create_dir(&files).unwrap();
        let ids: Vec<_> = (0..ADOPTED + 3)
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        for (n, id) in ids.iter().enumerate() {
            let mut file = br#"{"headers":[{"name":"x-fixture","value":"kept"}],"event":null,"incomplete":null}"#.to_vec();
            file.extend_from_slice(format!("\nfixture body {n}").as_bytes());
            std::fs::write(files.join(format!("{id}.error")), file).unwrap();
        }
        // A row already stored is kept as it is; its file only goes away.
        Raw::bytes(b"fixture stored first", vec![], None)
            .save(&store, &ids[0])
            .unwrap();
        std::fs::write(files.join("unrelated.txt"), b"fixture").unwrap();
        std::fs::write(files.join("not-an-id.error"), b"fixture").unwrap();
        adopt(&store, &files).unwrap();
        assert_eq!(stored(&store), ids.len());
        assert_eq!(read(&store, &ids[0]).unwrap().body, "fixture stored first");
        let last = read(&store, &ids[ADOPTED + 2]).unwrap();
        assert_eq!(last.body, format!("fixture body {}", ADOPTED + 2));
        assert_eq!(last.headers[0].value, "kept");
        assert!(!last.base64);
        let mut left: Vec<_> = std::fs::read_dir(&files)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["not-an-id.error", "unrelated.txt"]);
        std::fs::remove_file(files.join("unrelated.txt")).unwrap();
        std::fs::remove_file(files.join("not-an-id.error")).unwrap();
        adopt(&store, &files).unwrap();
        assert!(!files.exists(), "the emptied directory is removed");
        assert_eq!(stored(&store), ids.len());
    }
    #[test]
    fn spilling_keeps_all_chunks_and_releases_the_original_allocation() {
        let mut capture = Capture::default();
        capture.feed(&vec![b'a'; MEMORY]);
        assert!(capture.memory.capacity() >= MEMORY);
        capture.feed(b"fixture tail");
        assert_eq!(capture.memory.capacity(), 0);
        let raw = capture.finish(vec![], None);
        let text = raw.text().unwrap();
        assert_eq!(text.len(), MEMORY + b"fixture tail".len());
        assert!(text.starts_with(&"a".repeat(MEMORY)));
        assert!(text.ends_with("fixture tail"));
        assert!(raw.reference("fixture").incomplete.is_none());
    }
    #[test]
    fn spilled_json_remains_complete_and_reopen_respects_platform_file_lifetime() {
        let value = serde_json::json!({"error":{"message":"fixture".repeat(MEMORY / 7 + 1)}});
        let bytes = serde_json::to_vec(&value).unwrap();
        let raw = Raw::bytes(&bytes, vec![], None);
        assert_eq!(raw.value().unwrap(), value);
        assert_eq!(raw.text().unwrap().as_bytes(), bytes);
        let reference = raw.reference("fixture");
        assert!(reference.incomplete.is_none());
        assert_eq!(reference.digest, raw.clone().reference("other").digest);
        let missing = Raw::bytes(&bytes, vec![], None);
        let Body::Disk(file) = &missing.body else {
            panic!("spilled body");
        };
        std::fs::remove_file(file.path()).unwrap();
        #[cfg(unix)]
        {
            assert!(missing.text().is_err());
            assert!(missing.value().is_none());
            assert_eq!(
                missing.reference("fixture").incomplete.as_deref(),
                Some("错误原文读取失败，内容不完整")
            );
        }
        #[cfg(windows)]
        {
            // tempfile reopens the live Windows handle even after unlinking its name.
            assert_eq!(missing.text().unwrap().as_bytes(), bytes);
            assert_eq!(missing.value().unwrap(), value);
            assert!(missing.reference("fixture").incomplete.is_none());
        }
    }
    #[test]
    fn large_historical_attachment_above_16_mib_streams_and_reads_back_losslessly() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fixture-large.sqlite");
        let chunk = "0123456789abcdef".repeat(4096); // 64 KiB
        let large_len = 17 * 1024 * 1024;
        let mut capture = Capture::default();
        let mut written = 0usize;
        while written < large_len {
            capture.feed(chunk.as_bytes());
            written += chunk.len();
        }
        let raw = capture.finish(vec![], Some("large-error".into()));
        raw.save(&store, "large-17mib").unwrap();
        let view = read(&store, "large-17mib").unwrap();
        assert!(!view.base64);
        assert_eq!(view.event.as_deref(), Some("large-error"));
        assert_eq!(view.body.len(), written);
        assert!(view.body.starts_with("0123456789abcdef"));
        assert!(view.body.ends_with("0123456789abcdef"));
    }
    #[test]
    fn spilling_into_private_spill_dir_preserves_512_byte_prefix_for_chunked_and_single_writes() {
        let dir = tempfile::tempdir().unwrap();
        let spill = dir.path().join("tmp");
        let head: Vec<u8> = (0..512).map(|i| b'A' + (i % 26) as u8).collect();

        // Multi-chunk spill across the exact 2 MiB threshold.
        let mut chunked = Capture::with_spill_dir(spill.clone());
        chunked.feed(&head);
        chunked.feed(&vec![b'x'; MEMORY - head.len()]);
        assert_eq!(chunked.prefix(), head.as_slice());
        chunked.feed(b"overflow-tail");
        assert_eq!(chunked.memory.capacity(), 0);
        assert_eq!(chunked.prefix(), head.as_slice());
        assert!(spill.is_dir());
        let raw = chunked.finish(vec![], None);
        assert_eq!(raw.text().unwrap().len(), MEMORY + b"overflow-tail".len());

        // Single-write spill larger than 2 MiB on an initially empty Capture.
        let mut single_payload = head.clone();
        single_payload.extend(std::iter::repeat_n(b'z', MEMORY));
        let mut single = Capture::with_spill_dir(spill);
        single.feed(&single_payload);
        assert_eq!(single.prefix(), head.as_slice());
        assert_eq!(
            single.finish(vec![], None).text().unwrap().len(),
            single_payload.len()
        );
    }
    #[test]
    fn startup_cleanup_and_configured_spill_dir_enforce_prefix_symlink_and_no_tmp_fallback() {
        assert_eq!(META_LIMIT, 16 * 1024 * 1024);
        assert_eq!(READ_SAFETY_LIMIT, 1024 * 1024 * 1024);

        let dir = tempfile::tempdir().unwrap();
        let spill = dir.path().join("event-raw-spill");
        std::fs::create_dir_all(&spill).unwrap();
        let stale_spill = spill.join("vela-error-raw.stale");
        let keep_other = spill.join("other.txt");
        let keep_subdir = spill.join("vela-error-raw.subdir");
        std::fs::write(&stale_spill, b"stale").unwrap();
        std::fs::write(&keep_other, b"keep").unwrap();
        std::fs::create_dir_all(&keep_subdir).unwrap();
        #[cfg(unix)]
        let symlink_target = {
            let target = dir.path().join("outside-target.txt");
            std::fs::write(&target, b"outside").unwrap();
            std::os::unix::fs::symlink(&target, spill.join("vela-error-raw.link")).unwrap();
            target
        };

        set_spill_dir(dir.path());
        assert!(!stale_spill.exists());
        assert!(keep_other.is_file());
        assert!(keep_subdir.is_dir());
        #[cfg(unix)]
        {
            assert!(spill
                .join("vela-error-raw.link")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink());
            assert!(symlink_target.is_file());

            // Symlinked `event-raw-spill` directory is refused on both startup cleanup and spill open.
            let data2 = dir.path().join("data2");
            let victim = dir.path().join("victim");
            std::fs::create_dir_all(&data2).unwrap();
            std::fs::create_dir_all(&victim).unwrap();
            let victim_file = victim.join("vela-error-raw.keep");
            std::fs::write(&victim_file, b"keep").unwrap();
            std::os::unix::fs::symlink(&victim, data2.join("event-raw-spill")).unwrap();
            set_spill_dir(&data2);
            assert!(victim_file.is_file());
            assert!(open_spill_tempfile_in(Some(&data2.join("event-raw-spill"))).is_err());
        }

        // Configured spill dir with missing parent never falls back to `/tmp`; Capture marks incomplete.
        let uncreatable = dir.path().join("missing-parent").join("event-raw-spill");
        assert!(open_spill_tempfile_in(Some(&uncreatable)).is_err());
        let mut capture = Capture::with_spill_dir(uncreatable.clone());
        capture.feed(&vec![b'q'; MEMORY + 64]);
        let raw = capture.finish(vec![], None);
        assert!(matches!(raw.body, Body::Memory(_)));
        assert!(raw.reference("broken-spill").incomplete.is_some());

        // Multi-megabyte header (>1 MiB, <=16 MiB) round-trips, and read_in refuses broken spill_dir.
        let store = dir.path().join("meta-16m.sqlite");
        let big_header = Header {
            name: "x-large-meta".into(),
            value: "m".repeat(2 * 1024 * 1024),
            base64: false,
        };
        let valid_spill = dir.path().join("valid-spill");
        let mut big = Capture::with_spill_dir(valid_spill.clone());
        big.feed(&vec![b'b'; MEMORY + 128]);
        let saved_raw = big.finish(vec![big_header.clone()], Some("error".into()));
        let Body::Disk(ref tmp) = saved_raw.body else {
            panic!("expected disk spill");
        };
        assert!(tmp
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(SPILL_PREFIX));
        saved_raw.save(&store, "big-meta").unwrap();
        assert!(read_in(&store, "big-meta", Some(&uncreatable)).is_err());
        let view = read_in(&store, "big-meta", Some(&valid_spill)).unwrap();
        assert_eq!(view.headers, vec![big_header]);
        assert_eq!(view.body.len(), MEMORY + 128);
    }
    #[test]
    fn adopt_verifies_compressed_header_and_stream_before_deleting_legacy_error_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("adopt-verify.sqlite");
        let files = dir.path().join("diagnostic-errors");
        std::fs::create_dir_all(&files).unwrap();
        let good_id = uuid::Uuid::new_v4().to_string();
        let corrupt_id = uuid::Uuid::new_v4().to_string();
        let good_path = files.join(format!("{good_id}.error"));
        let corrupt_path = files.join(format!("{corrupt_id}.error"));
        std::fs::write(
            &good_path,
            b"{\"headers\":[],\"event\":\"error\",\"incomplete\":null}\ngood-body",
        )
        .unwrap();
        std::fs::write(&corrupt_path, b"not-json-header\ncorrupt-body").unwrap();

        assert!(adopt(&store, &files).is_err());
        assert!(!good_path.exists(), "verified legacy file moves into store");
        assert!(
            corrupt_path.is_file(),
            "corrupt legacy file must not be deleted"
        );
        assert_eq!(read(&store, &good_id).unwrap().body, "good-body");
        assert!(read(&store, &corrupt_id).is_err());
    }
    #[test]
    fn store_writer_reuses_connection_within_batch_and_close_releases_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("batch-writer.sqlite");
        let moved = dir.path().join("batch-writer-moved.sqlite");
        let mut writer = StoreWriter::new(store.clone());
        assert!(writer.connection.is_none());

        writer
            .save(&Raw::bytes(b"first", vec![], None), "id-1")
            .unwrap();
        #[cfg(unix)]
        assert!(has_open_fd(&store));
        writer
            .connection
            .as_ref()
            .unwrap()
            .execute("CREATE TEMP TABLE batch_marker(v INTEGER)", [])
            .unwrap();
        writer
            .save(&Raw::bytes(b"second", vec![], None), "id-2")
            .unwrap();
        writer
            .retain(&HashSet::from(["id-1".to_owned(), "id-2".to_owned()]))
            .unwrap();
        let marker_exists: i64 = writer
            .connection
            .as_ref()
            .unwrap()
            .query_row("SELECT count(*) FROM temp.batch_marker", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(marker_exists, 0);

        writer.close();
        assert!(writer.connection.is_none());
        #[cfg(unix)]
        assert!(!has_open_fd(&store));
        writer.close();

        std::fs::rename(&store, &moved).unwrap();
        std::fs::remove_file(&moved).unwrap();
        writer
            .save(&Raw::bytes(b"third", vec![], None), "id-3")
            .unwrap();
        assert!(store.is_file());
        #[cfg(unix)]
        assert!(has_open_fd(&store));
        assert!(writer
            .connection
            .as_ref()
            .unwrap()
            .query_row("SELECT count(*) FROM temp.batch_marker", [], |row| {
                row.get::<_, i64>(0)
            })
            .is_err());
        writer.close();
        #[cfg(unix)]
        assert!(!has_open_fd(&store));
        assert_eq!(read(&store, "id-3").unwrap().body, "third");
    }

    #[test]
    fn adopt_preserves_valid_chunked_entries_and_clears_stale_tail_chunks_on_replace() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("diagnostic-errors.sqlite");
        let legacy_dir = dir.path().join("diagnostic-errors");
        std::fs::create_dir_all(&legacy_dir).unwrap();

        // Build incompressible payload (> 300 KiB compressed) so it spans errors.body + error_chunks.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let big: Vec<u8> = (0..420 * 1024)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x & 0xff) as u8
            })
            .collect();
        let valid_id = uuid::Uuid::new_v4().to_string();
        Raw::bytes(&big, vec![], None)
            .save(&store, &valid_id)
            .unwrap();
        let conn = open(&store, false).unwrap();
        let tail_count: i64 = conn
            .query_row(
                "SELECT count(*) FROM error_chunks WHERE id=?1",
                [&valid_id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(tail_count > 0, "fixture must span error_chunks");

        // Legacy file with same ID as valid chunked entry: adopt must keep chunked entry intact.
        let legacy_valid = legacy_dir.join(format!("{valid_id}.error"));
        std::fs::write(&legacy_valid, b"{\"headers\":[]}\nlegacy-older-copy").unwrap();

        // Corrupt existing chunked entry + valid legacy replacement: adopt must delete stale tail chunks.
        let corrupt_id = uuid::Uuid::new_v4().to_string();
        Raw::bytes(&big, vec![], None)
            .save(&store, &corrupt_id)
            .unwrap();
        conn.execute(
            "UPDATE errors SET body=?2 WHERE id=?1",
            (&corrupt_id, b"corrupt".as_slice()),
        )
        .unwrap();
        drop(conn);
        let legacy_replace = legacy_dir.join(format!("{corrupt_id}.error"));
        std::fs::write(&legacy_replace, b"{\"headers\":[]}\nreplacement-body").unwrap();

        adopt(&store, &legacy_dir).unwrap();
        assert!(!legacy_valid.exists());
        assert!(!legacy_replace.exists());

        // Valid chunked entry stayed intact (base64 because random bytes).
        let kept = read(&store, &valid_id).unwrap();
        assert!(kept.base64);
        assert_eq!(STANDARD.decode(&kept.body).unwrap(), big);

        // Replaced entry has clean body and zero leftover tail chunks.
        let replaced = read(&store, &corrupt_id).unwrap();
        assert_eq!(replaced.body, "replacement-body");
        let conn = open(&store, false).unwrap();
        let remaining_chunks: i64 = conn
            .query_row(
                "SELECT count(*) FROM error_chunks WHERE id=?1",
                [&corrupt_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining_chunks, 0);
    }
}
