//! Pieces shared by the modules that download a whole response into memory.
use parking_lot::Mutex;
use std::{collections::HashMap, sync::LazyLock, time::Duration};

type ClientKey = (u64, Option<u64>, &'static str);

static CLIENTS: LazyLock<Mutex<HashMap<ClientKey, reqwest::Client>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Shared direct HTTP client (no proxy, no redirects) reusing parsed system TLS roots.
pub fn direct_client(
    connect_secs: u64,
    timeout_secs: Option<u64>,
    user_agent: &'static str,
) -> reqwest::Result<reqwest::Client> {
    let key = (connect_secs, timeout_secs, user_agent);
    if let Some(client) = CLIENTS.lock().get(&key).cloned() {
        return Ok(client);
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(connect_secs))
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(30));
    if !user_agent.is_empty() {
        builder = builder.user_agent(user_agent);
    }
    if let Some(secs) = timeout_secs {
        builder = builder.timeout(Duration::from_secs(secs));
    }
    let client = builder.build()?;
    let mut guard = CLIENTS.lock();
    if guard.len() >= 16 {
        guard.clear();
    }
    guard.insert(key, client.clone());
    Ok(client)
}

/// Client for the public catalogs: direct, no redirects, 30 seconds in all.
pub fn catalog_client() -> reqwest::Result<reqwest::Client> {
    direct_client(10, Some(30), concat!("vela/", env!("CARGO_PKG_VERSION")))
}

/// Reads the whole body, refusing one longer than `limit` bytes. The error is
/// the caller's wording for a body that broke off or for one that is too long.
pub async fn body(
    response: &mut reqwest::Response,
    limit: u64,
    interrupted: &'static str,
    too_large: &'static str,
) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| interrupted)? {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            return Err(too_large);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
