//! pi's three files on the configuration page. `settings.json` and
//! `models.json` are handed over as they are on disk, as Claude Code's
//! settings are: the page masks their keys and custom header values and can
//! show them on request. The keys of the gateway's nodes in `models.json`
//! are its own token and other platforms' access keys, which never leave
//! here: the page is given a placeholder in their place, and a save puts the
//! key on disk back. `auth.json` is told only as a summary of its logins and
//! never leaves here whole.
//!
//! `settings.json` is strict JSON, saved under the lock pi takes around it.
//! `models.json` takes `//` comments and trailing commas, which are kept as
//! they are: what the page sends is what is written, the gateway's keys
//! aside. The gateway's nodes in it, `vela` and those of pi's links,
//! `vela-codex` and the like, are changed on the gateway page only.
use crate::{
    configuration::{self, CONFIG_FILE_LIMIT},
    errors::code,
    gateway::{ClientId, PI_NODES},
    locks::{DirLock, Terms},
    runtime::Runtime,
    storage::{self, AppError, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PiFileKey {
    Settings,
    Models,
    Auth,
}
impl PiFileKey {
    const ALL: [Self; 3] = [Self::Settings, Self::Models, Self::Auth];
    fn file(self) -> &'static str {
        match self {
            Self::Settings => "settings.json",
            Self::Models => "models.json",
            Self::Auth => "auth.json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiFileView {
    pub key: PiFileKey,
    /// `settings` and `models` as they are on disk, for the page to mask,
    /// with `HIDDEN_KEY` for the keys of the gateway's nodes; `auth` a
    /// masked summary, never the file.
    pub text: String,
    pub revision: String,
    pub read_only: bool,
    pub can_restore: bool,
    /// `models` only: the file holds one of the gateway's nodes, which only
    /// the gateway changes.
    pub managed_node: bool,
    /// `models` only: what pi may make of the text other than what it says,
    /// as a block comment it does not read.
    pub warning: Option<String>,
}

/// pi's own lock around `settings.json`: it takes a holder that has not
/// marked the lock for ten seconds for gone, and waits only a moment itself.
const SETTINGS_LOCK: Terms = Terms {
    stale: Duration::from_secs(15),
    wait: Duration::from_secs(3),
};
const CONFLICT: &str = "配置已被其他程序修改，草稿已保留。请重新读取后合并";
const MANAGED: &str = "vela 及 vela-* 接入节点由 Vela 网关管理，请在网关页修改";
const BLOCK_COMMENT: &str = "models.json 含区块注释（/* */），pi 可能读不出";
/// What the page is given in place of the key of one of the gateway's nodes.
pub(crate) const HIDDEN_KEY: &str = "（由 Vela 网关管理，不在此显示）";

fn path(home: &Path, key: PiFileKey) -> PathBuf {
    home.join(key.file())
}
fn backup(data: &Path, key: PiFileKey) -> PathBuf {
    data.join(format!("previous-{}", key.file()))
}
fn read_only() -> AppError {
    AppError::new(code::CONFIG, "auth.json 只读，请到账号页管理")
}
fn invalid(path: &str) -> AppError {
    AppError::new(code::CONFIG_TYPE, &format!("{path} 类型无效"))
}

/// pi's reading of `models.json` at the same offsets, and whether it holds a
/// block comment, which pi 1.9.0 does not take: it drops the whole file. The
/// gateway reads the file the same way when it writes its node.
pub(crate) use crate::gateway::pi::blank_jsonc;
/// `models.json` as pi reads it, or `None` where it cannot be read.
fn models(text: &str) -> Option<Value> {
    configuration::parse_object(&blank_jsonc(text).0).ok()
}
/// The gateway's nodes in `models`, by name.
fn vela(models: &Value) -> Option<Map<String, Value>> {
    let providers = models.get("providers")?.as_object()?;
    let nodes: Map<_, _> = PI_NODES
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), providers.get(*name)?.clone())))
        .collect();
    (!nodes.is_empty()).then_some(nodes)
}

/// Where the string that opens at `at` ends, past its closing quote, and
/// whether it was closed. A line end closes one left open, which JSON does
/// not let a string hold.
fn string_end(bytes: &[u8], mut at: usize) -> (usize, bool) {
    at += 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'"' => return (at + 1, true),
            b'\n' | b'\r' => return (at, false),
            _ => at += 1,
        }
    }
    (bytes.len(), false)
}
/// The keys of the gateway's nodes in `models.json`, in order, each with its
/// node: every string that stands as `providers.<node>.apiKey`. The text is
/// read as far as it goes, so that one pi cannot read keeps them too.
fn node_keys(text: &str) -> Vec<(&'static str, Range<usize>)> {
    /// An object or array the text is in, and the member it is the value
    /// of: none for the root and in an array.
    struct Open {
        array: bool,
        member: Option<String>,
    }
    let (blank, _) = blank_jsonc(text);
    let bytes = blank.as_bytes();
    let mut open: Vec<Open> = Vec::new();
    // The member of the innermost object, and whether its value is next.
    let (mut member, mut value) = (None::<String>, false);
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let in_object = open.last().is_some_and(|o| !o.array);
        match bytes[at] {
            b'"' => {
                let (end, closed) = string_end(bytes, at);
                if in_object && !value {
                    member = serde_json::from_str(&blank[at..end]).ok();
                } else if in_object && closed && member.as_deref() == Some("apiKey") {
                    if let [root, providers, node] = &open[..] {
                        let placed = !root.array
                            && root.member.is_none()
                            && !providers.array
                            && providers.member.as_deref() == Some("providers")
                            && !node.array;
                        let name = node
                            .member
                            .as_deref()
                            .and_then(|name| PI_NODES.iter().find(|n| **n == name))
                            .filter(|_| placed);
                        if let Some(name) = name {
                            out.push((*name, at..end));
                        }
                    }
                }
                at = end;
            }
            byte @ (b'{' | b'[') => {
                open.push(Open {
                    array: byte == b'[',
                    member: member.take().filter(|_| in_object && value),
                });
                value = false;
                at += 1;
            }
            b'}' | b']' => {
                open.pop();
                (member, value) = (None, false);
                at += 1;
            }
            b':' => {
                value = true;
                at += 1;
            }
            b',' => {
                (member, value) = (None, false);
                at += 1;
            }
            _ => at += 1,
        }
    }
    out
}
/// `HIDDEN_KEY` as `models.json` spells it.
fn hidden() -> String {
    serde_json::to_string(HIDDEN_KEY).expect("a string serializes")
}
/// `models.json` as the page is given it: each key of the gateway's nodes
/// replaced by `HIDDEN_KEY`, every other byte as it is.
fn hide(text: &str) -> String {
    let mut out = text.to_owned();
    for (_, span) in node_keys(text).into_iter().rev() {
        out.replace_range(span, &hidden());
    }
    out
}
fn managed() -> AppError {
    AppError::new(code::MANAGED, MANAGED)
}
/// The `models.json` the page sent, with the keys of the gateway's nodes
/// put back as `current`, the file on disk, holds them. The page only ever
/// had those nodes as `hide` gave them, so they have to be that still; a
/// file on disk that cannot be read has no node to keep, but a key it holds
/// where one of the nodes stands still goes back, and a placeholder with no
/// key to put back is refused.
fn reveal(current: Option<&[u8]>, text: &str) -> Result<String> {
    let disk = current.and_then(|bytes| std::str::from_utf8(bytes).ok());
    let shown = match (current, disk) {
        (Some(_), Some(disk)) => Some(hide(disk).into_bytes()),
        (bytes, _) => bytes.map(<[u8]>::to_vec),
    };
    keep_node(shown.as_deref(), text)?;
    // Of a node named more than once, the last, as pi reads it.
    let keys: BTreeMap<_, _> = disk
        .map(|disk| {
            node_keys(disk)
                .into_iter()
                .map(|(name, span)| (name, &disk[span]))
                .collect()
        })
        .unwrap_or_default();
    let mut out = text.to_owned();
    for (name, span) in node_keys(text).into_iter().rev() {
        if serde_json::from_str::<String>(&text[span.clone()])
            .ok()
            .as_deref()
            != Some(HIDDEN_KEY)
        {
            continue;
        }
        out.replace_range(span, keys.get(name).ok_or_else(managed)?);
    }
    keep_node(current, &out)?;
    Ok(out)
}

fn view(key: PiFileKey, text: String, revision: String, can_restore: bool) -> PiFileView {
    let text = match key {
        PiFileKey::Models => hide(&text),
        _ => text,
    };
    let node = key == PiFileKey::Models && models(&text).as_ref().and_then(vela).is_some();
    let warning = (key == PiFileKey::Models && blank_jsonc(&text).1).then(|| BLOCK_COMMENT.into());
    PiFileView {
        key,
        text,
        revision,
        read_only: false,
        can_restore,
        managed_node: node,
        warning,
    }
}

/// The logins in `auth.json` by provider: their kind and, for a sign-in,
/// whether its access token has expired. Nothing else is told.
fn summary(raw: Option<&[u8]>) -> String {
    let Some(raw) = raw else {
        return "{}\n".into();
    };
    let Ok(Value::Object(logins)) = serde_json::from_slice::<Value>(raw) else {
        return "auth.json 无法读取（内容已遮蔽）".into();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    let mut rows = Map::new();
    for (provider, login) in &logins {
        if provider.is_empty()
            || provider.len() > 160
            || !provider
                .chars()
                .all(|c| c.is_alphanumeric() || "_-/.:@".contains(c))
        {
            continue;
        }
        let row = match login.get("type").and_then(Value::as_str) {
            Some("oauth") => json!({
                "type": "oauth",
                "expired": login.get("expires").and_then(Value::as_f64).map(|at| at <= now),
            }),
            Some("api_key") => json!({ "type": "api_key" }),
            _ => json!({ "type": "unknown" }),
        };
        rows.insert(provider.clone(), row);
    }
    serde_json::to_string_pretty(&Value::Object(rows)).unwrap_or_default() + "\n"
}

fn check_settings(v: &Value) -> Result<()> {
    let check = |pointer: &str, valid: Valid| -> Result<()> {
        match v.pointer(pointer) {
            Some(x) if !valid(x) => Err(invalid(&pointer[1..].replace('/', "."))),
            _ => Ok(()),
        }
    };
    let strings = |x: &Value| x.as_array().is_some_and(|a| a.iter().all(Value::is_string));
    let count = |x: &Value| x.as_u64().is_some();
    let timeout = |x: &Value| x.is_number() || x == "disabled";
    for key in [
        "defaultProvider",
        "defaultModel",
        "defaultThinkingLevel",
        "cacheWarming",
        "steeringMode",
        "followUpMode",
        "externalEditor",
        "doubleEscapeAction",
        "treeFilterMode",
        "defaultProjectTrust",
        "sessionDir",
        "sessionShareDestination",
        "theme",
        "tuiMode",
        "transport",
        "httpProxy",
        "shellPath",
        "shellCommandPrefix",
    ] {
        check(&format!("/{key}"), &Value::is_string)?;
    }
    for key in [
        "/hideThinkingBlock",
        "/showHardwareCursor",
        "/enableSkillCommands",
        "/collapseChangelog",
        "/enableAnalytics",
        "/compaction/enabled",
        "/branchSummary/skipPrompt",
        "/retry/enabled",
    ] {
        check(key, &Value::is_boolean)?;
    }
    for key in [
        "enabledModels",
        "defaultTools",
        "npmCommand",
        "selfUpdateCommand",
        "extensions",
        "skills",
        "prompts",
        "themes",
    ] {
        check(&format!("/{key}"), &strings)?;
    }
    for key in [
        "/modelThinkingLevels",
        "/thinkingBudgets",
        "/notices",
        "/codemode",
        "/compaction",
        "/compaction/modelOverrides",
        "/branchSummary",
        "/terminal",
        "/images",
        "/markdown",
        "/retry",
        "/retry/provider",
        "/warnings",
    ] {
        check(key, &Value::is_object)?;
    }
    for key in [
        "/compaction/reserveTokens",
        "/compaction/keepRecentTokens",
        "/branchSummary/reserveTokens",
    ] {
        check(key, &count)?;
    }
    for key in [
        "/retry/maxRetries",
        "/retry/baseDelayMs",
        "/retry/maxAgentDelayMs",
        "/retry/provider/timeoutMs",
        "/retry/provider/maxRetries",
        "/retry/provider/maxRetryDelayMs",
    ] {
        check(key, &Value::is_number)?;
    }
    check("/httpIdleTimeoutMs", &timeout)?;
    check("/websocketConnectTimeoutMs", &timeout)?;
    check("/packages", &|x| {
        x.as_array().is_some_and(|a| {
            a.iter()
                .all(|p| p.is_string() || p.get("source").is_some_and(Value::is_string))
        })
    })?;
    if let Some(overrides) = v
        .pointer("/compaction/modelOverrides")
        .and_then(Value::as_object)
    {
        for (model, entry) in overrides {
            let at = format!("compaction.modelOverrides.{model}");
            let entry = entry.as_object().ok_or_else(|| invalid(&at))?;
            for key in ["reserveTokens", "keepRecentTokens"] {
                if entry.get(key).is_some_and(|x| !count(x)) {
                    return Err(invalid(&format!("{at}.{key}")));
                }
            }
        }
    }
    Ok(())
}

/// The shape pi checks `models.json` against: one field out of place and pi
/// drops every provider in the file.
fn check_models(v: &Value) -> Result<()> {
    let providers = v
        .get("providers")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::new(code::CONFIG_TYPE, "models.json 须有 providers 对象"))?;
    for (id, provider) in providers {
        let at = format!("providers.{id}");
        let provider = provider.as_object().ok_or_else(|| invalid(&at))?;
        fields(provider, &at, &["name", "baseUrl", "apiKey", "api"])?;
        if provider.get("oauth").is_some_and(|x| x != "radius") {
            return Err(invalid(&format!("{at}.oauth")));
        }
        if provider.get("authHeader").is_some_and(|x| !x.is_boolean()) {
            return Err(invalid(&format!("{at}.authHeader")));
        }
        if let Some(list) = provider.get("models") {
            let list = list
                .as_array()
                .ok_or_else(|| invalid(&format!("{at}.models")))?;
            for (i, model) in list.iter().enumerate() {
                let at = format!("{at}.models[{i}]");
                let model = model.as_object().ok_or_else(|| invalid(&at))?;
                if !model
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
                {
                    return Err(AppError::new(code::CONFIG_TYPE, &format!("{at} 缺少 id")));
                }
                fields(model, &at, &["name", "api", "baseUrl"])?;
                model_fields(model, &at, true)?;
            }
        }
        if let Some(overrides) = provider.get("modelOverrides") {
            let overrides = overrides
                .as_object()
                .ok_or_else(|| invalid(&format!("{at}.modelOverrides")))?;
            for (model, entry) in overrides {
                let at = format!("{at}.modelOverrides.{model}");
                let entry = entry.as_object().ok_or_else(|| invalid(&at))?;
                fields(entry, &at, &["name"])?;
                model_fields(entry, &at, false)?;
            }
        }
        model_fields(provider, &at, false)?;
    }
    Ok(())
}
/// Text fields pi takes only when they say something.
fn fields(item: &Map<String, Value>, at: &str, keys: &[&str]) -> Result<()> {
    for key in keys {
        if item
            .get(*key)
            .is_some_and(|x| x.as_str().is_none_or(str::is_empty))
        {
            return Err(invalid(&format!("{at}.{key}")));
        }
    }
    Ok(())
}
/// Whether a value is of the kind a field takes.
type Valid<'a> = &'a dyn Fn(&Value) -> bool;
/// What a provider, a model and an override of one have alike; `full` is a
/// model of the provider's own, whose price is all four rates or none.
fn model_fields(item: &Map<String, Value>, at: &str, full: bool) -> Result<()> {
    let wrong = |key: &str, valid: Valid| item.get(key).is_some_and(|x| !valid(x));
    let positive = |x: &Value| x.as_f64().is_some_and(|n| n > 0.0);
    let headers = |x: &Value| {
        x.as_object()
            .is_some_and(|h| h.values().all(Value::is_string))
    };
    let input = |x: &Value| {
        x.as_array()
            .is_some_and(|a| a.iter().all(|m| m == "text" || m == "image"))
    };
    let cost = |x: &Value| {
        x.as_object().is_some_and(|c| {
            ["input", "output", "cacheRead", "cacheWrite"]
                .iter()
                .all(|k| c.get(*k).map_or(!full, Value::is_number))
        })
    };
    let checks: [(&str, Valid); 7] = [
        ("reasoning", &Value::is_boolean),
        ("input", &input),
        ("contextWindow", &positive),
        ("maxTokens", &positive),
        ("cost", &cost),
        ("headers", &headers),
        ("compat", &Value::is_object),
    ];
    for (key, valid) in checks {
        if wrong(key, valid) {
            return Err(invalid(&format!("{at}.{key}")));
        }
    }
    Ok(())
}
/// Whether `text` can be saved as the file `key`; the error says where it
/// is wrong, never what it holds.
pub(crate) fn validate(key: PiFileKey, text: &str) -> Result<()> {
    if text.len() as u64 > CONFIG_FILE_LIMIT {
        return Err(AppError::new(code::FILE_SIZE, "配置超过大小限制"));
    }
    match key {
        PiFileKey::Settings => check_settings(&configuration::parse_object(text)?),
        PiFileKey::Models => check_models(&configuration::parse_object(&blank_jsonc(text).0)?),
        PiFileKey::Auth => Err(read_only()),
    }
}

/// Refuses a `models.json` whose nodes of the gateway's are not those on
/// disk: one added, removed or changed. A file on disk that cannot be read
/// has no node to keep.
fn keep_node(current: Option<&[u8]>, text: &str) -> Result<()> {
    let before = match current {
        None => None,
        Some(bytes) => match std::str::from_utf8(bytes).ok().and_then(models) {
            Some(file) => vela(&file),
            None => return Ok(()),
        },
    };
    if before != models(text).as_ref().and_then(vela) {
        return Err(managed());
    }
    Ok(())
}

pub(crate) fn read_at(home: &Path, data: &Path, key: PiFileKey) -> Result<PiFileView> {
    if key == PiFileKey::Auth {
        let raw = storage::read_user_bounded(&path(home, key), CONFIG_FILE_LIMIT)?;
        return Ok(PiFileView {
            key,
            text: summary(raw.as_deref()),
            revision: storage::revision(raw.as_deref()),
            read_only: true,
            can_restore: false,
            managed_node: false,
            warning: None,
        });
    }
    let missing: &[u8] = match key {
        PiFileKey::Settings => b"{}\n",
        _ => b"{\n  \"providers\": {}\n}\n",
    };
    let doc = configuration::read_file_doc(&path(home, key), &backup(data, key), missing, false)?;
    Ok(view(key, doc.text, doc.revision, doc.can_restore))
}
pub(crate) fn previous_at(data: &Path, key: PiFileKey) -> Result<PiFileView> {
    if key == PiFileKey::Auth {
        return Err(read_only());
    }
    let text = configuration::read_backup_text(
        &backup(data, key),
        "没有可恢复的配置",
        "历史配置不是 UTF-8",
    )?;
    let revision = storage::revision(Some(text.as_bytes()));
    Ok(view(key, text, revision, true))
}
fn save_with(
    home: &Path,
    data: &Path,
    key: PiFileKey,
    text: &str,
    expected: &str,
    terms: Terms,
) -> Result<PiFileView> {
    if key == PiFileKey::Auth {
        return Err(read_only());
    }
    validate(key, text)?;
    let target = path(home, key);
    // pi locks settings.json only in a directory that is there.
    let _lock = if key == PiFileKey::Settings && home.is_dir() {
        Some(
            DirLock::acquire(&home.join("settings.json.lock"), terms)?.ok_or_else(|| {
                AppError::new(code::BUSY, "pi 正在写入 settings.json，请稍后重试")
            })?,
        )
    } else {
        None
    };
    let text = if key == PiFileKey::Models {
        let current = storage::read_user_bounded(&target, CONFIG_FILE_LIMIT)?;
        if storage::revision(current.as_deref()) != expected {
            return Err(AppError::new(code::CONFLICT, CONFLICT));
        }
        reveal(current.as_deref(), text)?
    } else {
        text.to_owned()
    };
    storage::private_dir(data)?;
    let doc =
        configuration::save_file_doc(&target, &backup(data, key), &text, expected, None, CONFLICT)?;
    Ok(view(key, doc.text, doc.revision, doc.can_restore))
}
pub(crate) fn save_at(
    home: &Path,
    data: &Path,
    key: PiFileKey,
    text: &str,
    expected: &str,
) -> Result<PiFileView> {
    save_with(home, data, key, text, expected, SETTINGS_LOCK)
}
/// Puts back the file as it was before the last save, by the same checks as
/// a save: the gateway's nodes stay as they are on disk, keys and all. The
/// file it replaces becomes the one to put back next.
pub(crate) fn restore_at(
    home: &Path,
    data: &Path,
    key: PiFileKey,
    expected: &str,
) -> Result<PiFileView> {
    let previous = previous_at(data, key)?;
    save_at(home, data, key, &previous.text, expected)
}

/// What the configuration poll compares for pi: where its files are, and
/// how the three of them stand, by their metadata alone.
pub(crate) fn config_stamp(home: &Path) -> Result<(String, String, bool)> {
    let stamps: Vec<String> = PiFileKey::ALL
        .iter()
        .map(|key| {
            format!(
                "{:?}",
                storage::user_file_stamp(&path(home, *key), CONFIG_FILE_LIMIT).map_err(|e| e.code)
            )
        })
        .collect();
    Ok((
        home.to_string_lossy().into(),
        storage::digest(stamps.join("\n").as_bytes()),
        false,
    ))
}

fn places(r: &Runtime) -> Result<(PathBuf, PathBuf)> {
    Ok((r.home(ClientId::Pi)?, r.data.join("pi")))
}
pub fn read_pi_file(r: &Runtime, key: PiFileKey) -> Result<PiFileView> {
    let (home, data) = places(r)?;
    read_at(&home, &data, key)
}
pub fn read_previous_pi_file(r: &Runtime, key: PiFileKey) -> Result<PiFileView> {
    previous_at(&places(r)?.1, key)
}
pub async fn save_pi_file(
    r: &Arc<Runtime>,
    key: PiFileKey,
    text: String,
    expected_revision: String,
) -> Result<PiFileView> {
    let (home, data) = places(r)?;
    // Waiting out pi's lock blocks.
    tokio::task::spawn_blocking(move || save_at(&home, &data, key, &text, &expected_revision))
        .await
        .map_err(|_| AppError::new(code::PROCESS, "操作异常中断"))?
}
pub async fn restore_pi_file(
    r: &Arc<Runtime>,
    key: PiFileKey,
    expected_revision: String,
) -> Result<PiFileView> {
    let (home, data) = places(r)?;
    tokio::task::spawn_blocking(move || restore_at(&home, &data, key, &expected_revision))
        .await
        .map_err(|_| AppError::new(code::PROCESS, "操作异常中断"))?
}

#[cfg(test)]
#[path = "pi_config_tests.rs"]
mod tests;
