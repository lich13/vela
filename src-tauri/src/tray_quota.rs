//! The tray icon's menu: what is left of the quota of every account that is
//! signed in, and Quit. Each time the menu opens the accounts' own services
//! are asked, and the rows change as the answers come, also while the menu is
//! open. Nothing is asked while it is closed; what someone else saves of an
//! Antigravity account meanwhile is listed.
use crate::{
    core,
    errors::code,
    gateway::ClientId,
    instances,
    runtime::Runtime,
    tray_quota_rpc::{
        TrayQuotaAccount, TrayQuotaBounds, TrayQuotaClient, TrayQuotaPeriod, TrayQuotaResponse,
        TrayQuotaTrack,
    },
    usage::{
        antigravity::quota::{Periods, Without},
        claude_quota, codex_quota, commands, grok_quota,
        model::{decimal_from_f64, failure, now as now_ms},
        QuotaRound, Remaining,
    },
};
use chrono::{Datelike, Local, TimeZone, Timelike};
use parking_lot::Mutex;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    AppHandle, Wry,
};
use tokio::sync::broadcast::error::RecvError;

/// The ID of the menu's Quit.
pub(crate) const QUIT: &str = "quit";
/// What the ID of every row of the quota starts with. One that can be chosen
/// opens the usage page.
pub(crate) const ROW: &str = "quota-";
/// Where the rows of the quota start in the menu: they are its first, and
/// its separator and Quit come after them.
const FIRST: usize = 0;
/// How many cells a bar has where the menu shows text alone.
const CELLS: usize = 8;
/// How many it has where the menu draws the row.
const DRAWN: usize = 12;
const READING: &str = "读取中…";
const NOBODY: &str = "没有已登录的官方账号";
const UNSUPPORTED_TRAY_QUOTA: &str = "当前实例版本过低，升级后支持";
const OFFLINE_TRAY_QUOTA: &str = "实例未连接，打开菜单时重连";
const TRAY_QUOTA_CMD: &str = "get_tray_quota";
/// What a named track heading starts with in plain text.
const TRACK_INDENT: &str = "  ";
/// What every period or note row under a title starts with.
const INDENT: &str = "    ";

/// The clients, in the order the menu lists them.
#[derive(Clone, Copy)]
enum Client {
    Codex,
    Claude,
    Antigravity,
    Grok,
    Pi,
}
const CLIENTS: [Client; 5] = [
    Client::Codex,
    Client::Claude,
    Client::Antigravity,
    Client::Grok,
    Client::Pi,
];

/// What is being done about a client's accounts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Reading {
    #[default]
    Idle,
    /// They are being listed, and nobody is asked.
    Listing,
    /// They are being listed, and the menu opened meanwhile: once they are,
    /// each is asked.
    ListingThenAsking,
    /// They are being listed and each asked.
    Asking,
}
impl Reading {
    /// What follows when the accounts are to be read, with `ask` each asked
    /// for its quota as well, and whether a reading is to be started for it.
    /// One that is under way is not started again: a listing goes on to ask
    /// where it was asked to, and an asking is left to answer.
    fn begin(self, ask: bool) -> (Self, bool) {
        match (self, ask) {
            (Self::Idle, false) => (Self::Listing, true),
            (Self::Idle, true) => (Self::Asking, true),
            (Self::Listing, true) => (Self::ListingThenAsking, false),
            (under_way, _) => (under_way, false),
        }
    }
    /// What follows when a reading has done what it set out to, and whether
    /// it goes on to ask.
    fn end(self) -> (Self, bool) {
        match self {
            Self::ListingThenAsking => (Self::Asking, true),
            _ => (Self::Idle, false),
        }
    }
}
/// An account as the menu lists it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Account {
    /// What tells it from the other accounts of its client.
    id: String,
    title: Title,
    /// When its quota was last successfully fetched (Unix ms).
    refreshed_at: Option<i64>,
    /// The tracks under the title; each period in a track gets its own row.
    tracks: Vec<Track>,
    /// What is said under them: that the account is being read, or why it
    /// could not be.
    note: Option<String>,
}
/// Whose the rows under it are.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Title {
    client: &'static str,
    name: Option<String>,
    plan: Option<String>,
    /// The account the client is signed in to, where it lists more than one.
    current: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    refreshed_at: Option<String>,
}
impl Title {
    /// `client · name（plan）`, with a mark on the account signed in to and
    /// when its quota was last refreshed.
    fn text(&self) -> String {
        let mut text = self.client.to_owned();
        if let Some(name) = &self.name {
            text.push_str(" · ");
            text.push_str(name);
        }
        if let Some(plan) = &self.plan {
            text.push_str(&format!("（{plan}）"));
        }
        if self.current {
            text.push_str(" ✓");
        }
        if let Some(refreshed) = &self.refreshed_at {
            text.push_str("   ");
            text.push_str(refreshed);
        }
        text
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bounds {
    Range(i64, i64),
    Until(i64),
}
#[derive(Clone, Debug, PartialEq)]
struct PeriodItem {
    label: String,
    bounds: Option<Bounds>,
    remaining: Option<Decimal>,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Track {
    /// Named track heading (e.g. Antigravity's "Gemini", "Claude / GPT"); `None` for single-track clients.
    name: Option<&'static str>,
    /// What each period is called, its local bounds, and the percentage left.
    periods: Vec<PeriodItem>,
}
impl Track {
    fn of(periods: Vec<Remaining>) -> Self {
        Self {
            name: None,
            periods: periods
                .into_iter()
                .map(|period| PeriodItem {
                    label: period.label,
                    bounds: period.window.map(|(start, end)| Bounds::Range(start, end)),
                    remaining: Some(period.remaining),
                })
                .collect(),
        }
    }
}
impl Account {
    /// The account could not be read, and why is said under what was read of
    /// it before, which still holds. A login that is `over` is the exception:
    /// only that is said of it.
    fn failed(&mut self, why: String, over: bool) {
        if over {
            self.tracks.clear();
            self.refreshed_at = None;
            self.title.refreshed_at = None;
        }
        self.note = Some(why);
    }
}
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Separator,
    Row(Row),
}
/// A row of the menu.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// What it says. Where the menu shows text alone this is the row; where
    /// it draws the row from `style`, this is still what is read out and
    /// searched.
    text: String,
    /// A title or track heading only says whose the rows under it are, and
    /// cannot be chosen.
    enabled: bool,
    style: Style,
}
/// How an entry is drawn where the menu draws more than text. The menu is told
/// as JSON: see `native/tray_menu.swift`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Style {
    #[cfg(any(target_os = "macos", test))]
    Separator,
    Title(Title),
    Track {
        name: &'static str,
    },
    /// One period of an account: its label, percentage, bar, and optional window.
    Detail(Gauge),
    /// Whatever else is said: that an account is being read, why it could
    /// not be, that nobody is signed in. It is drawn as the text it is.
    Plain,
}
/// A period in a row: what it is called, its compact local window, and what is
/// left of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Gauge {
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    period: Option<String>,
    left: Option<Left>,
}
/// What is left of a period, as a normalized decimal string and a bar. The bar
/// is empty only at 0% and full only at 100%, with 1..=cells-1 filled between.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Left {
    percent: String,
    /// How many cells of the bar that is drawn are filled.
    filled: usize,
    tone: Tone,
}
/// What the colour of a bar says of how little is left.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Tone {
    Normal,
    /// A fifth is left, or less.
    Orange,
    /// A tenth, or less.
    Red,
}
impl Left {
    fn from_decimal(value: Decimal) -> Self {
        use rust_decimal::RoundingStrategy;
        let clamped = value.clamp(Decimal::ZERO, Decimal::ONE_HUNDRED);
        let shown = if clamped <= Decimal::ZERO {
            Decimal::ZERO
        } else if clamped >= Decimal::ONE_HUNDRED {
            Decimal::ONE_HUNDRED
        } else {
            clamped
                .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
                .clamp(Decimal::new(1, 2), Decimal::new(9999, 2))
                .normalize()
        };
        let percent = format!("{shown}%");
        let filled = filled_decimal(shown, DRAWN);
        let tone = if shown <= Decimal::from(10) {
            Tone::Red
        } else if shown <= Decimal::from(20) {
            Tone::Orange
        } else {
            Tone::Normal
        };
        Self {
            percent,
            filled,
            tone,
        }
    }
    #[cfg(test)]
    fn of(percent: f64) -> Self {
        Self::from_decimal(decimal_from_f64(percent).unwrap_or(Decimal::ZERO))
    }
    fn text_with_width(&self, min_width: usize) -> String {
        let dec = self
            .percent
            .strip_suffix('%')
            .and_then(|s| Decimal::from_str_exact(s).ok())
            .unwrap_or(Decimal::ZERO);
        let cells_filled = filled_decimal(dec, CELLS);
        let pad = min_width.saturating_sub(self.percent.chars().count());
        format!(
            "{}{} {}{}",
            "\u{2007}".repeat(pad),
            self.percent,
            "▰".repeat(cells_filled),
            "▱".repeat(CELLS - cells_filled),
        )
    }
    #[cfg(test)]
    fn text(&self) -> String {
        self.text_with_width(4)
    }
}
fn filled_decimal(percent: Decimal, cells: usize) -> usize {
    use rust_decimal::{prelude::ToPrimitive, RoundingStrategy};
    if percent <= Decimal::ZERO {
        0
    } else if percent >= Decimal::ONE_HUNDRED {
        cells
    } else {
        let scaled = (percent * Decimal::from(cells) / Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
        scaled
            .to_usize()
            .unwrap_or(1)
            .clamp(1, cells.saturating_sub(1))
    }
}
fn format_refreshed_at(at_ms: i64, current_ms: i64) -> Option<String> {
    if at_ms <= 0 {
        return None;
    }
    let at = Local.timestamp_millis_opt(at_ms).single()?;
    let cur = Local.timestamp_millis_opt(current_ms).single()?;
    if at.year() == cur.year() && at.ordinal() == cur.ordinal() {
        Some(format!(
            "刷新 {:02}:{:02}:{:02}",
            at.hour(),
            at.minute(),
            at.second()
        ))
    } else if at.year() == cur.year() {
        Some(format!(
            "刷新 {:02}/{:02} {:02}:{:02}:{:02}",
            at.month(),
            at.day(),
            at.hour(),
            at.minute(),
            at.second()
        ))
    } else {
        Some(format!(
            "刷新 {:04}/{:02}/{:02} {:02}:{:02}:{:02}",
            at.year(),
            at.month(),
            at.day(),
            at.hour(),
            at.minute(),
            at.second()
        ))
    }
}
fn format_bounds(bounds: Bounds, current_ms: i64) -> Option<String> {
    match bounds {
        Bounds::Until(end_ms) => {
            if end_ms <= 0 {
                return None;
            }
            let end = Local.timestamp_millis_opt(end_ms).single()?;
            let cur = Local.timestamp_millis_opt(current_ms).single()?;
            if end.year() == cur.year() && end.ordinal() == cur.ordinal() {
                Some(format!(
                    "至 {:02}:{:02}:{:02}",
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            } else if end.year() == cur.year() {
                Some(format!(
                    "至 {:02}/{:02} {:02}:{:02}:{:02}",
                    end.month(),
                    end.day(),
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            } else {
                Some(format!(
                    "至 {:04}/{:02}/{:02} {:02}:{:02}:{:02}",
                    end.year(),
                    end.month(),
                    end.day(),
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            }
        }
        Bounds::Range(start_ms, end_ms) => {
            if end_ms <= 0 || start_ms >= end_ms {
                return None;
            }
            let start = Local.timestamp_millis_opt(start_ms).single()?;
            let end = Local.timestamp_millis_opt(end_ms).single()?;
            if start.year() != end.year() {
                Some(format!(
                    "{:04}/{:02}/{:02} {:02}:{:02}:{:02}–{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
                    start.year(),
                    start.month(),
                    start.day(),
                    start.hour(),
                    start.minute(),
                    start.second(),
                    end.year(),
                    end.month(),
                    end.day(),
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            } else if end_ms - start_ms < 86_400_000 || start.ordinal() == end.ordinal() {
                Some(format!(
                    "{:02}:{:02}:{:02}–{:02}:{:02}:{:02}",
                    start.hour(),
                    start.minute(),
                    start.second(),
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            } else {
                Some(format!(
                    "{:02}/{:02} {:02}:{:02}:{:02}–{:02}/{:02} {:02}:{:02}:{:02}",
                    start.month(),
                    start.day(),
                    start.hour(),
                    start.minute(),
                    start.second(),
                    end.month(),
                    end.day(),
                    end.hour(),
                    end.minute(),
                    end.second()
                ))
            }
        }
    }
}
fn build_gauges(track: &Track, current_ms: i64) -> Vec<Gauge> {
    track
        .periods
        .iter()
        .map(|item| Gauge {
            label: item.label.clone(),
            period: item.bounds.and_then(|b| format_bounds(b, current_ms)),
            left: item.remaining.map(Left::from_decimal),
        })
        .collect()
}
fn format_detail_text(gauge: &Gauge, label_width: usize, percent_width: usize) -> String {
    let w = percent_width.max(4);
    let label_pad = "\u{2007}".repeat(label_width.saturating_sub(gauge.label.chars().count()));
    let mut text = format!("{INDENT}{}{label_pad}  ", gauge.label);
    match &gauge.left {
        Some(left) => text.push_str(&left.text_with_width(w)),
        None if gauge.period.is_some() => {
            text.push_str(&"\u{2007}".repeat(w.saturating_sub(1)));
            text.push('—');
            text.push(' ');
            text.push_str(&"\u{2007}".repeat(CELLS));
        }
        None => text.push('—'),
    }
    if let Some(period) = &gauge.period {
        text.push_str("  ");
        text.push_str(period);
    }
    text
}
fn entries_at(accounts: &[Account], current_ms: i64) -> Vec<Entry> {
    if accounts.is_empty() {
        return vec![Entry::Row(Row {
            text: NOBODY.into(),
            enabled: false,
            style: Style::Plain,
        })];
    }
    let prepared: Vec<Vec<(Option<&'static str>, Vec<Gauge>)>> = accounts
        .iter()
        .map(|account| {
            account
                .tracks
                .iter()
                .filter(|track| !track.periods.is_empty())
                .map(|track| (track.name, build_gauges(track, current_ms)))
                .collect()
        })
        .collect();
    let mut label_width = 0usize;
    let mut percent_width = 4usize;
    for tracks in &prepared {
        for (_, gauges) in tracks {
            for g in gauges {
                label_width = label_width.max(g.label.chars().count());
                if let Some(left) = &g.left {
                    percent_width = percent_width.max(left.percent.chars().count());
                }
            }
        }
    }
    let mut entries = Vec::new();
    for (idx, (account, account_tracks)) in accounts.iter().zip(prepared).enumerate() {
        if idx > 0 {
            entries.push(Entry::Separator);
        }
        let mut row_title = account.title.clone();
        if row_title.refreshed_at.is_none() {
            row_title.refreshed_at = account
                .refreshed_at
                .and_then(|at| format_refreshed_at(at, current_ms));
        }
        entries.push(Entry::Row(Row {
            text: row_title.text(),
            enabled: false,
            style: Style::Title(row_title),
        }));
        let mut has_body = false;
        for (name, gauges) in account_tracks {
            if let Some(name) = name {
                entries.push(Entry::Row(Row {
                    text: format!("{TRACK_INDENT}{name}"),
                    enabled: false,
                    style: Style::Track { name },
                }));
            }
            for gauge in gauges {
                has_body = true;
                let text = format_detail_text(&gauge, label_width, percent_width);
                entries.push(Entry::Row(Row {
                    text,
                    enabled: true,
                    style: Style::Detail(gauge),
                }));
            }
        }
        if let Some(note) = &account.note {
            has_body = true;
            entries.push(Entry::Row(Row {
                text: format!("{INDENT}{note}"),
                enabled: true,
                style: Style::Plain,
            }));
        }
        if !has_body {
            entries.push(Entry::Row(Row {
                text: format!("{INDENT}—"),
                enabled: true,
                style: Style::Plain,
            }));
        }
    }
    entries
}
#[cfg(test)]
fn entries(accounts: &[Account]) -> Vec<Entry> {
    entries_at(accounts, now_ms())
}
/// The title of an account of `client`, with a mark on the account signed in
/// to where the client lists more than one.
fn title(client: ClientId, name: Option<&str>, plan: Option<&str>, current: bool) -> Title {
    Title {
        client: client.name(),
        name: name.map(str::to_owned),
        plan: plan.map(str::to_owned),
        current,
        refreshed_at: None,
    }
}
/// A plan as Claude Code's login names it, the way the other plans are written.
fn capitalized(plan: &str) -> String {
    let mut letters = plan.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}
/// The tracks of an Antigravity account. A quota the account does not have is
/// left out.
fn antigravity_tracks(periods: &Periods) -> Vec<Track> {
    [
        ("Gemini", "gemini-5h", "gemini-weekly"),
        ("Claude / GPT", "3p-5h", "3p-weekly"),
    ]
    .into_iter()
    .map(|(name, burst, weekly)| Track {
        name: Some(name),
        periods: [("5H", burst), ("7D", weekly)]
            .into_iter()
            .filter_map(|(label, key)| {
                let period = periods
                    .get(key)
                    .filter(|period| period.without != Some(Without::Disabled))?;
                let remaining = period.remaining_decimal();
                let bounds = (period.without.is_none()
                    && remaining.is_some()
                    && period.start < period.end
                    && period.end >= 60_000)
                    .then_some(Bounds::Range(period.start, period.end));
                Some(PeriodItem {
                    label: label.to_owned(),
                    bounds,
                    remaining,
                })
            })
            .collect(),
    })
    .collect()
}
/// The account Grok Build is signed in to after its service was asked, none
/// where Grok holds no official login.
fn grok_account(
    earlier: Option<Account>,
    quota: Option<grok_quota::Quota>,
    fetched_at: Option<i64>,
) -> Option<Account> {
    let quota = quota?;
    let mut account = earlier
        .filter(|earlier| earlier.id == quota.login)
        .unwrap_or_else(|| Account {
            id: quota.login.clone(),
            title: title(ClientId::Grok, None, None, false),
            ..Account::default()
        });
    let week_rem = quota
        .week_remaining
        .or_else(|| quota.week.and_then(decimal_from_f64));
    let month_rem = quota
        .month_remaining
        .or_else(|| quota.month.and_then(decimal_from_f64));
    if week_rem.is_none() && month_rem.is_none() {
        if let Some(why) = quota.failed {
            let over = why == grok_quota::OVER;
            account.failed(why, over);
            return Some(account);
        }
    }
    if fetched_at.is_some() && (week_rem.is_some() || month_rem.is_some() || quota.failed.is_none())
    {
        account.refreshed_at = fetched_at;
    }
    let read = account
        .tracks
        .pop()
        .map(|track| track.periods)
        .unwrap_or_default();
    let week_bounds = quota.week_period.map(|(s, e)| Bounds::Range(s, e));
    let month_bounds = quota.month_end.map(Bounds::Until);
    let periods = [
        ("周", week_rem, week_bounds),
        ("月", month_rem, month_bounds),
    ]
    .into_iter()
    .filter_map(|(label, remaining, bounds)| match remaining {
        Some(remaining) => Some(PeriodItem {
            label: label.to_owned(),
            bounds,
            remaining: Some(remaining),
        }),
        // A question was not answered, and this may be what it would
        // have told.
        None if quota.failed.is_some() => read.iter().find(|was| was.label == label).cloned(),
        // Both were answered: the account has no such period.
        None => None,
    })
    .collect();
    account.tracks = vec![Track {
        name: None,
        periods,
    }];
    account.note = quota.failed;
    Some(account)
}
/// The account with `id` as it was listed before, its title apart: what was
/// read of it stays until it is read again, so that a menu opened again does
/// not go blank first.
fn listed(earlier: &[Account], id: String, title: Title) -> Account {
    let earlier = earlier.iter().find(|account| account.id == id);
    let tracks = earlier
        .map(|account| account.tracks.clone())
        .unwrap_or_default();
    let refreshed_at = earlier.and_then(|account| account.refreshed_at);
    let note = if tracks.iter().all(|track| track.periods.is_empty()) {
        Some(READING.to_owned())
    } else {
        earlier.and_then(|account| account.note.clone())
    };
    Account {
        id,
        title,
        refreshed_at,
        tracks,
        note,
    }
}

/// Identifies the actual remote machine target behind an instance ID so edits
/// to host, fallback, kind, or sudo invalidate cached quota and in-flight reads
/// even when the instance ID itself stays the same.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetFingerprint {
    id: String,
    kind: instances::Kind,
    ssh_host: String,
    fallback_host: Option<String>,
    use_sudo: bool,
}

impl From<&instances::Machine> for TargetFingerprint {
    fn from(machine: &instances::Machine) -> Self {
        Self {
            id: machine.id.clone(),
            kind: machine.kind,
            ssh_host: machine.ssh_host.clone(),
            fallback_host: machine.fallback_host.clone(),
            use_sudo: machine.use_sudo,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ActiveTarget {
    Loading,
    Invalid(String),
    Local,
    Remote {
        id: String,
        name: String,
        status: instances::Status,
        conn_error: Option<String>,
        lacks_tray_quota: bool,
        fingerprint: TargetFingerprint,
    },
}

#[derive(Clone, Debug, Default)]
struct InstanceCache {
    accounts: [Vec<Account>; CLIENTS.len()],
    /// What the last asking of local Antigravity accounts came to.
    antigravity: Option<Result<QuotaRound, String>>,
    /// Why each client's accounts on this instance could not be read the
    /// last time they were.
    errors: [Option<String>; CLIENTS.len()],
    /// Whether at least one listing/query has completed for this instance.
    loaded: bool,
}

fn client_label(client: Client) -> &'static str {
    match client {
        Client::Codex => "Codex",
        Client::Claude => "Claude Code",
        Client::Antigravity => "Antigravity",
        Client::Grok => "Grok Build",
        Client::Pi => "pi",
    }
}

/// Each client whose accounts on the instance `cache` is of could not be
/// read, and why, in the order the menu lists the clients.
fn failures(cache: Option<&InstanceCache>) -> Vec<(Client, &str)> {
    let Some(cache) = cache else {
        return Vec::new();
    };
    CLIENTS
        .into_iter()
        .filter_map(|client| {
            cache.errors[client as usize]
                .as_deref()
                .map(|err| (client, err))
        })
        .collect()
}

/// Under the accounts, why those of each client in `failed` could not be
/// read, beside the client's name and once for the same words.
fn push_failures(rows: &mut Vec<Entry>, failed: &[(Client, &str)]) {
    if failed.is_empty() {
        return;
    }
    rows.push(Entry::Separator);
    let mut seen = HashSet::new();
    for (client, err) in failed {
        let line = format!("{} · {}", client_label(*client), err);
        if seen.insert(line.clone()) {
            rows.push(Entry::Row(Row {
                text: line,
                enabled: false,
                style: Style::Plain,
            }));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Transition {
    redraw: bool,
    passive_list: bool,
}

struct TrayState {
    target: ActiveTarget,
    generation: u64,
    fingerprints: HashMap<String, TargetFingerprint>,
    caches: HashMap<String, InstanceCache>,
    reading: [Reading; CLIENTS.len()],
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            target: ActiveTarget::Loading,
            generation: 0,
            fingerprints: HashMap::new(),
            caches: HashMap::new(),
            reading: [Reading::Idle; CLIENTS.len()],
        }
    }
}

impl TrayState {
    fn active_id(&self) -> Option<&str> {
        match &self.target {
            ActiveTarget::Local => Some(instances::LOCAL),
            ActiveTarget::Remote { id, .. } => Some(id.as_str()),
            ActiveTarget::Loading | ActiveTarget::Invalid(_) => None,
        }
    }

    fn is_local(&self) -> bool {
        matches!(self.target, ActiveTarget::Local)
    }

    fn matches(&self, instance: &str, generation: u64) -> bool {
        self.generation == generation && self.active_id() == Some(instance)
    }

    fn apply_invalid(&mut self, error: String) -> bool {
        let next = ActiveTarget::Invalid(error);
        if self.target == next {
            return false;
        }
        self.target = next;
        self.generation = self.generation.wrapping_add(1);
        self.reading = [Reading::Idle; CLIENTS.len()];
        true
    }

    fn apply_instances(&mut self, state: &instances::InstanceState) -> Transition {
        let mut known_ids = HashSet::with_capacity(state.machines.len());
        let mut changed_ids = HashSet::new();
        for machine in &state.machines {
            known_ids.insert(machine.id.as_str());
            let fp = TargetFingerprint::from(machine);
            if self
                .fingerprints
                .get(&machine.id)
                .is_some_and(|prev| *prev != fp)
            {
                changed_ids.insert(machine.id.clone());
                self.caches.remove(&machine.id);
            }
            self.fingerprints.insert(machine.id.clone(), fp);
        }
        self.fingerprints
            .retain(|id, _| known_ids.contains(id.as_str()));
        self.caches
            .retain(|id, _| id == instances::LOCAL || known_ids.contains(id.as_str()));

        let next = if state.active == instances::LOCAL {
            ActiveTarget::Local
        } else if let Some(machine) = state.machines.iter().find(|m| m.id == state.active) {
            let lacks_tray_quota = state.connection.status == instances::Status::Connected
                && state
                    .connection
                    .unsupported
                    .iter()
                    .any(|cmd| cmd == TRAY_QUOTA_CMD);
            ActiveTarget::Remote {
                id: machine.id.clone(),
                name: machine.name.clone(),
                status: state.connection.status,
                conn_error: state.connection.error.clone(),
                lacks_tray_quota,
                fingerprint: TargetFingerprint::from(machine),
            }
        } else {
            ActiveTarget::Invalid("当前实例不存在，请刷新后重试".into())
        };

        let target_switched = match (&self.target, &next) {
            (ActiveTarget::Local, ActiveTarget::Local) => false,
            (
                ActiveTarget::Remote {
                    id: prev_id,
                    fingerprint: prev_fp,
                    ..
                },
                ActiveTarget::Remote {
                    id: next_id,
                    fingerprint: next_fp,
                    ..
                },
            ) => prev_id != next_id || prev_fp != next_fp || changed_ids.contains(next_id),
            (ActiveTarget::Invalid(prev), ActiveTarget::Invalid(next_err)) => prev != next_err,
            _ => true,
        };
        let just_connected_remote = matches!(
            (&self.target, &next),
            (
                ActiveTarget::Remote {
                    id: prev_id,
                    status: prev_status,
                    ..
                },
                ActiveTarget::Remote {
                    id: next_id,
                    status: instances::Status::Connected,
                    lacks_tray_quota: false,
                    ..
                },
            ) if prev_id == next_id && *prev_status != instances::Status::Connected
        );

        let redraw = target_switched || self.target != next;
        self.target = next;
        if target_switched {
            self.generation = self.generation.wrapping_add(1);
            self.reading = [Reading::Idle; CLIENTS.len()];
        }
        if just_connected_remote {
            if let ActiveTarget::Remote { id, .. } = &self.target {
                if let Some(cache) = self.caches.get_mut(id) {
                    cache.errors = Default::default();
                }
            }
        }
        let passive_list = match &self.target {
            ActiveTarget::Local => target_switched,
            ActiveTarget::Remote {
                status: instances::Status::Connected,
                lacks_tray_quota: false,
                ..
            } => target_switched || just_connected_remote,
            _ => false,
        };
        Transition {
            redraw,
            passive_list,
        }
    }

    fn begin_reading(&mut self, client: Client, ask: bool) -> Option<(String, u64, bool)> {
        let (instance, is_local) = match &self.target {
            ActiveTarget::Local => (instances::LOCAL.to_owned(), true),
            ActiveTarget::Remote {
                id,
                status,
                lacks_tray_quota,
                ..
            } => {
                if *status == instances::Status::Connected && *lacks_tray_quota {
                    return None;
                }
                if !ask && *status != instances::Status::Connected {
                    return None;
                }
                (id.clone(), false)
            }
            ActiveTarget::Loading | ActiveTarget::Invalid(_) => return None,
        };
        let (next, go) = self.reading[client as usize].begin(ask);
        self.reading[client as usize] = next;
        go.then_some((instance, self.generation, is_local))
    }

    fn end_reading(&mut self, instance: &str, generation: u64, client: Client) -> bool {
        if !self.matches(instance, generation) {
            return false;
        }
        let (next, go) = self.reading[client as usize].end();
        self.reading[client as usize] = next;
        go
    }

    fn set_accounts(
        &mut self,
        instance: &str,
        generation: u64,
        client: Client,
        change: impl FnOnce(&mut Vec<Account>),
    ) -> bool {
        if !self.matches(instance, generation) {
            return false;
        }
        let cache = self.caches.entry(instance.to_owned()).or_default();
        change(&mut cache.accounts[client as usize]);
        cache.loaded = true;
        cache.errors[client as usize] = None;
        true
    }

    fn set_error(
        &mut self,
        instance: &str,
        generation: u64,
        client: Client,
        error: String,
        unsupported_live: bool,
    ) -> bool {
        if !self.matches(instance, generation) {
            return false;
        }
        if unsupported_live {
            if let ActiveTarget::Remote {
                lacks_tray_quota, ..
            } = &mut self.target
            {
                *lacks_tray_quota = true;
            }
            if let Some(cache) = self.caches.get_mut(instance) {
                cache.errors = Default::default();
            }
        } else {
            let cache = self.caches.entry(instance.to_owned()).or_default();
            cache.errors[client as usize] = Some(error);
            cache.loaded = true;
        }
        true
    }

    fn any_reading(&self) -> bool {
        self.reading.iter().any(|r| *r != Reading::Idle)
    }

    fn entries_at(&self, current_ms: i64) -> Vec<Entry> {
        let plain = |text: String| {
            vec![Entry::Row(Row {
                text,
                enabled: false,
                style: Style::Plain,
            })]
        };
        match &self.target {
            ActiveTarget::Loading => plain(READING.into()),
            ActiveTarget::Invalid(error) => plain(error.clone()),
            ActiveTarget::Local => {
                let cache = self.caches.get(instances::LOCAL);
                let accounts = cache
                    .map(|cache| cache.accounts.concat())
                    .unwrap_or_default();
                let failed = failures(cache);
                let loaded = cache.is_some_and(|cache| cache.loaded);
                if accounts.is_empty() && !loaded && self.any_reading() {
                    plain(READING.into())
                } else if let (true, Some((_, error))) = (accounts.is_empty(), failed.first()) {
                    plain((*error).to_owned())
                } else {
                    let mut rows = entries_at(&accounts, current_ms);
                    push_failures(&mut rows, &failed);
                    rows
                }
            }
            ActiveTarget::Remote {
                id,
                name,
                status,
                conn_error,
                lacks_tray_quota,
                ..
            } => {
                let header_title = Title {
                    client: "实例",
                    name: Some(name.clone()),
                    plan: None,
                    current: false,
                    refreshed_at: None,
                };
                let mut rows = vec![
                    Entry::Row(Row {
                        text: header_title.text(),
                        enabled: false,
                        style: Style::Title(header_title),
                    }),
                    Entry::Separator,
                ];
                if *status == instances::Status::Connected && *lacks_tray_quota {
                    rows.push(Entry::Row(Row {
                        text: UNSUPPORTED_TRAY_QUOTA.into(),
                        enabled: false,
                        style: Style::Plain,
                    }));
                    return rows;
                }
                let cache = self.caches.get(id);
                let accounts = cache
                    .map(|cache| cache.accounts.concat())
                    .unwrap_or_default();
                let client_errors = failures(cache);
                if accounts.is_empty() {
                    let message = if self.any_reading() || *status == instances::Status::Connecting
                    {
                        READING.to_owned()
                    } else if let Some((_, err)) = client_errors.first() {
                        (*err).to_owned()
                    } else if let Some(err) = conn_error.as_ref() {
                        err.clone()
                    } else if *status == instances::Status::Offline {
                        OFFLINE_TRAY_QUOTA.to_owned()
                    } else {
                        NOBODY.to_owned()
                    };
                    rows.push(Entry::Row(Row {
                        text: message,
                        enabled: false,
                        style: Style::Plain,
                    }));
                    return rows;
                }
                rows.extend(entries_at(&accounts, current_ms));
                if !client_errors.is_empty() {
                    push_failures(&mut rows, &client_errors);
                } else if *status == instances::Status::Offline {
                    if let Some(err) = conn_error.as_ref() {
                        rows.push(Entry::Separator);
                        rows.push(Entry::Row(Row {
                            text: err.clone(),
                            enabled: false,
                            style: Style::Plain,
                        }));
                    }
                }
                rows
            }
        }
    }
}

fn track_name(name: Option<&str>) -> Option<&'static str> {
    match name {
        Some("Gemini") => Some("Gemini"),
        Some("Claude / GPT") => Some("Claude / GPT"),
        _ => None,
    }
}

fn convert_remote_period(period: TrayQuotaPeriod) -> PeriodItem {
    PeriodItem {
        label: period.label,
        bounds: period.bounds.map(|b| match b {
            TrayQuotaBounds::Range { start, end } => Bounds::Range(start, end),
            TrayQuotaBounds::Until { end } => Bounds::Until(end),
        }),
        remaining: period.remaining,
    }
}

fn convert_remote_tracks(tracks: Vec<TrayQuotaTrack>) -> Vec<Track> {
    tracks
        .into_iter()
        .map(|track| Track {
            name: track_name(track.name.as_deref()),
            periods: track
                .periods
                .into_iter()
                .map(convert_remote_period)
                .collect(),
        })
        .collect()
}

fn apply_remote_codex_list(accounts: &mut Vec<Account>, remote: Vec<TrayQuotaAccount>) {
    let several = remote.len() > 1;
    let next = remote
        .into_iter()
        .map(|item| {
            let t = title(
                ClientId::Codex,
                item.name.as_deref(),
                item.plan.as_deref(),
                item.current && several,
            );
            listed(accounts, item.id, t)
        })
        .collect();
    *accounts = next;
}

fn apply_remote_codex_account(accounts: &mut [Account], item: TrayQuotaAccount) {
    let several = accounts.len() > 1;
    let Some(account) = accounts.iter_mut().find(|account| account.id == item.id) else {
        return;
    };
    if let Some(why) = item.note {
        account.failed(why, item.expired);
    } else {
        account.title = title(
            ClientId::Codex,
            item.name.as_deref(),
            item.plan.as_deref(),
            item.current && several,
        );
        account.refreshed_at = item.refreshed_at;
        account.tracks = convert_remote_tracks(item.tracks);
        account.note = None;
    }
}

fn apply_remote_claude(accounts: &mut Vec<Account>, remote: Vec<TrayQuotaAccount>) {
    accounts.clear();
    for item in remote {
        accounts.push(Account {
            id: item.id,
            title: title(
                ClientId::Claude,
                item.name.as_deref(),
                item.plan.as_deref(),
                false,
            ),
            refreshed_at: item.refreshed_at,
            tracks: convert_remote_tracks(item.tracks),
            note: item.note,
        });
    }
}

fn apply_remote_antigravity(
    accounts: &mut Vec<Account>,
    remote: Vec<TrayQuotaAccount>,
    asked: bool,
) {
    let several = remote.len() > 1;
    let next = remote
        .into_iter()
        .map(|item| {
            let earlier = accounts.iter().find(|account| account.id == item.id);
            let tracks = convert_remote_tracks(item.tracks);
            let current = if asked {
                item.current
            } else {
                earlier.is_some_and(|e| e.title.current)
            };
            let note = if asked {
                item.note
            } else if tracks.iter().all(|track| track.periods.is_empty()) {
                earlier
                    .and_then(|e| e.note.clone())
                    .or_else(|| Some(READING.to_owned()))
            } else {
                earlier
                    .and_then(|e| e.note.clone())
                    .filter(|n| n != READING)
            };
            Account {
                id: item.id,
                title: title(
                    ClientId::Agy,
                    item.name.as_deref(),
                    None,
                    current && several,
                ),
                refreshed_at: item.refreshed_at,
                tracks,
                note,
            }
        })
        .collect();
    *accounts = next;
}

fn apply_remote_grok(accounts: &mut Vec<Account>, remote: Vec<TrayQuotaAccount>) {
    let earlier = accounts.pop();
    let Some(item) = remote.into_iter().next() else {
        return;
    };
    let mut account = earlier
        .filter(|earlier| earlier.id == item.id)
        .unwrap_or_else(|| Account {
            id: item.id.clone(),
            title: title(ClientId::Grok, None, None, false),
            ..Account::default()
        });
    let incoming: Vec<PeriodItem> = item
        .tracks
        .into_iter()
        .flat_map(|track| track.periods)
        .map(convert_remote_period)
        .collect();
    if incoming.is_empty() {
        if let Some(why) = item.note {
            account.failed(why, item.expired);
            accounts.push(account);
            return;
        }
    }
    if item.refreshed_at.is_some() {
        account.refreshed_at = item.refreshed_at;
    }
    let read = account
        .tracks
        .pop()
        .map(|track| track.periods)
        .unwrap_or_default();
    let mut periods = Vec::new();
    for label in ["周", "月"] {
        if let Some(found) = incoming.iter().find(|p| p.label == label) {
            periods.push(found.clone());
        } else if item.note.is_some() {
            if let Some(prev) = read.iter().find(|p| p.label == label) {
                periods.push(prev.clone());
            }
        }
    }
    account.tracks = vec![Track {
        name: None,
        periods,
    }];
    account.note = item.note;
    accounts.push(account);
}

/// pi's logins as an instance told them: the one each provider is signed in
/// to now, already named `<provider> · <account>`. Each is the one of its
/// provider, so none is marked.
fn apply_pi(accounts: &mut Vec<Account>, told: Vec<TrayQuotaAccount>) {
    *accounts = told
        .into_iter()
        .filter(|item| item.current)
        .map(|item| Account {
            id: item.id,
            title: title(
                ClientId::Pi,
                item.name.as_deref(),
                item.plan.as_deref(),
                false,
            ),
            refreshed_at: item.refreshed_at,
            tracks: convert_remote_tracks(item.tracks),
            note: item.note,
        })
        .collect();
}

enum ShownItem {
    Separator(PredefinedMenuItem<Wry>),
    Row { row: Row, item: MenuItem<Wry> },
}
#[cfg(target_os = "macos")]
impl ShownItem {
    fn style(&self) -> &Style {
        match self {
            Self::Separator(_) => &Style::Separator,
            Self::Row { row, .. } => &row.style,
        }
    }
}

pub(crate) struct Tray {
    app: AppHandle,
    runtime: Arc<Runtime>,
    instances: Arc<instances::Service>,
    menu: Menu<Wry>,
    state: Mutex<TrayState>,
    /// The entries as the menu has them, above its Quit separator. They are
    /// touched on the main thread alone.
    shown: Mutex<Vec<ShownItem>>,
    next_id: AtomicU64,
    /// One listing of the Antigravity accounts at a time, so that what an
    /// earlier one read does not replace what a later one did.
    listing: tokio::sync::Mutex<()>,
}

fn claude_periods(windows: &[claude_quota::Window]) -> Vec<PeriodItem> {
    crate::tray_quota_rpc::claude_periods(windows)
        .into_iter()
        .map(convert_remote_period)
        .collect()
}

impl Tray {
    /// Builds the menu without blindly listing local accounts; the actual
    /// active instance (local or remote) is populated once `instances` reports
    /// its state. Called on the main thread.
    pub(crate) fn new(
        app: &AppHandle,
        runtime: Arc<Runtime>,
        instances: Arc<instances::Service>,
    ) -> tauri::Result<Arc<Self>> {
        let menu = Menu::new(app)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(
            app,
            QUIT,
            "退出 Vela",
            true,
            None::<&str>,
        )?)?;
        let tray = Arc::new(Self {
            app: app.clone(),
            runtime,
            instances,
            menu,
            state: Mutex::default(),
            shown: Mutex::default(),
            next_id: AtomicU64::new(0),
            listing: Default::default(),
        });
        tray.draw()?;
        // Local Antigravity quota broadcasts only update the menu while the
        // local instance is selected.
        let mut saved = tray.runtime.usage.subscribe_antigravity_quota();
        let listener = tray.clone();
        tauri::async_runtime::spawn(async move {
            while let Ok(_) | Err(RecvError::Lagged(_)) = saved.recv().await {
                let target = {
                    let state = listener.state.lock();
                    state.is_local().then_some(state.generation)
                };
                if let Some(generation) = target {
                    listener.antigravity_saved_local(generation).await;
                }
            }
        });
        Ok(tray)
    }

    pub(crate) fn menu(&self) -> &Menu<Wry> {
        &self.menu
    }

    /// Reads the current `instances` state when not already notified by the
    /// `instances::Sink` (for example, if `instances.json` failed to load).
    /// Must NOT be called from inside `instances::Sink`.
    pub(crate) fn sync_instances(self: &Arc<Self>) {
        match self.instances.state() {
            Ok(state) => self.instances_changed(&state),
            Err(error) => {
                if self.state.lock().apply_invalid(error.message) {
                    self.schedule_draw();
                }
            }
        }
    }

    /// Called by `instances::Sink::state` while `instances::Service` holds its
    /// lock. Strictly non-reentrant: only updates `self.state` and spawns work.
    pub(crate) fn instances_changed(self: &Arc<Self>, state: &instances::InstanceState) {
        let transition = self.state.lock().apply_instances(state);
        if transition.redraw {
            self.schedule_draw();
        }
        if transition.passive_list {
            self.read(false);
        }
    }

    /// Called by `instances::Sink::remote` for `antigravity-quota` events
    /// (including timestamp-only refreshes). Strictly non-reentrant.
    pub(crate) fn remote_antigravity_changed(self: &Arc<Self>, instance: &str) {
        let target = {
            let state = self.state.lock();
            match &state.target {
                ActiveTarget::Remote {
                    id,
                    status: instances::Status::Connected,
                    lacks_tray_quota: false,
                    ..
                } if id == instance => Some((id.clone(), state.generation)),
                _ => None,
            }
        };
        if let Some((instance, generation)) = target {
            let tray = self.clone();
            tauri::async_runtime::spawn(async move {
                let _ = tray.antigravity_remote_saved(&instance, generation).await;
            });
        }
    }

    /// The menu is about to open: every client's accounts on the active
    /// instance are asked.
    pub(crate) fn opened(self: &Arc<Self>) {
        let unready = matches!(
            self.state.lock().target,
            ActiveTarget::Loading | ActiveTarget::Invalid(_)
        );
        if unready {
            self.sync_instances();
        }
        self.read(true);
    }

    fn schedule_draw(self: &Arc<Self>) {
        let tray = self.clone();
        // The main thread takes this while the menu is open as well: see
        // `tray_macos::context_menu`.
        let _ = self.app.run_on_main_thread(move || {
            let _ = tray.draw();
        });
    }

    /// Lists every client's accounts again and, with `ask`, asks each for its
    /// quota. A client that is still being asked is left to that asking, and
    /// one that is only being listed is asked once it has been.
    fn read(self: &Arc<Self>, ask: bool) {
        for client in CLIENTS {
            let Some((instance, generation, is_local)) =
                self.state.lock().begin_reading(client, ask)
            else {
                continue;
            };
            let tray = self.clone();
            tauri::async_runtime::spawn(async move {
                let mut ask = ask;
                loop {
                    if is_local {
                        match client {
                            Client::Codex => tray.codex_local(generation, ask).await,
                            Client::Antigravity => tray.antigravity_local(generation, ask).await,
                            Client::Claude if ask => tray.claude_local(generation).await,
                            Client::Grok if ask => tray.grok_local(generation).await,
                            Client::Pi if ask => tray.pi_local(generation).await,
                            Client::Claude | Client::Grok | Client::Pi => {}
                        }
                    } else {
                        match client {
                            Client::Codex => tray.codex_remote(&instance, generation, ask).await,
                            Client::Antigravity => {
                                tray.antigravity_remote(&instance, generation, ask).await
                            }
                            Client::Claude if ask => {
                                tray.claude_remote(&instance, generation).await
                            }
                            Client::Grok if ask => tray.grok_remote(&instance, generation).await,
                            Client::Pi if ask => tray.pi_remote(&instance, generation).await,
                            Client::Claude | Client::Grok | Client::Pi => {}
                        }
                    }
                    if !tray.state.lock().end_reading(&instance, generation, client) {
                        break;
                    }
                    ask = true;
                }
                if tray.state.lock().matches(&instance, generation) {
                    tray.schedule_draw();
                }
            });
        }
        self.schedule_draw();
    }

    fn set(
        self: &Arc<Self>,
        instance: &str,
        generation: u64,
        client: Client,
        change: impl FnOnce(&mut Vec<Account>),
    ) {
        if self
            .state
            .lock()
            .set_accounts(instance, generation, client, change)
        {
            self.schedule_draw();
        }
    }

    /// Says under `client`'s name why its accounts on `instance` could not be
    /// read, on this machine as on another.
    fn record_error(
        self: &Arc<Self>,
        instance: &str,
        generation: u64,
        client: Client,
        error: crate::storage::AppError,
    ) {
        if error.code == code::STALE {
            return;
        }
        let unsupported_live = error.code == code::UNSUPPORTED
            && self
                .instances
                .is_command_unsupported_live(instance, TRAY_QUOTA_CMD);
        if self.state.lock().set_error(
            instance,
            generation,
            client,
            error.message,
            unsupported_live,
        ) {
            self.schedule_draw();
        }
    }

    async fn call_remote_quota(
        &self,
        instance: &str,
        expected_channel: Option<u64>,
        client: TrayQuotaClient,
        ask: bool,
        account_key: Option<&str>,
    ) -> crate::storage::Result<(u64, TrayQuotaResponse)> {
        let mut args = json!({
            "client": client,
            "ask": ask,
        });
        if let Some(key) = account_key {
            args["accountKey"] = json!(key);
        }
        let (channel, raw) = self
            .instances
            .call_on_channel(instance, expected_channel, TRAY_QUOTA_CMD, args, true)
            .await?;
        let resp = serde_json::from_value(raw)
            .map_err(|_| crate::storage::AppError::new(code::JSON, "远端额度响应无法解析"))?;
        Ok((channel, resp))
    }

    fn build_item(&self, entry: &Entry) -> tauri::Result<ShownItem> {
        match entry {
            Entry::Separator => Ok(ShownItem::Separator(PredefinedMenuItem::separator(
                &self.app,
            )?)),
            Entry::Row(row) => {
                let id = format!("{ROW}{}", self.next_id.fetch_add(1, Ordering::Relaxed));
                let item = MenuItem::with_id(&self.app, id, &row.text, row.enabled, None::<&str>)?;
                Ok(ShownItem::Row {
                    row: row.clone(),
                    item,
                })
            }
        }
    }

    fn insert_shown(&self, shown: &ShownItem, position: usize) -> tauri::Result<()> {
        match shown {
            ShownItem::Separator(sep) => self.menu.insert(sep, position),
            ShownItem::Row { item, .. } => self.menu.insert(item, position),
        }
    }

    fn remove_shown(&self, shown: &ShownItem) -> tauri::Result<()> {
        match shown {
            ShownItem::Separator(sep) => self.menu.remove(sep),
            ShownItem::Row { item, .. } => self.menu.remove(item),
        }
    }

    /// Makes the menu's rows what the active instance's accounts are now. An
    /// item stays where there is one of the same kind, so a menu that is open
    /// changes in place. Called on the main thread.
    pub(crate) fn draw(&self) -> tauri::Result<()> {
        let current = self.state.lock().entries_at(now_ms());
        let mut shown = self.shown.lock();
        for (index, entry) in current.iter().enumerate() {
            let Some(existing) = shown.get_mut(index) else {
                let next = self.build_item(entry)?;
                self.insert_shown(&next, FIRST + index)?;
                shown.push(next);
                continue;
            };
            match (existing, entry) {
                (ShownItem::Separator(_), Entry::Separator) => {}
                (ShownItem::Row { row: was, item }, Entry::Row(row)) => {
                    if was.text != row.text {
                        item.set_text(&row.text)?;
                        was.text.clone_from(&row.text);
                    }
                    if was.enabled != row.enabled {
                        item.set_enabled(row.enabled)?;
                        was.enabled = row.enabled;
                    }
                    was.style.clone_from(&row.style);
                }
                (slot, entry) => {
                    self.remove_shown(slot)?;
                    let next = self.build_item(entry)?;
                    self.insert_shown(&next, FIRST + index)?;
                    *slot = next;
                }
            }
        }
        while shown.len() > current.len() {
            let Some(removed) = shown.pop() else { break };
            self.remove_shown(&removed)?;
        }
        // Every row is drawn the way it is styled now, or as its text where
        // it has come to be plain. Setting an item's text leaves what the
        // item was drawn as, and one that turned from periods into why they
        // could not be read would go on showing the periods.
        #[cfg(target_os = "macos")]
        crate::tray_macos::style(
            FIRST,
            &shown.iter().map(ShownItem::style).collect::<Vec<_>>(),
        );
        Ok(())
    }

    async fn codex_local(self: &Arc<Self>, generation: u64, ask: bool) {
        let runtime = self.runtime.clone();
        let Ok(logins) =
            tauri::async_runtime::spawn_blocking(move || runtime.core.lock().quota_logins()).await
        else {
            let error = failure("Codex 账号列表读取中断");
            return self.record_error(instances::LOCAL, generation, Client::Codex, error);
        };
        let named = |login: &core::QuotaLogin, plan: Option<&str>| {
            title(
                ClientId::Codex,
                Some(&login.name),
                plan,
                login.current && logins.len() > 1,
            )
        };
        self.set(instances::LOCAL, generation, Client::Codex, |accounts| {
            *accounts = logins
                .iter()
                .map(|login| {
                    let title = named(login, login.plan.as_deref());
                    listed(accounts, login.key.clone(), title)
                })
                .collect();
        });
        if !ask {
            return;
        }
        futures_util::future::join_all(logins.iter().map(|login| async {
            let answer = codex_quota::quota(login).await;
            let fetched_at = now_ms();
            self.set(instances::LOCAL, generation, Client::Codex, |accounts| {
                let Some(account) = accounts.iter_mut().find(|account| account.id == login.key)
                else {
                    return;
                };
                match answer {
                    Ok(quota) => {
                        account.title = named(login, quota.plan.as_deref());
                        account.refreshed_at = Some(fetched_at);
                        account.tracks = vec![Track::of(quota.periods)];
                        account.note = None;
                    }
                    Err(error) => {
                        let over = error.message == codex_quota::OVER;
                        account.failed(error.message, over);
                    }
                }
            });
        }))
        .await;
    }

    async fn codex_remote(self: &Arc<Self>, instance: &str, generation: u64, ask: bool) {
        let (channel, listed_resp) = match self
            .call_remote_quota(instance, None, TrayQuotaClient::Codex, false, None)
            .await
        {
            Ok(resp) => resp,
            Err(error) => {
                self.record_error(instance, generation, Client::Codex, error);
                return;
            }
        };
        let keys: Vec<String> = listed_resp
            .accounts
            .iter()
            .map(|account| account.id.clone())
            .collect();
        self.set(instance, generation, Client::Codex, |accounts| {
            apply_remote_codex_list(accounts, listed_resp.accounts);
        });
        if !ask || keys.is_empty() {
            return;
        }
        futures_util::future::join_all(keys.into_iter().map(|key| async move {
            match self
                .call_remote_quota(
                    instance,
                    Some(channel),
                    TrayQuotaClient::Codex,
                    true,
                    Some(&key),
                )
                .await
            {
                Ok((_, resp)) => {
                    if let Some(item) = resp.accounts.into_iter().next() {
                        self.set(instance, generation, Client::Codex, |accounts| {
                            apply_remote_codex_account(accounts, item);
                        });
                    }
                }
                Err(error) if error.code == code::STALE => {}
                Err(error) => {
                    self.set(instance, generation, Client::Codex, |accounts| {
                        if let Some(account) = accounts.iter_mut().find(|a| a.id == key) {
                            account.failed(error.message, false);
                        }
                    });
                }
            }
        }))
        .await;
    }

    async fn claude_local(self: &Arc<Self>, generation: u64) {
        let view = match commands::claude_quota_for_tray(&self.runtime).await {
            Ok(view) => view,
            Err(error) => {
                return self.record_error(instances::LOCAL, generation, Client::Claude, error)
            }
        };
        self.set(instances::LOCAL, generation, Client::Claude, |accounts| {
            accounts.clear();
            if view.error.as_deref() == Some(claude_quota::SIGNED_OUT) {
                return;
            }
            let periods = claude_periods(&view.windows);
            accounts.push(Account {
                id: String::new(),
                title: title(
                    ClientId::Claude,
                    view.account.as_deref(),
                    view.plan.as_deref().map(capitalized).as_deref(),
                    false,
                ),
                refreshed_at: view.updated_at,
                tracks: vec![Track {
                    name: None,
                    periods,
                }],
                note: view.error,
            });
        });
    }

    async fn claude_remote(self: &Arc<Self>, instance: &str, generation: u64) {
        match self
            .call_remote_quota(instance, None, TrayQuotaClient::Claude, true, None)
            .await
        {
            Ok((_, resp)) => {
                self.set(instance, generation, Client::Claude, |accounts| {
                    apply_remote_claude(accounts, resp.accounts);
                });
            }
            Err(error) => self.record_error(instance, generation, Client::Claude, error),
        }
    }

    async fn antigravity_local(self: &Arc<Self>, generation: u64, ask: bool) {
        self.antigravity_saved_local(generation).await;
        if !ask {
            return;
        }
        let round = self.runtime.usage.refresh_antigravity_quota().await;
        {
            let mut state = self.state.lock();
            if !state.matches(instances::LOCAL, generation) {
                return;
            }
            state
                .caches
                .entry(instances::LOCAL.to_owned())
                .or_default()
                .antigravity = Some(round.map_err(|error| error.message));
        }
        self.antigravity_saved_local(generation).await;
    }

    /// Lists the local saved Antigravity accounts with the periods last saved
    /// for each, which the usage page and the session reading save as well.
    async fn antigravity_saved_local(self: &Arc<Self>, generation: u64) {
        let _one = self.listing.lock().await;
        let usage = self.runtime.usage.clone();
        let saved = tauri::async_runtime::spawn_blocking(move || usage.antigravity_quotas())
            .await
            .unwrap_or_else(|_| Err(failure("Antigravity 额度读取中断")));
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => {
                return self.record_error(instances::LOCAL, generation, Client::Antigravity, error)
            }
        };
        let round = {
            let state = self.state.lock();
            if !state.matches(instances::LOCAL, generation) {
                return;
            }
            state
                .caches
                .get(instances::LOCAL)
                .and_then(|cache| cache.antigravity.clone())
        };
        let several = saved.len() > 1;
        self.set(
            instances::LOCAL,
            generation,
            Client::Antigravity,
            |accounts| {
                *accounts = saved
                    .into_iter()
                    .map(|(account, periods, refreshed_at)| {
                        let tracks = antigravity_tracks(&periods);
                        let current = matches!(
                            &round,
                            Some(Ok(round)) if round.current.as_deref() == Some(account.id.as_str())
                        );
                        let note = match &round {
                            None if tracks.iter().all(|track| track.periods.is_empty()) => {
                                Some(READING.to_owned())
                            }
                            None => None,
                            Some(Ok(round)) => round.failed.get(&account.id).cloned(),
                            Some(Err(error)) => Some(error.clone()),
                        };
                        Account {
                            title: title(
                                ClientId::Agy,
                                Some(&account.name),
                                None,
                                current && several,
                            ),
                            id: account.id,
                            refreshed_at,
                            tracks,
                            note,
                        }
                    })
                    .collect();
            },
        );
    }

    async fn antigravity_remote(self: &Arc<Self>, instance: &str, generation: u64, ask: bool) {
        let Some(channel) = self.antigravity_remote_saved(instance, generation).await else {
            return;
        };
        if !ask {
            return;
        }
        match self
            .call_remote_quota(
                instance,
                Some(channel),
                TrayQuotaClient::Antigravity,
                true,
                None,
            )
            .await
        {
            Ok((_, resp)) => {
                self.set(instance, generation, Client::Antigravity, |accounts| {
                    apply_remote_antigravity(accounts, resp.accounts, true);
                });
            }
            Err(error) => {
                self.record_error(instance, generation, Client::Antigravity, error);
            }
        }
    }

    async fn antigravity_remote_saved(
        self: &Arc<Self>,
        instance: &str,
        generation: u64,
    ) -> Option<u64> {
        let _one = self.listing.lock().await;
        match self
            .call_remote_quota(instance, None, TrayQuotaClient::Antigravity, false, None)
            .await
        {
            Ok((channel, resp)) => {
                self.set(instance, generation, Client::Antigravity, |accounts| {
                    apply_remote_antigravity(accounts, resp.accounts, false);
                });
                Some(channel)
            }
            Err(error) => {
                self.record_error(instance, generation, Client::Antigravity, error);
                None
            }
        }
    }

    async fn grok_local(self: &Arc<Self>, generation: u64) {
        let home = match self.runtime.home(ClientId::Grok) {
            Ok(home) => home,
            Err(error) => {
                return self.record_error(instances::LOCAL, generation, Client::Grok, error)
            }
        };
        let quota = grok_quota::quota(&home).await;
        let fetched_at = now_ms();
        self.set(instances::LOCAL, generation, Client::Grok, |accounts| {
            let account = grok_account(accounts.pop(), quota, Some(fetched_at));
            accounts.extend(account);
        });
    }

    async fn grok_remote(self: &Arc<Self>, instance: &str, generation: u64) {
        match self
            .call_remote_quota(instance, None, TrayQuotaClient::Grok, true, None)
            .await
        {
            Ok((_, resp)) => {
                self.set(instance, generation, Client::Grok, |accounts| {
                    apply_remote_grok(accounts, resp.accounts);
                });
            }
            Err(error) => self.record_error(instance, generation, Client::Grok, error),
        }
    }

    async fn pi_local(self: &Arc<Self>, generation: u64) {
        match crate::tray_quota_rpc::get_tray_quota(&self.runtime, TrayQuotaClient::Pi, true, None)
            .await
        {
            Ok(told) => self.set(instances::LOCAL, generation, Client::Pi, |accounts| {
                apply_pi(accounts, told.accounts);
            }),
            Err(error) => self.record_error(instances::LOCAL, generation, Client::Pi, error),
        }
    }

    /// A server from before pi is not asked, and its failing to answer for
    /// pi is no failure: it has none of pi's logins to tell.
    async fn pi_remote(self: &Arc<Self>, instance: &str, generation: u64) {
        let before_pi = || {
            self.instances
                .is_command_unsupported_live(instance, instances::PI_COMMAND)
        };
        let told = if before_pi() {
            Ok(Vec::new())
        } else {
            match self
                .call_remote_quota(instance, None, TrayQuotaClient::Pi, true, None)
                .await
            {
                Ok((_, told)) => Ok(told.accounts),
                Err(_) if before_pi() => Ok(Vec::new()),
                Err(error) => Err(error),
            }
        };
        match told {
            Ok(told) => self.set(instance, generation, Client::Pi, |accounts| {
                apply_pi(accounts, told);
            }),
            Err(error) => self.record_error(instance, generation, Client::Pi, error),
        }
    }
}

#[cfg(test)]
#[path = "tray_quota_tests.rs"]
mod tests;
