//! What starting and stopping come to for every client's gateway, once the
//! client's own files are dealt with.
use super::{Gateway, Inner};
use std::path::Path;
use tokio::sync::watch;

impl Gateway {
    /// The gateway serves from here on, over the listener just bound. One
    /// that ran for pi alone keeps its stop signal: pi's requests in flight
    /// go on.
    pub(super) fn began(&self, s: &mut Inner, home: &Path) {
        if !s.running {
            s.shutdown = Some(watch::channel(false).0);
        }
        let editable = s.editable_mut();
        editable.home = Some(home.to_owned());
        editable.running = true;
        s.last_successful = None;
        s.error = None;
        self.0.admission.configure_store(&s.store, true);
        self.0.compaction.provider_names(&s.store.providers);
        self.wake_endpoint_prober();
    }
    /// The gateway serves no more: what it still serves is told to end.
    pub(super) fn ended(&self, s: &mut Inner) {
        if let Some(shutdown) = s.shutdown.take() {
            let _ = shutdown.send(true);
        }
        s.editable_mut().running = false;
        s.error = None;
        self.0.admission.configure_store(&s.store, false);
        self.wake_endpoint_prober();
    }
}
