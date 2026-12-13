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
//!
//! A request the user stopped is no failure of its provider's, and a failure
//! pi went on to try again counts as the try after it does: neither is a
//! success or an error (`verdict`). pi writes down that it will try again
//! before it waits to (`Retries`), and that the try was made is told only by
//! its answer, which a later sync may be the first to read: the failure read
//! before is then written again under its own id.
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
/// How a request that went directly ended that the user stopped: as the
/// gateway says of one its client gave up.
pub(super) const CANCELLED: &str = "cancelled";
/// How a failure ended that pi is known to have tried again.
pub(super) const RETRIED: &str = "retried";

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
/// provider from when each was the one signed in.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Vault {
    entries: Vec<VaultEntry>,
    providers: BTreeMap<String, VaultBook>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VaultBook {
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
    /// The account of `provider` signed in at `at`; before the first that
    /// was recorded, that first.
    /// Whether the accounts tell who held `provider`'s login when.
    pub(super) fn tracks(&self, provider: &str) -> bool {
        self.providers
            .get(provider)
            .is_some_and(|book| !book.activations.is_empty())
    }
    pub(super) fn account_at(&self, provider: &str, at: i64) -> Option<&VaultEntry> {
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

/// The session files of pi in `home`, wherever it writes them; none where
/// they cannot be listed.
pub(crate) fn session_files(home: &Path) -> Vec<PathBuf> {
    paths(home, std::env::var_os("PI_CODING_AGENT_SESSION_DIR")).unwrap_or_default()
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
/// A node for another client that the gateway wrote for a link is told by
/// when it did, whatever `models.json` holds now: it may have gone with its
/// link, or with pi's gateway, before the requests asked of it are read; a
/// node of that name the gateway never wrote, as where the link found one
/// of the user's in its place, is told by `models.json` alone.
#[derive(Debug, Default)]
pub(crate) struct Routes {
    providers: BTreeSet<String>,
    /// Models with an address of their own, and whether it is Vela's.
    models: BTreeMap<(String, String), bool>,
    /// pi's nodes for other clients the gateway wrote, and when.
    linked: super::pi_links::Written,
}
impl Routes {
    /// The routes of pi in `home`, with Vela's port and when pi's links'
    /// nodes were written as `data_dir` keeps it.
    pub(crate) fn load(home: &Path, data_dir: Option<&Path>) -> Self {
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
        Self::of(&models.unwrap_or_default(), port).with_links(super::pi_links::written(data_dir))
    }
    /// Takes pi's node for each client to go through Vela while `written`
    /// says the gateway had written it, and at no other time.
    pub(super) fn with_links(mut self, written: super::pi_links::Written) -> Self {
        self.linked = written;
        self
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
    /// Whether `model` of `provider` is asked through Vela `at`.
    fn through_vela(&self, (provider, model): &Lane, at: i64) -> bool {
        self.through(provider, model, at)
    }
    /// Whether `model` of `provider` was asked through Vela `at`, in
    /// milliseconds.
    pub(crate) fn through(&self, provider: &str, model: &str, at: i64) -> bool {
        match self.linked.get(provider) {
            Some(spans) => spans
                .iter()
                .any(|(from, until)| *from <= at && until.is_none_or(|until| at < until)),
            None => self
                .models
                .get(&(provider.to_owned(), model.to_owned()))
                .copied()
                .unwrap_or_else(|| self.providers.contains(provider)),
        }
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
    /// The record of the last answer, where it failed of a request that
    /// went directly, until it is known whether pi tried it again.
    #[serde(skip_serializing_if = "Retries::is_empty")]
    retries: Retries<Record>,
    /// The allowances providers said were used up, as read since a sync
    /// last took them.
    #[serde(skip)]
    pub(super) exhausted: Vec<Exhausted>,
}
impl State {
    pub(super) fn is_empty(&self) -> bool {
        self.session.is_none() && self.lanes.is_empty() && self.retries.is_empty()
    }
}

/// A provider's answer that the allowance of the login asking was used up,
/// as one of pi's failures tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Exhausted {
    pub provider: String,
    /// When the failure was written.
    pub at: i64,
    /// When the provider said the allowance comes back, where it did.
    pub resets_at: Option<i64>,
}

/// What a session file tells of pi trying a failed request again. pi
/// writes the failure, then entries that leave it out of what is asked
/// next: a `context_edit` with no replacement for it and one for each
/// result of its tools, and before it tries again a request that overflowed
/// the model's window, a compaction. It writes them before it waits and
/// before it compacts, either of which may end with no try, so they tell
/// of none: the try is told by its answer, written under the last of them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    default,
    bound(serialize = "T: Serialize", deserialize = "T: Deserialize<'de>")
)]
pub(crate) struct Retries<T> {
    /// The last answer's entry, where it failed and may be tried again,
    /// with what is kept of it.
    failed: Option<(String, T)>,
    /// The entries written since that leave it out.
    omitted: BTreeSet<String>,
}
impl<T> Default for Retries<T> {
    fn default() -> Self {
        Self {
            failed: None,
            omitted: BTreeSet::new(),
        }
    }
}
impl<T> Retries<T> {
    pub(crate) fn is_empty(&self) -> bool {
        self.failed.is_none() && self.omitted.is_empty()
    }
    /// Reads the entry `v`. Of an answer, what was kept of the failure it is
    /// the try again of, where it is one; a failure before an answer is
    /// tried again by none after it.
    pub(crate) fn read(&mut self, v: &Value) -> Option<T> {
        let id = v["id"].as_str().filter(|id| !id.is_empty());
        let after = v["parentId"]
            .as_str()
            .is_some_and(|parent| self.omitted.contains(parent));
        match v["type"].as_str() {
            Some("context_edit") if v.get("replacement").is_some_and(Value::is_null) => {
                let target = self
                    .failed
                    .as_ref()
                    .is_some_and(|(failed, _)| v["targetId"].as_str() == Some(failed));
                if let Some(id) = id.filter(|_| target || after) {
                    self.omitted.insert(id.to_owned());
                }
                None
            }
            Some("compaction") => {
                if let Some(id) = id.filter(|_| after) {
                    self.omitted.insert(id.to_owned());
                }
                None
            }
            Some("message") if v["message"]["role"] == "assistant" => {
                self.omitted.clear();
                let failed = self.failed.take();
                failed.filter(|_| after).map(|(_, kept)| kept)
            }
            _ => None,
        }
    }
    /// Keeps `kept` of the answer of the entry `id`, which failed: pi may try
    /// it again.
    pub(crate) fn fail(&mut self, id: &str, kept: T) {
        if !id.is_empty() {
            self.failed = Some((id.to_owned(), kept));
        }
    }
}

/// The records of the requests `v` tells of, an entry of a session file
/// written at `at`: the request of an answer, and the failure before it
/// where the answer is of pi's try again.
pub(super) fn parse(v: &Value, state: &mut State, at: i64, routes: &Routes) -> Vec<Record> {
    let Some(kind) = v["type"].as_str() else {
        return Vec::new();
    };
    if kind == "session" {
        state.session = v["id"].as_str().map(safe_id);
        return Vec::new();
    }
    let Some(session) = state.session.clone() else {
        return Vec::new();
    };
    let mut out: Vec<Record> = state
        .retries
        .read(v)
        .into_iter()
        .map(|mut failed| {
            failed.attempts[0].outcome = RETRIED.into();
            failed
        })
        .collect();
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
    let record = match (kind, role) {
        ("message", Some("assistant")) => own.and_then(|own| entry.answer(message, own)),
        // A tool may ask a model of its own, under the conversation's login.
        ("message", Some("toolResult")) => entry.aside(
            &message["usage"],
            lane(&message["provider"], &message["model"]).or(inherited),
            false,
        ),
        ("usage", _) => entry.aside(&v["usage"], lane(&v["provider"], &v["model"]), false),
        ("compaction" | "branch_summary", _) => entry.aside(&v["usage"], inherited, true),
        _ => None,
    };
    if let Some(r) = record
        .as_ref()
        .filter(|r| r.attempts[0].outcome == "failed")
    {
        state.retries.fail(id, r.clone());
        if let Some(resets_at) = allowance(message) {
            state.exhausted.push(Exhausted {
                provider: r.attempts[0].api_provider.clone().unwrap_or_default(),
                at,
                resets_at: resets_at.map(|after| at.saturating_add(after)),
            });
        }
    }
    out.extend(record);
    out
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
        let start = message["timestamp"].as_i64().unwrap_or(self.at);
        let through = self.routes.through_vela(&lane, start);
        let stop = message["stopReason"].as_str();
        let (failed, cancelled) = (stop == Some("error"), stop == Some("aborted"));
        // The gateway keeps a record of every try that failed through it,
        // and of every one its client gave up.
        if (failed || cancelled) && through {
            return None;
        }
        let response = response_id(message);
        let mut record = self.record(
            start,
            response,
            Some(lane),
            tokens(&message["usage"], message["api"].as_str()),
            if through { THROUGH_VELA } else { DIRECT },
        );
        record.completed = !(failed || cancelled);
        let attempt = &mut record.attempts[0];
        if let Some(model) = message["responseModel"].as_str().filter(|m| !m.is_empty()) {
            attempt.response_model = Some(model.to_owned());
        }
        // pi times the request itself, from when it was sent to its end.
        if let Some(took) = message["durationMs"]
            .as_u64()
            .filter(|took| *took <= LONGEST_MS as u64)
        {
            attempt.duration_ms = took;
        }
        attempt.reasoning_effort = effort(message);
        if failed {
            attempt.outcome = "failed".into();
            attempt.status = failure_status(message);
            attempt.error_code = failure_code(message);
        } else if cancelled {
            attempt.outcome = CANCELLED.into();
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
            Some(lane) if self.routes.through_vela(lane, self.at) => {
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
        // Of the output, as Vela counts it too.
        image_output: count("imageOutput").filter(|n| *n > 0),
        ..Tokens::default()
    }
}

/// The effort a request was asked with: as its provider names it where pi
/// says, else as pi does, whose `off` is no thinking at all.
fn effort(message: &Value) -> Option<String> {
    let known = |level: &Value| {
        let level = level.as_str()?.to_ascii_lowercase();
        let level = if level == "off" { "none".into() } else { level };
        super::sessions::EFFORTS
            .contains(&level.as_str())
            .then_some(level)
    };
    known(&message["providerThinkingLevel"]).or_else(|| known(&message["thinkingLevel"]))
}

/// The HTTP status a failed answer of pi's was given: pi begins the message
/// of one with it (`503: {…}`, `429 …`), and a diagnostic of it may hold it.
pub(crate) fn failure_status(message: &Value) -> Option<u16> {
    let text = message["errorMessage"]
        .as_str()
        .unwrap_or_default()
        .trim_start();
    let lead = text
        .get(..3)
        .filter(|lead| lead.bytes().all(|b| b.is_ascii_digit()))
        .filter(|_| !text[3..].starts_with(|c: char| c.is_ascii_alphanumeric()))
        .and_then(|lead| lead.parse().ok());
    let told = || {
        message["diagnostics"].as_array()?.iter().find_map(|d| {
            let code = &d["error"]["code"];
            code.as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .or_else(|| code.as_str()?.parse().ok())
                .filter(|status| (100..600).contains(status))
        })
    };
    lead.filter(|status| (100..600).contains(status))
        .or_else(told)
}

/// What a failed answer of pi's says of why, as a code such as
/// `rate_limit`: the code, status or type its provider's error names where
/// pi kept the error as it came, and otherwise a word for what its message
/// says, where it says something known.
pub(crate) fn failure_code(message: &Value) -> Option<String> {
    let text = message["errorMessage"].as_str()?;
    let body = text
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start_matches(':')
        .trim_start();
    let named = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        let error = if v["error"].is_object() {
            &v["error"]
        } else {
            &v
        };
        ["code", "status", "type"]
            .into_iter()
            .find_map(|key| code(error[key].as_str()?))
    });
    named.or_else(|| said(text).map(str::to_owned))
}
/// A code as `failure_code` gives it: a word or a few in small letters, and
/// nothing that could be text of its own, the name of a host or a key.
fn code(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    (!name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
    .then_some(name)
}
/// What an error's text says went wrong, as `failure_code` names it: the
/// allowance or the money of the login used up, too many requests, an
/// overloaded service, a connection that failed or one that timed out.
fn said(text: &str) -> Option<&'static str> {
    let text = text.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if allowance_said(&text)
        || any(&[
            "allowance",
            "insufficient_quota",
            "quota exceeded",
            "out of budget",
            "usage limit",
            "billing",
        ])
    {
        Some("quota_exhausted")
    } else if any(&["rate limit", "rate_limit", "too many requests"]) {
        Some("rate_limit")
    } else if any(&["overloaded"]) {
        Some("overloaded")
    } else if any(&["timed out", "timeout", "etimedout"]) {
        Some("timeout")
    } else if any(&[
        "fetch failed",
        "und_err",
        "econnreset",
        "econnrefused",
        "enotfound",
        "socket",
        "other side closed",
        "network",
        "terminated",
    ]) {
        Some("connection_error")
    } else {
        None
    }
}
/// Whether an error's text, in small letters, says the allowance of a plan
/// was used up: Google's words for its own, and those pi adds to them.
fn allowance_said(text: &str) -> bool {
    static SAID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"reached (?:your monthly|today's) .*?(?:allowance|limit)|monthly google ai ultra allowance reached").unwrap()
    });
    SAID.is_match(text)
}
/// Of a failed answer that says the allowance of its plan was used up, how
/// long after it the allowance comes back where pi wrote that (`Resets in
/// 12d 4h.`, `resets in 5h 18m`), in milliseconds; `None` for any other.
pub(crate) fn allowance(message: &Value) -> Option<Option<i64>> {
    let text = message["errorMessage"].as_str()?.to_ascii_lowercase();
    if !allowance_said(&text) {
        return None;
    }
    let Some((_, after)) = text.split_once("resets in ") else {
        return Some(None);
    };
    let mut total = 0i64;
    for word in after.split_whitespace() {
        let word = word.trim_end_matches(['.', ')', ',']);
        let Some(unit) = word.chars().last() else {
            break;
        };
        let Ok(n) = word[..word.len() - unit.len_utf8()].parse::<i64>() else {
            break;
        };
        let ms = match unit {
            'd' => 86_400_000,
            'h' => 3_600_000,
            'm' => 60_000,
            _ => break,
        };
        total = total.saturating_add(n.saturating_mul(ms));
    }
    Some((total > 0).then_some(total))
}

#[cfg(test)]
#[path = "pi_sessions_tests.rs"]
mod tests;
