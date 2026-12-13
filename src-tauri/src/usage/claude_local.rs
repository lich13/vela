//! What Vela itself adds to Claude's answer about an account's quota: the
//! periods last read, kept so that they outlast a read that fails and a
//! restart, and so that the next read tells which were reset ahead of their
//! time; the requests Claude Code wrote down as turned away before such a
//! reset, which tell when it was; what this machine's own sessions used
//! within each period; the months of the subscription; and the saved
//! accounts the answer can be asked for. Claude is only ever asked about the
//! account that is signed in: any other is answered with what was kept of it
//! while it was.
use super::{
    antigravity::{fmt_usd, WindowAcc},
    claude_cycles,
    claude_quota::{
        self, AccountOption, Extra, Refusal, Share, View, Window, WindowUsage, SIGNED_OUT,
    },
    model::{decimal, failure, now, safe_id},
    query, storage_v12,
    store::{self, Store},
};
use crate::storage::Result;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The name of the signed-in account where nothing tells a better one.
const UNNAMED: &str = "当前账号";

/// A saved account as the vault tells of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VaultAccount {
    /// `claude_auth::live::account_key` of the account.
    pub key: String,
    /// The name it is listed under: no token and no whole address.
    pub name: String,
    /// When its subscription began, as the vault last saw it recorded.
    pub subscription_created_at: Option<i64>,
}
/// Which saved account Claude Code was signed in to when, as the vault
/// recorded the changes.
pub(super) trait Timeline {
    /// The key of the account that was signed in at `at`.
    fn account_at(&self, at: i64) -> Option<&str>;
    /// Nothing was recorded: there is no telling one account's sessions
    /// from another's, and none are told apart.
    fn is_empty(&self) -> bool;
}
impl Timeline for crate::claude_auth::UsageTimeline {
    fn account_at(&self, at: i64) -> Option<&str> {
        crate::claude_auth::UsageTimeline::account_at(self, at)
    }
    fn is_empty(&self) -> bool {
        crate::claude_auth::UsageTimeline::is_empty(self)
    }
}
/// The timeline of a vault that recorded nothing.
#[cfg(test)]
struct Unrecorded;
#[cfg(test)]
impl Timeline for Unrecorded {
    fn account_at(&self, _: i64) -> Option<&str> {
        None
    }
    fn is_empty(&self) -> bool {
        true
    }
}
// The two functions below are all that reads the vault.

/// The accounts saved in the vault under `data_dir`, in its order.
fn vault_accounts(data_dir: &Path) -> Result<Vec<VaultAccount>> {
    Ok(crate::claude_auth::usage_accounts(data_dir)?
        .into_iter()
        .map(|account| VaultAccount {
            key: account.key,
            name: account.name,
            subscription_created_at: account.subscription_created_at,
        })
        .collect())
}
/// When each saved account was the one signed in, as the vault under
/// `data_dir` recorded it.
fn vault_timeline(data_dir: &Path) -> Result<crate::claude_auth::UsageTimeline> {
    crate::claude_auth::usage_timeline(data_dir)
}

/// One period as it is kept: what a window is told of it, with the used
/// share exact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KeptWindow {
    id: String,
    label: String,
    /// A decimal number, written as text.
    used: Decimal,
    resets_at: Option<i64>,
    starts_at: Option<i64>,
    /// When the period was seen to have been reset: the next read of it is
    /// told so as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restarted_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    severity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    locked_reason: Option<String>,
    /// The model the label names, which says whose sessions count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weekly_model: Option<String>,
}
impl KeptWindow {
    pub(super) fn of(window: &Window) -> Self {
        Self {
            id: window.id.clone(),
            label: window.label.clone(),
            used: window.used_decimal,
            resets_at: window.resets_at,
            starts_at: window.starts_at,
            restarted_at: window.restarted_at,
            severity: window.severity.clone(),
            locked_reason: window.locked_reason.clone(),
            weekly_model: window.weekly_model.clone(),
        }
    }
    pub(super) fn window(self) -> Option<Window> {
        let used_percent = self
            .used
            .to_string()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())?;
        Some(Window {
            id: self.id,
            label: self.label,
            used_percent,
            used_decimal: self.used,
            resets_at: self.resets_at,
            starts_at: self.starts_at,
            restarted_at: self.restarted_at,
            severity: self.severity,
            locked_reason: self.locked_reason,
            weekly_model: self.weekly_model,
            ..Default::default()
        })
    }
}
/// What is kept of the last read of an account: nothing a window was not
/// told, and no period that was not under way.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    account: Option<String>,
    plan: Option<String>,
    windows: Vec<KeptWindow>,
    #[serde(default)]
    extra: Option<Extra>,
    #[serde(default)]
    breakdown: Vec<Share>,
}
impl Snapshot {
    fn of(view: &View) -> Self {
        Self {
            // Kept masked: the whole address is told only as it is read.
            account: view.account.as_deref().and_then(claude_quota::masked),
            plan: view.plan.clone(),
            windows: view
                .windows
                .iter()
                .filter(|window| !window.idle)
                .map(KeptWindow::of)
                .collect(),
            extra: view.extra.clone(),
            breakdown: view.breakdown.clone(),
        }
    }
}
/// A time an account's subscription was seen to have begun.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Anchor {
    created_at: i64,
    /// When that was first seen. It decides nothing.
    seen_at: i64,
}
/// What is kept of one account between reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Kept {
    /// The last read and when it was.
    snapshot: Option<(Snapshot, i64)>,
    anchors: Vec<Anchor>,
}
/// What is kept of the account `key`. Anything kept that cannot be read is
/// as good as not kept: the next read replaces it.
fn kept(store: &Store, key: &str) -> Result<Kept> {
    let at = store
        .metadata_value(&format!("claude_quota_refreshed:{key}"))?
        .and_then(|at| at.parse::<i64>().ok());
    let snapshot = store
        .metadata_value(&format!("claude_quota:{key}"))?
        .and_then(|body| serde_json::from_str::<Snapshot>(&body).ok());
    let anchors = store
        .metadata_value(&format!("claude_subscription:{key}"))?
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_default();
    Ok(Kept {
        snapshot: snapshot.zip(at),
        anchors,
    })
}
/// Keeps what changed of the account `key`.
fn keep(
    store: &mut Store,
    key: &str,
    snapshot: Option<&(Snapshot, i64)>,
    anchors: Option<&[Anchor]>,
) -> Result<()> {
    let written = |_| failure("Claude 额度无法保存");
    if let Some((snapshot, at)) = snapshot {
        let body = serde_json::to_string(snapshot).map_err(written)?;
        store.save_metadata_value(&format!("claude_quota:{key}"), &body)?;
        store.save_metadata_value(&format!("claude_quota_refreshed:{key}"), &at.to_string())?;
    }
    if let Some(anchors) = anchors {
        let body = serde_json::to_string(anchors).map_err(written)?;
        store.save_metadata_value(&format!("claude_subscription:{key}"), &body)?;
    }
    Ok(())
}

/// The account an answer is of: the one asked for, and the signed-in one
/// where none was.
fn answered(live: &View, asked: Option<&str>) -> Option<String> {
    asked
        .map(str::to_owned)
        .or_else(|| live.identity.as_ref().map(|who| who.key.clone()))
}
/// The read kept as a later one is set against it: the windows it told, and
/// when it was.
fn last(kept: Option<&(Snapshot, i64)>) -> Option<(Vec<Window>, i64)> {
    let (snapshot, at) = kept?;
    let told = snapshot
        .windows
        .iter()
        .cloned()
        .filter_map(KeptWindow::window)
        .collect();
    Some((told, *at))
}
/// The read kept and the read `live`, by when each was, where the second is
/// a later read of the signed-in account, the answer is of that account, and
/// less of some period is used than the first told: `compose` takes that
/// period to have been reset between the two. None where nothing fell.
fn fell(live: &View, asked: Option<&str>, kept: &Kept) -> Option<(i64, i64)> {
    let who = live.identity.as_ref()?;
    if asked.is_some_and(|key| key != who.key) {
        return None;
    }
    let at = live.updated_at?;
    let (told, then) = last(kept.snapshot.as_ref())?;
    claude_quota::fell_since(Some((&told, then)), &live.windows, at).then_some((then, at))
}

/// The longest line of a session file read for an API error. Claude Code
/// writes one in a few thousand bytes, and a line of a conversation may be
/// many million.
const ERROR_LINE: u64 = 64 * 1024;
/// A request Claude turned away for a limit that was used up, as a line of a
/// session file tells of it, with what tells which way the request went.
struct Turned {
    refusal: Refusal,
    /// The record a sync makes of the line (`sessions::claude_error`), and
    /// its session.
    id: String,
    session: String,
}
/// What a line of a session file tells of such a request. None for the line
/// of any other error, and for one that leaves out when it was written,
/// which limit it was or when that resets.
fn turned(line: &[u8]) -> Option<Turned> {
    let line: Value = serde_json::from_slice(line).ok()?;
    if line["isApiErrorMessage"] != true || line["apiError"] != "usage_limit_reached" {
        return None;
    }
    let at = match &line["timestamp"] {
        Value::String(time) => chrono::DateTime::parse_from_rfc3339(time)
            .ok()?
            .timestamp_millis(),
        time => time.as_i64()?,
    };
    // Claude Code tells the limit twice over: the second stands in for
    // what the first leaves out.
    let told = |name: &str| {
        [
            &line["quotaLimits"],
            &line["apiErrorParams"]["rate_limit_info"],
        ]
        .into_iter()
        .map(|limits| &limits[name])
        .find(|value| !value.is_null())
    };
    let session = line["sessionId"].as_str()?;
    Some(Turned {
        refusal: Refusal::told(
            at,
            told("rateLimitType")?.as_str()?,
            told("resetsAt")?.as_i64()?,
        )?,
        id: safe_id(&format!(
            "claude:error:{session}:{}",
            line["uuid"].as_str()?
        )),
        session: safe_id(session),
    })
}
/// The requests Claude turned away for a used-up limit after `then` and no
/// later than `at`, as the session files under `home` tell that were written
/// to since `then`: a session's own file and those of its subagents.
fn turned_away(home: &Path, then: i64, at: i64) -> Vec<Turned> {
    use std::io::{BufRead, BufReader, Read};
    let mut files = Vec::new();
    // A file tells when it was written to by the second.
    let since = u64::try_from(then.div_euclid(1000)).unwrap_or(0);
    crate::events::session_files(&home.join("projects"), 0, since, &mut files);
    let mut found = Vec::new();
    let mut line = Vec::new();
    for (_, _, path) in files {
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        loop {
            line.clear();
            match (&mut reader).take(ERROR_LINE).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line.ends_with(b"\n") => {
                    if memchr::memmem::find(&line, crate::events::CLAUDE_API_ERROR).is_some() {
                        found.extend(
                            turned(&line)
                                .filter(|turned| then < turned.refusal.at)
                                .filter(|turned| turned.refusal.at <= at),
                        );
                    }
                }
                // Longer than any such line, or not written to its end yet.
                Ok(_) => {
                    if reader.skip_until(b'\n').is_err() {
                        break;
                    }
                }
            }
        }
    }
    found
}
/// The requests of the account `key` that Claude itself turned away for a
/// used-up limit after `then` and no later than `at`: those written down
/// while the account was the one signed in, where the timeline tells who was
/// when, as a session's use is counted; and not those a gateway sent on,
/// which another provider turned away. Whatever cannot be read tells of
/// none.
fn refusals(
    service: &super::Service,
    home: &Path,
    key: &str,
    timeline: &impl Timeline,
    then: i64,
    at: i64,
) -> Vec<Refusal> {
    let found: Vec<_> = turned_away(home, then, at)
        .into_iter()
        .filter(|turned| timeline.is_empty() || timeline.account_at(turned.refusal.at) == Some(key))
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    service
        .read(|db| {
            let mut direct = Vec::new();
            for turned in found {
                let through_gateway = store::claude_failure_through_gateway(
                    &db.connection,
                    &turned.id,
                    Some(&turned.session),
                    "claude",
                    turned.refusal.at,
                )?;
                if !through_gateway {
                    direct.push(turned.refusal);
                }
            }
            Ok(direct)
        })
        .unwrap_or_default()
}
/// Puts what was kept in place of what could not be read. A period that has
/// ended is left out and none is made up to follow it; the breakdown goes
/// with the seven days it is of.
fn restore(view: &mut View, (snapshot, at): (Snapshot, i64), now: i64) {
    view.windows = snapshot
        .windows
        .into_iter()
        .filter(|window| window.resets_at.is_some_and(|end| end > now))
        .filter_map(KeptWindow::window)
        .collect();
    view.breakdown = if view.windows.iter().any(|window| window.id == "seven_day") {
        snapshot.breakdown
    } else {
        Vec::new()
    };
    view.extra = snapshot.extra;
    view.account = view.account.take().or(snapshot.account);
    view.plan = view.plan.take().or(snapshot.plan);
    view.updated_at = Some(at);
    view.stale = true;
}
/// The saved accounts as the view lists them. One that is signed in and not
/// saved comes first, under the address of its login.
fn options(
    accounts: &[VaultAccount],
    current: Option<&str>,
    label: Option<String>,
) -> Vec<AccountOption> {
    let mut options: Vec<_> = accounts
        .iter()
        .map(|account| AccountOption {
            key: account.key.clone(),
            name: account.name.clone(),
            current: current == Some(account.key.as_str()),
        })
        .collect();
    if let Some(key) = current.filter(|key| accounts.iter().all(|account| account.key != *key)) {
        options.insert(
            0,
            AccountOption {
                key: key.to_owned(),
                name: label.unwrap_or_else(|| UNNAMED.into()),
                current: true,
            },
        );
    }
    options
}
/// A view as a window is told it, and what is to be kept in place of what
/// was, where that changed.
pub(super) struct Composed {
    pub view: View,
    snapshot: Option<(Snapshot, i64)>,
    anchors: Option<Vec<Anchor>>,
}
/// Makes the answer about the account `asked` for, or about the signed-in
/// one where none is, out of `live`, which is what reading the signed-in
/// account's quota came to, `kept`, which is what was kept of the account
/// the answer is of, the saved `accounts`, and `refusals`, the requests of
/// the signed-in account that Claude turned away since the read kept, as far
/// as anybody looked for them. Nothing is read or written here, and `now`
/// decides only which kept period has ended and which month of the
/// subscription is the current one.
pub(super) fn compose(
    live: View,
    asked: Option<&str>,
    kept: Kept,
    accounts: &[VaultAccount],
    refusals: &[Refusal],
    now: i64,
) -> Composed {
    let signed_in = live.identity.clone();
    let current = signed_in.as_ref().map(|who| who.key.as_str());
    let foreign = asked.filter(|key| Some(*key) != current);
    let key = foreign.or(current);
    let saved = key.and_then(|key| accounts.iter().find(|account| account.key == key));
    // An account nobody saved is not answered for, whatever is still kept
    // under its name.
    let kept = if foreign.is_some() && saved.is_none() {
        Kept::default()
    } else {
        kept
    };

    let mut anchors = kept.anchors;
    let mut began: Vec<i64> = anchors.iter().map(|anchor| anchor.created_at).collect();
    // What Claude Code recorded is the signed-in account's alone.
    let recorded = signed_in
        .as_ref()
        .filter(|_| foreign.is_none())
        .and_then(|who| who.subscription_created_at);
    let mut seen = false;
    for at in [
        recorded,
        saved.and_then(|account| account.subscription_created_at),
    ]
    .into_iter()
    .flatten()
    .filter(|at| *at <= now)
    {
        if claude_cycles::observe(&mut began, at) {
            anchors.push(Anchor {
                created_at: at,
                seen_at: now,
            });
            seen = true;
        }
    }
    anchors.sort_by_key(|anchor| anchor.created_at);

    let mut view = live;
    let mut snapshot = None;
    if foreign.is_some() {
        // Its own login is never asked with: what was kept of it is all
        // there is. The address of the signed-in account stays its own.
        let label = view.account.take();
        view = View {
            stale: true,
            ..Default::default()
        };
        if let Some(kept) = kept.snapshot {
            restore(&mut view, kept, now);
        }
        view.accounts = options(accounts, current, label);
    } else {
        // What was read is set against the read kept before it, which tells
        // the periods reset since and those reset before.
        if let (Some(_), Some(at)) = (&signed_in, view.updated_at) {
            let last = last(kept.snapshot.as_ref());
            claude_quota::resets_since(
                last.as_ref().map(|(told, at)| (told.as_slice(), *at)),
                &mut view.windows,
                at,
                refusals,
            );
        }
        let failed = view.error.as_deref().is_some_and(|said| said != SIGNED_OUT);
        if failed && !view.windows.is_empty() {
            // Held in memory since the last read that went through. A period
            // that has ended since is left out like one that was kept, and
            // the breakdown goes with the seven days it is of.
            view.windows
                .retain(|window| window.resets_at.is_none_or(|end| end > now));
            if !view.windows.iter().any(|window| window.id == "seven_day") {
                view.breakdown.clear();
            }
            view.stale = true;
        } else if failed {
            if let Some(kept) = kept.snapshot.filter(|_| signed_in.is_some()) {
                restore(&mut view, kept, now);
            }
        } else if let (None, Some(_), Some(at)) = (&view.error, &signed_in, view.updated_at) {
            if kept.snapshot.as_ref().is_none_or(|(_, kept)| at > *kept) {
                snapshot = Some((Snapshot::of(&view), at));
            }
        }
        view.accounts = options(accounts, current, view.account.clone());
    }
    view.subscription = claude_cycles::subscription(&began, now);
    view.account_key = key.map(str::to_owned);
    Composed {
        view,
        snapshot,
        anchors: seen.then_some(anchors),
    }
}

/// The stretch of one window that the sessions' use is counted over, and the
/// family its models are of where it is one model's week.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    start: i64,
    /// The first moment past it.
    end: i64,
    family: Option<&'static str>,
}
/// The stretch a window's use is counted over. None for a window that does
/// not tell both ends, for one that counts the use of a surface, which no
/// session of Claude Code is, and for a model's week where nothing here
/// knows the family of that model.
fn span(window: &Window) -> Option<Span> {
    if window.idle {
        return None;
    }
    let (start, end) = (window.starts_at?, window.resets_at?);
    let family = match &window.weekly_model {
        Some(model) => Some(
            model
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .find_map(crate::gateway::model_family)?,
        ),
        None if matches!(window.id.as_str(), "five_hour" | "seven_day") => None,
        None => return None,
    };
    (start < end).then_some(Span { start, end, family })
}
/// What the sessions used within one span.
#[derive(Default)]
pub(super) struct Tally {
    sum: WindowAcc,
    reasoning_reported: bool,
}
impl Tally {
    pub(super) fn add(&mut self, row: &storage_v12::AntigravityAttemptRow) {
        // A request is counted where its last attempt is, and is unpriced
        // where any of its attempts is.
        self.sum.requests += u64::from(row.is_final);
        self.sum.unpriced_requests += u64::from(row.is_final && row.request_unpriced);
        self.sum.tokens = self
            .sum
            .tokens
            .saturating_add(row.tokens.total().unwrap_or(0));
        self.sum.reasoning_tokens = self
            .sum
            .reasoning_tokens
            .saturating_add(row.tokens.reasoning.unwrap_or(0));
        self.reasoning_reported |= row.tokens.reasoning.is_some();
        self.sum.cost += row.cost.as_deref().and_then(decimal).unwrap_or_default();
    }
    pub(super) fn usage(self) -> WindowUsage {
        WindowUsage {
            requests: self.sum.requests,
            tokens: self.sum.tokens,
            reasoning_tokens: self.sum.reasoning_tokens,
            reasoning_reported: self.reasoning_reported,
            cost_usd: fmt_usd(self.sum.cost),
            unpriced_requests: self.sum.unpriced_requests,
        }
    }
}
/// What the sessions Claude Code ran on this machine without a gateway used
/// within each span: a request a gateway sent on went to another provider
/// and no quota of Claude's. A session does not record whether it ran on the
/// official login or an API key, so this is the use of the machine's direct
/// sessions and no account's exact use. Where the timeline tells who was
/// signed in when, only what ran while `key` was is counted.
fn direct_session_usage(
    c: &rusqlite::Connection,
    spans: &[Span],
    key: Option<&str>,
    timeline: &impl Timeline,
) -> Result<Vec<WindowUsage>> {
    let mut tallies: Vec<Tally> = spans.iter().map(|_| Tally::default()).collect();
    let from = spans.iter().map(|span| span.start).min();
    let until = spans.iter().map(|span| span.end).max();
    if let (Some(from), Some(until)) = (from, until) {
        storage_v12::scan_client_attempts(c, "claude", from, until - 1, None, |row| {
            if row
                .provider
                .as_deref()
                .is_some_and(|provider| provider != "session")
            {
                return Ok(());
            }
            if !timeline.is_empty() && timeline.account_at(row.time) != key {
                return Ok(());
            }
            let family = row.model.as_deref().and_then(crate::gateway::model_family);
            for (span, tally) in spans.iter().zip(&mut tallies) {
                let within = span.start <= row.time && row.time < span.end;
                if within && (span.family.is_none() || span.family == family) {
                    tally.add(&row);
                }
            }
            Ok(())
        })?;
    }
    Ok(tallies.into_iter().map(Tally::usage).collect())
}
/// What the spans last counted came to. The page asks every half minute,
/// and nothing is counted again until a record is written, a period moves
/// or another account is asked for.
#[derive(Default)]
pub(super) struct Memo(parking_lot::Mutex<Option<(MemoKey, Vec<WindowUsage>)>>);
/// The data version, the account, whether a timeline told accounts apart,
/// and the spans.
type MemoKey = (u64, Option<String>, bool, Vec<Span>);
impl Memo {
    pub(super) fn forget(&self) {
        *self.0.lock() = None;
    }
}
/// Tells each window what the machine's direct sessions used within it.
fn fill_usage(
    store: &Store,
    memo: &Memo,
    windows: &mut [Window],
    key: Option<&str>,
    timeline: &impl Timeline,
) -> Result<()> {
    // Sessions are told apart by account and nobody can tell which account
    // this is: whose use it would be cannot be said.
    if key.is_none() && !timeline.is_empty() {
        return Ok(());
    }
    let (counted, spans): (Vec<usize>, Vec<Span>) = windows
        .iter()
        .enumerate()
        .filter_map(|(index, window)| Some((index, span(window)?)))
        .unzip();
    if spans.is_empty() {
        return Ok(());
    }
    let memo_key = (
        query::version(&store.connection)?,
        key.map(str::to_owned),
        timeline.is_empty(),
        spans,
    );
    let held = memo
        .0
        .lock()
        .as_ref()
        .filter(|(held, _)| *held == memo_key)
        .map(|(_, usage)| usage.clone());
    let usage = match held {
        Some(usage) => usage,
        None => {
            let usage = direct_session_usage(&store.connection, &memo_key.3, key, timeline)?;
            *memo.0.lock() = Some((memo_key, usage.clone()));
            usage
        }
    };
    for (index, usage) in counted.into_iter().zip(usage) {
        windows[index].usage = Some(usage);
    }
    Ok(())
}

/// The answer about the account `asked` for, with `live` what the signed-in
/// account's quota came to and `home` the settings directory Claude Code
/// keeps its session files in. Whatever cannot be read of the vault, the
/// database or those files is left out of it: the quota itself is told all
/// the same.
fn assemble(
    service: &super::Service,
    live: View,
    asked: Option<&str>,
    home: &Path,
    now: i64,
) -> View {
    let data = &service.0.data_dir;
    let accounts = vault_accounts(data).unwrap_or_default();
    let timeline = vault_timeline(data).ok();
    assemble_with(
        service,
        live,
        asked,
        &accounts,
        timeline.as_ref(),
        home,
        now,
    )
}
fn assemble_with(
    service: &super::Service,
    live: View,
    asked: Option<&str>,
    accounts: &[VaultAccount],
    timeline: Option<&impl Timeline>,
    home: &Path,
    now: i64,
) -> View {
    let key = answered(&live, asked);
    let kept = key
        .as_deref()
        .and_then(|key| service.read(|db| kept(db, key)).ok())
        .unwrap_or_default();
    // The session files are read only once a period is seen to have fallen,
    // for the requests turned away before it was given back.
    let refused = match (fell(&live, asked, &kept), key.as_deref(), timeline) {
        (Some((then, at)), Some(key), Some(timeline)) => {
            refusals(service, home, key, timeline, then, at)
        }
        _ => Vec::new(),
    };
    let Composed {
        mut view,
        snapshot,
        anchors,
    } = compose(live, asked, kept, accounts, &refused, now);
    if let Some(key) = view
        .account_key
        .as_deref()
        .filter(|_| snapshot.is_some() || anchors.is_some())
    {
        // What is not kept now is kept by the next read: nothing is lost
        // that the answer needs.
        let _ = service.query(|db| keep(db, key, snapshot.as_ref(), anchors.as_deref()));
    }
    if let Some(timeline) = timeline {
        let key = view.account_key.as_deref();
        let windows = &mut view.windows;
        let _ = service.read(|db| fill_usage(db, &service.0.claude_usage, windows, key, timeline));
    }
    view
}
/// The answer as the tray menu tells it. A login that ran out is only Claude
/// Code not running for a while: where the periods last read stand in for
/// it, the time they were read says how old they are, and nothing more is
/// said. Any other failure is told beside them.
pub(super) fn for_tray(mut view: View) -> View {
    if view.stale
        && !view.windows.is_empty()
        && view.error.as_deref() == Some(claude_quota::EXPIRED)
    {
        view.error = None;
    }
    view
}
/// Answers a window about the account it asked for. `read` asks Claude
/// about the signed-in account and `signed_in` only tells who that is;
/// neither is begun unless it is needed, so that asking about any other
/// account reaches nobody. `home` is the settings directory of the Claude
/// Code both are of.
pub(super) async fn answer(
    service: &super::Service,
    asked: Option<String>,
    home: PathBuf,
    signed_in: impl std::future::Future<Output = View>,
    read: impl std::future::Future<Output = View>,
) -> View {
    let asked = asked.filter(|key| !key.is_empty());
    let live = match &asked {
        None => read.await,
        Some(key) => {
            let held = signed_in.await;
            if held.identity.as_ref().is_some_and(|who| who.key == *key) {
                read.await
            } else {
                held
            }
        }
    };
    let service = service.clone();
    // Told as it was read, should putting the rest together fall through.
    let plain = live.clone();
    tokio::task::spawn_blocking(move || assemble(&service, live, asked.as_deref(), &home, now()))
        .await
        .unwrap_or(plain)
}

#[cfg(test)]
#[path = "claude_local_tests.rs"]
mod tests;
