//! What pi's gateway takes in from elsewhere: the providers of the other
//! platforms' gateways, and those of pi's own `models.json`. Each comes in as
//! a provider of its own and is kept in step with nothing afterwards. Keys
//! stay in Rust: a preview holds them under a token, and the window is shown
//! the rest.
use super::*;
use provider_protocol::{Connection, MessagesAuth, Protocol};
use serde_json::{Map, Value};

/// How long a preview holds what it found.
const PENDING_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Service(Mutex<Option<Pending>>);

struct Pending {
    created_at: Instant,
    token: String,
    candidates: Vec<Candidate>,
}

/// One item of a preview, with what importing it takes.
#[derive(Clone)]
struct Candidate {
    item: PiImportItem,
    /// The platform it comes from, added to its name when pi's gateway has a
    /// provider of that name already.
    platform: &'static str,
    /// The provider it becomes; none when it cannot be one.
    copy: Option<ProviderCopy>,
    /// pi sends the key as a bearer token besides its protocol's own header.
    bearer_header: bool,
}

impl PiImportSource {
    fn of(client: ClientId) -> Self {
        match client {
            ClientId::Codex => Self::Codex,
            ClientId::Claude => Self::Claude,
            ClientId::Agy => Self::Agy,
            ClientId::Grok => Self::Grok,
            ClientId::Dsh => Self::Dsh,
            ClientId::Pi => Self::Pi,
        }
    }
}

impl Candidate {
    /// What the preview says of `copy` as it stands against pi's providers.
    fn settle(&mut self, store: &Store) {
        let Some(copy) = &self.copy else {
            return;
        };
        let item = &mut self.item;
        match model::base_url(&copy.provider.base_url, store.settings.port) {
            Ok(url) => item.base_url = url.as_str().trim_end_matches('/').to_owned(),
            Err(e) => {
                item.status = PiImportStatus::Unsupported;
                item.reason = Some(e.message);
                return;
            }
        }
        if item.status == PiImportStatus::Ready && held(store, copy, item.protocol) {
            item.status = PiImportStatus::Imported;
        }
    }
}

impl Gateway {
    /// The providers the other platforms' gateways, `sources`, and pi's own
    /// `models.json` under `home` have, as pi's gateway could take them in.
    pub fn preview_pi_import(&self, home: &Path, sources: &[&Gateway]) -> Result<PiImportPreview> {
        self.preview_pi_import_with(home, sources, &|name| std::env::var(name).ok())
    }

    pub(in crate::gateway) fn preview_pi_import_with(
        &self,
        home: &Path,
        sources: &[&Gateway],
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<PiImportPreview> {
        if self.0.client != ClientId::Pi {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 pi"));
        }
        *self.0.pi_import.0.lock() = None;
        let mut candidates = Vec::new();
        for gateway in sources {
            let client = gateway.0.client;
            if client == ClientId::Pi {
                continue;
            }
            let copies: Vec<ProviderCopy> = {
                let s = gateway.0.inner.lock();
                s.store
                    .providers
                    .iter()
                    .filter_map(|p| s.store.provider_copy(&p.id).ok())
                    .map(|(_, copy)| copy)
                    .collect()
            };
            let source = PiImportSource::of(client);
            for copy in copies {
                let copy = copy.for_pi(client);
                let p = &copy.provider;
                candidates.push(Candidate {
                    item: PiImportItem {
                        id: format!("{}:{}", client.usage_name(), p.id),
                        source,
                        name: p.name.clone(),
                        base_url: p.base_url.clone(),
                        protocol: copy
                            .grok_connection
                            .as_ref()
                            .map(|c| c.protocol)
                            .unwrap_or_default(),
                        models: p.allowed_models.clone().unwrap_or_default(),
                        status: PiImportStatus::Ready,
                        reason: None,
                    },
                    platform: client.name(),
                    copy: Some(copy),
                    bearer_header: false,
                });
            }
        }
        let mut error = None;
        match nodes(home, env) {
            Ok(found) => candidates.extend(found),
            Err(e) => error = Some(e.message),
        }
        let port = self.try_listener_view()?.port;
        let revision = {
            let s = self.0.inner.lock();
            let mut store = s.store.clone();
            store.settings.port = port;
            for candidate in &mut candidates {
                candidate.settle(&store);
            }
            self.view_revision(&s)?
        };
        let token = candidates
            .iter()
            .any(|c| {
                matches!(
                    c.item.status,
                    PiImportStatus::Ready | PiImportStatus::NeedsKey
                )
            })
            .then(|| uuid::Uuid::new_v4().to_string());
        let items = candidates.iter().map(|c| c.item.clone()).collect();
        if let Some(token) = &token {
            *self.0.pi_import.0.lock() = Some(Pending {
                created_at: Instant::now(),
                token: token.clone(),
                candidates,
            });
        }
        Ok(PiImportPreview {
            token,
            revision,
            items,
            error,
        })
    }

    /// Adds the chosen items of the preview `token` names as providers of
    /// pi's, each last, with the keys typed for those that needed one.
    pub fn commit_pi_import(
        &self,
        home: &Path,
        token: &str,
        selected: &[String],
        keys: &BTreeMap<String, String>,
        expected: &str,
    ) -> Result<PiImportResult> {
        if self.0.client != ClientId::Pi {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 pi"));
        }
        let candidates = {
            let mut pending = self.0.pi_import.0.lock();
            if pending
                .as_ref()
                .is_some_and(|p| p.created_at.elapsed() >= PENDING_TTL)
            {
                *pending = None;
            }
            pending
                .as_ref()
                .filter(|p| p.token == token)
                .ok_or_else(|| AppError::new(code::CONFLICT, "导入预览已失效，请重新预览"))?
                .candidates
                .clone()
        };
        // Each copy taken is added to this one too, so that the next is told
        // apart from it as from those pi's gateway had.
        let mut after = self.0.inner.lock().store.clone();
        after.settings.port = self.try_listener_view()?.port;
        let mut copies = Vec::new();
        let mut results = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for id in selected.iter().filter(|id| seen.insert(id.as_str())) {
            let outcome = match candidates.iter().find(|c| &c.item.id == id) {
                Some(candidate) => take(candidate, keys.get(id), &mut after),
                None => Err((PiImportOutcome::Failed, "导入项已不存在，请重新预览".into())),
            };
            results.push(match outcome {
                Ok(copy) => {
                    copies.push(copy);
                    PiImportItemResult {
                        id: id.clone(),
                        status: PiImportOutcome::Success,
                        error: None,
                    }
                }
                Err((status, error)) => PiImportItemResult {
                    id: id.clone(),
                    status,
                    error: Some(error),
                },
            });
        }
        if !copies.is_empty() {
            self.edit_checked(Edit::ImportCopies { copies }, expected, home, None)?;
        }
        *self.0.pi_import.0.lock() = None;
        Ok(PiImportResult {
            state: self.try_view()?,
            results,
        })
    }

    /// Forgets what the preview `token` names held.
    pub fn cancel_pi_import(&self, token: &str) {
        let mut pending = self.0.pi_import.0.lock();
        if pending.as_ref().is_some_and(|p| p.token == token) {
            *pending = None;
        }
    }
}

/// The provider `candidate` becomes, added to `after`; or why it is not.
fn take(
    candidate: &Candidate,
    key: Option<&String>,
    after: &mut Store,
) -> std::result::Result<ProviderCopy, (PiImportOutcome, String)> {
    let skipped = |reason: &str| Err((PiImportOutcome::Skipped, reason.to_owned()));
    let mut copy = match (&candidate.copy, candidate.item.status) {
        (_, PiImportStatus::Imported) => return skipped("已导入"),
        (Some(copy), PiImportStatus::Ready | PiImportStatus::NeedsKey) => copy.clone(),
        _ => return skipped(candidate.item.reason.as_deref().unwrap_or("无法导入")),
    };
    if candidate.item.status == PiImportStatus::NeedsKey {
        match key.map(|key| key.trim()).filter(|key| !key.is_empty()) {
            Some(key) if key.chars().any(char::is_control) => {
                return Err((PiImportOutcome::Failed, "Key 格式无效".into()));
            }
            Some(key) => copy.provider.token = key.to_owned(),
            None => return skipped("需填写 Key"),
        }
    }
    if candidate.bearer_header {
        send_bearer(&mut copy);
    }
    if held(after, &copy, candidate.item.protocol) {
        return skipped("该供应商已存在");
    }
    if after.providers.iter().any(|p| p.name == copy.provider.name) {
        copy.provider.name =
            model::suffixed_name(&copy.provider.name, &format!(" ({})", candidate.platform));
    }
    after
        .edit(
            Edit::ImportCopies {
                copies: vec![copy.clone()],
            },
            false,
        )
        .map_err(|e| (PiImportOutcome::Failed, e.message))?;
    Ok(copy)
}

/// The protocol of a pi `api` that one of the gateway's providers can speak.
fn protocol_of(api: &str) -> Option<Protocol> {
    Some(match api {
        "openai-responses" => Protocol::Responses,
        "openai-completions" => Protocol::ChatCompletions,
        "anthropic-messages" => Protocol::Messages,
        "google-generative-ai" => Protocol::GeminiNative,
        _ => return None,
    })
}

/// The providers of pi's own `models.json` but the gateway's node, as many
/// items as each has ways of reaching it.
fn nodes(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> Result<Vec<Candidate>> {
    let Some(raw) = storage::read_user_optional(&ClientId::Pi.config(home))? else {
        return Ok(Vec::new());
    };
    let unreadable = || {
        AppError::new(
            code::CONFIG,
            "pi 的 models.json 无法解析，未列出其中的供应商",
        )
    };
    let text = String::from_utf8(raw).map_err(|_| unreadable())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let value: Value = serde_json::from_str(&blank_jsonc(text)).map_err(|_| unreadable())?;
    let Some(providers) = value.get("providers").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    Ok(providers
        .iter()
        .filter(|(key, _)| key.as_str() != "vela")
        .filter_map(|(key, node)| Some(node_candidates(key, node.as_object()?, env)))
        .flatten()
        .collect())
}

/// The models of one provider of pi's that reach it the same way.
struct Group {
    base_url: Option<String>,
    api: Option<String>,
    headers: Map<String, Value>,
    models: Vec<String>,
}

/// The items of the provider `key` of pi's: one for each way its models
/// reach it, since a provider of the gateway's has one address, protocol and
/// set of headers.
fn node_candidates(
    key: &str,
    node: &Map<String, Value>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<Candidate> {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let headers = |value: Option<&Value>| value.and_then(Value::as_object).cloned();
    let models: Vec<&Map<String, Value>> = node
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|model| model.get("id").and_then(Value::as_str).is_some())
        .collect();
    // Without an address of its own a node only changes a provider pi has
    // built in: there is nothing to bring.
    let base_url = text(node.get("baseUrl"));
    if base_url.is_none() && !models.iter().any(|model| model.contains_key("baseUrl")) {
        return Vec::new();
    }
    let api = text(node.get("api"));
    let node_headers = headers(node.get("headers")).unwrap_or_default();
    let overrides = node.get("modelOverrides").and_then(Value::as_object);
    let mut groups: Vec<Group> = Vec::new();
    if models.is_empty() {
        groups.push(Group {
            base_url: base_url.clone(),
            api: api.clone(),
            headers: node_headers.clone(),
            models: Vec::new(),
        });
    }
    for model in models {
        let id = text(model.get("id")).unwrap_or_default();
        // As pi lays them: the provider's headers, the override's, the model's.
        let mut merged = node_headers.clone();
        merged.extend(
            headers(overrides.and_then(|o| o.get(&id)?.get("headers"))).unwrap_or_default(),
        );
        merged.extend(headers(model.get("headers")).unwrap_or_default());
        let group = Group {
            base_url: text(model.get("baseUrl")).or_else(|| base_url.clone()),
            api: text(model.get("api")).or_else(|| api.clone()),
            headers: merged,
            models: vec![id.clone()],
        };
        match groups.iter_mut().find(|g| {
            g.base_url == group.base_url && g.api == group.api && g.headers == group.headers
        }) {
            Some(g) => {
                if !g.models.contains(&id) {
                    g.models.push(id);
                }
            }
            None => groups.push(group),
        }
    }
    let name = text(node.get("name"))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| key.to_owned());
    let auth_header = node.get("authHeader").and_then(Value::as_bool) == Some(true);
    let credential = credential(node.get("apiKey"), env);
    let several = groups.len() > 1;
    groups
        .into_iter()
        .enumerate()
        .map(|(index, group)| {
            let (id, name) = if several {
                (
                    format!("pi:{key}#{}", index + 1),
                    format!("{name} · {}", index + 1),
                )
            } else {
                (format!("pi:{key}"), name.clone())
            };
            group_candidate(id, name, group, auth_header, &credential, env)
        })
        .collect()
}

fn group_candidate(
    id: String,
    name: String,
    group: Group,
    auth_header: bool,
    credential: &std::result::Result<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Candidate {
    let protocol = group.api.as_deref().and_then(protocol_of);
    let mut item = PiImportItem {
        id,
        source: PiImportSource::Pi,
        name: name.clone(),
        base_url: group.base_url.clone().unwrap_or_default(),
        protocol: protocol.unwrap_or_default(),
        models: group.models.clone(),
        status: PiImportStatus::Unsupported,
        reason: None,
    };
    let unsupported = |mut item: PiImportItem, reason: String| {
        item.reason = Some(reason);
        Candidate {
            item,
            platform: ClientId::Pi.name(),
            copy: None,
            bearer_header: false,
        }
    };
    let Some(base_url) = group.base_url else {
        return unsupported(item, "未写明 baseUrl".into());
    };
    let Some(protocol) = protocol else {
        return unsupported(
            item,
            match &group.api {
                Some(api) => format!("网关不支持 {api}"),
                None => "未写明 api".into(),
            },
        );
    };
    let headers = match resolve_headers(&group.headers, env) {
        Ok(headers) => headers,
        Err(reason) => return unsupported(item, reason),
    };
    let (token, status, reason) = match credential {
        Ok(key) => (key.clone(), PiImportStatus::Ready, None),
        Err(reason) => (
            String::new(),
            PiImportStatus::NeedsKey,
            Some(reason.clone()),
        ),
    };
    item.status = status;
    item.reason = reason;
    let connection = Connection {
        protocol,
        headers,
        query: BTreeMap::new(),
        messages_auth: (auth_header && protocol == Protocol::Messages)
            .then_some(MessagesAuth::Bearer),
    };
    let models = (!group.models.is_empty()).then_some(group.models);
    let mut copy = ProviderCopy::pi_node(name, base_url, token, connection, models);
    // Gemini's own header carries the key; pi sends it as a bearer token as
    // well.
    let bearer_header = auth_header && protocol == Protocol::GeminiNative;
    if bearer_header && item.status == PiImportStatus::Ready {
        send_bearer(&mut copy);
    }
    Candidate {
        item,
        platform: ClientId::Pi.name(),
        copy: Some(copy),
        bearer_header,
    }
}

/// Has `copy` send its key as a bearer token too.
fn send_bearer(copy: &mut ProviderCopy) {
    if let Some(connection) = copy.grok_connection.as_mut() {
        connection.headers.insert(
            "authorization".into(),
            format!("Bearer {}", copy.provider.token),
        );
    }
}

/// Whether a provider in `store` already reaches where `copy` does, the way
/// it does.
fn held(store: &Store, copy: &ProviderCopy, protocol: Protocol) -> bool {
    store.holds(
        &copy.provider.base_url,
        &copy.provider.token,
        protocol,
        copy.grok_connection.as_ref().map(|c| &c.headers),
    )
}

/// The headers as pi would send them, or why they cannot be known here.
fn resolve_headers(
    headers: &Map<String, Value>,
    env: &dyn Fn(&str) -> Option<String>,
) -> std::result::Result<BTreeMap<String, String>, String> {
    let mut resolved = BTreeMap::new();
    for (name, value) in headers {
        let Some(value) = value.as_str() else {
            return Err(format!("请求头 {name} 的值不是文本"));
        };
        let value = match resolve(value, env) {
            Resolved::Value(value) => value,
            Resolved::Unset(variable) => {
                return Err(format!("请求头 {name} 引用的环境变量 {variable} 未设置"));
            }
            Resolved::Command => return Err(format!("请求头 {name} 需要执行命令，不会执行")),
            Resolved::Interpolated => return Err(format!("请求头 {name} 内插了变量，不会解析")),
        };
        if hyper::header::HeaderName::from_bytes(name.as_bytes()).is_err()
            || hyper::header::HeaderValue::from_str(&value).is_err()
        {
            return Err(format!("请求头 {name} 无效"));
        }
        resolved.insert(name.to_ascii_lowercase(), value);
    }
    Ok(resolved)
}

/// The key of a provider of pi's, or why one has to be typed.
fn credential(
    value: Option<&Value>,
    env: &dyn Fn(&str) -> Option<String>,
) -> std::result::Result<String, String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return Err("未配置 apiKey".into());
    };
    match resolve(value, env) {
        Resolved::Value(key) if !key.trim().is_empty() => Ok(key),
        Resolved::Value(_) => Err("apiKey 为空".into()),
        Resolved::Unset(variable) => Err(format!("环境变量 {variable} 未设置")),
        Resolved::Command => Err("apiKey 需要执行命令，不会执行".into()),
        Resolved::Interpolated => Err("apiKey 内插了变量，不会解析".into()),
    }
}

/// A value of pi's configuration as Vela takes it: a literal, or one
/// variable of the environment standing for the whole. A command is never
/// run, and a value that joins variables to text is never put together.
#[derive(Debug, PartialEq, Eq)]
enum Resolved {
    Value(String),
    /// The variable the value is has no value here.
    Unset(String),
    Command,
    Interpolated,
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Variable(String),
}

fn resolve(value: &str, env: &dyn Fn(&str) -> Option<String>) -> Resolved {
    if value.starts_with('!') {
        return Resolved::Command;
    }
    match template(value).as_slice() {
        [] => Resolved::Value(String::new()),
        [Part::Literal(text)] => Resolved::Value(text.clone()),
        [Part::Variable(name)] => env(name)
            .filter(|value| !value.is_empty())
            .map_or_else(|| Resolved::Unset(name.clone()), Resolved::Value),
        _ => Resolved::Interpolated,
    }
}

/// How pi reads a value that is not a command: `$NAME` and `${NAME}` stand
/// for a variable, `$$` for `$` and `$!` for `!`; anything else is text.
fn template(value: &str) -> Vec<Part> {
    fn literal(parts: &mut Vec<Part>, text: &str) {
        if text.is_empty() {
            return;
        }
        match parts.last_mut() {
            Some(Part::Literal(previous)) => previous.push_str(text),
            _ => parts.push(Part::Literal(text.to_owned())),
        }
    }
    let name_length = |text: &str| {
        let bytes = text.as_bytes();
        if !bytes
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            return 0;
        }
        bytes
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
            .count()
    };
    let mut parts = Vec::new();
    let mut rest = value;
    while let Some(at) = rest.find('$') {
        literal(&mut parts, &rest[..at]);
        let after = &rest[at + 1..];
        match after.chars().next() {
            Some(escaped @ ('$' | '!')) => {
                literal(&mut parts, &escaped.to_string());
                rest = &after[1..];
            }
            Some('{') => match after[1..].find('}') {
                Some(end) => {
                    let name = &after[1..1 + end];
                    if !name.is_empty() && name_length(name) == name.len() {
                        parts.push(Part::Variable(name.to_owned()));
                    } else {
                        literal(&mut parts, &rest[at..at + 3 + end]);
                    }
                    rest = &after[2 + end..];
                }
                None => {
                    literal(&mut parts, "$");
                    rest = after;
                }
            },
            _ => {
                let length = name_length(after);
                if length > 0 {
                    parts.push(Part::Variable(after[..length].to_owned()));
                    rest = &after[length..];
                } else {
                    literal(&mut parts, "$");
                    rest = after;
                }
            }
        }
    }
    literal(&mut parts, rest);
    parts
}

/// `text` as JSON: its `//` and `/* */` comments and its trailing commas
/// blanked to as many spaces (line breaks kept), so that whatever parses
/// stands where it stood.
pub(crate) fn blank_jsonc(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    // Comments first, so that a comma before one is seen to be trailing.
    outside_strings(&mut bytes, |bytes, i| match bytes.get(i..i + 2) {
        Some(b"//") => {
            let end = bytes[i..]
                .iter()
                .position(|c| matches!(c, b'\n' | b'\r'))
                .map_or(bytes.len(), |end| i + end);
            bytes[i..end].fill(b' ');
            end
        }
        Some(b"/*") => {
            let end = bytes[i + 2..]
                .windows(2)
                .position(|pair| pair == b"*/")
                .map_or(bytes.len(), |end| i + 2 + end + 2);
            for c in &mut bytes[i..end] {
                if !matches!(c, b'\n' | b'\r') {
                    *c = b' ';
                }
            }
            end
        }
        _ => i + 1,
    });
    outside_strings(&mut bytes, |bytes, i| {
        if bytes[i] == b','
            && matches!(
                bytes[i + 1..].iter().find(|c| !c.is_ascii_whitespace()),
                Some(b'}' | b']')
            )
        {
            bytes[i] = b' ';
        }
        i + 1
    });
    // Only ASCII was replaced, and only by ASCII.
    String::from_utf8(bytes).unwrap_or_default()
}

/// Walks `bytes`, handing `visit` each position outside a JSON string; it
/// answers where to go on from.
fn outside_strings(bytes: &mut [u8], mut visit: impl FnMut(&mut [u8], usize) -> usize) {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            _ => i = visit(bytes, i),
        }
    }
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
