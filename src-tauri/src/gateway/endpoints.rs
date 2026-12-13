//! Credential-free endpoint probes and bounded, hash-only conversation affinity.
use super::{connector, model::Provider, replay, Connector, Gateway, HttpClient, Route};
use crate::errors::code;
use crate::storage::{self, AppError, Result};
use futures_util::{stream, StreamExt};
use http_body_util::BodyExt;
use hyper::{header, Request};
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_PINS: usize = 8192;
const PIN_RETENTION_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const PIN_REFRESH: Duration = Duration::from_secs(60);
/// How long the times refreshed in memory may wait for a write of their own.
/// A process that ends before it loses at most this much of a pin's week.
const PIN_FLUSH: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub base_url: String,
    pub latency_ms: Option<u64>,
    pub status: Option<u16>,
    pub error: Option<String>,
    pub checked_at: u64,
}
impl Measurement {
    fn usable(&self) -> bool {
        self.error.is_none()
            && self.latency_ms.is_some()
            && self.status.is_some_and(|s| {
                (200..500).contains(&s) && !matches!(s, 407 | 421 | 429) && !(300..400).contains(&s)
            })
    }
}
struct Batch {
    config: String,
    checked: Instant,
    rows: Vec<Measurement>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Pin {
    endpoint: storage::DigestBytes,
    updated: u64,
}
pub struct Service {
    samples: Mutex<HashMap<String, Batch>>,
    flights: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    permits: tokio::sync::Semaphore,
    pins: Mutex<HashMap<storage::DigestBytes, Pin>>,
    /// Held from taking what the file is to hold until the file holds it, so
    /// that the file is replaced in that order and a thread gets one first
    /// pin. `pins` is free while the disk works.
    writing: Mutex<()>,
    /// Set while the file could not be read, or what it held could not be
    /// kept beside it: no pin is saved over it until it is read again.
    unread: AtomicBool,
    last_refresh_flush: Mutex<Option<Instant>>,
    diagnostics: Mutex<Option<(super::ClientId, crate::events::Service)>>,
    responses: Mutex<(HashMap<storage::DigestBytes, Pin>, Instant)>,
    path: PathBuf,
}
fn now() -> u64 {
    crate::storage::now_ms().max(0) as u64
}
pub(super) fn digest(value: &str) -> storage::DigestBytes {
    let normalized = url::Url::parse(value.trim())
        .map(|url| url.to_string())
        .unwrap_or_else(|_| value.trim().to_owned());
    storage::DigestBytes::from_bytes(normalized.trim_end_matches('/').as_bytes())
}
fn pin_key(provider: &Provider, kind: &str, id: &str) -> storage::DigestBytes {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(provider.id.as_bytes());
    hasher.update(b"\0");
    hasher.update(provider.version.as_bytes());
    hasher.update(b"\0");
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    hasher.update(id.as_bytes());
    storage::DigestBytes(hasher.finalize().into())
}
fn trim_pins(entries: &mut HashMap<storage::DigestBytes, Pin>, retention: u64) {
    let time = now();
    entries.retain(|_, p| {
        time.saturating_sub(p.updated) < retention && p.updated <= time.saturating_add(60_000)
    });
    while entries.len() >= MAX_PINS {
        if let Some(key) = entries
            .iter()
            .min_by_key(|(_, p)| p.updated)
            .map(|(k, _)| *k)
        {
            entries.remove(&key);
        } else {
            break;
        }
    }
}
/// The pins the file holds within their week. A file that cannot be read,
/// or holds what cannot be read and cannot be kept beside it, is an error:
/// pins that know nothing of it must not replace it.
fn load(path: &std::path::Path) -> Result<HashMap<storage::DigestBytes, Pin>> {
    let mut pins = match storage::read_optional(path)? {
        Some(raw) => match serde_json::from_slice(&raw) {
            Ok(pins) => pins,
            // The next first pin replaces the file: what could not be read
            // is kept beside it before that happens.
            Err(_) => storage::preserve_corrupt(path, &raw).map(|()| HashMap::new())?,
        },
        None => HashMap::new(),
    };
    trim_pins(&mut pins, PIN_RETENTION_MS);
    Ok(pins)
}
impl Service {
    pub fn new(path: PathBuf) -> Self {
        let loaded = load(&path);
        Self {
            samples: Mutex::new(HashMap::new()),
            flights: Mutex::new(HashMap::new()),
            permits: tokio::sync::Semaphore::new(4),
            unread: AtomicBool::new(loaded.is_err()),
            pins: Mutex::new(loaded.unwrap_or_default()),
            writing: Mutex::new(()),
            last_refresh_flush: Mutex::new(None),
            diagnostics: Mutex::new(None),
            responses: Mutex::new((HashMap::new(), Instant::now())),
            path,
        }
    }
    pub fn config(provider: &Provider, urls: &[String]) -> String {
        storage::digest(
            &serde_json::to_vec(&(&provider.version, urls)).expect("endpoint configuration"),
        )
    }
    fn fresh<'a>(samples: &'a HashMap<String, Batch>, id: &str, config: &str) -> Option<&'a Batch> {
        samples.get(id).filter(|b| b.config == config)
    }
    pub fn measurements(&self, provider: &Provider, urls: &[String]) -> Vec<Measurement> {
        Self::fresh(
            &self.samples.lock(),
            &provider.id,
            &Self::config(provider, urls),
        )
        .map(|b| b.rows.clone())
        .unwrap_or_default()
    }
    pub fn preferred(&self, provider: &Provider, urls: &[String]) -> String {
        self.measurements(provider, urls)
            .iter()
            .filter(|m| m.usable())
            .min_by_key(|m| m.latency_ms)
            .map(|m| m.base_url.clone())
            .unwrap_or_else(|| provider.base_url.clone())
    }
    pub(in crate::gateway) fn view_batch(
        &self,
        items: &[(&Provider, Vec<String>)],
    ) -> Vec<(Vec<Measurement>, String)> {
        let samples = self.samples.lock();
        items
            .iter()
            .map(|(provider, urls)| {
                let rows = Self::fresh(&samples, &provider.id, &Self::config(provider, urls))
                    .map(|b| b.rows.clone())
                    .unwrap_or_default();
                let preferred = rows
                    .iter()
                    .filter(|m| m.usable())
                    .min_by_key(|m| m.latency_ms)
                    .map(|m| m.base_url.clone())
                    .unwrap_or_else(|| provider.base_url.clone());
                (rows, preferred)
            })
            .collect()
    }
    pub fn due(&self, provider: &Provider, urls: &[String], seconds: u64) -> bool {
        self.wait_until_due(provider, urls, seconds) == Some(Duration::ZERO)
    }
    pub fn wait_until_due(
        &self,
        provider: &Provider,
        urls: &[String],
        seconds: u64,
    ) -> Option<Duration> {
        if urls.len() <= 1 {
            return None;
        }
        let interval = Duration::from_secs(seconds);
        let samples = self.samples.lock();
        Some(
            match Self::fresh(&samples, &provider.id, &Self::config(provider, urls)) {
                Some(batch) => interval.saturating_sub(batch.checked.elapsed()),
                None => Duration::ZERO,
            },
        )
    }
    pub fn retain(&self, providers: &[Provider]) {
        let contains = |id: &String| providers.iter().any(|p| &p.id == id);
        self.samples.lock().retain(|id, _| contains(id));
        self.flights.lock().retain(|id, _| contains(id));
    }
    pub fn diagnostics(&self, client: super::ClientId, events: crate::events::Service) {
        *self.diagnostics.lock() = Some((client, events));
    }
    /// Why no new thread is pinned, for the gateway's page.
    pub fn error(&self) -> Option<String> {
        self.unread
            .load(Ordering::Acquire)
            .then(|| "端点归属记录无法读取或备份，已保留原文件，新线程暂不发送请求".into())
    }
    /// Reads the file again where it could not be read or kept before; until
    /// that succeeds no pin is saved over it. Called with `writing` held.
    fn read_unread(&self) -> Result<()> {
        if self.unread.load(Ordering::Acquire) {
            let loaded = load(&self.path).map_err(|_| {
                AppError::new(code::ENDPOINT_AFFINITY, "端点归属记录无法保存，未发送请求")
            })?;
            self.pins.lock().extend(loaded);
            self.unread.store(false, Ordering::Release);
        }
        Ok(())
    }
    fn refresh_failed(&self, provider: &Provider) {
        use crate::events::{Action, Details, ErrorCode, Level, Phase, Reason, Record};
        if let Some((client, events)) = self.diagnostics.lock().as_ref() {
            let mut event = Record::new(
                Some(*client),
                Some(&provider.id),
                None,
                Reason::ConfigConflict,
                Action::Stopped,
                None,
                None,
            );
            event.level = Level::Warning;
            event.error_code = ErrorCode::EndpointAffinity;
            event.details = Details {
                local_code: Some(code::ENDPOINT_AFFINITY.into()),
                message: Some("端点归属刷新保存失败，已沿用原归属".into()),
                phase: Some(Phase::Admission),
                counted_failure: Some(false),
                ..Default::default()
            };
            events.emit(event);
        }
    }
    fn resolve_url(urls: &[String], hash: storage::DigestBytes) -> Result<String> {
        urls.iter()
            .find(|url| digest(url) == hash)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    code::ENDPOINT_REMOVED,
                    "线程使用的端点已移除，请恢复该端点或重新开启线程",
                )
            })
    }
    fn should_flush_refresh(&self) -> bool {
        let mut last = self.last_refresh_flush.lock();
        if last.is_none_or(|at| at.elapsed() >= PIN_FLUSH) {
            *last = Some(Instant::now());
            true
        } else {
            false
        }
    }
    /// Pure in-memory fast path when no on-disk initial pin write is needed.
    /// Existing-pin timestamps are refreshed in memory once per `PIN_REFRESH`
    /// and written at most once per `PIN_FLUSH` across all threads.
    fn select_fast(
        &self,
        provider: &Provider,
        urls: &[String],
        thread: Option<&str>,
        previous: Option<&str>,
    ) -> Option<Result<String>> {
        if let Some(previous) = previous {
            let responses = self.responses.lock();
            if let Some(pin) = responses
                .0
                .get(&pin_key(provider, "response", previous))
                .filter(|pin| now().saturating_sub(pin.updated) < 60 * 60 * 1000)
            {
                return Some(Self::resolve_url(urls, pin.endpoint));
            }
        }
        if let Some(thread) = thread {
            let key = pin_key(provider, "thread", thread);
            let mut pins = self.pins.lock();
            if let Some(pin) = pins.get_mut(&key) {
                let resolved = Self::resolve_url(urls, pin.endpoint);
                let time = now();
                if resolved.is_ok()
                    && time.saturating_sub(pin.updated) >= PIN_REFRESH.as_millis() as u64
                {
                    if self.should_flush_refresh() {
                        // Delegate the coalesced flush to `select` on the blocking pool.
                        return None;
                    }
                    pin.updated = time;
                }
                return Some(resolved);
            }
            return None;
        }
        Some(Ok(if previous.is_none() {
            self.preferred(provider, urls)
        } else {
            provider.base_url.clone()
        }))
    }
    // Called on a blocking worker only when choosing a connection, never per frame.
    fn select(
        &self,
        provider: &Provider,
        urls: &[String],
        thread: Option<&str>,
        previous: Option<&str>,
        fresh: bool,
    ) -> Result<String> {
        if let Some(previous) = previous {
            let responses = self.responses.lock();
            if let Some(pin) = responses
                .0
                .get(&pin_key(provider, "response", previous))
                .filter(|pin| now().saturating_sub(pin.updated) < 60 * 60 * 1000)
            {
                return Self::resolve_url(urls, pin.endpoint);
            }
        }
        if let Some(thread) = thread {
            let key = pin_key(provider, "thread", thread);
            let writing = self.writing.lock();
            self.read_unread()?;
            let mut pins = self.pins.lock();
            if let Some(pin) = pins.get_mut(&key) {
                let url = Self::resolve_url(urls, pin.endpoint)?;
                let time = now();
                if time.saturating_sub(pin.updated) >= PIN_REFRESH.as_millis() as u64 {
                    pin.updated = time;
                    let saved = pins.clone();
                    drop(pins);
                    let written = Self::write_pins(&self.path, &saved);
                    drop(writing);
                    if written.is_err() {
                        self.refresh_failed(provider);
                    } else {
                        *self.last_refresh_flush.lock() = Some(Instant::now());
                    }
                }
                return Ok(url);
            }
            drop(pins);
            let url = if previous.is_none() && fresh {
                self.preferred(provider, urls)
            } else {
                provider.base_url.clone()
            };
            let pin = Pin {
                endpoint: digest(&url),
                updated: now(),
            };
            let url = Self::resolve_url(urls, pin.endpoint)?;
            // The pin enters `pins` only once the file holds it: until then no
            // request of the thread is sent, and a failed write leaves `pins`
            // as it was. Meanwhile only the times in `pins` move.
            let mut saved = self.pins.lock().clone();
            trim_pins(&mut saved, PIN_RETENTION_MS);
            saved.insert(key, pin.clone());
            Self::write_pins(&self.path, &saved)?;
            let mut pins = self.pins.lock();
            pins.retain(|kept, _| saved.contains_key(kept));
            pins.insert(key, pin);
            drop(pins);
            *self.last_refresh_flush.lock() = Some(Instant::now());
            return Ok(url);
        }
        Ok(if previous.is_none() {
            self.preferred(provider, urls)
        } else {
            provider.base_url.clone()
        })
    }
    fn write_pins(
        path: &std::path::Path,
        entries: &HashMap<storage::DigestBytes, Pin>,
    ) -> Result<()> {
        let raw = serde_json::to_vec(entries)
            .map_err(|_| AppError::new(code::ENDPOINT_AFFINITY, "端点归属记录无法保存"))?;
        storage::atomic_write(path, &raw, None)
            .map_err(|_| AppError::new(code::ENDPOINT_AFFINITY, "端点归属记录无法保存，未发送请求"))
    }
    pub fn remember(&self, provider: &Provider, response: &str) {
        if response.is_empty() || response.len() > 1024 {
            return;
        }
        let mut guard = self.responses.lock();
        let (pins, last_trim) = &mut *guard;
        if pins.len() >= MAX_PINS || last_trim.elapsed() >= Duration::from_secs(60) {
            trim_pins(pins, 60 * 60 * 1000);
            *last_trim = Instant::now();
        }
        pins.insert(
            pin_key(provider, "response", response),
            Pin {
                endpoint: digest(&provider.base_url),
                updated: now(),
            },
        );
    }
}

async fn request(
    client: &HttpClient,
    url: &str,
) -> std::result::Result<(u16, hyper::body::Incoming), &'static str> {
    let url = url::Url::parse(url).map_err(|_| "INVALID_ENDPOINT")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("INVALID_ENDPOINT");
    }
    let request = Request::get(url.as_str())
        .header(header::USER_AGENT, "vela/endpoint-probe")
        .header(header::ACCEPT, "*/*")
        .body(replay::empty())
        .map_err(|_| "INVALID_ENDPOINT")?;
    let response = tokio::time::timeout(PROBE_TIMEOUT, client.request(request))
        .await
        .map_err(|_| "PROBE_TIMEOUT")?
        .map_err(|e| connector::diagnostic_code(&e))?;
    Ok((response.status().as_u16(), response.into_body()))
}
async fn measure(
    client: HttpClient,
    base_url: String,
    before_start: impl Fn() -> bool,
    still_eligible: impl Fn() -> bool,
) -> Option<Measurement> {
    if !before_start() {
        return None;
    }
    // CC Switch uses a warmup GET, then time-to-response-headers. Drain only a
    // small warmup body to reuse a connection, never parse/store response text.
    if let Ok((_, mut body)) = request(&client, &base_url).await {
        let _ = tokio::time::timeout(Duration::from_millis(500), async {
            let mut bytes = 0;
            while let Some(Ok(frame)) = body.frame().await {
                bytes += frame.data_ref().map_or(0, |v| v.len());
                if bytes > 64 * 1024 {
                    break;
                }
            }
        })
        .await;
    }
    if !still_eligible() {
        return None;
    }
    let started = Instant::now();
    let result = request(&client, &base_url).await;
    let latency = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    Some(match result {
        Ok((status, _)) => Measurement {
            base_url,
            latency_ms: Some(latency),
            status: Some(status),
            error: None,
            checked_at: now(),
        },
        Err(code) => Measurement {
            base_url,
            latency_ms: None,
            status: None,
            error: Some(code.into()),
            checked_at: now(),
        },
    })
}
impl Gateway {
    pub(super) fn endpoint_urls(store: &super::Store, provider: &Provider) -> Vec<String> {
        let mut urls = vec![provider.base_url.clone()];
        if let Some(extra) = store.provider_endpoints.get(&provider.id) {
            urls.extend(
                extra
                    .iter()
                    .filter(|url| digest(url) != digest(&provider.base_url))
                    .cloned(),
            );
        }
        urls
    }
    pub(super) async fn endpoint_route(
        &self,
        mut route: Route,
        thread: Option<&str>,
        previous: Option<&str>,
        fresh: bool,
    ) -> Result<Route> {
        let urls = {
            let s = self.request_state();
            let provider = s
                .store
                .providers
                .iter()
                .find(|p| p.id == route.provider.id && p.version == route.provider.version)
                .ok_or_else(|| AppError::new(code::PROVIDER, "供应商配置已变化"))?;
            Self::endpoint_urls(&s.store, provider)
        };
        // The pin is looked up with the gateway's state unlocked: a lookup
        // that waits must not hold every other request up. The route's
        // provider is the saved one by id and version; its address may be an
        // endpoint chosen before, and the saved one comes first in `urls`.
        route.provider.base_url.clone_from(&urls[0]);
        if let Some(fast) = self
            .0
            .endpoints
            .select_fast(&route.provider, &urls, thread, previous)
        {
            route.provider.base_url = fast?;
            return Ok(route);
        }
        let provider = route.provider.clone();
        let gateway = self.clone();
        let thread = thread.map(str::to_owned);
        let previous = previous.map(str::to_owned);
        route.provider.base_url = tokio::task::spawn_blocking(move || {
            gateway.0.endpoints.select(
                &provider,
                &urls,
                thread.as_deref(),
                previous.as_deref(),
                fresh,
            )
        })
        .await
        .map_err(|_| AppError::new(code::ENDPOINT_AFFINITY, "端点归属检查失败"))??;
        Ok(route)
    }
    pub async fn probe_endpoints(&self, id: &str, force: bool) -> Result<super::View> {
        self.measure_endpoints(id, force).await?;
        self.try_view()
    }
    /// Measures the endpoints of provider `id` when they are due, or with
    /// `force` whenever asked, and keeps what was measured. A view is for
    /// whoever asks for one: the prober that runs unasked reads none.
    async fn measure_endpoints(&self, id: &str, force: bool) -> Result<()> {
        if !self
            .request_state()
            .store
            .providers
            .iter()
            .any(|p| p.id == id)
        {
            return Err(AppError::new(code::PROVIDER, "供应商不存在"));
        }
        let requested = Instant::now();
        let gate = self
            .0
            .endpoints
            .flights
            .lock()
            .entry(id.to_owned())
            .or_default()
            .clone();
        let _flight = gate.lock().await;
        let (provider, urls, seconds, port, mut stop) = {
            let s = self.request_state();
            let p = s
                .store
                .providers
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))?
                .clone();
            let urls = Self::endpoint_urls(&s.store, &p);
            (
                p,
                urls,
                s.store.settings.endpoint_probe_seconds,
                self.listener_view().port,
                s.shutdown.as_ref().map(|s| s.subscribe()),
            )
        };
        let config = Service::config(&provider, &urls);
        let recent = Service::fresh(&self.0.endpoints.samples.lock(), id, &config)
            .is_some_and(|b| b.checked >= requested);
        if recent
            || (!force
                && (!self.is_mode_eligible(id) || !self.0.endpoints.due(&provider, &urls, seconds)))
        {
            return Ok(());
        }
        let client = self
            .0
            .clients
            .lock()
            .entry(format!("probe:{port}"))
            .or_insert_with(|| {
                Client::builder(TokioExecutor::new())
                    .pool_idle_timeout(Duration::from_secs(60))
                    .pool_max_idle_per_host(1)
                    .retry_canceled_requests(false)
                    .build(
                        Connector::new(PROBE_TIMEOUT, port)
                            .with_shared_port(self.0.registry.port.clone()),
                    )
            })
            .clone();
        let probes = stream::iter(urls.iter().cloned())
            .map(|url| {
                let client = client.clone();
                async move {
                    let _permit = self
                        .0
                        .endpoints
                        .permits
                        .acquire()
                        .await
                        .expect("probe semaphore stays open");
                    measure(
                        client,
                        url,
                        || {
                            force
                                || (!self.freeze_gate().is_frozen(self.client_id())
                                    && self.is_mode_eligible(id))
                        },
                        || force || self.is_mode_eligible(id),
                    )
                    .await
                }
            })
            .buffered(4)
            .collect::<Vec<_>>();
        let stopping = async {
            if let Some(stop) = &mut stop {
                if !*stop.borrow() {
                    let _ = stop.changed().await;
                }
            } else {
                std::future::pending::<()>().await;
            }
        };
        let rows = tokio::select! {
            rows = probes => rows,
            _ = stopping => return Err(AppError::new(code::GATEWAY_STOPPED, "网关已停止，测速已取消")),
        };
        let Some(rows) = rows.into_iter().collect::<Option<Vec<_>>>() else {
            return Ok(());
        };
        let s = self.request_state();
        if let Some(current) = s.store.providers.iter().find(|p| p.id == id) {
            if (force || s.store.routes_to(current))
                && Service::config(current, &Self::endpoint_urls(&s.store, current)) == config
            {
                self.0.endpoints.samples.lock().insert(
                    id.to_owned(),
                    Batch {
                        config,
                        checked: Instant::now(),
                        rows,
                    },
                );
            }
        }
        drop(s);
        self.changed();
        Ok(())
    }
    pub fn next_endpoint_probe_wait(&self) -> Option<Duration> {
        if self.0.registry.freeze.is_frozen(self.client_id()) {
            return None;
        }
        let s = self.request_state();
        if !s.running {
            return None;
        }
        s.store
            .providers
            .iter()
            .filter(|p| s.store.routes_to(p))
            .filter_map(|p| {
                self.0.endpoints.wait_until_due(
                    p,
                    &Self::endpoint_urls(&s.store, p),
                    s.store.settings.endpoint_probe_seconds,
                )
            })
            .min()
    }
    pub async fn probe_due_endpoints(&self) {
        if self.0.registry.freeze.is_frozen(self.client_id()) {
            return;
        }
        let ids = {
            let s = self.request_state();
            if !s.running {
                return;
            }
            s.store
                .providers
                .iter()
                .filter(|p| {
                    s.store.routes_to(p)
                        && self.0.endpoints.due(
                            p,
                            &Self::endpoint_urls(&s.store, p),
                            s.store.settings.endpoint_probe_seconds,
                        )
                })
                .map(|p| p.id.clone())
                .collect::<Vec<_>>()
        };
        stream::iter(ids)
            .for_each_concurrent(4, |id| async move {
                let _ = self.measure_endpoints(&id, false).await;
            })
            .await;
    }
}

#[cfg(test)]
#[path = "endpoints_io_tests.rs"]
mod io_tests;
#[cfg(test)]
#[path = "endpoints_tests.rs"]
mod tests;
