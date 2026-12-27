//! Private files for the bodies memory is not given to.
use crate::storage;
use std::{
    io,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

/// A directory of the gateway's own under its data. It is made with the first
/// file put there, which most requests never are, and goes with the gateway.
#[derive(Clone)]
pub(super) struct Spool(Arc<Place>);
struct Place {
    parent: PathBuf,
    dir: OnceLock<storage::PrivateTempDir>,
}
/// This machine could not keep a body, for want of room or of leave to write:
/// no fault of whoever sent it.
#[derive(Debug)]
pub(super) struct Unkept(pub(super) io::Error);
impl std::fmt::Display for Unkept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "body not kept on this machine: {}", self.0)
    }
}
impl std::error::Error for Unkept {}

impl Spool {
    pub(super) fn new(parent: PathBuf) -> Self {
        Self(Arc::new(Place {
            parent,
            dir: OnceLock::new(),
        }))
    }
    /// An empty file, which is removed with its handle, and a writer to it.
    pub(super) async fn file(&self) -> Result<(tempfile::NamedTempFile, tokio::fs::File), Unkept> {
        let place = self.0.clone();
        let made = tokio::task::spawn_blocking(move || {
            let kept = |e: storage::AppError| io::Error::other(e.message);
            let dir = match place.dir.get() {
                Some(dir) => dir,
                None => {
                    // Of two made at once, the one not taken is removed.
                    let made =
                        storage::private_tempdir(&place.parent, "gateway-spool-").map_err(kept)?;
                    place.dir.get_or_init(|| made)
                }
            };
            let file = storage::private_tempfile(dir.path()).map_err(kept)?;
            let writer = file.reopen()?;
            Ok::<_, io::Error>((file, writer))
        })
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e)));
        let (file, writer) = made.map_err(Unkept)?;
        Ok((file, tokio::fs::File::from_std(writer)))
    }
    /// The files there now.
    #[cfg(test)]
    pub(super) fn files(&self) -> Vec<PathBuf> {
        let Some(dir) = self.0.dir.get() else {
            return vec![];
        };
        let entries = std::fs::read_dir(dir.path()).unwrap();
        entries.map(|entry| entry.unwrap().path()).collect()
    }
}
