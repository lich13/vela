//! The Claude Code accounts Vela saves and switches between: what a window
//! is told about them and the commands that act on them. Claude Code is
//! never ended or restarted, and no token is ever refreshed here: the login
//! Claude Code holds is the only one that is renewed, by Claude Code, and
//! what is saved of it is a copy taken again before every switch and every
//! export.
use crate::{
    errors::code,
    locks::{self, DirLock, Terms},
    runtime::Event,
    storage::{self, now_ms, now_secs, AppError, Result},
    Runtime,
};
use parking_lot::Mutex;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    marker::PhantomData,
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) mod live;
use live::{Identity, LoginStore, Paths};

#[cfg(feature = "desktop")]
type R<'a> = tauri::State<'a, Arc<Runtime>>;
const VAULT_SCHEMA: u32 = 1;
/// The largest login one account of an exchanged document may hold.
const PAYLOAD_LIMIT: usize = 256 * 1024;
/// What an account is called until its address is known.
const UNNAMED: &str = "Claude 账号";
/// What a window is told when a login nobody had saved joined the accounts.
/// The poll says it as an `Event::Notice` beside the state it marks `added`;
/// the desktop app says it again to a main window that was hidden then.
pub(crate) const ADDED_NOTICE: &str = "Claude 新账号已自动加入切换列表";
/// How long Claude Code may leave the locks around the renewing of its
/// login and around the writing of it unmarked.
const REFRESH_STALE: Duration = Duration::from_secs(60);
const STORAGE_STALE: Duration = Duration::from_secs(15);
/// Held by everything that reads the vault to change it. A round of the
/// poll waits a moment for it and is given up where it stays taken.
static AUTH_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
/// How long a round of the poll waits for `AUTH_LOCK`. Tests share the lock
/// across threads, and a switch in one of them may hold it for seconds on a
/// slow runner: there a poll waits it out rather than look like one that
/// found nothing.
pub(crate) const POLL_LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 1 });
fn err(c: &str, msg: &str) -> AppError {
    AppError::new(c, msg)
}
fn with_lock<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    let _held = AUTH_LOCK.lock();
    f()
}

/// One saved account as a window is told of it: no identifier and no token.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAccountItem {
    /// Vela's own name for the saved account.
    pub id: String,
    pub name: String,
    /// The account's address, whole, as the other clients' accounts show it.
    pub email: Option<String>,
    pub organization: Option<String>,
    pub plan: Option<String>,
    pub current: bool,
    /// The saved login's refresh token has run out; it has to be made again.
    pub expired: bool,
    pub updated_at: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAuthState {
    /// This state is the first to list a login nobody had saved. It is for
    /// the host alone and no window or other instance is told.
    #[serde(skip)]
    pub added: bool,
    pub accounts: Vec<ClaudeAccountItem>,
    pub login_present: bool,
    /// Claude Code holds a login whose account cannot be told; nothing is
    /// saved or switched.
    pub login_unidentified: bool,
    /// The switch went through but `.claude.json` still names the previous
    /// account.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub profile_pending: bool,
    /// What a change has to have been made against: the saved accounts and
    /// whose login is the current one, but no token, so that a refreshed one
    /// is no conflict.
    pub revision: String,
}
/// What taking in an exported document did.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeImport {
    pub state: ClaudeAuthState,
    pub added: usize,
    /// Accounts whose saved login gave way to a newer one in the document.
    pub updated: usize,
    /// Accounts left as they were: the signed-in one, and those whose saved
    /// login is the same or newer.
    pub skipped: usize,
}

/// From when an account was the one signed in.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ActivationSpan {
    /// The account by its `live::account_key`, which outlives the saved
    /// entry: what was used under an account deleted since stays its own.
    account: String,
    since_ms: i64,
}
// Neither it nor the vault can be printed: they hold the logins.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredEntry {
    /// Vela's own name for the entry, which never changes.
    id: String,
    name: String,
    account_uuid: String,
    organization_uuid: Option<String>,
    email: Option<String>,
    /// The account keys of the credential document and nothing else, as the
    /// one text every document with the same login gives.
    payload: String,
    /// `oauthAccount` as Claude Code last recorded it for this account.
    profile: Option<Value>,
    updated_at: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vault {
    schema: u32,
    entries: Vec<StoredEntry>,
    /// The digests of the logins of deleted accounts. A login still held by
    /// Claude Code is not saved again while it is the one that was deleted.
    #[serde(default)]
    observed_revisions: Vec<String>,
    /// The entry whose account is signed in.
    #[serde(default)]
    active_id: Option<String>,
    #[serde(default)]
    activations: Vec<ActivationSpan>,
    /// The entry a switch gave the login to while `.claude.json` may still
    /// name the account before it.
    #[serde(default)]
    pending_profile: Option<String>,
    /// The accounts earlier versions named by their masked address have been
    /// named by their whole one. Done once: a name given later stays.
    #[serde(default)]
    names_unmasked: bool,
}
impl StoredEntry {
    fn identity(&self) -> Identity {
        Identity {
            account_uuid: self.account_uuid.clone(),
            organization_uuid: self.organization_uuid.clone(),
        }
    }
    /// The saved login itself: `claudeAiOauth` of the payload.
    fn oauth(&self) -> Value {
        oauth_of(&self.payload)
    }
    /// Takes what Claude Code's global file told of the account: `profile`
    /// where it is this account's, and its address. An account nobody named
    /// takes the address for its name. Answers whether anything changed.
    fn learn(&mut self, profile: Option<&Value>, email: Option<String>) -> bool {
        let mut changed = false;
        if let Some(profile) = profile.filter(|profile| self.profile.as_ref() != Some(*profile)) {
            self.profile = Some(profile.clone());
            changed = true;
        }
        if let Some(email) = email.filter(|email| self.email.as_ref() != Some(email)) {
            if self.name == UNNAMED {
                self.name = default_name(Some(&email));
            }
            self.email = Some(email);
            changed = true;
        }
        changed
    }
    /// The account as a window is told of it.
    fn item(&self, current: bool) -> ClaudeAccountItem {
        let oauth = self.oauth();
        let profile = self.profile.as_ref().unwrap_or(&Value::Null);
        ClaudeAccountItem {
            id: self.id.clone(),
            name: self.name.clone(),
            email: self.email.clone(),
            organization: text(&profile["organizationName"]).map(str::to_owned),
            plan: live::plan_name(
                text(&oauth["subscriptionType"]),
                text(&oauth["rateLimitTier"]),
                Some(&self.account_uuid),
                profile,
            ),
            current,
            expired: millis(&oauth["refreshTokenExpiresAt"]).is_some_and(|at| at <= now_ms()),
            updated_at: self.updated_at,
        }
    }
}
impl Vault {
    fn index_of(&self, id: &str) -> Result<usize> {
        self.entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| err(code::ACCOUNT, "未找到指定的 Claude 账号"))
    }
    fn holder(&self, identity: &Identity) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.identity() == *identity)
    }
    /// Saves a login nobody had saved and answers the entry's name.
    fn push_new(&mut self, name: String, identity: &Identity, payload: String) -> String {
        let id = Uuid::new_v4().to_string();
        self.entries.push(StoredEntry {
            id: id.clone(),
            name,
            account_uuid: identity.account_uuid.clone(),
            organization_uuid: identity.organization_uuid.clone(),
            email: None,
            payload,
            profile: None,
            updated_at: now_secs(),
        });
        id
    }
    /// Names by its whole address every account still called by the masked
    /// one, which is what earlier versions named an account nobody named.
    /// Done once for a vault; answers whether it changed anything.
    fn unmask_default_names(&mut self) -> bool {
        if self.names_unmasked {
            return false;
        }
        self.names_unmasked = true;
        // An empty vault is not written for it: whatever saves the first
        // account saves this too.
        if self.entries.is_empty() {
            return false;
        }
        for entry in &mut self.entries {
            let Some(email) = entry.email.as_deref() else {
                continue;
            };
            if masked(email).as_deref() == Some(entry.name.as_str()) {
                entry.name = default_name(Some(email));
            }
        }
        true
    }
    fn remember_observed(&mut self, digest: String) {
        self.observed_revisions.retain(|seen| *seen != digest);
        if self.observed_revisions.len() >= 64 {
            let dropped = self.observed_revisions.len() - 63;
            self.observed_revisions.drain(..dropped);
        }
        self.observed_revisions.push(digest);
    }
}
fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}
/// A time in milliseconds as a credential document holds it.
fn millis(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|at| at as i64))
}
/// An account's address as earlier versions showed it: its first letter and
/// its domain.
fn masked(email: &str) -> Option<String> {
    crate::usage::claude_quota::masked(email)
}
/// What an account is called until somebody names it: its address, as the
/// accounts of Codex and Antigravity are.
fn default_name(email: Option<&str>) -> String {
    email
        .and_then(|email| clean_label(email).ok())
        .unwrap_or_else(|| UNNAMED.to_owned())
}
fn clean_label(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(err(code::NAME, "名称需为 1–100 个字符，不能包含控制字符"));
    }
    Ok(name.to_owned())
}
/// The account keys of the credential document `document`, as the one text
/// every document with the same login gives: a JSON object is written with
/// its keys in order, whatever order they were read in.
fn account_payload(document: &Value) -> String {
    let kept: Map<String, Value> = live::ACCOUNT_KEYS
        .iter()
        .filter_map(|key| Some(((*key).to_owned(), document.get(*key)?.clone())))
        .collect();
    Value::Object(kept).to_string()
}
fn payload_digest(payload: &str) -> String {
    storage::digest(payload.as_bytes())
}
fn oauth_of(payload: &str) -> Value {
    serde_json::from_str::<Value>(payload)
        .ok()
        .and_then(|mut payload| payload.get_mut("claudeAiOauth").map(Value::take))
        .unwrap_or_default()
}
/// When the access token of the login in `payload` ends. A renewed login
/// ends later, which is all that tells two logins of one account apart.
fn expires_at(payload: &str) -> Option<i64> {
    millis(&oauth_of(payload)["expiresAt"])
}
/// Whether `profile`, an `oauthAccount`, is about the account `identity`.
fn names(profile: &Value, identity: &Identity) -> bool {
    text(&profile["accountUuid"]) == Some(identity.account_uuid.as_str())
        && match (
            text(&profile["organizationUuid"]),
            identity.organization_uuid.as_deref(),
        ) {
            (Some(recorded), Some(ours)) => recorded == ours,
            _ => true,
        }
}

fn unreadable_vault() -> AppError {
    err(code::STORE, "Claude 账号库无法读取，原文件已保留")
}
fn load_vault(file: &Path) -> Result<Vault> {
    let Some(bytes) = storage::read_optional(file)? else {
        return Ok(Vault {
            schema: VAULT_SCHEMA,
            ..Vault::default()
        });
    };
    // A later version may keep what this one cannot read at all, so the
    // version is looked at on its own.
    let schema = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|vault| vault["schema"].as_u64());
    if schema.is_some_and(|schema| schema > u64::from(VAULT_SCHEMA)) {
        return Err(err(
            code::STORE_VERSION,
            "Claude 账号库版本较新，请更新 Vela",
        ));
    }
    let vault: Vault = serde_json::from_slice(&bytes).map_err(|_| unreadable_vault())?;
    if vault.schema != VAULT_SCHEMA {
        return Err(unreadable_vault());
    }
    Ok(vault)
}
fn save_vault(paths: &Paths, vault: &Vault) -> Result<()> {
    storage::private_dir(&paths.data_dir)?;
    let bytes =
        serde_json::to_vec(vault).map_err(|_| err(code::STORE, "无法保存 Claude 账号库"))?;
    storage::atomic_write(&paths.vault_file(), &bytes, None)
}
fn push_span(spans: &mut Vec<ActivationSpan>, account: &str, at: i64) -> bool {
    if spans.last().map(|span| span.account.as_str()) == Some(account) {
        return false;
    }
    let since_ms = at.max(spans.last().map_or(0, |span| span.since_ms));
    spans.push(ActivationSpan {
        account: account.to_owned(),
        since_ms,
    });
    true
}

/// Claude Code's login as it was just read, with what its global file tells
/// of accounts.
struct Live {
    /// The stored document as it is kept; `None` where nothing is.
    raw: Option<String>,
    recorded: live::Recorded,
}
/// What a stored document turned out to be.
enum Held {
    /// Nothing is kept, or what is kept signs nobody in. The document, an
    /// empty one where there is none, holds what belongs to the machine.
    SignedOut(Value),
    SignedIn(Value),
    /// Something that does not read as a credential document: one caught
    /// half written, or one of a kind nobody knows.
    Unreadable,
}
impl Live {
    fn read(paths: &Paths, store: &dyn LoginStore, interactive: bool) -> Result<Self> {
        Ok(Self {
            raw: store.read(interactive)?,
            recorded: live::recorded(&paths.global),
        })
    }
    fn held(&self) -> Held {
        let raw = self.raw.as_deref().map(str::trim).unwrap_or_default();
        if raw.is_empty() {
            return Held::SignedOut(json!({}));
        }
        match serde_json::from_str::<Value>(raw) {
            Ok(document) if document.is_object() && live::signed_in(&document) => {
                Held::SignedIn(document)
            }
            Ok(document) if document.is_object() => Held::SignedOut(document),
            _ => Held::Unreadable,
        }
    }
}
/// What looking at Claude Code's login gave.
struct Seen {
    state: ClaudeAuthState,
    /// The login read as a credential document or as none. One that did not
    /// is read again by the next round of the poll.
    clean: bool,
    /// The global file has yet to tell something: whose the login is, the
    /// profile of that account, or that it took the account a switch owes
    /// it.
    profile_wanted: bool,
}
/// Whether the login `live` is to give way to the saved one of the same
/// account: only where both tell when they end and the saved one ends later.
fn older(live: &str, saved: &str) -> bool {
    match (expires_at(live), expires_at(saved)) {
        (_, None) => false,
        (Some(live), Some(saved)) => live < saved,
        (None, Some(_)) => true,
    }
}
fn revision(vault: &Vault, login: &Value) -> String {
    let accounts: Vec<Value> = vault
        .entries
        .iter()
        .map(|e| json!([e.id, e.name, e.account_uuid, e.organization_uuid]))
        .collect();
    let digested = json!({"schema": VAULT_SCHEMA, "accounts": accounts, "login": login});
    storage::digest(digested.to_string().as_bytes())
}
/// Takes Claude Code's login as `live` read it into the saved accounts, and
/// answers them as a window is told. A login nobody saved is saved; the
/// saved login of the account that is signed in follows the one Claude Code
/// renews; the account a switch still owes the global file is written there,
/// waiting `config_wait` for that file's lock. The caller holds the lock.
fn state_with_live(paths: &Paths, live: &Live, config_wait: Duration) -> Result<Seen> {
    let mut vault = load_vault(&paths.vault_file())?;
    let held = live.held();
    let mut recorded = live.recorded.clone();
    let mut added = false;
    let mut dirty = vault.unmask_default_names();
    // Whose login it is. One saved byte for byte is the account's it was
    // saved for. One that does not name its account is told from the global
    // file, but not while a switch owes that file its account: until the
    // file names that account, it names the one before.
    let login = match &held {
        Held::SignedIn(document) => {
            let payload = account_payload(document);
            let owed = vault.pending_profile.as_deref();
            let owed = owed.and_then(|owed| vault.entries.iter().find(|entry| entry.id == owed));
            let told = match (vault.pending_profile.is_some(), owed) {
                (false, _) => &recorded.account,
                (true, Some(owed)) if names(&recorded.account, &owed.identity()) => {
                    &recorded.account
                }
                _ => &Value::Null,
            };
            let identity = vault
                .entries
                .iter()
                .find(|entry| entry.payload == payload)
                .map(StoredEntry::identity)
                .or_else(|| live::identity(document, told));
            Some((payload, identity))
        }
        _ => None,
    };
    let identity = login.as_ref().and_then(|(_, identity)| identity.as_ref());
    if let Some(owed) = vault.pending_profile.clone() {
        let entry = vault.entries.iter().find(|entry| entry.id == owed);
        match (entry, &held) {
            // Nothing is decided on a login that did not read, nor on one
            // whose account cannot be told yet.
            (Some(_), Held::Unreadable) => {}
            (Some(_), Held::SignedIn(_)) if identity.is_none() => {}
            (Some(entry), _) if identity == Some(&entry.identity()) => {
                // Marked as just fetched: a session still running with the
                // login before would otherwise fetch the profile of its own
                // account and write that back.
                let mut profile = entry.profile.clone();
                if let Some(profile) = profile.as_mut().and_then(Value::as_object_mut) {
                    profile.insert("profileFetchedAt".into(), json!(now_ms()));
                }
                if live::write_profile(&paths.global, profile.as_ref(), config_wait).is_ok() {
                    vault.pending_profile = None;
                    dirty = true;
                    recorded = live::recorded(&paths.global);
                }
            }
            // The login changed hands since, or the account was deleted.
            _ => {
                vault.pending_profile = None;
                dirty = true;
            }
        }
    }
    let mut current = None;
    if let Some((payload, Some(identity))) = &login {
        match vault.holder(identity) {
            Some(index) => {
                let entry = &mut vault.entries[index];
                if entry.payload != *payload && !older(payload, &entry.payload) {
                    entry.payload.clone_from(payload);
                    entry.updated_at = now_secs();
                    dirty = true;
                }
                current = Some(index);
            }
            None if !vault.observed_revisions.contains(&payload_digest(payload)) => {
                vault.push_new(default_name(None), identity, payload.clone());
                current = Some(vault.entries.len() - 1);
                (dirty, added) = (true, true);
            }
            // Deleted, and still the very login that was.
            None => {}
        }
        if let Some(index) = current {
            let profile = Some(&recorded.account).filter(|profile| names(profile, identity));
            let known = &recorded.known[identity.account_uuid.as_str()];
            let email = profile
                .and_then(|profile| text(&profile["emailAddress"]))
                .or_else(|| text(&known["emailAddress"]))
                .map(str::to_owned);
            dirty |= vault.entries[index].learn(profile, email);
        }
    }
    if !matches!(held, Held::Unreadable) {
        let active = current.map(|index| vault.entries[index].id.clone());
        if vault.active_id != active {
            vault.active_id = active;
            dirty = true;
        }
        if let Some(index) = current {
            let account = vault.entries[index].identity().key();
            dirty |= push_span(&mut vault.activations, &account, now_ms());
        }
    }
    if dirty {
        save_vault(paths, &vault)?;
    }
    let (login_present, login_unidentified, who) = match (&held, &login) {
        (Held::SignedOut(_), _) => (false, false, Value::Null),
        (_, Some((_, Some(identity)))) => (true, false, json!(identity.key())),
        _ => (true, true, json!("unidentified")),
    };
    let owed = vault.pending_profile.as_deref();
    let profile_pending =
        current.is_some_and(|index| owed == Some(vault.entries[index].id.as_str()));
    let profile_wanted = owed.is_some()
        || login_unidentified
        || current.is_some_and(|index| vault.entries[index].profile.is_none());
    Ok(Seen {
        state: ClaudeAuthState {
            added,
            accounts: vault
                .entries
                .iter()
                .enumerate()
                .map(|(index, entry)| entry.item(current == Some(index)))
                .collect(),
            login_present,
            login_unidentified,
            profile_pending,
            revision: revision(&vault, &who),
        },
        clean: !matches!(held, Held::Unreadable),
        profile_wanted,
    })
}
/// How long anything but a switch waits for the lock of the global file. A
/// test holds that lock on purpose and has nothing to wait for.
const BRIEF_WAIT: Duration = Duration::from_millis(if cfg!(test) { 40 } else { 500 });
/// The saved accounts and Claude Code's login as a window is told of them,
/// the login taken into the accounts first. The caller holds the lock.
fn state_at(paths: &Paths, store: &dyn LoginStore) -> Result<ClaudeAuthState> {
    let live = Live::read(paths, store, true)?;
    Ok(state_with_live(paths, &live, BRIEF_WAIT)?.state)
}
fn changed_since() -> AppError {
    err(code::CONFLICT, "Claude 登录状态已变化，请刷新后重试")
}
/// Has `alter` change the saved accounts, given them and the state they
/// give, if that state is still the one `expected` names; `alter` answers
/// whether it changed anything. Answers the state after.
fn change(
    paths: &Paths,
    store: &dyn LoginStore,
    expected: &str,
    alter: impl FnOnce(&mut Vault, &ClaudeAuthState) -> Result<bool>,
) -> Result<ClaudeAuthState> {
    with_lock(|| {
        let live = Live::read(paths, store, true)?;
        let before = state_with_live(paths, &live, BRIEF_WAIT)?.state;
        if before.revision != expected {
            return Err(changed_since());
        }
        let mut vault = load_vault(&paths.vault_file())?;
        if !alter(&mut vault, &before)? {
            return Ok(before);
        }
        save_vault(paths, &vault)?;
        Ok(state_with_live(paths, &live, BRIEF_WAIT)?.state)
    })
}

/// How long a switch waits for each of Claude Code's locks, and how long it
/// may take to reach the point where it writes the login.
#[derive(Clone, Copy, Debug)]
struct Waits {
    refresh: Duration,
    storage: Duration,
    config: Duration,
    budget: Duration,
    /// How often the locks are marked while the login store is waited for:
    /// well inside the shortest time Claude Code leaves one unmarked.
    beat: Duration,
}
const SWITCH_WAITS: Waits = Waits {
    refresh: Duration::from_secs(10),
    storage: Duration::from_secs(5),
    config: Duration::from_secs(8),
    budget: Duration::from_secs(30),
    beat: Duration::from_secs(3),
};
/// The locks a switch holds, let go last taken first.
#[derive(Default)]
struct HeldLocks(Vec<DirLock>);
impl HeldLocks {
    /// Marks every lock as still held. `false` once one of them is someone
    /// else's.
    fn renew(&mut self) -> bool {
        self.0.iter_mut().all(DirLock::renew)
    }
}
impl Drop for HeldLocks {
    fn drop(&mut self) {
        while self.0.pop().is_some() {}
    }
}
/// Why a switch stopped before the login was the other account's.
enum Halt {
    /// Nothing was written.
    Before(AppError),
    /// The login is no longer the one the switch read: Claude Code renewed
    /// it or someone signed in. Nothing was written over it.
    Changed,
    /// The write failed, and the login is the one it was before.
    Failed(AppError),
    /// The write failed and the login is not the one it was: what the write
    /// left could not be taken away again, or someone else's login is there
    /// and stays. The error says so.
    Left(AppError),
}
fn busy(message: &str) -> AppError {
    err(code::BUSY, message)
}
const LOCK_LOST: &str = "Claude Code 的登录锁已被其他进程接管，已取消切换，请重试";
/// Does `work`, which may wait as long as the keychain takes to answer, and
/// has `renew` mark the locks every `beat` meanwhile, as their holder does
/// while it works: left unmarked that long they are taken for abandoned.
/// `work` is handed the same marking, for a step it must not take once the
/// locks are someone else's: it marks them then and answers whether they
/// are still this holder's. Answers what `work` gave and whether the locks
/// were this holder's to the end. Once one is someone else's nothing is
/// marked again. pi's switch holds its lock the same way.
pub(crate) fn kept_while<T>(
    beat: Duration,
    renew: &mut (dyn FnMut() -> bool + Send),
    work: impl FnOnce(&dyn Fn() -> bool) -> T,
) -> (T, bool) {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    // Emptied once a lock is someone else's.
    let marker = Mutex::new(Some(renew));
    let mark = || {
        let mut renew = marker.lock();
        let kept = renew.as_mut().is_some_and(|renew| renew());
        if !kept {
            *renew = None;
        }
        kept
    };
    std::thread::scope(|scope| {
        // Dropped when `work` is over, which is what ends the marking.
        let (over, wait) = channel::<()>();
        let marking = scope.spawn(move || {
            while matches!(wait.recv_timeout(beat), Err(RecvTimeoutError::Timeout)) {
                if !mark() {
                    return false;
                }
            }
            mark()
        });
        let done = work(&mark);
        drop(over);
        (done, marking.join().unwrap_or(false))
    })
}
/// The credential document that signs the saved login `payload` in: its
/// account keys, and every other key of `document` as it is.
fn planned_document(document: Value, payload: &str) -> Result<String> {
    let unreadable = || err(code::STORE, "已保存的 Claude 登录无法读取，未切换");
    let (Value::Object(mut planned), Ok(Value::Object(account))) =
        (document, serde_json::from_str::<Value>(payload))
    else {
        return Err(unreadable());
    };
    for key in live::ACCOUNT_KEYS {
        planned.remove(key);
    }
    planned.extend(
        account
            .into_iter()
            .filter(|(key, _)| live::ACCOUNT_KEYS.contains(&key.as_str())),
    );
    let planned = Value::Object(planned);
    if !live::signed_in(&planned) {
        return Err(unreadable());
    }
    Ok(planned.to_string())
}
/// A switch as far as it got when it reaches the login.
struct Reached<'a> {
    waits: Waits,
    started: Instant,
    /// Whether there is a settings directory to take locks in.
    lockable: bool,
    /// The locks Claude Code renews its login under, held since the start.
    locks: &'a mut HeldLocks,
    /// The login as it was read, which the planned one takes the place of.
    original: Option<&'a str>,
    planned: &'a str,
}
/// The point of a switch after which the login is the other account's:
/// under the lock Claude Code writes its login under, the login is read once
/// more and replaced only if it is still the one that was read. The locks
/// are marked while the login store is waited for, and nothing is written
/// once one of them is someone else's. A write that fails is undone under
/// the same lock. The lock is let go before anything is done about the
/// global file, which has a lock of its own.
fn commit(
    paths: &Paths,
    store: &dyn LoginStore,
    reached: Reached,
) -> std::result::Result<(), Halt> {
    let Reached {
        waits,
        started,
        lockable,
        locks,
        original,
        planned,
    } = reached;
    if started.elapsed() > waits.budget {
        return Err(Halt::Before(busy(
            "等待 Claude Code 的时间过长，已取消切换，请重试",
        )));
    }
    let mut writing = None;
    if lockable {
        let terms = Terms {
            stale: STORAGE_STALE,
            wait: waits.storage,
        };
        let lock = DirLock::acquire(&locks::storage_lock(&paths.home), terms)
            .map_err(Halt::Before)?
            .ok_or_else(|| Halt::Before(busy("Claude Code 正在写入登录凭据，请稍后重试")))?;
        writing = Some(lock);
    }
    let mut renew = || locks.renew() && writing.as_mut().is_none_or(DirLock::renew);
    let lost = || Halt::Before(busy(LOCK_LOST));
    if !renew() {
        return Err(lost());
    }
    let read = storage::revision(original.map(str::as_bytes));
    let (now, held) = kept_while(waits.beat, &mut renew, |_| store.read(true));
    let now = now.map_err(Halt::Before)?;
    if storage::revision(now.as_deref().map(str::as_bytes)) != read {
        return Err(Halt::Changed);
    }
    if !held {
        return Err(lost());
    }
    let (written, _) = kept_while(waits.beat, &mut renew, |held| {
        store.write(planned, &read, held)
    });
    match written {
        Ok(()) => Ok(()),
        // Changed between the read above and the write.
        Err(error) if error.code == code::CONFLICT => Err(Halt::Changed),
        // The locks were someone else's when the store came to write.
        Err(error) if error.code == code::BUSY => Err(Halt::Before(error)),
        Err(error) => {
            if put_back(store, (original, planned), waits.beat, &mut renew) {
                return Err(Halt::Failed(error));
            }
            let message = format!("{}（回滚残留未恢复：Claude 登录凭据）", error.message);
            Err(Halt::Left(err(&error.code, &message)))
        }
    }
}
/// Takes away what a write that failed left, and answers whether the login
/// is the one it was before. The login is put back only under locks that are
/// still this holder's, and only in place of what that write left: the login
/// it was to put there, or something that reads as no credential document.
/// Any other document is someone else's, a login Claude Code renewed or one
/// somebody signed in with, and stays as it is.
fn put_back(
    store: &dyn LoginStore,
    (original, planned): (Option<&str>, &str),
    beat: Duration,
    renew: &mut (dyn FnMut() -> bool + Send),
) -> bool {
    let (now, held) = kept_while(beat, renew, |_| store.read(true));
    let Ok(now) = now else {
        return false;
    };
    if now.as_deref() == original {
        return true;
    }
    // Nothing is written under a lock someone else took. Where no login was
    // kept before there is none to put back, and nothing is taken away.
    let (Some(original), Some(now), true) = (original, now, held) else {
        return false;
    };
    let document = serde_json::from_str::<Value>(&now).is_ok_and(|now| now.is_object());
    if document && !live::same_document(&now, planned) {
        return false;
    }
    let found = storage::revision(Some(now.as_bytes()));
    kept_while(beat, renew, |held| store.write(original, &found, held))
        .0
        .is_ok()
}
/// Puts the saved account `id` in place of Claude Code's login.
fn switch_account_at(
    paths: &Paths,
    store: &dyn LoginStore,
    id: &str,
    expected_revision: &str,
) -> Result<ClaudeAuthState> {
    switch_account_with(paths, store, id, expected_revision, SWITCH_WAITS)
}
fn switch_account_with(
    paths: &Paths,
    store: &dyn LoginStore,
    id: &str,
    expected_revision: &str,
    waits: Waits,
) -> Result<ClaudeAuthState> {
    let _held = AUTH_LOCK.lock();
    let started = Instant::now();
    // Claude Code renews its login under these. While they are held here
    // the login that is read is the one the switch has to save and replace.
    let mut locks = HeldLocks::default();
    let lockable = storage::is_existing_user_dir(&paths.home)?;
    if lockable {
        for path in locks::refresh_locks(&paths.home)? {
            let terms = Terms {
                stale: REFRESH_STALE,
                wait: waits.refresh,
            };
            let lock = DirLock::acquire(&path, terms)?
                .ok_or_else(|| busy("Claude Code 正在刷新登录，请稍后重试"))?;
            locks.0.push(lock);
        }
    }
    // Reading the login also saves it: what is switched away from is in the
    // vault as it is now before anything is written. The keychain answers
    // when its user lets the read through, and the locks are marked until
    // then.
    let read = || Live::read(paths, store, true);
    let live = kept_while(waits.beat, &mut || locks.renew(), |_| read()).0?;
    let seen = state_with_live(paths, &live, BRIEF_WAIT)?.state;
    if seen.revision != expected_revision {
        return Err(changed_since());
    }
    let mut vault = load_vault(&paths.vault_file())?;
    let target = vault.entries[vault.index_of(id)?].clone();
    if seen.accounts.iter().any(|a| a.id == id && a.current) {
        return Ok(seen);
    }
    if target.item(false).expired {
        return Err(err(
            code::AUTH,
            "该账号的登录已过期，请在 Claude Code 里重新 /login",
        ));
    }
    let unidentified = || {
        err(
            code::AUTH,
            "无法识别 Claude Code 当前登录的账号，为避免丢失这份登录未切换；请运行一次 claude 后重试",
        )
    };
    let document = match live.held() {
        Held::SignedOut(document) | Held::SignedIn(document) if !seen.login_unidentified => {
            document
        }
        _ => return Err(unidentified()),
    };
    let planned = planned_document(document, &target.payload)?;
    if !locks.renew() {
        return Err(busy(LOCK_LOST));
    }
    // Owed from before the login is written: should nothing after the write
    // be reached, the next look at the login pays it.
    vault.pending_profile = Some(target.id.clone());
    save_vault(paths, &vault)?;
    let reached = Reached {
        waits,
        started,
        lockable,
        locks: &mut locks,
        original: live.raw.as_deref(),
        planned: &planned,
    };
    if let Err(halt) = commit(paths, store, reached) {
        // What a write left may be the login of the account the global file
        // is owed: the next look at the login decides whether it still is.
        if !matches!(halt, Halt::Left(_)) {
            vault.pending_profile = None;
            let _ = save_vault(paths, &vault);
        }
        return Err(match halt {
            Halt::Before(error) | Halt::Failed(error) | Halt::Left(error) => error,
            Halt::Changed => {
                // The login that took its place is saved like any other.
                let _ = Live::read(paths, store, true)
                    .and_then(|live| state_with_live(paths, &live, BRIEF_WAIT));
                err(
                    code::CONFLICT,
                    "Claude Code 刚刚更新了登录，已取消切换，请重试",
                )
            }
        });
    }
    // The login is the other account's from here on, and nothing below
    // undoes that: looking at it writes the account into the global file,
    // or leaves that owed, and records whose login it is now.
    locks.renew();
    Live::read(paths, store, true)
        .and_then(|live| state_with_live(paths, &live, waits.config))
        .map(|seen| seen.state)
        .map_err(|error| {
            let message = format!("登录已切换，但读取账号状态失败：{}", error.message);
            err(&error.code, &message)
        })
}
fn rename_account_at(
    paths: &Paths,
    store: &dyn LoginStore,
    id: &str,
    name: &str,
    expected_revision: &str,
) -> Result<ClaudeAuthState> {
    change(paths, store, expected_revision, |vault, _| {
        let name = clean_label(name)?;
        let index = vault.index_of(id)?;
        vault.entries[index].name = name;
        vault.entries[index].updated_at = now_secs();
        Ok(true)
    })
}
/// Forgets the saved account `id`, which may not be the one signed in: its
/// login would be saved again the moment it is looked at.
fn delete_account_at(
    paths: &Paths,
    store: &dyn LoginStore,
    id: &str,
    expected_revision: &str,
) -> Result<ClaudeAuthState> {
    change(paths, store, expected_revision, |vault, before| {
        let index = vault.index_of(id)?;
        if before.accounts.iter().any(|a| a.id == id && a.current) {
            return Err(err(
                code::CONFLICT,
                "正在使用中的账号不可直接删除，请先切换到其他账号",
            ));
        }
        let removed = vault.entries.remove(index);
        vault.remember_observed(payload_digest(&removed.payload));
        for named in [&mut vault.active_id, &mut vault.pending_profile] {
            if named.as_deref() == Some(id) {
                *named = None;
            }
        }
        Ok(true)
    })
}

/// A file of one platform's exchanged accounts: its saved accounts as one
/// document, logins included, that Vela reads back. The desktop app keeps it
/// as a file; a server reads and writes no such file. Claude's, pi's and
/// Antigravity's differ in what they keep of an account, in the schema they
/// say they are of and in what is said of a document that is not one.
pub(crate) struct Exchange<A> {
    schema: &'static str,
    unwritable: fn() -> AppError,
    not_exported: fn() -> AppError,
    accounts: PhantomData<fn() -> A>,
}
#[derive(Serialize, Deserialize)]
struct ExchangeFile<A> {
    schema: String,
    version: u32,
    accounts: Vec<A>,
}
impl<A> Exchange<A> {
    pub(crate) const fn new(
        schema: &'static str,
        unwritable: fn() -> AppError,
        not_exported: fn() -> AppError,
    ) -> Self {
        Self {
            schema,
            unwritable,
            not_exported,
            accounts: PhantomData,
        }
    }
}
impl<A: Serialize + DeserializeOwned> Exchange<A> {
    /// The document of a file of `accounts`, in the order given.
    pub(crate) fn document(&self, accounts: Vec<A>) -> Result<Value> {
        let file = ExchangeFile {
            schema: self.schema.to_owned(),
            version: 1,
            accounts,
        };
        serde_json::to_value(&file).map_err(|_| (self.unwritable)())
    }
    /// The accounts of `document`, which has to be such a file and not one
    /// a later version wrote.
    pub(crate) fn accounts(&self, document: Value) -> Result<Vec<A>> {
        let file: ExchangeFile<A> =
            serde_json::from_value(document).map_err(|_| (self.not_exported)())?;
        if file.schema != self.schema || file.version == 0 {
            return Err((self.not_exported)());
        }
        if file.version > 1 {
            return Err(err(code::IMPORT, "账号文件版本较新，请更新 Vela"));
        }
        Ok(file.accounts)
    }
    /// Writes the document of an export as the file the user chose and
    /// answers how many accounts it holds. Only the desktop app writes one.
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn write(&self, document: Value, target: &Path) -> Result<usize> {
        // Written in Vela's own shape and order, whatever else was answered.
        let file: ExchangeFile<A> =
            serde_json::from_value(document).map_err(|_| (self.unwritable)())?;
        let bytes = serde_json::to_vec_pretty(&file).map_err(|_| (self.unwritable)())?;
        storage::atomic_write(target, &bytes, None)?;
        Ok(file.accounts.len())
    }
    /// The document of the file the user picked for an import. Only the
    /// desktop app reads one.
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn read(&self, source: &Path) -> Result<Value> {
        let bytes = storage::read_optional(source)?.ok_or_else(self.not_exported)?;
        serde_json::from_slice(&bytes).map_err(|_| (self.not_exported)())
    }
}
#[cfg(feature = "desktop")]
impl<A: Serialize + DeserializeOwned + 'static> Exchange<A> {
    /// Writes the accounts `command` of `instance` gives for `args` to the
    /// file the user chooses here, offered as `file_name`, and answers how
    /// many it holds or `None` where the user chose none. The document with
    /// their logins comes from that instance's Rust to this app's and
    /// reaches no window. It is asked for once; after a failure the user
    /// exports again.
    pub(crate) async fn export(
        &'static self,
        app: tauri::AppHandle,
        r: &Arc<Runtime>,
        instances: &crate::instances::Service,
        instance: &str,
        args: Value,
        (file_name, command): (&'static str, &'static str),
    ) -> Result<Option<usize>> {
        use tauri_plugin_dialog::DialogExt;
        let failed = || err(code::EXPORT, "账号导出失败");
        let path = tauri::async_runtime::spawn_blocking(move || {
            let Some(file) = app
                .dialog()
                .file()
                .set_file_name(file_name)
                .add_filter("JSON", &["json"])
                .blocking_save_file()
            else {
                return Ok(None);
            };
            file.into_path()
                .map(Some)
                .map_err(|_| err(code::PATH, "请选择本地路径"))
        })
        .await
        .map_err(|_| failed())??;
        let Some(path) = path else {
            return Ok(None);
        };
        let document = crate::instances::on(instances, r, instance, command, args).await?;
        tauri::async_runtime::spawn_blocking(move || self.write(document, &path).map(Some))
            .await
            .map_err(|_| failed())?
    }
    /// Has `command` of `instance` take in the accounts of the file the user
    /// picks here, in a dialog titled `title`, and answers what it answered
    /// or `None` where the user picked none. The document goes from this
    /// app's Rust to that instance's, once: after a failure the user looks
    /// at the accounts before importing again.
    pub(crate) async fn import(
        &'static self,
        app: tauri::AppHandle,
        r: &Arc<Runtime>,
        instances: &crate::instances::Service,
        instance: &str,
        expected_revision: String,
        (title, command): (&'static str, &'static str),
    ) -> Result<Option<Value>> {
        use tauri_plugin_dialog::DialogExt;
        let picked = tauri::async_runtime::spawn_blocking(move || {
            let Some(file) = app
                .dialog()
                .file()
                .set_title(title)
                .add_filter("JSON", &["json"])
                .blocking_pick_file()
            else {
                return Ok(None);
            };
            let path = file
                .into_path()
                .map_err(|_| err(code::PATH, "请选择本地 JSON 文件"))?;
            self.read(&path).map(Some)
        })
        .await
        .map_err(|_| err(code::IMPORT, "账号导入失败"))??;
        let Some(document) = picked else {
            return Ok(None);
        };
        let args = json!({ "document": document, "expectedRevision": expected_revision });
        crate::instances::on(instances, r, instance, command, args)
            .await
            .map(Some)
    }
}

static EXCHANGE: Exchange<ExchangedAccount> =
    Exchange::new("vela-claude-accounts", unwritable, not_exported);
#[derive(Serialize, Deserialize)]
struct ExchangedAccount {
    name: String,
    /// The account keys of the credential document, as the vault keeps them.
    payload: String,
    /// `oauthAccount` as Claude Code recorded it for the account, if it did.
    #[serde(default)]
    profile: Option<Value>,
}
fn not_exported() -> AppError {
    err(code::IMPORT, "所选文件不是 Vela 导出的 Claude 账号文件")
}
fn unwritable() -> AppError {
    err(code::EXPORT, "无法序列化 Claude 账号")
}
/// The chosen accounts as one document, in the order they are saved. The
/// login of the account that is signed in is the one Claude Code holds now:
/// checking the revision takes it into the vault first.
fn export_accounts_document(
    paths: &Paths,
    store: &dyn LoginStore,
    expected_revision: &str,
    ids: &[String],
) -> Result<Value> {
    with_lock(|| {
        if state_at(paths, store)?.revision != expected_revision {
            return Err(changed_since());
        }
        let vault = load_vault(&paths.vault_file())?;
        if ids.is_empty() {
            return Err(err(code::ACCOUNT, "请选择要导出的 Claude 账号"));
        }
        if ids
            .iter()
            .any(|id| !vault.entries.iter().any(|entry| &entry.id == id))
        {
            return Err(err(code::ACCOUNT, "所选 Claude 账号已不存在"));
        }
        let accounts = vault
            .entries
            .into_iter()
            .filter(|entry| ids.contains(&entry.id))
            .map(|entry| ExchangedAccount {
                name: entry.name,
                payload: entry.payload,
                profile: entry.profile,
            });
        EXCHANGE.document(accounts.collect())
    })
}
/// One account of an exchanged document, read and found whole.
struct Incoming {
    name: String,
    identity: Identity,
    payload: String,
    profile: Option<Value>,
    email: Option<String>,
}
impl Incoming {
    fn read(account: ExchangedAccount) -> Result<Self> {
        let unusable = || {
            err(
                code::IMPORT,
                "账号文件中有无法识别或缺少登录的账号，未导入任何账号",
            )
        };
        if account.payload.len() > PAYLOAD_LIMIT {
            return Err(unusable());
        }
        let document: Value = serde_json::from_str(&account.payload).map_err(|_| unusable())?;
        if !document.is_object() || !live::signed_in(&document) {
            return Err(unusable());
        }
        let profile = account.profile.filter(Value::is_object);
        let identity = live::identity(&document, profile.as_ref().unwrap_or(&Value::Null))
            .ok_or_else(unusable)?;
        let profile = profile.filter(|profile| names(profile, &identity));
        let email = profile
            .as_ref()
            .and_then(|profile| text(&profile["emailAddress"]))
            .map(str::to_owned);
        // An earlier version exported an account nobody named under its
        // masked address: it is named by its whole one, as here.
        let unnamed = |name: &str| email.as_deref().and_then(masked).as_deref() == Some(name);
        let name = match account.name.trim() {
            name if name.is_empty() || unnamed(name) => default_name(email.as_deref()),
            name => clean_label(name)?,
        };
        Ok(Self {
            name,
            identity,
            // Only what goes with the account, whatever else was put in.
            payload: account_payload(&document),
            profile,
            email,
        })
    }
}
/// Takes in the accounts of an exported document. One not saved here is
/// added; a saved one takes the login of the document only where that ends
/// later than its own, and keeps its name; the account that is signed in is
/// left alone, as Claude Code renews that login. No account is signed in by
/// it. A document with one account nobody can be told from is refused whole.
fn import_accounts_document(
    paths: &Paths,
    store: &dyn LoginStore,
    expected_revision: &str,
    document: Value,
) -> Result<ClaudeImport> {
    let incoming = EXCHANGE
        .accounts(document)?
        .into_iter()
        .map(Incoming::read)
        .collect::<Result<Vec<_>>>()?;
    let (mut added, mut updated, mut skipped) = (0, 0, 0);
    let state = change(paths, store, expected_revision, |vault, before| {
        let current = before.accounts.iter().find(|a| a.current).map(|a| &a.id);
        for account in incoming {
            let index = match vault.holder(&account.identity) {
                None => {
                    vault.push_new(account.name, &account.identity, account.payload);
                    added += 1;
                    vault.entries.len() - 1
                }
                Some(index) if current == Some(&vault.entries[index].id) => {
                    skipped += 1;
                    continue;
                }
                Some(index) => {
                    let saved = &mut vault.entries[index];
                    let newer = match (expires_at(&account.payload), expires_at(&saved.payload)) {
                        (Some(theirs), Some(ours)) => theirs > ours,
                        (theirs, _) => theirs.is_some(),
                    };
                    if !newer {
                        skipped += 1;
                        continue;
                    }
                    saved.payload = account.payload;
                    saved.updated_at = now_secs();
                    updated += 1;
                    index
                }
            };
            vault.entries[index].learn(account.profile.as_ref(), account.email);
        }
        Ok(added + updated > 0)
    })?;
    Ok(ClaudeImport {
        state,
        added,
        updated,
        skipped,
    })
}

/// What the poll keeps from one round to the next.
#[derive(Default)]
pub(crate) struct PollMemo {
    /// What Claude Code's login, the vault and, while it has something to
    /// tell, the global file looked like when the login was last read.
    stamp: Option<String>,
    /// Whether the global file is among them. Claude Code rewrites that file
    /// every few seconds, so it is looked at only while it is waited for.
    profile_wanted: bool,
    /// When the login was last read, and whether that read failed.
    read_at: Option<Instant>,
    failed: bool,
}
fn poll_stamp(paths: &Paths, login: &str, with_global: bool) -> String {
    let file = |path: &Path| format!("{:?}", storage::user_file_stamp(path, u64::MAX));
    let mut stamp = format!(
        "{}|{login}|{}",
        paths.home.display(),
        file(&paths.vault_file())
    );
    if with_global {
        stamp.push('|');
        stamp.push_str(&file(&paths.global));
        // What is owed to the file is paid once its lock is free.
        stamp.push('|');
        stamp.push_str(&live::config_lock_state(&paths.global));
    }
    stamp
}
/// One round of the poll: looks at Claude Code's login if anything about it
/// changed since `memo`, and answers the state that gave; `None` where
/// nothing was looked at. A round that finds a switch at work gives up
/// rather than wait for Claude Code as long as that may, and so does one
/// nobody watches that comes too soon after the last where a read is costly.
pub(crate) fn poll_state_attentive(
    paths: &Paths,
    store: &dyn LoginStore,
    memo: &mut PollMemo,
    attentive: bool,
) -> Result<Option<ClaudeAuthState>> {
    let Some(_held) = AUTH_LOCK.try_lock_for(POLL_LOCK_WAIT) else {
        return Ok(None);
    };
    for attempt in 0..2 {
        let login = store.stamp()?;
        if attempt == 0 {
            if memo.stamp.as_ref() == Some(&poll_stamp(paths, &login, memo.profile_wanted)) {
                return Ok(None);
            }
            // A read that failed is not tried again at the pace of one
            // that is watched: it may be asking the user to let it through.
            let paced = (!attentive || memo.failed)
                && store
                    .idle_pace()
                    .zip(memo.read_at)
                    .is_some_and(|(pace, read_at)| read_at.elapsed() < pace);
            if paced {
                return Ok(None);
            }
        }
        memo.read_at = Some(Instant::now());
        memo.failed = true;
        let live = Live::read(paths, store, false)?;
        let seen = state_with_live(paths, &live, BRIEF_WAIT)?;
        memo.failed = false;
        // A stamp is kept only for a login that did not change while it was
        // read, and never for one that did not read.
        if store.stamp()? == login {
            memo.profile_wanted = seen.profile_wanted;
            memo.stamp = seen
                .clean
                .then(|| poll_stamp(paths, &login, seen.profile_wanted));
            return Ok(Some(seen.state));
        }
        if attempt == 1 {
            memo.stamp = None;
            return Ok(Some(seen.state));
        }
    }
    Ok(None)
}
/// What the runtime's poll keeps of Claude Code's login between rounds.
#[derive(Default)]
pub(crate) struct Watch {
    memo: PollMemo,
    /// The state whoever watches was last told, as it was told.
    told: Option<String>,
    /// The failure the journal was last told of.
    failure: Option<String>,
}
/// What a round of the poll has to tell, and whom.
#[derive(Debug, Default)]
struct News {
    /// For whoever watches the accounts: they differ from those told last.
    state: Option<ClaudeAuthState>,
    /// A login nobody had saved joined them.
    joined: bool,
    /// For the journal: the round failed otherwise than the one before it.
    failure: Option<AppError>,
}
impl Watch {
    /// What is new in `polled`, the outcome of a round.
    fn news(&mut self, polled: Result<Option<ClaudeAuthState>>) -> News {
        let mut news = News::default();
        match polled {
            // Nothing was looked at: what was told still stands.
            Ok(None) => {}
            Ok(Some(state)) => {
                self.failure = None;
                news.joined = state.added;
                let told = serde_json::to_string(&state).ok();
                if self.told != told {
                    self.told = told;
                    news.state = Some(state);
                }
            }
            Err(error) => {
                let failure = format!("{}:{}", error.code, error.message);
                if self.failure.as_ref() != Some(&failure) {
                    self.failure = Some(failure);
                    news.failure = Some(error);
                }
            }
        }
        news
    }
}
/// One round of the runtime's poll. A login nobody had saved joins the
/// accounts whether or not anyone is watching; whoever watches is told the
/// state when it differs from the one told last, and of a login that newly
/// joined in a notice beside it. A failure goes to the journal once.
pub(crate) async fn poll(r: &Arc<Runtime>, watch: &mut Watch, attentive: bool) {
    let paths = r.claude_auth_paths();
    let mut memo = std::mem::take(&mut watch.memo);
    let polled = tokio::task::spawn_blocking(move || {
        let store = live::system_store(&paths);
        let polled = poll_state_attentive(&paths, store.as_ref(), &mut memo, attentive);
        (memo, polled)
    })
    .await;
    let polled = match polled {
        Ok((memo, polled)) => {
            watch.memo = memo;
            polled
        }
        Err(_) => Err(err(code::PROCESS, "读取 Claude 账号任务异常中断")),
    };
    let news = watch.news(polled);
    if let Some(state) = &news.state {
        r.emit(Event::ClaudeAuth(state));
    }
    if news.joined {
        r.notice(ADDED_NOTICE);
    }
    if let Some(error) = news.failure {
        let mut record = crate::events::Record::new(
            Some(crate::gateway::ClientId::Claude),
            None,
            None,
            crate::events::Reason::AccountSync,
            crate::events::Action::Stopped,
            None,
            None,
        );
        record.details.local_code = Some(error.code);
        record.details.message = Some(error.message);
        r.diagnostics.emit(record);
    }
}

/// A saved account as the usage page names it: no identifier and no token.
// Read by usage once the main thread wires the accounts into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UsageAccount {
    /// `live::account_key` of the account.
    pub key: String,
    /// The name it is shown under.
    pub name: String,
    /// When the subscription Claude Code recorded for it began, in Unix
    /// milliseconds.
    pub subscription_created_at: Option<i64>,
}
/// When which account was the one signed in, by `live::account_key`.
#[derive(Clone, Debug, Default)]
pub(crate) struct UsageTimeline {
    spans: Vec<ActivationSpan>,
}
// Read by usage once the main thread wires the accounts into it.
impl UsageTimeline {
    /// The account that was signed in at `ms`. A login tells nothing of when
    /// it began, so what came before the first account known is its as well.
    pub fn account_at(&self, ms: i64) -> Option<&str> {
        self.spans
            .iter()
            .rfind(|span| span.since_ms <= ms)
            .or_else(|| self.spans.first())
            .map(|span| span.account.as_str())
    }
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}
/// The accounts saved under the data directory `data_dir`, in the order they
/// are saved.
// Called by usage once the main thread wires the accounts into it.
pub(crate) fn usage_accounts(data_dir: &Path) -> Result<Vec<UsageAccount>> {
    let vault = load_vault(&data_dir.join(live::VAULT_FILE))?;
    Ok(vault
        .entries
        .into_iter()
        .map(|entry| UsageAccount {
            key: entry.identity().key(),
            subscription_created_at: entry
                .profile
                .as_ref()
                .and_then(|profile| text(&profile["subscriptionCreatedAt"]))
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.timestamp_millis()),
            name: entry.name,
        })
        .collect())
}
/// When which account was signed in, as the vault under `data_dir` saw it.
// Called by usage once the main thread wires the accounts into it.
pub(crate) fn usage_timeline(data_dir: &Path) -> Result<UsageTimeline> {
    let vault = load_vault(&data_dir.join(live::VAULT_FILE))?;
    Ok(UsageTimeline {
        spans: vault.activations,
    })
}

/// Tells whoever watches the accounts, and of a login that newly joined
/// them.
fn tell(r: &Runtime, state: &ClaudeAuthState) {
    r.emit(Event::ClaudeAuth(state));
    if state.added {
        r.notice(ADDED_NOTICE);
    }
}
pub async fn get_claude_auth_state(r: &Runtime) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let state = tokio::task::spawn_blocking(move || {
        with_lock(|| state_at(&paths, live::system_store(&paths).as_ref()))
    })
    .await
    .map_err(|_| err(code::PROCESS, "读取 Claude 账号任务异常中断"))??;
    tell(r, &state);
    Ok(state)
}
pub async fn switch_claude_account(
    r: &Arc<Runtime>,
    id: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let switched = tokio::task::spawn_blocking(move || {
        let store = live::system_store(&paths);
        switch_account_at(&paths, store.as_ref(), &id, &expected_revision)
    })
    .await
    .map_err(|_| err(code::PROCESS, "切换 Claude 账号任务异常中断"));
    // The quota held in memory is the account's that was switched away
    // from, which a switch that failed after the login was written left as
    // well.
    r.usage.forget_claude_quota().await;
    let state = switched??;
    tell(r, &state);
    Ok(state)
}
pub fn rename_claude_account(
    r: &Runtime,
    id: String,
    name: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let store = live::system_store(&paths);
    rename_account_at(&paths, store.as_ref(), &id, &name, &expected_revision)
}
pub fn delete_claude_account(
    r: &Runtime,
    id: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let store = live::system_store(&paths);
    delete_account_at(&paths, store.as_ref(), &id, &expected_revision)
}
/// The chosen accounts as one document with their logins, for a desktop app
/// to write into the file of an export.
pub fn export_claude_account_document(
    r: &Runtime,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Value> {
    let paths = r.claude_auth_paths();
    let store = live::system_store(&paths);
    export_accounts_document(&paths, store.as_ref(), &expected_revision, &ids)
}
/// Takes in the accounts of the document a desktop app read from an exported
/// file, and tells whoever watches what is saved now.
pub fn import_claude_account_document(
    r: &Runtime,
    document: Value,
    expected_revision: String,
) -> Result<ClaudeImport> {
    let paths = r.claude_auth_paths();
    let store = live::system_store(&paths);
    let imported = import_accounts_document(&paths, store.as_ref(), &expected_revision, document)?;
    r.emit(Event::ClaudeAuth(&imported.state));
    Ok(imported)
}
/// Writes the chosen Claude accounts of `instance` to a file the user
/// chooses, as `Exchange::export` does.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn export_claude_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Option<usize>> {
    let args = json!({ "ids": ids, "expectedRevision": expected_revision });
    let to = (
        "vela-claude-accounts.json",
        "export_claude_account_document",
    );
    EXCHANGE
        .export(app, &r, &instances, &instance, args, to)
        .await
}
/// Has `instance` take in the Claude accounts of a file the user picks, as
/// `Exchange::import` does, and answers its `ClaudeImport`.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn import_claude_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    expected_revision: String,
) -> Result<Option<Value>> {
    let from = (
        "选择 Vela 导出的 Claude 账号文件",
        "import_claude_account_document",
    );
    EXCHANGE
        .import(app, &r, &instances, &instance, expected_revision, from)
        .await
}
#[cfg(test)]
mod tests;
