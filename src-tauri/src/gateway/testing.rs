//! Direct test snapshots never enter gateway forwarding or business accounting.
use super::*;
use hyper::{header, HeaderMap};

/// Only these fields from one successful request may be reused by diagnostics.
/// Keep the directory binding private too: never mix identities across homes.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CodexIdentity {
    user_agent: Vec<u8>,
    originator: Vec<u8>,
    session_id: Vec<u8>,
    thread_id: Vec<u8>,
    home_digest: String,
}
pub(super) struct BusinessIdentity {
    pub user_agent: Vec<u8>,
    pub codex: Option<CodexIdentity>,
}
fn home_digest(home: &Path) -> String {
    storage::digest(home.as_os_str().as_encoded_bytes())
}
fn identity_header(raw: &[u8], limit: usize) -> Option<header::HeaderValue> {
    header::HeaderValue::from_bytes(raw)
        .ok()
        .filter(|v| !v.is_empty() && v.len() <= limit && v.to_str().is_ok())
}
impl CodexIdentity {
    fn capture(headers: &HeaderMap, home: &Path) -> Option<Self> {
        let field = |names: &[&str], limit| {
            let raw = names.iter().find_map(|name| headers.get(*name))?;
            identity_header(raw.as_bytes(), limit).map(|v| v.as_bytes().to_vec())
        };
        Some(Self {
            user_agent: field(&["user-agent"], 8192)?,
            originator: field(&["originator"], 256)?,
            session_id: field(&["session-id", "session_id"], 512)?,
            thread_id: field(&["thread-id", "thread_id"], 512)?,
            home_digest: home_digest(home),
        })
    }
    pub(super) fn matches_home(&self, home: Option<&Path>) -> bool {
        home.is_some_and(|home| self.home_digest == home_digest(home))
    }
    /// The same program in the same directory: only the session and the
    /// thread, which every conversation changes, may differ.
    pub(super) fn same_client(&self, other: &Self) -> bool {
        self.user_agent == other.user_agent
            && self.originator == other.originator
            && self.home_digest == other.home_digest
    }
    fn headers(&self, home: Option<&Path>) -> Result<HeaderMap> {
        let missing = || {
            AppError::new(
                code::STATE,
                "缺少当前 Codex 目录的完整客户端身份，请先通过网关完成一次正常 Codex 请求，再运行测试",
            )
        };
        if !self.matches_home(home) {
            return Err(missing());
        }
        let mut headers = HeaderMap::new();
        for (name, raw, limit) in [
            ("user-agent", &self.user_agent, 8192),
            ("originator", &self.originator, 256),
            ("session-id", &self.session_id, 512),
            ("thread-id", &self.thread_id, 512),
        ] {
            headers.insert(name, identity_header(raw, limit).ok_or_else(missing)?);
        }
        Ok(headers)
    }
}

#[derive(Clone)]
pub(crate) struct Target {
    pub client_id: ClientId,
    pub provider_id: String,
    pub provider_name: String,
    pub version: String,
    pub protocol: String,
    pub headers: HeaderMap,
    pub base_url: String,
    connection: provider_protocol::Connection,
    mapping: dsh::ModelMapping,
}
impl Target {
    pub fn redact(&self, text: &str) -> String {
        let mut result = text.to_owned();
        let mut secrets: Vec<&str> = self
            .headers
            .iter()
            .filter(|(name, _)| {
                matches!(
                    name.as_str(),
                    "authorization"
                        | "x-goog-api-key"
                        | "x-api-key"
                        | "cookie"
                        | "user-agent"
                        | "originator"
                        | "x-codex-installation-id"
                        | "session-id"
                        | "session_id"
                        | "thread-id"
                        | "thread_id"
                ) || self.connection.headers.contains_key(name.as_str())
            })
            .filter_map(|(_, value)| value.to_str().ok())
            .flat_map(|value| [value, value.strip_prefix("Bearer ").unwrap_or(value)])
            .chain(self.connection.query.values().map(String::as_str))
            .filter(|value| !value.is_empty())
            .collect();
        secrets.sort_by_key(|value| std::cmp::Reverse(value.len()));
        for secret in secrets {
            result = result.replace(secret, "[已隐藏]");
            let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
            result = result.replace(&encoded, "[已隐藏]");
            if let Ok(escaped) = serde_json::to_string(secret) {
                result = result.replace(&escaped[1..escaped.len() - 1], "[已隐藏]");
            }
        }
        result
    }
    pub fn url(&self, path: &str) -> Result<String> {
        let incoming = path
            .parse()
            .map_err(|_| AppError::new(code::PROVIDER, "测试接口无效"))?;
        let uri = if self.gemini() {
            super::gemini::target(&self.base_url, &incoming)
        } else {
            forward::target(&self.base_url, &incoming)
        }
        .map_err(|_| AppError::new(code::PROVIDER, "测试接口地址无效"))?;
        Ok(self.connection.query_uri(uri)?.to_string())
    }
    /// Whether the provider speaks Gemini's protocol, whose model is part of
    /// the address.
    pub fn gemini(&self) -> bool {
        self.connection.protocol == provider_protocol::Protocol::GeminiNative
    }
    /// Claude on Vertex AI, which has an address for each model and method.
    pub fn vertex(&self) -> Option<&str> {
        super::vertex::anthropic_provider(self.client_id, self.connection.protocol, &self.base_url)
            .then_some(self.base_url.as_str())
    }
    /// Where `payload` is posted. On Vertex AI the model and the method are
    /// in the address, so both leave the payload for it.
    pub fn address(&self, path: &str, payload: &mut serde_json::Value) -> Result<String> {
        let Some(base) = self.vertex() else {
            return self.url(path);
        };
        payload
            .as_object_mut()
            .and_then(|body| super::vertex::request(base, path, body))
            .ok_or_else(|| {
                AppError::new(
                    code::PROVIDER,
                    "Vertex AI 只接受带有效模型 ID 的 Messages 请求",
                )
            })
    }
    pub fn model(&self, requested: &str) -> String {
        self.mapping
            .resolve(requested)
            .unwrap_or(requested)
            .to_owned()
    }
    pub fn codex_metadata(&self) -> Option<serde_json::Value> {
        (self.client_id == ClientId::Codex).then(|| {
            serde_json::json!({"x-codex-installation-id":
                self.headers["x-codex-installation-id"].to_str().expect("validated installation ID")})
        })
    }
}
/// What pi's requests through a link to a gateway are sent upstream as: the
/// identity a test of one of its providers sends, of the same record.
pub(super) struct LinkedIdentity {
    user_agent: header::HeaderValue,
    /// Codex's originator and the id of its installation.
    codex: Option<(header::HeaderValue, header::HeaderValue)>,
}
impl LinkedIdentity {
    /// Puts the identity in place of pi's own in `headers`, which go
    /// upstream. Codex's thread is pi's session where pi names none: never
    /// the session or the thread recorded, which would send every
    /// conversation of pi's as one of Codex's.
    pub(super) fn apply(&self, headers: &mut HeaderMap) {
        headers.insert(header::USER_AGENT, self.user_agent.clone());
        let Some((originator, installation)) = &self.codex else {
            return;
        };
        headers.insert("originator", originator.clone());
        headers.insert("x-codex-installation-id", installation.clone());
        if !headers.contains_key("thread-id") && !headers.contains_key("thread_id") {
            if let Some(session) = ["session-id", "session_id"]
                .into_iter()
                .find_map(|name| headers.get(name))
                .cloned()
            {
                headers.insert("thread-id", session);
            }
        }
    }
    /// The id of Codex's installation, which a request for a response
    /// carries in its `client_metadata` as well.
    pub(super) fn installation(&self) -> Option<&str> {
        self.codex
            .as_ref()
            .and_then(|(_, installation)| installation.to_str().ok())
    }
}
#[derive(Clone)]
pub(crate) struct Candidate {
    pub id: String,
    pub queued: bool,
}
fn codex_installation(
    user_agent: &header::HeaderValue,
    home: Option<&Path>,
) -> Result<header::HeaderValue> {
    let invalid_ua = || {
        AppError::new(
            code::STATE,
            "已保存的 Codex User-Agent 格式无效，请先通过 Codex 完成一次正常请求",
        )
    };
    user_agent
        .to_str()
        .ok()
        .and_then(|ua| ua.split_once('/'))
        .filter(|(name, version)| {
            !name.trim().is_empty()
                && !name.chars().any(char::is_control)
                && !version.trim().is_empty()
        })
        .ok_or_else(invalid_ua)?;
    let home = home.ok_or_else(|| AppError::new(code::STATE, "尚未选择 Codex 配置目录"))?;
    let raw = storage::read_user_bounded(&home.join("installation_id"), 128)
        .map_err(|error| {
            AppError::new(
                code::STATE,
                &format!("无法读取 Codex installation_id：{}", error.message),
            )
        })?
        .ok_or_else(|| {
            AppError::new(
                code::STATE,
                "未找到 Codex installation_id，请先启动 Codex 后重试",
            )
        })?;
    let installation = std::str::from_utf8(&raw)
        .ok()
        .map(str::trim)
        .filter(|value| uuid::Uuid::parse_str(value).is_ok())
        .and_then(|value| header::HeaderValue::from_str(value).ok())
        .ok_or_else(|| {
            AppError::new(
                code::STATE,
                "Codex installation_id 格式无效，请检查当前 Codex 目录后重试",
            )
        })?;
    Ok(installation)
}
impl Gateway {
    pub(super) fn business_identity(&self, headers: &HeaderMap) -> Option<BusinessIdentity> {
        let user_agent = headers.get(header::USER_AGENT)?;
        if user_agent.is_empty() || user_agent.len() > 8192 {
            return None;
        }
        let codex = (self.client_id() == ClientId::Codex)
            .then(|| {
                let state = self.request_state();
                CodexIdentity::capture(headers, state.home.as_deref()?)
            })
            .flatten();
        Some(BusinessIdentity {
            user_agent: user_agent.as_bytes().to_vec(),
            codex,
        })
    }
    /// The identity pi's requests through a link to this gateway are sent
    /// upstream with: what a test of a provider sends, from the same record
    /// and as it is checked there. `None` on pi's own gateway, and where the
    /// record is not whole: nothing is made up in its place, and pi's
    /// requests go as they came.
    pub(super) fn linked_identity(&self) -> Option<LinkedIdentity> {
        let (user_agent, codex) = {
            let state = self.request_state();
            match self.client_id() {
                ClientId::Pi => return None,
                ClientId::Codex => {
                    let mut headers = state
                        .effective_codex_identity()?
                        .headers(state.home.as_deref())
                        .ok()?;
                    let user_agent = headers.remove(header::USER_AGENT)?;
                    let originator = headers.remove("originator")?;
                    (user_agent, Some((originator, state.home.clone())))
                }
                _ => {
                    let user_agent = state
                        .effective_user_agent()
                        .and_then(|raw| header::HeaderValue::from_bytes(raw).ok())
                        .filter(|value| !value.is_empty())?;
                    (user_agent, None)
                }
            }
        };
        // The installation is read with no lock held, as each test reads it.
        let codex = match codex {
            Some((originator, home)) => Some((
                originator,
                codex_installation(&user_agent, home.as_deref()).ok()?,
            )),
            None => None,
        };
        Some(LinkedIdentity { user_agent, codex })
    }
    pub(crate) fn test_endpoint(&self, id: &str, endpoint: Option<&str>) -> Result<String> {
        let state = self.request_state();
        let provider = state
            .store
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商已删除，请刷新列表"))?;
        let selected = endpoint.unwrap_or(&provider.base_url).trim_end_matches('/');
        std::iter::once(&provider.base_url)
            .chain(state.store.provider_endpoints.get(id).into_iter().flatten())
            .find(|url| url.trim_end_matches('/') == selected)
            .map(|url| url.trim_end_matches('/').to_owned())
            .ok_or_else(|| AppError::new(code::PROVIDER, "测试端点未配置或已删除，请重新选择"))
    }
    /// What says which model a test of a provider asks for where none is
    /// picked: those it is sent and no others, none where it is sent any, and
    /// whether Vertex AI is what answers at `endpoint`.
    pub(crate) fn test_defaults(&self, id: &str, endpoint: &str) -> Result<(Vec<String>, bool)> {
        let state = self.request_state();
        let provider = state
            .store
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商已删除，请刷新列表"))?;
        let client = self.client_id();
        let protocol = (state.store.grok_connections.get(id))
            .map_or_else(|| client.default_protocol(), |c| c.protocol);
        let vertex = (protocol == provider_protocol::Protocol::GeminiNative
            && super::gemini::vertex(endpoint))
            || super::vertex::anthropic_provider(client, protocol, endpoint);
        Ok((provider.allowed_models.clone().unwrap_or_default(), vertex))
    }
    /// The model a test asks the provider for where `requested` is: DeepSeek
    /// Harness's own names go by the provider's mapping.
    pub(crate) fn test_model(&self, id: &str, requested: &str) -> String {
        let state = self.request_state();
        (state.store.dsh_models.get(id))
            .and_then(|mapping| mapping.resolve(requested))
            .unwrap_or(requested)
            .to_owned()
    }
    /// Whether a provider of pi's speaks Gemini's protocol, which no
    /// fingerprint bank holds a model of.
    pub(crate) fn pi_gemini_provider(&self, id: &str) -> bool {
        self.client_id() == ClientId::Pi
            && self
                .request_state()
                .store
                .grok_connections
                .get(id)
                .is_some_and(|c| c.protocol == provider_protocol::Protocol::GeminiNative)
    }
    pub(crate) fn test_target_at(
        &self,
        id: &str,
        expected: Option<&str>,
        endpoint: Option<&str>,
    ) -> Result<Target> {
        let mut target = self.test_target(id, expected)?;
        target.base_url = self.test_endpoint(id, endpoint)?;
        // Both reads must refer to the same provider configuration.
        self.verify_test_version(id, &target.version)?;
        Ok(target)
    }
    pub(crate) fn detection_request_counts(
        &self,
        at: i64,
    ) -> Result<std::collections::BTreeMap<String, u64>> {
        let usage = self
            .0
            .usage
            .lock()
            .clone()
            .ok_or_else(|| AppError::new(code::STATE, "调用统计暂不可用，等待重新读取"))?;
        usage.recent_gateway_requests(self.client_id().usage_name(), at)
    }
    pub(crate) fn test_candidates(&self) -> Result<Vec<Candidate>> {
        let state = self.request_state();
        Ok(state
            .store
            .providers
            .iter()
            .map(|p| Candidate {
                id: p.id.clone(),
                // One that is sent requests as the mode stands, those it
                // only takes over included.
                queued: p.queued && state.store.serves(p),
            })
            .collect())
    }
    pub(crate) fn test_target(&self, id: &str, expected: Option<&str>) -> Result<Target> {
        // Before pi has sent anything through the gateway, the installed pi
        // says what it would send. Asked outside the state's lock: it runs pi.
        let recorded = self.client_id() != ClientId::Pi
            || self.request_state().effective_user_agent().is_some();
        let installed = if recorded {
            None
        } else {
            crate::pi_version::user_agent()
        };
        self.follow_keys();
        let state = self.request_state();
        if expected.is_some_and(|expected| self.view_revision(&state) != expected) {
            return Err(AppError::new(
                code::CONFLICT,
                "供应商配置已变化，请刷新测试窗口",
            ));
        }
        let provider = state
            .store
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商已删除，请刷新列表"))?;
        let connection = match self.client_id() {
            ClientId::Claude => provider_protocol::Connection {
                protocol: provider_protocol::Protocol::Messages,
                ..Default::default()
            },
            ClientId::Grok | ClientId::Dsh | ClientId::Pi => state
                .store
                .grok_connections
                .get(id)
                .cloned()
                .unwrap_or_default(),
            ClientId::Codex => provider_protocol::Connection::default(),
            ClientId::Agy => provider_protocol::Connection {
                protocol: provider_protocol::Protocol::GeminiNative,
                ..Default::default()
            },
        };
        let mut headers = if self.client_id() == ClientId::Codex {
            state
                .effective_codex_identity()
                .ok_or_else(|| {
                    AppError::new(
                        code::STATE,
                        "缺少完整 Codex 客户端身份，请先通过网关完成一次正常 Codex 请求，再运行测试",
                    )
                })?
                .headers(state.home.as_deref())?
        } else {
            let mut headers = HeaderMap::new();
            let user_agent = state
                .effective_user_agent()
                .and_then(|raw| header::HeaderValue::from_bytes(raw).ok())
                .or_else(|| installed.and_then(|agent| header::HeaderValue::from_str(&agent).ok()))
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    AppError::new(
                        code::STATE,
                        "请先通过该客户端完成一次正常请求，再运行供应商测试",
                    )
                })?;
            headers.insert(header::USER_AGENT, user_agent);
            headers
        };
        if provider.keyless() {
            return Err(AppError::new(code::ACCOUNT, super::dsh::official::NO_KEY));
        }
        connection.authenticate(&mut headers, &provider.token)?;
        if super::vertex::anthropic_provider(
            self.client_id(),
            connection.protocol,
            &provider.base_url,
        ) && super::vertex::headers(&mut headers, &provider.token).is_none()
        {
            return Err(AppError::new(code::PROVIDER, "API Key 格式无效"));
        }
        if self.client_id() == ClientId::Codex {
            let installation =
                codex_installation(&headers[header::USER_AGENT], state.home.as_deref())?;
            headers.insert("x-codex-installation-id", installation);
        }
        headers.insert(
            header::ACCEPT_ENCODING,
            header::HeaderValue::from_static("identity"),
        );
        Ok(Target {
            client_id: self.client_id(),
            provider_id: id.into(),
            provider_name: provider.name.clone(),
            version: provider.version.clone(),
            protocol: connection.protocol.name().into(),
            headers,
            base_url: provider.base_url.clone(),
            connection,
            mapping: if self.client_id() == ClientId::Dsh {
                state.store.dsh_models.get(id).cloned().unwrap_or_default()
            } else {
                Default::default()
            },
        })
    }
    pub(crate) fn verify_test_version(&self, id: &str, version: &str) -> Result<()> {
        self.follow_keys();
        if self
            .request_state()
            .store
            .providers
            .iter()
            .any(|p| p.id == id && p.version == version)
        {
            Ok(())
        } else {
            Err(AppError::new(
                code::CONFLICT,
                "供应商已修改或删除，请重新测试",
            ))
        }
    }
}
