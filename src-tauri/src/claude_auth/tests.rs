use super::*;
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    time::SystemTime,
};

/// What the runtime told its host, by event name.
#[derive(Default)]
struct Told(Mutex<Vec<(&'static str, Value)>>);
impl crate::runtime::Sink for Told {
    fn emit(&self, event: Event<'_>) {
        let payload = serde_json::to_value(&event).unwrap();
        self.0.lock().push((event.name(), payload));
    }
    fn attentive(&self) -> bool {
        false
    }
}

/// A runtime whose Claude Code keeps everything under a temporary home. The
/// preferences name the directory: left to its default it is the real one of
/// whoever runs the tests. Under test the login of a runtime is always the
/// file in that directory, never the keychain.
fn runtime() -> (tempfile::TempDir, Arc<Told>, Arc<Runtime>) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    fs::create_dir_all(root.join(".vela")).unwrap();
    fs::write(
        root.join(".vela/accounts.json"),
        json!({
            "schema": 1,
            "profiles": [],
            "preferences": {
                "codexHome": client(".codex"),
                "claudeHome": client(".claude"),
                "grokHome": client(".grok"),
                "dshHome": client(".dsh"),
                "piHome": client(".pi"),
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    let told = Arc::new(Told::default());
    let runtime = Runtime::at(told.clone(), root.to_path_buf(), root.join(".codex")).unwrap();
    (home, told, runtime)
}

/// A credential document of the fixture account `name` as Claude Code keeps
/// it, its tokens those of the `turn`th renewal: a later turn ends later.
/// Beside the login it holds what belongs to the machine.
fn login(name: &str, turn: u32) -> Value {
    json!({
        "claudeAiOauth": {
            "accessToken": format!("fixture-access-{name}-{turn}"),
            "refreshToken": format!("fixture-refresh-{name}-{turn}"),
            "expiresAt": 1_900_000_000_000_i64 + i64::from(turn) * 1000,
            "refreshTokenExpiresAt": 4_102_444_800_000_i64,
            "scopes": ["user:inference", "user:profile"],
            "subscriptionType": "max",
            "rateLimitTier": "default_claude_max_20x",
            "accountUuid": format!("fixture-account-{name}"),
            "organizationUuid": format!("fixture-org-{name}"),
        },
        "trustedDeviceToken": format!("fixture-device-{name}"),
        "mcpOAuth": {"fixture-server": {"accessToken": "fixture-mcp-token"}},
        "pluginSecrets": {"fixture-plugin": "fixture-plugin-secret"},
    })
}
/// The fixture login with nothing of the machine beside it.
fn account_document(name: &str, turn: u32) -> Value {
    serde_json::from_str(&account_payload(&login(name, turn))).unwrap()
}
/// The same login as an earlier Claude Code wrote it: it names no account.
fn unnamed_login(name: &str, turn: u32) -> Value {
    let mut login = login(name, turn);
    let oauth = login["claudeAiOauth"].as_object_mut().unwrap();
    oauth.remove("accountUuid");
    oauth.remove("organizationUuid");
    login
}
/// What Claude Code records in its global file for the fixture account.
fn profile(name: &str) -> Value {
    json!({
        "accountUuid": format!("fixture-account-{name}"),
        "emailAddress": format!("{name}@example.invalid"),
        "organizationUuid": format!("fixture-org-{name}"),
        "organizationName": format!("{name}@example.invalid's Organization"),
        "displayName": format!("Fixture {name}"),
        "subscriptionCreatedAt": "2026-12-05T02:17:00Z",
    })
}
/// The fixture account's address as a window is told it.
fn shown(name: &str) -> String {
    format!("{name}@example.invalid")
}
fn key(name: &str) -> String {
    live::account_key(
        &format!("fixture-account-{name}"),
        Some(&format!("fixture-org-{name}")),
    )
}
/// Claude Code's global file as it writes one, holding the text `account` as
/// the account that is signed in; `caches` adds what it keeps about that
/// account. All the rest is what a switch has to leave byte for byte: the
/// order of the keys, the spacing, numbers no float holds and the projects.
fn global_text(account: Option<&str>, caches: bool) -> String {
    let mut members = vec![
        r#"  "numStartups": 12"#.to_owned(),
        r#"  "installMethod":   "native""#.to_owned(),
        r#"  "tipsHistory": {"zeta": 1, "alpha": 2.50, "big": 12345678901234567890123}"#.to_owned(),
    ];
    if caches {
        members.push(r#"  "cachedUsageUtilization": {"five_hour": 3}"#.to_owned());
    }
    if let Some(account) = account {
        members.push(format!(r#"  "oauthAccount": {account}"#));
    }
    if caches {
        members.push(r#"  "modelAccessCache": {"fixture-model": true}"#.to_owned());
        members.push(r#"  "clientDataCache": [1, 2,  3]"#.to_owned());
    }
    members.push(
        r#"  "projects": {
    "/fixture/project": {
      "history": [{"display": "café \"quoted\" \\ é"}],
      "b": 2,
      "a": 1
    }
  }"#
        .to_owned(),
    );
    members.push(
        r#"  "knownAccounts": {"fixture-account-k": {"emailAddress": "k@example.invalid"}}"#
            .to_owned(),
    );
    if caches {
        members.push(r#"  "startupPrefetchedAt": 1765432100000"#.to_owned());
    }
    format!("{{\n{}\n}}\n", members.join(",\n"))
}
/// A document as an export writes it.
fn exchange(accounts: &[(&str, &Value, Option<Value>)]) -> Value {
    let accounts: Vec<Value> = accounts
        .iter()
        .map(|(name, login, profile)| {
            json!({"name": name, "payload": account_payload(login), "profile": profile})
        })
        .collect();
    json!({"schema": "vela-claude-accounts", "version": 1, "accounts": accounts})
}

/// What a write of the fixture store does instead of writing.
enum Fault {
    /// It fails and leaves the login as it was.
    Refused,
    /// It leaves something that reads as no credential document and fails,
    /// as a store does that was cut short.
    Garbled,
    /// It writes the login and fails, as a store does that cannot look at
    /// what it wrote.
    Unverified,
    /// Someone else's login is there when it fails.
    Replaced(Value),
    /// Someone else writes this first: the write finds another login than
    /// the one it expects.
    Raced(Value),
}
const GARBLED: &str = r#"{"claudeAiOauth":{"accessToken":"fixture-garb"#;
type Slow = Box<dyn FnOnce() + Send>;
type Reread = Box<dyn FnOnce(&MemoryStore) + Send>;
/// A login store kept in memory, with the faults and the outside writers a
/// test asks for.
#[derive(Default)]
struct MemoryStore {
    document: Mutex<Option<String>>,
    faults: Mutex<VecDeque<Fault>>,
    /// What an outside writer puts in place right before the read of that
    /// number.
    outside: Mutex<Vec<(usize, String)>>,
    /// How many of the coming reads fail.
    unread: AtomicUsize,
    reads: AtomicUsize,
    writes: AtomicUsize,
    pace: Option<Duration>,
    /// What happens while the next write looks at the login again, before
    /// it asks whether its locks are still held.
    reread: Mutex<Option<Reread>>,
    /// What the next write does first once it goes ahead, as long as it
    /// takes.
    slow: Mutex<Option<Slow>>,
    /// The same of the read of that number.
    slow_reads: Mutex<Vec<(usize, Slow)>>,
}
impl MemoryStore {
    /// Has `then` happen while the next write looks at the login again.
    fn while_looking_again(&self, then: impl FnOnce(&MemoryStore) + Send + 'static) {
        *self.reread.lock() = Some(Box::new(then));
    }
    /// Has the next write do `first` before anything else.
    fn during_write(&self, first: impl FnOnce() + Send + 'static) {
        *self.slow.lock() = Some(Box::new(first));
    }
    /// Has the `nth` read from now do `first` before anything else.
    fn during_read(&self, nth: usize, first: impl FnOnce() + Send + 'static) {
        let at = self.reads.load(SeqCst) + nth;
        self.slow_reads.lock().push((at, Box::new(first)));
    }
    fn set(&self, document: Option<&Value>) {
        *self.document.lock() = document.map(Value::to_string);
    }
    fn text(&self) -> Option<String> {
        self.document.lock().clone()
    }
    fn value(&self) -> Value {
        serde_json::from_str(&self.text().unwrap()).unwrap()
    }
    fn fail(&self, fault: Fault) {
        self.faults.lock().push_back(fault);
    }
    /// Has someone else put `document` in place right before the `nth` read
    /// from now.
    fn change_before_read(&self, nth: usize, document: &Value) {
        let at = self.reads.load(SeqCst) + nth;
        self.outside.lock().push((at, document.to_string()));
    }
    fn reads(&self) -> usize {
        self.reads.load(SeqCst)
    }
    fn writes(&self) -> usize {
        self.writes.load(SeqCst)
    }
}
impl LoginStore for MemoryStore {
    fn read(&self, _interactive: bool) -> Result<Option<String>> {
        let nth = self.reads.fetch_add(1, SeqCst) + 1;
        let slow = {
            let mut slow = self.slow_reads.lock();
            let at = slow.iter().position(|(read, _)| *read == nth);
            at.map(|at| slow.remove(at).1)
        };
        if let Some(first) = slow {
            first();
        }
        if self.unread.load(SeqCst) > 0 {
            self.unread.fetch_sub(1, SeqCst);
            return Err(err(code::AUTH, "fixture read refused"));
        }
        let mut outside = self.outside.lock();
        if let Some(at) = outside.iter().position(|(read, _)| *read == nth) {
            *self.document.lock() = Some(outside.remove(at).1);
        }
        Ok(self.document.lock().clone())
    }
    fn write(&self, document: &str, expected: &str, held: &dyn Fn() -> bool) -> Result<()> {
        self.writes.fetch_add(1, SeqCst);
        let reread = self.reread.lock().take();
        if let Some(then) = reread {
            then(self);
        }
        if !held() {
            return Err(busy(LOCK_LOST));
        }
        let slow = self.slow.lock().take();
        if let Some(first) = slow {
            first();
        }
        match self.faults.lock().pop_front() {
            Some(Fault::Refused) => return Err(err(code::IO, "fixture write refused")),
            Some(Fault::Garbled) => {
                *self.document.lock() = Some(GARBLED.to_owned());
                return Err(err(code::AUTH, "fixture write garbled"));
            }
            Some(Fault::Unverified) => {
                *self.document.lock() = Some(document.to_owned());
                return Err(err(code::AUTH, "fixture write unverified"));
            }
            Some(Fault::Replaced(other)) => {
                *self.document.lock() = Some(other.to_string());
                return Err(err(code::AUTH, "fixture write failed"));
            }
            Some(Fault::Raced(other)) => *self.document.lock() = Some(other.to_string()),
            None => {}
        }
        let mut kept = self.document.lock();
        if storage::revision(kept.as_deref().map(str::as_bytes)) != expected {
            return Err(err(code::CONFLICT, "fixture login changed"));
        }
        *kept = Some(document.to_owned());
        Ok(())
    }
    fn stamp(&self) -> Result<String> {
        let kept = self.document.lock();
        Ok(storage::revision(kept.as_deref().map(str::as_bytes)))
    }
    fn idle_pace(&self) -> Option<Duration> {
        self.pace
    }
}

/// How long the switch of a fixture waits for a lock nobody lets go.
const QUICK: Waits = Waits {
    refresh: Duration::from_millis(40),
    storage: Duration::from_millis(40),
    config: Duration::from_millis(40),
    budget: Duration::from_secs(30),
    beat: Duration::from_millis(10),
};
/// One Claude Code under a temporary directory: its settings directory and
/// global file are real files there, its locks real directories, and its
/// login is kept in memory.
struct Fixture {
    root: tempfile::TempDir,
    paths: Paths,
    store: MemoryStore,
}
fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(".claude");
    fs::create_dir_all(&home).unwrap();
    let paths = Paths::resolve(&home, root.path(), &root.path().join(".vela"));
    Fixture {
        root,
        paths,
        store: MemoryStore::default(),
    }
}
impl Fixture {
    fn state(&self) -> ClaudeAuthState {
        with_lock(|| state_at(&self.paths, &self.store)).unwrap()
    }
    fn switch(&self, id: &str, revision: &str) -> Result<ClaudeAuthState> {
        switch_account_with(&self.paths, &self.store, id, revision, QUICK)
    }
    fn vault(&self) -> Vault {
        load_vault(&self.paths.vault_file()).unwrap()
    }
    fn vault_bytes(&self) -> Option<Vec<u8>> {
        fs::read(self.paths.vault_file()).ok()
    }
    /// The login saved for the entry `id`.
    fn saved(&self, id: &str) -> Value {
        let vault = self.vault();
        serde_json::from_str(&vault.entries[vault.index_of(id).unwrap()].payload).unwrap()
    }
    /// Writes the global file, with what Claude Code keeps about `account`.
    fn record(&self, account: Option<&Value>) {
        let text = account.map(|account| {
            serde_json::to_string_pretty(account)
                .unwrap()
                .replace('\n', "\n  ")
        });
        fs::write(&self.paths.global, global_text(text.as_deref(), true)).unwrap();
    }
    fn global(&self) -> String {
        fs::read_to_string(&self.paths.global).unwrap()
    }
    /// The fixture account signs in the way it does in a terminal: Claude
    /// Code keeps its login and records it in the global file.
    fn sign_in(&self, name: &str, turn: u32) -> ClaudeAuthState {
        self.store.set(Some(&login(name, turn)));
        self.record(Some(&profile(name)));
        self.state()
    }
    /// `a` signs in and then `b`: both are saved and `b` is the login.
    /// Answers the names of their entries.
    fn two_accounts(&self) -> (String, String) {
        self.sign_in("a", 1);
        let both = self.sign_in("b", 1);
        (id(&both, "a"), id(&both, "b"))
    }
    /// The locks of Claude Code that are held.
    fn locks_held(&self) -> Vec<PathBuf> {
        let mut locks = locks::refresh_locks(&self.paths.home).unwrap();
        locks.push(locks::storage_lock(&self.paths.home));
        locks.extend(locks::config_lock(&self.paths.global).unwrap());
        locks.retain(|lock| lock.exists());
        locks
    }
}
/// The entry of the fixture account `name`.
fn id(state: &ClaudeAuthState, name: &str) -> String {
    let email = Some(shown(name));
    let found = state.accounts.iter().find(|account| account.email == email);
    found
        .unwrap_or_else(|| panic!("{name} is saved"))
        .id
        .clone()
}
/// The fixture accounts that are marked as the one signed in.
fn current(state: &ClaudeAuthState) -> Vec<&str> {
    state
        .accounts
        .iter()
        .filter(|account| account.current)
        .map(|account| account.id.as_str())
        .collect()
}

#[test]
fn a_login_claude_code_holds_is_saved_once_and_follows_its_renewal() {
    let f = fixture();
    let nobody = f.state();
    assert!(nobody.accounts.is_empty() && !nobody.login_present && !nobody.added);
    assert_eq!(nobody.revision.len(), 64);

    let first = f.sign_in("a", 1);
    assert!(first.added && first.login_present && !first.login_unidentified);
    assert!(!first.profile_pending);
    let a = id(&first, "a");
    assert_eq!(
        first.accounts,
        [ClaudeAccountItem {
            id: a.clone(),
            // Nobody named it: it goes by its address as that is shown.
            name: shown("a"),
            email: Some(shown("a")),
            organization: Some(format!("{}'s Organization", shown("a"))),
            plan: Some("Max 20x".into()),
            current: true,
            expired: false,
            updated_at: first.accounts[0].updated_at,
        }]
    );
    let saved = f.vault();
    assert_eq!(saved.schema, 1);
    assert_eq!(saved.active_id.as_deref(), Some(a.as_str()));
    assert_eq!(saved.entries[0].account_uuid, "fixture-account-a");
    assert_eq!(
        saved.entries[0].organization_uuid.as_deref(),
        Some("fixture-org-a")
    );
    // The vault keeps the address whole and the profile as it was recorded.
    assert_eq!(saved.entries[0].email.as_deref(), Some("a@example.invalid"));
    assert_eq!(saved.entries[0].profile, Some(profile("a")));
    // Of the login only what goes with the account is kept.
    let kept = f.saved(&a);
    assert_eq!(kept["claudeAiOauth"], login("a", 1)["claudeAiOauth"]);
    assert_eq!(kept["trustedDeviceToken"], "fixture-device-a");
    assert_eq!(kept.as_object().unwrap().len(), 2, "{kept}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(f.paths.vault_file()).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    // Looked at again it is the same account and no news.
    let again = f.state();
    assert_eq!(
        again,
        ClaudeAuthState {
            added: false,
            ..first.clone()
        }
    );

    // Claude Code renews the login: the saved one follows, in place.
    f.store.set(Some(&login("a", 2)));
    let renewed = f.state();
    assert!(!renewed.added);
    assert_eq!(renewed.accounts.len(), 1);
    assert_eq!(current(&renewed), [a.as_str()]);
    assert_eq!(
        f.saved(&a)["claudeAiOauth"]["accessToken"],
        "fixture-access-a-2"
    );
    // A token is no part of the revision.
    assert_eq!(renewed.revision, first.revision);
    // A login that ends before the saved one does not take its place.
    f.store.set(Some(&login("a", 0)));
    assert_eq!(current(&f.state()), [a.as_str()]);
    assert_eq!(
        f.saved(&a)["claudeAiOauth"]["accessToken"],
        "fixture-access-a-2"
    );
    // Nothing of the above wrote to Claude Code's login.
    assert_eq!(f.store.writes(), 0);
}

#[test]
fn an_account_takes_its_address_from_wherever_the_global_file_tells_it() {
    // The global file names somebody else as signed in, but has known the
    // account before.
    let f = fixture();
    f.store.set(Some(&login("k", 1)));
    f.record(Some(&profile("a")));
    let known = f.state();
    assert_eq!(known.accounts[0].name, shown("k"));
    assert_eq!(known.accounts[0].email, Some(shown("k")));
    assert_eq!(known.accounts[0].organization, None);
    assert_eq!(f.vault().entries[0].profile, None);
    // Claude Code records the account later: the profile is taken then.
    f.record(Some(&profile("k")));
    let told = f.state();
    assert!(!told.added);
    assert_eq!(told.accounts[0].name, shown("k"));
    assert_eq!(
        told.accounts[0].organization,
        Some(format!("{}'s Organization", shown("k")))
    );
    assert_eq!(f.vault().entries[0].profile, Some(profile("k")));

    // With no global file at all it has no address until there is one.
    let f = fixture();
    f.store.set(Some(&login("a", 1)));
    let bare = f.state();
    assert!(bare.added && current(&bare).len() == 1);
    assert_eq!(bare.accounts[0].name, "Claude 账号");
    assert_eq!(bare.accounts[0].email, None);
    // The plan is told from the login itself.
    assert_eq!(bare.accounts[0].plan.as_deref(), Some("Max 20x"));
    f.record(Some(&profile("a")));
    let named = f.state();
    assert_eq!(named.accounts[0].name, shown("a"));
    assert_eq!(named.accounts[0].id, bare.accounts[0].id);
    // A name somebody gave is not replaced by an address learnt later.
    let f = fixture();
    f.store.set(Some(&login("a", 1)));
    let bare = f.state();
    let a = bare.accounts[0].id.clone();
    rename_account_at(&f.paths, &f.store, &a, "Work", &bare.revision).unwrap();
    f.record(Some(&profile("a")));
    let kept = f.state();
    assert_eq!(kept.accounts[0].name, "Work");
    assert_eq!(kept.accounts[0].email, Some(shown("a")));
}

#[test]
fn a_login_that_names_no_account_is_told_from_the_global_file_or_not_at_all() {
    let f = fixture();
    f.store.set(Some(&unnamed_login("a", 1)));
    // Nothing tells whose it is: it is neither saved nor called anybody's.
    let untold = f.state();
    assert!(untold.login_present && untold.login_unidentified && !untold.added);
    assert!(untold.accounts.is_empty());
    assert!(f.vault_bytes().is_none());
    // The global file names the account.
    f.record(Some(&profile("a")));
    let told = f.state();
    assert!(told.added && !told.login_unidentified);
    let a = id(&told, "a");
    assert_eq!(current(&told), [a.as_str()]);
    assert_eq!(f.vault().entries[0].account_uuid, "fixture-account-a");
    assert_ne!(told.revision, untold.revision);
    // Renewed, it is still told from the global file.
    f.store.set(Some(&unnamed_login("a", 2)));
    let renewed = f.state();
    assert_eq!(current(&renewed), [a.as_str()]);
    assert_eq!(renewed.accounts.len(), 1);

    // The two name different organizations: nobody can be told.
    let mut other = unnamed_login("b", 1);
    other["organizationUuid"] = json!("fixture-org-other");
    f.store.set(Some(&other));
    f.record(Some(&profile("b")));
    let odd = f.state();
    assert!(odd.login_present && odd.login_unidentified && !odd.added);
    assert_eq!(odd.accounts.len(), 1);
    assert!(current(&odd).is_empty());
    // Switching away would lose that login, so nothing is switched.
    let kept = f.store.text();
    let refused = f.switch(&a, &odd.revision).unwrap_err();
    assert_eq!(refused.code, code::AUTH);
    assert!(refused.message.contains("无法识别"), "{}", refused.message);
    assert_eq!(f.store.text(), kept);
    assert_eq!(f.store.writes(), 0);
    assert!(f.locks_held().is_empty());

    // Neither is a login that does not read as one: it is somebody's.
    *f.store.document.lock() = Some("{\"claudeAiOauth\":".into());
    let broken = f.state();
    assert!(broken.login_present && broken.login_unidentified);
    let refused = f.switch(&a, &broken.revision).unwrap_err();
    assert!(refused.message.contains("无法识别"), "{}", refused.message);
    assert_eq!(f.store.writes(), 0);
}

#[test]
fn a_switch_puts_the_saved_login_in_place_and_keeps_what_is_the_machines() {
    let f = fixture();
    f.sign_in("a", 1);
    // The second login has a key only its account has, and the machine one
    // nobody has heard of.
    let mut second = login("b", 1);
    second["designOauth"] = json!({"accessToken": "fixture-design-b"});
    second["laterMachineKey"] =
        json!({"kept": [1, 2.50, 12345678901234567890123_u128.to_string()]});
    f.store.set(Some(&second));
    f.record(Some(&profile("b")));
    let before = f.state();
    let (a, b) = (id(&before, "a"), id(&before, "b"));
    assert_eq!(current(&before), [b.as_str()]);

    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(!switched.profile_pending && !switched.added && switched.login_present);
    assert_ne!(switched.revision, before.revision);
    let kept = f.store.value();
    assert_eq!(kept["claudeAiOauth"], login("a", 1)["claudeAiOauth"]);
    assert_eq!(kept["trustedDeviceToken"], "fixture-device-a");
    // What went with the account before is gone with it.
    assert_eq!(kept.get("designOauth"), None);
    // The logins of MCP servers and every key of the machine stay.
    for machine in ["mcpOAuth", "pluginSecrets", "laterMachineKey"] {
        assert_eq!(kept[machine], second[machine], "{machine}");
    }
    assert_eq!(kept.as_object().unwrap().len(), 5, "{kept}");
    assert_eq!(f.store.writes(), 1);
    assert_eq!(f.vault().active_id.as_deref(), Some(a.as_str()));
    assert!(f.locks_held().is_empty(), "{:?}", f.locks_held());

    // And back: what was the other account's alone returns with it.
    let back = f.switch(&b, &switched.revision).unwrap();
    assert_eq!(current(&back), [b.as_str()]);
    assert_eq!(f.store.value(), second);
    // Switching to the account that is signed in changes nothing.
    let same = f.switch(&b, &back.revision).unwrap();
    assert_eq!(same, back);
    assert_eq!(f.store.writes(), 2);
    let unknown = f.switch("fixture-missing", &back.revision).unwrap_err();
    assert_eq!(unknown.code, code::ACCOUNT);
}

#[test]
fn a_switch_rewrites_the_account_of_the_global_file_and_no_other_byte() {
    let f = fixture();
    let (a, _b) = f.two_accounts();
    let before = f.state();
    let recorded = serde_json::to_string_pretty(&profile("b"))
        .unwrap()
        .replace('\n', "\n  ");
    assert_eq!(f.global(), global_text(Some(&recorded), true));

    let asked = now_ms();
    f.switch(&a, &before.revision).unwrap();
    let written: Value = serde_json::from_str(&f.global()).unwrap();
    let mut account = written["oauthAccount"].clone();
    // The account is marked as fetched just now.
    let fetched = account
        .as_object_mut()
        .unwrap()
        .remove("profileFetchedAt")
        .unwrap();
    assert!((asked..=now_ms()).contains(&fetched.as_i64().unwrap()));
    assert_eq!(account, profile("a"));
    // What Claude Code kept about the account before is gone, and every
    // other byte is where it was.
    let expected = global_text(Some(&written["oauthAccount"].to_string()), false);
    assert_eq!(f.global(), expected);
    // The profile saved for the account is the one just written.
    let saved = f.vault();
    let entry = &saved.entries[saved.index_of(&a).unwrap()];
    assert_eq!(entry.profile.as_ref(), Some(&written["oauthAccount"]));
    assert_eq!(saved.pending_profile, None);
}

#[test]
fn a_switch_makes_no_global_file_and_names_nobody_for_an_account_without_a_profile() {
    // No global file: only the login changes.
    let f = fixture();
    f.store.set(Some(&login("a", 1)));
    f.state();
    f.store.set(Some(&login("b", 1)));
    let before = f.state();
    let a = before.accounts[0].id.clone();
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(!switched.profile_pending);
    assert!(!f.paths.global.exists());
    assert_eq!(f.vault().pending_profile, None);

    // The account switched to has no profile saved: the global file names
    // nobody, so that Claude Code asks for it.
    let f = fixture();
    f.store.set(Some(&login("a", 1)));
    f.state();
    f.sign_in("b", 1);
    let before = f.state();
    let a = before.accounts[0].id.clone();
    assert_eq!(f.vault().entries[0].profile, None);
    f.switch(&a, &before.revision).unwrap();
    assert_eq!(f.global(), global_text(None, false));
}

#[test]
fn the_login_switched_away_from_is_saved_as_it_is_at_that_moment() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    // Claude Code renewed the login since anyone looked.
    f.store.set(Some(&login("b", 2)));
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["refreshToken"],
        "fixture-refresh-b-1"
    );
    // The revision asked with is from before the renewal, and still good.
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["refreshToken"],
        "fixture-refresh-b-2"
    );
    // Switched back, it is the renewed login that returns.
    f.switch(&b, &switched.revision).unwrap();
    assert_eq!(f.store.value(), login("b", 2));
}

#[test]
fn a_write_that_fails_leaves_the_login_and_whose_it_is_as_they_were() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let original = f.store.text();
    let global = f.global();

    f.store.fail(Fault::Refused);
    let refused = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(refused.message, "fixture write refused");
    assert_eq!(f.store.text(), original);
    let saved = f.vault();
    assert_eq!(saved.active_id.as_deref(), Some(b.as_str()));
    assert_eq!(saved.pending_profile, None);
    assert_eq!(f.global(), global);
    assert!(f.locks_held().is_empty());
    assert_eq!(f.state(), before);

    // The write left something behind and the old login will not go back:
    // the error says what is left.
    f.store.fail(Fault::Garbled);
    f.store.fail(Fault::Refused);
    let left = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(left.code, code::AUTH);
    assert_eq!(
        left.message,
        "fixture write garbled（回滚残留未恢复：Claude 登录凭据）"
    );
    assert_eq!(f.store.text().as_deref(), Some(GARBLED));
    let saved = f.vault();
    assert_eq!(saved.active_id.as_deref(), Some(b.as_str()));
    // Whose login is there is not known until it reads again: the account
    // stays owed to the global file until then.
    assert_eq!(saved.pending_profile.as_deref(), Some(a.as_str()));
    assert_eq!(f.global(), global);

    // Nobody was signed in and something is there now: it cannot be taken
    // away again, and the error says so too.
    let f = fixture();
    let a = id(&f.sign_in("a", 1), "a");
    f.store.set(None);
    let nobody = f.state();
    f.store.fail(Fault::Garbled);
    let left = f.switch(&a, &nobody.revision).unwrap_err();
    assert!(left.message.contains("回滚残留未恢复"), "{}", left.message);
    assert_eq!(f.store.writes(), 1);
}

#[test]
fn a_write_that_does_not_read_back_is_a_failure_and_the_old_login_is_put_back() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let original = f.store.text();
    f.store.fail(Fault::Garbled);
    let failed = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(failed.message, "fixture write garbled");
    // One write that went wrong and one that put the login back.
    assert_eq!(f.store.writes(), 2);
    assert_eq!(f.store.text(), original);
    assert_eq!(f.vault().active_id.as_deref(), Some(b.as_str()));
    assert_eq!(f.vault().pending_profile, None);
    assert!(f.locks_held().is_empty());
    assert_eq!(f.state(), before);
    // The same where the login was written and only the look at it failed.
    f.store.fail(Fault::Unverified);
    let failed = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(failed.message, "fixture write unverified");
    assert_eq!(f.store.writes(), 4);
    assert_eq!(f.store.text(), original);
    assert_eq!(f.vault().pending_profile, None);
    assert_eq!(f.state(), before);
    // Nothing stands in the way of trying again.
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
}

#[test]
fn a_write_that_fails_puts_nothing_back_over_a_login_that_is_not_its_own() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    // Claude Code renewed its login while the write went wrong: what is
    // there is neither the login that was read nor the one being written.
    f.store.fail(Fault::Replaced(login("b", 2)));
    let failed = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(
        failed.message,
        "fixture write failed（回滚残留未恢复：Claude 登录凭据）"
    );
    assert_eq!(f.store.writes(), 1);
    assert_eq!(f.store.value(), login("b", 2));
    assert!(f.locks_held().is_empty());
    // It is saved like any other, and the global file is owed nothing.
    let after = f.state();
    assert_eq!(current(&after), [b.as_str()]);
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-2"
    );
    assert_eq!(f.vault().pending_profile, None);
}

#[test]
fn a_write_that_fails_puts_nothing_back_under_a_lock_someone_else_took() {
    let f = fixture();
    let (a, _) = f.two_accounts();
    let before = f.state();
    let storage = locks::storage_lock(&f.paths.home);
    // The write takes so long that another process takes the lock for
    // abandoned and makes its own, and then it fails. The locks are marked
    // only once the write is over, so that nothing here depends on when.
    f.store.during_write({
        let storage = storage.clone();
        move || {
            fs::remove_dir(&storage).unwrap();
            fs::create_dir(&storage).unwrap();
            locks::touch(&storage, SystemTime::now() - Duration::from_secs(1)).unwrap();
        }
    });
    f.store.fail(Fault::Unverified);
    let unmarked = Waits {
        beat: Duration::from_secs(60),
        ..QUICK
    };
    let failed =
        switch_account_with(&f.paths, &f.store, &a, &before.revision, unmarked).unwrap_err();
    assert_eq!(
        failed.message,
        "fixture write unverified（回滚残留未恢复：Claude 登录凭据）"
    );
    // The one write, and none that puts anything back.
    assert_eq!(f.store.writes(), 1);
    // The other holder's lock is its own to let go.
    assert_eq!(f.locks_held(), std::slice::from_ref(&storage));
    fs::remove_dir(&storage).unwrap();
    // The login is the other account's after all, and the next look at it
    // tells the global file.
    let after = f.state();
    assert_eq!(current(&after), [a.as_str()]);
    assert!(!after.profile_pending);
    assert_eq!(f.vault().pending_profile, None);
}

#[test]
fn nothing_is_written_under_a_lock_taken_while_the_store_looks_at_the_login_again() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let storage = locks::storage_lock(&f.paths.home);
    // The keychain is slow to answer the look the store takes before it
    // writes: Claude Code takes the lock for abandoned, makes its own and
    // renews its login under it. The locks are marked by nothing else here.
    f.store.while_looking_again({
        let storage = storage.clone();
        move |store| {
            fs::remove_dir(&storage).unwrap();
            fs::create_dir(&storage).unwrap();
            locks::touch(&storage, SystemTime::now() - Duration::from_secs(1)).unwrap();
            store.set(Some(&login("b", 2)));
        }
    });
    let unmarked = Waits {
        beat: Duration::from_secs(60),
        ..QUICK
    };
    let lost = switch_account_with(&f.paths, &f.store, &a, &before.revision, unmarked).unwrap_err();
    assert_eq!(
        (lost.code.as_str(), lost.message.as_str()),
        (code::BUSY, LOCK_LOST)
    );
    // Nothing was written, so there is nothing to take back and nothing owed.
    assert_eq!(f.store.writes(), 1);
    assert_eq!(f.store.value(), login("b", 2));
    assert_eq!(f.vault().pending_profile, None);
    assert_eq!(f.locks_held(), std::slice::from_ref(&storage));
    fs::remove_dir(&storage).unwrap();
    // The renewed login is b's, saved like any other.
    assert_eq!(current(&f.state()), [b.as_str()]);
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-2"
    );
}

#[test]
fn the_locks_are_marked_while_the_login_store_takes_its_time() {
    let f = fixture();
    let (a, _) = f.two_accounts();
    let before = f.state();
    let refresh = locks::refresh_locks(&f.paths.home).unwrap();
    let all: Vec<_> = refresh
        .iter()
        .cloned()
        .chain([locks::storage_lock(&f.paths.home)])
        .collect();
    // The login is read before the lock around its writing is taken and
    // once more under it, and then written.
    let marked: [_; 3] = std::array::from_fn(|_| Arc::new(AtomicBool::new(false)));
    let watch = |held: Vec<PathBuf>, marked: &Arc<AtomicBool>| {
        let marked = marked.clone();
        move || {
            let mark = |lock: &PathBuf| fs::metadata(lock).unwrap().modified().unwrap();
            let first: Vec<_> = held.iter().map(mark).collect();
            // A beat or two; given up on after ten seconds.
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until && !marked.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
                let moved = |(lock, first): (&PathBuf, &SystemTime)| mark(lock) != *first;
                marked.store(held.iter().zip(&first).all(moved), SeqCst);
            }
        }
    };
    f.store.during_read(1, watch(refresh, &marked[0]));
    f.store.during_read(2, watch(all.clone(), &marked[1]));
    f.store.during_write(watch(all, &marked[2]));
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(marked.map(|marked| marked.load(SeqCst)), [true; 3]);
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(f.locks_held().is_empty());
}

#[test]
fn a_login_that_changes_before_it_is_replaced_ends_the_switch_and_is_saved() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let global = f.global();
    // Claude Code renews the login after the switch read it and before the
    // switch looks again, at the point of writing.
    f.store.change_before_read(2, &login("b", 2));
    let ended = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(ended.code, code::CONFLICT);
    assert_eq!(
        ended.message,
        "Claude Code 刚刚更新了登录，已取消切换，请重试"
    );
    // The renewed login is where Claude Code put it, and saved.
    assert_eq!(f.store.value(), login("b", 2));
    assert_eq!(f.store.writes(), 0);
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-2"
    );
    let saved = f.vault();
    assert_eq!(saved.active_id.as_deref(), Some(b.as_str()));
    assert_eq!(saved.pending_profile, None);
    assert_eq!(f.global(), global);
    assert!(f.locks_held().is_empty());

    // The same where it changes between that look and the write.
    f.store.fail(Fault::Raced(login("b", 3)));
    let ended = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(ended.code, code::CONFLICT);
    assert_eq!(f.store.value(), login("b", 3));
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-3"
    );
    assert_eq!(f.vault().pending_profile, None);
    // A token is no part of the revision: the switch can be asked again as
    // it was.
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
}

#[test]
fn a_revision_that_is_no_longer_the_state_is_refused_before_anything_is_done() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let (original, saved) = (f.store.text(), f.vault_bytes());
    let stale = |refused: AppError| {
        assert_eq!(refused.code, code::CONFLICT);
        assert_eq!(refused.message, "Claude 登录状态已变化，请刷新后重试");
    };
    stale(f.switch(&a, "fixture-stale").unwrap_err());
    stale(rename_account_at(&f.paths, &f.store, &a, "Renamed", "fixture-stale").unwrap_err());
    stale(delete_account_at(&f.paths, &f.store, &a, "fixture-stale").unwrap_err());
    let ids = [a.clone()];
    stale(export_accounts_document(&f.paths, &f.store, "fixture-stale", &ids).unwrap_err());
    let document = exchange(&[("Third", &login("c", 1), None)]);
    stale(import_accounts_document(&f.paths, &f.store, "fixture-stale", document).unwrap_err());
    assert_eq!(f.store.text(), original);
    assert_eq!(f.vault_bytes(), saved);
    assert_eq!(f.store.writes(), 0);
    assert!(f.locks_held().is_empty());

    // The state changes with who is signed in and with the saved accounts.
    let renamed = rename_account_at(&f.paths, &f.store, &a, "Renamed", &before.revision).unwrap();
    assert_ne!(renamed.revision, before.revision);
    stale(f.switch(&a, &before.revision).unwrap_err());
    let switched = f.switch(&a, &renamed.revision).unwrap();
    assert_ne!(switched.revision, renamed.revision);
    stale(f.switch(&b, &renamed.revision).unwrap_err());
    // Not with a renewed token.
    f.store.set(Some(&login("a", 2)));
    assert_eq!(f.state().revision, switched.revision);
}

#[test]
fn a_lock_claude_code_holds_stops_the_switch_and_an_abandoned_one_is_taken_over() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let (original, saved) = (f.store.text(), f.vault_bytes());
    let refresh = locks::refresh_locks(&f.paths.home).unwrap();
    assert_eq!(refresh.len(), 2);

    // Claude Code is renewing its login, under either of its locks.
    for lock in &refresh {
        fs::create_dir(lock).unwrap();
        let busy = f.switch(&a, &before.revision).unwrap_err();
        assert_eq!(busy.code, code::BUSY);
        assert_eq!(busy.message, "Claude Code 正在刷新登录，请稍后重试");
        // Nothing was read, written or saved, and its lock is still its own.
        assert_eq!(f.locks_held(), std::slice::from_ref(lock));
        assert_eq!(f.store.text(), original);
        assert_eq!(f.vault_bytes(), saved);
        fs::remove_dir(lock).unwrap();
    }
    assert_eq!(f.store.reads(), 3, "only the three looks of the fixture");

    // It is writing its login.
    let storage = locks::storage_lock(&f.paths.home);
    fs::create_dir(&storage).unwrap();
    let busy = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(busy.code, code::BUSY);
    assert_eq!(busy.message, "Claude Code 正在写入登录凭据，请稍后重试");
    assert_eq!(f.locks_held(), std::slice::from_ref(&storage));
    assert_eq!(f.store.text(), original);
    assert_eq!(f.store.writes(), 0);
    let kept = f.vault();
    assert_eq!(kept.active_id.as_deref(), Some(b.as_str()));
    assert_eq!(kept.pending_profile, None);

    // Locks nobody marked for longer than Claude Code allows are left over
    // from something that is gone.
    let config = locks::config_lock(&f.paths.global).unwrap().unwrap();
    let abandoned = [
        (&refresh[0], REFRESH_STALE),
        (&refresh[1], REFRESH_STALE),
        (&storage, STORAGE_STALE),
        (&config, Duration::from_secs(10)),
    ];
    for (lock, stale) in abandoned {
        if !lock.exists() {
            fs::create_dir(lock).unwrap();
        }
        let marked = SystemTime::now() - stale - Duration::from_secs(5);
        locks::touch(lock, marked).unwrap();
    }
    let switched = f.switch(&a, &before.revision).unwrap();
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(!switched.profile_pending);
    assert!(f.locks_held().is_empty(), "{:?}", f.locks_held());
}

#[test]
fn a_switch_that_took_too_long_to_reach_the_login_gives_up_before_writing() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let original = f.store.text();
    let spent = Waits {
        budget: Duration::ZERO,
        ..QUICK
    };
    let late = switch_account_with(&f.paths, &f.store, &a, &before.revision, spent).unwrap_err();
    assert_eq!(late.code, code::BUSY);
    assert_eq!(f.store.text(), original);
    assert_eq!(f.store.writes(), 0);
    assert_eq!(f.vault().active_id.as_deref(), Some(b.as_str()));
    assert_eq!(f.vault().pending_profile, None);
    assert!(f.locks_held().is_empty());
}

#[test]
fn a_global_file_that_cannot_be_written_is_owed_its_account_until_it_can() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let global = f.global();
    // Claude Code is writing its global file.
    let config = locks::config_lock(&f.paths.global).unwrap().unwrap();
    fs::create_dir(&config).unwrap();
    let switched = f.switch(&a, &before.revision).unwrap();
    // The switch went through all the same.
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(switched.profile_pending);
    assert_eq!(
        f.store.value()["claudeAiOauth"],
        login("a", 1)["claudeAiOauth"]
    );
    assert_eq!(f.global(), global);
    assert_eq!(f.vault().pending_profile.as_deref(), Some(a.as_str()));
    assert_eq!(
        serde_json::to_value(&switched).unwrap()["profilePending"],
        true
    );
    // Still owed while the lock is held.
    assert!(f.state().profile_pending);
    assert_eq!(f.global(), global);
    // The next look after it is let go pays it.
    fs::remove_dir(&config).unwrap();
    let paid = f.state();
    assert!(!paid.profile_pending);
    assert_eq!(paid.revision, switched.revision);
    assert_eq!(f.vault().pending_profile, None);
    let written: Value = serde_json::from_str(&f.global()).unwrap();
    assert_eq!(written["oauthAccount"]["accountUuid"], "fixture-account-a");
    assert_eq!(
        f.global(),
        global_text(Some(&written["oauthAccount"].to_string()), false)
    );

    // A global file that does not read is owed its account as well, and is
    // left as it is.
    fs::write(&f.paths.global, "{\"oauthAccount\": ").unwrap();
    let owed = f.switch(&b, &paid.revision).unwrap();
    assert_eq!(current(&owed), [b.as_str()]);
    assert!(owed.profile_pending);
    assert_eq!(f.global(), "{\"oauthAccount\": ");
    // Somebody signs in before it is paid: nothing is owed any more, and
    // the file Claude Code wrote for that login is not touched.
    let signed_in = f.sign_in("a", 3);
    assert_eq!(current(&signed_in), [a.as_str()]);
    assert!(!signed_in.profile_pending);
    assert_eq!(f.vault().pending_profile, None);
    let recorded = serde_json::to_string_pretty(&profile("a"))
        .unwrap()
        .replace('\n', "\n  ");
    assert_eq!(f.global(), global_text(Some(&recorded), true));
}

#[test]
fn a_login_that_names_no_account_stays_its_own_while_the_global_file_names_the_one_before() {
    let f = fixture();
    // Both logins are of the earlier kind, told only from the global file.
    f.store.set(Some(&unnamed_login("a", 1)));
    f.record(Some(&profile("a")));
    f.state();
    f.store.set(Some(&unnamed_login("b", 1)));
    f.record(Some(&profile("b")));
    let before = f.state();
    let (a, b) = (id(&before, "a"), id(&before, "b"));
    // The switch cannot write the global file, which goes on naming `b`.
    let config = locks::config_lock(&f.paths.global).unwrap().unwrap();
    fs::create_dir(&config).unwrap();
    let switched = f.switch(&a, &before.revision).unwrap();
    // The login just written is known for the saved one it is.
    assert_eq!(current(&switched), [a.as_str()]);
    assert!(switched.profile_pending);
    // What is asked about it is told of `b` meanwhile, whose it is not.
    let asked = |name: &str| current_id(&f.paths.data_dir, &key(name));
    assert_eq!(asked("b"), None);
    // Claude Code renews it. Told from the global file it would be `b`'s,
    // and saved over that account's login: it is nobody's until the file
    // names its account.
    f.store.set(Some(&unnamed_login("a", 2)));
    let renewed = f.state();
    assert!(renewed.login_unidentified && current(&renewed).is_empty());
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-1"
    );
    assert_eq!(f.vault().pending_profile.as_deref(), Some(a.as_str()));
    assert_eq!((asked("a"), asked("b")), (None, None));
    // Claude Code writes the file itself, as it does when it starts: the
    // login is told from it again, and nothing is owed.
    fs::remove_dir(&config).unwrap();
    f.record(Some(&profile("a")));
    let settled = f.state();
    assert_eq!(current(&settled), [a.as_str()]);
    assert!(!settled.login_unidentified && !settled.profile_pending);
    assert_eq!(f.vault().pending_profile, None);
    assert_eq!(asked("a").as_ref(), Some(&a));
    assert_eq!(
        f.saved(&a)["claudeAiOauth"]["accessToken"],
        "fixture-access-a-2"
    );
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-1"
    );
}

#[test]
fn nobody_is_current_once_claude_code_is_signed_out_and_any_saved_account_can_return() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    assert_eq!(f.vault().active_id.as_deref(), Some(b.as_str()));
    // `claude /logout` leaves no login, and no account in the global file.
    f.store.set(None);
    f.record(None);
    let out = f.state();
    assert!(!out.login_present && !out.login_unidentified && !out.added);
    assert_eq!(out.accounts.len(), 2);
    // A window goes by `current` alone: the account that was signed in last
    // is no more current than the other.
    assert!(current(&out).is_empty(), "{out:?}");
    let told = serde_json::to_value(&out).unwrap();
    assert_eq!(told["accounts"][0]["current"], false);
    assert_eq!(told["accounts"][1]["current"], false);
    assert_eq!(f.vault().active_id, None);
    // It can be switched back to like any other.
    let back = f.switch(&b, &out.revision).unwrap();
    assert_eq!(current(&back), [b.as_str()]);
    assert!(back.login_present && !back.profile_pending);
    assert_eq!(f.store.value(), account_document("b", 1));
    let global: Value = serde_json::from_str(&f.global()).unwrap();
    assert_eq!(global["oauthAccount"]["accountUuid"], "fixture-account-b");
    assert_eq!(global["numStartups"], 12);

    // Signed out with the logins of the machine left behind, or with the
    // tokens emptied: the same, and what is the machine's stays.
    let machine = json!({"fixture-server": {"accessToken": "fixture-mcp-token"}});
    for (left, to) in [
        (json!({"mcpOAuth": machine}), &a),
        (
            json!({"claudeAiOauth": {"accessToken": "", "refreshToken": ""}, "mcpOAuth": machine}),
            &b,
        ),
    ] {
        f.store.set(Some(&left));
        let out = f.state();
        assert!(!out.login_present && current(&out).is_empty(), "{out:?}");
        let back = f.switch(to, &out.revision).unwrap();
        assert_eq!(current(&back), [to.as_str()]);
        assert_eq!(f.store.value()["mcpOAuth"], machine);
        assert!(live::signed_in(&f.store.value()));
    }
}

#[test]
fn an_account_is_renamed_and_a_name_that_will_not_show_is_refused() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let rename =
        |name: &str, revision: &str| rename_account_at(&f.paths, &f.store, &a, name, revision);
    let renamed = rename("  Work laptop  ", &before.revision).unwrap();
    assert_eq!(renamed.accounts[0].name, "Work laptop");
    assert_eq!(renamed.accounts[1], before.accounts[1]);
    assert_eq!(current(&renamed), [b.as_str()]);
    assert_ne!(renamed.revision, before.revision);
    let saved = f.vault_bytes();
    let long = "x".repeat(101);
    for unshown in ["", "   ", "two\nlines", "tab\there", long.as_str()] {
        let refused = rename(unshown, &renamed.revision).unwrap_err();
        assert_eq!(refused.code, code::NAME, "{unshown:?}");
        assert_eq!(refused.message, "名称需为 1–100 个字符，不能包含控制字符");
    }
    assert_eq!(f.vault_bytes(), saved);
    // A hundred characters, however many bytes each takes.
    let widest = "账".repeat(100);
    let renamed = rename(&widest, &renamed.revision).unwrap();
    assert_eq!(renamed.accounts[0].name, widest);
    let unknown = rename_account_at(
        &f.paths,
        &f.store,
        "fixture-missing",
        "Name",
        &renamed.revision,
    );
    assert_eq!(unknown.unwrap_err().code, code::ACCOUNT);
    // The name stays through a renewed login and a switch.
    let switched = f.switch(&a, &renamed.revision).unwrap();
    f.store.set(Some(&account_document("a", 2)));
    assert_eq!(f.state().accounts[0].name, widest);
    assert_eq!(switched.accounts[0].name, widest);
    assert_eq!(f.store.writes(), 1);
}

#[test]
fn the_account_signed_in_is_not_deleted_and_a_deleted_login_is_not_saved_again_as_it_was() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let saved = f.vault_bytes();
    let refused = delete_account_at(&f.paths, &f.store, &b, &before.revision).unwrap_err();
    assert_eq!(refused.code, code::CONFLICT);
    assert_eq!(
        refused.message,
        "正在使用中的账号不可直接删除，请先切换到其他账号"
    );
    assert_eq!(f.vault_bytes(), saved);
    let unknown = delete_account_at(&f.paths, &f.store, "fixture-missing", &before.revision);
    assert_eq!(unknown.unwrap_err().code, code::ACCOUNT);

    let after = delete_account_at(&f.paths, &f.store, &a, &before.revision).unwrap();
    assert_eq!(after.accounts.len(), 1);
    assert_eq!(current(&after), [b.as_str()]);
    assert_ne!(after.revision, before.revision);
    // Nothing of it is kept but the digest of its login and when it was
    // signed in.
    let kept = String::from_utf8(f.vault_bytes().unwrap()).unwrap();
    assert!(!kept.contains("fixture-access-a") && !kept.contains("fixture-account-a"));
    assert_eq!(f.vault().activations[0].account, key("a"));
    assert_eq!(f.store.writes(), 0);

    // Signed out, the last account can go as well.
    f.store.set(None);
    let out = f.state();
    let none = delete_account_at(&f.paths, &f.store, &b, &out.revision).unwrap();
    assert!(none.accounts.is_empty());
    // The very login that was deleted is back in Claude Code's hands: it is
    // somebody's, and not saved again.
    f.store.set(Some(&login("b", 1)));
    let held = f.state();
    assert!(held.login_present && !held.login_unidentified && !held.added);
    assert!(held.accounts.is_empty());
    assert_eq!(f.state(), held);
    // Renewed, or signed in anew, it is a login like any other.
    f.store.set(Some(&login("b", 2)));
    let again = f.state();
    assert!(again.added);
    assert_eq!(again.accounts.len(), 1);
    assert_eq!(current(&again).len(), 1);
    assert_ne!(again.accounts[0].id, b);
}

#[test]
fn an_export_holds_the_chosen_accounts_with_their_logins_as_they_are_now() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = rename_account_at(&f.paths, &f.store, &a, "Work", &f.state().revision).unwrap();
    // Claude Code renewed the login of the account signed in since.
    f.store.set(Some(&login("b", 2)));
    let chosen = [b.clone(), a.clone()];
    let document = export_accounts_document(&f.paths, &f.store, &before.revision, &chosen).unwrap();
    // In the order they are saved, whatever order they were chosen in.
    assert_eq!(
        document,
        json!({
            "schema": "vela-claude-accounts",
            "version": 1,
            "accounts": [
                {
                    "name": "Work",
                    "payload": account_payload(&login("a", 1)),
                    "profile": profile("a"),
                },
                {
                    "name": shown("b"),
                    "payload": account_payload(&login("b", 2)),
                    "profile": profile("b"),
                },
            ],
        })
    );
    // Nothing of the machine goes with them.
    let text = document.to_string();
    assert!(!text.contains("fixture-mcp-token") && !text.contains("fixture-plugin-secret"));
    let one = export_accounts_document(&f.paths, &f.store, &before.revision, &chosen[..1]);
    assert_eq!(one.unwrap()["accounts"].as_array().unwrap().len(), 1);

    let none = export_accounts_document(&f.paths, &f.store, &before.revision, &[]).unwrap_err();
    assert_eq!(none.code, code::ACCOUNT);
    assert_eq!(none.message, "请选择要导出的 Claude 账号");
    let gone = [a, "fixture-missing".to_owned()];
    let gone = export_accounts_document(&f.paths, &f.store, &before.revision, &gone).unwrap_err();
    assert_eq!(gone.code, code::ACCOUNT);
    assert_eq!(gone.message, "所选 Claude 账号已不存在");
    assert_eq!(f.store.writes(), 0);
}

#[test]
fn an_exported_file_is_private_and_reads_back_as_the_document_it_holds() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let revision = f.state().revision;
    let document = export_accounts_document(&f.paths, &f.store, &revision, &[a, b]).unwrap();
    let target = f.root.path().join("vela-claude-accounts.json");
    assert_eq!(EXCHANGE.write(document.clone(), &target).unwrap(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // Written for a person to look at, in Vela's own order.
    let text = fs::read_to_string(&target).unwrap();
    assert!(text.starts_with("{\n  \"schema\": \"vela-claude-accounts\",\n  \"version\": 1,\n"));
    assert_eq!(EXCHANGE.read(&target).unwrap(), document);

    // Taken in where nothing is saved, the accounts are what they were here.
    let elsewhere = fixture();
    let nobody = elsewhere.state();
    let read = EXCHANGE.read(&target).unwrap();
    let imported =
        import_accounts_document(&elsewhere.paths, &elsewhere.store, &nobody.revision, read);
    let imported = imported.unwrap();
    assert_eq!(
        (imported.added, imported.updated, imported.skipped),
        (2, 0, 0)
    );
    assert!(current(&imported.state).is_empty() && !imported.state.login_present);
    assert_eq!(elsewhere.store.text(), None);
    let saved = |fixture: &Fixture| -> Vec<(String, String, Option<Value>, Option<String>)> {
        let entries = fixture.vault().entries.into_iter();
        entries
            .map(|e| (e.name, e.payload, e.profile, e.email))
            .collect()
    };
    assert_eq!(saved(&elsewhere), saved(&f));
    assert_eq!(elsewhere.vault().activations, []);

    // What is no such document is not written, and nothing else reads.
    let other = f.root.path().join("other.json");
    let unwritten = EXCHANGE.write(json!({"schema": 1}), &other).unwrap_err();
    assert_eq!(unwritten.code, code::EXPORT);
    assert!(!other.exists());
    assert_eq!(EXCHANGE.read(&other).unwrap_err().code, code::IMPORT);
    fs::write(&other, "not json").unwrap();
    let unread = EXCHANGE.read(&other).unwrap_err();
    assert_eq!(unread.code, code::IMPORT);
    assert_eq!(unread.message, "所选文件不是 Vela 导出的 Claude 账号文件");
}

#[test]
fn an_import_adds_unknown_accounts_takes_newer_logins_and_signs_nobody_in() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    let before = f.state();
    let held = f.store.text();
    let document = json!({
        "schema": "vela-claude-accounts",
        "version": 1,
        "accounts": [
            // A whole credential document: only what goes with the account
            // is taken.
            {"name": "  Third  ", "payload": login("c", 1).to_string(), "profile": profile("c")},
            // Nobody named these.
            {"name": "", "payload": account_payload(&login("d", 1)), "profile": profile("d")},
            {"name": " ", "payload": account_payload(&login("e", 1))},
            // A profile that is somebody else's is not taken.
            {"name": "Sixth", "payload": account_payload(&login("f", 1)), "profile": profile("c")},
            // Saved here with an older login, under another name.
            {"name": "Elsewhere", "payload": account_payload(&login("a", 2)), "profile": profile("a")},
            // The account signed in here.
            {"name": "Mine", "payload": account_payload(&login("b", 5)), "profile": profile("b")},
        ],
    });
    let import = |document: &Value, revision: &str| {
        import_accounts_document(&f.paths, &f.store, revision, document.clone())
    };
    let imported = import(&document, &before.revision).unwrap();
    assert_eq!(
        (imported.added, imported.updated, imported.skipped),
        (4, 1, 1)
    );
    let state = &imported.state;
    assert!(!state.added);
    let names: Vec<&str> = state.accounts.iter().map(|a| a.name.as_str()).collect();
    let (first, second, fourth) = (shown("a"), shown("b"), shown("d"));
    assert_eq!(
        names,
        [&first, &second, "Third", &fourth, "Claude 账号", "Sixth"]
    );
    let emails: Vec<Option<String>> = state.accounts.iter().map(|a| a.email.clone()).collect();
    assert_eq!(
        emails,
        [
            Some(shown("a")),
            Some(shown("b")),
            Some(shown("c")),
            Some(shown("d")),
            None,
            None
        ]
    );
    // Nobody was signed in by it.
    assert_eq!(current(state), [b.as_str()]);
    assert_eq!(f.store.text(), held);
    assert_eq!(f.store.writes(), 0);
    assert_eq!(
        f.saved(&a)["claudeAiOauth"]["accessToken"],
        "fixture-access-a-2"
    );
    assert_eq!(
        f.saved(&b)["claudeAiOauth"]["accessToken"],
        "fixture-access-b-1"
    );
    let c = id(state, "c");
    assert_eq!(
        f.saved(&c),
        serde_json::from_str::<Value>(&account_payload(&login("c", 1))).unwrap()
    );
    assert_eq!(f.vault().entries[5].profile, None);
    assert_ne!(state.revision, before.revision);

    // Taken in again, everything is as new as what is saved.
    let saved = f.vault_bytes();
    let again = import(&document, &state.revision).unwrap();
    assert_eq!((again.added, again.updated, again.skipped), (0, 0, 6));
    assert_eq!(again.state, *state);
    assert_eq!(f.vault_bytes(), saved);
    // A login that ends sooner than the saved one is no news either.
    let older = exchange(&[("Older", &login("a", 1), None)]);
    let skipped = import(&older, &state.revision).unwrap();
    assert_eq!((skipped.added, skipped.updated, skipped.skipped), (0, 0, 1));
    assert_eq!(f.vault_bytes(), saved);
    // A file of no accounts is a file all the same.
    let empty = import(&exchange(&[]), &state.revision).unwrap();
    assert_eq!((empty.added, empty.updated, empty.skipped), (0, 0, 0));

    // What came in is switched to like any other.
    let switched = f.switch(&c, &state.revision).unwrap();
    assert_eq!(current(&switched), [c.as_str()]);
    assert_eq!(
        f.store.value()["claudeAiOauth"],
        login("c", 1)["claudeAiOauth"]
    );
}

#[test]
fn a_file_that_is_no_export_or_holds_an_account_nobody_can_tell_is_refused_whole() {
    let f = fixture();
    f.sign_in("a", 1);
    let before = f.state();
    let saved = f.vault_bytes();
    let good = json!({"name": "Third", "payload": account_payload(&login("c", 1))});
    let with = |account: Value| json!({"schema": "vela-claude-accounts", "version": 1, "accounts": [good, account]});
    let no_export = "所选文件不是 Vela 导出的 Claude 账号文件";
    let unusable = "账号文件中有无法识别或缺少登录的账号，未导入任何账号";
    let tokenless =
        json!({"claudeAiOauth": {"accessToken": "", "accountUuid": "fixture-account-d"}});
    let cases = [
        (json!([1, 2]), code::IMPORT, no_export),
        (
            json!({"schema": "vela-claude-accounts", "version": 1}),
            code::IMPORT,
            no_export,
        ),
        (
            json!({"schema": "vela-antigravity-accounts", "version": 1, "accounts": []}),
            code::IMPORT,
            no_export,
        ),
        (
            json!({"schema": "vela-claude-accounts", "version": 0, "accounts": []}),
            code::IMPORT,
            no_export,
        ),
        (
            json!({"schema": "vela-claude-accounts", "version": 2, "accounts": []}),
            code::IMPORT,
            "账号文件版本较新，请更新 Vela",
        ),
        (
            with(json!({"name": "No token", "payload": tokenless.to_string()})),
            code::IMPORT,
            unusable,
        ),
        // It names no account and comes with no profile that would.
        (
            with(json!({"name": "Unnamed", "payload": account_payload(&unnamed_login("d", 1))})),
            code::IMPORT,
            unusable,
        ),
        (
            with(json!({"name": "Broken", "payload": "{\"claudeAiOauth\":"})),
            code::IMPORT,
            unusable,
        ),
        (
            with(json!({"name": "A list", "payload": "[]"})),
            code::IMPORT,
            unusable,
        ),
        (
            with(json!({"name": "Large", "payload": "x".repeat(PAYLOAD_LIMIT + 1)})),
            code::IMPORT,
            unusable,
        ),
        (
            with(json!({"name": "two\nlines", "payload": account_payload(&login("d", 1))})),
            code::NAME,
            "名称需为 1–100 个字符，不能包含控制字符",
        ),
    ];
    for (document, code, message) in cases {
        let refused =
            import_accounts_document(&f.paths, &f.store, &before.revision, document).unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            (code, message)
        );
        // Not even the account that was good.
        assert_eq!(f.vault_bytes(), saved);
    }
    assert_eq!(f.state(), before);

    // A login that names no account is told from the profile it came with.
    let told = exchange(&[("", &unnamed_login("d", 1), Some(profile("d")))]);
    let imported = import_accounts_document(&f.paths, &f.store, &before.revision, told).unwrap();
    assert_eq!(
        (imported.added, imported.updated, imported.skipped),
        (1, 0, 0)
    );
    let entry = &f.vault().entries[1];
    assert_eq!(entry.account_uuid, "fixture-account-d");
    assert_eq!(entry.organization_uuid.as_deref(), Some("fixture-org-d"));
    assert_eq!(imported.state.accounts[1].name, shown("d"));
}

#[test]
fn no_token_or_identifier_reaches_a_window_or_the_usage_page() {
    let f = fixture();
    // One saved from Claude Code, one imported, one nobody has an address
    // for, and one somebody named.
    f.sign_in("a", 1);
    let before = f.state();
    let document = exchange(&[
        ("", &login("b", 1), Some(profile("b"))),
        ("", &login("c", 1), None),
        ("", &login("d", 1), Some(profile("d"))),
    ]);
    let imported = import_accounts_document(&f.paths, &f.store, &before.revision, document);
    let d = id(&imported.as_ref().unwrap().state, "d");
    let revision = imported.unwrap().state.revision;
    let state = rename_account_at(&f.paths, &f.store, &d, "Team d", &revision).unwrap();
    let names: Vec<&str> = state.accounts.iter().map(|a| a.name.as_str()).collect();
    let (first, second) = (shown("a"), shown("b"));
    assert_eq!(names, [&first, &second, "Claude 账号", "Team d"]);

    let told = serde_json::to_string(&state).unwrap();
    let (usage, _) = usage_vault(&f.paths.data_dir).unwrap();
    let both = format!("{told}{usage:?}");
    for kept_back in [
        "fixture-access",
        "fixture-refresh",
        "fixture-device",
        "fixture-account-",
        "fixture-org-",
        "Fixture ",
    ] {
        assert!(!both.contains(kept_back), "{kept_back} in {both}");
    }
    // The address and the organization are shown whole, as the accounts of
    // the other clients are.
    assert!(told.contains("a@example.invalid's Organization"));
    assert!(!told.contains("***"));

    // The usage page names the accounts as a window does, by a key that
    // gives no identifier away.
    let began = Some(1_796_437_020_000);
    let named = |name: &str, shown: &str, began| UsageAccount {
        key: key(name),
        name: shown.to_owned(),
        subscription_created_at: began,
    };
    assert_eq!(
        usage,
        [
            named("a", &first, began),
            named("b", &second, began),
            named("c", "Claude 账号", None),
            named("d", "Team d", began),
        ]
    );
    assert_eq!(key("a").len(), 16);
}

#[test]
fn an_account_still_called_by_its_masked_address_is_named_by_its_whole_one() {
    let f = fixture();
    let (a, b) = f.two_accounts();
    // As an earlier version left them: one still called by the masked
    // address it gave every account, one somebody named.
    let mut vault = f.vault();
    vault.names_unmasked = false;
    for entry in &mut vault.entries {
        entry.name = if entry.id == a {
            "a***@example.invalid".into()
        } else {
            "Work".into()
        };
    }
    save_vault(&f.paths, &vault).unwrap();
    let state = f.state();
    let name = |id: &str| {
        let account = state.accounts.iter().find(|account| account.id == id);
        account.unwrap().name.clone()
    };
    assert_eq!(name(&a), shown("a"));
    assert_eq!(name(&b), "Work");
    // Renamed once: the next look writes nothing.
    let saved = f.vault_bytes();
    let state = f.state();
    assert_eq!(f.vault_bytes(), saved);
    // A name given afterwards stays, even the masked address itself.
    let renamed = rename_account_at(
        &f.paths,
        &f.store,
        &a,
        "a***@example.invalid",
        &state.revision,
    )
    .unwrap();
    let kept = renamed.accounts.iter().find(|account| account.id == a);
    assert_eq!(kept.unwrap().name, "a***@example.invalid");
    let again = f.state();
    let kept = again.accounts.iter().find(|account| account.id == a);
    assert_eq!(kept.unwrap().name, "a***@example.invalid");
}

#[test]
fn an_account_exported_under_its_masked_address_is_imported_under_its_whole_one() {
    let f = fixture();
    let before = f.state();
    let document = exchange(&[
        ("b***@example.invalid", &login("b", 1), Some(profile("b"))),
        ("Work", &login("c", 1), Some(profile("c"))),
    ]);
    let imported =
        import_accounts_document(&f.paths, &f.store, &before.revision, document).unwrap();
    let names: Vec<_> = imported
        .state
        .accounts
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(names, [shown("b").as_str(), "Work"]);
}

#[test]
fn the_timeline_tells_which_account_was_signed_in_when() {
    let mut spans = Vec::new();
    assert!(push_span(&mut spans, "fixture-a", 1_000));
    // Still the same account: one period.
    assert!(!push_span(&mut spans, "fixture-a", 2_000));
    assert!(push_span(&mut spans, "fixture-b", 3_000));
    assert!(push_span(&mut spans, "fixture-a", 5_000));
    // A clock that went back does not put a period before the one it
    // follows.
    assert!(push_span(&mut spans, "fixture-c", 4_000));
    let since: Vec<i64> = spans.iter().map(|span| span.since_ms).collect();
    assert_eq!(since, [1_000, 3_000, 5_000, 5_000]);
    spans.pop();
    let timeline = UsageTimeline { spans };
    assert!(!timeline.is_empty());
    // A login tells nothing of when it began: what came before the first
    // account known is its as well.
    for (at, account) in [
        (i64::MIN, "fixture-a"),
        (999, "fixture-a"),
        (1_000, "fixture-a"),
        (2_999, "fixture-a"),
        (3_000, "fixture-b"),
        (4_999, "fixture-b"),
        (5_000, "fixture-a"),
        (i64::MAX, "fixture-a"),
    ] {
        assert_eq!(timeline.account_at(at), Some(account), "{at}");
    }
    let nobody = UsageTimeline::default();
    assert!(nobody.is_empty());
    assert_eq!(nobody.account_at(1_000), None);
}

#[test]
fn the_vault_records_each_change_of_who_is_signed_in_and_keeps_deleted_accounts_periods() {
    let f = fixture();
    // No vault yet: nobody was ever signed in, and no account is saved.
    let (accounts, timeline) = usage_vault(&f.paths.data_dir).unwrap();
    assert!(timeline.is_empty());
    assert_eq!(accounts, []);
    let started = now_ms();
    let (a, b) = f.two_accounts();
    let switched = f.switch(&a, &f.state().revision).unwrap();
    // Looked at again, renewed and signed out: no new period.
    f.store.set(Some(&account_document("a", 2)));
    f.state();
    f.store.set(None);
    let out = f.state();
    assert_eq!(out.revision.len(), switched.revision.len());
    let order = |timeline: &UsageTimeline| -> Vec<String> {
        timeline
            .spans
            .iter()
            .map(|span| span.account.clone())
            .collect()
    };
    let (_, timeline) = usage_vault(&f.paths.data_dir).unwrap();
    assert_eq!(order(&timeline), [key("a"), key("b"), key("a")]);
    let since: Vec<i64> = timeline.spans.iter().map(|span| span.since_ms).collect();
    assert!(since.is_sorted() && (started..=now_ms()).contains(&since[0]));
    assert_eq!(timeline.account_at(0), Some(key("a").as_str()));
    assert_eq!(timeline.account_at(i64::MAX), Some(key("a").as_str()));
    // An account that is deleted keeps the periods it was signed in.
    delete_account_at(&f.paths, &f.store, &b, &out.revision).unwrap();
    let (accounts, timeline) = usage_vault(&f.paths.data_dir).unwrap();
    assert_eq!(order(&timeline), [key("a"), key("b"), key("a")]);
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].key, key("a"));
}

/// Other versions read the same file, so what is written of it does not move
/// with how the code is arranged.
#[test]
fn the_vault_is_written_byte_for_byte_as_it_was_read() {
    let f = fixture();
    let text = r#"{"schema":1,"entries":[{"id":"fixture-id","name":"Work","accountUuid":"fixture-a","organizationUuid":null,"email":"a@example.invalid","payload":"{}","profile":{"emailAddress":"a@example.invalid"},"updatedAt":7}],"observedRevisions":["fixture-digest"],"activeId":"fixture-id","activations":[{"account":"fixture-key","sinceMs":1000}],"pendingProfile":null,"namesUnmasked":true}"#;
    storage::private_dir(&f.paths.data_dir).unwrap();
    fs::write(f.paths.vault_file(), text).unwrap();
    let vault = load_vault(&f.paths.vault_file()).unwrap();
    fs::remove_file(f.paths.vault_file()).unwrap();
    save_vault(&f.paths, &vault).unwrap();
    assert_eq!(fs::read_to_string(f.paths.vault_file()).unwrap(), text);
}

#[test]
fn a_vault_that_does_not_read_is_left_as_it_is_and_a_newer_one_asks_for_an_update() {
    let f = fixture();
    let a = id(&f.sign_in("a", 1), "a");
    let revision = f.sign_in("b", 1).revision;
    let held = f.store.text();
    let cases = [
        (
            "{\"schema\": 1, \"entries\": [".to_owned(),
            code::STORE,
            "Claude 账号库无法读取，原文件已保留",
        ),
        (
            json!({"schema": 0, "entries": []}).to_string(),
            code::STORE,
            "Claude 账号库无法读取，原文件已保留",
        ),
        (
            json!({"entries": []}).to_string(),
            code::STORE,
            "Claude 账号库无法读取，原文件已保留",
        ),
        (
            json!({"schema": 2, "accounts": {"kept": "in another shape"}}).to_string(),
            code::STORE_VERSION,
            "Claude 账号库版本较新，请更新 Vela",
        ),
    ];
    for (vault, code, message) in cases {
        fs::write(f.paths.vault_file(), &vault).unwrap();
        let failures = [
            with_lock(|| state_at(&f.paths, &f.store)).unwrap_err(),
            f.switch(&a, &revision).unwrap_err(),
            rename_account_at(&f.paths, &f.store, &a, "Name", &revision).unwrap_err(),
            import_accounts_document(&f.paths, &f.store, &revision, exchange(&[])).unwrap_err(),
            usage_vault(&f.paths.data_dir).unwrap_err(),
        ];
        for failure in failures {
            assert_eq!(
                (failure.code.as_str(), failure.message.as_str()),
                (code, message)
            );
        }
        assert_eq!(fs::read_to_string(f.paths.vault_file()).unwrap(), vault);
    }
    assert_eq!(f.store.text(), held);
    assert_eq!(f.store.writes(), 0);
    assert!(f.locks_held().is_empty());
}

#[test]
fn the_same_login_gives_the_same_payload_however_its_document_is_written() {
    let one = r#"{"claudeAiOauth":{"accessToken":"fixture-access","refreshToken":"fixture-refresh","expiresAt":1900000000000,"accountUuid":"fixture-account-a","scopes":["user:inference"]},"trustedDeviceToken":"fixture-device","mcpOAuth":{"fixture-server":{}}}"#;
    let other = r#"{
        "mcpOAuth": {},
        "trustedDeviceToken": "fixture-device",
        "claudeAiOauth": {
            "scopes": ["user:inference"],
            "accountUuid": "fixture-account-a",
            "expiresAt": 1900000000000,
            "refreshToken": "fixture-refresh",
            "accessToken": "fixture-access"
        }
    }"#;
    let payload = |text: &str| account_payload(&serde_json::from_str(text).unwrap());
    assert_eq!(
        payload(one),
        r#"{"claudeAiOauth":{"accessToken":"fixture-access","accountUuid":"fixture-account-a","expiresAt":1900000000000,"refreshToken":"fixture-refresh","scopes":["user:inference"]},"trustedDeviceToken":"fixture-device"}"#
    );
    assert_eq!(payload(other), payload(one));
    // Rewritten another way, a login is not a renewed one.
    let f = fixture();
    *f.store.document.lock() = Some(one.to_owned());
    let first = f.state();
    let saved = f.vault_bytes();
    *f.store.document.lock() = Some(other.to_owned());
    assert_eq!(f.state().revision, first.revision);
    assert_eq!(f.vault_bytes(), saved);
    // A saved login is put in place with every key of the machine kept.
    let planned = planned_document(serde_json::from_str(other).unwrap(), &payload(one)).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&planned).unwrap(),
        serde_json::from_str::<Value>(other).unwrap()
    );
    // What is saved signs nobody in: nothing is planned.
    let nothing = planned_document(json!({}), r#"{"trustedDeviceToken":"fixture-device"}"#);
    assert_eq!(nothing.unwrap_err().code, code::STORE);
}

#[test]
fn an_account_whose_login_has_run_out_is_marked_and_not_switched_to() {
    let f = fixture();
    let mut ended = login("a", 1);
    ended["claudeAiOauth"]["refreshTokenExpiresAt"] = json!(now_ms() - 1_000);
    f.store.set(Some(&ended));
    f.record(Some(&profile("a")));
    let a = id(&f.state(), "a");
    let before = f.sign_in("b", 1);
    assert!(before.accounts[0].expired && !before.accounts[1].expired);
    let held = f.store.text();
    let refused = f.switch(&a, &before.revision).unwrap_err();
    assert_eq!(refused.code, code::AUTH);
    assert_eq!(
        refused.message,
        "该账号的登录已过期，请在 Claude Code 里重新 /login"
    );
    assert_eq!(f.store.text(), held);
    assert_eq!(f.store.writes(), 0);
    assert!(f.locks_held().is_empty());
    // A login that does not say when it ends is taken to be good.
    let mut open = login("c", 1);
    open["claudeAiOauth"]
        .as_object_mut()
        .unwrap()
        .remove("refreshTokenExpiresAt");
    f.store.set(Some(&open));
    assert!(!f.state().accounts[2].expired);
}

#[test]
fn the_signed_in_account_is_told_by_its_key_where_one_address_is_in_two_organizations() {
    let f = fixture();
    let a = id(&f.sign_in("a", 1), "a");
    let mut other = profile("b");
    other["emailAddress"] = json!(shown("a"));
    f.store.set(Some(&login("b", 1)));
    f.record(Some(&other));
    let state = f.state();
    let b = &state.accounts.iter().find(|item| item.id != a).unwrap().id;
    let current = |key: &str| current_id(&f.paths.data_dir, key);
    assert_eq!(current(&key("b")).as_ref(), Some(b));
    // Only the one signed in is asked about.
    assert_eq!(current(&key("a")), None);
    assert_eq!(current(&key("c")), None);
    f.sign_in("a", 2);
    assert_eq!(current(&key("a")), Some(a));
}

#[test]
fn only_the_login_of_who_is_signed_in_is_told_to_have_run_out() {
    let f = fixture();
    let expired = || login_expired(&f.root.path().join(".vela"));
    assert_eq!(expired(), None);
    let mut ended = login("a", 1);
    ended["claudeAiOauth"]["refreshTokenExpiresAt"] = json!(now_ms() - 1_000);
    f.store.set(Some(&ended));
    f.record(Some(&profile("a")));
    f.state();
    assert_eq!(expired(), Some(true));
    // `claude /logout`: its account is saved still, and nobody uses it.
    f.store.set(None);
    f.record(None);
    f.state();
    assert_eq!(expired(), None);
    f.sign_in("b", 1);
    assert_eq!(expired(), Some(false));
}

#[test]
fn the_poll_reads_the_login_only_when_something_about_it_changed() {
    let f = fixture();
    f.store.set(Some(&login("a", 1)));
    f.record(Some(&profile("a")));
    let mut memo = PollMemo::default();
    let mut poll = || poll_state_attentive(&f.paths, &f.store, &mut memo, false).unwrap();
    let first = poll().unwrap();
    assert!(first.added);
    let a = id(&first, "a");
    let reads = f.store.reads();
    assert!(poll().is_none());
    // Claude Code rewrites its global file every few seconds. With the
    // account's profile known, that is no reason to read the login.
    fs::write(&f.paths.global, global_text(None, false)).unwrap();
    assert!(poll().is_none());
    assert_eq!(f.store.reads(), reads);

    // Claude Code renews the login.
    f.store.set(Some(&login("a", 2)));
    let renewed = poll().unwrap();
    assert!(!renewed.added);
    assert_eq!(renewed.revision, first.revision);
    assert_eq!(
        f.saved(&a)["claudeAiOauth"]["accessToken"],
        "fixture-access-a-2"
    );
    assert!(poll().is_none());
    // Another instance changes the saved accounts.
    rename_account_at(&f.paths, &f.store, &a, "Work", &first.revision).unwrap();
    assert_eq!(poll().unwrap().accounts[0].name, "Work");
    assert!(poll().is_none());

    // A login caught half written is read again the next round, and the
    // round after, until it reads.
    *f.store.document.lock() = Some("{\"claudeAiOauth\":".into());
    for _ in 0..2 {
        let half = poll().unwrap();
        assert!(half.login_unidentified && current(&half).is_empty());
    }
    assert_eq!(f.vault().active_id.as_deref(), Some(a.as_str()));
    f.store.set(Some(&login("a", 3)));
    assert_eq!(current(&poll().unwrap()), [a.as_str()]);
    assert!(poll().is_none());
    // Somebody else signs in.
    f.store.set(Some(&login("b", 1)));
    let joined = poll().unwrap();
    assert!(joined.added && joined.accounts.len() == 2);
    assert_eq!(f.store.writes(), 0);
}

#[test]
fn the_poll_watches_the_global_file_only_while_that_has_something_to_tell() {
    let f = fixture();
    // The login is there before Claude Code recorded whose it is.
    f.store.set(Some(&login("a", 1)));
    let mut memo = PollMemo::default();
    let mut poll = || poll_state_attentive(&f.paths, &f.store, &mut memo, false).unwrap();
    let first = poll().unwrap();
    assert_eq!(first.accounts[0].name, "Claude 账号");
    assert!(poll().is_none());
    let reads = f.store.reads();
    // The file tells it: the account takes its address though the login
    // did not change.
    f.record(Some(&profile("a")));
    let named = poll().unwrap();
    assert!(!named.added);
    assert_eq!(named.accounts[0].name, shown("a"));
    assert_eq!(f.store.reads(), reads + 1);
    // From then on the file is Claude Code's own business.
    fs::write(&f.paths.global, global_text(None, false)).unwrap();
    assert!(poll().is_none());
    assert_eq!(f.store.reads(), reads + 1);

    // A login that names no account waits for the file as well.
    let f = fixture();
    f.store.set(Some(&unnamed_login("a", 1)));
    let mut memo = PollMemo::default();
    let mut poll = || poll_state_attentive(&f.paths, &f.store, &mut memo, false).unwrap();
    assert!(poll().unwrap().login_unidentified);
    assert!(poll().is_none());
    f.record(Some(&profile("a")));
    let told = poll().unwrap();
    assert!(told.added && !told.login_unidentified);
}

#[test]
fn the_poll_pays_the_global_file_what_a_switch_owes_it_once_its_lock_is_free() {
    let f = fixture();
    let (a, _b) = f.two_accounts();
    let before = f.state();
    let config = locks::config_lock(&f.paths.global).unwrap().unwrap();
    fs::create_dir(&config).unwrap();
    assert!(f.switch(&a, &before.revision).unwrap().profile_pending);
    let mut memo = PollMemo::default();
    let mut poll = || poll_state_attentive(&f.paths, &f.store, &mut memo, false).unwrap();
    // Claude Code still holds the lock.
    assert!(poll().unwrap().profile_pending);
    let reads = f.store.reads();
    // Nothing moved: the write is not tried round after round.
    assert!(poll().is_none());
    assert_eq!(f.store.reads(), reads);
    fs::remove_dir(&config).unwrap();
    let paid = poll().unwrap();
    assert!(!paid.profile_pending);
    let written: Value = serde_json::from_str(&f.global()).unwrap();
    assert_eq!(written["oauthAccount"]["accountUuid"], "fixture-account-a");
    assert!(poll().is_none());
}

#[test]
fn a_login_that_is_costly_to_read_is_read_at_a_pace_unless_somebody_watches() {
    let f = fixture();
    let store = MemoryStore {
        pace: Some(Duration::from_secs(3600)),
        ..MemoryStore::default()
    };
    let mut memo = PollMemo::default();
    let mut poll = |attentive| poll_state_attentive(&f.paths, &store, &mut memo, attentive);
    store.set(Some(&login("a", 1)));
    // The first look is not held back.
    assert!(poll(false).unwrap().is_some());
    store.set(Some(&login("a", 2)));
    let reads = store.reads();
    // Nobody watches: the renewed login waits.
    assert!(poll(false).unwrap().is_none());
    assert_eq!(store.reads(), reads);
    // Somebody does.
    assert!(poll(true).unwrap().is_some());
    // A read that failed may have asked the user to let it through: it is
    // not tried again at once, watched or not.
    store.set(Some(&login("a", 3)));
    store.unread.store(1, SeqCst);
    assert_eq!(poll(true).unwrap_err().message, "fixture read refused");
    let reads = store.reads();
    assert!(poll(true).unwrap().is_none());
    assert!(poll(false).unwrap().is_none());
    assert_eq!(store.reads(), reads);

    // A login that costs nothing to read is tried again the next round.
    f.store.set(Some(&login("b", 1)));
    f.store.unread.store(1, SeqCst);
    let mut memo = PollMemo::default();
    let mut poll = || poll_state_attentive(&f.paths, &f.store, &mut memo, false);
    assert!(poll().is_err());
    assert!(poll().unwrap().is_some());
    assert!(poll().unwrap().is_none());
}

/// Has the fixture account sign in to the Claude Code of a fixture runtime,
/// whose login is the file in its settings directory.
fn sign_in_under(root: &Path, name: &str, turn: u32) {
    fs::create_dir_all(root.join(".claude")).unwrap();
    fs::write(
        root.join(".claude/.credentials.json"),
        login(name, turn).to_string(),
    )
    .unwrap();
    let recorded = serde_json::to_string_pretty(&profile(name))
        .unwrap()
        .replace('\n', "\n  ");
    fs::write(
        root.join(".claude.json"),
        global_text(Some(&recorded), true),
    )
    .unwrap();
}
/// The entry whose address is shown as the fixture account's.
fn told_id(state: &Value, name: &str) -> String {
    let accounts = state["accounts"].as_array().unwrap();
    let found = accounts
        .iter()
        .find(|account| account["email"] == shown(name));
    found.unwrap()["id"].as_str().unwrap().to_owned()
}
/// The locks left in the directories of a fixture runtime.
fn locks_left(root: &Path) -> Vec<String> {
    let mut left = Vec::new();
    for directory in [root.to_path_buf(), root.join(".claude")] {
        for entry in fs::read_dir(directory).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if name.ends_with(".lock") {
                left.push(name);
            }
        }
    }
    left
}

#[tokio::test]
async fn an_empty_vault_is_answered_and_told_with_no_account_and_nobody_signed_in() {
    let (home, told, runtime) = runtime();
    let root = home.path();
    assert_eq!(
        runtime.claude_auth_paths(),
        Paths {
            home: root.join(".claude"),
            global: root.join(".claude.json"),
            data_dir: root.join(".vela"),
        }
    );
    let answer = crate::rpc::call(&runtime, "get_claude_auth_state", json!({}))
        .await
        .unwrap();
    let revision = answer["revision"].as_str().unwrap();
    assert_eq!(revision.len(), 64);
    assert_eq!(
        answer,
        json!({
            "accounts": [],
            "loginPresent": false,
            "loginUnidentified": false,
            "revision": revision,
        })
    );
    // Whoever watches is told the same, and asking again changes nothing.
    assert_eq!(*told.0.lock(), [("claude-auth-state", answer.clone())]);
    let again = crate::rpc::call(&runtime, "get_claude_auth_state", Value::Null).await;
    assert_eq!(again.unwrap(), answer);
    // Looking made nothing: no vault, no login, no lock.
    assert!(!root.join(".vela/claude-accounts.json").exists());
    assert!(!root.join(".claude").exists());
}

#[tokio::test]
async fn the_commands_of_a_runtime_work_on_the_login_file_of_its_own_claude_directory() {
    let (home, told, runtime) = runtime();
    let root = home.path();
    let call = |name: &'static str, args: Value| crate::rpc::call(&runtime, name, args);
    sign_in_under(root, "a", 1);
    let first = call("get_claude_auth_state", json!({})).await.unwrap();
    assert_eq!(first["accounts"][0]["name"], shown("a"));
    assert_eq!(first["accounts"][0]["current"], true);
    // A login nobody had saved is told in a notice beside the state.
    assert_eq!(
        *told.0.lock(),
        [
            ("claude-auth-state", first.clone()),
            ("switch-notice", json!(ADDED_NOTICE)),
        ]
    );
    sign_in_under(root, "b", 1);
    let both = call("get_claude_auth_state", json!({})).await.unwrap();
    let (a, b) = (told_id(&both, "a"), told_id(&both, "b"));
    assert_eq!(told.0.lock().len(), 4);
    told.0.lock().clear();

    let args = json!({"id": a, "expectedRevision": both["revision"]});
    let switched = call("switch_claude_account", args).await.unwrap();
    assert_eq!(switched["accounts"][0]["current"], true);
    assert_eq!(switched["accounts"][1]["current"], false);
    assert_eq!(*told.0.lock(), [("claude-auth-state", switched.clone())]);
    // The login file is the other account's, with what is the machine's.
    let file = root.join(".claude/.credentials.json");
    let kept: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept, login("a", 1));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let global: Value =
        serde_json::from_slice(&fs::read(root.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(global["oauthAccount"]["accountUuid"], "fixture-account-a");
    assert_eq!(locks_left(root), Vec::<String>::new());

    let args = json!({"id": b, "name": "Team", "expectedRevision": switched["revision"]});
    let renamed = call("rename_claude_account", args).await.unwrap();
    assert_eq!(renamed["accounts"][1]["name"], "Team");
    let args = json!({"ids": [a, b], "expectedRevision": renamed["revision"]});
    let document = call("export_claude_account_document", args).await.unwrap();
    assert_eq!(document["accounts"].as_array().unwrap().len(), 2);
    let args = json!({"id": a, "expectedRevision": renamed["revision"]});
    let refused = call("delete_claude_account", args).await.unwrap_err();
    assert_eq!(refused.code, code::CONFLICT);
    let args = json!({"id": b, "expectedRevision": renamed["revision"]});
    let deleted = call("delete_claude_account", args).await.unwrap();
    assert_eq!(deleted["accounts"].as_array().unwrap().len(), 1);
    // None of that is told: whoever asked has the answer.
    assert_eq!(told.0.lock().len(), 1);
    told.0.lock().clear();
    let args = json!({"document": document, "expectedRevision": deleted["revision"]});
    let imported = call("import_claude_account_document", args).await.unwrap();
    assert_eq!(
        (
            &imported["added"],
            &imported["updated"],
            &imported["skipped"]
        ),
        (&json!(1), &json!(0), &json!(1))
    );
    assert_eq!(imported["state"]["accounts"][1]["name"], "Team");
    assert_eq!(
        *told.0.lock(),
        [("claude-auth-state", imported["state"].clone())]
    );

    // Each command is refused without its arguments.
    for name in [
        "switch_claude_account",
        "rename_claude_account",
        "delete_claude_account",
        "export_claude_account_document",
        "import_claude_account_document",
    ] {
        let unasked = call(name, json!({})).await.unwrap_err();
        assert_eq!(unasked.code, code::JSON, "{name}");
    }
    // Nothing a window was answered or told holds a token.
    let answered = format!("{first}{both}{switched}{renamed}{deleted}{imported}");
    for kept_back in ["fixture-access", "fixture-refresh", "fixture-device"] {
        assert!(!answered.contains(kept_back), "{kept_back}");
    }
}

#[tokio::test]
async fn a_sealed_login_is_reported_as_unsupported_and_left_alone() {
    let (home, told, runtime) = runtime();
    let root = home.path();
    fs::create_dir_all(root.join(".claude")).unwrap();
    let sealed = root.join(".claude/.credentials.json.sealed");
    fs::write(&sealed, b"fixture-sealed").unwrap();
    let refused = crate::rpc::call(&runtime, "get_claude_auth_state", json!({}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    assert_eq!(
        refused.message,
        "此版本的 Claude Code 使用了 Vela 尚不支持的凭据存储方式"
    );
    assert!(told.0.lock().is_empty());
    assert_eq!(fs::read(&sealed).unwrap(), b"fixture-sealed");
    assert!(!root.join(".claude/.credentials.json").exists());
    assert!(!root.join(".vela/claude-accounts.json").exists());
}

#[tokio::test]
async fn the_poll_of_a_runtime_saves_a_new_login_and_tells_it_once() {
    let (home, told, runtime) = runtime();
    let root = home.path();
    let names = || -> Vec<&'static str> { told.0.lock().iter().map(|(name, _)| *name).collect() };
    let mut watch = Watch::default();
    // Nobody is signed in: that is told once.
    poll(&runtime, &mut watch, false).await;
    poll(&runtime, &mut watch, false).await;
    assert_eq!(names(), ["claude-auth-state"]);
    // Someone signs in in a terminal while no window is open.
    sign_in_under(root, "a", 1);
    poll(&runtime, &mut watch, false).await;
    assert_eq!(
        names(),
        ["claude-auth-state", "claude-auth-state", "switch-notice"]
    );
    {
        let told = told.0.lock();
        assert_eq!(told[1].1["accounts"][0]["name"], shown("a"));
        assert_eq!(told[1].1["accounts"][0]["current"], true);
        assert_eq!(told[2].1, json!(ADDED_NOTICE));
    }
    poll(&runtime, &mut watch, false).await;
    assert_eq!(names().len(), 3);
    // Claude Code renews the login: it is saved, and nobody is told of a
    // new login. The renewed one is of another length, so that the file is
    // seen to have changed however coarse the clock of the file system is.
    sign_in_under(root, "a", 10);
    poll(&runtime, &mut watch, true).await;
    let vault = fs::read_to_string(root.join(".vela/claude-accounts.json")).unwrap();
    assert!(vault.contains("fixture-access-a-10"));
    told.0.lock().retain(|(name, _)| *name == "switch-notice");
    assert_eq!(names(), ["switch-notice"]);

    // A vault that does not read is for the journal, with no token in it.
    fs::write(root.join(".vela/claude-accounts.json"), "{").unwrap();
    poll(&runtime, &mut watch, false).await;
    poll(&runtime, &mut watch, false).await;
    assert_eq!(names(), ["switch-notice"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let record = loop {
        let page = runtime.diagnostics.query(crate::events::Filter::default());
        let found = page
            .items
            .into_iter()
            .find(|item| item.record.reason == crate::events::Reason::AccountSync);
        match found {
            Some(item) => break item.record,
            None if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            None => panic!("the failed round reached the journal"),
        }
    };
    assert_eq!(record.count, 1);
    assert_eq!(record.details.local_code.as_deref(), Some(code::STORE));
    assert_eq!(
        record.details.message.as_deref(),
        Some("Claude 账号库无法读取，原文件已保留")
    );
}

#[cfg(feature = "desktop")]
#[test]
fn the_notice_of_a_new_login_survives_hidden_updates_and_is_drained_once() {
    let state = ClaudeAuthState {
        added: true,
        accounts: Vec::new(),
        login_present: true,
        login_unidentified: false,
        profile_pending: false,
        revision: "older".into(),
    };
    let pending = crate::PendingMainEvents::default();
    pending.record_claude_auth(&state);
    let next = ClaudeAuthState {
        added: false,
        revision: "newer".into(),
        ..state
    };
    pending.record_claude_auth(&next);
    assert!(pending.drain_for_window("quick").is_none());
    let drained = pending
        .drain_for_window("main")
        .unwrap()
        .claude_auth
        .unwrap();
    assert!(drained.added);
    assert_eq!(drained.revision, "newer");
    assert!(pending.drain().claude_auth.is_none());
}

#[test]
fn a_window_is_told_the_fields_of_the_contract_and_nothing_else() {
    let state = ClaudeAuthState {
        added: true,
        accounts: vec![ClaudeAccountItem {
            id: "fixture-id".into(),
            name: "Fixture".into(),
            email: Some("f***@example.invalid".into()),
            organization: Some("Fixture Org".into()),
            plan: Some("Max 20x".into()),
            current: true,
            expired: false,
            updated_at: 7,
        }],
        login_present: true,
        login_unidentified: false,
        profile_pending: true,
        revision: "fixture-revision".into(),
    };
    let told = json!({
        "accounts": [{
            "id": "fixture-id",
            "name": "Fixture",
            "email": "f***@example.invalid",
            "organization": "Fixture Org",
            "plan": "Max 20x",
            "current": true,
            "expired": false,
            "updatedAt": 7,
        }],
        "loginPresent": true,
        "loginUnidentified": false,
        "profilePending": true,
        "revision": "fixture-revision",
    });
    assert_eq!(serde_json::to_value(&state).unwrap(), told);
    assert_eq!(
        serde_json::to_value(Event::ClaudeAuth(&state)).unwrap(),
        told
    );
    // What another instance told reads back, with nothing only a host knows.
    let read: ClaudeAuthState = serde_json::from_value(told).unwrap();
    assert_eq!(
        read,
        ClaudeAuthState {
            added: false,
            ..state.clone()
        }
    );
    let imported = ClaudeImport {
        state,
        added: 1,
        updated: 2,
        skipped: 3,
    };
    let answer = serde_json::to_value(&imported).unwrap();
    assert_eq!(
        (&answer["added"], &answer["updated"], &answer["skipped"]),
        (&json!(1), &json!(2), &json!(3))
    );
    assert_eq!(answer["state"]["revision"], "fixture-revision");
}

#[cfg(unix)]
#[test]
fn under_root_the_login_and_the_global_file_stay_the_managed_users_and_no_link_is_followed() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("alice");
    let home = user.join(".claude");
    fs::create_dir_all(&home).unwrap();
    let paths = Paths::resolve(&home, &user, &root.path().join("vela"));
    let credentials = paths.credentials_file();
    let recorded = |name: &str| {
        let account = serde_json::to_string_pretty(&profile(name)).unwrap();
        global_text(Some(&account.replace('\n', "\n  ")), true)
    };
    fs::write(&credentials, login("a", 1).to_string()).unwrap();
    fs::write(&paths.global, recorded("a")).unwrap();
    let elsewhere = root.path().join("elsewhere.json");
    fs::write(&elsewhere, login("c", 1).to_string()).unwrap();
    let owners = [
        (user.as_path(), 1000, 1000),
        (home.as_path(), 1000, 1000),
        (credentials.as_path(), 1000, 1000),
        (paths.global.as_path(), 1000, 1000),
    ];
    storage::with_simulated_euid(0, &owners, || {
        let store = live::FileStore::new(&paths);
        let look = || with_lock(|| state_at(&paths, &store));
        let a = id(&look().unwrap(), "a");
        // Written in place, the files stay the user's own.
        fs::write(&credentials, login("b", 1).to_string()).unwrap();
        fs::write(&paths.global, recorded("b")).unwrap();
        let before = look().unwrap();
        let switched = switch_account_with(&paths, &store, &a, &before.revision, QUICK).unwrap();
        assert_eq!(current(&switched), [a.as_str()]);
        assert!(!switched.profile_pending);
        // Both files were replaced, and both read as the user's: one left
        // as root's would be refused as not theirs.
        assert_eq!(storage::managed_user_uid(&credentials).unwrap(), Some(1000));
        let kept: Value = serde_json::from_str(&store.read(true).unwrap().unwrap()).unwrap();
        assert_eq!(kept, login("a", 1));
        let mode = fs::metadata(&credentials).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let told = live::recorded(&paths.global).account;
        assert_eq!(told["accountUuid"], "fixture-account-a");
        assert_eq!(look().unwrap().revision, switched.revision);
        for lock in [".oauth_refresh.lock", ".storage-write.lock"] {
            assert!(!home.join(lock).exists(), "{lock}");
        }

        // The user puts a link where the login is: nothing is read or
        // written through it.
        fs::remove_file(&credentials).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &credentials).unwrap();
        assert_eq!(look().unwrap_err().code, code::SYMLINK);
        let b = id(&switched, "b");
        let refused = switch_account_with(&paths, &store, &b, &switched.revision, QUICK);
        assert_eq!(refused.unwrap_err().code, code::SYMLINK);
        let untouched: Value = serde_json::from_slice(&fs::read(&elsewhere).unwrap()).unwrap();
        assert_eq!(untouched, login("c", 1));
    });
}
