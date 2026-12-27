//! Account discovery preserves DSH login; managed routes synchronize transactionally.
use super::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct CatalogView {
    pub models: Vec<Value>,
    pub error: Option<String>,
}

fn account_token(home: &Path) -> Result<String> {
    account_token_in(text(&credentials_path(home))?.as_deref())
}

/// Where DSH keeps its logins.
pub(in crate::gateway) fn credentials_path(home: &Path) -> PathBuf {
    home.join(".credentials.yaml")
}

/// The token of the DeepSeek account DSH is signed in to, as `raw`, the text
/// of its credentials file, holds it: no other key ever stands in for it.
pub(in crate::gateway) fn account_token_in(raw: Option<&str>) -> Result<String> {
    let record = credentials(raw)?
        .get_mapping("records")
        .and_then(|r| r.get_mapping("deepseek-account-platform/default"))
        .filter(|r| string(r.get("kind")).as_deref() == Some("grant"))
        .and_then(|r| r.get_mapping("payload"))
        .filter(|r| r.get("version").and_then(|v| v.to_i64()) == Some(1))
        .filter(|r| string(r.get("issuer")).as_deref() == Some("https://platform.deepseek.com"));
    record
        .and_then(|r| string(r.get("token")))
        .filter(|v| !v.is_empty())
        .ok_or_else(|| error("请先在 DSH 登录官方账号，再刷新模型"))
}

/// The plugin DSH sends DeepSeek its own key with, by the id its settings go
/// by, and the variable it looks that key up by where they name none.
const OWN: &str = "llm-deepseek";
const OWN_KEY: &str = "DEEPSEEK_API_KEY";
/// The variable that sends the plugin elsewhere where its settings do not.
const OWN_BASE: &str = "DEEPSEEK_BASE_URL";
const NO_DSH: &str = "未找到 DeepSeek Harness，请先安装并打开一次";
pub(in crate::gateway) const NO_KEY: &str =
    "DeepSeek Harness 还没有 DeepSeek 官方 Key，请先在其中填写";
const ELSEWHERE: &str =
    "DeepSeek Harness 的 DeepSeek 官方线路已改到其他地址，请先在其中改回官方地址";
const UNREADABLE: &str = "DeepSeek Harness 的设置或凭据无法读取，请先在其中修复";
const ACCOUNT_ONLY: &str =
    "DeepSeek Harness 现在登录的是 DeepSeek 账号，没有官方 Key，请先在其中填写";

/// DeepSeek's own key as DSH holds it, and where.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::gateway) struct ApiKey {
    pub(in crate::gateway) key: String,
    source: KeyFile,
}
/// The files of DSH's home that say what `api_key` reads.
pub(in crate::gateway) fn key_files(home: &Path) -> [PathBuf; 4] {
    [
        credentials_path(home),
        home.join(".env"),
        home.join(PATCH),
        home.join("settings.yaml"),
    ]
}
/// The key of DeepSeek's own API DSH at `home` is set up with, or why there
/// is none to send. It is looked up as DSH does, as far as its files tell:
/// by the name its settings give it, among the credentials it keeps and then
/// in the `.env` of its home. What DSH was started with, and a `.env` of the
/// directory it was started in, cannot be seen from here. A key DSH sends
/// anywhere but to DeepSeek itself is none of DeepSeek's.
pub(in crate::gateway) fn api_key(home: &Path) -> std::result::Result<ApiKey, &'static str> {
    api_key_with(home, std::env::var(OWN_BASE).ok())
}
fn api_key_with(home: &Path, base: Option<String>) -> std::result::Result<ApiKey, &'static str> {
    if !home.is_dir() {
        return Err(NO_DSH);
    }
    let read = |path: PathBuf| text(&path).map_err(|_| UNREADABLE);
    let configs = own_configs(home).map_err(|_| UNREADABLE)?;
    let said = |key: &str| {
        let value = configs.iter().find_map(|config| string(config.get(key)));
        value.filter(|value| !value.trim().is_empty())
    };
    let environment = read(home.join(".env"))?;
    let variable = |name: &str| variable(environment.as_deref().unwrap_or_default(), name);
    let base = said("baseURL").or(base).or_else(|| variable(OWN_BASE));
    if base.is_some_and(|base| !crate::gateway::deepseek::own_origin(&base)) {
        return Err(ELSEWHERE);
    }
    let name = said("apiKeyEnv").unwrap_or_else(|| OWN_KEY.into());
    let kept = read(credentials_path(home))?;
    let kept = credentials(kept.as_deref()).map_err(|_| UNREADABLE)?;
    let kept = kept
        .get_mapping("refs")
        .and_then(|refs| string(refs.get(&name)));
    let sent = |key: Option<String>, source| {
        let key = key?.trim().to_owned();
        let whole = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_graphic());
        whole.then_some(ApiKey { key, source })
    };
    sent(kept, KeyFile::Credentials)
        .or_else(|| sent(variable(&name), KeyFile::Env))
        .ok_or(NO_KEY)
}
/// What the files above the profiles set the plugin of DeepSeek's own key to,
/// the one that is read last first.
fn own_configs(home: &Path) -> Result<Vec<Mapping>> {
    let mut configs = vec![];
    for (file, settings) in [("settings.yaml", true), (PATCH, false)] {
        let Some(raw) = text(&home.join(file))? else {
            continue;
        };
        let says = |line: &str| !line.trim().is_empty() && !line.trim_start().starts_with('#');
        if !raw.lines().any(says) {
            continue;
        }
        configs.extend(if settings {
            yaml(&raw)?
                .as_mapping()
                .ok_or_else(|| error("DSH settings 必须是映射"))?
                .get_mapping(OWN)
        } else {
            find_row(&sequence(&raw)?, OWN)?.and_then(|(_, row)| row.get_mapping("config"))
        });
    }
    Ok(configs)
}
/// The last value `raw`, the text of an environment file, gives `name`. The
/// other lines may be of any kind: they are not read.
fn variable(raw: &str, name: &str) -> Option<String> {
    raw.lines().rev().find_map(|line| {
        let named = line.trim_start().trim_start_matches("export ").trim_start();
        named
            .strip_prefix(name)?
            .trim_start()
            .starts_with('=')
            .then_some(())?;
        let mut values = crate::gateway::grok_import::environment(line).ok()?;
        values.remove(name)
    })
}
/// The last characters of `key`, which tell it from another without telling it.
pub(in crate::gateway) fn tail(key: &str) -> Option<&str> {
    (key.len() > 8).then(|| key.get(key.len() - 4..)).flatten()
}

/// DeepSeek's own key as DSH holds it, for the forms that offer to follow it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyView {
    /// Whether there is one a provider can send.
    pub available: bool,
    /// Its last four characters.
    pub masked: Option<String>,
    pub source: Option<KeyFile>,
    pub in_use: KeyUse,
    /// DSH is signed in to a DeepSeek account, which is no key.
    pub account: bool,
    /// Why there is none, and what the user can do.
    pub message: Option<String>,
}
/// The file of DSH's home the key is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyFile {
    /// `.credentials.yaml`.
    Credentials,
    /// `.env`.
    Env,
}
/// How many of DSH's profiles start their conversations on the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyUse {
    All,
    Some,
    None,
    /// The profiles do not tell.
    Unknown,
}
pub fn key_view(home: &Path) -> KeyView {
    let found = api_key(home);
    let account = account_token(home).is_ok();
    KeyView {
        available: found.is_ok(),
        masked: (found.as_ref().ok())
            .and_then(|found| tail(&found.key))
            .map(str::to_owned),
        source: found.as_ref().ok().map(|found| found.source),
        in_use: key_use(home, found.as_ref().ok()),
        account,
        message: found.err().map(|message| {
            let message = if message == NO_KEY && account {
                ACCOUNT_ONLY
            } else {
                message
            };
            message.into()
        }),
    }
}
/// How many of DSH's profiles start their conversations on `key`. One that
/// starts them with DeepSeek itself is on it unless its route brings a key of
/// its own.
fn key_use(home: &Path, key: Option<&ApiKey>) -> KeyUse {
    use crate::gateway::current::Kind;
    let store = super::super::model::Store::default();
    let environment = |name: &str| std::env::var(name).ok();
    let profiles = selection::profiles(home).unwrap_or_default();
    let (mut on, mut unknown) = (0, 0);
    for profile in &profiles {
        match selection::read_current(home, profile, &store, &[], &environment) {
            Ok(selected) if selected.current.state == Kind::Official => {
                let token = selected.pair.token.as_deref();
                on += usize::from(token.is_none() || token == key.map(|key| key.key.as_str()));
            }
            Ok(selected) if !matches!(selected.current.state, Kind::Unknown { .. }) => {}
            _ => unknown += 1,
        }
    }
    match on {
        0 if unknown > 0 || profiles.is_empty() => KeyUse::Unknown,
        0 => KeyUse::None,
        on if on == profiles.len() => KeyUse::All,
        _ => KeyUse::Some,
    }
}

fn official_token(home: &Path, store: &super::super::model::Store) -> Result<String> {
    if let Ok(token) = account_token(home) {
        return Ok(token);
    }
    if let Ok(found) = api_key(home) {
        return Ok(found.key);
    }
    store
        .providers
        .iter()
        .find(|p| !p.token.trim().is_empty() && crate::gateway::deepseek::official(&p.base_url))
        .map(|p| p.token.clone())
        .ok_or_else(|| error("请先在 DSH 登录官方账号或填写 DeepSeek 官方 Key，再刷新模型"))
}

pub(in crate::gateway) fn installed_version(home: &Path) -> Option<semver::Version> {
    installed(home).map(|(version, _)| version)
}

/// The version of the DSH found first, with the file that told it: the
/// `package.json` of its package, or the `Info.plist` of the app it is in.
pub(crate) fn installed(home: &Path) -> Option<(semver::Version, PathBuf)> {
    let mut roots = vec![home.to_owned(), home.join("runtime")];
    if let Some(paths) = std::env::var_os("PATH") {
        for path in std::env::split_paths(&paths) {
            for name in ["dsh", "dsh.cmd", "dsh.exe"] {
                if let Ok(binary) = std::fs::canonicalize(path.join(name)) {
                    roots.extend(binary.ancestors().take(9).map(Path::to_owned));
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    roots.push(PathBuf::from("/Applications/DeepSeek Harness.app/Contents"));
    installed_in(roots)
}

/// The version of the DSH `entry` starts, as [`installed`] tells it from the
/// directories `entry` really is in: for a `dsh` found off the PATH.
pub(crate) fn installed_from(entry: &Path) -> Option<(semver::Version, PathBuf)> {
    let binary = std::fs::canonicalize(entry).ok()?;
    installed_in(binary.ancestors().take(9).map(Path::to_owned).collect())
}

fn installed_in(roots: Vec<PathBuf>) -> Option<(semver::Version, PathBuf)> {
    for root in roots {
        #[cfg(target_os = "macos")]
        if let Ok(info) = plist::Value::from_file(root.join("Info.plist")) {
            if let Some(version) = info
                .as_dictionary()
                .and_then(|d| d.get("CFBundleShortVersionString"))
                .and_then(|v| v.as_string())
                .and_then(|v| semver::Version::parse(v).ok())
            {
                return Some((version, root.join("Info.plist")));
            }
        }
        for path in [
            root.join("package.json"),
            root.join("node_modules/@deepseek-ai/dsh/package.json"),
        ] {
            if let Ok(Some(raw)) = text(&path) {
                if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                    if value["name"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("@deepseek-ai/dsh"))
                    {
                        if let Some(version) = value["version"]
                            .as_str()
                            .and_then(|s| semver::Version::parse(s).ok())
                        {
                            return Some((version, path));
                        }
                    }
                }
            }
        }
    }
    None
}

fn parse_catalog(body: &Value, version: Option<&semver::Version>) -> Result<Vec<Value>> {
    let rows = body["data"]
        .as_array()
        .filter(|v| v.len() <= 4096)
        .ok_or_else(|| error("官方模型目录格式无效，请稍后重试"))?;
    let mut seen = BTreeSet::new();
    let mut models = vec![];
    for row in rows {
        let Some(id) = row["id"].as_str().filter(|id| models::valid_id(id)) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        if row
            .get("client_requirements")
            .is_some_and(|v| !v.is_object())
            || row
                .pointer("/client_requirements/deepseek-harness")
                .is_some_and(|v| !v.is_object())
        {
            continue;
        }
        let requirement = row.pointer("/client_requirements/deepseek-harness/min_version");
        let supported = match requirement {
            Some(minimum) => minimum
                .as_str()
                .and_then(|v| semver::Version::parse(v).ok())
                .zip(version)
                .is_some_and(|(minimum, current)| current >= &minimum),
            None => matches!(id, models::FLASH | models::PRO),
        };
        let capabilities = row.pointer("/api_capabilities/anthropic_messages");
        if !supported || !capabilities.is_some_and(Value::is_object) {
            continue;
        }
        if row
            .get("output_modalities")
            .is_some_and(|v| !v.as_array().is_some_and(|v| v.iter().any(|v| v == "text")))
        {
            continue;
        }
        let inputs = row
            .get("input_modalities")
            .cloned()
            .unwrap_or_else(|| json!(["text"]));
        let Some(inputs) = inputs.as_array() else {
            continue;
        };
        let inputs: Vec<_> = inputs
            .iter()
            .filter(|v| matches!(v.as_str(), Some("text" | "image")))
            .cloned()
            .collect();
        if inputs.is_empty() {
            continue;
        }
        let mut model = json!({"id":id, "name":row["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 256 && !n.chars().any(char::is_control)).unwrap_or(id), "input":inputs});
        for (from, to) in [
            ("context_window", "contextWindow"),
            ("max_output_tokens", "maxTokens"),
        ] {
            if let Some(value) = row.get(from) {
                if value
                    .as_u64()
                    .is_some_and(|n| n > 0 && n <= 9_007_199_254_740_991)
                {
                    model[to] = value.clone();
                }
            }
        }
        models::normalize(&mut model);
        models.push(model);
    }
    if models.is_empty() {
        return Err(error(
            "官方目录没有当前 DSH 版本支持的模型，请检查 DSH 更新后重试",
        ));
    }
    Ok(models)
}

async fn fetch_catalog(home: &Path, token: &str) -> Result<Vec<Value>> {
    request_catalog(
        "https://api.deepseek.com/models",
        installed_version(home),
        token,
    )
    .await
}
async fn request_catalog(
    url: &str,
    version: Option<semver::Version>,
    token: &str,
) -> Result<Vec<Value>> {
    let client = crate::download::direct_client(5, Some(5), "")
        .map_err(|_| error("无法查询官方模型目录"))?;
    let mut response = client
        .get(url)
        .header("x-dsh-auth-token", token)
        .bearer_auth(token)
        .header("Accept", "application/json")
        .header(
            "User-Agent",
            format!(
                "deepseek-harness/{}",
                version
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "unknown".into())
            ),
        )
        .send()
        .await
        .map_err(|_| error("官方模型目录查询失败，请检查网络后重试"))?;
    if !response.status().is_success() {
        return Err(error(
            if response.status() == reqwest::StatusCode::UNAUTHORIZED {
                "DSH 官方登录已失效，请重新登录后刷新模型"
            } else {
                "官方模型目录暂时不可用，请稍后重试"
            },
        ));
    }
    let mut bytes = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| error("官方模型目录读取失败，请重试"))?
    {
        if bytes.len() + chunk.len() > LIMIT as usize {
            return Err(error("官方模型目录超过大小限制"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let body = serde_json::from_slice(&bytes).map_err(|_| error("官方模型目录格式无效，请重试"))?;
    parse_catalog(&body, version.as_ref())
}

impl Gateway {
    pub async fn dsh_official_models(&self, home: &Path, refresh: bool) -> Result<CatalogView> {
        if self.0.client != ClientId::Dsh {
            return Err(error("此操作仅适用于 DSH"));
        }
        let mut failure = None;
        if refresh {
            let token = official_token(home, &self.0.inner.lock().store);
            let result = match &token {
                Ok(token) => fetch_catalog(home, token).await,
                Err(e) => Err(e.clone()),
            };
            let result = match result {
                Ok(models) => {
                    self.save_official_catalog(home, token.as_deref().unwrap(), models)
                        .await
                }
                Err(e) => Err(e),
            };
            failure = result.err().map(|e| e.message);
        }
        Ok(CatalogView {
            models: models::for_store(&self.0.inner.lock().store),
            error: failure,
        })
    }
    async fn save_official_catalog(
        &self,
        home: &Path,
        token: &str,
        models: Vec<Value>,
    ) -> Result<()> {
        let _lifecycle = self.0.lifecycle.lock().await;
        let _mutation = self.0.registry.mutation.lock();
        let current_token = official_token(home, &self.0.inner.lock().store);
        if current_token.as_deref().ok() != Some(token) {
            return Err(error("DSH 官方登录已变化，请重新刷新模型"));
        }
        let mut state = self.0.inner.lock();
        let mut next = state.store.clone();
        next.dsh_catalog = models;
        state.revision = commit_mapping(&self.0.data, home, &mut next, &state.revision)?;
        self.replace_store(&mut state, next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(id: &str) -> Value {
        json!({"id":id,"name":id,"context_window":1048576,"max_output_tokens":131072,"input_modalities":["text","image"],"api_capabilities":{"anthropic_messages":{}}})
    }
    const HELD: &str = "sk-test-credentials-a1b2";
    const BESIDE: &str = "sk-test-environment-c3d4";
    #[test]
    fn the_key_is_looked_up_as_dsh_does_and_only_while_it_goes_to_deepseek() {
        let own = format!("https://{}", "api.deepseek.com");
        let refs = |refs: &str| format!("version: 1\nrefs: {refs}\nrecords: {{}}\n");
        let held = refs(&format!("{{DEEPSEEK_API_KEY: {HELD}}}"));
        let named = refs(&format!("{{MINE: {HELD}}}"));
        let env =
            format!("# fixture\nDEEPSEEK_API_KEY=old\nexport DEEPSEEK_API_KEY=\"{BESIDE}\"\n");
        let patch = |config: &str| format!("- id: llm-deepseek\n  config: {config}\n");
        let sent = |env: &str, base: &str| format!("{env}DEEPSEEK_BASE_URL={base}\n");
        let in_credentials = Ok((HELD, KeyFile::Credentials));
        let in_env = Ok((BESIDE, KeyFile::Env));
        const CREDENTIALS: &str = ".credentials.yaml";
        const SETTINGS: &str = "settings.yaml";
        type Expected<'a> = std::result::Result<(&'a str, KeyFile), &'a str>;
        let cases: Vec<(Vec<(&str, String)>, Expected)> = vec![
            (vec![], Err(NO_KEY)),
            (vec![(CREDENTIALS, held.clone())], in_credentials),
            (vec![(".env", env.clone())], in_env),
            // What it keeps comes before its environment file.
            (
                vec![(CREDENTIALS, held.clone()), (".env", env.clone())],
                in_credentials,
            ),
            (
                vec![
                    (CREDENTIALS, refs("{DEEPSEEK_API_KEY: ''}")),
                    (".env", env.clone()),
                ],
                in_env,
            ),
            // Under the name its settings give it.
            (
                vec![
                    (CREDENTIALS, named.clone()),
                    (PATCH, patch("{apiKeyEnv: MINE}")),
                ],
                in_credentials,
            ),
            (
                vec![
                    (CREDENTIALS, held.clone()),
                    (PATCH, patch("{apiKeyEnv: MINE}")),
                ],
                Err(NO_KEY),
            ),
            (
                vec![
                    (CREDENTIALS, named.clone()),
                    (SETTINGS, "llm-deepseek: {apiKeyEnv: MINE}\n".into()),
                ],
                in_credentials,
            ),
            // Sent to DeepSeek by name, and sent elsewhere, by its settings
            // before its environment file.
            (
                vec![
                    (CREDENTIALS, held.clone()),
                    (PATCH, patch(&format!("{{baseURL: '{own}/beta'}}"))),
                ],
                in_credentials,
            ),
            (
                vec![
                    (CREDENTIALS, held.clone()),
                    (PATCH, patch("{baseURL: 'https://relay.example.invalid'}")),
                ],
                Err(ELSEWHERE),
            ),
            (
                vec![
                    (CREDENTIALS, held.clone()),
                    (".env", sent("", "http://api.deepseek.com")),
                ],
                Err(ELSEWHERE),
            ),
            (
                vec![
                    (CREDENTIALS, held.clone()),
                    (PATCH, patch(&format!("{{baseURL: '{own}'}}"))),
                    (".env", sent("", "https://relay.example.invalid")),
                ],
                in_credentials,
            ),
            (vec![(".env", sent(&env, &own))], in_env),
            // Not read is not taken for none, nor another line for its fault.
            (vec![(CREDENTIALS, "refs: [".into())], Err(UNREADABLE)),
            (
                vec![(CREDENTIALS, held.clone()), (PATCH, "- id: [".into())],
                Err(UNREADABLE),
            ),
            (vec![(".env", format!("{env}not a line of one\n"))], in_env),
        ];
        for (files, expected) in cases {
            let home = tempfile::tempdir().unwrap();
            for (name, text) in &files {
                std::fs::write(home.path().join(name), text).unwrap();
            }
            let found = api_key_with(home.path(), None);
            let found = found
                .as_ref()
                .map(|found| (found.key.as_str(), found.source));
            assert_eq!(found.map_err(|message| *message), expected, "{files:?}");
        }
        // Where Vela itself is told of another address.
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(CREDENTIALS), &held).unwrap();
        let elsewhere = api_key_with(home.path(), Some("https://relay.example.invalid".into()));
        assert_eq!(elsewhere.err(), Some(ELSEWHERE));
        assert_eq!(api_key(&home.path().join("gone")).err(), Some(NO_DSH));
        // DSH's model list is asked for with it too.
        let store = super::super::super::model::Store::default();
        assert_eq!(official_token(home.path(), &store).unwrap(), HELD);
    }
    #[test]
    fn the_key_is_told_by_its_end_and_by_the_profiles_that_start_on_it() {
        let (home, _parent, _gateway) = shared_profile_tests::fixture();
        let credentials = home.path().join(".credentials.yaml");
        let hold = |refs: &str, records: &str| {
            let text = format!("version: 1\nrefs: {refs}\nrecords: {records}\n");
            std::fs::write(&credentials, text).unwrap();
        };
        let desktop = home.path().join("profiles/desktop").join(PATCH);
        let choose = |provider: &str| {
            let row = format!(
                "- id: agent-default-model\n  config: {{provider: {provider}, model: fixture}}\n"
            );
            std::fs::write(&desktop, row).unwrap();
        };
        // Signed in with an account, which is no key of the API's.
        let account = "{deepseek-account-platform/default: {kind: grant, payload: {version: 1, issuer: 'https://platform.deepseek.com', token: fixture-account-token}}}";
        hold("{}", account);
        let view = key_view(home.path());
        assert_eq!((view.available, view.account), (false, true));
        assert_eq!(view.message.as_deref(), Some(ACCOUNT_ONLY));
        assert_eq!((view.masked, view.source), (None, None));

        hold(&format!("{{DEEPSEEK_API_KEY: {HELD}}}"), "{}");
        choose("deepseek-official");
        let view = key_view(home.path());
        assert_eq!((view.available, view.account), (true, false));
        assert_eq!(view.masked.as_deref(), Some("a1b2"));
        assert_eq!(
            (view.source, view.message),
            (Some(KeyFile::Credentials), None)
        );
        assert_eq!(view.in_use, KeyUse::All);
        choose("deepseek-account");
        assert_eq!(key_view(home.path()).in_use, KeyUse::Some);
        std::fs::write(
            home.path().join("settings.yaml"),
            "agent-default-model: {provider: deepseek-account}\n",
        )
        .unwrap();
        assert_eq!(key_view(home.path()).in_use, KeyUse::None);
        // Nothing of a key too short to be told by its end is told.
        hold("{DEEPSEEK_API_KEY: sk-test}", "{}");
        assert_eq!(key_view(home.path()).masked, None);
    }
    #[test]
    fn invalid_optional_capacity_keeps_model_and_valid_capacity() {
        for invalid in [json!(0), json!(-1), json!("unknown"), json!(null)] {
            let mut row = entry(models::FLASH);
            row["context_window"] = invalid;
            let parsed = parse_catalog(&json!({"data":[row]}), None).unwrap();
            assert_eq!(parsed[0]["id"], models::FLASH);
            assert!(parsed[0].get("contextWindow").is_none());
            assert_eq!(parsed[0]["maxTokens"], 131072);
        }
    }
    #[test]
    fn catalog_accepts_future_ids_only_with_compatible_requirements() {
        let mut future = entry("deepseek-future");
        future["client_requirements"] = json!({"deepseek-harness":{"min_version":"0.2.1"}});
        let body = json!({"data":[entry(models::FLASH), future, entry("unannounced")]});
        let version = semver::Version::parse("0.2.1").unwrap();
        let models = parse_catalog(&body, Some(&version)).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[1]["id"], "deepseek-future");
        assert_eq!(models[1]["contextWindow"], 1048576);
        assert_eq!(
            parse_catalog(&body, Some(&semver::Version::parse("0.2.1-rc.2").unwrap()))
                .unwrap()
                .len(),
            1
        );
        assert!(parse_catalog(&json!({"data":[]}), None).is_err());
        assert!(parse_catalog(
            &json!({"data":[{"id":models::FLASH,"client_requirements":false}]}),
            None
        )
        .is_err());
    }
    #[tokio::test]
    async fn successful_catalog_persists_without_invalidating_mapping_drafts_or_changing_profiles()
    {
        let (home, _parent, gateway) = shared_profile_tests::fixture();
        let path = home.path().join(".credentials.yaml");
        let raw = "version: 1\nrefs: {FIXTURE_KEY: fixture-provider-secret}\nrecords:\n  deepseek-account-platform/default:\n    kind: grant\n    payload: {version: 1, issuer: 'https://platform.deepseek.com', token: fixture-account-token}\n";
        std::fs::write(&path, raw).unwrap();
        let profile = std::fs::read(home.path().join("profiles/desktop").join(PATCH)).unwrap();
        let revision = gateway.view().revision;
        let token = account_token(home.path()).unwrap();
        let catalog = parse_catalog(&json!({"data":[entry(models::FLASH)]}), None).unwrap();
        gateway
            .save_official_catalog(home.path(), &token, catalog.clone())
            .await
            .unwrap();
        assert_eq!(gateway.view().revision, revision);
        let (store, _) =
            super::super::super::model::Store::load(&gateway.0.data.join("gateway.json")).unwrap();
        assert_eq!(store.dsh_catalog, catalog);
        assert_eq!(
            gateway
                .dsh_official_models(home.path(), false)
                .await
                .unwrap()
                .models,
            catalog
        );
        assert_eq!(
            std::fs::read(home.path().join("profiles/desktop").join(PATCH)).unwrap(),
            profile
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        assert!(gateway
            .save_official_catalog(home.path(), "expired-fixture-token", vec![])
            .await
            .is_err());
        assert_eq!(
            gateway
                .dsh_official_models(home.path(), false)
                .await
                .unwrap()
                .models,
            catalog
        );
    }
    #[tokio::test]
    async fn failed_refresh_retains_saved_catalog_and_does_not_change_credentials() {
        let (home, _parent, gateway) = shared_profile_tests::fixture();
        gateway.0.inner.lock().editable_mut().store.dsh_catalog =
            vec![json!({"id":"deepseek-future","name":"Future"})];
        let before = std::fs::read(home.path().join(".credentials.yaml")).unwrap();
        let result = gateway
            .dsh_official_models(home.path(), true)
            .await
            .unwrap();
        assert!(result.error.is_some());
        assert_eq!(result.models[0]["id"], "deepseek-future");
        assert_eq!(
            before,
            std::fs::read(home.path().join(".credentials.yaml")).unwrap()
        );
    }
    #[tokio::test]
    async fn listing_uses_account_header_and_refuses_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for redirect in [false, true] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/models", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 8192];
                let n = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..n]);
                assert!(request.contains("x-dsh-auth-token: fixture-account-token"));
                assert!(request.starts_with("GET /models "));
                let body = json!({"data":[entry(models::FLASH)]}).to_string();
                let response = if redirect {
                    "HTTP/1.1 302 Found\r\nLocation: https://example.invalid/models\r\nContent-Length: 0\r\n\r\n".into()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                socket.write_all(response.as_bytes()).await.unwrap();
            });
            let result = request_catalog(&url, None, "fixture-account-token").await;
            assert_eq!(result.is_err(), redirect);
            server.await.unwrap();
        }
    }
}
