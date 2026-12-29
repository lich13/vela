use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use identity::{GoogleAccount, Profile};
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::SystemTime,
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

struct NoProfiles;
impl Profiles for NoProfiles {
    fn anthropic(&self, _: &str) -> Option<Profile> {
        None
    }
    fn google(&self, _: &str) -> Option<GoogleAccount> {
        None
    }
}
/// Answers for the tokens it knows and counts what it was asked.
#[derive(Default)]
struct Answers {
    known: BTreeMap<String, Profile>,
    asked: AtomicUsize,
    /// Google's answers, and how often Google was asked.
    google: BTreeMap<String, GoogleAccount>,
    asked_google: AtomicUsize,
}
impl Answers {
    fn with(mut self, token: &str, account: &str) -> Self {
        self.known.insert(
            token.to_owned(),
            Profile {
                account: account.to_owned(),
                organization: Some("fixture-org".into()),
                email: Some(format!("{account}@example.invalid")),
                plan: Some("Max".into()),
            },
        );
        self
    }
    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
    /// Google tells that `token` is the account `subject`'s.
    fn with_google(mut self, token: &str, subject: &str) -> Self {
        self.google.insert(
            token.to_owned(),
            GoogleAccount {
                subject: subject.to_owned(),
                email: Some(format!("{subject}@example.invalid")),
            },
        );
        self
    }
    fn asked_google(&self) -> usize {
        self.asked_google.load(Ordering::SeqCst)
    }
}
impl Profiles for Answers {
    fn anthropic(&self, token: &str) -> Option<Profile> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.known.get(token).cloned()
    }
    fn google(&self, token: &str) -> Option<GoogleAccount> {
        self.asked_google.fetch_add(1, Ordering::SeqCst);
        self.google.get(token).cloned()
    }
}
/// Answers as its `answers` do, and counts what it was asked while pi's
/// lock `lock` was there.
struct Watched {
    answers: Answers,
    lock: std::path::PathBuf,
    under_lock: AtomicUsize,
}
impl Watched {
    fn note(&self) {
        if self.lock.exists() {
            self.under_lock.fetch_add(1, Ordering::SeqCst);
        }
    }
}
impl Profiles for Watched {
    fn anthropic(&self, token: &str) -> Option<Profile> {
        self.note();
        self.answers.anthropic(token)
    }
    fn google(&self, token: &str) -> Option<GoogleAccount> {
        self.note();
        self.answers.google(token)
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Paths,
    file: live::File,
}
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("agent");
    fs::create_dir(&home).unwrap();
    let paths = Paths::new(&home, &dir.path().join("vela"));
    let file = live::File::new(&paths);
    Fixture {
        _dir: dir,
        paths,
        file,
    }
}
fn quick() -> Waits {
    Waits {
        lock: Duration::from_millis(150),
        beat: Duration::from_millis(40),
    }
}
impl Fixture {
    fn write(&self, logins: Value) {
        self.write_raw(&serde_json::to_string_pretty(&logins).unwrap());
    }
    fn write_raw(&self, raw: &str) {
        fs::write(&self.paths.auth, raw).unwrap();
    }
    fn raw(&self) -> String {
        fs::read_to_string(&self.paths.auth).unwrap()
    }
    fn vault(&self) -> Vault {
        load_vault(&self.paths.vault_file()).unwrap()
    }
    fn vault_bytes(&self) -> Vec<u8> {
        fs::read(self.paths.vault_file()).unwrap()
    }
    fn state(&self) -> PiAuthState {
        self.state_by(&NoProfiles)
    }
    fn state_by(&self, profiles: &dyn Profiles) -> PiAuthState {
        with_lock(|| state_at(&self.paths, &self.file, profiles)).unwrap()
    }
    fn switch(&self, id: &str, revision: &str) -> Result<PiAuthState> {
        self.switch_through(&self.file, id, revision, quick())
    }
    fn switch_through(
        &self,
        file: &dyn AuthFile,
        id: &str,
        revision: &str,
        waits: Waits,
    ) -> Result<PiAuthState> {
        switch_account_with(&self.paths, file, &NoProfiles, id, revision, waits)
    }
    fn lock(&self) -> std::path::PathBuf {
        locks::beside(&self.paths.auth).unwrap().unwrap()
    }
}
fn group<'a>(state: &'a PiAuthState, provider: &str) -> &'a PiLoginGroup {
    state
        .groups
        .iter()
        .find(|g| g.provider == provider)
        .unwrap_or_else(|| panic!("no group {provider}"))
}
fn current<'a>(state: &'a PiAuthState, provider: &str) -> Option<&'a PiAccountItem> {
    group(state, provider).accounts.iter().find(|a| a.current)
}
fn named<'a>(state: &'a PiAuthState, provider: &str, name: &str) -> &'a PiAccountItem {
    group(state, provider)
        .accounts
        .iter()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("no account {name}"))
}
fn oauth(access: &str, refresh: &str, expires: i64) -> Value {
    json!({"type": "oauth", "access": access, "refresh": refresh, "expires": expires})
}
fn key(key: &str) -> Value {
    json!({"type": "api_key", "key": key})
}
fn jwt(claims: Value) -> String {
    format!("e30.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string()))
}
fn text(value: &Value) -> String {
    value.to_string()
}

/// Other versions read the same file, so what is written of it does not move
/// with how the code is arranged.
#[test]
fn the_vault_is_written_byte_for_byte_as_it_was_read() {
    let f = fixture();
    let text = r#"{"schema":1,"entries":[{"id":"fixture-id","provider":"anthropic","name":"Work","named":true,"identity":"fixture-key","email":"a@example.invalid","plan":null,"credential":"{}","earlier":{"credential":"{}","identity":null,"email":null,"plan":null,"sinceMs":3},"updatedAt":7,"signedInAt":5}],"providers":{"anthropic":{"active":"fixture-id","activations":[{"account":"fixture-id","sinceMs":1000}],"observedRevisions":["fixture-digest"]}}}"#;
    storage::private_dir(&f.paths.data_dir).unwrap();
    fs::write(f.paths.vault_file(), text).unwrap();
    let vault = load_vault(&f.paths.vault_file()).unwrap();
    fs::remove_file(f.paths.vault_file()).unwrap();
    save_vault(&f.paths, &vault).unwrap();
    assert_eq!(fs::read_to_string(f.paths.vault_file()).unwrap(), text);
}

#[test]
fn every_login_is_kept_under_its_provider_and_the_gateways_own_is_not() {
    let f = fixture();
    let soon = now_ms() + HOUR;
    f.write(json!({
        "openrouter": key("sk-or-fixture"),
        "vela": key("$$fixture-gateway"),
        "kimi-coding": oauth("opaque-a", "refresh-a", soon),
        "anthropic": key("sk-ant-fixture"),
        "fixture-extension": {"type": "fixture"},
    }));
    let first = f.state();
    assert!(first.added);
    assert!(!first.unreadable);
    let providers: Vec<&str> = first.groups.iter().map(|g| g.provider.as_str()).collect();
    assert_eq!(
        providers,
        [
            "anthropic",
            "kimi-coding",
            "openrouter",
            "fixture-extension"
        ]
    );
    for provider in ["anthropic", "kimi-coding", "openrouter"] {
        let group = group(&first, provider);
        assert!(group.login_present);
        assert_eq!(group.accounts.len(), 1);
        assert!(group.accounts[0].current);
    }
    assert_eq!(group(&first, "anthropic").label, "Anthropic");
    assert!(group(&first, "anthropic").quota);
    assert!(!group(&first, "openrouter").quota);
    assert_eq!(
        current(&first, "anthropic").unwrap().kind,
        PiCredentialKind::ApiKey
    );
    assert_eq!(
        current(&first, "kimi-coding").unwrap().kind,
        PiCredentialKind::Oauth
    );
    assert_eq!(
        current(&first, "kimi-coding").unwrap().name,
        "Kimi For Coding 1"
    );
    // A member that is no login is listed as there, with nothing saved.
    let odd = group(&first, "fixture-extension");
    assert!(odd.login_present && odd.accounts.is_empty());
    let vault = f.vault();
    assert!(vault.entries.iter().all(|e| e.provider != "vela"));
    assert!(!vault.providers.contains_key("vela"));
    // Looked at again: nothing new, nothing changed.
    let saved = f.vault_bytes();
    let again = f.state();
    assert!(!again.added);
    assert_eq!(again.revision, first.revision);
    assert_eq!(f.vault_bytes(), saved);
    // No token reaches a window.
    let told = serde_json::to_string(&again).unwrap();
    assert!(!told.contains("sk-or-fixture") && !told.contains("opaque-a"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(f.paths.vault_file())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_file_caught_half_written_changes_nothing_and_a_provider_gone_is_signed_out() {
    let f = fixture();
    f.write(json!({"openrouter": key("sk-or-a"), "xai": oauth("opaque", "r", now_ms() + HOUR)}));
    let first = f.state();
    let saved = f.vault_bytes();
    let whole = f.raw();
    for torn in ["", "{\n  \"openrouter\": {\n    \"type\": \"api", "[]"] {
        f.write_raw(torn);
        let seen = f.state();
        assert!(seen.unreadable, "{torn:?}");
        // What was seen last stands, and nobody is taken for signed out.
        assert!(current(&seen, "openrouter").is_some());
        assert!(group(&seen, "xai").login_present);
        assert_eq!(f.vault_bytes(), saved);
    }
    f.write_raw(&whole);
    let back = f.state();
    assert!(!back.unreadable && !back.added);
    assert_eq!(back.revision, first.revision);
    // `/logout` takes the member away: signed out, the account kept.
    f.write(json!({"xai": oauth("opaque", "r", now_ms() + HOUR)}));
    let out = f.state();
    let openrouter = group(&out, "openrouter");
    assert!(!openrouter.login_present);
    assert_eq!(openrouter.accounts.len(), 1);
    assert!(!openrouter.accounts[0].current);
    // Signed in again with the same key: the same account, nothing new.
    f.write_raw(&whole);
    let again = f.state();
    assert!(!again.added);
    assert!(current(&again, "openrouter").is_some());
    assert_eq!(group(&again, "openrouter").accounts.len(), 1);
}

#[test]
fn without_anything_that_tells_a_login_that_would_have_lasted_is_another_account() {
    let f = fixture();
    let now = now_ms();
    f.write(json!({"kimi-coding": oauth("opaque-a", "refresh-a", now + HOUR)}));
    let first = f.state();
    let a = current(&first, "kimi-coding").unwrap().id.clone();
    // Taken over an hour before its end: another account signed in.
    f.write(json!({"kimi-coding": oauth("opaque-b", "refresh-b", now + 2 * MINUTE)}));
    let second = f.state();
    assert!(second.added);
    let b = current(&second, "kimi-coding").unwrap().clone();
    assert_ne!(b.id, a);
    assert!(!b.splittable);
    assert_eq!(b.name, "Kimi For Coding 2");
    // Taken over two minutes before its end: pi renewing it, most likely.
    f.write(json!({"kimi-coding": oauth("opaque-c", "refresh-c", now + HOUR)}));
    let third = f.state();
    assert!(!third.added);
    assert_eq!(group(&third, "kimi-coding").accounts.len(), 2);
    let renewed = current(&third, "kimi-coding").unwrap();
    assert_eq!(renewed.id, b.id);
    assert!(renewed.splittable);
    // A renewal of that one keeps the login from before the first.
    let vault = f.vault();
    let entry = vault.entries.iter().find(|e| e.id == b.id).unwrap();
    assert_eq!(
        entry.earlier.as_ref().unwrap().credential,
        text(&oauth("opaque-b", "refresh-b", now + 2 * MINUTE))
    );
    let since = entry.earlier.as_ref().unwrap().since_ms;
    // It was not the same account: the login before goes back to it and the
    // one held now is an account of its own, the timeline with it.
    // `change` holds the lock itself.
    let split = split_account_at(&f.paths, &f.file, &NoProfiles, &b.id, &third.revision).unwrap();
    let accounts = &group(&split, "kimi-coding").accounts;
    assert_eq!(accounts.len(), 3);
    assert!(accounts.iter().all(|a| !a.splittable));
    let now_held = current(&split, "kimi-coding").unwrap();
    assert_ne!(now_held.id, b.id);
    assert_eq!(accounts[2].id, now_held.id);
    let vault = f.vault();
    let entry = |id: &str| vault.entries.iter().find(|e| e.id == id).unwrap();
    assert_eq!(
        entry(&b.id).credential,
        text(&oauth("opaque-b", "refresh-b", now + 2 * MINUTE))
    );
    assert_eq!(
        entry(&now_held.id).credential,
        text(&oauth("opaque-c", "refresh-c", now + HOUR))
    );
    let spans = &vault.providers["kimi-coding"].activations;
    let order: Vec<&str> = spans.iter().map(|s| s.account.as_str()).collect();
    assert_eq!(order, [a.as_str(), b.id.as_str(), now_held.id.as_str()]);
    assert_eq!(spans[2].since_ms, since);
    // Looking again changes nothing: the login held is the new account's.
    assert_eq!(f.state().revision, split.revision);
    // Nothing is left to split.
    let error =
        split_account_at(&f.paths, &f.file, &NoProfiles, &b.id, &split.revision).unwrap_err();
    assert_eq!(error.code, code::ACCOUNT);
}

#[test]
fn a_timeline_is_given_to_the_split_off_account_from_when_its_login_took_over() {
    let span = |account: &str, since_ms| ActivationSpan {
        account: account.into(),
        since_ms,
    };
    let mut spans = vec![span("a", 0), span("b", 10), span("c", 20), span("b", 30)];
    reassign(&mut spans, "b", "n", 15);
    assert_eq!(
        spans,
        [
            span("a", 0),
            span("b", 10),
            span("n", 15),
            span("c", 20),
            span("n", 30)
        ]
    );
    let mut spans = vec![span("a", 0), span("b", 10)];
    reassign(&mut spans, "b", "n", 10);
    assert_eq!(spans, [span("a", 0), span("n", 10)]);
}

#[test]
fn a_login_that_tells_its_account_never_rests_on_continuity() {
    let f = fixture();
    let now = now_ms();
    let token = |user: &str, n: u32| {
        jwt(json!({
            "sub": format!("auth0|{user}"),
            "n": n,
            "https://api.openai.com/auth": {"chatgpt_user_id": user, "chatgpt_account_id": "fixture-workspace", "chatgpt_plan_type": "plus"},
            "https://api.openai.com/profile": {"email": format!("{user}@example.invalid")},
        }))
    };
    let login = |user: &str, n: u32, expires: i64| json!({"openai-codex": {"type": "oauth", "access": token(user, n), "refresh": format!("rt-{n}"), "expires": expires, "accountId": "fixture-workspace"}});
    f.write(login("alice", 1, now + 2 * MINUTE));
    let first = f.state();
    let alice = current(&first, "openai-codex").unwrap().clone();
    assert_eq!(alice.name, "alice@example.invalid");
    assert_eq!(alice.email.as_deref(), Some("alice@example.invalid"));
    assert_eq!(alice.plan.as_deref(), Some("Plus"));
    // Near its end, yet plainly another person.
    f.write(login("bob", 2, now + HOUR));
    let second = f.state();
    assert!(second.added);
    let bob = current(&second, "openai-codex").unwrap();
    assert_eq!(bob.email.as_deref(), Some("bob@example.invalid"));
    assert!(group(&second, "openai-codex")
        .accounts
        .iter()
        .all(|a| !a.splittable));
    // A renewal of alice's login, at whatever time, is alice's.
    f.write(login("alice", 3, now + HOUR));
    let third = f.state();
    assert!(!third.added);
    let held = current(&third, "openai-codex").unwrap();
    assert_eq!(held.id, alice.id);
    assert!(!held.splittable);
    let vault = f.vault();
    let entry = vault.entries.iter().find(|e| e.id == alice.id).unwrap();
    assert!(entry.credential.contains("rt-3"));
}

#[test]
fn an_anthropic_login_is_asked_about_once_and_without_an_answer_continuity_decides() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default()
        .with("t1", "a1")
        .with("t2", "a1")
        .with("t3", "a2");
    let login = |token: &str, expires: i64| json!({"anthropic": oauth(token, &format!("r-{token}"), expires)});
    f.write(login("t1", now + 2 * MINUTE));
    let first = f.state_by(&answers);
    assert_eq!(answers.asked(), 1);
    let a1 = current(&first, "anthropic").unwrap().clone();
    assert_eq!(a1.name, "a1@example.invalid");
    assert_eq!(a1.plan.as_deref(), Some("Max"));
    f.state_by(&answers);
    assert_eq!(answers.asked(), 1);
    // The renewal is the same account, on its word.
    f.write(login("t2", now + 2 * MINUTE));
    let second = f.state_by(&answers);
    assert_eq!(answers.asked(), 2);
    assert_eq!(current(&second, "anthropic").unwrap().id, a1.id);
    assert!(!current(&second, "anthropic").unwrap().splittable);
    // Near the end of t2, yet another account.
    f.write(login("t3", now + 2 * MINUTE));
    let third = f.state_by(&answers);
    assert!(third.added);
    let a2 = current(&third, "anthropic").unwrap().clone();
    assert_eq!(a2.email.as_deref(), Some("a2@example.invalid"));
    // Anthropic does not answer: the login near its end was renewed, most
    // likely, and the one before is kept.
    f.write(login("t4", now + HOUR));
    let fourth = f.state_by(&answers);
    assert_eq!(answers.asked(), 4);
    assert!(!fourth.added);
    let held = current(&fourth, "anthropic").unwrap();
    assert_eq!(held.id, a2.id);
    assert!(held.splittable);
    // A login whose access token has ended is not asked about.
    f.write(login("t5", now - MINUTE));
    f.state_by(&answers);
    assert_eq!(answers.asked(), 4);
}

#[test]
fn a_switch_asks_whose_a_new_login_is_before_it_holds_pis_lock() {
    let f = fixture();
    let now = now_ms();
    let watched = Watched {
        answers: Answers::default()
            .with("t1", "a1")
            .with("t2", "a2")
            .with("t3", "a2"),
        lock: f.lock(),
        under_lock: AtomicUsize::new(0),
    };
    let login = |token: &str| json!({"anthropic": oauth(token, &format!("r-{token}"), now + HOUR)});
    f.write(login("t1"));
    let a1 = current(&f.state_by(&watched), "anthropic")
        .unwrap()
        .id
        .clone();
    f.write(login("t2"));
    let seen = f.state_by(&watched);
    // pi renewed a2's login since the window last looked: whose it is is
    // asked once, and pi is not kept from its lock meanwhile.
    f.write(login("t3"));
    let switched =
        switch_account_with(&f.paths, &f.file, &watched, &a1, &seen.revision, quick()).unwrap();
    assert_eq!(current(&switched, "anthropic").unwrap().id, a1);
    assert_eq!(watched.answers.asked(), 3);
    assert_eq!(watched.under_lock.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anthropic_is_asked_at_its_profile_endpoint_and_a_failure_falls_back() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "http://{}/api/oauth/profile",
        listener.local_addr().unwrap()
    );
    tokio::spawn(async move {
        // The first login is asked about, and the second.
        for n in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0; 8192];
            let _ = stream.read(&mut bytes).await.unwrap();
            let (status, body) = match n {
                0 => ("200 OK", json!({"account": {"uuid": "fixture-account", "email": "a@example.invalid"}, "organization": {"uuid": "fixture-org", "organization_type": "claude_max"}}).to_string()),
                _ => ("500 Internal Server Error", "{}".to_owned()),
            };
            let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let seen = tokio::task::spawn_blocking(move || {
        let f = fixture();
        let official = identity::Official::at(&endpoint);
        let now = now_ms();
        f.write(json!({"anthropic": oauth("sk-ant-oat-1", "r1", now + 2 * MINUTE)}));
        let first = f.state_by(&official);
        f.write(json!({"anthropic": oauth("sk-ant-oat-2", "r2", now + HOUR)}));
        let second = f.state_by(&official);
        (first, second)
    })
    .await
    .unwrap();
    let account = current(&seen.0, "anthropic").unwrap();
    assert_eq!(account.email.as_deref(), Some("a@example.invalid"));
    assert_eq!(account.plan.as_deref(), Some("Max"));
    let after = current(&seen.1, "anthropic").unwrap();
    assert_eq!(after.id, account.id);
    assert!(after.splittable);
    assert_eq!(after.email.as_deref(), Some("a@example.invalid"));
}

/// When the Copilot logins below end: long after any test.
const LATER: i64 = 4_102_444_800_000;
/// Two Copilot accounts, the second signed in.
fn two_copilots(f: &Fixture) -> (String, String, PiAuthState) {
    let soon = LATER;
    f.write(json!({"github-copilot": oauth("tid=a1", "gho_a", soon)}));
    let a = current(&f.state(), "github-copilot").unwrap().id.clone();
    f.write_raw(&format!(
        "{{\r\n  \"zeta\":{{\"type\":\"api_key\",  \"key\":\"z\"}},\r\n  \"github-copilot\": {},\r\n  \"vela\": {{\"type\": \"api_key\", \"key\": \"$$v\"}}\r\n}}\r\n",
        serde_json::to_string_pretty(&oauth("tid=b1", "gho_b", soon)).unwrap()
    ));
    let state = f.state();
    let b = current(&state, "github-copilot").unwrap().id.clone();
    assert_ne!(a, b);
    (a, b, state)
}

#[test]
fn a_switch_saves_the_login_it_replaces_and_changes_no_other_byte() {
    let f = fixture();
    let (a, b, state) = two_copilots(&f);
    let soon = LATER;
    // pi renewed b's login since the window last looked.
    let renewed = oauth("tid=b2", "gho_b", soon + MINUTE);
    let before = f.raw().replace(
        &serde_json::to_string_pretty(&oauth("tid=b1", "gho_b", soon)).unwrap(),
        &text(&renewed),
    );
    f.write_raw(&before);
    let switched = f.switch(&a, &state.revision).unwrap();
    assert_eq!(current(&switched, "github-copilot").unwrap().id, a);
    let a_login = text(&oauth("tid=a1", "gho_a", soon));
    assert_eq!(f.raw(), before.replace(&text(&renewed), &a_login));
    // The login switched away from is the one pi renewed, kept here alone.
    let vault = f.vault();
    let saved = |id: &str| {
        vault
            .entries
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .credential
            .clone()
    };
    assert_eq!(saved(&b), text(&renewed));
    let spans: Vec<&str> = vault.providers["github-copilot"]
        .activations
        .iter()
        .map(|s| s.account.as_str())
        .collect();
    assert_eq!(spans, [a.as_str(), b.as_str(), a.as_str()]);
    // And back: the renewed login is the one put in.
    let back = f.switch(&b, &switched.revision).unwrap();
    assert_eq!(current(&back, "github-copilot").unwrap().id, b);
    assert_eq!(f.raw(), before);
    // The lock was let go; switching to the account held changes nothing.
    assert!(!f.lock().exists());
    assert_eq!(
        f.switch(&b, &back.revision).unwrap().revision,
        back.revision
    );
    assert_eq!(f.raw(), before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&f.paths.auth).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_login_whose_access_token_ended_is_switched_to_all_the_same() {
    let f = fixture();
    let now = now_ms();
    f.write(json!({"xai": oauth("opaque-a", "r-a", now - HOUR)}));
    let a = current(&f.state(), "xai").unwrap().id.clone();
    // Signed out, then in with another account.
    f.write(json!({}));
    f.state();
    f.write(json!({"xai": oauth("opaque-b", "r-b", now + HOUR)}));
    let state = f.state();
    let stale = group(&state, "xai")
        .accounts
        .iter()
        .find(|x| x.id == a)
        .unwrap();
    assert!(stale.stale);
    let switched = f.switch(&a, &state.revision).unwrap();
    assert_eq!(current(&switched, "xai").unwrap().id, a);
    assert!(live::holds(
        Some(f.raw().as_bytes()),
        "xai",
        &text(&oauth("opaque-a", "r-a", now - HOUR))
    ));
    // A provider without a login gets one.
    f.write(json!({"openrouter": key("k1")}));
    let k1 = current(&f.state(), "openrouter").unwrap().id.clone();
    f.write(json!({"openrouter": key("k2")}));
    f.state();
    f.write(json!({}));
    let state = f.state();
    let back = f.switch(&k1, &state.revision).unwrap();
    assert_eq!(current(&back, "openrouter").unwrap().id, k1);
    assert_eq!(
        serde_json::from_str::<Value>(&f.raw()).unwrap(),
        json!({"openrouter": key("k1")})
    );
    // And a home without the file gets one.
    fs::remove_file(&f.paths.auth).unwrap();
    let state = f.state();
    let k2 = group(&state, "openrouter")
        .accounts
        .iter()
        .find(|x| x.id != k1)
        .unwrap()
        .id
        .clone();
    f.switch(&k2, &state.revision).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&f.raw()).unwrap(),
        json!({"openrouter": key("k2")})
    );
}

#[test]
fn a_switch_waits_for_pis_lock_and_takes_it_over_only_once_long_abandoned() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    let before = f.raw();
    let lock = f.lock();
    fs::create_dir(&lock).unwrap();
    let error = f.switch(&a, &state.revision).unwrap_err();
    assert_eq!(error.code, code::BUSY);
    assert_eq!(f.raw(), before);
    assert!(lock.is_dir());
    // Past what pi allows itself, but not by the margin.
    crate::locks::touch(&lock, SystemTime::now() - Duration::from_secs(35)).unwrap();
    assert_eq!(f.switch(&a, &state.revision).unwrap_err().code, code::BUSY);
    assert_eq!(f.raw(), before);
    crate::locks::touch(&lock, SystemTime::now() - Duration::from_secs(45)).unwrap();
    let switched = f.switch(&a, &state.revision).unwrap();
    assert_eq!(current(&switched, "github-copilot").unwrap().id, a);
    assert!(!lock.exists());
}

type OnRead<'a> = Box<dyn Fn() + Send + Sync + 'a>;
type OnWrite<'a> = Box<dyn Fn(&[u8], &str) -> Result<()> + Send + Sync + 'a>;
/// Does to the file what another program might, around the switch's reads
/// and its first write; a write after that goes through.
struct Meddling<'a> {
    file: &'a live::File,
    reads: AtomicUsize,
    writes: AtomicUsize,
    on_read: Option<(usize, OnRead<'a>)>,
    on_write: OnWrite<'a>,
}
impl AuthFile for Meddling<'_> {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        let n = self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some((at, act)) = &self.on_read {
            if *at == n {
                act();
            }
        }
        self.file.read()
    }
    fn write(&self, bytes: &[u8], expected: &str) -> Result<()> {
        if self.writes.fetch_add(1, Ordering::SeqCst) == 0 {
            (self.on_write)(bytes, expected)
        } else {
            self.file.write(bytes, expected)
        }
    }
    fn stamp(&self) -> Result<String> {
        self.file.stamp()
    }
}
impl<'a> Meddling<'a> {
    fn new(f: &'a Fixture) -> Self {
        Self {
            file: &f.file,
            reads: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            on_read: None,
            on_write: Box::new(|bytes, expected| f.file.write(bytes, expected)),
        }
    }
}

#[test]
fn a_change_made_before_the_lock_or_past_it_is_never_written_over() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    // pi signed another account in after the window last looked: the
    // switch reads it under the lock, saves it and stops.
    f.write(json!({"github-copilot": oauth("tid=c1", "gho_c", now_ms() + HOUR)}));
    let signed_in = f.raw();
    let error = f.switch(&a, &state.revision).unwrap_err();
    assert_eq!(error.code, code::CONFLICT);
    assert_eq!(f.raw(), signed_in);
    let after = f.state();
    assert_eq!(group(&after, "github-copilot").accounts.len(), 3);
    // Something that ignores the lock writes between the read and the
    // write: the write finds it and leaves it.
    let meddling = Meddling {
        on_write: Box::new(|bytes, expected| {
            fs::write(
                &f.paths.auth,
                json!({"github-copilot": oauth("tid=d1", "gho_d", now_ms() + HOUR)}).to_string(),
            )
            .unwrap();
            f.file.write(bytes, expected)
        }),
        ..Meddling::new(&f)
    };
    let error = f
        .switch_through(&meddling, &a, &after.revision, quick())
        .unwrap_err();
    assert_eq!(error.code, code::CONFLICT);
    assert!(f.raw().contains("gho_d"));
    // That login was saved like any other.
    assert_eq!(group(&f.state(), "github-copilot").accounts.len(), 4);
}

#[test]
fn a_lock_taken_over_while_the_switch_holds_it_is_not_written_under() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    let before = f.raw();
    let lock = f.lock();
    let taken = lock.clone();
    let meddling = Meddling {
        // The read under the lock, after the one before it is taken.
        on_read: Some((
            1,
            Box::new(move || {
                fs::remove_dir(&taken).unwrap();
                fs::create_dir(&taken).unwrap();
                crate::locks::touch(&taken, SystemTime::now() + Duration::from_secs(5)).unwrap();
            }),
        )),
        ..Meddling::new(&f)
    };
    let error = f
        .switch_through(&meddling, &a, &state.revision, quick())
        .unwrap_err();
    assert_eq!(error.code, code::BUSY);
    assert_eq!(f.raw(), before);
    // Theirs, and left to them.
    assert!(lock.is_dir());
}

#[test]
fn pis_lock_is_marked_while_its_file_takes_its_time() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    let lock = f.lock();
    let marked = AtomicUsize::new(0);
    let watch = || {
        let mark = || fs::metadata(&lock).unwrap().modified().unwrap();
        let first = mark();
        // A beat or two; given up on after ten seconds.
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
            if mark() != first {
                marked.fetch_add(1, Ordering::SeqCst);
                return;
            }
        }
    };
    let meddling = Meddling {
        // The read under the lock, after the one before it is taken.
        on_read: Some((1, Box::new(watch))),
        on_write: Box::new(|bytes, expected| {
            watch();
            f.file.write(bytes, expected)
        }),
        ..Meddling::new(&f)
    };
    let switched = f
        .switch_through(&meddling, &a, &state.revision, quick())
        .unwrap();
    assert_eq!(marked.load(Ordering::SeqCst), 2);
    assert_eq!(current(&switched, "github-copilot").unwrap().id, a);
    assert!(!lock.exists());
}

#[test]
fn a_write_that_fails_puts_nothing_back_under_a_lock_someone_else_took() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    let before = f.raw();
    let lock = f.lock();
    let meddling = Meddling {
        on_write: Box::new(|bytes, expected| {
            f.file.write(bytes, expected)?;
            fs::remove_dir(&lock).unwrap();
            fs::create_dir(&lock).unwrap();
            crate::locks::touch(&lock, SystemTime::now() + Duration::from_secs(5)).unwrap();
            Err(AppError::new(code::IO, "fixture write failed"))
        }),
        ..Meddling::new(&f)
    };
    let error = f
        .switch_through(&meddling, &a, &state.revision, quick())
        .unwrap_err();
    assert!(
        error.message.contains("回滚残留未恢复"),
        "{}",
        error.message
    );
    assert_ne!(f.raw(), before);
    assert!(live::holds(
        Some(f.raw().as_bytes()),
        "github-copilot",
        &f.vault().entries[f.vault().index_of(&a).unwrap()].credential
    ));
    // Theirs, and left to them.
    assert!(lock.is_dir());
}

#[test]
fn a_write_that_fails_is_taken_back_unless_someone_elses_login_is_there() {
    let f = fixture();
    let (a, _, state) = two_copilots(&f);
    let before = f.raw();
    let failed = || AppError::new(code::IO, "fixture write failed");
    // The write went through and failed after; then one that left half a
    // file behind.
    let fx = &f;
    for leave in [None, Some("{\"github-copilot\": {\"type\": \"oau")] {
        let meddling = Meddling {
            on_write: Box::new(move |bytes, expected| {
                match leave {
                    None => fx.file.write(bytes, expected)?,
                    Some(half) => fs::write(&fx.paths.auth, half).unwrap(),
                }
                Err(failed())
            }),
            ..Meddling::new(&f)
        };
        let error = f
            .switch_through(&meddling, &a, &state.revision, quick())
            .unwrap_err();
        assert_eq!(error.message, "fixture write failed");
        assert_eq!(f.raw(), before);
        assert!(!f.lock().exists());
    }
    // A write that reads back as something else than what it wrote.
    let meddling = Meddling {
        on_write: Box::new(|bytes, expected| {
            f.file.write(bytes, expected)?;
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            fs::write(&f.paths.auth, text.replace("tid=a1", "tid=x")).unwrap();
            Ok(())
        }),
        ..Meddling::new(&f)
    };
    let error = f
        .switch_through(&meddling, &a, &state.revision, quick())
        .unwrap_err();
    assert!(error.message.contains("校验失败"), "{}", error.message);
    // What is there is neither the file before nor what was written: some
    // other program's, left as it is.
    assert!(f.raw().contains("tid=x"));
    f.write_raw(&before);
    let other = json!({"github-copilot": oauth("tid=e1", "gho_e", 1)}).to_string();
    let meddling = Meddling {
        on_write: Box::new(|_, _| {
            fs::write(&f.paths.auth, &other).unwrap();
            Err(failed())
        }),
        ..Meddling::new(&f)
    };
    let error = f
        .switch_through(&meddling, &a, &state.revision, quick())
        .unwrap_err();
    assert!(
        error.message.contains("回滚残留未恢复"),
        "{}",
        error.message
    );
    assert_eq!(f.raw(), other);
}

#[test]
fn an_account_is_renamed_and_one_not_held_deleted_for_good() {
    let f = fixture();
    f.write(json!({"openrouter": key("k1")}));
    let k1 = current(&f.state(), "openrouter").unwrap().id.clone();
    f.write(json!({"openrouter": key("k2")}));
    let state = f.state();
    let k2 = current(&state, "openrouter").unwrap().id.clone();
    let rename = |id: &str, name: &str, revision: &str| {
        rename_account_at(&f.paths, &f.file, &NoProfiles, (id, name), revision)
    };
    assert_eq!(
        rename(&k1, " ", &state.revision).unwrap_err().code,
        code::NAME
    );
    assert_eq!(rename(&k1, "x", "stale").unwrap_err().code, code::CONFLICT);
    let renamed = rename(&k1, " 主账号 ", &state.revision).unwrap();
    assert_eq!(named(&renamed, "openrouter", "主账号").id, k1);
    let delete =
        |id: &str, revision: &str| delete_account_at(&f.paths, &f.file, &NoProfiles, id, revision);
    assert_eq!(
        delete(&k2, &renamed.revision).unwrap_err().code,
        code::CONFLICT
    );
    let deleted = delete(&k1, &renamed.revision).unwrap();
    assert_eq!(group(&deleted, "openrouter").accounts.len(), 1);
    // pi still holding the deleted key does not bring it back.
    f.write(json!({"openrouter": key("k1")}));
    let held = f.state();
    assert!(!held.added);
    let openrouter = group(&held, "openrouter");
    assert!(openrouter.login_present);
    assert_eq!(openrouter.accounts.len(), 1);
    assert!(current(&held, "openrouter").is_none());
}

#[test]
fn accounts_go_out_with_their_logins_and_come_in_whole_or_not_at_all() {
    let f = fixture();
    let soon = now_ms() + HOUR;
    f.write(json!({"openrouter": key("k1"), "kimi-coding": oauth("opaque-a", "r-a", soon), "azure": {"type": "api_key", "env": {"AZURE_FIXTURE": "1"}}}));
    let state = f.state();
    let ids: Vec<String> = state
        .groups
        .iter()
        .flat_map(|g| g.accounts.iter().map(|a| a.id.clone()))
        .collect();
    let export = |ids: &[String], revision: &str| {
        export_accounts_document(&f.paths, &f.file, &NoProfiles, revision, ids)
    };
    assert_eq!(
        export(&[], &state.revision).unwrap_err().code,
        code::ACCOUNT
    );
    assert_eq!(
        export(&["gone".into()], &state.revision).unwrap_err().code,
        code::ACCOUNT
    );
    assert_eq!(export(&ids, "stale").unwrap_err().code, code::CONFLICT);
    let document = export(&ids, &state.revision).unwrap();
    assert_eq!(document["schema"], EXCHANGE_SCHEMA);
    assert_eq!(document["accounts"].as_array().unwrap().len(), 3);
    // Written as a file of the user's alone.
    let out = f._dir.path().join("exported.json");
    assert_eq!(EXCHANGE.write(document.clone(), &out).unwrap(), 3);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(EXCHANGE.read(&out).unwrap(), document);

    let other = fixture();
    let import = |document: Value| {
        let revision = other.state().revision;
        import_accounts_document(&other.paths, &other.file, &NoProfiles, &revision, document)
    };
    let imported = import(document.clone()).unwrap();
    assert_eq!(
        (imported.added, imported.updated, imported.skipped),
        (3, 0, 0)
    );
    assert!(imported.state.groups.iter().all(|g| !g.login_present));
    assert_eq!(
        named(&imported.state, "kimi-coding", "Kimi For Coding 1").kind,
        PiCredentialKind::Oauth
    );
    let again = import(document.clone()).unwrap();
    assert_eq!((again.added, again.updated, again.skipped), (0, 0, 3));
    // A later login of an account takes the place of the saved one.
    let mut later = document.clone();
    later["accounts"] = json!([{"provider": "azure", "name": "", "credential": {"type": "api_key", "env": {"AZURE_FIXTURE": "2"}}}]);
    let env = import(later).unwrap();
    // Values for the environment alone are one account for the provider.
    assert_eq!((env.added, env.skipped), (0, 1));
    assert_eq!(group(&env.state, "azure").accounts.len(), 1);

    let refused = |accounts: Value| {
        let mut document = document.clone();
        document["accounts"] = accounts;
        import(document).unwrap_err()
    };
    let command = refused(json!([
        {"provider": "openrouter", "name": "ok", "credential": key("k9")},
        {"provider": "deepseek", "name": "x", "credential": key("!security find-generic-password -w")},
    ]));
    assert_eq!(command.code, code::IMPORT);
    assert!(command.message.contains("!"));
    assert_eq!(
        refused(json!([{"provider": "deepseek", "name": "x", "credential": key("  !cmd")}])).code,
        code::IMPORT
    );
    assert_eq!(refused(json!([{"provider": "xai", "name": "x", "credential": {"type": "oauth", "access": "a"}}])).code, code::IMPORT);
    assert_eq!(
        refused(json!([{"provider": "vela", "name": "x", "credential": key("k")}])).code,
        code::IMPORT
    );
    assert_eq!(
        refused(json!([{"provider": "", "name": "x", "credential": key("k")}])).code,
        code::IMPORT
    );
    // Nothing of a refused document was taken in.
    assert!(other
        .state()
        .groups
        .iter()
        .all(|g| g.provider != "deepseek"));
    assert_eq!(group(&other.state(), "openrouter").accounts.len(), 1);
    let mut newer = document.clone();
    newer["version"] = json!(2);
    assert!(import(newer).unwrap_err().message.contains("版本较新"));
    let mut foreign = document;
    foreign["schema"] = json!("vela-claude-accounts");
    assert_eq!(import(foreign).unwrap_err().code, code::IMPORT);
}

#[test]
fn an_imported_account_signed_in_here_or_older_is_left_alone() {
    let f = fixture();
    let now = now_ms();
    let token = |n: u32| jwt(json!({"iss": "https://auth.example.invalid", "sub": "u1", "n": n}));
    f.write(json!({"meta": oauth(&token(1), "r1", now + HOUR)}));
    let state = f.state();
    let document = |n: u32, expires: i64| json!({"schema": EXCHANGE_SCHEMA, "version": 1, "accounts": [{"provider": "meta", "name": "导入", "credential": oauth(&token(n), "r", expires)}]});
    let import = |document: Value, revision: &str| {
        import_accounts_document(&f.paths, &f.file, &NoProfiles, revision, document)
    };
    let held = import(document(2, now + 2 * HOUR), &state.revision).unwrap();
    assert_eq!((held.added, held.updated, held.skipped), (0, 0, 1));
    // Signed out, the saved login gives way to a later one only.
    f.write(json!({}));
    let out = f.state();
    let older = import(document(3, now), &out.revision).unwrap();
    assert_eq!((older.added, older.updated, older.skipped), (0, 0, 1));
    let newer = import(document(4, now + 2 * HOUR), &older.state.revision).unwrap();
    assert_eq!((newer.added, newer.updated), (0, 1));
    assert!(f.vault().entries[0].credential.contains(&token(4)));
    // The name it had here stays.
    assert_eq!(group(&newer.state, "meta").accounts[0].name, "Meta 1");
}

#[test]
fn the_poll_reads_only_what_changed_and_tells_of_a_new_login() {
    let f = fixture();
    let mut stamp = None;
    let poll =
        |stamp: &mut Option<String>| poll_state(&f.paths, &f.file, &NoProfiles, stamp).unwrap();
    // Nothing at all.
    assert!(poll(&mut stamp).is_some());
    assert!(poll(&mut stamp).is_none());
    f.write(json!({"openrouter": key("k1")}));
    let added = poll(&mut stamp).unwrap();
    assert!(added.added);
    assert!(poll(&mut stamp).is_none());
    // A file caught half written is read again next round.
    f.write_raw("{\"openrouter\": ");
    assert!(poll(&mut stamp).unwrap().unreadable);
    assert!(poll(&mut stamp).unwrap().unreadable);
    f.write(json!({"openrouter": key("k1")}));
    let back = poll(&mut stamp).unwrap();
    assert!(!back.added && !back.unreadable);
    assert!(poll(&mut stamp).is_none());
}

#[test]
fn a_newer_vault_is_not_read_and_a_broken_one_is_kept() {
    let f = fixture();
    fs::create_dir_all(&f.paths.data_dir).unwrap();
    fs::write(f.paths.vault_file(), json!({"schema": 2}).to_string()).unwrap();
    let error = with_lock(|| state_at(&f.paths, &f.file, &NoProfiles)).unwrap_err();
    assert_eq!(error.code, code::STORE_VERSION);
    fs::write(f.paths.vault_file(), "{").unwrap();
    let error = with_lock(|| state_at(&f.paths, &f.file, &NoProfiles)).unwrap_err();
    assert_eq!(error.code, code::STORE);
    assert_eq!(fs::read(f.paths.vault_file()).unwrap(), b"{");
}

const GOOGLE: &str = identity::GOOGLE;
fn google(access: &str, refresh: &str, expires: i64) -> Value {
    json!({"google-ai-ultra": oauth(access, refresh, expires)})
}
fn entry_of(f: &Fixture, id: &str) -> StoredEntry {
    f.vault()
        .entries
        .into_iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("no entry {id}"))
}
fn sign_in_key(access: &str, refresh: &str, expires: i64) -> String {
    let login = Credential::parse(oauth(access, refresh, expires)).unwrap();
    identity::sign_in_key(GOOGLE, &login).unwrap()
}

#[test]
fn a_google_login_is_asked_of_google_once_and_one_account_holds_every_sign_in_of_it() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default()
        .with_google("ya29.a1", "fixture-alice")
        .with_google("ya29.a3", "fixture-alice")
        .with_google("ya29.b1", "fixture-bob");
    // A new sign-in: Google is asked once, and names the account.
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let first = f.state_by(&answers);
    assert!(first.added);
    assert_eq!(answers.asked_google(), 1);
    let alice = current(&first, GOOGLE).unwrap().clone();
    assert_eq!(alice.name, "fixture-alice@example.invalid");
    assert_eq!(
        alice.email.as_deref(),
        Some("fixture-alice@example.invalid")
    );
    assert_eq!(alice.plan, None);
    assert!(!alice.stale);
    let ends = alice.sign_in_ends_at.unwrap();
    assert!((now..=now_ms()).contains(&(ends - identity::GOOGLE_SIGN_IN)));
    assert_eq!(
        entry_of(&f, &alice.id).identity,
        Some(identity::google_key("fixture-alice"))
    );
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    // pi renews it: the same sign-in, and nobody is asked.
    f.write(google("ya29.a2", "1//a", now + 2 * HOUR));
    let renewed = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    let held = current(&renewed, GOOGLE).unwrap();
    assert_eq!(held.id, alice.id);
    assert!(!held.splittable && !renewed.added);
    assert_eq!(held.sign_in_ends_at, Some(ends));
    // Signed in again, a week on: another sign-in of the same account.
    f.write(google("ya29.a3", "1//a-again", now + 3 * HOUR));
    let again = f.state_by(&answers);
    assert!(!again.added);
    assert_eq!(answers.asked_google(), 2);
    assert_eq!(group(&again, GOOGLE).accounts.len(), 1);
    let held = current(&again, GOOGLE).unwrap();
    assert_eq!(held.id, alice.id);
    assert!(!held.splittable);
    assert!(held.sign_in_ends_at.unwrap() >= ends);
    assert!(entry_of(&f, &alice.id).credential.contains("1//a-again"));
    // Another account is another account.
    f.write(google("ya29.b1", "1//b", now + HOUR));
    let other = f.state_by(&answers);
    assert!(other.added);
    assert_eq!(answers.asked_google(), 3);
    let bob = current(&other, GOOGLE).unwrap();
    assert_ne!(bob.id, alice.id);
    assert_eq!(bob.email.as_deref(), Some("fixture-bob@example.invalid"));
    assert_eq!(group(&other, GOOGLE).accounts.len(), 2);
    // A login whose access token has ended is not asked about, and is
    // known by its sign-in alone.
    f.write(google("ya29.c1", "1//c", now - MINUTE));
    let ended = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 3);
    let unknown = current(&ended, GOOGLE).unwrap();
    assert_eq!(unknown.name, "Google AI Ultra plan 1");
    assert!(unknown.stale && unknown.email.is_none());
    assert!(unknown.sign_in_ends_at.is_some());
    // No token reaches a window.
    let told = serde_json::to_string(&ended).unwrap();
    assert!(!told.contains("ya29.") && !told.contains("1//"));
    // Other providers' accounts tell no end of a sign-in, and keep none.
    f.write(
        json!({"openrouter": key("k1"), "google-ai-ultra": oauth("ya29.c1", "1//c", now - MINUTE)}),
    );
    let keyed = f.state_by(&answers);
    assert_eq!(current(&keyed, "openrouter").unwrap().sign_in_ends_at, None);
    let vault = String::from_utf8(f.vault_bytes()).unwrap();
    let saved: Value = serde_json::from_str(&vault).unwrap();
    let openrouter = saved["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["provider"] == "openrouter")
        .unwrap();
    assert!(openrouter.get("signedInAt").is_none() && openrouter.get("asked").is_none());
}

#[test]
fn a_failed_ask_falls_back_to_the_sign_in_and_the_next_login_of_it_is_asked_about() {
    let f = fixture();
    let now = now_ms();
    // Google does not answer for the first login.
    let answers = Answers::default().with_google("ya29.2", "fixture-alice");
    f.write(google("ya29.1", "1//a", now + HOUR));
    let first = f.state_by(&answers);
    assert!(first.added);
    assert_eq!(answers.asked_google(), 1);
    let account = current(&first, GOOGLE).unwrap().clone();
    assert_eq!(account.name, "Google AI Ultra plan 1");
    assert_eq!(account.email, None);
    assert_eq!(
        entry_of(&f, &account.id).identity,
        Some(sign_in_key("ya29.1", "1//a", now + HOUR))
    );
    // The same login is not asked about again, by the poll or a window.
    let mut stamp = None;
    poll_state(&f.paths, &f.file, &answers, &mut stamp).unwrap();
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    // pi renews it: the next login of the sign-in is asked about, and tells.
    f.write(google("ya29.2", "1//a", now + 2 * HOUR));
    let second = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 2);
    assert!(!second.added);
    let held = current(&second, GOOGLE).unwrap();
    assert_eq!(held.id, account.id);
    assert_eq!(held.name, "fixture-alice@example.invalid");
    assert_eq!(held.sign_in_ends_at, account.sign_in_ends_at);
    assert_eq!(
        entry_of(&f, &account.id).identity,
        Some(identity::google_key("fixture-alice"))
    );
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 2);
}

/// Alice signs in, is named `主账号`, signs in again while Google does not
/// answer, and pi renews that sign-in once Google does: answers her account
/// as it is after, and the account the sign-in was kept as meanwhile.
fn sign_in_again_unanswered(f: &Fixture, answers: &Answers, now: i64) -> (String, PiAccountItem) {
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let first = f.state_by(answers);
    let alice = current(&first, GOOGLE).unwrap().id.clone();
    rename_account_at(
        &f.paths,
        &f.file,
        answers,
        (&alice, "主账号"),
        &first.revision,
    )
    .unwrap();
    // Google does not answer for the new sign-in: an account of its own.
    f.write(google("ya29.a2", "1//a-again", now + 2 * HOUR));
    let apart = f.state_by(answers);
    assert!(apart.added);
    let interim = current(&apart, GOOGLE).unwrap().clone();
    assert_ne!(interim.id, alice);
    assert!(interim.name.starts_with("Google AI Ultra plan "));
    // pi renews it, and Google tells it is alice's.
    f.write(google("ya29.a3", "1//a-again", now + 3 * HOUR));
    (alice, interim)
}

#[test]
fn a_sign_in_google_told_late_is_folded_into_the_account_it_told_of_before() {
    let f = fixture();
    let now = now_ms();
    // An account an earlier version saved by its sign-in alone, whose
    // login ended long ago: Google never told whose it is, and it stays.
    let ended = now - 9 * 24 * HOUR;
    fs::create_dir_all(&f.paths.data_dir).unwrap();
    fs::write(
        f.paths.vault_file(),
        json!({
            "schema": 1,
            "entries": [{"id": "fixture-legacy", "provider": "google-ai-ultra", "name": "Google AI Ultra plan 1", "identity": sign_in_key("ya29.old", "1//old", ended), "credential": text(&oauth("ya29.old", "1//old", ended)), "updatedAt": 1}],
        })
        .to_string(),
    )
    .unwrap();
    let answers = Answers::default()
        .with_google("ya29.a1", "fixture-alice")
        .with_google("ya29.a3", "fixture-alice");
    let (alice, interim) = sign_in_again_unanswered(&f, &answers, now);
    assert_eq!(interim.name, "Google AI Ultra plan 2");
    assert_eq!(answers.asked_google(), 2);
    let folded = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 3);
    assert!(!folded.added);
    assert_eq!(group(&folded, GOOGLE).accounts.len(), 2);
    // The account keeps its name and takes the newer login, with when its
    // sign-in was first seen; pi holding it is the account's.
    let held = current(&folded, GOOGLE).unwrap();
    assert_eq!(held.id, alice);
    assert_eq!(held.name, "主账号");
    assert_eq!(held.email.as_deref(), Some("fixture-alice@example.invalid"));
    assert_eq!(held.sign_in_ends_at, interim.sign_in_ends_at);
    let entry = entry_of(&f, &alice);
    assert_eq!(
        entry.credential,
        text(&oauth("ya29.a3", "1//a-again", now + 3 * HOUR))
    );
    assert_eq!(entry.identity, Some(identity::google_key("fixture-alice")));
    assert!(entry.named);
    // What the timeline gave the sign-in is the account's, for usage too.
    let vault = f.vault();
    let book = &vault.providers[GOOGLE];
    assert_eq!(book.active.as_deref(), Some(alice.as_str()));
    assert_eq!(book.activations.len(), 1);
    assert_eq!(book.activations[0].account, alice);
    // The account the sign-in was kept as meanwhile is gone; the one an
    // earlier version kept by its sign-in alone is left as it was.
    assert!(vault.entries.iter().all(|e| e.id != interim.id));
    assert_eq!(
        entry_of(&f, "fixture-legacy").identity,
        Some(sign_in_key("ya29.old", "1//old", ended))
    );
    // Nothing more is asked, nor changed.
    let saved = f.vault_bytes();
    let mut stamp = None;
    poll_state(&f.paths, &f.file, &answers, &mut stamp).unwrap();
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 3);
    assert_eq!(f.vault_bytes(), saved);
}

#[test]
fn a_folded_google_account_is_switched_to_and_exchanged_as_one() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default()
        .with_google("ya29.a1", "fixture-alice")
        .with_google("ya29.a3", "fixture-alice")
        .with_google("ya29.b1", "fixture-bob");
    let (alice, _) = sign_in_again_unanswered(&f, &answers, now);
    f.state_by(&answers);
    f.write(google("ya29.b1", "1//b", now + HOUR));
    let state = f.state_by(&answers);
    assert_eq!(group(&state, GOOGLE).accounts.len(), 2);
    // Switched to, pi holds the login the account took in.
    let switched = f.switch(&alice, &state.revision).unwrap();
    assert_eq!(current(&switched, GOOGLE).unwrap().id, alice);
    let held: Value = serde_json::from_str(&f.raw()).unwrap();
    assert_eq!(
        held["google-ai-ultra"],
        oauth("ya29.a3", "1//a-again", now + 3 * HOUR)
    );
    let bob = named(&switched, GOOGLE, "fixture-bob@example.invalid")
        .id
        .clone();
    let back = f.switch(&bob, &switched.revision).unwrap();
    assert_eq!(current(&back, GOOGLE).unwrap().id, bob);
    // It goes out and comes in as one account, by its name.
    let document = export_accounts_document(
        &f.paths,
        &f.file,
        &answers,
        &back.revision,
        std::slice::from_ref(&alice),
    )
    .unwrap();
    assert_eq!(document["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(document["accounts"][0]["name"], "主账号");
    let other = fixture();
    let imported = import_accounts_document(
        &other.paths,
        &other.file,
        &NoProfiles,
        &other.state().revision,
        document.clone(),
    )
    .unwrap();
    assert_eq!(imported.added, 1);
    let copy = &group(&imported.state, GOOGLE).accounts[0];
    assert_eq!(copy.name, "主账号");
    assert_eq!(copy.email.as_deref(), Some("fixture-alice@example.invalid"));
    let home = import_accounts_document(&f.paths, &f.file, &answers, &f.state().revision, document)
        .unwrap();
    assert_eq!((home.added, home.updated, home.skipped), (0, 0, 1));
}

#[test]
fn a_sign_in_google_tells_is_another_account_stays_one_of_its_own() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default()
        .with_google("ya29.a1", "fixture-alice")
        .with_google("ya29.b2", "fixture-bob");
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let alice = current(&f.state_by(&answers), GOOGLE).unwrap().id.clone();
    f.write(google("ya29.b1", "1//b", now + 2 * HOUR));
    let apart = current(&f.state_by(&answers), GOOGLE).unwrap().id.clone();
    f.write(google("ya29.b2", "1//b", now + 3 * HOUR));
    let state = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 3);
    let accounts = &group(&state, GOOGLE).accounts;
    assert_eq!(accounts.len(), 2);
    let bob = current(&state, GOOGLE).unwrap();
    assert_eq!(bob.id, apart);
    assert_eq!(bob.name, "fixture-bob@example.invalid");
    assert_eq!(
        entry_of(&f, &alice).identity,
        Some(identity::google_key("fixture-alice"))
    );
    assert_eq!(
        entry_of(&f, &apart).identity,
        Some(identity::google_key("fixture-bob"))
    );
}

#[test]
fn an_account_saved_before_google_was_asked_takes_its_address_once_pi_renews_its_login() {
    let f = fixture();
    let now = now_ms();
    let seen = now - 2 * 24 * HOUR;
    // As the version before left it: the account goes by its sign-in, is
    // named by number, and only the timeline tells when it was first seen.
    let saved = oauth("ya29.old", "1//a", now - 37 * HOUR);
    let renamed = oauth("ya29.named", "1//n", now + 2 * HOUR);
    fs::create_dir_all(&f.paths.data_dir).unwrap();
    fs::write(
        f.paths.vault_file(),
        json!({
            "schema": 1,
            "entries": [
                {"id": "fixture-ultra", "provider": "google-ai-ultra", "name": "Google AI Ultra plan 1", "identity": sign_in_key("ya29.old", "1//a", now - 37 * HOUR), "credential": text(&saved), "updatedAt": 1},
                {"id": "fixture-named", "provider": "google-ai-ultra", "name": "主账号", "named": true, "identity": sign_in_key("ya29.named", "1//n", now + 2 * HOUR), "credential": text(&renamed), "updatedAt": 1},
            ],
            "providers": {"google-ai-ultra": {"active": "fixture-ultra", "activations": [{"account": "fixture-ultra", "sinceMs": seen}]}},
        })
        .to_string(),
    )
    .unwrap();
    let answers = Answers::default()
        .with_google("ya29.new", "fixture-alice")
        .with_google("ya29.held", "fixture-nora");
    // pi still holds the login whose access token ended: nobody is asked.
    f.write(json!({"google-ai-ultra": saved}));
    let first = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 0);
    assert!(!first.added);
    let held = current(&first, GOOGLE).unwrap().clone();
    assert_eq!(
        (held.id.as_str(), held.name.as_str()),
        ("fixture-ultra", "Google AI Ultra plan 1")
    );
    assert!(held.stale);
    // From the timeline, the nearest Vela knows; an account never held
    // tells nothing.
    assert_eq!(held.sign_in_ends_at, Some(seen + identity::GOOGLE_SIGN_IN));
    assert_eq!(named(&first, GOOGLE, "主账号").sign_in_ends_at, None);
    // pi renews it: Google is asked once, and the account is known by it.
    f.write(google("ya29.new", "1//a", now + HOUR));
    let renewed = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    assert!(!renewed.added);
    let held = current(&renewed, GOOGLE).unwrap();
    assert_eq!(held.id, "fixture-ultra");
    assert_eq!(held.name, "fixture-alice@example.invalid");
    assert!(!held.stale);
    assert_eq!(held.sign_in_ends_at, Some(seen + identity::GOOGLE_SIGN_IN));
    assert_eq!(
        entry_of(&f, "fixture-ultra").identity,
        Some(identity::google_key("fixture-alice"))
    );
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    // A login of a saved sign-in that ends sooner than the saved one is
    // asked about all the same, and the newer login stays; a name somebody
    // gave stays too.
    f.write(google("ya29.held", "1//n", now + HOUR));
    let other = f.state_by(&answers);
    assert_eq!(answers.asked_google(), 2);
    let nora = current(&other, GOOGLE).unwrap();
    assert_eq!(nora.id, "fixture-named");
    assert_eq!(nora.name, "主账号");
    assert_eq!(nora.email.as_deref(), Some("fixture-nora@example.invalid"));
    let entry = entry_of(&f, "fixture-named");
    assert_eq!(entry.credential, text(&renamed));
    assert_eq!(entry.identity, Some(identity::google_key("fixture-nora")));
    // Held as saved now: nothing more to ask.
    f.write(json!({"google-ai-ultra": renamed}));
    f.state_by(&answers);
    assert_eq!(answers.asked_google(), 2);
}

#[test]
fn a_saved_google_login_held_as_it_is_is_asked_about_once() {
    let f = fixture();
    let now = now_ms();
    let login = oauth("ya29.fresh", "1//a", now + HOUR);
    fs::create_dir_all(&f.paths.data_dir).unwrap();
    fs::write(
        f.paths.vault_file(),
        json!({
            "schema": 1,
            "entries": [{"id": "fixture-ultra", "provider": "google-ai-ultra", "name": "Google AI Ultra plan 1", "identity": sign_in_key("ya29.fresh", "1//a", now + HOUR), "credential": text(&login), "updatedAt": 1}],
            "providers": {"google-ai-ultra": {"active": "fixture-ultra", "activations": [{"account": "fixture-ultra", "sinceMs": now - HOUR}]}},
        })
        .to_string(),
    )
    .unwrap();
    f.write(json!({"google-ai-ultra": login}));
    // Google does not answer: asked once for this login, whoever looks.
    f.state_by(&NoProfiles);
    let silent = Answers::default();
    f.state_by(&silent);
    let mut stamp = None;
    poll_state(&f.paths, &f.file, &silent, &mut stamp).unwrap();
    assert_eq!(silent.asked_google(), 0);
    let entry = entry_of(&f, "fixture-ultra");
    assert!(entry.asked.is_some());
    assert_eq!(entry.email, None);
    // A vault where it was not asked about yet asks once, and learns.
    let g = fixture();
    fs::create_dir_all(&g.paths.data_dir).unwrap();
    fs::write(
        g.paths.vault_file(),
        json!({
            "schema": 1,
            "entries": [{"id": "fixture-ultra", "provider": "google-ai-ultra", "name": "Google AI Ultra plan 1", "identity": sign_in_key("ya29.fresh", "1//a", now + HOUR), "credential": text(&login), "updatedAt": 1}],
        })
        .to_string(),
    )
    .unwrap();
    g.write(json!({"google-ai-ultra": login}));
    let answers = Answers::default().with_google("ya29.fresh", "fixture-alice");
    let state = g.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
    let held = current(&state, GOOGLE).unwrap();
    assert_eq!(held.name, "fixture-alice@example.invalid");
    g.state_by(&answers);
    assert_eq!(answers.asked_google(), 1);
}

#[test]
fn a_deleted_google_login_stays_deleted_and_a_newer_saved_one_is_not_written_over() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default()
        .with_google("ya29.a1", "fixture-alice")
        .with_google("ya29.b1", "fixture-bob");
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let alice = current(&f.state_by(&answers), GOOGLE).unwrap().id.clone();
    f.write(google("ya29.b1", "1//b", now + 2 * HOUR));
    let state = f.state_by(&answers);
    let bob = current(&state, GOOGLE).unwrap().id.clone();
    let deleted = delete_account_at(&f.paths, &f.file, &answers, &alice, &state.revision).unwrap();
    assert_eq!(group(&deleted, GOOGLE).accounts.len(), 1);
    // pi holding the deleted login does not bring it back, nor ask.
    let asked = answers.asked_google();
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let held = f.state_by(&answers);
    assert!(!held.added);
    assert_eq!(group(&held, GOOGLE).accounts.len(), 1);
    assert!(current(&held, GOOGLE).is_none());
    assert_eq!(answers.asked_google(), asked);
    // A login of bob's sign-in that ends sooner than the saved one leaves
    // the saved one as it is, and nobody is asked.
    f.write(google("ya29.b0", "1//b", now + HOUR));
    let older = f.state_by(&answers);
    assert_eq!(current(&older, GOOGLE).unwrap().id, bob);
    assert_eq!(
        entry_of(&f, &bob).credential,
        text(&oauth("ya29.b1", "1//b", now + 2 * HOUR))
    );
    assert_eq!(answers.asked_google(), asked);
}

#[test]
fn a_renewed_google_login_is_its_accounts_before_the_accounts_are_looked_at_again() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default().with_google("ya29.a1", "fixture-alice");
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let alice = current(&f.state_by(&answers), GOOGLE).unwrap().clone();
    let renewed = Credential::parse(oauth("ya29.a2", "1//a", now + 2 * HOUR)).unwrap();
    assert_eq!(
        holder(&f.paths.data_dir, GOOGLE, &renewed),
        Some((alice.id.clone(), alice.name.clone()))
    );
    // Another sign-in is no account's until it is looked at.
    let other = Credential::parse(oauth("ya29.b1", "1//b", now + HOUR)).unwrap();
    assert_eq!(holder(&f.paths.data_dir, GOOGLE, &other), None);
}

#[test]
fn a_google_account_goes_out_and_comes_back_with_whose_it_is_and_since_when() {
    let f = fixture();
    let now = now_ms();
    let answers = Answers::default().with_google("ya29.a1", "fixture-alice");
    f.write(google("ya29.a1", "1//a", now + HOUR));
    let state = f.state_by(&answers);
    let alice = current(&state, GOOGLE).unwrap().clone();
    let document = export_accounts_document(
        &f.paths,
        &f.file,
        &answers,
        &state.revision,
        std::slice::from_ref(&alice.id),
    )
    .unwrap();
    let exported = &document["accounts"][0];
    assert_eq!(exported["email"], "fixture-alice@example.invalid");
    assert_eq!(exported["identity"], identity::google_key("fixture-alice"));
    assert_eq!(
        exported["signedInAt"].as_i64(),
        alice
            .sign_in_ends_at
            .map(|at| at - identity::GOOGLE_SIGN_IN)
    );
    // Taken in elsewhere: the same account, as old as it was there.
    let other = fixture();
    let import = |document: Value| {
        let revision = other.state().revision;
        import_accounts_document(&other.paths, &other.file, &NoProfiles, &revision, document)
    };
    let imported = import(document.clone()).unwrap();
    assert_eq!((imported.added, imported.updated), (1, 0));
    let copy = group(&imported.state, GOOGLE).accounts[0].clone();
    assert_eq!(copy.email.as_deref(), Some("fixture-alice@example.invalid"));
    assert_eq!(copy.sign_in_ends_at, alice.sign_in_ends_at);
    let saved = || other.vault().entries[0].clone();
    assert_eq!(
        saved().identity,
        Some(identity::google_key("fixture-alice"))
    );
    // A later login of the sign-in, from a document that told only the
    // sign-in, is the same account and keeps whose Google told it is.
    let mut renewed = document.clone();
    renewed["accounts"][0] = json!({"provider": "google-ai-ultra", "name": "", "credential": oauth("ya29.a2", "1//a", now + 2 * HOUR), "identity": sign_in_key("ya29.a2", "1//a", now + 2 * HOUR)});
    let taken = import(renewed).unwrap();
    assert_eq!((taken.added, taken.updated), (0, 1));
    assert_eq!(
        saved().identity,
        Some(identity::google_key("fixture-alice"))
    );
    assert_eq!(
        group(&taken.state, GOOGLE).accounts[0].sign_in_ends_at,
        alice.sign_in_ends_at
    );
    // Another sign-in of the account, by whose Google told it is, and as
    // old as the document says.
    let mut again = document.clone();
    again["accounts"][0]["credential"] = oauth("ya29.a3", "1//a-again", now + 3 * HOUR);
    again["accounts"][0]["signedInAt"] = json!(now - HOUR);
    let week = import(again).unwrap();
    assert_eq!((week.added, week.updated), (0, 1));
    assert_eq!(group(&week.state, GOOGLE).accounts.len(), 1);
    assert_eq!(
        group(&week.state, GOOGLE).accounts[0].sign_in_ends_at,
        Some(now - HOUR + identity::GOOGLE_SIGN_IN)
    );
    // An unrelated sign-in nothing told of is an account of its own.
    let mut unrelated = document.clone();
    unrelated["accounts"][0] = json!({"provider": "google-ai-ultra", "name": "", "credential": oauth("ya29.c1", "1//c", now + HOUR)});
    let apart = import(unrelated).unwrap();
    assert_eq!(apart.added, 1);
    let accounts = &group(&apart.state, GOOGLE).accounts;
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[1].name, "Google AI Ultra plan 1");
    assert_eq!(
        other.vault().entries[1].identity,
        Some(sign_in_key("ya29.c1", "1//c", now + HOUR))
    );
    // Back home, the account it came from stays one.
    let home = import_accounts_document(&f.paths, &f.file, &answers, &f.state().revision, document)
        .unwrap();
    assert_eq!((home.added, home.updated, home.skipped), (0, 0, 1));
}
