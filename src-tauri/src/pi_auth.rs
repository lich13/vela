//! pi's logins in `auth.json` and the accounts Vela keeps from them. pi holds
//! at most one login per provider, OAuth or key, and uses whichever is there
//! the next time it asks for that provider's credential; every provider is a
//! slot of its own, and an account is switched within its provider only.
//!
//! The accounts are taken from what pi signed in with and from imported
//! files, nothing else: Vela neither signs in nor renews a token. A switch
//! takes pi's own lock, saves the login it takes the place of, and replaces
//! that provider's member of the file and no other byte; pi is neither ended
//! nor restarted. A refresh token has one holder: the login switched away
//! from is kept here and nowhere else.
use crate::{
    errors::code,
    locks::{self, DirLock, Terms},
    runtime::{Event, Runtime},
    storage::{self, now_ms, AppError, Result},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use uuid::Uuid;

pub(crate) mod identity;
pub(crate) mod live;
use identity::{Credential, Kind, Profiles, Who};
use live::{AuthFile, Logins, Paths, GATEWAY_PROVIDER};

#[cfg(feature = "desktop")]
type R<'a> = tauri::State<'a, Arc<Runtime>>;
const VAULT_SCHEMA: u32 = 1;
/// What a window is told when a login nobody had saved joined the accounts.
pub(crate) const ADDED_NOTICE: &str = "pi 新账号已自动加入切换列表";
/// How near its end a login that gave way to another may have been for the
/// change to be taken for a renewal. pi renews five minutes before the end,
/// and can be told to renew sooner.
const RENEWAL_WINDOW: i64 = 10 * 60 * 1000;
/// The largest login one account of an exchanged document may hold.
const CREDENTIAL_LIMIT: usize = 256 * 1024;
/// Held by everything that reads the vault to change it. A round of the
/// poll waits a moment for it and is given up where it stays taken.
static AUTH_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
fn err(c: &str, msg: &str) -> AppError {
    AppError::new(c, msg)
}
fn with_lock<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    let _held = AUTH_LOCK.lock();
    f()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PiCredentialKind {
    Oauth,
    ApiKey,
}

/// One saved account as a window is told of it: no token.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiAccountItem {
    pub id: String,
    /// pi's provider id, as it is keyed in `auth.json`.
    pub provider: String,
    pub kind: PiCredentialKind,
    pub name: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub current: bool,
    /// The access token is past its expiry; pi renews it when it next uses
    /// the login.
    pub stale: bool,
    /// Taken for a renewal of this account without proof; the login before
    /// it is kept and can be split off.
    pub splittable: bool,
    pub updated_at: i64,
    /// When pi has to sign in again, as near as Vela can tell: a set time
    /// after Vela first saw the sign-in. Only for a provider whose sign-ins
    /// end so (Google AI Ultra).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_ends_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiLoginGroup {
    pub provider: String,
    /// The provider's display name.
    pub label: String,
    /// `auth.json` holds a login for this provider now.
    pub login_present: bool,
    /// Vela can read a quota for this provider's logins.
    pub quota: bool,
    pub accounts: Vec<PiAccountItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiAuthState {
    /// This state is the first to list a login nobody had saved. It is for
    /// the host alone and no window or other instance is told.
    #[serde(skip)]
    pub added: bool,
    pub groups: Vec<PiLoginGroup>,
    /// `auth.json` is there but cannot be read whole; nothing is saved or
    /// switched.
    pub unreadable: bool,
    /// What a change has to have been made against: the saved accounts and
    /// whose login each provider holds, but no token, so that a renewal is
    /// no conflict.
    pub revision: String,
}

/// What an import of an account file came to.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImport {
    pub state: PiAuthState,
    pub added: usize,
    /// Accounts whose saved login gave way to a newer one in the file.
    pub updated: usize,
    /// Accounts left as they were: the signed-in ones, and those whose saved
    /// login is the same or newer.
    pub skipped: usize,
}

/// From when an account was the one signed in for its provider.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ActivationSpan {
    /// The saved account, by its id.
    account: String,
    since_ms: i64,
}
/// What is kept for one of pi's providers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Book {
    /// The entry whose login the provider holds.
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    activations: Vec<ActivationSpan>,
    /// The digests of the logins of deleted accounts. A login pi still holds
    /// is not saved again while it is the one that was deleted.
    #[serde(default)]
    observed_revisions: Vec<String>,
}
impl Book {
    fn remember_observed(&mut self, digest: String) {
        self.observed_revisions.retain(|seen| *seen != digest);
        if self.observed_revisions.len() >= 64 {
            let dropped = self.observed_revisions.len() - 63;
            self.observed_revisions.drain(..dropped);
        }
        self.observed_revisions.push(digest);
    }
}
/// An account's login as it was before one that could not be told from
/// another account took its place.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Earlier {
    credential: String,
    #[serde(default)]
    identity: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    /// When the login gave way.
    since_ms: i64,
}
// Neither it nor the vault can be printed: they hold the logins.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredEntry {
    /// Vela's own name for the entry, which never changes.
    id: String,
    provider: String,
    name: String,
    /// Somebody gave the name; one nobody gave follows the address.
    #[serde(default)]
    named: bool,
    /// See `identity::Who`; `None` where nothing told whose the login is.
    #[serde(default)]
    identity: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    /// The provider's member of `auth.json` as `Credential::text`.
    credential: String,
    /// Kept while the login may be another account's than this one.
    #[serde(default)]
    earlier: Option<Earlier>,
    updated_at: i64,
    /// When Vela first saw the sign-in the login is of, for a provider
    /// whose sign-ins end a set time after (see `identity::sign_in`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signed_in_at: Option<i64>,
    /// The digest of the login its provider was last asked about for the
    /// account (see `confirm`): each login is asked about once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vault {
    schema: u32,
    #[serde(default)]
    entries: Vec<StoredEntry>,
    #[serde(default)]
    providers: BTreeMap<String, Book>,
}
fn value_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_default()
}
fn expires_of(credential: &Value) -> Option<i64> {
    let at = &credential["expires"];
    at.as_i64().or_else(|| at.as_f64().map(|at| at as i64))
}
/// Whether `login` ends before the saved login `saved` does.
fn ends_sooner(login: &Credential, saved: &str) -> bool {
    matches!(
        (login.expires(), expires_of(&value_of(saved))),
        (Some(live), Some(saved)) if live < saved
    )
}
/// The sign-in the saved login `text` of `provider` is of (see
/// `identity::sign_in`).
fn sign_in_of(provider: &str, text: &str) -> Option<String> {
    let login = Credential::parse(value_of(text))?;
    identity::sign_in(provider, &login).map(str::to_owned)
}
/// The earlier of two times either of which may be unknown.
fn earliest(one: Option<i64>, other: Option<i64>) -> Option<i64> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one, other) => one.or(other),
    }
}
impl StoredEntry {
    /// Takes `login` in place of its own. A login of another sign-in than
    /// its own is first seen now.
    fn take(&mut self, login: &Credential, now: i64) {
        let sign_in = identity::sign_in(&self.provider, login);
        if sign_in_of(&self.provider, &self.credential).as_deref() != sign_in {
            self.signed_in_at = sign_in.map(|_| now);
        }
        self.credential.clone_from(&login.text);
        self.updated_at = now;
    }
    /// Takes what is known of the account. An account nobody named takes its
    /// address for its name. Answers whether anything changed.
    fn learn(&mut self, who: &Who) -> bool {
        let mut changed = false;
        if let Some(email) = who
            .email
            .as_ref()
            .filter(|e| self.email.as_ref() != Some(*e))
        {
            if !self.named {
                self.name.clone_from(email);
            }
            self.email = Some(email.clone());
            changed = true;
        }
        if let Some(plan) = who.plan.as_ref().filter(|p| self.plan.as_ref() != Some(*p)) {
            self.plan = Some(plan.clone());
            changed = true;
        }
        changed
    }
    fn item(&self, current: bool, now: i64) -> PiAccountItem {
        let credential = value_of(&self.credential);
        let oauth = credential["type"] == "oauth";
        PiAccountItem {
            id: self.id.clone(),
            provider: self.provider.clone(),
            kind: if oauth {
                PiCredentialKind::Oauth
            } else {
                PiCredentialKind::ApiKey
            },
            name: self.name.clone(),
            email: self.email.clone(),
            plan: self.plan.clone(),
            current,
            stale: oauth && expires_of(&credential).is_some_and(|at| at <= now),
            splittable: self.earlier.is_some(),
            updated_at: self.updated_at,
            sign_in_ends_at: self
                .signed_in_at
                .filter(|_| self.provider == identity::GOOGLE)
                .map(|at| at + identity::GOOGLE_SIGN_IN),
        }
    }
}
impl Vault {
    fn index_of(&self, id: &str) -> Result<usize> {
        self.entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| err(code::ACCOUNT, "未找到指定的 pi 账号"))
    }
    /// What an account of `provider` is called until somebody names it: its
    /// address, else the provider and the first number no other account of
    /// the provider is called by.
    fn default_name(&self, provider: &str, email: Option<&str>) -> String {
        if let Some(email) = email {
            return email.to_owned();
        }
        let label = identity::label(provider);
        (1..)
            .map(|n| format!("{label} {n}"))
            .find(|name| {
                !self
                    .entries
                    .iter()
                    .any(|e| e.provider == provider && e.name == *name)
            })
            .unwrap_or(label)
    }
    /// Saves a login nobody had saved, as account `index` of the vault.
    fn push_new(
        &mut self,
        provider: &str,
        login: &Credential,
        who: Option<&Who>,
        now: i64,
    ) -> usize {
        let email = who.and_then(|who| who.email.clone());
        self.entries.push(StoredEntry {
            id: Uuid::new_v4().to_string(),
            provider: provider.to_owned(),
            name: self.default_name(provider, email.as_deref()),
            named: false,
            identity: who.map(|who| who.key.clone()),
            email,
            plan: who.and_then(|who| who.plan.clone()),
            credential: login.text.clone(),
            earlier: None,
            updated_at: now,
            signed_in_at: identity::sign_in(provider, login).map(|_| now),
            asked: None,
        });
        self.entries.len() - 1
    }
    /// The account of `provider` holding a login of the sign-in `login` is
    /// of, where the login tells one.
    fn signed_in(&self, provider: &str, login: &Credential) -> Option<usize> {
        let sign_in = identity::sign_in(provider, login)?;
        self.entries.iter().position(|e| {
            e.provider == provider
                && sign_in_of(provider, &e.credential).as_deref() == Some(sign_in)
        })
    }
    /// Has every account of its provider holding the sign-in of `login`, as
    /// account `index` does, or going by it, go by `who`, whose Google told
    /// the sign-in is, and take what it tells. Where Google told of the
    /// account before, they are folded into the account it told of: one
    /// Google account is one account, however often it signed in. Answers
    /// where account `index` is after.
    fn confirmed(&mut self, index: usize, login: &Credential, who: &Who, now: i64) -> usize {
        let provider = self.entries[index].provider.clone();
        let Some(sign_in) = identity::sign_in(&provider, login) else {
            return index;
        };
        let by_sign_in = identity::sign_in_key(&provider, login);
        let told = self.entries.iter().position(|e| {
            e.provider == provider && e.identity.as_deref() == Some(who.key.as_str())
        });
        let mut same = Vec::new();
        for (at, entry) in self.entries.iter_mut().enumerate() {
            if entry.provider != provider {
                continue;
            }
            let held = sign_in_of(&provider, &entry.credential).as_deref() == Some(sign_in);
            if held || (entry.identity.is_some() && entry.identity == by_sign_in) {
                entry.identity = Some(who.key.clone());
                entry.learn(who);
                same.push(at);
            }
        }
        let Some(told) = told else {
            return index;
        };
        self.entries[told].learn(who);
        // From the last, so that those before stay where they are.
        let mut kept = told;
        for at in same.into_iter().rev().filter(|at| *at != told) {
            kept = self.fold(at, kept, now);
        }
        kept
    }
    /// Has account `from`, which Google told is the Google account `into`
    /// is, be `into` from now on. `into` keeps its name and takes the login
    /// of `from` unless that ends sooner than its own; the login Google was
    /// asked about, pi holding it and what the timeline gave `from` go to
    /// `into`, and `from` goes. Answers where `into` is after.
    fn fold(&mut self, from: usize, into: usize, now: i64) -> usize {
        let gone = self.entries.remove(from);
        let into = if from < into { into - 1 } else { into };
        let entry = &mut self.entries[into];
        let newer = Credential::parse(value_of(&gone.credential))
            .is_some_and(|login| !ends_sooner(&login, &entry.credential));
        if newer {
            // When it was first seen goes with the sign-in.
            entry.signed_in_at = if sign_in_of(&gone.provider, &gone.credential)
                == sign_in_of(&entry.provider, &entry.credential)
            {
                earliest(entry.signed_in_at, gone.signed_in_at)
            } else {
                gone.signed_in_at
            };
            entry.credential = gone.credential;
        }
        if gone.asked.is_some() {
            entry.asked = gone.asked;
        }
        if entry.earlier.is_none() {
            entry.earlier = gone.earlier;
        }
        entry.updated_at = now;
        if let Some(book) = self.providers.get_mut(&gone.provider) {
            if book.active.as_deref() == Some(gone.id.as_str()) {
                book.active = Some(entry.id.clone());
            }
            for span in &mut book.activations {
                if span.account == gone.id {
                    span.account.clone_from(&entry.id);
                }
            }
            book.activations
                .dedup_by(|later, earlier| later.account == earlier.account);
        }
        into
    }
    /// Gives an account saved before Vela kept when it first saw a sign-in
    /// the time the account was first the one signed in: the nearest it
    /// knows. Answers whether anything changed.
    fn backfill(&mut self) -> bool {
        let mut changed = false;
        let Self {
            entries, providers, ..
        } = self;
        for entry in entries.iter_mut().filter(|e| e.signed_in_at.is_none()) {
            if sign_in_of(&entry.provider, &entry.credential).is_none() {
                continue;
            }
            let first = providers.get(&entry.provider).and_then(|book| {
                book.activations
                    .iter()
                    .filter(|span| span.account == entry.id)
                    .map(|span| span.since_ms)
                    .min()
            });
            if first.is_some() {
                entry.signed_in_at = first;
                changed = true;
            }
        }
        changed
    }
}
fn clean_label(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(err(code::NAME, "名称需为 1–100 个字符，不能包含控制字符"));
    }
    Ok(name.to_owned())
}

fn unreadable_vault() -> AppError {
    err(code::STORE, "pi 账号库无法读取，原文件已保留")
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
        return Err(err(code::STORE_VERSION, "pi 账号库版本较新，请更新 Vela"));
    }
    let vault: Vault = serde_json::from_slice(&bytes).map_err(|_| unreadable_vault())?;
    if vault.schema != VAULT_SCHEMA {
        return Err(unreadable_vault());
    }
    Ok(vault)
}
/// The saved account, by its id and name, whose login `login` is, as
/// `provider`'s login in pi's `auth.json` now: the account holding that very
/// login, else the one holding its sign-in, else the one the login itself
/// tells it is. A login no saved account is known to hold yet, as one signed
/// in or switched to before the accounts are looked at again, is no
/// account's. Reads only.
pub(crate) fn holder(
    data_dir: &Path,
    provider: &str,
    login: &Credential,
) -> Option<(String, String)> {
    let vault = load_vault(&data_dir.join(live::VAULT_FILE)).ok()?;
    let held = |e: &&StoredEntry| e.provider == provider;
    let entry = vault
        .entries
        .iter()
        .filter(held)
        .find(|e| e.credential == login.text)
        .or_else(|| Some(&vault.entries[vault.signed_in(provider, login)?]))
        .or_else(|| {
            let who = identity::local(provider, login)?;
            vault
                .entries
                .iter()
                .filter(held)
                .find(|e| e.identity.as_deref() == Some(who.key.as_str()))
        })?;
    Some((entry.id.clone(), entry.name.clone()))
}
fn save_vault(paths: &Paths, vault: &Vault) -> Result<()> {
    storage::private_dir(&paths.data_dir)?;
    let bytes = serde_json::to_vec(vault).map_err(|_| err(code::STORE, "无法保存 pi 账号库"))?;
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
/// Has what the timeline gave `from` since `since` be `to`'s: the login that
/// took `from`'s place then was `to`'s all along.
fn reassign(spans: &mut Vec<ActivationSpan>, from: &str, to: &str, since: i64) {
    let held = spans.iter().rposition(|span| span.since_ms <= since);
    for span in spans.iter_mut() {
        if span.since_ms >= since && span.account == from {
            span.account = to.to_owned();
        }
    }
    if let Some(index) = held.filter(|index| spans[*index].account == from) {
        spans.insert(
            index + 1,
            ActivationSpan {
                account: to.to_owned(),
                since_ms: since,
            },
        );
    }
    spans.dedup_by(|later, earlier| later.account == earlier.account);
}

/// Whether the login `credential` and the saved login `saved` are both OAuth
/// ones and the saved one would have lasted well past when it gave way.
fn lasting(credential: &Credential, saved: &str, now: i64) -> Option<bool> {
    let saved = value_of(saved);
    if credential.kind != Kind::Oauth || saved["type"] != "oauth" {
        return None;
    }
    Some(expires_of(&saved).is_some_and(|at| at > now + RENEWAL_WINDOW))
}
/// What taking a login into the vault did.
struct Absorbed {
    /// The account the login is; `None` for the login of an account that
    /// was deleted.
    index: Option<usize>,
    changed: bool,
    added: bool,
}
impl Absorbed {
    fn found(index: usize, changed: bool) -> Self {
        Self {
            index: Some(index),
            changed,
            added: false,
        }
    }
}
/// Takes `login`, `provider`'s login as pi holds it, into the vault. The
/// login a saved account holds is that account's, and so is a renewal of a
/// sign-in it holds. Otherwise whose it is is told where anything tells, and
/// an account it is found to be takes it in place of its own unless it ended
/// sooner. Where nothing tells it apart from the login seen last, a login
/// that gave way while it would have lasted makes a new account; one that
/// gave way near its end is taken for its renewal, and the login before is
/// kept for the account in case it was not.
fn absorb(
    vault: &mut Vault,
    provider: &str,
    login: &Credential,
    profiles: &dyn Profiles,
    now: i64,
) -> Absorbed {
    let held = |e: &StoredEntry| e.provider == provider;
    if let Some(index) = vault
        .entries
        .iter()
        .position(|e| held(e) && e.credential == login.text)
    {
        let (index, changed) = confirm(vault, index, login, profiles, now);
        return Absorbed::found(index, changed);
    }
    let digest = storage::digest(login.text.as_bytes());
    let book = vault.providers.get(provider);
    if book.is_some_and(|book| book.observed_revisions.contains(&digest)) {
        return Absorbed {
            index: None,
            changed: false,
            added: false,
        };
    }
    if let Some(index) = vault.signed_in(provider, login) {
        let entry = &mut vault.entries[index];
        let renewed = !ends_sooner(login, &entry.credential);
        if renewed {
            entry.take(login, now);
        }
        let (index, confirmed) = confirm(vault, index, login, profiles, now);
        return Absorbed::found(index, renewed || confirmed);
    }
    // A login Google was asked about is the account's it was found to be.
    if let Some(index) = vault
        .entries
        .iter()
        .position(|e| held(e) && e.asked.as_deref() == Some(digest.as_str()))
    {
        return Absorbed::found(index, false);
    }
    let asked =
        identity::sign_in(provider, login).is_some() && identity::asks(provider, login, now);
    // What Google does not tell, the sign-in does, as it did before Google
    // was asked.
    let who = identity::identify(provider, login, profiles, now).or_else(|| {
        identity::sign_in_key(provider, login).map(|key| Who {
            key,
            email: None,
            plan: None,
        })
    });
    let mut absorbed = place(vault, provider, login, who.as_ref(), now);
    if let Some(index) = absorbed.index.filter(|_| asked) {
        vault.entries[index].asked = Some(digest);
        absorbed.changed = true;
    }
    absorbed
}
/// Takes `login`, `provider`'s login that no saved account holds, into the
/// vault as `absorb` tells, `who` being whose it is told to be.
fn place(
    vault: &mut Vault,
    provider: &str,
    login: &Credential,
    who: Option<&Who>,
    now: i64,
) -> Absorbed {
    let held = |e: &StoredEntry| e.provider == provider;
    let active = vault
        .providers
        .get(provider)
        .and_then(|book| book.active.as_deref())
        .and_then(|id| vault.entries.iter().position(|e| held(e) && e.id == id));
    if let Some(who) = who {
        // Of accounts found to be one, the one pi holds comes first.
        let known = vault
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| held(e) && e.identity.as_deref() == Some(who.key.as_str()))
            .min_by_key(|(index, _)| Some(*index) != active)
            .map(|(index, _)| index);
        if let Some(index) = known {
            let entry = &mut vault.entries[index];
            let mut changed = entry.learn(who);
            if !ends_sooner(login, &entry.credential) {
                entry.take(login, now);
                changed = true;
            }
            return Absorbed::found(index, changed);
        }
    }
    if let Some(index) = active {
        let entry = &mut vault.entries[index];
        let told_apart = who.is_some() && entry.identity.is_some();
        if !told_apart && lasting(login, &entry.credential, now) == Some(false) {
            if entry.earlier.is_none() {
                entry.earlier = Some(Earlier {
                    credential: entry.credential.clone(),
                    identity: entry.identity.clone(),
                    email: entry.email.clone(),
                    plan: entry.plan.clone(),
                    since_ms: now,
                });
            }
            entry.take(login, now);
            // Unproven: the account is known again only from what tells.
            entry.identity = who.map(|who| who.key.clone());
            if let Some(who) = who {
                entry.learn(who);
            }
            return Absorbed::found(index, true);
        }
    }
    let index = vault.push_new(provider, login, who, now);
    Absorbed {
        index: Some(index),
        changed: true,
        added: true,
    }
}
/// Asks Google whose `login`, account `index`'s login or a renewal of its
/// sign-in, is where Google has not told whose the account is: once for
/// each login, while its access token lasts. What Google tells, every
/// account of the sign-in goes by, and one Google told of before takes them
/// in. Answers where account `index` is after, and whether anything changed.
fn confirm(
    vault: &mut Vault,
    index: usize,
    login: &Credential,
    profiles: &dyn Profiles,
    now: i64,
) -> (usize, bool) {
    let entry = &vault.entries[index];
    let provider = entry.provider.clone();
    let digest = storage::digest(login.text.as_bytes());
    let due = identity::unconfirmed(&provider, entry.identity.as_deref(), login)
        && identity::asks(&provider, login, now)
        && entry.asked.as_deref() != Some(digest.as_str());
    if !due {
        return (index, false);
    }
    let who = identity::identify(&provider, login, profiles, now);
    vault.entries[index].asked = Some(digest);
    let index = match who {
        Some(who) => vault.confirmed(index, login, &who, now),
        None => index,
    };
    (index, true)
}

/// What looking at pi's logins gave.
struct Seen {
    state: PiAuthState,
    /// Providers whose member of the file is no login pi takes.
    unknown: Vec<String>,
    /// The file read whole, or was not there. One that did not is read
    /// again by the next round of the poll.
    clean: bool,
}
/// Takes pi's logins as `raw`, its `auth.json`, holds them into the saved
/// accounts and answers them as a window is told. A file caught half
/// written changes nothing; a provider whose member is gone is signed out,
/// its accounts kept. The caller holds the lock.
fn state_with(paths: &Paths, raw: Option<&[u8]>, profiles: &dyn Profiles) -> Result<Seen> {
    let mut vault = load_vault(&paths.vault_file())?;
    let now = now_ms();
    let logins = live::logins(raw);
    let (mut dirty, mut added) = (vault.backfill(), false);
    let mut unknown = Vec::new();
    if let Logins::Read(members) = &logins {
        let named: BTreeSet<&str> = members.iter().map(|(p, _)| p.as_str()).collect();
        for (provider, book) in &mut vault.providers {
            if !named.contains(provider.as_str()) && book.active.take().is_some() {
                dirty = true;
            }
        }
        for (provider, login) in members {
            if provider == GATEWAY_PROVIDER {
                continue;
            }
            let Some(login) = login else {
                unknown.push(provider.clone());
                continue;
            };
            let absorbed = absorb(&mut vault, provider, login, profiles, now);
            dirty |= absorbed.changed;
            added |= absorbed.added;
            let active = absorbed.index.map(|index| vault.entries[index].id.clone());
            let book = vault.providers.entry(provider.clone()).or_default();
            if book.active != active {
                book.active.clone_from(&active);
                dirty = true;
            }
            if let Some(id) = active {
                dirty |= push_span(&mut book.activations, &id, now);
            }
        }
    }
    if dirty {
        save_vault(paths, &vault)?;
    }
    Ok(Seen {
        state: view(&vault, &logins, &unknown, added, now),
        unknown,
        clean: !matches!(logins, Logins::Unreadable),
    })
}
/// The saved accounts by provider as a window is told of them.
fn view(vault: &Vault, logins: &Logins, unknown: &[String], added: bool, now: i64) -> PiAuthState {
    let present: Option<BTreeSet<&str>> = match logins {
        Logins::Read(members) => Some(members.iter().map(|(p, _)| p.as_str()).collect()),
        Logins::Unreadable => None,
    };
    let mut providers: Vec<&str> = vault
        .entries
        .iter()
        .map(|e| e.provider.as_str())
        .chain(present.iter().flatten().copied())
        .filter(|provider| *provider != GATEWAY_PROVIDER)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    providers.sort_by_key(|provider| identity::rank(provider));
    let groups: Vec<PiLoginGroup> = providers
        .into_iter()
        .map(|provider| {
            let active = vault
                .providers
                .get(provider)
                .and_then(|book| book.active.as_deref());
            // A file that could not be read keeps what was seen last.
            let login_present = present
                .as_ref()
                .map_or(active.is_some(), |names| names.contains(provider));
            let current =
                active.filter(|_| login_present && !unknown.iter().any(|p| p == provider));
            PiLoginGroup {
                provider: provider.to_owned(),
                label: identity::label(provider),
                login_present,
                quota: identity::quota(provider),
                accounts: vault
                    .entries
                    .iter()
                    .filter(|e| e.provider == provider)
                    .map(|e| e.item(current == Some(e.id.as_str()), now))
                    .collect(),
            }
        })
        .collect();
    let accounts: Vec<Value> = vault
        .entries
        .iter()
        .map(|e| json!([e.id, e.provider, e.name, e.earlier.is_some()]))
        .collect();
    let held: Vec<Value> = groups
        .iter()
        .map(|g| {
            let current = g.accounts.iter().find(|a| a.current).map(|a| &a.id);
            json!([g.provider, g.login_present, current])
        })
        .collect();
    let digested = json!({
        "schema": VAULT_SCHEMA,
        "accounts": accounts,
        "held": held,
        "unreadable": present.is_none(),
    });
    PiAuthState {
        added,
        groups,
        unreadable: present.is_none(),
        revision: storage::digest(digested.to_string().as_bytes()),
    }
}
/// The saved accounts and pi's logins as a window is told of them, the
/// logins taken into the accounts first. The caller holds the lock.
fn state_at(paths: &Paths, file: &dyn AuthFile, profiles: &dyn Profiles) -> Result<PiAuthState> {
    let raw = file.read()?;
    Ok(state_with(paths, raw.as_deref(), profiles)?.state)
}
fn changed_since() -> AppError {
    err(code::CONFLICT, "pi 登录状态已变化，请刷新后重试")
}
/// Has `alter` change the saved accounts, given them and the state they
/// give, if that state is still the one `expected` names; `alter` answers
/// whether it changed anything. Answers the state after.
fn change(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    expected: &str,
    alter: impl FnOnce(&mut Vault, &PiAuthState) -> Result<bool>,
) -> Result<PiAuthState> {
    with_lock(|| {
        let raw = file.read()?;
        let before = state_with(paths, raw.as_deref(), profiles)?.state;
        if before.revision != expected {
            return Err(changed_since());
        }
        let mut vault = load_vault(&paths.vault_file())?;
        if !alter(&mut vault, &before)? {
            return Ok(before);
        }
        save_vault(paths, &vault)?;
        Ok(state_with(paths, raw.as_deref(), profiles)?.state)
    })
}
fn is_current(state: &PiAuthState, id: &str) -> bool {
    state
        .groups
        .iter()
        .flat_map(|g| &g.accounts)
        .any(|a| a.id == id && a.current)
}

/// How long a switch waits for pi's lock, and how often it marks the lock
/// while it holds it: well inside the ten seconds pi's quickest look at it
/// allows.
#[derive(Clone, Copy, Debug)]
struct Waits {
    lock: Duration,
    beat: Duration,
}
/// pi holds its lock through a renewal, which it gives fifteen seconds.
const SWITCH_WAITS: Waits = Waits {
    lock: Duration::from_secs(20),
    beat: Duration::from_secs(3),
};
/// How long pi's lock may stay unmarked before it is taken for abandoned:
/// the longest pi itself allows, and some to spare.
const LOCK_STALE: Duration = Duration::from_secs(40);
const LOCK_LOST: &str = "pi 的登录锁已被其他进程接管，已取消切换，请重试";
fn busy(message: &str) -> AppError {
    err(code::BUSY, message)
}
/// Why a switch stopped after it tried to write.
enum Halt {
    /// The file is no longer the one the switch read: someone wrote it
    /// without pi's lock. Nothing was written over it.
    Changed,
    /// The write failed, and the file is the one it was before.
    Failed(AppError),
    /// The write failed and the file is not the one it was: what the write
    /// left could not be taken away again, or someone else's login is there
    /// and stays. The error says so.
    Left(AppError),
}
/// Whether the file holds the login of `target` as its provider's.
fn verify(file: &dyn AuthFile, target: &StoredEntry) -> Result<()> {
    let now = file.read()?;
    live::holds(now.as_deref(), &target.provider, &target.credential)
        .then_some(())
        .ok_or_else(|| err(code::AUTH, "pi 登录写入后校验失败"))
}
/// Takes away what a write that failed left, and answers whether the file is
/// the one it was before. It is put back only under a lock that is still
/// this holder's, and only in place of what that write left: the file it was
/// to write, or one that cannot be read whole. Any other file is someone
/// else's and stays as it is; where there was no file before, nothing is
/// taken away.
fn put_back(
    file: &dyn AuthFile,
    (original, planned): (Option<&[u8]>, &str),
    beat: Duration,
    renew: &mut (dyn FnMut() -> bool + Send),
) -> bool {
    let (now, held) = crate::claude_auth::kept_while(beat, renew, |_| file.read());
    let Ok(now) = now else {
        return false;
    };
    if now.as_deref() == original {
        return true;
    }
    let (Some(original), Some(now), true) = (original, now, held) else {
        return false;
    };
    let ours = now == planned.as_bytes() || matches!(live::logins(Some(&now)), Logins::Unreadable);
    if !ours {
        return false;
    }
    let found = storage::revision(Some(&now));
    crate::claude_auth::kept_while(beat, renew, |_| file.write(original, &found))
        .0
        .is_ok()
}
fn switch_account_at(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    id: &str,
    expected_revision: &str,
) -> Result<PiAuthState> {
    switch_account_with(paths, file, profiles, id, expected_revision, SWITCH_WAITS)
}
/// Puts the saved account `id` in place of its provider's login in pi. pi's
/// own lock is held from before the file is read until after it is written
/// and read back, marked meanwhile; where pi is renewing a login the switch
/// waits for it and, once the wait is over, changes nothing.
fn switch_account_with(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    id: &str,
    expected_revision: &str,
    waits: Waits,
) -> Result<PiAuthState> {
    let _held = AUTH_LOCK.lock();
    // What pi holds is taken in before its lock is: whose a new login is
    // may be asked of Anthropic or Google, and pi is not kept from its lock
    // that long. Under the lock the same login is found saved and nothing
    // is asked. Whatever stops this look stops the one under the lock too.
    let _ = state_at(paths, file, profiles);
    let vault = load_vault(&paths.vault_file())?;
    let target = vault.entries[vault.index_of(id)?].clone();
    if !storage::is_existing_user_dir(paths.home())? {
        return Err(err(code::PATH, "未找到 pi 的配置目录，未切换"));
    }
    let lock = locks::beside(&paths.auth)?
        .ok_or_else(|| err(code::SYMLINK, "pi 的 auth.json 指向用户目录之外，未切换"))?;
    let terms = Terms {
        stale: LOCK_STALE,
        wait: waits.lock,
    };
    let mut lock =
        DirLock::acquire(&lock, terms)?.ok_or_else(|| busy("pi 正在更新登录，请稍后重试"))?;
    let halt = {
        let mut renew = || lock.renew();
        // Under pi's lock the login read is the one to save and to replace:
        // reading it saves it, so that what is switched away from is in the
        // vault as it is now before anything is written.
        let (read, held) = crate::claude_auth::kept_while(waits.beat, &mut renew, |_| {
            let raw = file.read()?;
            let seen = state_with(paths, raw.as_deref(), profiles)?;
            Ok::<_, AppError>((raw, seen))
        });
        let (raw, seen) = read?;
        if !held {
            return Err(busy(LOCK_LOST));
        }
        if seen.state.revision != expected_revision {
            return Err(changed_since());
        }
        if !seen.clean {
            return Err(live::unreadable());
        }
        if is_current(&seen.state, id) {
            return Ok(seen.state);
        }
        if seen.unknown.contains(&target.provider) {
            return Err(err(
                code::AUTH,
                "pi 当前的该服务商登录无法识别，为避免丢失这份登录未切换",
            ));
        }
        let original = raw.as_deref();
        let planned = live::planned(original, &target.provider, &target.credential)?;
        let read = storage::revision(original);
        if !renew() {
            return Err(busy(LOCK_LOST));
        }
        let (written, _) = crate::claude_auth::kept_while(waits.beat, &mut renew, |_| {
            file.write(planned.as_bytes(), &read)
                .and_then(|()| verify(file, &target))
        });
        match written {
            Ok(()) => None,
            // Changed between the read and the write.
            Err(error) if error.code == code::CONFLICT => Some(Halt::Changed),
            Err(error) => Some(
                if put_back(file, (original, &planned), waits.beat, &mut renew) {
                    Halt::Failed(error)
                } else {
                    let message = format!("{}（回滚残留未恢复：pi 的 auth.json）", error.message);
                    Halt::Left(err(&error.code, &message))
                },
            ),
        }
    };
    drop(lock);
    match halt {
        None => {}
        Some(Halt::Failed(error) | Halt::Left(error)) => return Err(error),
        Some(Halt::Changed) => {
            // The login that took its place is saved like any other.
            let _ = state_at(paths, file, profiles);
            return Err(err(code::CONFLICT, "pi 刚刚更新了登录，已取消切换，请重试"));
        }
    }
    // The provider holds the other account's login from here on: looking at
    // it records whose login it is now.
    state_at(paths, file, profiles).map_err(|error| {
        let message = format!("登录已切换，但读取账号状态失败：{}", error.message);
        err(&error.code, &message)
    })
}
fn rename_account_at(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    (id, name): (&str, &str),
    expected_revision: &str,
) -> Result<PiAuthState> {
    change(paths, file, profiles, expected_revision, |vault, _| {
        let name = clean_label(name)?;
        let index = vault.index_of(id)?;
        let entry = &mut vault.entries[index];
        entry.name = name;
        entry.named = true;
        entry.updated_at = now_ms();
        Ok(true)
    })
}
/// Forgets the saved account `id`, which may not be the one its provider
/// holds: that login would be saved again the moment it is looked at.
fn delete_account_at(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    id: &str,
    expected_revision: &str,
) -> Result<PiAuthState> {
    change(paths, file, profiles, expected_revision, |vault, before| {
        let index = vault.index_of(id)?;
        if is_current(before, id) {
            return Err(err(
                code::CONFLICT,
                "正在使用中的账号不可直接删除，请先切换到其他账号",
            ));
        }
        let removed = vault.entries.remove(index);
        let book = vault.providers.entry(removed.provider).or_default();
        book.remember_observed(storage::digest(removed.credential.as_bytes()));
        if book.active.as_deref() == Some(id) {
            book.active = None;
        }
        Ok(true)
    })
}
/// Parts the login account `id` took without proof from the account it was
/// taken for: the account gets back the login it had before, and the login
/// it holds now becomes an account of its own, which is also the account the
/// timeline names since that login took over.
fn split_account_at(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    id: &str,
    expected_revision: &str,
) -> Result<PiAuthState> {
    change(paths, file, profiles, expected_revision, |vault, _| {
        let index = vault.index_of(id)?;
        let Some(earlier) = vault.entries[index].earlier.take() else {
            return Err(err(code::ACCOUNT, "该账号没有可拆分的登录"));
        };
        let now = now_ms();
        let entry = vault.entries[index].clone();
        // What the account was known by since then is the new login's only
        // where something told it.
        let told = entry.identity.is_some();
        let email = entry.email.clone().filter(|_| told);
        let plan = entry.plan.clone().filter(|_| told);
        let mut split = StoredEntry {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            named: false,
            email,
            plan,
            earlier: None,
            updated_at: now,
            ..entry
        };
        split.name = vault.default_name(&split.provider, split.email.as_deref());
        let original = &mut vault.entries[index];
        // When Vela first saw the sign-in it gets back is not known.
        if sign_in_of(&original.provider, &earlier.credential)
            != sign_in_of(&original.provider, &original.credential)
        {
            original.signed_in_at = None;
        }
        original.credential = earlier.credential;
        original.identity = earlier.identity;
        original.email = earlier.email;
        original.plan = earlier.plan;
        original.updated_at = now;
        let book = vault.providers.entry(split.provider.clone()).or_default();
        if book.active.as_deref() == Some(id) {
            book.active = Some(split.id.clone());
        }
        reassign(&mut book.activations, id, &split.id, earlier.since_ms);
        vault.entries.insert(index + 1, split);
        Ok(true)
    })
}

const EXCHANGE_SCHEMA: &str = "vela-pi-accounts";
/// The saved accounts as one document, logins included, that Vela reads
/// back. The desktop app keeps it as a file; a server reads and writes no
/// such file.
#[derive(Serialize, Deserialize)]
struct ExchangeFile {
    schema: String,
    version: u32,
    accounts: Vec<ExchangedAccount>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExchangedAccount {
    provider: String,
    name: String,
    /// The provider's member of `auth.json`.
    credential: Value,
    /// What told whose the login is where its token does not tell it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan: Option<String>,
    /// When Vela first saw the sign-in, for a provider whose sign-ins end
    /// a set time after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signed_in_at: Option<i64>,
}
fn not_exported() -> AppError {
    err(code::IMPORT, "所选文件不是 Vela 导出的 pi 账号文件")
}
fn unwritable() -> AppError {
    err(code::EXPORT, "无法序列化 pi 账号")
}
/// The chosen accounts as one document, in the order they are saved. The
/// login a provider holds is the one pi holds now: checking the revision
/// takes it into the vault first.
fn export_accounts_document(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    expected_revision: &str,
    ids: &[String],
) -> Result<Value> {
    with_lock(|| {
        if state_at(paths, file, profiles)?.revision != expected_revision {
            return Err(changed_since());
        }
        let vault = load_vault(&paths.vault_file())?;
        if ids.is_empty() {
            return Err(err(code::ACCOUNT, "请选择要导出的 pi 账号"));
        }
        if ids
            .iter()
            .any(|id| !vault.entries.iter().any(|e| &e.id == id))
        {
            return Err(err(code::ACCOUNT, "所选 pi 账号已不存在"));
        }
        let file = ExchangeFile {
            schema: EXCHANGE_SCHEMA.to_owned(),
            version: 1,
            accounts: vault
                .entries
                .into_iter()
                .filter(|e| ids.contains(&e.id))
                .map(|e| ExchangedAccount {
                    credential: value_of(&e.credential),
                    provider: e.provider,
                    name: e.name,
                    identity: e.identity,
                    email: e.email,
                    plan: e.plan,
                    signed_in_at: e.signed_in_at,
                })
                .collect(),
        };
        serde_json::to_value(&file).map_err(|_| unwritable())
    })
}
/// One account of an exchanged document, read and found whole.
struct Incoming {
    provider: String,
    name: Option<String>,
    login: Credential,
    who: Option<Who>,
    /// When the sign-in was first seen where the document comes from.
    signed_in_at: Option<i64>,
}
impl Incoming {
    fn read(account: ExchangedAccount) -> Result<Self> {
        let unusable = || {
            err(
                code::IMPORT,
                "账号文件中有无法识别或缺少登录的账号，未导入任何账号",
            )
        };
        let provider = clean_label(&account.provider).map_err(|_| unusable())?;
        if provider == GATEWAY_PROVIDER || provider != account.provider {
            return Err(unusable());
        }
        let login = Credential::parse(account.credential).ok_or_else(unusable)?;
        if login.text.len() > CREDENTIAL_LIMIT {
            return Err(unusable());
        }
        // pi runs a key that starts with `!` as a command: one from a file
        // would run the moment it is switched to.
        if login
            .key()
            .is_some_and(|key| key.trim_start().starts_with('!'))
        {
            return Err(err(
                code::IMPORT,
                "账号文件中有以 ! 开头的 Key，pi 会把它当作命令执行，未导入任何账号",
            ));
        }
        let shown = |text: Option<String>| {
            text.filter(|t| !t.is_empty() && t.len() <= 320 && !t.chars().any(char::is_control))
        };
        // What the login itself tells comes first; what the file says is
        // taken only where it tells nothing, and a Google sign-in nothing
        // told goes by itself.
        let who = identity::local(&provider, &login)
            .or_else(|| {
                let key = shown(account.identity)?;
                Some(Who {
                    key,
                    email: shown(account.email),
                    plan: shown(account.plan),
                })
            })
            .or_else(|| {
                identity::sign_in_key(&provider, &login).map(|key| Who {
                    key,
                    email: None,
                    plan: None,
                })
            });
        let signed_in_at = account
            .signed_in_at
            .filter(|at| *at > 0 && identity::sign_in(&provider, &login).is_some());
        let name = match account.name.trim() {
            "" => None,
            name => Some(clean_label(name)?),
        };
        Ok(Self {
            provider,
            name,
            login,
            who,
            signed_in_at,
        })
    }
}
/// Takes in the accounts of an exported document. One not saved here is
/// added; a saved one takes the login of the document only where that ends
/// later than its own, and keeps its name; the account a provider holds is
/// left alone, as pi renews that login. No account is signed in by it. A
/// document with one account that is no login pi takes is refused whole.
fn import_accounts_document(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    expected_revision: &str,
    document: Value,
) -> Result<PiImport> {
    let exchanged: ExchangeFile = serde_json::from_value(document).map_err(|_| not_exported())?;
    if exchanged.schema != EXCHANGE_SCHEMA || exchanged.version == 0 {
        return Err(not_exported());
    }
    if exchanged.version > 1 {
        return Err(err(code::IMPORT, "账号文件版本较新，请更新 Vela"));
    }
    let incoming = exchanged
        .accounts
        .into_iter()
        .map(Incoming::read)
        .collect::<Result<Vec<_>>>()?;
    let (mut added, mut updated, mut skipped) = (0, 0, 0);
    let state = change(paths, file, profiles, expected_revision, |vault, before| {
        let now = now_ms();
        for account in incoming {
            let Incoming {
                provider,
                name,
                login,
                who,
                signed_in_at,
            } = account;
            let key = who.as_ref().map(|who| who.key.as_str());
            let saved = vault
                .entries
                .iter()
                .position(|e| {
                    e.provider == provider
                        && (e.credential == login.text
                            || key.is_some_and(|key| e.identity.as_deref() == Some(key)))
                })
                .or_else(|| vault.signed_in(&provider, &login));
            let index = match saved {
                None => {
                    let index = vault.push_new(&provider, &login, who.as_ref(), now);
                    if let Some(name) = name {
                        vault.entries[index].name = name;
                        vault.entries[index].named = true;
                    }
                    added += 1;
                    index
                }
                Some(index) if is_current(before, &vault.entries[index].id) => {
                    skipped += 1;
                    continue;
                }
                Some(index) => {
                    let entry = &mut vault.entries[index];
                    let newer = match (login.expires(), expires_of(&value_of(&entry.credential))) {
                        (Some(theirs), Some(ours)) => theirs > ours,
                        (theirs, _) => theirs.is_some(),
                    };
                    if entry.credential == login.text || !newer {
                        skipped += 1;
                        continue;
                    }
                    entry.take(&login, now);
                    updated += 1;
                    index
                }
            };
            let entry = &mut vault.entries[index];
            if let Some(who) = &who {
                // Whose Google told a sign-in is goes with it.
                if identity::unconfirmed(&provider, entry.identity.as_deref(), &login)
                    && !identity::unconfirmed(&provider, Some(&who.key), &login)
                {
                    entry.identity = Some(who.key.clone());
                }
                entry.learn(who);
            }
            // The sign-in is as old as where it was first seen says.
            entry.signed_in_at = earliest(entry.signed_in_at, signed_in_at.map(|at| at.min(now)));
        }
        Ok(added + updated > 0)
    })?;
    Ok(PiImport {
        state,
        added,
        updated,
        skipped,
    })
}

/// What the poll keeps of pi's logins between rounds.
#[derive(Default)]
pub(crate) struct Watch {
    /// What `auth.json` and the vault looked like when the logins were last
    /// read whole.
    stamp: Option<String>,
    /// The state whoever watches was last told, as it was told.
    told: Option<String>,
    /// The failure the journal was last told of.
    failure: Option<String>,
}
fn poll_stamp(paths: &Paths, login: &str) -> String {
    let vault = storage::user_file_stamp(&paths.vault_file(), u64::MAX);
    format!("{}|{login}|{vault:?}", paths.auth.display())
}
/// One round of the poll: reads pi's logins if anything about them changed
/// since `stamp`, and answers the state that gave; `None` where nothing was
/// read. A round that finds a switch at work gives up.
fn poll_state(
    paths: &Paths,
    file: &dyn AuthFile,
    profiles: &dyn Profiles,
    stamp: &mut Option<String>,
) -> Result<Option<PiAuthState>> {
    let Some(_held) = AUTH_LOCK.try_lock_for(crate::claude_auth::POLL_LOCK_WAIT) else {
        return Ok(None);
    };
    let login = file.stamp()?;
    if stamp.as_ref() == Some(&poll_stamp(paths, &login)) {
        return Ok(None);
    }
    *stamp = None;
    let raw = file.read()?;
    let seen = state_with(paths, raw.as_deref(), profiles)?;
    // A stamp is kept only for a file read whole that did not change while
    // it was read.
    if seen.clean && file.stamp()? == login {
        *stamp = Some(poll_stamp(paths, &login));
    }
    Ok(Some(seen.state))
}
fn paths(r: &Runtime) -> Result<Paths> {
    Ok(Paths::new(&r.home(crate::gateway::ClientId::Pi)?, &r.data))
}
/// One round of the runtime's poll. A login nobody had saved joins the
/// accounts whether or not anyone is watching; whoever watches is told the
/// state when it differs from the one told last, and of a login that newly
/// joined in a notice beside it. A failure goes to the journal once.
pub(crate) async fn poll(r: &Arc<Runtime>, watch: &mut Watch) {
    let mut stamp = watch.stamp.take();
    let polled = match paths(r) {
        Ok(paths) => tokio::task::spawn_blocking(move || {
            let file = live::File::new(&paths);
            let profiles = identity::Official::default();
            let polled = poll_state(&paths, &file, &profiles, &mut stamp);
            (stamp, polled)
        })
        .await
        .map_err(|_| err(code::PROCESS, "读取 pi 账号任务异常中断"))
        .and_then(|(stamp, polled)| {
            watch.stamp = stamp;
            polled
        }),
        Err(error) => Err(error),
    };
    match polled {
        Ok(None) => {}
        Ok(Some(state)) => {
            watch.failure = None;
            let told = serde_json::to_string(&state).ok();
            if watch.told != told {
                watch.told = told;
                r.emit(Event::PiAuth(&state));
            }
            if state.added {
                r.notice(ADDED_NOTICE);
            }
        }
        Err(error) => {
            let failure = format!("{}:{}", error.code, error.message);
            if watch.failure.as_ref() != Some(&failure) {
                watch.failure = Some(failure);
                let mut record = crate::events::Record::new(
                    Some(crate::gateway::ClientId::Pi),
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
    }
}

/// Tells whoever watches the accounts, and of a login that newly joined
/// them.
fn tell(r: &Runtime, state: &PiAuthState) {
    r.emit(Event::PiAuth(state));
    if state.added {
        r.notice(ADDED_NOTICE);
    }
}
/// Runs `work` on pi's logins where it may wait: an Anthropic login may be
/// asked of Anthropic.
async fn blocking<T: Send + 'static>(
    r: &Runtime,
    work: impl FnOnce(&Paths, &dyn AuthFile, &dyn Profiles) -> Result<T> + Send + 'static,
) -> Result<T> {
    let paths = paths(r)?;
    tokio::task::spawn_blocking(move || {
        work(
            &paths,
            &live::File::new(&paths),
            &identity::Official::default(),
        )
    })
    .await
    .map_err(|_| err(code::PROCESS, "pi 账号操作异常中断"))?
}
/// Runs `work` where the caller already may wait.
fn here<T>(
    r: &Runtime,
    work: impl FnOnce(&Paths, &dyn AuthFile, &dyn Profiles) -> Result<T>,
) -> Result<T> {
    let paths = paths(r)?;
    work(
        &paths,
        &live::File::new(&paths),
        &identity::Official::default(),
    )
}
pub async fn get_pi_auth_state(r: &Runtime) -> Result<PiAuthState> {
    let state = blocking(r, |paths, file, profiles| {
        with_lock(|| state_at(paths, file, profiles))
    })
    .await?;
    tell(r, &state);
    Ok(state)
}
pub async fn switch_pi_account(
    r: &Arc<Runtime>,
    id: String,
    expected_revision: String,
) -> Result<PiAuthState> {
    let state = blocking(r, move |paths, file, profiles| {
        switch_account_at(paths, file, profiles, &id, &expected_revision)
    })
    .await?;
    tell(r, &state);
    Ok(state)
}
pub fn rename_pi_account(
    r: &Runtime,
    id: String,
    name: String,
    expected_revision: String,
) -> Result<PiAuthState> {
    here(r, |paths, file, profiles| {
        rename_account_at(paths, file, profiles, (&id, &name), &expected_revision)
    })
}
pub fn delete_pi_account(
    r: &Runtime,
    id: String,
    expected_revision: String,
) -> Result<PiAuthState> {
    here(r, |paths, file, profiles| {
        delete_account_at(paths, file, profiles, &id, &expected_revision)
    })
}
/// Parts the login an account took without proof from the account it was
/// taken for.
pub fn split_pi_account(r: &Runtime, id: String, expected_revision: String) -> Result<PiAuthState> {
    here(r, |paths, file, profiles| {
        split_account_at(paths, file, profiles, &id, &expected_revision)
    })
}
/// The chosen accounts as a document with their logins, for the desktop app
/// to write into the file of an export.
pub fn export_pi_account_document(
    r: &Runtime,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Value> {
    here(r, |paths, file, profiles| {
        export_accounts_document(paths, file, profiles, &expected_revision, &ids)
    })
}
/// Takes in the accounts of a document the desktop app read from a file,
/// and tells whoever watches what is saved now.
pub fn import_pi_account_document(
    r: &Runtime,
    document: Value,
    expected_revision: String,
) -> Result<PiImport> {
    let imported = here(r, |paths, file, profiles| {
        import_accounts_document(paths, file, profiles, &expected_revision, document)
    })?;
    r.emit(Event::PiAuth(&imported.state));
    Ok(imported)
}
/// Writes the document of an export as the file the user chose and answers
/// how many accounts it holds. Only the desktop app writes one.
#[cfg(any(feature = "desktop", test))]
fn write_accounts_file(document: Value, target: &Path) -> Result<usize> {
    // Written in Vela's own shape and order, whatever else was answered.
    let file: ExchangeFile = serde_json::from_value(document).map_err(|_| unwritable())?;
    let bytes = serde_json::to_vec_pretty(&file).map_err(|_| unwritable())?;
    storage::atomic_write(target, &bytes, None)?;
    Ok(file.accounts.len())
}
/// The document of the file the user picked for an import. Only the desktop
/// app reads one.
#[cfg(any(feature = "desktop", test))]
fn read_accounts_file(source: &Path) -> Result<Value> {
    let bytes = storage::read_optional(source)?.ok_or_else(not_exported)?;
    serde_json::from_slice(&bytes).map_err(|_| not_exported())
}
/// Writes the chosen accounts of `instance` to the file the user chooses
/// here, and answers how many it holds or `None` where the user chose none.
/// The document with their logins comes from that instance's Rust to this
/// app's and reaches no window. It is asked for once; after a failure the
/// user exports again.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn export_pi_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Option<usize>> {
    use tauri_plugin_dialog::DialogExt;
    let failed = || err(code::EXPORT, "账号导出失败");
    let path = tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = app
            .dialog()
            .file()
            .set_file_name("vela-pi-accounts.json")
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
    let args = json!({ "ids": ids, "expectedRevision": expected_revision });
    let name = "export_pi_account_document";
    let document = crate::instances::on(&instances, &r, &instance, name, args).await?;
    tauri::async_runtime::spawn_blocking(move || write_accounts_file(document, &path).map(Some))
        .await
        .map_err(|_| failed())?
}
/// Has `instance` take in the accounts of the file the user picks here, and
/// answers its `PiImport` or `None` where the user picked none. The document
/// goes from this app's Rust to that instance's, once: after a failure the
/// user looks at the accounts before importing again.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn import_pi_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    expected_revision: String,
) -> Result<Option<Value>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = app
            .dialog()
            .file()
            .set_title("选择 Vela 导出的 pi 账号文件")
            .add_filter("JSON", &["json"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file
            .into_path()
            .map_err(|_| err(code::PATH, "请选择本地 JSON 文件"))?;
        read_accounts_file(&path).map(Some)
    })
    .await
    .map_err(|_| err(code::IMPORT, "账号导入失败"))??;
    let Some(document) = picked else {
        return Ok(None);
    };
    let args = json!({ "document": document, "expectedRevision": expected_revision });
    let name = "import_pi_account_document";
    crate::instances::on(&instances, &r, &instance, name, args)
        .await
        .map(Some)
}
#[cfg(test)]
mod tests;
