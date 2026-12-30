//! Independent adapter for Sub2API's public price source (no provider credentials).
use super::{builtin_pricing, model::*};
use crate::storage::{self, Result};
use parking_lot::RwLock;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
pub(super) const SOURCE_URL: &str = "https://raw.githubusercontent.com/Wei-Shaw/model-price-repo/main/model_prices_and_context_window.json";
pub(super) const HASH_URL: &str = "https://raw.githubusercontent.com/Wei-Shaw/model-price-repo/main/model_prices_and_context_window.sha256";
const LIMIT: u64 = 8 * 1024 * 1024;
type Catalog = BTreeMap<String, Value>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMapping {
    pub client: String,
    pub provider: String,
    pub enabled: bool,
    pub match_on: String,
    pub from_model: String,
    pub to_model: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub auto_update: bool,
    pub selected: Option<BTreeSet<String>>,
    pub excluded: BTreeSet<String>,
    pub fixed: Catalog,
    pub aliases: BTreeMap<String, String>,
    pub provider_mappings: Vec<ProviderMapping>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            auto_update: true,
            selected: None,
            excluded: BTreeSet::new(),
            fixed: BTreeMap::new(),
            aliases: BTreeMap::new(),
            provider_mappings: Vec::new(),
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Cache {
    /// Shared, so that a flag changed beside a held snapshot copies a
    /// pointer and not the table.
    #[serde(with = "shared")]
    catalog: Arc<Catalog>,
    catalog_hash: String,
    hash: String,
    checked_at: Option<i64>,
    updated_at: Option<i64>,
}
/// The table as it is written, without the `Arc` around it.
mod shared {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;
    pub fn serialize<T: Serialize, S: Serializer>(v: &Arc<T>, to: S) -> Result<S::Ok, S::Error> {
        v.as_ref().serialize(to)
    }
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Arc<T>, D::Error> {
        T::deserialize(from).map(Arc::new)
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub config: Config,
    pub models: Catalog,
    pub version: String,
    pub source: &'static str,
    pub checked_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub error: Option<String>,
    pub syncing: bool,
    pub revision: String,
    /// History being priced anew, or how that ended last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reprice: Option<super::reprice::Progress>,
    /// The second source, which fills in what the first leaves out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models_dev: Option<crate::models_dev::View>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRow {
    pub model: String,
    pub name: Option<String>,
    pub source: String,
    pub matched_model: String,
    pub matched_by: String,
    pub data: Value,
}
#[derive(Serialize)]
pub struct SearchPage {
    pub rows: Vec<SearchRow>,
    pub total: usize,
}
#[derive(Clone)]
pub struct Quote {
    pub model: String,
    pub data: Option<Value>,
    pub version: String,
    pub source: String,
    pub multiplier: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceComparison {
    pub model: String,
    pub context: u64,
    pub reference_at: Option<i64>,
    pub fields: Vec<PriceDifference>,
    pub reason: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceDifference {
    pub field: String,
    pub wei_shaw: String,
    pub models_dev: String,
    pub deviation_percent: Option<String>,
    pub level: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub source: String,
    pub input_per_m: Option<String>,
    pub output_per_m: Option<String>,
    pub cache_read_per_m: Option<String>,
    pub deviation: bool,
}
fn difference(field: &str, wei: Decimal, reference: Decimal) -> PriceDifference {
    let ratio = (wei != Decimal::ZERO)
        .then(|| (reference - wei).abs().checked_div(wei))
        .flatten();
    let level = if wei == reference {
        "equal"
    } else if wei == Decimal::ZERO || reference == Decimal::ZERO {
        "zero_conflict"
    } else if ratio.is_some_and(|n| n >= Decimal::ONE) {
        "severe"
    } else if ratio.is_some_and(|n| n >= Decimal::new(25, 2)) {
        "deviation"
    } else {
        "close"
    };
    PriceDifference {
        field: field.into(),
        wei_shaw: wei.normalize().to_string(),
        models_dev: reference.normalize().to_string(),
        deviation_percent: (level != "zero_conflict")
            .then(|| ratio.unwrap_or_default().checked_mul(Decimal::from(100)))
            .flatten()
            .map(|n| n.normalize().to_string()),
        level: level.into(),
    }
}

struct LookupIndex {
    lower: std::collections::HashMap<String, Vec<String>>,
}
impl LookupIndex {
    fn build(fixed: &Catalog, catalog: &Catalog) -> Self {
        let mut lower: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::with_capacity(fixed.len() + catalog.len());
        // Preserve `fixed` before `catalog` so case-insensitive lookup keeps
        // user fixed-price priority while deduplicating identical exact keys.
        for key in fixed.keys().chain(catalog.keys()) {
            let entry = lower.entry(key.to_ascii_lowercase()).or_default();
            if !entry.iter().any(|existing| existing == key) {
                entry.push(key.clone());
            }
        }
        Self { lower }
    }
}
#[derive(Clone)]
struct Inner {
    cache: Cache,
    config: Config,
    error: Option<String>,
    config_error: Option<String>,
    syncing: bool,
    revision: String,
    generation: u64,
    lookup: Arc<std::sync::OnceLock<LookupIndex>>,
}
impl Inner {
    fn lookup_index(&self) -> &LookupIndex {
        self.lookup
            .get_or_init(|| LookupIndex::build(&self.config.fixed, &self.cache.catalog))
    }
    fn invalidate_lookup(&mut self) {
        self.lookup = Arc::new(std::sync::OnceLock::new());
    }
}
#[derive(Clone)]
pub struct Pricing {
    pub models_dev: crate::models_dev::Catalog,
    path: PathBuf,
    cache_path: PathBuf,
    state: Arc<RwLock<Arc<Inner>>>,
    sync: Arc<tokio::sync::Mutex<()>>,
    config_wake: Arc<tokio::sync::Notify>,
    reprice: Arc<RwLock<Option<super::reprice::Progress>>>,
}
fn validate(c: &Catalog) -> Result<()> {
    if c.len() > 30000 || c.is_empty() {
        return Err(failure("价格库为空或超过限制"));
    }
    for (id, v) in c {
        if id == "sample_spec" {
            continue;
        }
        if (id.is_empty()
            || id.len() > 256
            || id.contains("://")
            || id.starts_with('/')
            || id.chars().any(char::is_control))
            || !v.is_object()
        {
            return Err(failure("价格模型无效"));
        }
        for (k, n) in v.as_object().unwrap() {
            if (k.contains("cost") || k.ends_with("multiplier"))
                && !n.is_null()
                && (n.is_number() || n.is_string())
                && decimal(&number_text(n)).is_none()
            {
                return Err(failure("价格必须为非负数"));
            }
        }
    }
    Ok(())
}
fn catalog_hash(c: &Catalog) -> String {
    storage::digest(serde_json::to_string(c).unwrap_or_default().as_bytes())
}
fn price_basis(data: &Value) -> Value {
    Value::Object(
        data.as_object()
            .into_iter()
            .flatten()
            .filter(|(key, value)| {
                matches!(
                    key.as_str(),
                    "models_dev_cost" | "models_dev_fast_cost" | "models_dev_match" | "price_match"
                ) || (key.contains("cost")
                    || key.contains("threshold")
                    || key.ends_with("multiplier")
                    || key.as_str() == "mode")
                    && (value.is_number() || value.is_string() || value.is_boolean())
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}
/// Which of the models a request and its response name it is priced as.
pub(super) fn named<'a>(
    request: Option<&'a str>,
    response: Option<&'a str>,
    preference: &str,
) -> (Option<&'a str>, &'static str) {
    if response.is_some() && (preference != "request" || request.is_none()) {
        (response, "response")
    } else {
        (request, "request")
    }
}
/// Whether a card says what the tokens of its model cost: what goes in, and
/// what comes out of a model that puts out any.
fn complete(card: &Value) -> bool {
    let told = |key: &str| {
        card.get(key)
            .is_some_and(|v| decimal(&number_text(v)).is_some())
    };
    told("input_cost_per_token")
        && (told("output_cost_per_token")
            || matches!(card["mode"].as_str(), Some("embedding" | "rerank")))
}
fn number_text(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn valid_config(c: &Config) -> Result<()> {
    let mut keys = BTreeSet::new();
    if c.provider_mappings.len() > 4096
        || c.provider_mappings.iter().any(|rule| {
            // The platform a call is filed under: Antigravity's gateway
            // files its calls as `antigravity`.
            !matches!(
                rule.client.as_str(),
                "codex" | "claude" | "antigravity" | "grok" | "dsh" | "pi"
            ) || rule.provider.is_empty()
                || rule.provider.len() > 128
                || !rule
                    .provider
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
                || !matches!(rule.match_on.as_str(), "request" | "response")
                || model_id(Some(&rule.from_model)).is_none()
                || model_id(Some(&rule.to_model)).is_none()
                || !keys.insert((
                    &rule.client,
                    &rule.provider,
                    &rule.match_on,
                    &rule.from_model,
                ))
        })
    {
        return Err(failure("供应商计价映射无效或重复"));
    }
    if !c.fixed.is_empty() {
        validate(&c.fixed)?;
    }
    if c.aliases
        .iter()
        .any(|(a, b)| model_id(Some(a)).is_none() || model_id(Some(b)).is_none())
        || c.excluded
            .iter()
            .chain(c.selected.iter().flatten())
            .any(|m| model_id(Some(m)).is_none())
    {
        return Err(failure("价格选择无效"));
    }
    Ok(())
}
impl Pricing {
    pub fn new(dir: &Path) -> Result<Self> {
        let path = dir.join("pricing.json");
        let cache_path = dir.join("price-cache.json");
        let saved = storage::read_bounded(&path, LIMIT)?;
        let decoded = saved
            .as_deref()
            .map(serde_json::from_slice::<Config>)
            .transpose();
        let (config, config_error) = match decoded {
            Ok(Some(mut c)) => {
                c.provider_mappings.retain(|r| r.client != "agy");
                if valid_config(&c).is_ok() {
                    (c, None)
                } else {
                    (
                        Config::default(),
                        Some("定价文件无效，正在使用有效价格源".into()),
                    )
                }
            }
            Ok(None) => (Config::default(), None),
            _ => (
                Config::default(),
                Some("定价文件无效，正在使用有效价格源".into()),
            ),
        };
        let mut error = None;
        let cached = storage::read_bounded(&cache_path, LIMIT)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_slice::<Cache>(&v).ok())
            .filter(|v| validate(&v.catalog).is_ok());
        if cache_path.exists() && cached.is_none() {
            error = Some("价格缓存校验失败，正在使用初始价格库".into());
        }
        let cache = match cached {
            Some(cache) => cache,
            None => {
                let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(
                    &include_bytes!(concat!(env!("OUT_DIR"), "/usage-prices.json.gz"))[..],
                ));
                let seed_catalog: Catalog =
                    serde_json::from_reader(reader).map_err(|_| failure("初始价格库无效"))?;
                Cache {
                    catalog_hash: catalog_hash(&seed_catalog),
                    catalog: Arc::new(seed_catalog),
                    hash: include_str!("../../resources/usage-prices.sha256")
                        .trim()
                        .into(),
                    updated_at: chrono::DateTime::parse_from_rfc3339("2026-12-30T00:00:00Z")
                        .ok()
                        .map(|d| d.timestamp_millis()),
                    ..Cache::default()
                }
            }
        };
        Ok(Self {
            models_dev: crate::models_dev::Catalog::new(dir),
            path,
            cache_path,
            state: Arc::new(RwLock::new(Arc::new(Inner {
                cache,
                config,
                error,
                config_error,
                syncing: false,
                generation: 0,
                revision: storage::revision(saved.as_deref()),
                lookup: Arc::new(std::sync::OnceLock::new()),
            }))),
            sync: Arc::new(tokio::sync::Mutex::new(())),
            config_wake: Arc::new(tokio::sync::Notify::new()),
            reprice: Default::default(),
        })
    }
    #[cfg(feature = "desktop")]
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn frozen(&self) -> Self {
        Self {
            models_dev: self.models_dev.frozen(),
            path: self.path.clone(),
            cache_path: self.cache_path.clone(),
            state: Arc::new(RwLock::new(self.state.read().clone())),
            sync: Arc::new(tokio::sync::Mutex::new(())),
            config_wake: self.config_wake.clone(),
            reprice: self.reprice.clone(),
        }
    }
    pub fn view(&self) -> View {
        self.view_unlocked(&self.state.read())
    }
    /// Whether nothing but what came with Vela is known of the prices.
    pub(crate) fn bundled_only(&self) -> bool {
        !self.cache_path.exists()
    }
    pub(crate) fn auto_update_enabled(&self) -> bool {
        self.state.read().config.auto_update
    }
    pub(crate) fn config_wake(&self) -> Arc<tokio::sync::Notify> {
        self.config_wake.clone()
    }
    /// Tells one state of the prices from another: both sources, what comes
    /// with Vela and the user's settings.
    pub(super) fn stamp(&self) -> String {
        let s = self.state.read();
        format!(
            "{}:{}:{}:{}",
            builtin_pricing::VERSION,
            s.cache.catalog_hash,
            s.revision,
            self.models_dev.version().unwrap_or_default()
        )
    }
    /// These prices as they are now, with the settings `config`, which are
    /// not saved.
    pub(super) fn trying(&self, config: Config) -> Result<Self> {
        valid_config(&config)?;
        let trying = self.frozen();
        {
            let mut guard = trying.state.write();
            let s = Arc::make_mut(&mut guard);
            s.config = config;
            s.invalidate_lookup();
        }
        Ok(trying)
    }
    /// How far pricing history anew is, for whoever reads `view`.
    pub(super) fn told(&self, progress: super::reprice::Progress) {
        *self.reprice.write() = Some(progress);
    }
    pub(crate) fn sync_stamp(&self) -> (String, Option<i64>) {
        let s = self.state.read();
        (s.cache.hash.clone(), s.cache.checked_at)
    }
    pub fn configure(&self, c: Config, expected: &str) -> Result<View> {
        valid_config(&c)?;
        let mut guard = self.state.write();
        let s = Arc::make_mut(&mut guard);
        if s.revision != expected {
            return Err(failure("定价已变化，请重新读取后重试"));
        }
        let bytes = serde_json::to_vec_pretty(&c).map_err(|_| failure("定价无法保存"))?;
        storage::atomic_write_bounded(&self.path, &bytes, Some(expected), LIMIT)?;
        s.revision = storage::digest(&bytes);
        s.config = c;
        s.config_error = None;
        s.invalidate_lookup();
        drop(guard);
        self.config_wake.notify_waiters();
        Ok(self.view())
    }
    /// The prices of the models whose name has `query` in it, of all the
    /// sources list, or of those of `used` alone.
    pub fn search(
        &self,
        query: &str,
        used: Option<&BTreeSet<String>>,
        offset: usize,
        limit: usize,
    ) -> SearchPage {
        let frozen = self.frozen();
        let s = frozen.state.read();
        let names = match used {
            Some(used) => used.iter().map(|model| (model.clone(), None)).collect(),
            None => {
                let mut names = frozen.models_dev.pricing_names();
                for model in builtin_pricing::catalog()
                    .keys()
                    .chain(s.cache.catalog.keys())
                    .chain(s.config.fixed.keys())
                {
                    if model != "sample_spec" {
                        names.entry(model.clone()).or_insert(None);
                    }
                }
                names
            }
        };
        let normalize = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let query = normalize(query);
        let mut matched_aliases = BTreeSet::new();
        if !query.is_empty() {
            for (alias, model) in builtin_pricing::aliases()
                .iter()
                .chain(s.config.aliases.iter())
            {
                if normalize(alias).contains(&query) {
                    matched_aliases.insert(model.clone());
                    if let Some(model) = builtin_pricing::canonical(model) {
                        matched_aliases.insert(model);
                    }
                }
            }
        }
        drop(s);
        let mut rows = Vec::new();
        let mut total = 0;
        let at = now();
        for (model, name) in names {
            if !query.is_empty()
                && !normalize(&model).contains(&query)
                && !name.as_ref().is_some_and(|n| normalize(n).contains(&query))
                && !matched_aliases.contains(&model)
            {
                continue;
            }
            let quote = frozen.quote_at(Some(&model), at);
            let Some(mut data) = quote.data else {
                continue;
            };
            let matched_by = data["price_match"]["matchedBy"]
                .as_str()
                .or_else(|| data["models_dev_match"]["matchedBy"].as_str())
                .unwrap_or("exact")
                .to_owned();
            let matched_model = data["models_dev_match"]["model"]
                .as_str()
                .unwrap_or(&quote.model)
                .to_owned();
            if quote.source == "models.dev" {
                let Some(rates) = crate::models_dev::listed(&data) else {
                    continue;
                };
                data = rates;
            }
            if data.get("input_cost_per_token").is_none()
                && data.get("output_cost_per_token").is_none()
            {
                continue;
            }
            // What a card leaves out is charged as this.
            for (key, other) in [
                ("cache_read_input_token_cost", "input_cost_per_token"),
                ("cache_creation_input_token_cost", "input_cost_per_token"),
                (
                    "cache_creation_input_token_cost_above_1hr",
                    "cache_creation_input_token_cost",
                ),
            ] {
                if data[key].is_null() && !data[other].is_null() {
                    data[key] = data[other].clone();
                }
            }
            if total >= offset && rows.len() < limit.min(100) {
                rows.push(SearchRow {
                    model,
                    name,
                    source: quote.source,
                    matched_model,
                    matched_by,
                    data,
                });
            }
            total += 1;
        }
        SearchPage { rows, total }
    }
    pub fn reload(&self) -> Result<View> {
        let bytes = storage::read_bounded(&self.path, LIMIT)?;
        let mut guard = self.state.write();
        let s = Arc::make_mut(&mut guard);
        let config = match bytes.as_deref() {
            Some(bytes) => serde_json::from_slice::<Config>(bytes)
                .map_err(|_| failure("定价文件无效，已保留当前价格"))?,
            None if s.revision == "missing" => s.config.clone(),
            None => {
                // Preserve the loaded overrides, while allowing a subsequent save
                // to recreate the externally deleted optional configuration.
                s.revision = "missing".into();
                return Err(failure("自定义定价文件已删除，当前价格已保留，可重新保存"));
            }
        };
        valid_config(&config)?;
        s.config = config;
        s.revision = storage::revision(bytes.as_deref());
        s.config_error = None;
        s.invalidate_lookup();
        drop(guard);
        Ok(self.view())
    }
    pub fn quote(&self, model: Option<&str>) -> Quote {
        self.quote_at(model, now())
    }
    /// The price of `model` at `at`. A name without one is tried again without
    /// what it ends with that is no part of the model (`shorter`), unless the
    /// user wants the model not priced under any of the names it goes by.
    pub fn quote_at(&self, model: Option<&str>, at: i64) -> Quote {
        self.look(model, at).0
    }
    /// Whether the user wants `model` not priced, by any of its names.
    pub(super) fn declines(&self, model: &str) -> bool {
        self.look(Some(model), now()).1
    }
    /// The names of the models `model` may be priced as: its own, the one its
    /// price is listed under, and those the user has a provider's go by.
    pub(super) fn goes_by(&self, model: &str) -> Vec<String> {
        let mut names = vec![model.to_owned()];
        names.extend(
            self.state
                .read()
                .config
                .provider_mappings
                .iter()
                .filter(|rule| rule.enabled && rule.from_model == model)
                .map(|rule| rule.to_model.clone()),
        );
        let listed: Vec<_> = names
            .iter()
            .map(|name| self.quote(Some(name)).model)
            .collect();
        names.extend(listed);
        names
    }
    fn look(&self, model: Option<&str>, at: i64) -> (Quote, bool) {
        let s = self.state.read();
        let original = model.unwrap_or("");
        // A card that says too little to price anything leaves it to the rest
        // of the name, as it does to an alias.
        let prices = |quote: &Quote| {
            let card = quote.data.as_ref();
            card.is_some_and(|card| quote.source == "models.dev" || complete(card))
        };
        let (quote, mut declined) = self.listed(&s, original, at);
        if prices(&quote) {
            return (quote, false);
        }
        let mut name = original;
        let mut tier = None;
        while !declined {
            let Some((rest, served)) = builtin_pricing::shorter(name) else {
                break;
            };
            name = rest;
            tier = tier.or(served);
            let mut found;
            (found, declined) = self.listed(&s, name, at);
            let known = prices(&found);
            if let Some(data) = found.data.as_mut().filter(|_| known) {
                data["price_match"] = serde_json::json!({"matchedBy":"suffix","model":found.model});
                if let Some(tier) = tier {
                    data["price_match"]["tier"] = tier.into();
                }
                return (found, false);
            }
        }
        (quote, declined)
    }
    /// The price `original` has by the names the sources and the user know it
    /// by, and whether the user wants the model not priced.
    fn listed(&self, s: &Inner, original: &str, at: i64) -> (Quote, bool) {
        let known = |id: &str| s.config.fixed.get(id).or_else(|| s.cache.catalog.get(id));
        // A name whose card says too little to price anything goes by the
        // user's alias as one without a card does.
        let requested = if known(original).is_some_and(complete) {
            original
        } else {
            s.config
                .aliases
                .get(original)
                .map(String::as_str)
                .unwrap_or(original)
        };
        let mut canonical = requested.to_owned();
        let mut matched_by = if requested == original {
            "exact"
        } else {
            "user_alias"
        };
        if known(&canonical).is_none() {
            let index = s.lookup_index();
            let names = crate::models_dev::names(requested, true);
            let mut matches: BTreeSet<&str> = BTreeSet::new();
            for candidate in &names {
                if let Some(keys) = index.lower.get(candidate) {
                    for key in keys {
                        matches.insert(key.as_str());
                    }
                }
            }
            if matches.len() == 1 {
                canonical = (*matches.iter().next().expect("single match")).to_owned();
                if matched_by == "exact" {
                    matched_by = "normalized";
                }
            } else if let Some(known) = builtin_pricing::canonical_with(requested, |base| {
                index
                    .lower
                    .get(&base.to_ascii_lowercase())
                    .and_then(|keys| keys.first())
                    .cloned()
                    .or_else(|| {
                        // The bundled tariffs keep their place ahead of models.dev.
                        (builtin_pricing::canonical(base).is_none()
                            && self.models_dev.price(base).is_some())
                        .then(|| base.to_owned())
                    })
            }) {
                canonical = if known == "gpt-5.3-codex"
                    && requested.to_ascii_lowercase().contains("-spark")
                    && (s.cache.catalog.contains_key("gpt-5.1-codex")
                        || s.config.fixed.contains_key("gpt-5.1-codex"))
                {
                    "gpt-5.1-codex".into()
                } else {
                    known
                };
                if matched_by == "exact" && canonical != requested {
                    matched_by = "known_alias";
                }
            }
        }
        let excluded = [original, requested, canonical.as_str()]
            .iter()
            .any(|name| s.config.excluded.contains(*name));
        let chosen = s
            .config
            .selected
            .as_ref()
            .is_none_or(|v| v.contains(&canonical));
        let fixed = s.config.fixed.get(&canonical);
        let card = s
            .cache
            .catalog
            .get(&canonical)
            .map(|card| (card, "sub2api", s.cache.hash.clone()))
            .or_else(|| {
                builtin_pricing::catalog()
                    .get(&canonical)
                    .map(|card| (card, "sub2api_builtin", builtin_pricing::VERSION.into()))
            });
        let quote = |data, version, source: &str| Quote {
            model: canonical.clone(),
            data,
            version,
            source: source.into(),
            multiplier: "1".into(),
        };
        let own = fixed.map(|card| (card, "fixed", storage::digest(card.to_string().as_bytes())));
        let left_out = excluded || own.is_none() && card.is_some() && !chosen;
        let listed = own.or(card.filter(|_| chosen));
        let Some((card, source, version)) = listed.filter(|_| !excluded) else {
            // What the user leaves out of one source is left out of both. A
            // model none of them lists is not one the user left out.
            let other = self.models_dev.price(&canonical);
            let declined = left_out
                || other.as_ref().is_some_and(|(card, _)| {
                    !chosen
                        || card["models_dev_match"]["model"]
                            .as_str()
                            .is_some_and(|m| s.config.excluded.contains(m))
                });
            return match other.filter(|_| !declined) {
                Some((card, version)) => (quote(Some(card), version, "models.dev"), false),
                None => (quote(None, s.cache.hash.clone(), "sub2api"), declined),
            };
        };
        let mut data = card.clone();
        builtin_pricing::complete(&canonical, &mut data, source == "fixed", || {
            let (card, _) = self.models_dev.price(&canonical)?;
            Some(crate::models_dev::rates(&card, 0, false)?.0)
        });
        if source != "fixed" {
            builtin_pricing::apply(&canonical, &mut data, at);
        }
        if matched_by != "exact" {
            data["price_match"] = serde_json::json!({"matchedBy":matched_by,"model":canonical});
        }
        (quote(Some(data), version, source), false)
    }
    pub fn reference(&self, model: &str, source: Option<&str>) -> Option<Reference> {
        let quote = self.quote(Some(model));
        if quote.data.is_none() {
            let state = self.state.read();
            if state.config.excluded.contains(model)
                || state.config.excluded.contains(&quote.model)
                || state
                    .config
                    .selected
                    .as_ref()
                    .is_some_and(|v| !v.contains(&quote.model))
            {
                return None;
            }
        }
        let (data, price_source) = if quote.source == "models.dev" || quote.data.is_none() {
            let (card, _) = self.models_dev.price_from(model, source)?;
            // An excluded models.dev row gives no reference under any name, as in `quote_at`.
            if card["models_dev_match"]["model"]
                .as_str()
                .is_some_and(|m| self.state.read().config.excluded.contains(m))
            {
                return None;
            }
            (card, "models.dev".to_owned())
        } else {
            (quote.data?, quote.source)
        };
        let data = if price_source == "models.dev" {
            crate::models_dev::rates(&data, 0, false)?.0
        } else {
            data
        };
        let per_m = |key| {
            unit_rate(&data, key, 0, "").and_then(|(_, value, _)| {
                value
                    .checked_mul(Decimal::from(1_000_000))
                    .map(|v| v.normalize().to_string())
            })
        };
        Some(Reference {
            source: price_source,
            input_per_m: per_m("input_cost_per_token"),
            output_per_m: per_m("output_cost_per_token"),
            cache_read_per_m: per_m("cache_read_input_token_cost"),
            deviation: self
                .compare_from(model, 0, source)
                .fields
                .iter()
                .any(|v| matches!(v.level.as_str(), "deviation" | "severe" | "zero_conflict")),
        })
    }
    pub fn compare(&self, model: &str, context: u64) -> PriceComparison {
        self.compare_from(model, context, None)
    }
    fn compare_from(&self, model: &str, context: u64, source: Option<&str>) -> PriceComparison {
        let mut result = PriceComparison {
            model: model.into(),
            context,
            reference_at: self.models_dev.view().updated_at,
            fields: vec![],
            reason: Some("当前参考：来源、模型或价格阶梯缺少可比依据".into()),
        };
        let quote = self.quote(Some(model));
        if quote.source == "models.dev" {
            return result;
        }
        let Some(wei) = quote.data else {
            return result;
        };
        let provider = wei["litellm_provider"].as_str();
        let qualified = provider.map(|provider| format!("{provider}/{}", quote.model));
        let Some((data, _)) = self
            .models_dev
            .price_from(&quote.model, source.or(qualified.as_deref()))
        else {
            return result;
        };
        if source.is_none()
            && provider.is_some_and(|provider| {
                data["models_dev_match"]["providers"] != serde_json::json!([provider])
            })
        {
            return result;
        }
        let Some((rates, threshold)) = crate::models_dev::rates(&data, context, false) else {
            return result;
        };
        for (field, key) in [
            ("input", "input_cost_per_token"),
            ("output", "output_cost_per_token"),
            ("cache_read", "cache_read_input_token_cost"),
            ("cache_write", "cache_creation_input_token_cost"),
        ] {
            let Some((_, price, wei_threshold)) = unit_rate(&wei, key, context, "") else {
                continue;
            };
            let Some(reference) = rates.get(key).and_then(|v| decimal(&number_text(v))) else {
                continue;
            };
            if threshold != wei_threshold {
                continue;
            }
            result.fields.push(difference(field, price, reference));
        }
        if !result.fields.is_empty() {
            result.reason = None;
        }
        result
    }
    pub fn resolve(
        &self,
        client: &str,
        provider: Option<&str>,
        request: Option<&str>,
        response: Option<&str>,
        preference: &str,
    ) -> (Option<String>, String, Option<String>) {
        let s = self.state.read();
        // Response-specific rules take precedence over request rules. A rule is
        // explicit user knowledge, never an inference about hidden upstream models.
        for match_on in ["response", "request"] {
            let visible = if match_on == "response" {
                response
            } else {
                request
            };
            if let Some(rule) = s.config.provider_mappings.iter().find(|rule| {
                rule.enabled
                    && rule.client == client
                    && Some(rule.provider.as_str()) == provider
                    && rule.match_on == match_on
                    && Some(rule.from_model.as_str()) == visible
            }) {
                return (
                    Some(rule.to_model.clone()),
                    "provider_mapping".into(),
                    Some(storage::digest(
                        serde_json::to_vec(rule).unwrap_or_default().as_slice(),
                    )),
                );
            }
        }
        let (model, basis) = named(request, response, preference);
        (model.map(str::to_owned), basis.into(), None)
    }
    pub(super) async fn sync_only(&self, force: bool, source: &str, hash_url: &str) -> Result<()> {
        let generation = self.state.read().generation;
        let _guard = self.sync.lock().await;
        if self.state.read().generation != generation {
            return Ok(());
        }
        {
            let s = self.state.read();
            if !force
                && (!s.config.auto_update
                    || s.cache.checked_at.is_some_and(|t| now() - t < 600_000))
            {
                return Ok(());
            }
        }
        Arc::make_mut(&mut self.state.write()).syncing = true;
        let result = self.download(source, hash_url, force).await;
        {
            let mut guard = self.state.write();
            let s = Arc::make_mut(&mut guard);
            s.syncing = false;
            s.generation = s.generation.wrapping_add(1);
            s.cache.checked_at = Some(now());
            match &result {
                Ok(()) => s.error = None,
                Err(e) => s.error = Some(e.message.clone()),
            };
        }
        result
    }
    #[cfg(test)]
    pub(super) async fn update_from(
        &self,
        force: bool,
        source: &str,
        hash_url: &str,
    ) -> Result<View> {
        self.sync_only(force, source, hash_url)
            .await
            .map(|_| self.view())
    }
    fn view_unlocked(&self, s: &Inner) -> View {
        let mut models = builtin_pricing::catalog().clone();
        models.extend(s.cache.catalog.as_ref().clone());
        models.extend(s.config.fixed.clone());
        models.remove("sample_spec");
        View {
            config: s.config.clone(),
            models,
            version: s.cache.hash.clone(),
            source: "Sub2API · Wei-Shaw/model-price-repo",
            checked_at: s.cache.checked_at,
            updated_at: s.cache.updated_at,
            error: s.config_error.clone().or_else(|| s.error.clone()),
            syncing: s.syncing,
            revision: s.revision.clone(),
            reprice: self.reprice.read().clone(),
            models_dev: Some(self.models_dev.view()),
        }
    }
    async fn download(&self, source: &str, hash_url: &str, force: bool) -> Result<()> {
        let client = crate::download::direct_client(10, Some(20), "")
            .map_err(|_| failure("价格连接初始化失败"))?;
        let (oldhash, old_catalog_hash) = {
            let s = self.state.read();
            (s.cache.hash.clone(), s.cache.catalog_hash.clone())
        };
        let hash_body = fetch(&client, hash_url, 1024).await?;
        let hash = String::from_utf8(hash_body).map_err(|_| failure("价格校验码无效"))?;
        let mut hash = hash
            .split_whitespace()
            .next()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| failure("价格校验码无效"))?
            .to_ascii_lowercase();
        if !force && hash == oldhash && self.cache_path.exists() {
            Arc::make_mut(&mut self.state.write()).cache.checked_at = Some(now());
            return Ok(());
        }
        let mut body = fetch(&client, source, LIMIT).await?;
        let mut cache = self.state.read().cache.clone();
        if storage::digest(&body) != hash {
            // The two public objects may be published at slightly different times.
            // Retry the pair once; never install unverified data.
            let retry = fetch(&client, hash_url, 1024).await?;
            hash = String::from_utf8(retry)
                .ok()
                .and_then(|s| s.split_whitespace().next().map(str::to_owned))
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| failure("价格校验码无效"))?
                .to_ascii_lowercase();
            body = fetch(&client, source, LIMIT).await?;
            if storage::digest(&body) != hash {
                return Err(failure("价格哈希不匹配，已保留上次有效数据"));
            }
        }
        let catalog: Catalog =
            serde_json::from_slice(&body).map_err(|_| failure("价格数据无效"))?;
        validate(&catalog)?;
        let next_catalog_hash = catalog_hash(&catalog);
        if cache.catalog_hash != next_catalog_hash {
            cache.catalog_hash = next_catalog_hash;
            cache.catalog = Arc::new(catalog);
            cache.updated_at = Some(now());
        }
        cache.hash = hash;
        cache.checked_at = Some(now());
        if cache.catalog_hash != old_catalog_hash || !self.cache_path.exists() {
            let bytes = serde_json::to_vec(&cache).map_err(|_| failure("价格缓存保存失败"))?;
            storage::atomic_write_bounded(&self.cache_path, &bytes, None, LIMIT)?;
        }
        {
            let mut guard = self.state.write();
            let s = Arc::make_mut(&mut guard);
            s.cache = cache;
            s.invalidate_lookup();
        }
        Ok(())
    }
}
async fn fetch(client: &reqwest::Client, url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut r = client
        .get(url)
        .send()
        .await
        .map_err(|_| failure("价格更新连接失败，正在使用缓存"))?;
    if r.status().as_u16() != 200 {
        return Err(failure("价格源暂不可用，正在使用缓存"));
    }
    crate::download::body(&mut r, limit, "价格下载中断", "价格响应超过限制")
        .await
        .map_err(failure)
}
/// Calculate cache-read savings from the unit rates saved with each bill.
/// Never mix the current catalog or multiplier with a historical bill.
pub(super) fn cache_savings_rates(
    rates: &BTreeMap<String, String>,
    multiplier: &str,
) -> Option<(Decimal, Decimal)> {
    let rate = |name: &str| {
        rates
            .iter()
            .find(|(key, _)| key.starts_with(name))
            .and_then(|(_, value)| decimal(value))
    };
    Some((
        rate("input_cost_per_token")?.checked_sub(rate("cache_read_input_token_cost")?)?,
        decimal(multiplier)?,
    ))
}

pub(super) fn cache_savings(
    (difference, multiplier): (Decimal, Decimal),
    cached: u64,
) -> Option<Decimal> {
    difference
        .checked_mul(Decimal::from(cached))?
        .checked_mul(multiplier)
        .map(|value| value.max(Decimal::ZERO))
}

impl Quote {
    pub fn million_rates(&self) -> Option<[String; 5]> {
        let original = self.data.as_ref()?;
        if original["mode"].as_str().is_some_and(|s| {
            matches!(
                s,
                "video_generation" | "audio_transcription" | "image_generation"
            )
        }) {
            return None;
        }
        let converted = if self.source == "models.dev" {
            Some(crate::models_dev::rates(original, 0, false)?)
        } else {
            None
        };
        let data = converted.as_ref().map(|(data, _)| data).unwrap_or(original);
        let per_million = |name: &str| -> Option<Decimal> {
            let (_, rate, _) = unit_rate(data, name, 0, "")?;
            rate.checked_mul(Decimal::from(1_000_000))
        };
        let input = per_million("input_cost_per_token")?;
        let output = per_million("output_cost_per_token")?;
        let cache_read = per_million("cache_read_input_token_cost").unwrap_or(input);
        let cache_write_5m = per_million("cache_creation_input_token_cost").unwrap_or(input);
        let cache_write_1h =
            per_million("cache_creation_input_token_cost_above_1hr").unwrap_or(cache_write_5m);
        Some(
            [input, output, cache_read, cache_write_5m, cache_write_1h]
                .map(|v| v.normalize().to_string()),
        )
    }
    pub fn calculate(&self, t: &Tokens, tier: Option<&str>) -> Option<PriceSnapshot> {
        let original = self.data.as_ref()?;
        let mut tier = tier.unwrap_or("default").trim().to_ascii_lowercase();
        if matches!(tier.as_str(), "default" | "standard" | "auto") {
            // The name it was served under may tell the tier.
            if let Some(served) = original["price_match"]["tier"].as_str() {
                tier = served.into();
            }
        }
        let context = t
            .input?
            .saturating_add(t.cache_read.unwrap_or(0))
            .saturating_add(t.cache_write.unwrap_or(0));
        let converted = if self.source == "models.dev" {
            Some(crate::models_dev::rates(original, context, tier == "fast")?)
        } else {
            None
        };
        let data = converted.as_ref().map(|(data, _)| data).unwrap_or(original);
        let suffix = match tier.as_str() {
            "default" | "standard" | "auto" => "",
            "batch" => "_batches",
            "flex" => "_flex",
            "priority" => "_priority",
            "ultrafast" => "_ultrafast",
            "fast" => "_fast",
            _ => return None,
        };
        let standard = self.source != "models.dev";
        let explicit_priority = standard
            && matches!(tier.as_str(), "fast" | "priority")
            && data.get("fast_multiplier").is_none()
            && [
                "input_cost_per_token_priority",
                "output_cost_per_token_priority",
                "cache_read_input_token_cost_priority",
                "cache_creation_input_token_cost_priority",
            ]
            .iter()
            .any(|key| {
                data.get(*key)
                    .and_then(|v| decimal(&number_text(v)))
                    .is_some_and(|n| n > Decimal::ZERO)
            });
        let tier_factor = if standard && !explicit_priority {
            let field = match tier.as_str() {
                "fast" | "priority" => "fast_multiplier",
                "flex" => "flex_multiplier",
                "ultrafast" => "ultrafast_multiplier",
                _ => "",
            };
            data.get(field)
                .and_then(|v| decimal(&number_text(v)))
                .unwrap_or_else(|| match tier.as_str() {
                    "fast" | "priority" | "ultrafast" => Decimal::from(2),
                    "flex" => Decimal::new(5, 1),
                    _ => Decimal::ONE,
                })
        } else {
            Decimal::ONE
        };
        let mut rates = BTreeMap::new();
        let mut cost = Decimal::ZERO;
        let mut charge = |name: &str, count: u64| -> Option<()> {
            if count == 0 {
                return Some(());
            }
            let selected_suffix = if explicit_priority {
                "_priority"
            } else {
                suffix
            };
            let listed = |name: &str| {
                unit_rate(data, name, context, selected_suffix).or_else(|| {
                    standard
                        .then(|| unit_rate(data, name, context, ""))
                        .flatten()
                })
            };
            let (key, rate, _) = listed(name).or_else(|| {
                let other = match name {
                    // Without a price of its own a cached token is an input
                    // token, and one kept for an hour one kept at all.
                    "cache_creation_input_token_cost_above_1hr" => {
                        listed("cache_creation_input_token_cost")
                            .or_else(|| listed("input_cost_per_token"))
                    }
                    "cache_read_input_token_cost" | "cache_creation_input_token_cost" => {
                        listed("input_cost_per_token")
                    }
                    // Known Token tariffs use the text rate when the upstream card
                    // has no separate image Token rate. Explicit zero stays zero.
                    "input_cost_per_image_token" | "output_cost_per_image_token"
                        if standard && builtin_pricing::canonical(&self.model).is_some() =>
                    {
                        return listed(&name.replace("_image_token", "_token"));
                    }
                    _ => None,
                };
                other.map(|(key, rate, band)| {
                    let suffix = if key.ends_with(selected_suffix) {
                        selected_suffix
                    } else {
                        ""
                    };
                    (format!("{name}{suffix}"), rate, band)
                })
            })?;
            let explicit = key.ends_with(selected_suffix) && !selected_suffix.is_empty();
            let rate = if explicit || explicit_priority {
                rate
            } else {
                rate.checked_mul(tier_factor)?
            };
            rates.insert(key, rate.to_string());
            cost = cost.checked_add(rate.checked_mul(Decimal::from(count))?)?;
            Some(())
        };
        let fresh = t.input?;
        let output = t.output?;
        // Media token counts are subsets of protocol input/output, never additional tokens.
        charge(
            "input_cost_per_token",
            fresh
                .checked_sub(t.image_input.unwrap_or(0))?
                .checked_sub(t.audio_input.unwrap_or(0))?,
        )?;
        charge(
            "output_cost_per_token",
            output
                .checked_sub(t.image_output.unwrap_or(0))?
                .checked_sub(t.audio_output.unwrap_or(0))?,
        )?;
        charge("input_cost_per_image_token", t.image_input.unwrap_or(0))?;
        charge("output_cost_per_image_token", t.image_output.unwrap_or(0))?;
        charge("input_cost_per_audio_token", t.audio_input.unwrap_or(0))?;
        charge("output_cost_per_audio_token", t.audio_output.unwrap_or(0))?;
        let cached = t.cache_read.unwrap_or(0);
        let image_cached = t.image_cache_read.unwrap_or(0).min(cached);
        if data.get("cache_read_input_image_token_cost").is_some() {
            charge("cache_read_input_token_cost", cached - image_cached)?;
            charge("cache_read_input_image_token_cost", image_cached)?;
        } else {
            charge("cache_read_input_token_cost", cached)?;
        }
        let short_rate = data
            .get("cache_creation_input_token_cost")
            .and_then(|v| decimal(&number_text(v)));
        let long_rate = data
            .get("cache_creation_input_token_cost_above_1hr")
            .and_then(|v| decimal(&number_text(v)));
        let breakdown = long_rate
            .is_some_and(|long| self.source == "fixed" || long > short_rate.unwrap_or_default());
        if standard && !breakdown {
            charge(
                "cache_creation_input_token_cost",
                t.cache_write.unwrap_or(0),
            )?;
        } else {
            let aggregate = t.cache_write.unwrap_or(0);
            let mut short = t.cache_write_5m.unwrap_or(0);
            let mut long = t.cache_write_1h.unwrap_or(0);
            let sum = short.saturating_add(long);
            if aggregate > 0 && sum > aggregate {
                // Sub2API caps contradictory TTL details at the positive total,
                // rounding the 5m share and assigning the remainder to 1h.
                short = ((u128::from(aggregate) * u128::from(short) + u128::from(sum) / 2)
                    / u128::from(sum)) as u64;
                long = aggregate - short;
            } else if sum == 0 {
                short = aggregate;
            }
            charge("cache_creation_input_token_cost_above_1hr", long)?;
            charge("cache_creation_input_token_cost", short)?;
        }
        if data["mode"]
            .as_str()
            .is_some_and(|s| matches!(s, "video_generation" | "audio_transcription"))
            || (data["mode"].as_str() == Some("image_generation") && t.image_output.is_none())
        {
            return None;
        }
        cost = cost.checked_mul(decimal(&self.multiplier)?)?;
        Some(PriceSnapshot {
            version: self.version.clone(),
            source: self.source.clone(),
            model: self.model.clone(),
            multiplier: self.multiplier.clone(),
            rates,
            cost: cost.normalize().to_string(),
            basis: Some({
                let mut basis = price_basis(original);
                basis["billing_engine"] = Value::String(builtin_pricing::VERSION.into());
                if let Some((_, threshold)) = &converted {
                    basis["models_dev_context_threshold"] = serde_json::json!(threshold);
                }
                basis
            }),
        })
    }
}

fn unit_rate(
    data: &Value,
    name: &str,
    context: u64,
    suffix: &str,
) -> Option<(String, Decimal, Option<u64>)> {
    let mut key = format!("{name}{suffix}");
    let mut band = None;
    let prefix = format!("{name}_above_");
    let ending = format!("k_tokens{suffix}");
    for candidate in data.as_object()?.keys() {
        if let Some(threshold) = candidate
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(&ending))
            .and_then(|n| n.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(1000))
        {
            if context > threshold && band.is_none_or(|old| threshold > old) {
                key = candidate.clone();
                band = Some(threshold);
            }
        }
    }
    let mut rate = decimal(&number_text(data.get(&key)?))?;
    if let Some(threshold) = data["long_context_input_token_threshold"].as_u64() {
        let reached = if data["long_context_threshold_inclusive"]
            .as_bool()
            .unwrap_or(false)
        {
            context >= threshold
        } else {
            context > threshold
        };
        if reached && band.is_none() {
            let multiplier = match name {
                "input_cost_per_token" => Some("long_context_input_cost_multiplier"),
                "output_cost_per_token" => Some("long_context_output_cost_multiplier"),
                "cache_read_input_token_cost"
                | "cache_creation_input_token_cost"
                | "cache_creation_input_token_cost_above_1hr" => {
                    Some("long_context_input_cost_multiplier")
                }
                _ => None,
            };
            if let Some(v) = multiplier.and_then(|k| data.get(k)) {
                let multiplier = decimal(&number_text(v))?;
                rate = rate.checked_mul(if multiplier > Decimal::ZERO {
                    multiplier
                } else {
                    Decimal::ONE
                })?;
                band = Some(threshold);
            }
        }
    }
    Some((key, rate, band))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn deviations_include_boundaries_and_zero_conflicts() {
        for (a, b, level, percent) in [
            (4, 5, "deviation", Some("25")),
            (4, 8, "severe", Some("100")),
            (0, 0, "equal", Some("0")),
            (0, 1, "zero_conflict", None),
            (1, 0, "zero_conflict", None),
        ] {
            let difference = difference("input", Decimal::from(a), Decimal::from(b));
            assert_eq!(difference.level, level);
            assert_eq!(difference.deviation_percent.as_deref(), percent);
        }
    }
    #[test]
    fn a_flag_changed_beside_a_held_snapshot_shares_the_price_table() {
        let dir = tempfile::tempdir().unwrap();
        let p = Pricing::new(dir.path()).unwrap();
        let held = p.frozen();
        // As `sync_only` marks a check under way while an attempt holds its snapshot.
        Arc::make_mut(&mut p.state.write()).syncing = true;
        assert!(p.view().syncing && !held.view().syncing);
        assert!(Arc::ptr_eq(
            &p.state.read().cache.catalog,
            &held.state.read().cache.catalog
        ));
    }
    #[test]
    fn fallback_respects_exclusions_partial_primary_tariffs_ttl_and_fast() {
        let dir = tempfile::tempdir().unwrap();
        let public = json!({"schema":1,"updated_at":1,"providers":{"fixture":{"name":"Fixture","models":{"model":{"cost":{"input":1,"output":2,"cache_write":3}},"primary":{"cost":{"input":1,"output":2}},"unpriced":{"cost":{"input":1,"output":2}}}}}});
        std::fs::write(dir.path().join("models-dev-index.json"), public.to_string()).unwrap();
        let p = Pricing::new(dir.path()).unwrap();
        let tokens = Tokens {
            input: Some(10),
            output: Some(20),
            reasoning: Some(15),
            ..Tokens::default()
        };
        let quote = p.quote(Some("model"));
        assert_eq!(quote.source, "models.dev");
        let price = quote.calculate(&tokens, None).unwrap();
        assert_eq!(price.cost, "0.00005");
        assert!(quote.calculate(&tokens, Some("fast")).is_none());
        // What is kept for an hour costs what is kept at all, where no more
        // is said of it.
        let kept = Tokens {
            cache_write: Some(2),
            cache_write_1h: Some(2),
            ..tokens.clone()
        };
        assert_eq!(quote.calculate(&kept, None).unwrap().cost, "0.000056");
        {
            let mut state = p.state.write();
            let s = Arc::make_mut(&mut state);
            s.config.excluded.insert("model".into());
            let catalog = Arc::make_mut(&mut s.cache.catalog);
            catalog.insert("primary".into(), json!({"input_cost_per_token":"0.1"}));
            catalog.insert(
                "claude-opus-4-6".into(),
                json!({"input_cost_per_token":"0.1","output_cost_per_token":"0.2"}),
            );
        }
        assert!(p.quote(Some("model")).data.is_none());
        assert!(p.quote(Some("fixture/model")).data.is_none());
        // A name that only reaches the excluded row by normalization has no reference either.
        assert!(p.quote(Some("relay-model")).data.is_none());
        assert!(p.reference("relay-model", None).is_none());
        assert_eq!(
            p.reference("relay-unpriced", None).unwrap().source,
            "models.dev"
        );
        assert!(p.quote(Some("primary")).calculate(&tokens, None).is_none());
        assert_eq!(
            p.quote(Some("relay-claude-opus-4-6(high)")).model,
            "claude-opus-4-6"
        );
        assert!(p.quote(Some("relay-claude-opus-4-6:free")).data.is_none());
    }
    /// Prices with `cards` in the table as well.
    fn listing(dir: &Path, cards: Value) -> Pricing {
        let p = Pricing::new(dir).unwrap();
        {
            let mut guard = p.state.write();
            let s = Arc::make_mut(&mut guard);
            for (model, card) in cards.as_object().unwrap() {
                Arc::make_mut(&mut s.cache.catalog).insert(model.clone(), card.clone());
            }
            s.invalidate_lookup();
        }
        p
    }
    /// The settings with `change` made to them.
    fn set(p: &Pricing, change: impl FnOnce(&mut Config)) {
        let mut view = p.view();
        change(&mut view.config);
        p.configure(view.config, &view.revision).unwrap();
    }
    /// A thousand tokens in and a hundred out, by the price of `model`.
    fn cost(p: &Pricing, model: &str) -> Option<String> {
        let tokens = Tokens {
            input: Some(1000),
            output: Some(100),
            ..Tokens::default()
        };
        Some(p.quote(Some(model)).calculate(&tokens, None)?.cost)
    }
    #[test]
    fn a_name_without_a_price_is_looked_up_without_its_date_effort_and_tier() {
        let dir = tempfile::tempdir().unwrap();
        let card =
            |input: &str| json!({"input_cost_per_token":input,"output_cost_per_token":"0.01"});
        let p = listing(
            dir.path(),
            json!({
                "fixture-nova":card("0.001"),"fixture-nova-mini-fast":card("0.004"),"grok-9.9":card("0.001"),
                "fixture-nova-max":{"mode":"chat","max_tokens":1000}
            }),
        );
        for (model, expected) in [
            ("fixture-nova-2026-08-13", "2"),
            ("vendor/Fixture-Nova-1017-high", "2"),
            ("fixture-nova:thinking", "2"),
            // Nor is a card a price that tells none.
            ("fixture-nova-max", "2"),
            // The tier is part of the price still.
            ("vendor/fixture-nova-1017--flex", "1"),
            ("fixture-nova-fast", "4"),
            ("fixture-nova-priority-xhigh", "4"),
            // A name with a price of its own is not taken apart.
            ("fixture-nova-mini-fast", "5"),
            ("fixture-nova-mini-fast-high", "5"),
        ] {
            assert_eq!(cost(&p, model).as_deref(), Some(expected), "{model}");
        }
        for model in [
            "fixture-nova-mini",
            "fixture-nova-large-high",
            "grok-9.9-fast",
        ] {
            assert_eq!(cost(&p, model), None, "{model}");
        }
        let quote = p.quote(Some("fixture-nova-1017--flex"));
        assert_eq!(
            quote.data.unwrap()["price_match"],
            json!({"matchedBy":"suffix","model":"fixture-nova","tier":"flex"})
        );
    }
    #[test]
    fn a_model_left_out_stays_out_by_every_name_until_it_is_let_in_again() {
        let dir = tempfile::tempdir().unwrap();
        let card = json!({"input_cost_per_token":"0.001","output_cost_per_token":"0.01"});
        let p = listing(dir.path(), json!({"fixture-nova":card}));
        for left_out in ["fixture-nova", "fixture-nova-high"] {
            set(&p, |c| {
                c.excluded.insert(left_out.into());
            });
            assert_eq!(cost(&p, "fixture-nova-high"), None, "{left_out}");
            assert!(p.declines("fixture-nova-high"));
            // The model itself is out only where it was itself left out.
            assert_eq!(p.declines("fixture-nova"), left_out == "fixture-nova");
            // So it is with a price of its own, which it has again after.
            set(&p, |c| {
                c.fixed.insert(
                    "fixture-nova".into(),
                    json!({"input_cost_per_token":"1","output_cost_per_token":"1"}),
                );
            });
            assert_eq!(cost(&p, "fixture-nova-high"), None, "{left_out}");
            set(&p, |c| c.excluded.clear());
            assert_eq!(cost(&p, "fixture-nova-high").as_deref(), Some("1100"));
            // Without it the price is the automatic one again.
            set(&p, |c| c.fixed.clear());
            assert_eq!(cost(&p, "fixture-nova-high").as_deref(), Some("2"));
        }
    }
    #[test]
    fn an_alias_serves_a_model_whose_card_is_too_little_to_price_it() {
        let dir = tempfile::tempdir().unwrap();
        let p = listing(
            dir.path(),
            json!({
                "fixture-nova":{"input_cost_per_token":"0.001","output_cost_per_token":"0.01"},
                "fixture-bare":{"mode":"chat","max_tokens":1000},
                "fixture-whole":{"input_cost_per_token":"0.002","output_cost_per_token":"0.01"}
            }),
        );
        assert_eq!(cost(&p, "fixture-bare"), None);
        set(&p, |c| {
            for name in ["fixture-bare", "fixture-whole", "fixture-new"] {
                c.aliases.insert(name.into(), "fixture-nova".into());
            }
        });
        assert_eq!(cost(&p, "fixture-bare").as_deref(), Some("2"));
        assert_eq!(cost(&p, "fixture-new").as_deref(), Some("2"));
        assert_eq!(cost(&p, "fixture-whole").as_deref(), Some("3"));
    }
    #[test]
    fn a_cache_price_left_out_is_not_one_of_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let public = json!({"schema":1,"updated_at":1,"providers":{"fixture":{"name":"Fixture","models":{
            "fixture-listed":{"cost":{"input":1000,"output":10000,"cache_read":300}},
            "fixture-free":{"cost":{"input":1000,"output":10000,"cache_read":300}}
        }}}});
        std::fs::write(dir.path().join("models-dev-index.json"), public.to_string()).unwrap();
        let card = |more: Value| {
            let mut card = json!({"input_cost_per_token":"0.001","output_cost_per_token":"0.01"});
            card.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            card
        };
        let p = listing(
            dir.path(),
            json!({
                // The bundled card tells what a cached token of this one is.
                "gemini-4-argon":card(json!({})),
                "fixture-listed":card(json!({})),
                "fixture-free":card(json!({"cache_read_input_token_cost":0})),
                "fixture-alone":card(json!({}))
            }),
        );
        let read = builtin_pricing::catalog()["gemini-4-argon"]["cache_read_input_token_cost"]
            .as_str()
            .and_then(decimal)
            .unwrap();
        for (model, rate) in [
            ("gemini-4-argon", read),
            ("fixture-listed", Decimal::new(3, 4)),
            ("fixture-free", Decimal::ZERO),
            ("fixture-alone", Decimal::new(1, 3)),
        ] {
            let tokens = Tokens {
                input: Some(0),
                output: Some(0),
                cache_read: Some(1000),
                ..Tokens::default()
            };
            let price = p.quote(Some(model)).calculate(&tokens, None).unwrap();
            assert_eq!(
                decimal(&price.cost),
                Some(rate * Decimal::from(1000)),
                "{model}"
            );
        }
    }
    #[test]
    fn a_price_of_the_users_own_costs_what_it_says() {
        let dir = tempfile::tempdir().unwrap();
        let card = |write: Value, hour: Value| {
            json!({
                "input_cost_per_token":"0.001","output_cost_per_token":"0.01",
                "cache_creation_input_token_cost":write,
                "cache_creation_input_token_cost_above_1hr":hour
            })
        };
        let luna = card(json!(0), json!(0));
        let p = listing(dir.path(), json!({"gpt-5.6-luna":luna}));
        let written = |hour: u64| Tokens {
            input: Some(0),
            output: Some(0),
            cache_write: Some(1000),
            cache_write_1h: Some(hour),
            cache_write_5m: Some(1000 - hour),
            ..Tokens::default()
        };
        let cost = |model: &str, hour: u64| {
            let quote = p.quote(Some(model));
            quote.calculate(&written(hour), None).unwrap().cost
        };
        // The synced card says nothing where it has not been told.
        assert_eq!(cost("gpt-5.6-luna", 0), "1.25");
        set(&p, |c| {
            c.fixed.insert("gpt-5.6-luna".into(), luna.clone());
            let shorter = card(json!("0.002"), json!("0.001"));
            c.fixed.insert("fixture-kept".into(), shorter);
            let free = card(json!("0.002"), json!(0));
            c.fixed.insert("fixture-free".into(), free);
        });
        assert_eq!(cost("gpt-5.6-luna", 0), "0");
        assert_eq!(cost("fixture-kept", 400), "1.6");
        assert_eq!(cost("fixture-free", 400), "1.2");
    }
    #[test]
    fn deepseek_goes_by_the_synced_table_and_its_time_of_day() {
        let dir = tempfile::tempdir().unwrap();
        let p = listing(
            dir.path(),
            json!({
                "deepseek-v4-flash":{"input_cost_per_token":"0.001","output_cost_per_token":"0.01"},
                "deepseek-v4-pro":{
                    "input_cost_per_token":"0.004","output_cost_per_token":"0.04",
                    "off_peak_pricing":{"input_cost_per_token":"0.001","output_cost_per_token":"0.01"}
                }
            }),
        );
        let tokens = Tokens {
            input: Some(1000),
            output: Some(100),
            ..Tokens::default()
        };
        // A Sunday, and the Monday after it.
        for (at, flash, pro) in [("2026-10-25", "2", "2"), ("2026-10-26", "4", "8")] {
            let at = chrono::DateTime::parse_from_rfc3339(&format!("{at}T02:00:00Z"))
                .unwrap()
                .timestamp_millis();
            for (model, expected) in [("deepseek-v4-flash", flash), ("deepseek-v4-pro", pro)] {
                let quote = p.quote_at(Some(model), at);
                assert_eq!(quote.source, "sub2api");
                assert_eq!(quote.calculate(&tokens, None).unwrap().cost, expected);
            }
        }
    }
    #[test]
    fn gemini_effort_suffixes_take_the_models_dev_price_of_their_base_name() {
        let dir = tempfile::tempdir().unwrap();
        let public = json!({"schema":1,"updated_at":1,"providers":{"google":{"name":"Google","models":{
            "gemini-4-xenon":{"cost":{"input":3,"output":15}},
            "gemini-4-argon":{"cost":{"input":9,"output":9}},
            "gemini-4-argon-f":{"cost":{"input":9,"output":9}}
        }}}});
        std::fs::write(dir.path().join("models-dev-index.json"), public.to_string()).unwrap();
        let p = Pricing::new(dir.path()).unwrap();
        let tokens = Tokens {
            input: Some(1000),
            output: Some(100),
            ..Tokens::default()
        };
        let source = |model: &str| {
            let quote = p.quote(Some(model));
            (quote.model, quote.source)
        };
        for model in [
            "gemini-4-xenon-xhigh",
            "gemini-4-xenon-tiered-high",
            "google/gemini-4-xenon-high",
        ] {
            assert_eq!(
                source(model),
                ("gemini-4-xenon".into(), "models.dev".into()),
                "{model}"
            );
            assert_eq!(
                p.quote(Some(model)).calculate(&tokens, None).unwrap().cost,
                "0.0045",
                "{model}"
            );
        }
        // A base name without any price source stays unpriced, as do other families.
        for model in [
            "gemini-4-krypton-xhigh",
            "gemini-4-krypton-tiered-high",
            "fixture-xenon-high",
        ] {
            assert!(p.quote(Some(model)).data.is_none(), "{model}");
        }
        // The table, bundled or synced, and fixed prices keep their order.
        for model in ["gemini-4-argon-high", "gemini-4-argon-f-high"] {
            assert_eq!(
                source(model),
                ("gemini-4-argon".into(), "sub2api".into()),
                "{model}"
            );
        }
        let card = json!({"input_cost_per_token":"0.1","output_cost_per_token":"0.2"});
        Arc::make_mut(&mut Arc::make_mut(&mut p.state.write()).cache.catalog)
            .insert("gemini-4-xenon".into(), card.clone());
        assert_eq!(
            source("gemini-4-xenon-xhigh"),
            ("gemini-4-xenon".into(), "sub2api".into())
        );
        Arc::make_mut(&mut p.state.write())
            .config
            .fixed
            .insert("gemini-4-xenon".into(), card);
        assert_eq!(
            source("gemini-4-xenon-tiered-high"),
            ("gemini-4-xenon".into(), "fixed".into())
        );
    }
}
