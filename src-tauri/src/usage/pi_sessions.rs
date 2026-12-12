//! What pi's own session files tell of its use. A session file is a tree of
//! entries, one JSON object a line: every assistant message is one request,
//! whatever branch it is on, and the `usage`, `compaction` and
//! `branch_summary` entries and a tool's result may tell of requests besides.
//!
//! A fork or a clone copies the entries of the session it came from, ids and
//! times and all, and pi may rewrite a file whole. So a record's id is taken
//! from the entry, the time its request began and the answer's id, never from
//! the session, and a file is read again from its start whenever it is not
//! the file it was: what was read before is read into the same records.
//!
//! What went through Vela the gateway counts itself: such a request is one
//! with the gateway's record of it where the two can be told to be one, and
//! a failure of one is not written down here. What went to a provider
//! directly is counted from here alone.
use super::model::*;
use crate::{
    runtime::Runtime,
    storage::{self, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::{Path, PathBuf},
};

/// How a session record of pi's went. One that went through Vela may be one
/// with a gateway record (`dedup`); one that went directly never is.
pub(super) const THROUGH_VELA: &str = "session";
pub(super) const DIRECT: &str = "session_direct";
/// Of a summary or a tool's request whose way cannot be told: it is held
/// back for review and counted nowhere.
pub(super) const UNROUTED: &str = "session_unrouted";
/// The most session files one read lists.
const MOST_FILES: usize = 30_000;
/// The longest a request is taken to have lasted.
const LONGEST_MS: i64 = 86_400_000;

/// pi's figures take the shape of Antigravity's; `providers` names pi's own
/// providers, each account of one apart where Vela keeps its accounts, and
/// `vela` for what the gateway counted.
pub type PiUsageStats = super::antigravity::AntigravityUsageStats;

pub async fn get_pi_usage_stats(r: &Runtime, filter: Filter) -> Result<PiUsageStats> {
    let usage = r.usage.clone();
    let now_ms = now();
    tokio::task::spawn_blocking(move || usage.read(|db| db.pi_stats(&filter, now_ms)))
        .await
        .map_err(|_| failure("pi 统计查询中断"))?
}

// What is read of the accounts Vela keeps of pi's logins is all below.

/// pi's logins as Vela keeps them (`pi-accounts.json`, written by
/// `crate::pi_auth`): the saved accounts of every provider, and for each
/// provider the one signed in now and from when each was.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Vault {
    entries: Vec<VaultEntry>,
    providers: BTreeMap<String, VaultBook>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VaultBook {
    /// The account signed in now.
    active: Option<String>,
    /// From when each account was the one signed in.
    activations: Vec<Activation>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct VaultEntry {
    pub id: String,
    pub provider: String,
    pub name: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Activation {
    account: String,
    since_ms: i64,
}
impl Vault {
    /// What `data_dir` keeps; nothing where nothing can be read.
    pub(super) fn load(data_dir: &Path) -> Self {
        std::fs::read(data_dir.join("pi-accounts.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }
    fn entry(&self, id: &str) -> Option<&VaultEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }
    /// The account of `provider` signed in now.
    pub(super) fn active(&self, provider: &str) -> Option<&VaultEntry> {
        self.entry(self.providers.get(provider)?.active.as_deref()?)
    }
    /// The account of `provider` signed in at `at`; before the first that
    /// was recorded, that first.
    fn account_at(&self, provider: &str, at: i64) -> Option<&VaultEntry> {
        let spans = &self.providers.get(provider)?.activations;
        let span = spans
            .iter()
            .filter(|span| span.since_ms <= at)
            .max_by_key(|span| span.since_ms)
            .or_else(|| spans.iter().min_by_key(|span| span.since_ms))?;
        self.entry(&span.account)
    }
    /// Puts a row of pi's under its provider, `vela` for the gateway's
    /// records, and under the account then signed in where one was. The
    /// name of such a group is told back with it.
    pub(super) fn group(
        &self,
        row: &mut super::storage_v12::AntigravityAttemptRow,
    ) -> Option<(String, String)> {
        let provider = row.api_provider.take().unwrap_or_else(|| "vela".into());
        let account = self.account_at(&provider, row.time);
        let group = match account {
            Some(account) => format!("{provider}/{}", account.id),
            None => provider.clone(),
        };
        row.provider = Some(group.clone());
        row.final_provider = Some(group.clone());
        account.map(|account| (group, format!("{provider} · {}", account.name)))
    }
}

/// The session files pi keeps for `home`: flat in the directory it is told
/// to write them to (`PI_CODING_AGENT_SESSION_DIR`, passed as `variable`,
/// else `sessionDir` of its `settings.json`, either only where absolute),
/// and one directory for each working directory under its own `sessions`.
/// Both are read: sessions written before the directory was named stay
/// where they were.
pub(super) fn paths(home: &Path, variable: Option<OsString>) -> Result<Vec<PathBuf>> {
    let told = variable
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            let settings: Value =
                serde_json::from_slice(&std::fs::read(home.join("settings.json")).ok()?).ok()?;
            settings["sessionDir"]
                .as_str()
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
        });
    let own = home.join("sessions");
    let mut out = Vec::new();
    if let Some(dir) = told.as_ref().filter(|dir| **dir != own) {
        list(dir, 0, &mut out)?;
    }
    list(&own, 1, &mut out)?;
    out.sort();
    out.dedup();
    Ok(out)
}
/// The session files in `dir`, and in its directories `deeper` levels down.
fn list(dir: &Path, deeper: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.exists()
        || std::fs::symlink_metadata(dir)
            .map_err(storage::io_error)?
            .file_type()
            .is_symlink()
    {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir).map_err(storage::io_error)? {
        let entry = entry.map_err(storage::io_error)?;
        let kind = entry.file_type().map_err(storage::io_error)?;
        if kind.is_dir() && deeper > 0 {
            list(&entry.path(), deeper - 1, out)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|s| s == "jsonl") {
            if out.len() >= MOST_FILES {
                return Err(failure("会话文件数量超过单次同步限制"));
            }
            out.push(entry.path());
        }
    }
    Ok(())
}

/// Which of pi's providers send their requests to Vela: the gateway's own
/// `vela` node, and a node of `models.json` whose address is Vela's port on
/// this machine, or a model of a node whose own address is. It is read from
/// the files as they are at a sync, which tells of earlier requests too.
#[derive(Debug, Default)]
pub(super) struct Routes {
    providers: BTreeSet<String>,
    /// Models with an address of their own, and whether it is Vela's.
    models: BTreeMap<(String, String), bool>,
}
impl Routes {
    /// The routes of pi in `home`, with Vela's port as `data_dir` keeps it.
    pub(super) fn load(home: &Path, data_dir: Option<&Path>) -> Self {
        let read = |path: PathBuf| -> Option<Value> {
            serde_json::from_slice(&std::fs::read(path).ok()?).ok()
        };
        let port = data_dir
            .and_then(|dir| read(dir.join("gateway-listener.json")))
            .and_then(|listener| listener["port"].as_u64())
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or(crate::gateway::DEFAULT_SHARED_PORT);
        // `models.json` may hold comments and trailing commas.
        let models = std::fs::read_to_string(home.join("models.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&crate::gateway::pi::blank_jsonc(&text).0).ok());
        Self::of(&models.unwrap_or_default(), port)
    }
    pub(super) fn of(models: &Value, port: u16) -> Self {
        let vela = |base: &Value| {
            base.as_str().map(|base| {
                crate::gateway::loopback_address(base)
                    && url::Url::parse(base)
                        .ok()
                        .and_then(|url| url.port_or_known_default())
                        == Some(port)
            })
        };
        let mut routes = Self {
            providers: BTreeSet::from(["vela".to_owned()]),
            ..Self::default()
        };
        for (name, node) in models["providers"].as_object().into_iter().flatten() {
            if vela(&node["baseUrl"]) == Some(true) {
                routes.providers.insert(name.clone());
            }
            for model in node["models"].as_array().into_iter().flatten() {
                if let (Some(id), Some(through)) = (model["id"].as_str(), vela(&model["baseUrl"])) {
                    routes.models.insert((name.clone(), id.to_owned()), through);
                }
            }
        }
        routes
    }
    /// Whether `model` of `provider` is asked through Vela.
    fn through_vela(&self, (provider, model): &Lane) -> bool {
        self.models
            .get(&(provider.clone(), model.clone()))
            .copied()
            .unwrap_or_else(|| self.providers.contains(provider))
    }
}

/// A provider of pi's and a model of it.
type Lane = (String, String);
fn lane(provider: &Value, model: &Value) -> Option<Lane> {
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    Some((text(provider)?, text(model)?))
}

/// What a sync keeps of one session file between reads.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct State {
    /// The digest of the session's id, from the file's first line. A file
    /// without one is not pi's.
    session: Option<String>,
    /// The provider and model each entry was written under, by its id: an
    /// entry that names none is under its parent's. An old file whose
    /// entries have no ids keeps the last under the empty id.
    lanes: BTreeMap<String, Lane>,
}
impl State {
    pub(super) fn is_empty(&self) -> bool {
        self.session.is_none() && self.lanes.is_empty()
    }
}

/// The record of the request `v` tells of, an entry of a session file
/// written at `at`.
pub(super) fn parse(v: &Value, state: &mut State, at: i64, routes: &Routes) -> Option<Record> {
    let kind = v["type"].as_str()?;
    if kind == "session" {
        state.session = v["id"].as_str().map(safe_id);
        return None;
    }
    let session = state.session.clone()?;
    let id = v["id"].as_str().unwrap_or_default();
    let parent = v["parentId"].as_str().or(id.is_empty().then_some(""));
    let message = &v["message"];
    let role = message["role"].as_str();
    let inherited = parent.and_then(|parent| state.lanes.get(parent).cloned());
    let own = match (kind, role) {
        ("model_change", _) => lane(&v["provider"], &v["modelId"]),
        ("message", Some("assistant")) => lane(&message["provider"], &message["model"]),
        _ => None,
    };
    if let Some(current) = own.clone().or_else(|| inherited.clone()) {
        state.lanes.insert(id.to_owned(), current);
    }
    let entry = Entry {
        session: &session,
        id,
        at,
        routes,
    };
    match (kind, role) {
        ("message", Some("assistant")) => entry.answer(message, own?),
        // A tool may ask a model of its own, under the conversation's login.
        ("message", Some("toolResult")) => entry.aside(
            &message["usage"],
            lane(&message["provider"], &message["model"]).or(inherited),
            false,
        ),
        ("usage", _) => entry.aside(&v["usage"], lane(&v["provider"], &v["model"]), false),
        ("compaction" | "branch_summary", _) => entry.aside(&v["usage"], inherited, true),
        _ => None,
    }
}

/// An entry of a session file that may tell of a request.
struct Entry<'a> {
    session: &'a str,
    id: &'a str,
    /// When it was written.
    at: i64,
    routes: &'a Routes,
}
impl Entry<'_> {
    /// An assistant message: the answer to one request, or its failure.
    fn answer(&self, message: &Value, lane: Lane) -> Option<Record> {
        let through = self.routes.through_vela(&lane);
        let failed = matches!(message["stopReason"].as_str(), Some("error" | "aborted"));
        // The gateway keeps a record of every try that failed through it.
        if failed && through {
            return None;
        }
        let start = message["timestamp"].as_i64().unwrap_or(self.at);
        let response = response_id(message);
        let mut record = self.record(
            start,
            response,
            Some(lane),
            tokens(&message["usage"], message["api"].as_str()),
            if through { THROUGH_VELA } else { DIRECT },
        );
        let attempt = &mut record.attempts[0];
        if let Some(model) = message["responseModel"].as_str().filter(|m| !m.is_empty()) {
            attempt.response_model = Some(model.to_owned());
        }
        if failed {
            record.completed = false;
            attempt.outcome = "failed".into();
        }
        Some(record)
    }
    /// A request beside the conversation: what a tool, a summary or pi
    /// itself asked of `lane`, the model it names or else the one its
    /// branch was under. pi sums the two requests a summary may take into
    /// one, which no record of the gateway's is: one that went through Vela
    /// is counted there alone.
    fn aside(&self, usage: &Value, lane: Option<Lane>, summary: bool) -> Option<Record> {
        let tokens = tokens(usage, None);
        if !tokens.has_consumption() {
            return None;
        }
        let transport = match &lane {
            None => UNROUTED,
            Some(lane) if self.routes.through_vela(lane) => {
                if summary {
                    return None;
                }
                THROUGH_VELA
            }
            Some(_) => DIRECT,
        };
        Some(self.record(self.at, None, lane, tokens, transport))
    }
    fn record(
        &self,
        start: i64,
        response: Option<&str>,
        lane: Option<Lane>,
        tokens: Tokens,
        transport: &str,
    ) -> Record {
        let id = safe_id(&format!(
            "pi:{}:{start}:{}",
            self.id,
            response.unwrap_or_default()
        ));
        let (provider, model) = lane.unzip();
        let duration = if (start..=start.saturating_add(LONGEST_MS)).contains(&self.at) {
            (self.at - start) as u64
        } else {
            0
        };
        Record {
            id: id.clone(),
            client: "pi".into(),
            source: "pi".into(),
            started_at: start,
            finished_at: Some(self.at),
            session_id: Some(self.session.to_owned()),
            completed: true,
            attempts: vec![Attempt {
                id,
                requested_model: model.clone(),
                response_model: model,
                api_provider: provider,
                response_id: response.map(safe_id),
                tokens,
                started_at: start,
                duration_ms: duration,
                outcome: "completed".into(),
                transport: transport.into(),
                ..Attempt::default()
            }],
            ..Record::default()
        }
    }
}

/// What a session line's `usage` counts, in Vela's terms. Its `input`
/// leaves out what was read from or written to a cache, as Vela's does; its
/// `output` holds the reasoning, which it tells apart. A cache write is
/// told only by Messages, the one protocol whose answers always say it, so
/// another's nothing is no write said.
fn tokens(usage: &Value, api: Option<&str>) -> Tokens {
    let count = |key: &str| usage[key].as_u64();
    let input = count("input");
    let cache_read = count("cacheRead");
    let written = count("cacheWrite");
    let hour = count("cacheWrite1h").filter(|n| *n > 0);
    Tokens {
        inclusive_input: input.map(|input| {
            input
                .saturating_add(cache_read.unwrap_or(0))
                .saturating_add(written.unwrap_or(0))
        }),
        input,
        output: count("output"),
        reasoning: count("reasoning"),
        cache_read,
        cache_write: written.filter(|n| *n > 0 || api == Some("anthropic-messages")),
        cache_write_5m: hour
            .and(written)
            .map(|all| all.saturating_sub(hour.unwrap_or(0))),
        cache_write_1h: hour,
        ..Tokens::default()
    }
}

#[cfg(test)]
#[path = "pi_sessions_tests.rs"]
mod tests;
