//! pi's web search through the gateway. pi-web-access, pi's package for web
//! search, reads `web-search.json` once and asks the providers it names
//! there. Where pi is linked to a platform whose providers search natively,
//! the gateway names that link there: DeepSeek's search through DSH's
//! gateway, OpenAI's through Codex's, xAI's through Grok Build's and
//! Gemini's through Antigravity's, each with the key of the link. They go
//! first in `searchRouting`, before the user's own, and a search one of them
//! cannot answer goes on to the next.
//!
//! The keys are written as the nodes of `models.json` are: while pi's
//! gateway runs, in the same change, each with what it held before, which
//! comes back as the gateway stops, the switch goes off or the link goes.
//! A key changed outside since keeps the gateway from writing until the
//! user asks for it to be written again; what it wrote for a provider no
//! longer written still goes back, key by key.
use super::super::provider_protocol::Protocol;
use super::document::Settings;
use super::files::{self, FileEdit, Mode, Snapshot, SETTINGS_FILE};
use super::links::Links;
use super::models::{self as nodes, Node};
use super::*;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// pi-web-access's settings.
pub(crate) const FILE: &str = "web-search.json";
const PACKAGE: &str = "pi-web-access";
/// The routing of searches across providers.
const ROUTING: &str = "searchRouting";
/// Keys that pin pi-web-access to one provider, `searchRouting` aside.
const SELECTIONS: [&str; 2] = ["searchProvider", "provider"];
/// What makes a search go on to the next provider: besides failures, an
/// answer that names no search and a provider that cannot search, which is
/// how a gateway whose model does not search natively answers.
const FALLBACK: [&str; 6] = [
    "transient",
    "quota",
    "network",
    "empty",
    "invalid-response",
    "unsupported",
];
/// Variables that point pi-web-access at another directory.
const PATH_VARIABLES: [&str; 2] = ["PI_CODING_AGENT_DIR", "XDG_CONFIG_HOME"];
/// The startup files of the shells pi may be started from, under the user's
/// home.
const PROFILES: [&str; 9] = [
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".bashrc",
    ".config/fish/config.fish",
];

/// A provider of pi-web-access's that a linked platform's gateway serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Deepseek,
    Openai,
    Xai,
    Gemini,
}
impl Backend {
    /// In the order they go first in `searchRouting`.
    pub(crate) const ALL: [Self; 4] = [Self::Deepseek, Self::Openai, Self::Xai, Self::Gemini];
    /// pi-web-access's name for it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Deepseek => "deepseek",
            Self::Openai => "openai",
            Self::Xai => "xai",
            Self::Gemini => "gemini",
        }
    }
    /// The platform whose gateway serves it.
    pub(crate) fn client(self) -> ClientId {
        match self {
            Self::Deepseek => ClientId::Dsh,
            Self::Openai => ClientId::Codex,
            Self::Xai => ClientId::Grok,
            Self::Gemini => ClientId::Agy,
        }
    }
    /// The protocol of the models it searches with; none where it is given
    /// no model.
    pub(crate) fn protocol(self) -> Option<Protocol> {
        match self {
            Self::Deepseek => None,
            Self::Openai | Self::Xai => Some(Protocol::Responses),
            Self::Gemini => Some(Protocol::GeminiNative),
        }
    }
    fn api_key(self) -> &'static str {
        match self {
            Self::Deepseek => "deepseekApiKey",
            Self::Openai => "openaiApiKey",
            Self::Xai => "xaiApiKey",
            Self::Gemini => "geminiApiKey",
        }
    }
    fn model_key(self) -> Option<&'static str> {
        match self {
            Self::Deepseek => None,
            Self::Openai => Some("openaiSearchModel"),
            Self::Xai => Some("xaiSearchModel"),
            Self::Gemini => Some("searchModel"),
        }
    }
    /// What it is written: the gateway at `origin`, with the link's `token`
    /// and the `model` chosen. OpenAI's is kept off pi's own logins, which
    /// pi-web-access would otherwise try first.
    fn values(self, origin: &str, token: &str, model: Option<&str>) -> Vec<(&'static str, Value)> {
        let key = Value::from(written_key(token));
        let responses = || Value::from(format!("{origin}/v1/responses"));
        let mut out = match self {
            Self::Deepseek => vec![("deepseekBaseUrl", origin.into()), (self.api_key(), key)],
            Self::Openai => vec![
                ("openaiResponsesUrl", responses()),
                (self.api_key(), key),
                ("openaiSearchProviders", Value::Array(vec![])),
            ],
            Self::Xai => vec![
                ("xaiResponsesUrl", responses()),
                (self.api_key(), key),
                (
                    "xaiSearchTools",
                    serde_json::json!(["web_search", "x_search"]),
                ),
            ],
            Self::Gemini => vec![("geminiBaseUrl", origin.into()), (self.api_key(), key)],
        };
        if let (Some(name), Some(model)) = (self.model_key(), model) {
            out.push((name, model.into()));
        }
        out
    }
    /// The keys it is written in.
    fn keys(self) -> impl Iterator<Item = &'static str> {
        self.values("", "", Some(""))
            .into_iter()
            .map(|(key, _)| key)
    }
    /// pi-web-access's variables that take the place of what is written.
    pub(crate) fn variables(self) -> &'static [&'static str] {
        match self {
            Self::Deepseek => &["DEEPSEEK_API_KEY", "PI_DEEPSEEK_BASE_URL"],
            Self::Openai => &["OPENAI_API_KEY"],
            Self::Xai => &["XAI_API_KEY"],
            Self::Gemini => &["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"],
        }
    }
}

/// pi-web-access reads a key that starts with `!` as a command and one that
/// starts with `$` as a variable, `$$` and `$!` as escapes: the token is
/// written so that it reads it back as it is.
pub(crate) fn written_key(token: &str) -> String {
    if token.starts_with(['$', '!']) {
        format!("${token}")
    } else {
        token.to_owned()
    }
}

/// The user's wish that pi's web search go through the gateway, and the
/// model each provider searches with; kept in pi's store.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WebWish {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::gateway) on: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(in crate::gateway) models: BTreeMap<Backend, String>,
}
impl WebWish {
    pub(in crate::gateway) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What the gateway wrote into `web-search.json`, kept with pi's snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    /// Where pi-web-access read it when the gateway first wrote it.
    pub(in crate::gateway) path: PathBuf,
    /// The file was made by the gateway, and goes once it holds nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(in crate::gateway) made: bool,
    /// Each key the gateway holds, by name.
    pub(in crate::gateway) keys: BTreeMap<String, Kept>,
}
/// One key: what it held before, as the file spelled it, and what the
/// gateway wrote; none where it took the key out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    #[serde(default)]
    pub(in crate::gateway) before: Option<String>,
    #[serde(default)]
    pub(in crate::gateway) written: Option<Value>,
}
impl Written {
    /// Whether a key was changed since it was written. As the gateway
    /// starts, a key gone is written again.
    fn changed(&self, doc: &Settings, start: bool) -> bool {
        self.keys.iter().any(|(key, kept)| {
            let found = doc.get(key);
            found != kept.written.as_ref() && !(start && found.is_none())
        })
    }
    fn holds(&self, backend: Backend) -> bool {
        self.keys
            .get(backend.api_key())
            .is_some_and(|kept| kept.written.is_some())
    }
    /// Lets go of `key`: where `doc` still holds what was written, it goes
    /// back to what it held before, into `keys`; changed outside, it stays.
    fn release(&mut self, doc: &Settings, key: &str, keys: &mut Vec<(String, Option<String>)>) {
        if let Some(was) = self.keys.remove(key) {
            if doc.get(key) == was.written.as_ref() {
                keys.push((key.to_owned(), was.before));
            }
        }
    }
}

/// `web-search.json` as read, or with none an empty object.
pub(super) fn parse(raw: Option<&str>) -> Result<Settings> {
    Settings::parse(raw).map_err(|_| {
        AppError::new(
            code::CONFIG,
            "pi-web-access 的 web-search.json 不是有效 JSON，请修正后重试；未写入任何内容",
        )
    })
}

/// The providers `webSearch.allowedProviders` lets pi-web-access use, where
/// it names any.
fn allowed(doc: &Value) -> Option<BTreeSet<String>> {
    let list = doc.get("webSearch")?.get("allowedProviders")?.as_array()?;
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .map(|name| name.trim().to_ascii_lowercase())
            .collect(),
    )
}

/// `searchRouting` with `ours` first, then the user's own providers, and
/// a search going on past an answer the gateway cannot give. What else the
/// user set stays.
fn routing(base: Option<Value>, ours: &[&str]) -> Value {
    let mut out = match base {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let mut seen: BTreeSet<String> = ours.iter().map(|name| (*name).to_owned()).collect();
    let mut providers: Vec<Value> = ours.iter().map(|name| Value::from(*name)).collect();
    for name in out
        .get("providers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // pi-web-access refuses a name twice, as it reads them.
        if let Some(text) = name.as_str() {
            if seen.insert(text.trim().to_ascii_lowercase()) {
                providers.push(name.clone());
            }
        }
    }
    let judged = out.get("offTopicModel").is_some_and(Value::is_string);
    let mut fallback: Vec<Value> = FALLBACK.iter().map(|kind| Value::from(*kind)).collect();
    for kind in out
        .get("fallbackOn")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let keep = kind
            .as_str()
            .is_some_and(|text| text != "off-topic" || judged);
        if keep && !fallback.contains(kind) {
            fallback.push(kind.clone());
        }
    }
    out.insert("providers".into(), providers.into());
    out.insert("fallbackOn".into(), fallback.into());
    // With it pi-web-access would search with pi's own model and login.
    out.insert("useCurrentModel".into(), false.into());
    Value::Object(out)
}

/// What `web-search.json` is to hold.
#[derive(Debug, PartialEq)]
pub(super) struct Plan {
    /// The edit; none where the file stays as it is.
    pub(super) edit: Option<FileEdit>,
    /// What is kept of the file once written; none once nothing is the
    /// gateway's.
    pub(super) record: Option<Written>,
    /// Keys the gateway wrote were changed outside, and it writes none.
    pub(super) held: bool,
}

/// The file `doc`, found or not, with the keys of each of `active` and the
/// routing to them; a key `written` before and wanted no more goes back to
/// what it held before, where it still holds what was written. With none
/// active, everything goes back.
fn plan(
    doc: &Settings,
    found: bool,
    path: &Path,
    written: Option<&Written>,
    active: &[(Backend, Vec<(&'static str, Value)>)],
    mode: Mode,
) -> Plan {
    let start = mode == Mode::Start;
    let mut written = written;
    let mut released = Vec::new();
    let reduced;
    if let Some(record) = written.filter(|written| {
        written.changed(doc, start) && mode != Mode::Rewrite && !active.is_empty()
    }) {
        // Keys changed outside keep the gateway from writing, not from
        // putting back what it wrote for a provider it writes no more: each
        // of its keys goes back where it still holds what was written.
        let mut kept = record.clone();
        for backend in Backend::ALL {
            if record.holds(backend) && !active.iter().any(|(b, _)| *b == backend) {
                for key in backend.keys() {
                    kept.release(doc, key, &mut released);
                }
            }
        }
        if kept.changed(doc, start) {
            return hold(doc, kept, released);
        }
        // What was changed was that provider's alone: the rest is written
        // as it is to be.
        reduced = kept;
        written = Some(&reduced);
    }
    let mut wanted: Vec<(String, Option<Value>)> = active
        .iter()
        .flat_map(|(_, values)| values.iter())
        .map(|(key, value)| ((*key).to_owned(), Some(value.clone())))
        .collect();
    if !active.is_empty() {
        // The user's routing, as it was before the gateway's went in.
        let base = match written.and_then(|written| written.keys.get(ROUTING)) {
            Some(kept) => kept
                .before
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok()),
            None => doc.get(ROUTING).cloned(),
        };
        let ours: Vec<_> = active.iter().map(|(backend, _)| backend.name()).collect();
        wanted.push((ROUTING.into(), Some(routing(base, &ours))));
        for key in SELECTIONS {
            let held = written.is_some_and(|written| written.keys.contains_key(key));
            if held || doc.get(key).is_some() {
                wanted.push((key.into(), None));
            }
        }
    }
    let mut keys = released;
    let mut kept = BTreeMap::new();
    for (key, value) in wanted {
        let before = match written.and_then(|written| written.keys.get(&key)) {
            Some(kept) => kept.before.clone(),
            None => doc.spelled(&key),
        };
        if doc.get(&key) != value.as_ref() {
            keys.push((key.clone(), value.as_ref().map(Value::to_string)));
        }
        kept.insert(
            key,
            Kept {
                before,
                written: value,
            },
        );
    }
    for (key, was) in written.into_iter().flat_map(|written| &written.keys) {
        if !kept.contains_key(key) && doc.get(key) == was.written.as_ref() {
            keys.push((key.clone(), was.before.clone()));
        }
    }
    let made = written.map_or(!found, |written| written.made);
    Plan {
        edit: (!keys.is_empty()).then_some(FileEdit::Web { keys, made }),
        record: (!active.is_empty()).then(|| Written {
            path: path.to_owned(),
            made,
            keys: kept,
        }),
        held: false,
    }
}

/// What stays of `kept` while keys changed outside hold the gateway back,
/// after `keys` put back what it wrote for providers it writes no more: the
/// routing, where it stands as written, goes on to those it still holds;
/// with none of them left, everything still as written goes back.
fn hold(doc: &Settings, mut kept: Written, mut keys: Vec<(String, Option<String>)>) -> Plan {
    let made = kept.made;
    let ours: Vec<_> = Backend::ALL
        .into_iter()
        .filter(|backend| kept.holds(*backend))
        .map(Backend::name)
        .collect();
    let record = if ours.is_empty() {
        let held: Vec<_> = kept.keys.keys().cloned().collect();
        for key in held {
            kept.release(doc, &key, &mut keys);
        }
        None
    } else {
        if let Some(route) = kept
            .keys
            .get_mut(ROUTING)
            .filter(|route| doc.get(ROUTING) == route.written.as_ref())
        {
            let base = route
                .before
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok());
            let value = routing(base, &ours);
            if doc.get(ROUTING) != Some(&value) {
                keys.push((ROUTING.into(), Some(value.to_string())));
            }
            route.written = Some(value);
        }
        Some(kept)
    };
    Plan {
        edit: (!keys.is_empty()).then_some(FileEdit::Web { keys, made }),
        record,
        held: true,
    }
}

/// The edit done on `current`; none where the file is to go.
pub(super) fn apply(
    keys: &[(String, Option<String>)],
    made: bool,
    current: Option<&str>,
) -> Result<Option<String>> {
    if current.is_none() && keys.iter().all(|(_, value)| value.is_none()) {
        return Ok(None);
    }
    let mut doc = parse(current)?;
    for (key, value) in keys {
        doc = doc.with(key, value.as_deref())?;
    }
    Ok((!(made && doc.is_empty())).then(|| doc.raw().to_owned()))
}

/// What the gateway sees of the environment pi runs in.
#[derive(Clone, Debug, Default)]
pub(in crate::gateway) struct Seen {
    /// Vela's own variables, of those pi-web-access reads, that are set.
    pub(in crate::gateway) vars: BTreeMap<String, String>,
    /// The user's home directory.
    pub(in crate::gateway) home: Option<PathBuf>,
}
impl Seen {
    fn watched() -> impl Iterator<Item = &'static str> {
        PATH_VARIABLES.into_iter().chain(
            Backend::ALL
                .into_iter()
                .flat_map(|b| b.variables().iter().copied()),
        )
    }
    #[cfg(not(test))]
    fn now() -> Self {
        Self {
            vars: Self::watched()
                .filter_map(|name| {
                    let value = std::env::var(name).ok()?;
                    (!value.trim().is_empty()).then(|| (name.to_owned(), value))
                })
                .collect(),
            home: dirs::home_dir(),
        }
    }
    #[cfg(test)]
    fn now() -> Self {
        SEEN.with(|seen| seen.borrow().clone())
    }
    fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }
    /// pi's directory is where pi looks by itself; pi-web-access then may
    /// look elsewhere.
    fn default_home(&self, home: &Path) -> bool {
        self.var("PI_CODING_AGENT_DIR").is_none()
            && self
                .home
                .as_ref()
                .is_some_and(|user| user.join(".pi").join("agent") == home)
    }
}

/// Where pi-web-access reads its settings, as it finds them: in pi's own
/// directory where it is named, else under `XDG_CONFIG_HOME`, in
/// `~/.pi/agent` or in `~/.pi`, where the file already is.
pub(super) fn web_path(home: &Path, seen: &Seen) -> PathBuf {
    let Some(user) = seen.home.as_deref().filter(|_| seen.default_home(home)) else {
        return home.join(FILE);
    };
    let legacy = user.join(".pi");
    let first = |dirs: [&Path; 2], otherwise: &Path| {
        dirs.into_iter()
            .map(|dir| dir.join(FILE))
            .find(|file| file.exists())
            .unwrap_or_else(|| otherwise.join(FILE))
    };
    match seen.var("XDG_CONFIG_HOME") {
        Some(xdg) => {
            let xdg = Path::new(xdg).join("pi");
            first([&xdg, &legacy], &xdg)
        }
        None => first([home, &legacy], home),
    }
}

/// Whether pi's `settings.json` names pi-web-access among its packages.
pub(super) fn packaged(settings: &Settings) -> bool {
    let Some(list) = settings.get("packages").and_then(Value::as_array) else {
        return false;
    };
    list.iter().any(|package| {
        let source = package
            .as_str()
            .or_else(|| package.get("source").and_then(Value::as_str));
        source.is_some_and(|source| source.contains(PACKAGE))
    })
}
/// Whether pi has pi-web-access among the packages it installed itself.
fn package_found(home: &Path) -> bool {
    home.join("npm")
        .join("node_modules")
        .join(PACKAGE)
        .join("package.json")
        .is_file()
}
/// Whether pi-web-access is installed for the pi of `home`.
fn installed(home: &Path) -> bool {
    package_found(home)
        || files::read(&home.join(SETTINGS_FILE))
            .ok()
            .flatten()
            .and_then(|raw| Settings::parse(Some(&raw)).ok())
            .is_some_and(|settings| packaged(&settings))
}

/// The variables a shell's startup file exports, of those pi-web-access
/// reads: by `export`, or fish's `set -x`.
fn exported(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let names: Vec<&str> = match words.next() {
            Some("export") => words
                .filter(|word| !word.starts_with('-'))
                .filter_map(|word| word.split('=').next())
                .collect(),
            Some("set") => {
                let flags: Vec<&str> = words
                    .clone()
                    .take_while(|word| word.starts_with('-'))
                    .collect();
                let export = flags.iter().any(|flag| {
                    *flag == "--export" || (!flag.starts_with("--") && flag.contains('x'))
                });
                match export {
                    true => words
                        .find(|word| !word.starts_with('-'))
                        .into_iter()
                        .collect(),
                    false => vec![],
                }
            }
            _ => vec![],
        };
        for name in names {
            if Seen::watched().any(|watched| watched == name) {
                out.insert(name.to_owned());
            }
        }
    }
    out
}

/// `path` with the user's home as `~`.
fn shown(path: &Path, seen: &Seen) -> String {
    match seen
        .home
        .as_deref()
        .and_then(|user| path.strip_prefix(user).ok())
    {
        Some(rest) => Path::new("~").join(rest).to_string_lossy().into_owned(),
        None => path.to_string_lossy().into_owned(),
    }
}

/// The models of `node` of `protocol`, in order.
fn candidates(node: Option<&Node>, protocol: Protocol) -> Vec<String> {
    node.iter()
        .flat_map(|node| &node.models)
        .filter(|model| nodes::protocol(&model.api) == Some(protocol))
        .map(|model| model.id.clone())
        .collect()
}
/// The model `wished`, where it is one of `models`, else the first.
fn chosen(models: &[String], wished: Option<&String>) -> Option<String> {
    wished
        .filter(|wished| models.contains(wished))
        .or(models.first())
        .cloned()
}
/// `http://host:port` of a node's address.
fn origin(address: &str) -> &str {
    let host = address.find("://").map_or(0, |at| at + 3);
    address[host..]
        .find('/')
        .map_or(address, |end| &address[..host + end])
}

/// The change of `web-search.json` that goes with a change of pi's files.
pub(super) struct WebChange {
    /// The file's path, as the change names it.
    pub(super) name: String,
    pub(super) raw: Option<String>,
    pub(super) plan: Plan,
}

/// What stands of pi's web search through the gateway; only where
/// pi-web-access is installed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiWebInfo {
    pub enabled: bool,
    /// Where pi-web-access reads its settings, `~` for the user's home.
    pub path: String,
    /// What stands of the keys the gateway wrote there: none, as written,
    /// or changed outside since.
    pub file: PiNodeState,
    /// Why the file cannot be read.
    pub error: Option<String>,
    /// The file's revision as read, which writing it again holds to; none
    /// where it cannot be read.
    pub revision: Option<String>,
    /// Variables the user's shell exports that may point pi-web-access at
    /// another file.
    pub path_overrides: Vec<String>,
    /// One for each platform pi is linked to whose gateway serves one.
    pub backends: Vec<PiWebBackend>,
}

/// One provider of pi-web-access's as the view has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiWebBackend {
    pub backend: Backend,
    pub client_id: ClientId,
    /// The models it may search with, of its link's node; none for one
    /// given no model.
    pub models: Vec<String>,
    /// The model it searches with.
    pub model: Option<String>,
    /// It is written into the file.
    pub written: bool,
    /// Why it is not, while it is wished and the gateway runs.
    pub skipped: Option<String>,
    /// Variables that take the place of what is written for it.
    pub overrides: Vec<String>,
}

fn stopped() -> AppError {
    AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关")
}

impl Gateway {
    /// The providers to write now, each with what it is written: those of
    /// links whose node is written with the key their gateway has for it,
    /// given a model where they need one, and let in by `allowed`.
    fn web_active(
        &self,
        s: &Inner,
        nodes: &BTreeMap<String, Node>,
        wish: &WebWish,
        allowed: Option<&BTreeSet<String>>,
    ) -> Vec<(Backend, Vec<(&'static str, Value)>)> {
        Backend::ALL
            .into_iter()
            .filter(|backend| allowed.is_none_or(|allowed| allowed.contains(backend.name())))
            .filter_map(|backend| {
                let client = backend.client();
                let name = client.pi_node();
                let node = nodes
                    .get(name)
                    .filter(|node| self.link_current(s, name, node))?;
                let token = self
                    .0
                    .registry
                    .keys_for(client, ClientId::Pi)
                    .into_iter()
                    .find(|token| nodes::escape(token) == node.api_key)?;
                let model = match backend.protocol() {
                    Some(protocol) => Some(chosen(
                        &candidates(Some(node), protocol),
                        wish.models.get(&backend),
                    )?),
                    None => None,
                };
                Some((
                    backend,
                    backend.values(origin(&node.base_url), &token, model.as_deref()),
                ))
            })
            .collect()
    }
    /// The change of `web-search.json` that goes with pi's files as `next`
    /// has them; with `wanted` off, or the switch, what the gateway wrote
    /// goes back. None where nothing was or is to be written.
    pub(super) fn web_change(
        &self,
        s: &Inner,
        home: &Path,
        next: &Snapshot,
        mode: Mode,
        wanted: bool,
    ) -> Result<Option<WebChange>> {
        let written = next.web.as_ref();
        let wish = &s.store.pi_web;
        let on = wanted && wish.on && installed(home);
        if !on && written.is_none() {
            return Ok(None);
        }
        let path = match written {
            Some(written) => written.path.clone(),
            None => web_path(home, &Seen::now()),
        };
        let name = path
            .to_str()
            .ok_or_else(|| AppError::new(code::PATH, "web-search.json 的路径不是 UTF-8"))?
            .to_owned();
        let raw = files::read(&path)?;
        let doc = parse(raw.as_deref())?;
        let active = match on {
            true => self.web_active(s, &next.nodes, wish, allowed(doc.value()).as_ref()),
            false => vec![],
        };
        let plan = plan(&doc, raw.is_some(), &path, written, &active, mode);
        // Checked here, so that a file that cannot take it fails alone.
        if let Some(FileEdit::Web { keys, made }) = &plan.edit {
            apply(keys, *made, raw.as_deref())?;
        }
        Ok(Some(WebChange { name, raw, plan }))
    }
    /// Whether `edit` writes into `web-search.json` the key of a link its
    /// gateway no longer has, as `record` names it.
    pub(super) fn web_revoked(&self, edit: &FileEdit, record: Option<&Written>) -> bool {
        let (FileEdit::Web { keys, .. }, Some(record)) = (edit, record) else {
            return false;
        };
        Backend::ALL.into_iter().any(|backend| {
            let name = backend.api_key();
            let Some(Value::String(key)) =
                record.keys.get(name).and_then(|kept| kept.written.as_ref())
            else {
                return false;
            };
            keys.iter().any(|(k, value)| k == name && value.is_some())
                && !self
                    .0
                    .registry
                    .keys_for(backend.client(), ClientId::Pi)
                    .iter()
                    .any(|token| written_key(token) == *key)
        })
    }

    /// Keeps `wish` in the store, and on disk.
    fn save_web(&self, s: &mut Inner, wish: WebWish) -> Result<()> {
        let mut next = s.store.clone();
        next.pi_web = wish;
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        s.editable_mut().store.pi_web = next.pi_web;
        Ok(())
    }
    /// Writes `web-search.json` as the wish now has it, while the gateway
    /// runs; keys changed outside stop it.
    fn write_web(&self, s: &mut Inner) -> Result<()> {
        self.settle_pi(s)?;
        let home = s.store.pi.home.clone().ok_or_else(stopped)?;
        let mut next = s.store.pi.of(&home);
        let Some(web) = self.web_change(s, &home, &next, Mode::Sync, true)? else {
            return Ok(());
        };
        if web.plan.held {
            return Err(AppError::new(
                code::CONFLICT,
                "web-search.json 已被外部修改，请先重新写入",
            ));
        }
        next.web = web.plan.record.clone();
        let edits = web
            .plan
            .edit
            .clone()
            .map(|edit| (web.name.as_str(), web.raw.clone(), edit))
            .into_iter()
            .collect();
        self.commit_pi(s, &home, edits, next)
    }
    /// Sends pi's web search through the gateway, with the models chosen,
    /// or with `wish` off puts back what was there. Kept whether or not the
    /// gateway runs; written only while it does.
    pub(in crate::gateway) fn set_pi_web(&self, wish: WebWish, expected: &str) -> Result<View> {
        let _settings = self.pi_guard(None, false)?;
        {
            let mut s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            let home = s.store.pi.home.clone().or_else(|| s.home.clone());
            if wish.on && home.as_deref().is_some_and(|home| !installed(home)) {
                return Err(AppError::new(
                    code::STATE,
                    "未找到 pi-web-access，请先在 pi 中安装",
                ));
            }
            let kept = s.store.pi_web.clone();
            self.save_web(&mut s, wish)?;
            if s.running {
                if let Err(error) = self.write_web(&mut s) {
                    let _ = self.save_web(&mut s, kept);
                    return Err(error);
                }
            }
        }
        self.0.registry.changed();
        self.try_view()
    }

    /// pi's web search as the view has it, read with no lock of the
    /// gateway's held: none where pi-web-access is not installed.
    pub(super) fn web_view(
        &self,
        home: &Path,
        written: &Snapshot,
        wish: &WebWish,
        links: &Links,
        running: bool,
        packaged: bool,
    ) -> Option<PiWebInfo> {
        if !packaged && !package_found(home) {
            return None;
        }
        let seen = Seen::now();
        let record = written.web.as_ref();
        let path = record.map_or_else(|| web_path(home, &seen), |record| record.path.clone());
        let (file, exports) =
            {
                let mut cache = self.0.view_config_cache.lock();
                let file = cache
                    .pi_web
                    .read_user(&path, |raw| {
                        let revision = storage::revision(raw.as_deref());
                        let text = raw.map(String::from_utf8).transpose().map_err(|_| {
                            AppError::new(
                                code::CONFIG,
                                "pi-web-access 的 web-search.json 不是 UTF-8 文本",
                            )
                        })?;
                        let doc = text
                            .map(|text| parse(Some(&text)).map(|doc| doc.value().clone()))
                            .transpose()?;
                        Ok((doc, revision))
                    })
                    .and_then(|file| (*file).clone());
                let mut exports = BTreeSet::new();
                if let (true, false, Some(user)) = (wish.on, cfg!(windows), seen.home.as_deref()) {
                    for profile in PROFILES {
                        let path = user.join(profile);
                        let names = cache.pi_shell.entry(path.clone()).or_default().read_user(
                            &path,
                            |raw| {
                                raw.and_then(|raw| String::from_utf8(raw).ok())
                                    .map(|text| exported(&text))
                                    .unwrap_or_default()
                            },
                        );
                        exports.extend(names.iter().flat_map(|names| names.iter().cloned()));
                    }
                }
                (file, exports)
            };
        let (doc, revision, error) = match file {
            Ok((doc, revision)) => (doc, Some(revision), None),
            Err(error) => (None, None, Some(error.message)),
        };
        let get = |key: &str| doc.as_ref().and_then(|doc| doc.get(key));
        let state = match record {
            None => PiNodeState::Absent,
            Some(record) => {
                let changed = record.keys.iter().any(|(key, kept)| {
                    let found = get(key);
                    found != kept.written.as_ref() && (running || found.is_some())
                });
                match changed {
                    true => PiNodeState::Modified,
                    false => PiNodeState::Managed,
                }
            }
        };
        let allowed = doc.as_ref().and_then(allowed);
        let overridden = |name: &str| seen.var(name).is_some() || exports.contains(name);
        let backends = Backend::ALL
            .into_iter()
            .filter(|backend| links.get(backend.client()).is_some())
            .map(|backend| {
                let client = backend.client();
                let node = written.nodes.get(client.pi_node());
                let models = backend
                    .protocol()
                    .map(|protocol| candidates(node, protocol))
                    .unwrap_or_default();
                let model = backend
                    .protocol()
                    .and_then(|_| chosen(&models, wish.models.get(&backend)));
                let held = record.is_some_and(|record| record.holds(backend));
                let skipped = if !running || !wish.on || held {
                    None
                } else if allowed
                    .as_ref()
                    .is_some_and(|allowed| !allowed.contains(backend.name()))
                {
                    Some(format!(
                        "webSearch.allowedProviders 未包含 {}",
                        backend.name()
                    ))
                } else if node.is_none() {
                    Some(format!("{} 节点未写入", client.pi_node()))
                } else if let (Some(protocol), true) = (backend.protocol(), models.is_empty()) {
                    Some(format!("没有 {} 协议的模型", protocol_name(protocol)))
                } else {
                    None
                };
                let overrides = match wish.on {
                    true => backend
                        .variables()
                        .iter()
                        .copied()
                        .filter(|name| overridden(name))
                        .map(str::to_owned)
                        .collect(),
                    false => vec![],
                };
                PiWebBackend {
                    backend,
                    client_id: client,
                    models,
                    model,
                    written: held,
                    skipped,
                    overrides,
                }
            })
            .collect();
        let path_overrides = match wish.on && seen.default_home(home) {
            true => PATH_VARIABLES
                .into_iter()
                .filter(|name| seen.var(name).is_none() && exports.contains(*name))
                .map(str::to_owned)
                .collect(),
            false => vec![],
        };
        Some(PiWebInfo {
            enabled: wish.on,
            path: shown(&path, &seen),
            file: state,
            error,
            revision,
            path_overrides,
            backends,
        })
    }
}

/// How the view names `protocol`.
fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Responses => "Responses",
        Protocol::ChatCompletions => "Chat Completions",
        Protocol::Messages => "Messages",
        Protocol::GeminiNative => "Gemini Native",
    }
}

#[cfg(test)]
thread_local! {
    /// The environment a test has pi run in: by default none, and no home.
    pub(in crate::gateway) static SEEN: std::cell::RefCell<Seen> =
        std::cell::RefCell::new(Seen::default());
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
