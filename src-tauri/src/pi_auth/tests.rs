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
        on_read: Some((
            0,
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
    assert_eq!(write_accounts_file(document.clone(), &out).unwrap(), 3);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(read_accounts_file(&out).unwrap(), document);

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
