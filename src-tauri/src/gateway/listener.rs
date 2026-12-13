//! One loopback listener; client state and cancellation remain in each Gateway.
use super::{client::DEFAULT_SHARED_PORT, forward, registry::Registry, ClientId};
use crate::{
    errors::code,
    storage::{self, AppError, Result},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    version: u32,
    port: u16,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub port: u16,
    pub revision: String,
    pub running_clients: Vec<ClientId>,
}

struct State {
    port: u16,
    revision: String,
    clients: Vec<ClientId>,
    shutdown: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
}
pub struct Listener {
    path: PathBuf,
    state: Mutex<State>,
}
pub struct Prepared {
    pub socket: Option<TcpListener>,
    pub port: u16,
    pub revision: String,
}
impl Listener {
    pub fn load(path: PathBuf, initial_port: Option<u16>) -> Result<Self> {
        let raw = storage::read_optional(&path)?;
        let config = match raw.as_deref() {
            // Where it stops being read, not what stands there: the parser's
            // own words may repeat a value of the file.
            Some(raw) => serde_json::from_slice::<Config>(raw).map_err(|e| {
                AppError::new(
                    code::SETTINGS,
                    &format!(
                        "共享网关配置损坏（第 {} 行第 {} 列），已保留原文件",
                        e.line(),
                        e.column()
                    ),
                )
            })?,
            None => Config {
                version: 2,
                port: initial_port.unwrap_or(DEFAULT_SHARED_PORT),
            },
        };
        if config.version != 2 || config.port == 0 {
            return Err(AppError::new(code::SETTINGS, "共享网关配置版本或端口无效"));
        }
        let revision = if raw.is_none() {
            let bytes = serde_json::to_vec_pretty(&config)
                .map_err(|_| AppError::new(code::STORE, "无法保存共享网关配置"))?;
            storage::atomic_write(&path, &bytes, Some("missing"))?;
            storage::digest(&bytes)
        } else {
            storage::revision(raw.as_deref())
        };
        Ok(Self {
            path,
            state: Mutex::new(State {
                port: config.port,
                revision,
                clients: Vec::new(),
                shutdown: None,
                task: None,
            }),
        })
    }
    pub(super) fn request_port(&self) -> Result<u16> {
        Ok(self.state.lock().port)
    }
    pub fn view(&self) -> Result<View> {
        let s = self.state.lock();
        Ok(View {
            port: s.port,
            revision: s.revision.clone(),
            running_clients: s.clients.clone(),
        })
    }
    pub fn check_revision(&self) -> Result<()> {
        if storage::revision(storage::read_optional(&self.path)?.as_deref())
            != self.view()?.revision
        {
            return Err(AppError::new(
                code::CONFLICT,
                "共享网关配置已被外部修改，请重新打开应用后重试",
            ));
        }
        Ok(())
    }
    pub fn set_port(&self, port: u16, expected: &str) -> Result<()> {
        let mut s = self.state.lock();
        if expected != s.revision {
            return Err(AppError::new(
                code::CONFLICT,
                "共享端口已变化，请刷新后重试",
            ));
        }
        if !s.clients.is_empty() {
            return Err(AppError::new(
                code::GATEWAY_ACTIVE,
                "请先停用全部客户端网关，再修改共享端口",
            ));
        }
        if port == 0 {
            return Err(AppError::new(code::SETTINGS, "本地端口必须为 1–65535"));
        }
        let bytes = serde_json::to_vec_pretty(&Config { version: 2, port })
            .map_err(|_| AppError::new(code::STORE, "无法保存共享网关配置"))?;
        storage::atomic_write(&self.path, &bytes, Some(&s.revision))?;
        s.port = port;
        s.revision = storage::digest(&bytes);
        Ok(())
    }
    /// Caller holds Registry::lifecycle until config commit and activation finish.
    pub async fn prepare(&self) -> Result<Prepared> {
        let view = self.view()?;
        if storage::revision(storage::read_optional(&self.path)?.as_deref()) != view.revision {
            return Err(AppError::new(
                code::CONFLICT,
                "共享网关配置已被外部修改，请重新打开应用后重试",
            ));
        }
        if !view.running_clients.is_empty() {
            return Ok(Prepared {
                socket: None,
                port: view.port,
                revision: view.revision,
            });
        }
        let socket = Self::bind(view.port).await?;
        let port = socket.local_addr().map_err(storage::io_error)?.port();
        Ok(Prepared {
            socket: Some(socket),
            port,
            revision: view.revision,
        })
    }
    /// A socket this process closed a moment ago is still held by a child it
    /// is starting, until that child becomes its own program. A port in use
    /// is asked for again for a tenth of a second before it is another's.
    async fn bind(port: u16) -> Result<TcpListener> {
        let mut left = 10;
        loop {
            match TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await {
                Ok(socket) => return Ok(socket),
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && left > 0 => {
                    left -= 1;
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                // The kind tells a port in use from one this user may not take.
                Err(error) => {
                    return Err(AppError::new(
                        code::PORT,
                        &format!(
                            "无法绑定共享本地端口（{}），请检查端口占用或修改端口",
                            error.kind()
                        ),
                    ))
                }
            }
        }
    }
    /// Caller already holds the client's state and the shared lifecycle guard.
    /// No configuration commit can happen after a failed listener lock, and the
    /// guard closes the gap between committing config and activating its socket.
    pub fn activate_with(
        &self,
        client: ClientId,
        listener: Option<TcpListener>,
        registry: Arc<Registry>,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut s = self.state.lock();
        commit()?;
        if !s.clients.contains(&client) {
            s.clients.push(client);
        }
        if let Some(listener) = listener {
            let (shutdown, rx) = watch::channel(false);
            s.shutdown = Some(shutdown);
            s.task = Some(tokio::spawn(forward::serve(registry, listener, rx)));
        }
        Ok(())
    }
    pub async fn deactivate(&self, client: ClientId) -> Result<()> {
        let task = {
            let mut s = self.state.lock();
            s.clients.retain(|id| *id != client);
            if s.clients.is_empty() {
                if let Some(shutdown) = s.shutdown.take() {
                    let _ = shutdown.send(true);
                }
                s.task.take()
            } else {
                None
            }
        };
        if let Some(task) = task {
            let _ = task.await;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteError {
    NotFound,
    Unauthorized,
}

pub fn token_matches(actual: &[u8], expected: &[u8]) -> bool {
    !expected.is_empty()
        && actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// Every header that is present must carry the same credential. Repeated
/// values are rejected before routing and again at the forwarding boundary.
pub fn authorized(headers: &hyper::HeaderMap, token: &str) -> bool {
    let bearer = headers.get_all(hyper::header::AUTHORIZATION);
    let api = headers.get_all("x-api-key");
    let google = headers.get_all("x-goog-api-key");
    let google_count = google.iter().count();
    let bearer_count = bearer.iter().count();
    let api_count = api.iter().count();
    if bearer_count > 1
        || api_count > 1
        || google_count > 1
        || bearer_count + api_count + google_count == 0
    {
        return false;
    }
    let bearer_matches = bearer.iter().next().is_none_or(|value| {
        let bytes = value.as_bytes();
        let Some(separator) = bytes.iter().position(|byte| *byte == b' ') else {
            return false;
        };
        if !bytes[..separator].eq_ignore_ascii_case(b"Bearer") {
            return false;
        }
        // RFC's auth scheme is case-insensitive; the credential is not. Only
        // ASCII SP belongs to the separator, never trailing token whitespace.
        let credential = &bytes[separator..];
        let start = credential
            .iter()
            .position(|byte| *byte != b' ')
            .unwrap_or(credential.len());
        token_matches(&credential[start..], token.as_bytes())
    });
    let api_matches = api
        .iter()
        .next()
        .is_none_or(|value| token_matches(value.as_bytes(), token.as_bytes()));
    bearer_matches
        && api_matches
        && google
            .iter()
            .next()
            .is_none_or(|v| token_matches(v.as_bytes(), token.as_bytes()))
}

/// Which of one client's credentials the headers carry: `Some(None)` is its
/// own token, `Some(Some(id))` a key it handed out. As in `route`, the headers
/// carry none when more than one credential matches them.
pub fn credential<'a>(
    headers: &hyper::HeaderMap,
    token: &str,
    keys: &'a [super::model::EntryKey],
) -> Option<Option<&'a str>> {
    let mut held = std::iter::once((token, None))
        .chain(
            keys.iter()
                .map(|key| (key.token.as_str(), Some(key.id.as_str()))),
        )
        .filter(|(credential, _)| authorized(headers, credential))
        .map(|(_, id)| id);
    let first = held.next()?;
    held.next().is_none().then_some(first)
}

/// Where a request is routed: the client whose gateway serves it, and the
/// client whose requests the credential carries. The two differ for the key
/// of a link of pi's: pi speaks through the other gateway then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Routed {
    pub client: ClientId,
    pub caller: ClientId,
}

#[cfg(test)]
pub fn route(
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
    registry: &Registry,
) -> std::result::Result<(ClientId, hyper::Uri), RouteError> {
    routed(uri, headers, registry).map(|(routed, uri)| (routed.client, uri))
}

/// Unprefixed routes use an exact local token, or one of the keys the client
/// handed out besides it: whichever it is, no other credential of any client
/// may match as well.
/// Models and protocol paths never infer a client (Grok also supports messages).
pub fn routed(
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
    registry: &Registry,
) -> std::result::Result<(Routed, hyper::Uri), RouteError> {
    let path = uri.path();
    // DeepSeek keeps its files outside `/v1` as well, where DSH alone is
    // spoken to.
    let deepseek = super::deepseek::beside_versions(path);
    let standard = path == "/v1"
        || path.starts_with("/v1/")
        || path.trim_end_matches('/') == "/alpha/search"
        || deepseek;
    let gemini = super::gemini::accepts(path) || super::gemini::telemetry(path);
    if !standard && !gemini {
        return Err(RouteError::NotFound);
    }
    // Authentication must not wait for any client's configuration transaction.
    let snapshot = registry.tokens_snapshot();
    let gateways: Vec<_> = snapshot
        .iter()
        .filter(|entry| entry.shared.strong_count() > 0)
        .collect();
    let mut matched = None;
    for gateway in gateways {
        let credentials = std::iter::once((&gateway.token, None))
            .chain(gateway.keys.iter().map(|(token, origin)| (token, *origin)));
        for (credential, origin) in credentials {
            if authorized(headers, credential) {
                if matched.is_some() {
                    return Err(RouteError::Unauthorized);
                }
                matched = Some(Routed {
                    client: gateway.client,
                    caller: origin.unwrap_or(gateway.client),
                });
            }
        }
    }
    let routed = matched.ok_or(RouteError::Unauthorized)?;
    let client = routed.client;
    // A client is spoken to at the paths of the protocols its providers may
    // speak: Antigravity at Gemini's alone, the others at the rest.
    let spoken = (client.speaks_gemini() && gemini) || (client.speaks_standard() && standard);
    if !spoken {
        return Err(RouteError::NotFound);
    }
    if deepseek && client != ClientId::Dsh {
        return Err(RouteError::NotFound);
    }
    // Codex's search is Codex's alone, at either of its paths.
    if matches!(
        path.trim_end_matches('/'),
        "/alpha/search" | "/v1/alpha/search"
    ) && client != ClientId::Codex
    {
        return Err(RouteError::NotFound);
    }
    Ok((routed, uri.clone()))
}

#[cfg(test)]
#[path = "listener_token_tests.rs"]
mod token_tests;
