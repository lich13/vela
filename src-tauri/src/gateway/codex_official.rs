//! OpenAI's own Codex model catalog, kept beside the gateway store and
//! fetched at most once a day while it is the chosen source of the picker.
use crate::{errors::code, storage, AppError, Result};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub(super) const SOURCE: &str =
    "https://raw.githubusercontent.com/openai/codex/refs/heads/main/codex-rs/models-manager/models.json";
const LIMIT: usize = 8 * 1024 * 1024;
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

fn failure(message: &str) -> AppError {
    AppError::new(code::MODELS, message)
}
pub(super) fn path(data: &Path) -> PathBuf {
    data.join("codex-models.json")
}
/// What the file was found to hold, for as long as it is the same file.
struct Held {
    stamp: storage::UserPathStamp,
    /// None for a file that is not a catalog.
    status: Option<Status>,
    /// Kept from the first time they are asked for: a catalog that is only
    /// looked after each hour does not stay in memory taken apart.
    models: Option<Arc<Vec<serde_json::Value>>>,
}
/// The catalog is most of a megabyte, asked for by each list of models and
/// looked at every hour, while its content changes once a day at most.
static HELD: Mutex<BTreeMap<PathBuf, Held>> = Mutex::new(BTreeMap::new());
/// Reads the file only when it is not the one held, or when `models` are
/// wanted and not held yet.
fn held<T>(data: &Path, models: bool, take: impl FnOnce(&Held) -> Option<T>) -> Option<T> {
    let path = path(data);
    // Taken before the read, so a file replaced meanwhile is read again.
    let stamp = storage::user_file_stamp(&path, LIMIT as u64).ok()?;
    let mut held = HELD.lock();
    let ready = |h: &Held| !models || h.models.is_some() || h.status.is_none();
    if !held
        .get(&path)
        .is_some_and(|h| h.stamp == stamp && ready(h))
    {
        let storage::UserPathStamp::File(file) = stamp else {
            return None;
        };
        let bytes = storage::read_bounded(&path, LIMIT as u64).ok().flatten()?;
        let found = super::catalog::codex_models(&bytes);
        let now = Held {
            stamp,
            status: found.as_ref().map(|found| Status {
                models: found.len(),
                version: Sha256::digest(&bytes)[..4]
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
                updated_at: file.modified_sec.max(0) as u64 * 1000
                    + u64::from(file.modified_nsec / 1_000_000),
            }),
            models: found.filter(|_| models).map(Arc::new),
        };
        held.insert(path.clone(), now);
    }
    take(held.get(&path)?)
}
/// The catalog downloaded last, exactly as OpenAI published it.
pub(super) fn cached(data: &Path) -> Option<Vec<u8>> {
    status(data)?;
    storage::read_bounded(&path(data), LIMIT as u64)
        .ok()
        .flatten()
}
/// The entries of the catalog downloaded last.
pub(super) fn models(data: &Path) -> Option<Arc<Vec<serde_json::Value>>> {
    held(data, true, |h| h.models.clone())
}
/// What the downloaded catalog holds, and since when.
#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub models: usize,
    /// The first eight hex digits of the content's SHA-256.
    pub version: String,
    /// The last successful download, in milliseconds.
    pub updated_at: u64,
}
pub(super) fn status(data: &Path) -> Option<Status> {
    held(data, false, |h| h.status.clone())
}
/// Whether a day has passed since the catalog was last downloaded. One dated
/// ahead of the clock tells no age, so it is due as well.
fn due(data: &Path) -> bool {
    status(data).is_none_or(|held| {
        let at = std::time::UNIX_EPOCH + Duration::from_millis(held.updated_at);
        at.elapsed().map_or(true, |age| age >= FRESH)
    })
}
/// Downloads the catalog when it is due, or at once when forced, and reports
/// whether its content changed. A failure leaves the catalog downloaded before
/// in place.
pub(super) async fn refresh(data: &Path, source: &str, force: bool) -> Result<bool> {
    if !force && !due(data) {
        return Ok(false);
    }
    let bytes = download(source).await?;
    let changed = cached(data).as_deref() != Some(&bytes[..]);
    // Rewritten even when unchanged: the file's time is the day's mark.
    storage::atomic_write_bounded(&path(data), &bytes, None, LIMIT as u64)?;
    Ok(changed)
}
async fn download(source: &str) -> Result<Vec<u8>> {
    let client =
        crate::download::catalog_client().map_err(|_| failure("官方模型列表连接初始化失败"))?;
    let mut response = client
        .get(source)
        .header("accept-encoding", "identity")
        .send()
        .await
        .map_err(|_| failure("官方模型列表下载失败"))?;
    if !response.status().is_success() {
        return Err(failure("官方模型列表响应未成功"));
    }
    let bytes = crate::download::body(
        &mut response,
        LIMIT as u64,
        "官方模型列表下载中断",
        "官方模型列表超过 8 MiB",
    )
    .await
    .map_err(failure)?;
    if super::catalog::codex_models(&bytes).is_none() {
        return Err(failure("官方模型列表格式无效"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Serves each body in turn, the last one for every later request.
    async fn serve(bodies: Vec<(u16, Vec<u8>)>) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let source = format!("http://{}/models.json", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let at = counted.fetch_add(1, Ordering::SeqCst);
                let (status, body) = bodies[at.min(bodies.len() - 1)].clone();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 {status} Fixture\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
        });
        (source, hits)
    }
    fn age(data: &Path) {
        let file = std::fs::File::options()
            .write(true)
            .open(path(data))
            .unwrap();
        file.set_modified(std::time::SystemTime::now() - FRESH)
            .unwrap();
    }

    #[tokio::test]
    async fn catalog_is_kept_verbatim_refreshed_daily_and_survives_bad_answers() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let first = br#"{"models":[{"slug":"fixture-a","extra":{"kept":true}}]}"#.to_vec();
        let second = br#"{"models":[{"slug":"fixture-a"},{"slug":"fixture-b"}]}"#.to_vec();
        let (source, hits) = serve(vec![
            (200, first.clone()),
            (200, first.clone()),
            (200, second.clone()),
            (500, second.clone()),
            (200, br#"{"data":[{"id":"fixture-a"}]}"#.to_vec()),
            (200, vec![b' '; LIMIT + 1]),
        ])
        .await;
        assert!(cached(data).is_none());
        assert!(status(data).is_none());
        assert!(refresh(data, &source, false).await.unwrap());
        assert_eq!(cached(data).unwrap(), first);
        let held = status(data).unwrap();
        assert_eq!(held.models, 1);
        assert_eq!(held.version.len(), 8);
        // Nothing is asked again within the day.
        assert!(!refresh(data, &source, false).await.unwrap());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        // A day later the same content only moves the mark.
        age(data);
        assert!(status(data).unwrap().updated_at < held.updated_at);
        assert!(!refresh(data, &source, false).await.unwrap());
        assert!(!refresh(data, &source, false).await.unwrap());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(status(data).unwrap().version, held.version);
        assert!(status(data).unwrap().updated_at >= held.updated_at);
        // Asked for by hand, it is downloaded before the day is over.
        assert!(refresh(data, &source, true).await.unwrap());
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        assert_eq!(cached(data).unwrap(), second);
        let held = status(data).unwrap();
        assert_eq!(held.models, 2);
        // A refused, foreign or oversized answer leaves the catalog and stays due.
        for forced in [false, true, false] {
            age(data);
            assert!(refresh(data, &source, forced).await.is_err());
            assert_eq!(cached(data).unwrap(), second);
            assert_eq!(status(data).unwrap().version, held.version);
        }
        assert_eq!(hits.load(Ordering::SeqCst), 6);
        // The entries are taken apart once for as long as the file is the same.
        let entries = models(data).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(status(data).is_some());
        assert!(Arc::ptr_eq(&entries, &models(data).unwrap()));
        storage::atomic_write_bounded(&path(data), &first, None, LIMIT as u64).unwrap();
        assert_eq!(status(data).unwrap().models, 1);
        assert_eq!(models(data).unwrap()[0]["extra"]["kept"], true);
        // A damaged file is not a catalog and is replaced by the next download.
        std::fs::write(path(data), b"broken").unwrap();
        assert!(cached(data).is_none());
        assert!(status(data).is_none());
        assert!(models(data).is_none());
        std::fs::remove_file(path(data)).unwrap();
        assert!(models(data).is_none());
    }
}
