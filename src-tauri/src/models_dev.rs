//! Public, optional model metadata. No credentials; the scheduled refresh only
//! replaces an index that has gone stale.
use crate::{
    storage::{self, Result},
    usage::model::{decimal, failure, now},
};
use parking_lot::RwLock;
use rust_decimal::Decimal;
use serde::{
    de::{DeserializeSeed, Error as _, IgnoredAny, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const SOURCE: &str = "https://models.dev/api.json";
const DOWNLOAD_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CompactJson(Box<serde_json::value::RawValue>);

impl CompactJson {
    pub fn to_value(&self) -> Value {
        serde_json::from_str(self.0.get()).unwrap_or(Value::Null)
    }
    fn from_value(value: &Value) -> Option<Self> {
        serde_json::to_string(value)
            .ok()
            .and_then(|s| serde_json::value::RawValue::from_string(s).ok())
            .map(Self)
    }
}

impl PartialEq for CompactJson {
    fn eq(&self, other: &Self) -> bool {
        self.0.get() == other.0.get() || self.to_value() == other.to_value()
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Model {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_options: Vec<CompactJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Limit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CompactJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_cost: Option<CompactJson>,
    /// What the model takes in (`text`, `image`, …); an index from before
    /// this was kept has none until it is downloaded again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
}
/// The two sizes kept of what models.dev says about a model's limits. The
/// index holds one per model, so it is two numbers and not a tree.
#[derive(Clone, Copy, Serialize, PartialEq)]
pub struct Limit {
    pub context: Option<u64>,
    pub output: Option<u64>,
}
impl<'de> Deserialize<'de> for Limit {
    /// Reads an object; a size that is not a whole number is unknown.
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        let listed = Value::deserialize(from)?;
        if !listed.is_object() {
            return Err(D::Error::custom("a limit is an object"));
        }
        Ok(Self {
            context: listed["context"].as_u64(),
            output: listed["output"].as_u64(),
        })
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Provider {
    name: String,
    models: BTreeMap<String, Model>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Index {
    schema: u8,
    updated_at: i64,
    providers: BTreeMap<String, Provider>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub updated_at: Option<i64>,
    pub version: Option<String>,
    pub providers: usize,
    pub models: usize,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub sources: Vec<String>,
    pub model: String,
    pub matched_by: String,
    pub name: Option<String>,
    pub reasoning: Option<bool>,
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub reasoning_efforts: Option<BTreeMap<String, Value>>,
    /// What the model takes in, where models.dev says.
    #[serde(default)]
    pub input: Option<Vec<String>>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub source: String,
    pub provider: String,
    pub provider_name: String,
    pub model: String,
    pub name: Option<String>,
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub cost: Option<Value>,
}
#[derive(Serialize)]
pub struct Search {
    pub hits: Vec<SearchHit>,
    pub error: Option<String>,
}
#[derive(Clone, Default)]
struct State {
    loaded: bool,
    index: Option<Arc<Index>>,
    version: Option<String>,
    error: Option<String>,
    attempted: Option<Instant>,
}
#[derive(Clone)]
pub struct Catalog {
    path: PathBuf,
    state: Arc<RwLock<State>>,
    sync: Arc<tokio::sync::Mutex<()>>,
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}
fn validate(index: &Index) -> bool {
    index.schema == 1
        && !index.providers.is_empty()
        && index.providers.len() <= 1024
        && index.providers.iter().all(|(id, p)| {
            valid_id(id) && p.models.len() <= 30000 && p.models.keys().all(|id| valid_id(id))
        })
}
/// Reads models.dev's `api.json` into the index one model at a time: the
/// document is several megabytes and is never held as a tree.
fn crop(bytes: &[u8]) -> Result<Index> {
    // Why the document was refused, when its JSON is sound.
    let mut refused = None;
    let mut document = serde_json::Deserializer::from_slice(bytes);
    let listing = Listing {
        refused: &mut refused,
    };
    let providers = listing
        .deserialize(&mut document)
        .and_then(|providers| document.end().map(|()| providers))
        .map_err(|error| match error.classify() {
            serde_json::error::Category::Data => failure(refused.unwrap_or("models.dev 格式无效")),
            _ => failure("models.dev 没有返回有效 JSON"),
        })?;
    let index = Index {
        schema: 1,
        updated_at: now(),
        providers,
    };
    if !validate(&index) {
        return Err(failure("models.dev 目录为空或超过限制"));
    }
    Ok(index)
}

/// The document: providers by id.
struct Listing<'a> {
    refused: &'a mut Option<&'static str>,
}
impl<'de> DeserializeSeed<'de> for Listing<'_> {
    type Value = BTreeMap<String, Provider>;
    fn deserialize<D: Deserializer<'de>>(
        self,
        from: D,
    ) -> std::result::Result<Self::Value, D::Error> {
        from.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Listing<'_> {
    type Value = BTreeMap<String, Provider>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the providers of models.dev")
    }
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut providers = BTreeMap::new();
        while let Some(id) = map.next_key::<String>()? {
            // What is wrong with a provider unless one of its models says.
            *self.refused = Some("models.dev 模型列表无效");
            let (name, models) = map.next_value_seed(Listed {
                refused: &mut *self.refused,
            })?;
            *self.refused = None;
            // A provider named twice is the one named last.
            providers.remove(&id);
            if !models.is_empty() {
                let name = name.as_str().unwrap_or(&id).to_owned();
                providers.insert(id, Provider { name, models });
            }
        }
        Ok(providers)
    }
}

/// One provider: its name, whatever it is, and its models.
struct Listed<'a> {
    refused: &'a mut Option<&'static str>,
}
impl<'de> DeserializeSeed<'de> for Listed<'_> {
    type Value = (Value, BTreeMap<String, Model>);
    fn deserialize<D: Deserializer<'de>>(
        self,
        from: D,
    ) -> std::result::Result<Self::Value, D::Error> {
        from.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Listed<'_> {
    type Value = (Value, BTreeMap<String, Model>);
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a provider with models")
    }
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let (mut name, mut models) = (Value::Null, None);
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "name" => name = map.next_value()?,
                "models" => {
                    models = Some(map.next_value_seed(Models {
                        refused: &mut *self.refused,
                    })?);
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let models = models.ok_or_else(|| A::Error::missing_field("models"))?;
        Ok((name, models))
    }
}

/// The models of one provider, each cropped as it is read.
struct Models<'a> {
    refused: &'a mut Option<&'static str>,
}
impl<'de> DeserializeSeed<'de> for Models<'_> {
    type Value = BTreeMap<String, Model>;
    fn deserialize<D: Deserializer<'de>>(
        self,
        from: D,
    ) -> std::result::Result<Self::Value, D::Error> {
        from.deserialize_map(self)
    }
}
impl<'de> Visitor<'de> for Models<'_> {
    type Value = BTreeMap<String, Model>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("models by id")
    }
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut models = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let raw = map.next_value::<Box<serde_json::value::RawValue>>()?;
            match cropped(&key, raw.get()) {
                Ok((id, model)) => models.insert(id, model),
                Err(reason) => {
                    *self.refused = Some(reason);
                    return Err(A::Error::custom(reason));
                }
            };
        }
        Ok(models)
    }
}

#[derive(Deserialize)]
struct ListedInput {
    #[serde(default)]
    canonical_model_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    reasoning: Option<bool>,
    #[serde(default)]
    reasoning_options: Vec<CompactJson>,
    #[serde(default)]
    limit: Option<Value>,
    #[serde(default)]
    cost: Option<CompactJson>,
    #[serde(default)]
    experimental: Option<Value>,
    #[serde(default)]
    modalities: Option<Value>,
}

/// A listed model as the index keeps it, under the id it gives itself or,
/// without one, the key it is listed under.
fn cropped(key: &str, raw_json: &str) -> std::result::Result<(String, Model), &'static str> {
    if !raw_json.trim_start().starts_with('{') {
        return Err("models.dev 模型 ID 无效");
    }
    #[derive(Deserialize)]
    struct IdPeek {
        #[serde(default)]
        id: Option<Value>,
        #[serde(default)]
        limit: Option<Value>,
    }
    let peek: IdPeek = serde_json::from_str(raw_json).map_err(|_| "models.dev 元数据无效")?;
    let id = match &peek.id {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => key.to_owned(),
        _ => return Err("models.dev 模型 ID 无效"),
    };
    if !valid_id(&id) {
        return Err("models.dev 模型 ID 无效");
    }
    if peek
        .limit
        .as_ref()
        .is_some_and(|v| !matches!(v, Value::Null | Value::Object(_)))
    {
        return Err("models.dev 限额格式无效");
    }
    let listed: ListedInput =
        serde_json::from_str(raw_json).map_err(|_| "models.dev 元数据无效")?;
    let limit = match listed.limit {
        None | Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value::<Limit>(v).map_err(|_| "models.dev 限额格式无效")?),
    };
    // A mode named fast can instead mean OpenAI priority. Only the
    // explicit Anthropic speed contract is a fast tariff here.
    let fast_cost = listed.experimental.as_ref().and_then(|exp| {
        let fast = &exp["modes"]["fast"];
        (fast["provider"]["body"]["speed"] == "fast")
            .then(|| &fast["cost"])
            .filter(|v| v.is_object())
            .and_then(CompactJson::from_value)
    });
    // Kinds of input, each a short word; a list that is anything else is unknown.
    let input = listed
        .modalities
        .as_ref()
        .and_then(|modalities| modalities["input"].as_array())
        .and_then(|kinds| {
            kinds
                .iter()
                .map(|kind| kind.as_str().filter(|k| valid_id(k) && k.len() <= 32))
                .collect::<Option<Vec<_>>>()
        })
        .filter(|kinds| kinds.len() <= 8)
        .map(|kinds| kinds.into_iter().map(str::to_owned).collect());
    let model = Model {
        canonical_model_id: listed.canonical_model_id,
        name: listed.name,
        reasoning: listed.reasoning,
        reasoning_options: listed.reasoning_options,
        limit,
        cost: listed.cost,
        fast_cost,
        input,
    };
    if model
        .name
        .as_ref()
        .is_some_and(|s| s.len() > 512 || s.chars().any(char::is_control))
        || model
            .canonical_model_id
            .as_ref()
            .is_some_and(|s| !valid_id(s))
        || model.reasoning_options.len() > 16
    {
        return Err("models.dev 元数据超过限制");
    }
    Ok((id, model))
}
impl Catalog {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("models-dev-index.json"),
            state: Arc::new(RwLock::new(State::default())),
            sync: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
    fn ensure_loaded(&self) {
        if self.state.read().loaded {
            return;
        }
        let mut state = self.state.write();
        if state.loaded {
            return;
        }
        let loaded = storage::read_optional(&self.path).and_then(|bytes| {
            let index = bytes
                .as_ref()
                .map(|bytes| {
                    serde_json::from_slice::<Index>(bytes)
                        .map_err(|_| failure("models.dev 缓存不可用，可手动刷新"))
                })
                .transpose()?;
            if index.as_ref().is_some_and(|index| !validate(index)) {
                return Err(failure("models.dev 缓存不可用，可手动刷新"));
            }
            Ok((index, bytes.map(|bytes| storage::digest(&bytes))))
        });
        match loaded {
            Ok((index, version)) => {
                state.index = index.map(Arc::new);
                state.version = version;
                state.error = None;
            }
            Err(_) => {
                state.error = Some("models.dev 缓存不可用，可手动刷新".into());
            }
        }
        state.loaded = true;
    }
    pub fn frozen(&self) -> Self {
        self.ensure_loaded();
        Self {
            path: self.path.clone(),
            state: Arc::new(RwLock::new(self.state.read().clone())),
            sync: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
    /// Which index this is, none before one was read.
    pub fn version(&self) -> Option<String> {
        self.state.read().version.clone()
    }
    pub fn view(&self) -> View {
        self.ensure_loaded();
        let state = self.state.read();
        View {
            updated_at: state.index.as_ref().map(|i| i.updated_at),
            version: state.version.clone(),
            providers: state.index.as_ref().map_or(0, |i| i.providers.len()),
            models: state
                .index
                .as_ref()
                .map_or(0, |i| i.providers.values().map(|p| p.models.len()).sum()),
            error: state.error.clone(),
        }
    }
    pub async fn refresh(&self, force: bool) -> Result<View> {
        self.refresh_from(force, SOURCE).await
    }
    /// Scheduled refresh. Stays offline while the last attempt of this process,
    /// or before the first one the cached index itself, is younger than `max_age`.
    pub async fn refresh_stale(&self, max_age: Duration) -> Result<View> {
        self.refresh_stale_from(max_age, SOURCE).await
    }
    async fn refresh_stale_from(&self, max_age: Duration, source: &str) -> Result<View> {
        self.ensure_loaded();
        let fresh = {
            let state = self.state.read();
            match state.attempted {
                Some(at) => at.elapsed() < max_age,
                None => state.index.as_ref().is_some_and(|index| {
                    u128::try_from(now().saturating_sub(index.updated_at))
                        .is_ok_and(|age| age < max_age.as_millis())
                }),
            }
        };
        if fresh {
            return Ok(self.view());
        }
        self.refresh_from(true, source).await
    }
    pub(crate) async fn refresh_from(&self, force: bool, source: &str) -> Result<View> {
        let began = Instant::now();
        let _guard = self.sync.lock().await;
        self.ensure_loaded();
        let skip = {
            let state = self.state.read();
            state.attempted.is_some_and(|t| t >= began)
                || (!force && (self.path.exists() || state.attempted.is_some()))
        };
        if skip {
            return Ok(self.view());
        }
        let result = download(source).await.and_then(|index| {
            let state = self.state.read();
            if state
                .index
                .as_ref()
                .is_some_and(|old| old.providers == index.providers)
            {
                return Ok((index, state.version.clone().unwrap_or_default()));
            }
            drop(state);
            let bytes = serde_json::to_vec(&index).map_err(|_| failure("models.dev 缓存无效"))?;
            storage::atomic_write(&self.path, &bytes, None)?;
            Ok((index, storage::digest(&bytes)))
        });
        let mut state = self.state.write();
        state.loaded = true;
        state.attempted = Some(Instant::now());
        match result {
            Ok((index, version)) => {
                state.index = Some(Arc::new(index));
                state.version = Some(version);
                state.error = None;
            }
            Err(e) => state.error = Some(e.message),
        }
        drop(state);
        Ok(self.view())
    }
    pub fn metadata_from(&self, id: &str, source: Option<&str>) -> Option<Metadata> {
        self.ensure_loaded();
        let state = self.state.read();
        let (matches, basis) = resolve_source(state.index.as_deref()?, id, false, source)?;
        let (_, first_id, first) = *matches.first()?;
        if matches.iter().any(|(_, _, m)| {
            m.name != first.name
                || m.limit != first.limit
                || m.reasoning != first.reasoning
                || m.reasoning_options != first.reasoning_options
        }) {
            return None;
        }
        let mut efforts = BTreeMap::new();
        for raw_option in &first.reasoning_options {
            let option = raw_option.to_value();
            if option["type"] != "effort" {
                continue;
            }
            for effort in option["values"].as_array().into_iter().flatten() {
                if let Some(name) = effort.as_str().filter(|s| {
                    matches!(
                        *s,
                        "none"
                            | "minimal"
                            | "low"
                            | "medium"
                            | "high"
                            | "xhigh"
                            | "max"
                            | "default"
                    )
                }) {
                    efforts.insert(name.into(), effort.clone());
                } else if effort.is_null() {
                    efforts.insert("default".into(), Value::Null);
                }
            }
        }
        Some(Metadata {
            sources: matches.iter().map(|(p, _, _)| (*p).to_owned()).collect(),
            model: first_id.into(),
            matched_by: basis.into(),
            name: first.name.clone(),
            reasoning: first.reasoning,
            context: first.limit.and_then(|limit| limit.context),
            output: first.limit.and_then(|limit| limit.output),
            reasoning_efforts: (!efforts.is_empty()).then_some(efforts),
            // Sources that list different inputs leave them unknown.
            input: first.input.clone().filter(|input| {
                matches
                    .iter()
                    .all(|(_, _, m)| m.input.as_ref() == Some(input))
            }),
        })
    }
    pub fn price(&self, id: &str) -> Option<(Value, String)> {
        self.price_from(id, None)
    }
    pub fn price_from(&self, id: &str, source: Option<&str>) -> Option<(Value, String)> {
        self.ensure_loaded();
        let state = self.state.read();
        let (matches, basis) = resolve_source(state.index.as_deref()?, id, true, source)?;
        let (_, source_model, first) = *matches.first()?;
        let cost = first.cost.as_ref()?;
        if matches
            .iter()
            .any(|(_, _, m)| m.cost.as_ref() != Some(cost) || m.fast_cost != first.fast_cost)
        {
            return None;
        }
        Some((
            json!({"models_dev_cost":cost,"models_dev_fast_cost":first.fast_cost,"models_dev_match":{
                "providers":matches.iter().map(|(p,_,_)|*p).collect::<Vec<_>>(),"model":source_model,"matchedBy":basis,
                "unit":"USD/token","sourceUnit":"USD/million_tokens"
            }}),
            state.version.clone()?,
        ))
    }
    pub fn has_source(&self, source: &str) -> bool {
        self.ensure_loaded();
        self.state
            .read()
            .index
            .as_ref()
            .is_some_and(|index| qualified(index, source).is_some())
    }
    pub fn search(&self, query: &str, limit: usize) -> Search {
        self.ensure_loaded();
        let state = self.state.read();
        let Some(index) = &state.index else {
            return Search {
                hits: vec![],
                error: Some("模型索引不可用，请刷新 models.dev".into()),
            };
        };
        let query = query.trim().to_lowercase();
        let hits = index
            .providers
            .iter()
            .flat_map(|(provider, p)| {
                let query = &query;
                p.models
                    .iter()
                    .filter(move |(key, model)| {
                        [
                            provider.as_str(),
                            p.name.as_str(),
                            key.as_str(),
                            model.name.as_deref().unwrap_or(""),
                        ]
                        .iter()
                        .any(|s| s.to_lowercase().contains(query.as_str()))
                    })
                    .map(move |(key, model)| SearchHit {
                        source: format!("{provider}/{key}"),
                        provider: provider.clone(),
                        provider_name: p.name.clone(),
                        model: key.clone(),
                        name: model.name.clone(),
                        context: model.limit.and_then(|limit| limit.context),
                        output: model.limit.and_then(|limit| limit.output),
                        cost: model.cost.as_ref().map(CompactJson::to_value),
                    })
            })
            .take(limit.min(50))
            .collect();
        Search {
            hits,
            error: state.error.clone(),
        }
    }
    pub(crate) fn pricing_names(&self) -> BTreeMap<String, Option<String>> {
        self.ensure_loaded();
        let state = self.state.read();
        let mut names = BTreeMap::new();
        if let Some(index) = &state.index {
            for (provider_id, provider) in &index.providers {
                for (id, model) in &provider.models {
                    if model.cost.is_some() {
                        names.insert(format!("{provider_id}/{id}"), model.name.clone());
                    }
                }
            }
        }
        names
    }
}
async fn download(source: &str) -> Result<Index> {
    use std::io::Read;
    let client =
        crate::download::catalog_client().map_err(|_| failure("models.dev 连接初始化失败"))?;
    let mut response = client
        .get(source)
        .header("accept-encoding", "gzip, identity")
        .send()
        .await
        .map_err(|_| failure("models.dev 下载失败"))?;
    if !response.status().is_success() {
        return Err(failure("models.dev 响应未成功，已保留原目录"));
    }
    let encoding = response
        .headers()
        .get("content-encoding")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("identity")
        .trim()
        .to_ascii_lowercase();
    let bytes = crate::download::body(
        &mut response,
        DOWNLOAD_LIMIT as u64,
        "models.dev 响应中断",
        "models.dev 下载超过 16 MiB",
    )
    .await
    .map_err(failure)?;
    let decoded = match encoding.as_str() {
        "identity" | "" => bytes,
        "gzip" => {
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(bytes.as_slice())
                .take((DOWNLOAD_LIMIT + 1) as u64)
                .read_to_end(&mut plain)
                .map_err(|_| failure("models.dev 压缩响应损坏"))?;
            if plain.len() > DOWNLOAD_LIMIT {
                return Err(failure("models.dev 解压后超过 16 MiB"));
            }
            plain
        }
        _ => return Err(failure("models.dev 压缩格式不支持")),
    };
    crop(&decoded)
}

/// Generate only reversible naming wrappers; callers still require a known,
/// unique catalog hit. A price-changing suffix is never stripped for pricing.
pub fn names(id: &str, pricing: bool) -> Vec<String> {
    let original = id.trim().to_ascii_lowercase();
    if pricing && original.contains(':') && !original.ends_with(":0") {
        return vec![original];
    }
    let mut names = vec![original];
    let mut n = 0;
    while n < names.len() && n < 32 {
        let name = names[n].clone();
        n += 1;
        let mut add = |s: &str| {
            let s = s.trim();
            if !s.is_empty() && !names.iter().any(|v| v == s) {
                names.push(s.to_owned());
            }
        };
        if let Some((_, bare)) = name.rsplit_once('/') {
            add(bare);
        }
        for suffix in [
            "[1m]",
            "[200k]",
            "(none)",
            "(minimal)",
            "(low)",
            "(medium)",
            "(high)",
            "(xhigh)",
            "(max)",
        ] {
            if let Some(rest) = name.strip_suffix(suffix) {
                add(rest);
            }
        }
        if !pricing {
            if let Some(rest) = name.strip_suffix(":free") {
                add(rest);
            }
        }
        for prefix in ["us.", "eu.", "apac.", "global.", "anthropic."] {
            if let Some(rest) = name.strip_prefix(prefix) {
                add(rest);
            }
        }
        if let Some(rest) = name
            .strip_suffix("-v1:0")
            .or_else(|| name.strip_suffix("-v2:0"))
        {
            add(rest);
        }
        if let Some((prefix, rest)) = name.split_once('-') {
            if (2..=24).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_lowercase()) {
                add(rest);
            }
        }
        let dotted = name.replace('.', "-");
        if dotted != name {
            add(&dotted);
        }
    }
    names.truncate(64);
    names
}
type Matched<'a> = (&'a str, &'a str, &'a Model);
fn qualified<'a>(index: &'a Index, source: &str) -> Option<Matched<'a>> {
    let (provider, key) = source.split_once('/')?;
    let (provider, p) = index.providers.get_key_value(provider)?;
    let (key, model) = p.models.get_key_value(key)?;
    Some((provider, key, model))
}
fn resolve_source<'a>(
    index: &'a Index,
    id: &str,
    pricing: bool,
    source: Option<&str>,
) -> Option<(Vec<Matched<'a>>, &'static str)> {
    if let Some(source) = source {
        return Some((vec![qualified(index, source)?], "pinned"));
    }
    resolve(index, id, pricing)
}
fn resolve<'a>(
    index: &'a Index,
    id: &str,
    pricing: bool,
) -> Option<(Vec<Matched<'a>>, &'static str)> {
    let (matches, basis) = resolve_candidates(index, id, pricing)?;
    if matches.len() > 1 {
        let canonical: BTreeSet<_> = matches
            .iter()
            .filter_map(|(_, _, m)| m.canonical_model_id.as_deref())
            .collect();
        if canonical.len() == 1 {
            if let Some(first) = canonical.first().and_then(|id| qualified(index, id)) {
                return Some((vec![first], "canonical"));
            }
        }
        // Canonical declarations are preferred. Older catalog rows omit them;
        // recognize only established model families with an actual maker row.
        let first_party: Vec<_> = matches
            .iter()
            .copied()
            .filter(|(provider, key, model)| {
                model
                    .canonical_model_id
                    .as_deref()
                    .and_then(|id| id.split_once('/'))
                    .is_some_and(|(maker, _)| maker == *provider)
                    || match *provider {
                        "anthropic" => key.starts_with("claude-"),
                        "openai" => ["gpt-", "chatgpt-", "o1", "o3", "o4"]
                            .iter()
                            .any(|prefix| key.starts_with(prefix)),
                        "google" => key.starts_with("gemini-"),
                        "xai" => key.starts_with("grok-"),
                        "deepseek" => key.starts_with("deepseek-"),
                        "zhipuai" => key.starts_with("glm-"),
                        "moonshotai" => key.starts_with("kimi-"),
                        _ => false,
                    }
            })
            .collect();
        if first_party.len() == 1 {
            return Some((first_party, "first-party"));
        }
        return None;
    }
    Some((matches, basis))
}
fn resolve_candidates<'a>(
    index: &'a Index,
    id: &str,
    pricing: bool,
) -> Option<(Vec<Matched<'a>>, &'static str)> {
    // A qualified source wins over homonymous offerings elsewhere.
    if let Some((provider, key)) = id.split_once('/') {
        if let Some(p) = index.providers.get(provider) {
            if let Some((key, m)) = p
                .models
                .get_key_value(key)
                .or_else(|| p.models.get_key_value(id))
            {
                return Some((
                    vec![(index.providers.get_key_value(provider)?.0, key, m)],
                    "exact",
                ));
            }
        }
    }
    // Each provider's key itself, or spelled `provider/key`: looked up, not walked.
    let mut matches = Vec::new();
    for (provider, p) in &index.providers {
        let spelled = id
            .strip_prefix(provider.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|rest| p.models.get_key_value(rest));
        let mut hits = [p.models.get_key_value(id), spelled];
        // In key order, as a walk of the provider's models meets them.
        hits.sort_by_key(|hit| hit.map(|(key, _)| key));
        matches.extend(
            hits.into_iter()
                .flatten()
                .map(|(key, m)| (provider.as_str(), key.as_str(), m)),
        );
    }
    if !matches.is_empty() {
        return Some((matches, "exact"));
    }
    // One walk serves the two remaining rules; a canonical declaration wins.
    let declared = !pricing || !id.contains(":free");
    let variants = names(id, pricing);
    let (mut canonical, mut found) = (Vec::new(), Vec::new());
    for (provider, p) in &index.providers {
        for (key, m) in &p.models {
            if declared && m.canonical_model_id.as_deref() == Some(id) {
                canonical.push((provider.as_str(), key.as_str(), m));
            } else if canonical.is_empty()
                && variants.iter().any(|name| {
                    name.eq_ignore_ascii_case(key)
                        || (!pricing
                            && m.canonical_model_id
                                .as_ref()
                                .is_some_and(|id| name.eq_ignore_ascii_case(id)))
                })
            {
                found.push((provider.as_str(), key.as_str(), m));
            }
        }
    }
    if !canonical.is_empty() {
        return Some((canonical, "canonical"));
    }
    (!found.is_empty()).then_some((found, "normalized"))
}

/// Every rate of a price: of any length of the context, of those longer than
/// each tier begins at (`…_above_<n>k_tokens`), and of its fast service.
pub fn listed(data: &Value) -> Option<Value> {
    let (mut all, _) = rates(data, 0, false)?;
    let into = all.as_object_mut()?;
    let cost = &data["models_dev_cost"];
    let begin = match cost["tiers"].as_array() {
        Some(tiers) => tiers
            .iter()
            .filter_map(|tier| tier["tier"]["size"].as_u64())
            .collect(),
        None if cost.get("context_over_200k").is_some() => vec![200_000],
        None => Vec::new(),
    };
    for size in begin {
        if let Some((Value::Object(band), Some(_))) = rates(data, size + 1, false) {
            for (key, rate) in band {
                into.insert(format!("{key}_above_{}k_tokens", size / 1000), rate);
            }
        }
    }
    if let Some((Value::Object(fast), _)) = rates(data, 0, true) {
        into.extend(fast);
    }
    Some(all)
}

/// Select one complete price band. Missing fields never borrow another band's
/// or another source's rates. All returned unit rates are exact USD/token.
pub fn rates(data: &Value, context: u64, fast: bool) -> Option<(Value, Option<u64>)> {
    let cost = data
        .get(if fast {
            "models_dev_fast_cost"
        } else {
            "models_dev_cost"
        })?
        .as_object()?;
    if cost.keys().any(|key| {
        !matches!(
            key.as_str(),
            "input"
                | "output"
                | "reasoning"
                | "cache_read"
                | "cache_write"
                | "input_audio"
                | "output_audio"
                | "tiers"
                | "context_over_200k"
        )
    }) {
        return None;
    }
    let mut band = cost;
    let mut threshold = None;
    if let Some(tiers) = cost.get("tiers") {
        let mut sizes = BTreeSet::new();
        for tier in tiers.as_array()? {
            let size = tier["tier"]["size"].as_u64()?;
            if tier["tier"]["type"]
                .as_str()
                .is_some_and(|v| v != "context")
                || !sizes.insert(size)
            {
                return None;
            }
            if context > size && threshold.is_none_or(|old| size > old) {
                band = tier.as_object()?;
                threshold = Some(size);
            }
        }
    } else if context > 200_000 {
        if let Some(large) = cost.get("context_over_200k") {
            band = large.as_object()?;
            threshold = Some(200_000);
        }
    }
    if let Some(reasoning) = band.get("reasoning") {
        if decimal(&reasoning.to_string())? != decimal(&band.get("output")?.to_string())? {
            return None;
        }
    }
    let mut result = serde_json::Map::new();
    for (name, key) in [
        ("input", "input_cost_per_token"),
        ("output", "output_cost_per_token"),
        ("cache_read", "cache_read_input_token_cost"),
        ("cache_write", "cache_creation_input_token_cost"),
        ("input_audio", "input_cost_per_audio_token"),
        ("output_audio", "output_cost_per_audio_token"),
    ] {
        if let Some(value) = band.get(name) {
            let text = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            result.insert(
                format!("{key}{}", if fast { "_fast" } else { "" }),
                json!(decimal(&text)?
                    .checked_div(Decimal::from(1_000_000))?
                    .normalize()
                    .to_string()),
            );
        }
    }
    Some((Value::Object(result), threshold))
}

#[cfg(test)]
mod tests {
    use super::*;
    impl Catalog {
        fn metadata(&self, id: &str) -> Option<Metadata> {
            self.metadata_from(id, None)
        }
    }
    /// The index of a document models.dev could have sent.
    fn listing(source: Value) -> Result<Index> {
        crop(&serde_json::to_vec(&source).unwrap())
    }
    #[test]
    fn a_document_is_refused_for_what_is_wrong_with_it_and_read_whatever_its_order() {
        let refused = |document: &str| crop(document.as_bytes()).err().unwrap().message;
        for (document, reason) in [
            ("[]", "models.dev 格式无效"),
            (
                r#"{"x":{"models":{"a":{}}}"#,
                "models.dev 没有返回有效 JSON",
            ),
            (
                r#"{"x":{"models":{"a":{}}}} more"#,
                "models.dev 没有返回有效 JSON",
            ),
            (r#"{"x":7}"#, "models.dev 模型列表无效"),
            (r#"{"x":{"name":"X"}}"#, "models.dev 模型列表无效"),
            (r#"{"x":{"models":[]}}"#, "models.dev 模型列表无效"),
            (r#"{"x":{"models":{"a":7}}}"#, "models.dev 模型 ID 无效"),
            (
                r#"{"x":{"models":{"a":{"id":""}}}}"#,
                "models.dev 模型 ID 无效",
            ),
            (
                r#"{"x":{"models":{"a":{"name":7}}}}"#,
                "models.dev 元数据无效",
            ),
            (
                r#"{"x":{"models":{"a":{"limit":7}}}}"#,
                "models.dev 限额格式无效",
            ),
            (r#"{"x":{"models":{}}}"#, "models.dev 目录为空或超过限制"),
        ] {
            assert_eq!(refused(document), reason, "{document}");
        }

        let index = crop(
            br#"{"x":{"doc":"https://example.invalid","models":{
                "listed":{"id":"own-id","limit":{"context":8,"output":2,"input":1},"extra":[1,{"a":2}]},
                "keyed":{"experimental":{"modes":{"fast":{"provider":{"body":{"speed":"fast"}},"cost":{"input":3}}}}}
            },"name":"Fixture","npm":"@example/x"},"empty":{"models":{}}}"#,
        )
        .unwrap();
        assert_eq!(index.providers.keys().collect::<Vec<_>>(), ["x"]);
        let provider = &index.providers["x"];
        assert_eq!(provider.name, "Fixture");
        assert_eq!(
            provider.models.keys().collect::<Vec<_>>(),
            ["keyed", "own-id"]
        );
        let limit = serde_json::to_value(provider.models["own-id"].limit).unwrap();
        assert_eq!(limit, json!({"context": 8, "output": 2}));
        assert_eq!(
            provider.models["keyed"]
                .fast_cost
                .as_ref()
                .map(CompactJson::to_value),
            Some(json!({"input": 3}))
        );
    }
    fn catalog(dir: &Path, source: Value) -> Catalog {
        let index = listing(source).unwrap();
        storage::atomic_write(
            &dir.join("models-dev-index.json"),
            &serde_json::to_vec(&index).unwrap(),
            None,
        )
        .unwrap();
        Catalog::new(dir)
    }
    #[test]
    fn what_a_model_takes_in_is_kept_for_its_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let cat = catalog(
            dir.path(),
            json!({
                "a":{"models":{
                    "seeing":{"modalities":{"input":["text","image"],"output":["text"]}},
                    "split":{"modalities":{"input":["text","image"]}},
                    "odd":{"modalities":{"input":"text"}},
                    "plain":{}
                }},
                "b":{"models":{"split":{"modalities":{"input":["text"]}}}}
            }),
        );
        assert_eq!(
            cat.metadata("seeing").unwrap().input,
            Some(vec!["text".into(), "image".into()])
        );
        // Two makers of one name stay unknown; the source the user named answers.
        assert!(cat.metadata("split").is_none());
        assert_eq!(
            cat.metadata_from("split", Some("b/split")).unwrap().input,
            Some(vec!["text".into()])
        );
        assert_eq!(cat.metadata("odd").unwrap().input, None);
        assert_eq!(cat.metadata("plain").unwrap().input, None);
    }
    #[test]
    fn frozen_prices_share_the_index_and_survive_catalog_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let source = |price| json!({"fixture":{"models":{"fixture-model":{"cost":{"input":price,"output":2}}}}});
        let cat = catalog(dir.path(), source(1));
        let frozen = cat.frozen();
        assert!(Arc::ptr_eq(
            cat.state.read().index.as_ref().unwrap(),
            frozen.state.read().index.as_ref().unwrap()
        ));
        cat.state.write().index = Some(Arc::new(listing(source(9)).unwrap()));
        assert_eq!(
            cat.price("fixture-model").unwrap().0["models_dev_cost"]["input"],
            9
        );
        assert_eq!(
            frozen.price("fixture-model").unwrap().0["models_dev_cost"]["input"],
            1
        );
    }
    #[test]
    fn identities_canonical_and_semantic_variants_do_not_mix_capabilities_or_prices() {
        let dir = tempfile::tempdir().unwrap();
        let cat = catalog(
            dir.path(),
            json!({
                "anthropic":{"models":{"claude-opus-4-6":{"name":"Opus","reasoning":true,"reasoning_options":[{"type":"effort","values":["low","high"]}],"limit":{"context":200000,"output":64000},"cost":{"input":5,"output":25}},"variant":{"canonical_model_id":"canonical","cost":{"input":2,"output":4}}}},
                "relay":{"models":{"claude-opus-4-6":{"name":"Relay","reasoning":true,"limit":{"context":100000,"output":8000},"cost":{"input":8,"output":30}}}}
            }),
        );
        assert_eq!(
            cat.metadata("claude-opus-4-6").unwrap().sources,
            vec!["anthropic"]
        );
        assert_eq!(
            cat.price("claude-opus-4-6").unwrap().0["models_dev_cost"]["input"],
            5
        );
        let model = cat.metadata("anthropic/claude-opus-4-6").unwrap();
        assert_eq!(model.context, Some(200000));
        assert_eq!(model.reasoning_efforts.unwrap().len(), 2);
        assert!(cat.price("anthropic/claude-opus-4-6:free").is_none());
        assert_eq!(
            cat.price("canonical").unwrap().0["models_dev_match"]["matchedBy"],
            "canonical"
        );
        assert!(cat.price("claude-opus-4-7").is_none());
        let solo = catalog(
            dir.path(),
            json!({"anthropic":{"models":{"claude-opus-4-6":{"reasoning":true,"cost":{"input":5,"output":25}}}}}),
        );
        for id in [
            "us.anthropic.claude-opus-4-6-v1:0",
            "relay/claude-opus-4-6[1m]",
            "relay-claude-opus-4-6(high)",
        ] {
            assert!(solo.price(id).is_some(), "{id}");
        }
        assert!(solo
            .metadata("claude-opus-4-6")
            .unwrap()
            .reasoning_efforts
            .is_none());
    }
    #[test]
    fn source_priority_search_and_ambiguity_use_one_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let cat = catalog(
            dir.path(),
            json!({
                "maker":{"name":"Maker","models":{"native":{"canonical_model_id":"maker/native","name":"Native","cost":{"input":1,"output":2},"limit":{"context":1000}}}},
                "relay":{"models":{"alias":{"canonical_model_id":"maker/native","name":"Alias","cost":{"input":4,"output":8}},"shared":{"name":"Shared","cost":{"input":1,"output":2}}}},
                "other":{"models":{"alias":{"canonical_model_id":"maker/native","cost":{"input":9,"output":10}},"shared":{"name":"Shared","cost":{"input":1,"output":2}}}}
            }),
        );
        assert_eq!(cat.metadata("alias").unwrap().model, "native");
        assert_eq!(cat.price("alias").unwrap().0["models_dev_cost"]["input"], 1);
        assert!(cat.metadata("shared").is_none());
        assert!(cat.price("shared").is_none());
        assert_eq!(
            cat.metadata_from("shared", Some("relay/alias"))
                .unwrap()
                .name
                .as_deref(),
            Some("Alias")
        );
        assert_eq!(
            cat.price_from("alias", Some("other/alias")).unwrap().0["models_dev_cost"]["input"],
            9
        );
        assert!(cat.price_from("alias", Some("missing/source")).is_none());
        assert_eq!(
            cat.price("relay/alias").unwrap().0["models_dev_cost"]["input"],
            4
        );
        assert_eq!(cat.search("alias", 50).hits.len(), 2);
        assert_eq!(cat.search("", 1).hits.len(), 1);
        assert!(cat.search("no-match", 50).error.is_none());
        assert!(Catalog::new(&dir.path().join("empty"))
            .search("alias", 50)
            .error
            .is_some());
    }
    #[test]
    #[ignore = "explicit offline public index comparison"]
    fn offline_resolution_comparison() {
        let path = std::env::var("LICH13_MODELS_INDEX").expect("supply a public index snapshot");
        let index: Index = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(validate(&index));
        let ids: BTreeSet<_> = index
            .providers
            .values()
            .flat_map(|p| p.models.keys())
            .filter(|id| !id.contains('/'))
            .collect();
        let priced = |found: Option<(Vec<Matched<'_>>, &str)>| {
            found.is_some_and(|(matches, _)| {
                matches.first().is_some_and(|(_, _, first)| {
                    first.cost.is_some()
                        && matches
                            .iter()
                            .all(|(_, _, m)| m.cost == first.cost && m.fast_cost == first.fast_cost)
                })
            })
        };
        let before = ids
            .iter()
            .filter(|id| priced(resolve_candidates(&index, id, true)))
            .count();
        let after = ids
            .iter()
            .filter(|id| priced(resolve(&index, id, true)))
            .count();
        println!(
            "offline unqualified models={} priced_before={} priced_after={}",
            ids.len(),
            before,
            after
        );
    }
    #[test]
    fn exact_decimal_bands_and_unsupported_tariffs() {
        let data = json!({"models_dev_cost":{"input":0.1,"output":0.3,"tiers":[{"tier":{"type":"context","size":200000},"input":0.2,"output":0.6}]}});
        let (low, threshold) = rates(&data, 200000, false).unwrap();
        assert_eq!(low["input_cost_per_token"], "0.0000001");
        assert_eq!(threshold, None);
        let (high, threshold) = rates(&data, 200001, false).unwrap();
        assert_eq!(high["output_cost_per_token"], "0.0000006");
        assert_eq!(threshold, Some(200000));
        assert!(rates(&data, 1, true).is_none());
        assert!(rates(
            &json!({"models_dev_cost":{"input":1,"output":2,"reasoning":3}}),
            1,
            false
        )
        .is_none());
        assert!(rates(
            &json!({"models_dev_cost":{"input":1,"output":2,"image":5}}),
            1,
            false
        )
        .is_none());
        assert!(listing(json!({})).is_err());
        assert!(listing(json!({"x":{"models":[]}})).is_err());
    }
    #[tokio::test]
    async fn existing_cache_is_offline_and_corruption_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let cat = catalog(
            dir.path(),
            json!({"x":{"models":{"fixture":{"cost":{"input":1,"output":2}}}}}),
        );
        let before = std::fs::read(dir.path().join("models-dev-index.json")).unwrap();
        cat.refresh(false).await.unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("models-dev-index.json")).unwrap(),
            before
        );
        std::fs::write(dir.path().join("models-dev-index.json"), "broken").unwrap();
        let corrupt = Catalog::new(dir.path());
        assert!(corrupt.view().error.is_some());
        corrupt.refresh(false).await.unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("models-dev-index.json")).unwrap(),
            b"broken"
        );
    }
    #[tokio::test]
    async fn stale_refresh_stays_offline_within_its_age_and_keeps_the_index_on_failure() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api.json", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let server = tokio::spawn(async move {
            for status in [200, 500] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let body =
                    json!({"fixture":{"models":{"fixture-model":{"cost":{"input":9,"output":2}}}}})
                        .to_string();
                socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let hour = Duration::from_secs(3600);
        let source =
            json!({"fixture":{"models":{"fixture-model":{"cost":{"input":1,"output":2}}}}});
        // Before the first attempt the cached index's own timestamp decides.
        let recent = tempfile::tempdir().unwrap();
        let cat = catalog(recent.path(), source.clone());
        cat.refresh_stale_from(hour, &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        let dir = tempfile::tempdir().unwrap();
        let mut old = listing(source).unwrap();
        old.updated_at -= 2 * 3_600_000;
        std::fs::write(
            dir.path().join("models-dev-index.json"),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        let cat = Catalog::new(dir.path());
        let cached = cat.view().version;
        let refreshed = cat.refresh_stale_from(hour, &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(refreshed.error.is_none());
        assert_ne!(refreshed.version, cached);
        // The attempt just made keeps the next one offline.
        cat.refresh_stale_from(hour, &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let bytes = std::fs::read(&cat.path).unwrap();
        let failed = cat.refresh_stale_from(Duration::ZERO, &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert!(failed.error.is_some());
        assert_eq!(failed.version, refreshed.version);
        assert_eq!(std::fs::read(&cat.path).unwrap(), bytes);
        assert_eq!(
            cat.price("fixture-model").unwrap().0["models_dev_cost"]["input"],
            9
        );
        // A failed attempt is still the last attempt.
        cat.refresh_stale_from(hour, &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        server.await.unwrap();
    }
    #[tokio::test]
    async fn a_refreshed_index_backfills_stored_gemini_rows_by_their_base_name() {
        use crate::usage::{
            model::{Attempt, Record, Tokens},
            Service,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api.json", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let _ = socket.read(&mut request).await.unwrap();
            let body =
                json!({"google":{"models":{"gemini-4-xenon":{"cost":{"input":3,"output":15}}}}})
                    .to_string();
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let prices = service.prices().unwrap();
        let at = now();
        let attempt = |id: &str, model: &str| Attempt {
            id: id.into(),
            started_at: at,
            pricing_model: Some(model.into()),
            tokens: Tokens {
                input: Some(1000),
                output: Some(100),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut record = Record {
            id: "fixture-unpriced".into(),
            client: "antigravity".into(),
            source: "antigravity".into(),
            started_at: at,
            completed: true,
            attempts: vec![
                attempt("fixture-effort", "gemini-4-xenon-xhigh"),
                attempt("fixture-tiered", "gemini-4-xenon-tiered-high"),
            ],
            ..Default::default()
        };
        for attempt in &mut record.attempts {
            attempt.price_again(prices, "antigravity", "response");
            assert!(attempt.price.is_none());
        }
        service
            .query(|store| store.write_batch(&[record], None))
            .unwrap();
        let before = prices.models_dev.view().version;
        let view = prices
            .models_dev
            .refresh_stale_from(Duration::from_secs(3600), &url)
            .await
            .unwrap();
        assert!(view.error.is_none() && view.version != before);
        service.backfill_prices().unwrap();
        assert_eq!(
            service
                .read(|store| store.detail("fixture-unpriced"))
                .unwrap()
                .cost()
                .unwrap()
                .normalize()
                .to_string(),
            "0.009"
        );
        server.await.unwrap();
    }
    #[tokio::test]
    async fn unchanged_refresh_keeps_cache_bytes_and_changed_prices_backfill_only_missing_costs() {
        use crate::usage::{
            model::{Attempt, Record, Tokens},
            Service,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api.json", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for input in [1, 1, 9] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await.unwrap();
                let body=json!({"fixture":{"models":{"fixture-price":{"cost":{"input":input,"output":2}}}}}).to_string();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let prices = service.prices().unwrap();
        let cat = &prices.models_dev;
        let first = cat.refresh_from(true, &url).await.unwrap();
        let before = std::fs::read(&cat.path).unwrap();
        let old_time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&cat.path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        let unchanged = cat.refresh_from(true, &url).await.unwrap();
        assert_eq!(unchanged.version, first.version);
        assert_eq!(std::fs::read(&cat.path).unwrap(), before);
        assert_eq!(
            std::fs::metadata(&cat.path).unwrap().modified().unwrap(),
            old_time
        );
        let at = crate::usage::model::now();
        let mut record = Record {
            id: "fixture-old-price".into(),
            client: "codex".into(),
            source: "proxy".into(),
            started_at: at,
            completed: true,
            attempts: vec![Attempt {
                id: "fixture-attempt".into(),
                started_at: at,
                pricing_model: Some("fixture-price".into()),
                tokens: Tokens {
                    input: Some(1000),
                    output: Some(100),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        record.attempts[0].price = prices
            .quote(Some("fixture-price"))
            .calculate(&record.attempts[0].tokens, None);
        let mut missing = record.clone();
        missing.id = "fixture-missing-price".into();
        missing.attempts[0].price = None;
        service
            .query(|store| store.write_batch(&[record, missing], None))
            .unwrap();
        let changed = cat.refresh_from(true, &url).await.unwrap();
        assert_ne!(changed.version, first.version);
        service.backfill_prices().unwrap();
        assert_eq!(
            service
                .read(|store| store.detail("fixture-old-price"))
                .unwrap()
                .cost()
                .unwrap()
                .normalize()
                .to_string(),
            "0.0012"
        );
        assert_eq!(
            service
                .read(|store| store.detail("fixture-missing-price"))
                .unwrap()
                .cost()
                .unwrap()
                .normalize()
                .to_string(),
            "0.0092"
        );
        server.await.unwrap();
    }
    #[tokio::test]
    async fn refresh_coalesces_and_rejects_failed_empty_invalid_and_compressed_oversize_responses()
    {
        use std::{
            io::Write,
            sync::atomic::{AtomicUsize, Ordering},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/api.json", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&vec![b'x'; DOWNLOAD_LIMIT + 1]).unwrap();
        let bomb = encoder.finish().unwrap();
        let task = tokio::spawn(async move {
            for index in 0..5 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(30)).await;
                let (status,encoding,body)=match index {0=>(200,"identity",br#"{"fixture":{"models":{"fixture-model":{"cost":{"input":1,"output":2}}}}}"#.to_vec()),1=>(500,"identity",b"error".to_vec()),2=>(200,"identity",b"{}".to_vec()),3=>(200,"identity",b"invalid".to_vec()),_=>(200,"gzip",bomb.clone())};
                socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nContent-Encoding: {encoding}\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let cat = Catalog::new(dir.path());
        let (a, b) = tokio::join!(
            cat.refresh_from(false, &address),
            cat.refresh_from(false, &address)
        );
        assert!(a.unwrap().error.is_none());
        assert!(b.unwrap().error.is_none());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let before = std::fs::read(dir.path().join("models-dev-index.json")).unwrap();
        for _ in 0..4 {
            assert!(cat
                .refresh_from(true, &address)
                .await
                .unwrap()
                .error
                .is_some());
            assert!(cat.price("fixture-model").is_some());
            assert_eq!(
                std::fs::read(dir.path().join("models-dev-index.json")).unwrap(),
                before
            );
        }
        task.await.unwrap();
    }

    #[tokio::test]
    async fn refresh_accepts_valid_gzip_response() {
        use std::io::Write;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/api.json", listener.local_addr().unwrap());
        let raw = br#"{"fixture":{"models":{"gzip-model":{"cost":{"input":3,"output":6}}}}}"#;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(raw).unwrap();
        let gzipped = encoder.finish().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let n = socket.read(&mut request).await.unwrap();
            let req = String::from_utf8_lossy(&request[..n]).to_ascii_lowercase();
            assert!(
                req.contains("accept-encoding: gzip"),
                "expected gzip accept-encoding header, got: {req}"
            );
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n",
                        gzipped.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            socket.write_all(&gzipped).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let cat = Catalog::new(dir.path());
        let view = cat.refresh_from(true, &address).await.unwrap();
        assert!(view.error.is_none());
        assert!(cat.price("gzip-model").is_some());
        task.await.unwrap();
    }
}
