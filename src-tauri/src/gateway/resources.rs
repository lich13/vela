//! Where each resource a provider keeps for the client lives: a file uploaded
//! to it, a content cached with it. A resource is the provider's alone, at the
//! address it was made at: a request that names one goes there and nowhere
//! else, and when that provider is gone, or the resource was never seen made,
//! the request is refused and not sent to another, which has no such thing.
//!
//! What is kept is the resource's kind and id, its provider's id and a digest
//! of the address, and when it expires: `resources.json` in the client's data
//! directory. The uploads under way are kept in memory alone, since the
//! address an upload goes on at is a credential of its own.
use super::{model::Provider, Route};
use crate::errors::code;
use crate::storage::{self, AppError, DigestBytes, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, time::Duration};

/// What a request that names a resource is told when it cannot go where the
/// resource is.
pub(super) const UNAVAILABLE: &str = "资源所在供应商不可用，请重新上传";
/// The most resources kept; the soonest to expire go first.
const MAX_RESOURCES: usize = 8192;
/// The most uploads under way at once.
const MAX_UPLOADS: usize = 256;
/// How long an upload may go on after it started.
const UPLOAD_LIFE: Duration = Duration::from_secs(24 * 60 * 60);

/// What a provider keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A file uploaded to the Gemini API, `files/<id>`.
    GeminiFile,
    /// A content cached with the Gemini API, `cachedContents/<id>`.
    GeminiCache,
    /// A file uploaded to DeepSeek's Files API, `file-api-<id>`.
    DeepseekFile,
}
impl Kind {
    /// How long a resource of the kind is taken to live when its provider
    /// does not say: the Gemini API keeps a file two days, and a cached
    /// content an hour unless it is told otherwise. DeepSeek keeps a file
    /// uploaded with no lifetime until it is deleted: it is kept here for
    /// ten years.
    pub fn life(self) -> Duration {
        match self {
            Self::GeminiFile => Duration::from_secs(48 * 60 * 60),
            Self::GeminiCache => Duration::from_secs(60 * 60),
            Self::DeepseekFile => Duration::from_secs(10 * 365 * 24 * 60 * 60),
        }
    }
}

/// Where a resource is: its provider, at the address it was made at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub provider: String,
    /// The digest of the address (`super::endpoints`).
    pub endpoint: DigestBytes,
}
impl Owner {
    /// Where a request sent along `route` made what it made.
    pub fn of(route: &Route) -> Self {
        Self {
            provider: route.provider.id.clone(),
            endpoint: super::endpoints::digest(&route.provider.base_url),
        }
    }
}

/// The error a request is refused with when it cannot go where what it names
/// is kept.
pub(super) fn unavailable() -> AppError {
    AppError::new(code::RESOURCE_UNAVAILABLE, UNAVAILABLE)
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    kind: Kind,
    id: String,
    provider: String,
    endpoint: DigestBytes,
    /// Unix milliseconds.
    expires: u64,
}
#[derive(Serialize, Deserialize)]
struct File {
    version: u8,
    resources: Vec<Stored>,
}

/// An upload under way: where it goes on, and who may go on with it.
#[derive(Clone)]
pub struct Upload {
    pub owner: Owner,
    /// The path and query the provider gave the upload, from its address on.
    pub target: String,
    /// The handed-out key it was started with, `None` for the client's own.
    entry_key: Option<String>,
    expires: std::time::Instant,
}

pub struct Registry {
    path: PathBuf,
    entries: Mutex<HashMap<(Kind, String), Stored>>,
    /// Held while the file is written, so that the last write has the last
    /// state.
    writing: Mutex<()>,
    uploads: Mutex<HashMap<String, Upload>>,
}
fn now() -> u64 {
    storage::now_ms().max(0) as u64
}
impl Registry {
    /// The registry kept at `path`. A file that cannot be read is started
    /// over: what it named is asked for again as never seen.
    pub fn new(path: PathBuf) -> Self {
        let time = now();
        let entries = storage::read_optional(&path)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_slice::<File>(&raw).ok())
            .filter(|file| file.version == 1)
            .map(|file| file.resources)
            .unwrap_or_default()
            .into_iter()
            .filter(|stored| stored.expires > time)
            .map(|stored| ((stored.kind, stored.id.clone()), stored))
            .collect();
        Self {
            path,
            entries: Mutex::new(entries),
            writing: Mutex::new(()),
            uploads: Mutex::new(HashMap::new()),
        }
    }
    /// Keeps that `id` is at `owner` until `expires` (Unix milliseconds), in
    /// place of whatever was kept of it.
    pub fn bind(&self, kind: Kind, id: &str, owner: Owner, expires: u64) -> Result<()> {
        {
            let mut entries = self.entries.lock();
            let time = now();
            entries.retain(|_, stored| stored.expires > time);
            if entries.len() >= MAX_RESOURCES && !entries.contains_key(&(kind, id.to_owned())) {
                if let Some(soonest) = entries
                    .iter()
                    .min_by_key(|(_, stored)| stored.expires)
                    .map(|(key, _)| key.clone())
                {
                    entries.remove(&soonest);
                }
            }
            entries.insert(
                (kind, id.to_owned()),
                Stored {
                    kind,
                    id: id.to_owned(),
                    provider: owner.provider,
                    endpoint: owner.endpoint,
                    expires,
                },
            );
        }
        self.write()
    }
    /// Where `id` is, while it has not expired.
    pub fn owner(&self, kind: Kind, id: &str) -> Option<Owner> {
        self.entries
            .lock()
            .get(&(kind, id.to_owned()))
            .filter(|stored| stored.expires > now())
            .map(|stored| Owner {
                provider: stored.provider.clone(),
                endpoint: stored.endpoint,
            })
    }
    /// `id` is gone.
    pub fn forget(&self, kind: Kind, id: &str) -> Result<()> {
        if self.entries.lock().remove(&(kind, id.to_owned())).is_none() {
            return Ok(());
        }
        self.write()
    }
    /// Forgets what is kept at providers that are no more, and the uploads
    /// to them.
    pub fn retain(&self, providers: &[Provider]) {
        let kept = |id: &str| providers.iter().any(|p| p.id == id);
        self.uploads
            .lock()
            .retain(|_, upload| kept(&upload.owner.provider));
        let before = {
            let mut entries = self.entries.lock();
            let before = entries.len();
            entries.retain(|_, stored| kept(&stored.provider));
            before != entries.len()
        };
        if before {
            let _ = self.write();
        }
    }
    fn write(&self) -> Result<()> {
        let _writing = self.writing.lock();
        let file = File {
            version: 1,
            resources: self.entries.lock().values().cloned().collect(),
        };
        let raw = serde_json::to_vec(&file)
            .map_err(|_| AppError::new(code::STORE, "资源归属记录无法保存"))?;
        storage::atomic_write(&self.path, &raw, None)
    }
    /// Keeps an upload that goes on at `target` of `owner`, for the holder
    /// of `entry_key` alone; gives the token it goes on with.
    pub fn open_upload(&self, owner: Owner, target: String, entry_key: Option<&str>) -> String {
        let token = uuid::Uuid::new_v4().simple().to_string();
        let mut uploads = self.uploads.lock();
        let time = std::time::Instant::now();
        uploads.retain(|_, upload| upload.expires > time);
        if uploads.len() >= MAX_UPLOADS {
            if let Some(oldest) = uploads
                .iter()
                .min_by_key(|(_, upload)| upload.expires)
                .map(|(token, _)| token.clone())
            {
                uploads.remove(&oldest);
            }
        }
        uploads.insert(
            token.clone(),
            Upload {
                owner,
                target,
                entry_key: entry_key.map(str::to_owned),
                expires: time + UPLOAD_LIFE,
            },
        );
        token
    }
    /// The upload `token` goes on with, for the holder of `entry_key`.
    pub fn upload(&self, token: &str, entry_key: Option<&str>) -> Option<Upload> {
        self.uploads
            .lock()
            .get(token)
            .filter(|upload| {
                upload.expires > std::time::Instant::now()
                    && upload.entry_key.as_deref() == entry_key
            })
            .cloned()
    }
    /// The upload `token` went on with is over.
    pub fn close_upload(&self, token: &str) {
        self.uploads.lock().remove(token);
    }
}

impl super::Gateway {
    /// `route` at the address of its provider `owner` names, as the provider
    /// has it now: where a request for what is kept there goes. Refused when
    /// the provider is not the one that keeps it, or has that address no more.
    pub(super) fn resource_route(&self, mut route: Route, owner: &Owner) -> Result<Route> {
        let s = self.request_state();
        let provider = s
            .store
            .providers
            .iter()
            .find(|p| p.id == owner.provider && p.id == route.provider.id)
            .ok_or_else(unavailable)?;
        route.provider.base_url = Self::endpoint_urls(&s.store, provider)
            .into_iter()
            .find(|url| super::endpoints::digest(url) == owner.endpoint)
            .ok_or_else(unavailable)?;
        Ok(route)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(provider: &str, endpoint: &str) -> Owner {
        Owner {
            provider: provider.into(),
            endpoint: DigestBytes::from_bytes(endpoint.as_bytes()),
        }
    }

    #[test]
    fn a_resource_is_kept_until_it_expires_and_across_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resources.json");
        let registry = Registry::new(path.clone());
        let later = now() + 60_000;
        registry
            .bind(Kind::GeminiFile, "files/a", owner("P1", "one"), later)
            .unwrap();
        registry
            .bind(
                Kind::GeminiCache,
                "cachedContents/b",
                owner("P2", "two"),
                later,
            )
            .unwrap();
        // Long gone already: kept as never seen.
        registry
            .bind(Kind::GeminiFile, "files/c", owner("P1", "one"), 1)
            .unwrap();
        assert_eq!(
            registry.owner(Kind::GeminiFile, "files/a"),
            Some(owner("P1", "one"))
        );
        // A kind is a namespace of its own.
        assert_eq!(registry.owner(Kind::GeminiCache, "files/a"), None);
        assert_eq!(registry.owner(Kind::GeminiFile, "files/c"), None);

        let reopened = Registry::new(path.clone());
        assert_eq!(
            reopened.owner(Kind::GeminiCache, "cachedContents/b"),
            Some(owner("P2", "two"))
        );
        // Renewed in place, and forgotten.
        reopened
            .bind(Kind::GeminiCache, "cachedContents/b", owner("P2", "two"), 2)
            .unwrap();
        assert_eq!(reopened.owner(Kind::GeminiCache, "cachedContents/b"), None);
        reopened.forget(Kind::GeminiFile, "files/a").unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        // What is kept names no address, only its digest.
        assert!(!raw.to_string().contains("one"));
        assert_eq!(Registry::new(path).entries.lock().len(), 0);
    }

    #[test]
    fn what_a_removed_provider_kept_is_forgotten_and_a_bad_file_is_started_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resources.json");
        std::fs::write(&path, b"{not json").unwrap();
        let registry = Registry::new(path.clone());
        let later = now() + 60_000;
        registry
            .bind(Kind::GeminiFile, "files/a", owner("P1", "one"), later)
            .unwrap();
        registry
            .bind(Kind::GeminiFile, "files/b", owner("P2", "two"), later)
            .unwrap();
        let token = registry.open_upload(
            owner("P1", "one"),
            "/upload/v1beta/files?upload_id=x".into(),
            None,
        );
        let mut store = super::super::Store::default();
        store
            .edit(
                crate::gateway::test_support::form(serde_json::json!({})),
                false,
            )
            .unwrap();
        let mut kept = store.providers.remove(0);
        kept.id = "P2".into();
        registry.retain(&[kept]);
        assert_eq!(registry.owner(Kind::GeminiFile, "files/a"), None);
        assert!(registry.upload(&token, None).is_none());
        assert_eq!(
            Registry::new(path).owner(Kind::GeminiFile, "files/b"),
            Some(owner("P2", "two"))
        );
    }

    #[test]
    fn an_upload_goes_on_for_the_key_that_started_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let registry = Registry::new(dir.path().join("resources.json"));
        let target = "/upload/v1beta/files?upload_id=fixture".to_owned();
        let token = registry.open_upload(owner("P1", "one"), target.clone(), Some("key-1"));
        assert!(registry.upload(&token, None).is_none());
        assert!(registry.upload(&token, Some("key-2")).is_none());
        let upload = registry.upload(&token, Some("key-1")).unwrap();
        assert_eq!((upload.owner, upload.target), (owner("P1", "one"), target));
        assert!(registry.upload("unknown", Some("key-1")).is_none());
        registry.close_upload(&token);
        assert!(registry.upload(&token, Some("key-1")).is_none());
        // Uploads are never written down.
        assert!(!dir.path().join("resources.json").exists());
    }
}
