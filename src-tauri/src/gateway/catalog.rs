//! Read-only model discovery. Shares connection policy, never business admission.
use super::{
    circuit, connector,
    english::{self, english},
    quota::{now, Query},
    replay,
};
use crate::errors::code;
use crate::storage::{self, AppError, Result};
use http_body_util::BodyExt;
use hyper::{header, Request};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

const UNAVAILABLE: &str = "模型缓存不可用，可手动刷新";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, crate::models_dev::Metadata>,
    pub provider_id: String,
    pub version: String,
    pub models: Vec<String>,
    /// What the provider's own Gemini list declared each model it named
    /// serves (`supportedGenerationMethods`): embedding models among them,
    /// which `models`, of those that generate, leaves out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub methods: BTreeMap<String, Vec<String>>,
    pub checked_at: Option<u64>,
    pub stale: bool,
    pub error: Option<String>,
    /// The error is that the provider has no list to be read, which asking
    /// again does not change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
    pub retry_at: Option<u64>,
}
#[derive(Default)]
struct Entry {
    in_flight: Option<View>,
    completed: Option<Instant>,
}
pub struct Service {
    entries: Mutex<HashMap<String, Arc<AsyncMutex<Entry>>>>,
    permits: Semaphore,
    path: PathBuf,
    disk: Mutex<(File, bool)>,
}
#[derive(Clone, Serialize, Deserialize)]
struct File {
    version: u8,
    providers: BTreeMap<String, View>,
}
impl Default for File {
    fn default() -> Self {
        Self {
            version: 1,
            providers: BTreeMap::new(),
        }
    }
}
impl Service {
    pub fn new(path: PathBuf) -> Self {
        let loaded = storage::read_optional(&path).and_then(|bytes| {
            let file: File = bytes
                .map(|bytes| {
                    serde_json::from_slice(&bytes)
                        .map_err(|_| AppError::new(code::MODELS, UNAVAILABLE))
                })
                .transpose()?
                .unwrap_or_default();
            if file.version != 1 {
                return Err(AppError::new(code::MODELS, UNAVAILABLE));
            }
            Ok(file)
        });
        let corrupt = loaded.is_err();
        Self {
            entries: Mutex::new(HashMap::new()),
            permits: Semaphore::new(3),
            path,
            disk: Mutex::new((loaded.unwrap_or_default(), corrupt)),
        }
    }
    pub fn cached(&self, id: &str, version: &str) -> View {
        let disk = self.disk.lock();
        let mut view = disk.0.providers.get(id).cloned().unwrap_or(View {
            metadata: BTreeMap::new(),
            provider_id: id.into(),
            version: version.into(),
            models: vec![],
            methods: BTreeMap::new(),
            checked_at: None,
            stale: false,
            error: None,
            unlisted: false,
            retry_at: None,
        });
        view.stale = view.version != version;
        if disk.1 {
            view.error = Some(UNAVAILABLE.into());
            view.stale = true;
        }
        view
    }
    /// Called only while the gateway holds its current provider/configuration lock.
    pub fn commit(&self, view: &View) -> Result<()> {
        {
            let mut disk = self.disk.lock();
            if disk.1 && view.error.is_some() {
                return Ok(());
            }
            let mut next = disk.0.clone();
            next.providers
                .insert(view.provider_id.clone(), view.clone());
            self.write(&next)?;
            *disk = (next, false);
        }
        let prefix = format!("{}:", view.provider_id);
        let entries: Vec<_> = self
            .entries
            .lock()
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(_, entry)| entry.clone())
            .collect();
        for entry in entries {
            if let Ok(mut guard) = entry.try_lock() {
                guard.in_flight = None;
            }
        }
        Ok(())
    }
    fn write(&self, file: &File) -> Result<()> {
        let bytes = serde_json::to_vec(file)
            .map_err(|_| AppError::new(code::MODELS, "无法保存模型缓存"))?;
        storage::atomic_write(&self.path, &bytes, None)
    }
    pub fn remove(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        // In-flight queries may finish through their Arc, but can no longer
        // retain a deleted provider in the cache or pass Gateway's live check.
        self.entries.lock().retain(|key, _| {
            !ids.iter().any(|id| {
                key.strip_prefix(id)
                    .is_some_and(|tail| tail.starts_with(':'))
            })
        });
        let mut disk = self.disk.lock();
        // Keep a damaged file for recovery rather than replacing it with an empty cache.
        if disk.1 {
            return Ok(());
        }
        let mut next = disk.0.clone();
        next.providers.retain(|id, _| !ids.contains(id));
        self.write(&next)?;
        disk.0 = next;
        Ok(())
    }
    pub fn discard_version(&self, id: &str, version: &str) {
        self.entries.lock().remove(&format!("{id}:{version}"));
    }
    pub async fn query_with_connection(
        &self,
        input: Query,
        force: bool,
        connection: Option<&super::grok_config::Connection>,
    ) -> Result<View> {
        if !force {
            return Ok(self.cached(&input.id, &input.version));
        }
        let began = Instant::now();
        let key = format!("{}:{}", input.id, input.version);
        let entry = {
            let mut entries = self.entries.lock();
            entries.retain(|k, _| !k.starts_with(&format!("{}:", input.id)) || k == &key);
            entries
                .entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(Entry::default())))
                .clone()
        };
        let mut entry = entry.lock().await;
        let current = entry
            .in_flight
            .clone()
            .unwrap_or_else(|| self.cached(&input.id, &input.version));
        if entry.completed.is_some_and(|t| t >= began)
            || current.retry_at.is_some_and(|t| t > now())
        {
            return Ok(current);
        }
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| AppError::new(code::MODELS, "模型查询已停止"))?;
        let result = tokio::time::timeout(Duration::from_secs(10), fetch(&input, connection)).await;
        let mut next_view = self.cached(&input.id, &input.version);
        next_view.checked_at = Some(now());
        next_view.retry_at = None;
        next_view.unlisted = false;
        match result {
            Ok(Ok((models, methods))) => {
                next_view.version = input.version.clone();
                next_view.models = models;
                next_view.methods = methods;
                next_view.stale = false;
                next_view.error = None;
            }
            failure => {
                let failure = match failure {
                    Ok(Err(e)) => e,
                    _ => Failure::new("模型列表查询超时"),
                };
                next_view.stale = next_view.version != input.version;
                next_view.error = Some(failure.message);
                next_view.unlisted = failure.unlisted;
                next_view.retry_at = failure.retry_at;
            }
        }
        entry.completed = Some(Instant::now());
        entry.in_flight = Some(next_view.clone());
        Ok(next_view)
    }
}
struct Failure {
    message: String,
    retry_at: Option<u64>,
    unlisted: bool,
}
impl Failure {
    fn new(message: &str) -> Self {
        Self {
            message: message.into(),
            retry_at: None,
            unlisted: false,
        }
    }
}

pub(super) fn local_list(
    gateway: &super::Gateway,
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
) -> Option<hyper::Response<replay::WireBody>> {
    // Codex has a catalog of its own, and Antigravity is answered in Gemini's
    // form by `gemini_list`, under these paths as under `/v1beta/models`.
    if matches!(
        gateway.client_id(),
        super::ClientId::Codex | super::ClientId::Agy
    ) || !matches!(uri.path(), "/models" | "/v1/models")
    {
        return None;
    }
    let pairs: Vec<_> = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()).collect();
    if pairs.iter().any(|(key, _)| key == "client_version") {
        return None;
    }
    let anthropic =
        gateway.client_id() == super::ClientId::Claude || headers.contains_key("anthropic-version");
    let selected_protocol = if gateway.client_id() == super::ClientId::Dsh {
        gateway
            .0
            .inner
            .lock()
            .store
            .dsh
            .as_ref()
            .map(|s| s.options.protocol)
    } else {
        None
    };
    let models = gateway.model_union(selected_protocol);
    if models.is_empty() {
        return None;
    }
    let mut value = if anthropic {
        match anthropic_list(&models, &pairs) {
            Ok(value) => value,
            Err(()) => {
                return Some(super::forward::error(
                    hyper::StatusCode::BAD_REQUEST,
                    code::MODELS,
                    english!("The paging parameters of the model list are not valid."),
                ))
            }
        }
    } else {
        serde_json::json!({"object":"list", "data":models.iter().map(|id| serde_json::json!({
            "id":id,"object":"model","created":0,"owned_by":"vela"
        })).collect::<Vec<_>>()})
    };
    if anthropic {
        let usage = gateway.0.usage.lock().clone();
        let prices = usage.as_ref().and_then(|u| u.prices().ok());
        if let Some(prices) = prices {
            let (choices, _) = gateway.0.model_list.snapshot();
            for model in value["data"].as_array_mut().into_iter().flatten() {
                if let Some(name) = model["id"]
                    .as_str()
                    .and_then(|id| prices.models_dev.metadata_from(id, choices.source(id)))
                    .and_then(|m| m.name)
                {
                    model["display_name"] = name.into();
                }
            }
        }
    }
    english::models(&mut value);
    Some(
        hyper::Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(replay::full(
                serde_json::to_vec(&value).expect("model list JSON"),
            ))
            .expect("model list response"),
    )
}
/// The effort tiers Antigravity lists as models of their own: the model they
/// are tiers of, the name it shows for that model, and the tiers. Measured
/// against agy 1.5.25, a tier at a time: asked to run `gemini-4-carbon-high`
/// it calls `gemini-4-carbon` and names the tier in
/// `thinkingConfig.thinkingLevel`, and it finds a saved choice by the name
/// `Gemini 4 Carbon (High)`. Only a family it does this for may stand here.
/// Any other suffixed name it calls as listed, a model no provider has, and
/// it may run that in place of the model the name was listed beside.
const AGY_EFFORT_TIERS: [(&str, &str, &[&str]); 5] = [
    (
        "gemini-4-carbon",
        "Gemini 4 Carbon",
        &["Low", "Medium", "High"],
    ),
    (
        "gemini-4-argon",
        "Gemini 4 Argon",
        &["Low", "Medium", "High"],
    ),
    (
        "gemini-4-hydrogen",
        "Gemini 4 Hydrogen",
        &["Low", "Medium", "High", "XHigh"],
    ),
    (
        "gemini-4-neon",
        "Gemini 4 Neon",
        &["Low", "Medium", "High", "XHigh"],
    ),
    (
        "gemini-3.8-flash",
        "Gemini 3.8 Flash",
        &["Low", "Medium", "High"],
    ),
];
/// The entries of a model's effort tiers: the model's own entry under the
/// tier's names. A tier the list holds already stays where the user put it.
fn agy_effort_tiers(
    id: &str,
    model: &serde_json::Value,
    listed: &[String],
) -> Vec<serde_json::Value> {
    let Some((_, label, tiers)) = AGY_EFFORT_TIERS.iter().find(|(base, ..)| *base == id) else {
        return Vec::new();
    };
    tiers
        .iter()
        .map(|tier| (format!("{id}-{}", tier.to_ascii_lowercase()), tier))
        .filter(|(name, _)| !listed.contains(name))
        .map(|(name, tier)| {
            let mut entry = model.clone();
            entry["name"] = format!("models/{name}").into();
            // The name agy itself has for the tier, whatever the model is
            // called here: a choice it saved is looked up by that name.
            entry["displayName"] = format!("{label} ({tier})").into();
            entry
        })
        .collect()
}
/// The entries of the list Antigravity is given: the queue's models in the
/// order the user set, each it has effort tiers for followed by them, so that
/// a tier can be chosen as it is without the gateway.
pub(super) fn agy_models(gateway: &super::Gateway) -> Vec<serde_json::Value> {
    let ids = gateway.model_union(None);
    let usage = gateway.0.usage.lock().clone();
    let prices = usage.as_ref().and_then(|u| u.prices().ok());
    let (choices, _) = gateway.0.model_list.snapshot();
    let declared = declared_methods(gateway);
    // Models that embed and do not generate are listed after the rest, as
    // their providers declared them: no list of chat models names them.
    let embedding: Vec<_> = declared
        .iter()
        .filter(|(id, methods)| {
            embeds(methods) && !methods.iter().any(|m| m == "generateContent") && !ids.contains(id)
        })
        .map(|(id, methods)| {
            serde_json::json!({
                "name": format!("models/{id}"),
                "displayName": id,
                "supportedGenerationMethods": methods,
            })
        })
        .collect();
    ids.iter()
        // A model is named in the address of every request for it.
        .filter(|id| super::gemini::valid_model(id))
        .flat_map(|id| {
            let known = choices.describe(
                id,
                prices
                    .as_ref()
                    .and_then(|p| p.models_dev.metadata_from(id, choices.source(id))),
            );
            let mut model = serde_json::json!({
                "name": format!("models/{id}"),
                "displayName": known.as_ref().and_then(|m| m.name.as_deref()).unwrap_or(id),
                "supportedGenerationMethods": declared
                    .get(id)
                    .filter(|methods| !methods.is_empty())
                    .map_or_else(|| serde_json::json!(["generateContent", "countTokens"]), |m| m.clone().into()),
            });
            if let Some(context) = known.as_ref().and_then(|m| m.context) {
                model["inputTokenLimit"] = context.into();
            }
            if let Some(output) = known.as_ref().and_then(|m| m.output) {
                model["outputTokenLimit"] = output.into();
            }
            let tiers = agy_effort_tiers(id, &model, &ids);
            std::iter::once(model).chain(tiers)
        })
        .chain(embedding)
        .collect()
}
/// How long Antigravity's list request waits on the providers' own lists. A
/// query gives up after ten seconds, and `agy` after about fifteen.
const AGY_LIST_WAIT: Duration = Duration::from_secs(12);
/// The queued providers whose own list the queue's would take and does not
/// have: none is saved for the provider as it now is, and no whitelist stands
/// in its place. `None` when no provider is queued at all.
fn providers_unlisted(gateway: &super::Gateway) -> Option<Vec<(String, String)>> {
    let state = gateway.0.inner.lock();
    let mut queued = state
        .store
        .providers
        .iter()
        .filter(|p| p.ordinary())
        .peekable();
    queued.peek()?;
    Some(
        queued
            .filter(|p| p.allowed_models.is_none())
            .filter(|p| {
                let cached = gateway.0.catalog.cached(&p.id, &p.version);
                cached.stale || cached.models.is_empty()
            })
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect(),
    )
}
/// Asks each of `providers` for its list, all at once, and keeps the answers
/// as a refresh by hand does. Gives the name of the first that failed: why is
/// told beside its list in Vela.
async fn list_providers(
    gateway: &super::Gateway,
    providers: &[(String, String)],
) -> Option<String> {
    let asked = providers
        .iter()
        .map(|(id, _)| tokio::time::timeout(AGY_LIST_WAIT, gateway.list_models(id, true)));
    let answers = futures_util::future::join_all(asked).await;
    providers
        .iter()
        .zip(answers)
        .find_map(|((_, name), answer)| {
            let failed = !matches!(answer, Ok(Ok(view)) if view.error.is_none());
            failed.then(|| name.clone())
        })
}
/// Antigravity asks its gateway which models there are and starts on the
/// first of them, so the queue's own list answers, under every path it may
/// be asked by. With no model known yet the queued providers are asked for
/// theirs first: passed on, a provider's own list would lack the effort tiers
/// and could take longer than `agy` waits for it.
pub(super) async fn gemini_list(
    gateway: &super::Gateway,
    uri: &hyper::Uri,
) -> Option<hyper::Response<replay::WireBody>> {
    if gateway.client_id() != super::ClientId::Agy || !super::gemini::listing(uri.path()) {
        return None;
    }
    let mut models = agy_models(gateway);
    if models.is_empty() {
        // With no provider queued none has a list the queue's would take,
        // and the request goes the way of any other, as it always has.
        let providers = providers_unlisted(gateway)?;
        let failed = list_providers(gateway, &providers).await;
        models = agy_models(gateway);
        if models.is_empty() {
            return Some(super::forward::error(
                hyper::StatusCode::SERVICE_UNAVAILABLE,
                code::MODELS,
                match failed {
                    Some(name) => english!(
                        "No model is available yet: the model list of provider {} could not be read."
                    )
                    .with(
                        &name,
                        english!(
                            "No model is available yet: a provider's model list could not be read."
                        ),
                    ),
                    None => english!(
                        "No model is available yet: refresh the providers' model lists in Vela, or name the models there."
                    ),
                },
            ));
        }
    }
    let mut value = serde_json::json!({ "models": models });
    english::models(&mut value);
    Some(
        hyper::Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(replay::full(
                serde_json::to_vec(&value).expect("model list JSON"),
            ))
            .expect("model list response"),
    )
}
fn anthropic_list(
    models: &[String],
    pairs: &[(std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)],
) -> std::result::Result<serde_json::Value, ()> {
    let get = |key: &str| -> std::result::Result<Option<&str>, ()> {
        let mut values = pairs
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.as_ref());
        let first = values.next();
        if values.next().is_some() {
            return Err(());
        }
        Ok(first)
    };
    let limit = get("limit")?
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| ())?
        .unwrap_or(1000);
    if !(1..=1000).contains(&limit) {
        return Err(());
    }
    let after = get("after_id")?;
    let before = get("before_id")?;
    if after.is_some() && before.is_some() {
        return Err(());
    }
    let (start, end) = if let Some(id) = before {
        let end = models.iter().position(|v| v == id).ok_or(())?;
        (end.saturating_sub(limit), end)
    } else {
        let start = after
            .map(|id| models.iter().position(|v| v == id).map(|n| n + 1).ok_or(()))
            .transpose()?
            .unwrap_or(0);
        (start, (start + limit).min(models.len()))
    };
    let page = &models[start..end];
    Ok(serde_json::json!({
        "data":page.iter().map(|id| serde_json::json!({"id":id,"type":"model","display_name":id,
            "created_at":"1970-01-01T00:00:00Z"})).collect::<Vec<_>>(),
        "first_id":page.first(), "last_id":page.last(), "has_more":if before.is_some(){start>0}else{end<models.len()}
    }))
}
/// Codex's reasoning efforts, weakest first.
pub(super) const CODEX_EFFORTS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
/// Sort key for an effort: by strength, unknown ones after the known.
pub(super) fn effort_rank(effort: &str) -> usize {
    CODEX_EFFORTS
        .iter()
        .position(|known| *known == effort)
        .unwrap_or(CODEX_EFFORTS.len())
}
type CodexCache = Mutex<HashMap<String, (Instant, Arc<Vec<serde_json::Value>>)>>;
static CODEX_UPSTREAM: std::sync::LazyLock<CodexCache> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_CODEX_UPSTREAM: usize = 8;

pub(super) fn prune_codex_upstream() {
    CODEX_UPSTREAM
        .lock()
        .retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
}

fn normalized_codex_query(raw: &str) -> Option<String> {
    let mut version: Option<String> = None;
    for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        if key == "client_version" {
            if value.is_empty()
                || value.len() > 64
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
            {
                return None;
            }
            if version.as_deref().is_some_and(|prev| prev != value) {
                return None;
            }
            version = Some(value.into_owned());
        }
    }
    version.map(|ver| format!("client_version={ver}"))
}

/// Codex's own instructions for a model its catalog does not list
/// (openai/codex rust-v0.169.0, models-manager/prompt.md, Apache-2.0).
const CODEX_PROMPT: &str = include_str!("codex_prompt.md");
const CODEX_VERSION: &str = "0.169.0";
/// What Codex is told of a model no catalog describes.
const OFFERED: &str = "Offered through the Vela gateway";
/// The current provider answered nothing usable; another try may.
struct Unavailable;

/// Codex's model menu lists every model the queued providers offer: the
/// current provider's own entry when it has one, a copy of one of its entries
/// under the missing id otherwise, and Codex's unknown-model defaults when the
/// provider has no Codex catalog. `None` leaves the request to be forwarded.
pub(super) async fn codex_catalog(
    gateway: &super::Gateway,
    providers: &[String],
    uri: &hyper::Uri,
    headers: &hyper::HeaderMap,
) -> Option<hyper::Response<replay::WireBody>> {
    if gateway.client_id() != super::ClientId::Codex
        || !matches!(uri.path(), "/models" | "/v1/models")
    {
        return None;
    }
    let query = normalized_codex_query(uri.query().unwrap_or(""))?;
    let models = gateway.model_union(None);
    if models.is_empty() {
        return None;
    }
    let live = gateway.routing_ids(None);
    let template_id = providers
        .iter()
        .find(|id| live.contains(id))
        .or_else(|| live.first());
    let upstream = codex_template(gateway, template_id, &query, headers)
        .await
        .ok()?;
    let body = codex_body(gateway, &models, &upstream);
    let etag = storage::digest(&body);
    Some(
        hyper::Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ETAG, format!("\"{etag}\""))
            .header("x-models-etag", etag)
            .body(replay::full(body))
            .expect("model catalog response"),
    )
}

/// The catalog file Codex loads at startup. With the provider out of reach,
/// the entries Vela wrote last stand in for its catalog. `None` when the
/// queue offers no model.
pub(super) async fn codex_file(
    gateway: &super::Gateway,
    previous: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let models = gateway.model_union(None);
    if models.is_empty() {
        return None;
    }
    // Ask as Codex would: providers answer a catalog request by client.
    let agent = gateway
        .request_state()
        .effective_user_agent()
        .map(ToOwned::to_owned);
    let agent = agent.and_then(|raw| header::HeaderValue::from_bytes(&raw).ok());
    let version = agent
        .as_ref()
        .and_then(|agent| agent.to_str().ok()?.split_once('/'))
        .map(|(_, rest)| {
            rest.split(|c: char| !c.is_ascii_digit() && c != '.')
                .next()
                .unwrap_or_default()
        })
        .filter(|v| v.split('.').count() == 3 && v.split('.').all(|part| !part.is_empty()))
        .unwrap_or(CODEX_VERSION);
    let mut headers = hyper::HeaderMap::new();
    if let Some(agent) = &agent {
        headers.insert(header::USER_AGENT, agent.clone());
    }
    let providers = gateway.routing_ids(None);
    let query = format!("client_version={version}");
    let upstream = match codex_template(gateway, providers.first(), &query, &headers).await {
        Ok(entries) => entries,
        Err(Unavailable) => Arc::new(previous.and_then(codex_models).unwrap_or_default()),
    };
    Some(codex_body(gateway, &models, &upstream))
}

fn codex_body(
    gateway: &super::Gateway,
    models: &[String],
    upstream: &[serde_json::Value],
) -> Vec<u8> {
    let usage = gateway.0.usage.lock().clone();
    let prices = usage.as_ref().and_then(|u| u.prices().ok());
    let (choices, _) = gateway.0.model_list.snapshot();
    let value = codex_merge(
        models,
        upstream,
        |id| {
            let found = prices
                .as_ref()
                .and_then(|p| p.models_dev.metadata_from(id, choices.source(id)));
            choices.describe(id, found)
        },
        |id| choices.custom.get(id).cloned(),
    );
    serde_json::to_vec(&value).expect("model catalog JSON")
}

/// The current provider's Codex catalog, empty when it has none.
async fn codex_template(
    gateway: &super::Gateway,
    provider: Option<&String>,
    query: &str,
    headers: &hyper::HeaderMap,
) -> std::result::Result<Arc<Vec<serde_json::Value>>, Unavailable> {
    let Some((input, _)) = provider.and_then(|id| gateway.query_snapshot(id, false).ok()) else {
        return Ok(Arc::default());
    };
    let key = format!("{}:{}:{query}", input.id, input.version);
    let cached = CODEX_UPSTREAM
        .lock()
        .get(&key)
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(300))
        .map(|(_, entries)| entries.clone());
    if let Some(entries) = cached {
        return Ok(entries);
    }
    // Codex gives a catalog request five seconds; answer inside them.
    if !gateway.routing_ids(None).iter().any(|id| id == &input.id) {
        return Ok(Arc::default());
    }
    let entries = tokio::time::timeout(
        Duration::from_secs(3),
        codex_upstream(&input, query, headers),
    )
    .await
    .map_err(|_| Unavailable)??;
    let entries = Arc::new(entries);
    let mut cache = CODEX_UPSTREAM.lock();
    cache.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
    if cache.len() >= MAX_CODEX_UPSTREAM && !cache.contains_key(&key) {
        if let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, (Instant::now(), entries.clone()));
    Ok(entries)
}

async fn codex_upstream(
    input: &Query,
    query: &str,
    headers: &hyper::HeaderMap,
) -> std::result::Result<Vec<serde_json::Value>, Unavailable> {
    let path = format!("/v1/models?{query}");
    let target = path
        .parse()
        .ok()
        .and_then(|path| super::forward::target(&input.base, &path).ok())
        .ok_or(Unavailable)?;
    let mut builder = Request::builder()
        .method("GET")
        .uri(target)
        .header(header::AUTHORIZATION, format!("Bearer {}", input.token))
        .header(header::ACCEPT, "application/json")
        .header(header::ACCEPT_ENCODING, "identity");
    for name in ["user-agent", "originator", "version"] {
        if let Some(value) = headers.get(name) {
            builder = builder.header(name, value);
        }
    }
    let request = builder.body(replay::empty()).map_err(|_| Unavailable)?;
    let mut response = input
        .client
        .request(request)
        .await
        .map_err(|_| Unavailable)?;
    let status = response.status();
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(Unavailable);
    }
    if !status.is_success() {
        return Ok(vec![]);
    }
    let mut bytes = Vec::new();
    while let Some(frame) = response.body_mut().frame().await {
        if let Some(data) = frame.map_err(|_| Unavailable)?.data_ref() {
            if bytes.len() + data.len() > 16_000_000 {
                return Ok(vec![]);
            }
            bytes.extend_from_slice(data);
        }
    }
    Ok(codex_models(&bytes).unwrap_or_default())
}

/// The entries of a Codex-format catalog; `None` for any other model list.
pub(super) fn codex_models(bytes: &[u8]) -> Option<Vec<serde_json::Value>> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let entries: Vec<_> = std::mem::take(value.get_mut("models")?.as_array_mut()?)
        .into_iter()
        .filter(|m| m["slug"].as_str().is_some_and(|slug| !slug.is_empty()))
        .collect();
    (!entries.is_empty()).then_some(entries)
}

fn codex_merge(
    models: &[String],
    upstream: &[serde_json::Value],
    metadata: impl Fn(&str) -> Option<crate::models_dev::Metadata>,
    custom: impl Fn(&str) -> Option<super::model_list::Custom>,
) -> serde_json::Value {
    let template = upstream.first();
    let known = |meta: Option<&crate::models_dev::Metadata>| -> Vec<&'static str> {
        CODEX_EFFORTS
            .into_iter()
            .filter(|effort| {
                *effort != "none"
                    && meta
                        .and_then(|m| m.reasoning_efforts.as_ref())
                        .is_some_and(|efforts| efforts.contains_key(*effort))
            })
            .collect()
    };
    let levels = |meta: Option<&crate::models_dev::Metadata>| -> Vec<&'static str> {
        let known = known(meta);
        if known.is_empty() {
            vec!["low", "medium", "high"]
        } else {
            known
        }
    };
    let set_levels = |entry: &mut serde_json::Value, efforts: &[&str]| {
        let described = |effort: &str| {
            template
                .and_then(|template| template["supported_reasoning_levels"].as_array())
                .into_iter()
                .flatten()
                .find(|level| level["effort"] == effort)
                .and_then(|level| level["description"].as_str())
                .map_or_else(|| format!("{effort} reasoning effort"), str::to_owned)
        };
        let kept = entry["default_reasoning_level"]
            .as_str()
            .is_some_and(|level| efforts.contains(&level));
        if !kept {
            entry["default_reasoning_level"] = if efforts.contains(&"medium") {
                "medium"
            } else {
                efforts[0]
            }
            .into();
        }
        entry["supported_reasoning_levels"] = efforts
            .iter()
            .map(|effort| serde_json::json!({"effort": effort, "description": described(effort)}))
            .collect();
    };
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for id in models.iter().filter(|id| seen.insert(id.as_str())) {
        let meta = metadata(id);
        let name = meta.as_ref().and_then(|m| m.name.clone());
        let entry = if let Some(own) = upstream.iter().find(|m| m["slug"] == id.as_str()) {
            let mut entry = own.clone();
            let usable = entry["supported_reasoning_levels"]
                .as_array()
                .is_some_and(|levels| levels.iter().any(|level| level["effort"] != "none"));
            if !usable {
                entry["default_reasoning_level"] = serde_json::Value::Null;
                set_levels(&mut entry, &levels(meta.as_ref()));
            } else {
                // The provider's own levels, plus those the list shows beyond them.
                let own: Vec<String> = entry["supported_reasoning_levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| level["effort"].as_str().map(str::to_owned))
                    .collect();
                let extra: Vec<&str> = known(meta.as_ref())
                    .into_iter()
                    .filter(|effort| !own.iter().any(|o| o == effort))
                    .collect();
                if !extra.is_empty() {
                    let mut all: Vec<&str> = own.iter().map(String::as_str).collect();
                    all.extend(extra);
                    all.sort_by_key(|effort| effort_rank(effort));
                    let described = entry["supported_reasoning_levels"].take();
                    set_levels(&mut entry, &all);
                    for level in entry["supported_reasoning_levels"]
                        .as_array_mut()
                        .into_iter()
                        .flatten()
                    {
                        if let Some(old) = described
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|old| old["effort"] == level["effort"])
                        {
                            *level = old.clone();
                        }
                    }
                }
            }
            if entry["display_name"] == id.as_str() {
                if let Some(name) = name {
                    entry["display_name"] = name.into();
                }
            }
            entry
        } else if let Some(template) = template {
            let mut entry = template.clone();
            entry["slug"] = id.as_str().into();
            entry["display_name"] = name.unwrap_or_else(|| id.clone()).into();
            entry["description"] = OFFERED.into();
            entry["visibility"] = "list".into();
            if let Some(context) = meta.as_ref().and_then(|m| m.context) {
                entry["context_window"] = context.into();
                entry["max_context_window"] = context.into();
            }
            if meta.as_ref().is_some_and(|m| m.reasoning_efforts.is_some()) {
                entry["default_reasoning_level"] = serde_json::Value::Null;
                set_levels(&mut entry, &levels(meta.as_ref()));
            }
            entry
        } else {
            // What Codex assumes of a model it does not know, made listable.
            let context = meta.as_ref().and_then(|m| m.context).unwrap_or(272_000);
            let reasons = meta.as_ref().and_then(|m| m.reasoning) != Some(false);
            let mut entry = serde_json::json!({
                "slug": id,
                "display_name": name.unwrap_or_else(|| id.clone()),
                "description": OFFERED,
                "supported_reasoning_levels": [],
                "shell_type": "shell_command",
                "visibility": "list",
                "supported_in_api": true,
                "priority": entries.len() + 1,
                "availability_nux": null,
                "upgrade": null,
                "base_instructions": CODEX_PROMPT,
                "include_apps_usage_instructions": false,
                "supports_reasoning_summaries": reasons,
                "support_verbosity": false,
                "default_verbosity": null,
                "apply_patch_tool_type": null,
                "truncation_policy": {"mode": "bytes", "limit": 10_000},
                "supports_parallel_tool_calls": false,
                "context_window": context,
                "max_context_window": context,
                "effective_context_window_percent": 95,
                "experimental_supported_tools": [],
                "input_modalities": ["text", "image"],
            });
            if reasons {
                set_levels(&mut entry, &levels(meta.as_ref()));
            }
            entry
        };
        let mut entry = entry;
        if let Some(custom) = custom(id) {
            if let Some(context) = custom.context {
                entry["context_window"] = context.into();
                entry["max_context_window"] = context.into();
            }
            if let Some(efforts) = &custom.efforts {
                let mut efforts: Vec<&str> = efforts.iter().map(String::as_str).collect();
                efforts.sort_by_key(|effort| effort_rank(effort));
                set_levels(&mut entry, &efforts);
            }
        }
        // Codex shows the levels in the order given: weakest first, whatever the source's.
        if let Some(levels) = entry
            .get_mut("supported_reasoning_levels")
            .and_then(serde_json::Value::as_array_mut)
        {
            levels.sort_by_key(|level| effort_rank(level["effort"].as_str().unwrap_or_default()));
        }
        entries.push(entry);
    }
    let mut catalog = serde_json::json!({ "models": entries });
    english::models(&mut catalog);
    catalog
}
/// The models a provider lists that generate, and what its list declared each
/// model it named serves, where the list is Gemini's own.
type Listed = (Vec<String>, BTreeMap<String, Vec<String>>);
async fn fetch(
    input: &Query,
    connection: Option<&super::grok_config::Connection>,
) -> std::result::Result<Listed, Failure> {
    let fail = Failure::new;
    let claude = input.client_id == super::ClientId::Claude
        || connection.is_some_and(|c| c.protocol == super::grok_config::Protocol::Messages);
    let protocol = connection.map_or_else(|| input.client_id.default_protocol(), |c| c.protocol);
    // Gemini lists models under their own name, a page at a time.
    let gemini = protocol == super::grok_config::Protocol::GeminiNative;
    if (gemini && super::gemini::vertex(&input.base))
        || super::vertex::anthropic_provider(input.client_id, protocol, &input.base)
    {
        return Err(Failure {
            unlisted: true,
            ..fail("Vertex AI 没有模型列表接口，请在白名单填写模型 ID")
        });
    }
    // DeepSeek's own API lists its models at one address, whichever of its
    // protocols the provider is reached in: under Anthropic's it has none.
    let deepseek = (!gemini)
        .then(|| super::deepseek::beside_protocols(&input.base, "/v1/models"))
        .flatten();
    let target = if let Some(listed) = &deepseek {
        listed.as_str().parse().map_err(Into::into)
    } else if gemini {
        super::gemini::target(
            &input.base,
            &"/v1beta/models?pageSize=1000"
                .parse()
                .expect("static model path"),
        )
    } else {
        super::forward::target(
            &input.base,
            &"/v1/models".parse().expect("static model path"),
        )
    }
    .map_err(|_| fail("模型接口地址无效"))?;
    let target = if let Some(connection) = connection {
        connection
            .query_uri(target)
            .map_err(|_| fail("模型接口地址无效"))?
    } else {
        target
    };
    let mut url = url::Url::parse(&target.to_string()).map_err(|_| fail("模型接口地址无效"))?;
    let mut models = Vec::new();
    let mut methods = BTreeMap::new();
    let mut total = 0usize;
    let mut cursors = std::collections::HashSet::new();
    // Whether the list is asked for in Gemini's own form. A relay may speak
    // Gemini's protocol for its models and list them in OpenAI's form alone.
    let mut native = gemini;
    loop {
        let mut builder = Request::builder()
            .method("GET")
            .uri(url.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", input.token))
            .header(header::ACCEPT, "application/json")
            .header(header::ACCEPT_ENCODING, "identity");
        if claude {
            builder = builder.header("anthropic-version", "2023-06-01");
        }
        let mut request = builder
            .body(replay::empty())
            .map_err(|_| fail("供应商地址或 Key 格式无效"))?;
        if let Some(connection) = connection {
            connection
                .authenticate(request.headers_mut(), &input.token)
                .map_err(|_| fail("供应商请求头无效"))?;
        }
        if (gemini && !native) || deepseek.is_some() {
            // OpenAI's list is asked for as OpenAI's are: the relay that
            // keeps one reads the key from nowhere else, and neither does
            // DeepSeek's, whose provider may send it as Anthropic's are.
            let headers = request.headers_mut();
            headers.remove("x-goog-api-key");
            if !headers.contains_key(header::AUTHORIZATION) {
                headers.insert(
                    header::AUTHORIZATION,
                    format!("Bearer {}", input.token)
                        .parse()
                        .map_err(|_| fail("供应商地址或 Key 格式无效"))?,
                );
            }
        }
        let mut response = input.client.request(request).await.map_err(|e| {
            fail(
                &connector::classify(&e)
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "模型列表连接失败".into()),
            )
        })?;
        let status = response.status().as_u16();
        if status == 429 {
            let seconds = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|h| h.to_str().ok())
                .and_then(circuit::retry_after)
                .map(|d| d.as_secs().max(1))
                .unwrap_or(60);
            return Err(Failure {
                retry_at: Some(now() + seconds),
                ..fail("模型列表查询被限流")
            });
        }
        if (300..400).contains(&status) {
            return Err(fail("模型接口要求跳转，已停止发送凭据"));
        }
        if matches!(status, 401 | 403) {
            return Err(fail(&format!("模型列表认证失败（HTTP {status}）")));
        }
        if status == 404 && native && cursors.is_empty() {
            // No list under Gemini's path: the one under `/v1/models`, beside
            // the same address, is asked for once.
            native = false;
            let listed = super::gemini::target(
                &input.base,
                &"/v1/models".parse().expect("static model path"),
            )
            .map_err(|_| fail("模型接口地址无效"))?;
            let listed = match connection {
                Some(connection) => connection
                    .query_uri(listed)
                    .map_err(|_| fail("模型接口地址无效"))?,
                None => listed,
            };
            url = url::Url::parse(&listed.to_string()).map_err(|_| fail("模型接口地址无效"))?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(Failure {
                unlisted: matches!(status, 404 | 405 | 501),
                ..fail(&format!("模型列表不可用（HTTP {status}）"))
            });
        }
        let mut bytes = Vec::new();
        while let Some(frame) = response.body_mut().frame().await {
            let frame = frame.map_err(|_| fail("模型列表响应中断"))?;
            if let Some(data) = frame.data_ref() {
                if total + data.len() > 2_000_000 {
                    return Err(fail("模型列表超过 2 MB"));
                }
                total += data.len();
                bytes.extend_from_slice(data);
            }
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| fail("模型接口没有返回有效 JSON"))?;
        let data = value
            .get(if native { "models" } else { "data" })
            .and_then(|v| v.as_array())
            .ok_or_else(|| fail("无法识别模型列表，可手动添加模型 ID"))?;
        if native {
            methods.extend(data.iter().filter_map(declared));
        }
        let page: Vec<String> = data
            .iter()
            .filter_map(|v| {
                if !native {
                    return v
                        .get("id")
                        .and_then(|v| v.as_str())
                        // A model is named in the address of every request
                        // made of it in Gemini's protocol, and the list is
                        // of every model the relay has.
                        .filter(|id| {
                            !gemini || (super::gemini::valid_model(id) && super::gemini::named(id))
                        });
                }
                // Embedding and image models answer no chat request.
                v["supportedGenerationMethods"]
                    .as_array()
                    .is_none_or(|methods| methods.iter().any(|m| m == "generateContent"))
                    .then(|| v["name"].as_str())
                    .flatten()
                    .map(|name| name.strip_prefix("models/").unwrap_or(name))
                    .filter(|id| super::gemini::valid_model(id))
            })
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 256
                    && !id.chars().any(char::is_control)
                    && !id.contains(&input.token)
            })
            .map(str::to_owned)
            .collect();
        models.extend(page);
        if models.len() > 4096 || methods.len() > 4096 {
            return Err(fail("单供应商模型列表超过 4,096 个"));
        }
        let (more, last, after) = if native {
            (
                value["nextPageToken"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
                "nextPageToken",
                "pageToken",
            )
        } else {
            (
                claude && value.get("has_more").and_then(|v| v.as_bool()) == Some(true),
                "last_id",
                "after_id",
            )
        };
        if !more {
            break;
        }
        let cursor = value
            .get(last)
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or_else(|| fail("模型分页标记无效"))?;
        if !cursors.insert(cursor.to_owned()) || cursors.len() > 100 {
            return Err(fail("模型分页重复或超出上限"));
        }
        next_page(&mut url, after, cursor);
    }
    models.sort();
    models.dedup();
    methods.retain(|id, _| !id.contains(&input.token));
    Ok((models, methods))
}
/// A model of a Gemini list, and the methods it declared it serves.
fn declared(model: &serde_json::Value) -> Option<(String, Vec<String>)> {
    let name = model["name"].as_str()?;
    let id = name.strip_prefix("models/").unwrap_or(name);
    let methods: Vec<String> = model["supportedGenerationMethods"]
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .filter(|m| !m.is_empty() && m.len() <= 64 && m.bytes().all(|c| c.is_ascii_alphanumeric()))
        .take(32)
        .map(str::to_owned)
        .collect();
    (super::gemini::valid_model(id) && id.len() <= 256).then(|| (id.to_owned(), methods))
}
/// Whether a model that declared `methods` embeds contents.
pub(super) fn embeds(methods: &[String]) -> bool {
    methods
        .iter()
        .any(|m| matches!(m.as_str(), "embedContent" | "batchEmbedContents"))
}
/// What the lists of the providers in the queue declared each model serves.
fn declared_methods(gateway: &super::Gateway) -> BTreeMap<String, Vec<String>> {
    let providers: Vec<_> = gateway
        .request_state()
        .store
        .queue()
        .into_iter()
        .map(|p| (p.id.clone(), p.version.clone()))
        .collect();
    let mut methods: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, version) in providers {
        let cached = gateway.0.catalog.cached(&id, &version);
        if cached.stale {
            continue;
        }
        for (model, declared) in cached.methods {
            let known = methods.entry(model).or_default();
            for method in declared {
                if !known.contains(&method) {
                    known.push(method);
                }
            }
        }
    }
    methods
}
/// Points `url` at the page after `cursor`, in place of any `after` it had.
pub(crate) fn next_page(url: &mut url::Url, after: &str, cursor: &str) {
    let pairs: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key != after)
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(pairs)
        .append_pair(after, cursor);
}

#[cfg(test)]
mod tests {
    use super::super::{model::Store, ClientId, Gateway};
    use super::*;
    const LIMIT: usize = 2 * 1024 * 1024;
    #[test]
    fn deleting_provider_evicts_all_versions_and_late_stale_query_cannot_keep_an_entry() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path().join("models.json"));
        let entry = Arc::new(AsyncMutex::new(Entry::default()));
        let stale = Arc::downgrade(&entry);
        service
            .entries
            .lock()
            .insert("fixture:v1".into(), entry.clone());
        service
            .entries
            .lock()
            .insert("fixture:v2".into(), entry.clone());
        service.entries.lock().insert(
            "fixture-other:v1".into(),
            Arc::new(AsyncMutex::new(Entry::default())),
        );
        service.remove(&["fixture".into()]).unwrap();
        assert_eq!(service.entries.lock().len(), 1);
        // A query captured before deletion may acquire its memory entry afterwards.
        service
            .entries
            .lock()
            .insert("fixture:v1".into(), entry.clone());
        service.discard_version("fixture", "v1");
        drop(entry);
        assert!(stale.upgrade().is_none());
        assert_eq!(service.entries.lock().len(), 1);
    }
    #[tokio::test]
    async fn commit_clears_inflight_marker_when_failed_refresh_preserves_previous_version() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path().join("models.json"));
        let mut initial = service.cached("fixture", "v1");
        initial.stale = false;
        initial.models = vec!["fixture-model".into()];
        initial.checked_at = Some(1);
        service.commit(&initial).unwrap();

        let v2_entry = Arc::new(AsyncMutex::new(Entry {
            in_flight: Some(initial.clone()),
            completed: None,
        }));
        service
            .entries
            .lock()
            .insert("fixture:v2".into(), v2_entry.clone());

        let mut failed_refresh = service.cached("fixture", "v2");
        assert_eq!(failed_refresh.version, "v1");
        failed_refresh.error = Some(UNAVAILABLE.into());
        service.commit(&failed_refresh).unwrap();
        assert!(v2_entry.lock().await.in_flight.is_none());
    }
    #[test]
    fn corrupt_and_oversized_cache_is_preserved_until_success_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("provider-models.json");
        for bad in [b"broken".to_vec(), vec![b'x'; LIMIT + 1]] {
            std::fs::write(&path, &bad).unwrap();
            let service = Service::new(path.clone());
            let mut view = service.cached("provider", "v1");
            assert!(view.stale);
            assert_eq!(view.error.as_deref(), Some(UNAVAILABLE));
            service.commit(&view).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bad);
            view.error = None;
            view.stale = false;
            view.models = vec!["Model-A".into(), "model-a".into()];
            view.checked_at = Some(1);
            service.commit(&view).unwrap();
            let reopened = Service::new(path.clone());
            assert_eq!(reopened.cached("provider", "v1").models, view.models);
            assert!(reopened.cached("provider", "v2").stale);
            reopened.remove(&["provider".into()]).unwrap();
            assert!(Service::new(path.clone())
                .cached("provider", "v1")
                .models
                .is_empty());
        }
    }
    // agy 认得的模型后面跟着它的各档位条目：名称用 agy 自己的写法，其余字段与模型本身相同；
    // 列表里已有的档位不重复，表外的模型不补。
    #[test]
    fn a_model_agy_has_effort_tiers_for_is_followed_by_them() {
        let model = serde_json::json!({
            "name": "models/gemini-4-carbon", "displayName": "Fixture Name",
            "supportedGenerationMethods": ["generateContent", "countTokens"],
            "inputTokenLimit": 1000, "outputTokenLimit": 100,
        });
        let named = |id: &str, listed: &[String]| -> Vec<(String, String)> {
            agy_effort_tiers(id, &model, listed)
                .iter()
                .map(|tier| {
                    // All but its names is the model's own.
                    for field in [
                        "supportedGenerationMethods",
                        "inputTokenLimit",
                        "outputTokenLimit",
                    ] {
                        assert_eq!(tier[field], model[field], "{field}");
                    }
                    let text = |field: &str| tier[field].as_str().unwrap().to_owned();
                    (text("name"), text("displayName"))
                })
                .collect()
        };
        let pair = |name: &str, shown: &str| (name.to_owned(), shown.to_owned());
        assert_eq!(
            named("gemini-4-carbon", &[]),
            [
                pair("models/gemini-4-carbon-low", "Gemini 4 Carbon (Low)"),
                pair("models/gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
                pair("models/gemini-4-carbon-high", "Gemini 4 Carbon (High)"),
            ]
        );
        assert_eq!(
            named("gemini-4-hydrogen", &[]).last(),
            Some(&pair(
                "models/gemini-4-hydrogen-xhigh",
                "Gemini 4 Hydrogen (XHigh)"
            ))
        );
        assert_eq!(named("gemini-3.8-flash", &[]).len(), 3);
        // One the list holds already is not listed a second time.
        assert_eq!(
            named("gemini-4-carbon", &["gemini-4-carbon-high".to_owned()]).len(),
            2
        );
        // No other model has any: agy calls such a name as it is listed.
        for id in [
            "fixture-model",
            "gemini-3.5-flash",
            "gemini-3.1-pro",
            "gemini-2.5-pro",
            "gemini-4-carbon-high",
            "Gemini-4-Carbon",
        ] {
            assert!(named(id, &[]).is_empty(), "{id}");
        }
        // Each tier's name can stand in the address of a request.
        for (id, _, tiers) in AGY_EFFORT_TIERS {
            for tier in tiers {
                let name = format!("{id}-{}", tier.to_ascii_lowercase());
                assert!(crate::gateway::gemini::valid_model(&name), "{name}");
            }
        }
    }
    #[test]
    fn codex_catalog_adds_listed_efforts_and_puts_manual_values_first() {
        let entries = vec![serde_json::json!({
            "slug":"fixture-a","display_name":"Fixture A","default_reasoning_level":"high",
            "context_window":1000,"max_context_window":1000,
            "supported_reasoning_levels":[
                {"effort":"low","description":"fixture low"},
                {"effort":"high","description":"fixture high"}],
        })];
        let meta = |id: &str| {
            Some(crate::models_dev::Metadata {
                model: id.into(),
                context: Some(5000),
                reasoning_efforts: Some(
                    ["high", "max", "odd"]
                        .into_iter()
                        .map(|k| (k.to_owned(), serde_json::Value::Null))
                        .collect(),
                ),
                ..Default::default()
            })
        };
        let models = vec!["fixture-a".to_owned()];
        let efforts = |m: &serde_json::Value| -> Vec<String> {
            m["supported_reasoning_levels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["effort"].as_str().unwrap().to_owned())
                .collect()
        };
        let value = codex_merge(&models, &entries, meta, |_| None);
        let entry = &value["models"][0];
        assert_eq!(efforts(entry), ["low", "high", "max"]);
        assert_eq!(
            entry["supported_reasoning_levels"][1]["description"],
            "fixture high"
        );
        assert_eq!(entry["default_reasoning_level"], "high");
        // The provider's own context stands until the user types one.
        assert_eq!(entry["context_window"], 1000);
        let value = codex_merge(&models, &entries, meta, |_| {
            Some(crate::gateway::model_list::Custom {
                context: Some(7000),
                efforts: Some(vec!["medium".into(), "ultra".into()]),
                ..Default::default()
            })
        });
        let entry = &value["models"][0];
        assert_eq!(efforts(entry), ["medium", "ultra"]);
        assert_eq!(entry["default_reasoning_level"], "medium");
        assert_eq!(
            (&entry["context_window"], &entry["max_context_window"]),
            (&7000.into(), &7000.into())
        );
        // Values saved in the list's alphabetical order still come out weakest first.
        let value = codex_merge(&models, &entries, meta, |_| {
            Some(crate::gateway::model_list::Custom {
                context: None,
                efforts: Some(vec![
                    "high".into(),
                    "low".into(),
                    "max".into(),
                    "xhigh".into(),
                ]),
                ..Default::default()
            })
        });
        let entry = &value["models"][0];
        assert_eq!(efforts(entry), ["low", "high", "xhigh", "max"]);
        assert_eq!(entry["default_reasoning_level"], "high");
        let value = codex_merge(
            &models,
            &entries,
            |_| None,
            |_| {
                Some(crate::gateway::model_list::Custom {
                    context: None,
                    efforts: Some(vec![
                        "xhigh".into(),
                        "max".into(),
                        "odd".into(),
                        "minimal".into(),
                    ]),
                    ..Default::default()
                })
            },
        );
        let entry = &value["models"][0];
        assert_eq!(efforts(entry), ["minimal", "xhigh", "max", "odd"]);
        assert_eq!(entry["default_reasoning_level"], "minimal");
        // So does a provider's own entry, and a copy of it for another model.
        let shuffled = vec![serde_json::json!({
            "slug":"fixture-a","display_name":"Fixture A","default_reasoning_level":"medium",
            "supported_reasoning_levels":[
                {"effort":"high","description":"fixture high"},
                {"effort":"low","description":"fixture low"},
                {"effort":"medium","description":"fixture medium"}],
        })];
        let models = vec!["fixture-a".to_owned(), "fixture-b".to_owned()];
        let value = codex_merge(&models, &shuffled, |_| None, |_| None);
        for entry in value["models"].as_array().unwrap() {
            assert_eq!(efforts(entry), ["low", "medium", "high"]);
            assert_eq!(entry["default_reasoning_level"], "medium");
            assert_eq!(
                entry["supported_reasoning_levels"][0]["description"],
                "fixture low"
            );
        }
    }
    #[test]
    fn codex_catalog_lists_the_union_with_upstream_entries_and_filled_gaps() {
        let upstream = serde_json::json!({"models":[
            {"slug":"fixture-a","display_name":"Fixture A","description":"fixture","priority":5,
             "default_reasoning_level":"medium","context_window":1000,"max_context_window":1000,
             "base_instructions":"fixture instructions","visibility":"hide",
             "supported_reasoning_levels":[{"effort":"low","description":"fixture low"},{"effort":"medium","description":"fixture medium"}]},
            {"slug":"fixture-b","display_name":"fixture-b","supported_reasoning_levels":[{"effort":"none","description":"off"}]},
            {"slug":"fixture-unlisted","display_name":"Unlisted","supported_reasoning_levels":[]},
            {"slug":""},
        ]});
        let entries = codex_models(&serde_json::to_vec(&upstream).unwrap()).unwrap();
        assert_eq!(entries.len(), 3);
        let meta = |id: &str| {
            (id != "fixture-a").then(|| crate::models_dev::Metadata {
                sources: vec![],
                model: id.into(),
                matched_by: "exact".into(),
                name: Some(format!("Named {id}")),
                reasoning: Some(true),
                context: (id == "fixture-new").then_some(2000),
                output: None,
                reasoning_efforts: (id == "fixture-new").then(|| {
                    ["high", "odd", "xhigh"]
                        .into_iter()
                        .map(|k| (k.to_owned(), serde_json::Value::Null))
                        .collect()
                }),
                input: None,
            })
        };
        let models: Vec<String> = [
            "fixture-new",
            "fixture-a",
            "fixture-b",
            "fixture-plain",
            "fixture-a",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let value = codex_merge(&models, &entries, meta, |_| None);
        let list = value["models"].as_array().unwrap();
        let slugs: Vec<_> = list.iter().map(|m| m["slug"].as_str().unwrap()).collect();
        // The union decides membership and order; upstream extras are left out.
        assert_eq!(
            slugs,
            ["fixture-new", "fixture-a", "fixture-b", "fixture-plain"]
        );
        let efforts = |m: &serde_json::Value| -> Vec<String> {
            m["supported_reasoning_levels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["effort"].as_str().unwrap().to_owned())
                .collect()
        };
        // An upstream entry is kept as it is.
        assert_eq!(list[1], entries[0]);
        // A missing id copies an upstream entry and takes its own facts.
        let new = &list[0];
        assert_eq!(new["display_name"], "Named fixture-new");
        assert_eq!(new["base_instructions"], "fixture instructions");
        assert_eq!(
            (&new["context_window"], &new["max_context_window"]),
            (&2000.into(), &2000.into())
        );
        assert_eq!(new["visibility"], "list");
        // Efforts Codex cannot parse are never listed.
        assert_eq!(efforts(new), ["high", "xhigh"]);
        assert_eq!(new["default_reasoning_level"], "high");
        // Unusable upstream levels and a raw display name are repaired.
        assert_eq!(efforts(&list[2]), ["low", "medium", "high"]);
        assert_eq!(list[2]["default_reasoning_level"], "medium");
        assert_eq!(
            list[2]["supported_reasoning_levels"][0]["description"],
            "fixture low"
        );
        assert_eq!(list[2]["display_name"], "Named fixture-b");
        // Without known efforts the copied entry keeps the template's levels.
        assert_eq!(efforts(&list[3]), ["low", "medium"]);
        assert_eq!(list[3]["context_window"], 1000);
        // Other list formats and empty catalogs are no Codex catalog.
        for other in [
            serde_json::json!({"object":"list","data":[{"id":"fixture-a"}]}),
            serde_json::json!({"models":[]}),
            serde_json::json!({"models":[{"id":"fixture-a"}]}),
            serde_json::json!({"error":{"message":"fixture"}}),
        ] {
            assert!(codex_models(&serde_json::to_vec(&other).unwrap()).is_none());
        }
        assert!(codex_models(b"<html>").is_none());
        // Without one, every model gets Codex's unknown-model defaults.
        let value = codex_merge(&models, &[], meta, |_| None);
        let list = value["models"].as_array().unwrap();
        assert_eq!(list.len(), 4);
        for (index, entry) in list.iter().enumerate() {
            for key in [
                "slug",
                "display_name",
                "description",
                "supported_reasoning_levels",
                "shell_type",
                "visibility",
                "supported_in_api",
                "priority",
                "availability_nux",
                "upgrade",
                "support_verbosity",
                "default_verbosity",
                "apply_patch_tool_type",
                "truncation_policy",
                "experimental_supported_tools",
            ] {
                assert!(entry.get(key).is_some(), "{key}");
            }
            assert_eq!(entry["priority"], index + 1);
            assert_eq!(entry["visibility"], "list");
            assert!(entry["base_instructions"]
                .as_str()
                .unwrap()
                .starts_with("You are a coding agent running in the Codex CLI"));
        }
        assert_eq!(list[0]["display_name"], "Named fixture-new");
        assert_eq!(list[0]["context_window"], 2000);
        assert_eq!(efforts(&list[0]), ["high", "xhigh"]);
        assert_eq!(list[1]["display_name"], "fixture-a");
        assert_eq!(list[1]["context_window"], 272_000);
        assert_eq!(efforts(&list[1]), ["low", "medium", "high"]);
        assert_eq!(list[1]["default_reasoning_level"], "medium");
    }
    /// The agent is told no name or description in another script: a model's
    /// is its id. The provider's own catalog is left as it is.
    #[test]
    fn codex_catalog_names_a_model_by_its_id_where_its_provider_does_in_chinese() {
        let upstream = [serde_json::json!({
            "slug": "fixture-a", "display_name": "通用模型", "description": "日常编码",
            "base_instructions": "fixture",
            "supported_reasoning_levels": [
                {"effort": "low", "description": "快速"},
                {"effort": "high", "description": "fixture high"}]
        })];
        let models = ["fixture-a".to_owned(), "fixture-new".to_owned()];
        let meta = |id: &str| {
            (id == "fixture-new").then(|| crate::models_dev::Metadata {
                model: id.into(),
                name: Some("新模型".into()),
                ..Default::default()
            })
        };
        for upstream in [&upstream[..], &[]] {
            let value = codex_merge(&models, upstream, meta, |_| None);
            for entry in value["models"].as_array().unwrap() {
                assert_eq!(entry["display_name"], entry["slug"]);
                let described = entry["description"].as_str().unwrap();
                assert!(described == OFFERED || entry["slug"] == described);
                for level in entry["supported_reasoning_levels"].as_array().unwrap() {
                    let described = level["description"].as_str().unwrap();
                    assert!(described.is_ascii() && !described.is_empty());
                }
            }
        }
    }
    #[tokio::test]
    async fn union_is_ordered_exact_and_client_isolated_with_paginated_anthropic_lists() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("claude");
        storage::private_dir(&data).unwrap();
        let mut store = Store::default();
        for (n, models) in [vec!["Model-A", "shared"], vec!["shared", "model-a"]]
            .into_iter()
            .enumerate()
        {
            store
                .edit(
                    crate::gateway::test_support::form(serde_json::json!({
                        "baseUrl": format!("https://p{n}.example.invalid"),
                        "token": format!("fixture-{n}"),
                    })),
                    false,
                )
                .unwrap();
            let p = store.providers.last_mut().unwrap();
            p.queued = true;
            p.allowed_models = Some(models.into_iter().map(str::to_owned).collect());
        }
        store
            .persist(&data.join("gateway.json"), "missing")
            .unwrap();
        let gateway = Gateway::new_client(data, ClientId::Claude, None).unwrap();
        assert_eq!(gateway.model_union(None), ["Model-A", "shared", "model-a"]);
        let response = local_list(
            &gateway,
            &"/v1/models?limit=1&after_id=Model-A".parse().unwrap(),
            &hyper::HeaderMap::new(),
        )
        .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["data"][0]["id"], "shared");
        assert_eq!(body["has_more"], true);
        assert_eq!(body["data"][0]["created_at"], "1970-01-01T00:00:00Z");
        for uri in ["/v1/models?client_version=1", "/v1/models/specific"] {
            assert!(
                local_list(&gateway, &uri.parse().unwrap(), &hyper::HeaderMap::new()).is_none()
            );
        }
        let codex = Gateway::new(dir.path().join("codex")).unwrap();
        assert!(codex.model_union(None).is_empty());
        // Without queued models the catalog request is forwarded unchanged.
        for uri in ["/v1/models?client_version=1", "/v1/models"] {
            assert!(codex_catalog(
                &codex,
                &["fixture".into()],
                &uri.parse().unwrap(),
                &hyper::HeaderMap::new()
            )
            .await
            .is_none());
        }
        assert!(codex_catalog(
            &gateway,
            &["fixture".into()],
            &"/v1/models?client_version=1".parse().unwrap(),
            &hyper::HeaderMap::new()
        )
        .await
        .is_none());
        assert!(local_list(
            &codex,
            &"/v1/models".parse().unwrap(),
            &hyper::HeaderMap::new()
        )
        .is_none());
        assert_eq!(
            local_list(
                &gateway,
                &"/models?limit=0".parse().unwrap(),
                &hyper::HeaderMap::new()
            )
            .unwrap()
            .status(),
            400
        );
    }
}
