//! Claude Code's own login, read where Claude Code keeps it: the macOS
//! keychain or `.credentials.json` in its settings directory, and the account
//! it recorded in its global file. Nothing here writes.
use crate::storage::{self, Result};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const CREDENTIALS_FILE: &str = ".credentials.json";
/// The largest global file that is read. Claude Code keeps every project's
/// history in it, so it outgrows what a settings file is allowed.
const GLOBAL_LIMIT: u64 = 16 * 1024 * 1024;

/// Where one Claude Code keeps its login, and where Vela keeps the accounts
/// saved from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Paths {
    /// Claude Code's settings directory.
    pub home: PathBuf,
    /// Its global file, `.claude.json`.
    pub global: PathBuf,
    /// Vela's own data directory.
    pub data_dir: PathBuf,
}
impl Paths {
    /// The paths for the settings directory `home` of the user whose home
    /// directory is `user_home`.
    pub fn resolve(home: &Path, user_home: &Path, data_dir: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            global: global_file(home, Some(user_home)),
            data_dir: data_dir.to_path_buf(),
        }
    }
    pub fn vault_file(&self) -> PathBuf {
        self.data_dir.join("claude-accounts.json")
    }
    pub fn credentials_file(&self) -> PathBuf {
        self.home.join(CREDENTIALS_FILE)
    }
}

/// Claude Code's global file for the settings directory `home`: beside the
/// default directory, inside any other. A directory named `.claude` that has
/// no such file while its parent does is the default directory of another
/// user, as a server finds it when it manages the client that user runs.
pub(crate) fn global_file(home: &Path, user_home: Option<&Path>) -> PathBuf {
    let beside = |home: &Path| home.parent().map(|parent| parent.join(".claude.json"));
    if user_home.is_some_and(|user| home == user.join(".claude")) {
        return beside(home).unwrap_or_else(|| home.join(".claude.json"));
    }
    let inside = home.join(".claude.json");
    if inside.exists() || home.file_name() != Some(std::ffi::OsStr::new(".claude")) {
        return inside;
    }
    beside(home)
        .filter(|beside| beside.is_file())
        .unwrap_or(inside)
}
/// The account Claude Code recorded in its global file `global`, null where
/// it recorded none or the file cannot be read.
pub(crate) fn oauth_account(global: &Path) -> Value {
    storage::read_user_bounded(global, GLOBAL_LIMIT)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|mut value| value.get_mut("oauthAccount").map(Value::take))
        .unwrap_or_default()
}

/// The keychain items Claude Code may keep the login of `home` under, the
/// likelier first. `CLAUDE_CONFIG_DIR` gives even the default directory an
/// item named after the directory, so that name follows the plain one.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn keychain_services(home: &Path, user_home: Option<&Path>) -> Vec<String> {
    let mut services = vec![format!(
        "Claude Code-credentials-{}",
        &storage::digest(home.to_string_lossy().as_bytes())[..8]
    )];
    if user_home.is_some_and(|dir| home == dir.join(".claude")) {
        services.insert(0, "Claude Code-credentials".into());
    }
    services
}
/// The account a keychain item is filed under, from the attributes
/// `security find-generic-password` prints for it: the line
/// `"acct"<blob>="…"`. An item with no account, or with one `security` could
/// only print as digits, tells none.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn keychain_account(attributes: &str) -> Option<String> {
    attributes.lines().find_map(|line| {
        let account = line
            .trim()
            .strip_prefix("\"acct\"<blob>=\"")?
            .strip_suffix('"')?;
        (!account.is_empty()).then(|| account.to_owned())
    })
}
/// The account a login is filed under where no item tells: the user's name
/// as Claude Code takes it from the environment, or what Claude Code puts in
/// place of a name it would not use.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn fallback_account(user: Option<&str>) -> String {
    let plain = |name: &&str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    user.filter(plain).unwrap_or("claude-code-user").to_owned()
}
/// The bytes of a secret as `security find-generic-password -w` printed it.
/// One with anything unprintable in it, a line break included, is printed as
/// hexadecimal digits; a login is a JSON object and never reads as such
/// digits itself.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn printed_secret(output: &[u8]) -> Vec<u8> {
    fn digit(byte: u8) -> Option<u8> {
        char::from(byte).to_digit(16).map(|digit| digit as u8)
    }
    let printed = output.strip_suffix(b"\n").unwrap_or(output);
    if printed.is_empty() || printed.len() % 2 != 0 {
        return printed.to_vec();
    }
    printed
        .chunks_exact(2)
        .map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?))
        .collect::<Option<Vec<u8>>>()
        .unwrap_or_else(|| printed.to_vec())
}
/// The login in the keychain item named `service`, `None` where there is no
/// such item or it will not be read. It is read by the account the item is
/// filed under, which names the one item a write would have to replace.
#[cfg(target_os = "macos")]
fn keychain_login(service: &str, timeout: Duration) -> Result<Option<Vec<u8>>> {
    use crate::{errors::code, keychain::SecurityFailure, storage::AppError};
    let run = |args: &[&str]| {
        crate::keychain::security(args, None, timeout).map_err(|failure| {
            let message = match failure {
                SecurityFailure::TimedOut => "Claude 登录读取超时，请重试",
                SecurityFailure::Unavailable => "无法读取 Claude 登录凭据",
            };
            AppError::new(code::AUTH, message)
        })
    };
    // Without `-w` only the attributes of the item are printed.
    let found = run(&["find-generic-password", "-s", service])?;
    if !found.status.success() {
        return Ok(None);
    }
    let account = keychain_account(&String::from_utf8_lossy(&found.stdout))
        .unwrap_or_else(|| fallback_account(std::env::var("USER").ok().as_deref()));
    let output = run(&["find-generic-password", "-a", &account, "-s", service, "-w"])?;
    Ok(output
        .status
        .success()
        .then(|| printed_secret(&output.stdout)))
}
/// The login in `.credentials.json` of the settings directory `home`, where
/// Claude Code keeps it off macOS and wherever the keychain will not hold it.
pub(crate) fn file_login(home: &Path) -> Result<Option<Vec<u8>>> {
    storage::read_user_optional(&home.join(CREDENTIALS_FILE))
}
/// The first login `accept` takes: each stored one in turn, then the file. A
/// stored login that `accept` refuses is passed over, and its refusal is the
/// answer only where there is no file; `None` means nothing is kept anywhere.
fn first_login<T>(
    stored: impl IntoIterator<Item = Result<Option<Vec<u8>>>>,
    file: impl FnOnce() -> Result<Option<Vec<u8>>>,
    mut accept: impl FnMut(&[u8]) -> Result<T>,
) -> Result<Option<T>> {
    let mut refused = None;
    for login in stored {
        if let Some(raw) = login? {
            match accept(&raw) {
                Ok(taken) => return Ok(Some(taken)),
                Err(error) => refused = Some(error),
            }
        }
    }
    match file()? {
        Some(raw) => accept(&raw).map(Some),
        None => refused.map_or(Ok(None), Err),
    }
}
/// The login Claude Code keeps for the settings directory `home`, as `accept`
/// takes it: on macOS the keychain items it may be under, each given
/// `timeout` to answer, then `.credentials.json` everywhere. `None` means
/// nobody is signed in. It starts `security` and waits for it, so it belongs
/// on a blocking thread.
pub(crate) fn read_login<T>(
    home: &Path,
    timeout: Duration,
    accept: impl FnMut(&[u8]) -> Result<T>,
) -> Result<Option<T>> {
    #[cfg(target_os = "macos")]
    let stored = keychain_services(home, dirs::home_dir().as_deref())
        .into_iter()
        .map(|service| keychain_login(&service, timeout));
    #[cfg(not(target_os = "macos"))]
    let stored = {
        let _ = timeout;
        std::iter::empty()
    };
    first_login(stored, || file_login(home), accept)
}

/// The plan under the name Claude Code recorded for this login; without one
/// it is told from the rate limit tier, then from the subscription type.
/// `account` is `oauthAccount`, which may still describe another account than
/// the login: its name is then left aside.
pub(crate) fn plan_name(
    subscription: Option<&str>,
    rate_limit_tier: Option<&str>,
    account_uuid: Option<&str>,
    account: &Value,
) -> Option<String> {
    let recorded = |key: &str| account[key].as_str().filter(|s| !s.is_empty());
    let login = account_uuid.filter(|s| !s.is_empty());
    let other_account = matches!(
        (login, recorded("accountUuid")),
        (Some(login), Some(recorded)) if login != recorded
    );
    if let Some(name) = recorded("planDisplayName").filter(|_| !other_account) {
        return Some(name.to_owned());
    }
    let tier = rate_limit_tier.unwrap_or_default();
    if tier.contains("max_20x") {
        return Some("Max 20x".into());
    }
    if tier.contains("max_5x") {
        return Some("Max 5x".into());
    }
    let mut letters = subscription?.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// Whose login a credential document is: the account and, where the login
/// belongs to one, the organization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub account_uuid: String,
    pub organization_uuid: Option<String>,
}
impl Identity {
    /// See `account_key`.
    pub fn key(&self) -> String {
        account_key(&self.account_uuid, self.organization_uuid.as_deref())
    }
}
/// Whose login the credential document `document` is, with `profile` the
/// account Claude Code recorded in its global file. The document says so
/// itself; one written by an earlier Claude Code names no account, and then
/// the recorded one is taken unless the two name different organizations.
/// `None` is a login nobody can be told from.
pub(crate) fn identity(document: &Value, profile: &Value) -> Option<Identity> {
    fn text(value: &Value) -> Option<&str> {
        value.as_str().filter(|text| !text.is_empty())
    }
    let oauth = &document["claudeAiOauth"];
    let organization =
        text(&oauth["organizationUuid"]).or_else(|| text(&document["organizationUuid"]));
    if let Some(account) = text(&oauth["accountUuid"]) {
        return Some(Identity {
            account_uuid: account.to_owned(),
            organization_uuid: organization.map(str::to_owned),
        });
    }
    let account = text(&profile["accountUuid"])?;
    let recorded = text(&profile["organizationUuid"]);
    if matches!((organization, recorded), (Some(ours), Some(theirs)) if ours != theirs) {
        return None;
    }
    Some(Identity {
        account_uuid: account.to_owned(),
        organization_uuid: organization.or(recorded).map(str::to_owned),
    })
}
/// The name an account goes by wherever its identifiers have no business:
/// in what is kept per account outside the vault and in what a window is
/// told. Sixteen digits of the digest of both identifiers, an account
/// without an organization digesting an empty one.
pub(crate) fn account_key(account_uuid: &str, organization_uuid: Option<&str>) -> String {
    let named = format!("{account_uuid}\n{}", organization_uuid.unwrap_or_default());
    storage::digest(named.as_bytes())[..16].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{errors::code, storage::AppError};
    use serde_json::json;

    #[test]
    fn the_global_file_is_beside_a_default_directory_and_inside_any_other() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user");
        let other = root.path().join("other");
        for dir in [
            user.join(".claude"),
            other.join(".claude"),
            other.join("custom"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let file = |home: &Path| global_file(home, Some(&user));
        assert_eq!(file(&user.join(".claude")), user.join(".claude.json"));
        assert_eq!(
            file(&other.join("custom")),
            other.join("custom/.claude.json")
        );
        // Another user's directory with nothing to tell where its file is.
        assert_eq!(
            file(&other.join(".claude")),
            other.join(".claude/.claude.json")
        );
        // That user runs Claude Code without naming the directory.
        std::fs::write(other.join(".claude.json"), "{}").unwrap();
        assert_eq!(file(&other.join(".claude")), other.join(".claude.json"));
        // And with it named, which moves the file inside.
        std::fs::write(other.join(".claude/.claude.json"), "{}").unwrap();
        assert_eq!(
            file(&other.join(".claude")),
            other.join(".claude/.claude.json")
        );
    }
    #[test]
    fn paths_name_the_login_the_global_file_and_the_vault() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user");
        let data = user.join(".vela");
        let paths = Paths::resolve(&user.join(".claude"), &user, &data);
        assert_eq!(paths.home, user.join(".claude"));
        assert_eq!(paths.global, user.join(".claude.json"));
        assert_eq!(
            paths.credentials_file(),
            user.join(".claude/.credentials.json")
        );
        assert_eq!(paths.vault_file(), data.join("claude-accounts.json"));
        let custom = Paths::resolve(&root.path().join("custom"), &user, &data);
        assert_eq!(custom.global, root.path().join("custom/.claude.json"));
    }
    #[test]
    fn the_recorded_account_is_read_from_the_global_file_or_is_null() {
        let root = tempfile::tempdir().unwrap();
        let global = root.path().join(".claude.json");
        assert_eq!(oauth_account(&global), Value::Null);
        std::fs::write(&global, "{").unwrap();
        assert_eq!(oauth_account(&global), Value::Null);
        std::fs::write(&global, r#"{"projects":{}}"#).unwrap();
        assert_eq!(oauth_account(&global), Value::Null);
        let account =
            json!({"accountUuid": "fixture-account", "emailAddress": "fixture@example.invalid"});
        std::fs::write(
            &global,
            json!({"numStartups": 3, "oauthAccount": account}).to_string(),
        )
        .unwrap();
        assert_eq!(oauth_account(&global), account);
    }
    #[test]
    fn keychain_name_matches_default_and_custom_directories() {
        let user = Path::new("/fixture/user");
        let default = user.join(".claude");
        let custom = Path::new("/fixture/claude");
        assert_eq!(
            keychain_services(&default, Some(user)),
            [
                "Claude Code-credentials",
                "Claude Code-credentials-bf8782ed"
            ]
        );
        assert_eq!(
            keychain_services(custom, Some(user)),
            ["Claude Code-credentials-38b46200"]
        );
        // Without a home directory nothing is the default.
        assert_eq!(
            keychain_services(&default, None),
            ["Claude Code-credentials-bf8782ed"]
        );
    }
    #[test]
    fn the_account_of_a_keychain_item_is_read_from_its_attributes() {
        let attributes = |account: &str| {
            format!(
                "keychain: \"/fixture/login.keychain-db\"\nversion: 512\nclass: \"genp\"\nattributes:\n    0x00000007 <blob>=\"Claude Code-credentials\"\n    0x00000008 <blob>=<NULL>\n    \"acct\"<blob>={account}\n    \"cdat\"<timedate>=0x32303236  \"2026\"\n    \"svce\"<blob>=\"Claude Code-credentials\"\n"
            )
        };
        assert_eq!(
            keychain_account(&attributes("\"fixture-user\"")).as_deref(),
            Some("fixture-user")
        );
        assert_eq!(
            keychain_account(&attributes("\"Fixture User\"")).as_deref(),
            Some("Fixture User")
        );
        for untold in ["<NULL>", "\"\"", "0xE794A8  \"\\347\\224\\250\""] {
            assert_eq!(keychain_account(&attributes(untold)), None, "{untold}");
        }
        assert_eq!(keychain_account(""), None);
        // The service is not mistaken for the account.
        assert_eq!(
            keychain_account(
                "    \"svce\"<blob>=\"acct\"\n    \"desc\"<blob>=\"\"acct\"<blob>=\"x\"\"\n"
            ),
            None
        );

        assert_eq!(
            fallback_account(Some("fixture.user-1_a")),
            "fixture.user-1_a"
        );
        for unusable in [
            None,
            Some(""),
            Some("fixture user"),
            Some("fixture\"user"),
            Some("用户"),
        ] {
            assert_eq!(
                fallback_account(unusable),
                "claude-code-user",
                "{unusable:?}"
            );
        }
    }
    #[test]
    fn a_secret_printed_as_hexadecimal_digits_is_decoded() {
        let plain = br#"{"claudeAiOauth":{"accessToken":"fixture-token"}}"#;
        let mut printed = plain.to_vec();
        printed.push(b'\n');
        assert_eq!(printed_secret(&printed), plain);
        assert_eq!(printed_secret(plain), plain);
        // The same login stored with line breaks in it.
        let spaced = b"{\n  \"claudeAiOauth\": {}\n}";
        assert_eq!(
            printed_secret(b"7b0a202022636c6175646541694f61757468223a207b7d0a7d\n"),
            spaced
        );
        assert_eq!(printed_secret(b"7B0A7D\n"), b"{\n}");
        // Neither an odd count of digits nor anything else among them is one.
        for kept in [&b"7b0"[..], b"7b0g", b"", b"\n", b"7b 0a"] {
            let printed = [kept, b"\n"].concat();
            assert_eq!(printed_secret(&printed), kept, "{kept:?}");
        }
    }
    #[test]
    fn stored_logins_come_before_the_file_and_a_refused_one_is_passed_over() {
        fn refuse(message: &str) -> AppError {
            AppError::new(code::AUTH, message)
        }
        let accept = |raw: &[u8]| match raw {
            b"expired" => Err(refuse("expired")),
            b"broken" => Err(refuse("broken")),
            raw => Ok(String::from_utf8_lossy(raw).into_owned()),
        };
        let stored = |logins: &[Option<&str>]| -> Vec<Result<Option<Vec<u8>>>> {
            logins
                .iter()
                .map(|login| Ok(login.map(|raw| raw.as_bytes().to_vec())))
                .collect()
        };
        let file =
            |login: Option<&'static str>| move || Ok(login.map(|raw| raw.as_bytes().to_vec()));
        let read =
            |logins: &[Option<&str>], login| first_login(stored(logins), file(login), accept);

        assert_eq!(read(&[], None).unwrap(), None);
        assert_eq!(read(&[None, None], None).unwrap(), None);
        assert_eq!(read(&[], Some("file")).unwrap().as_deref(), Some("file"));
        assert_eq!(
            read(&[None, Some("second")], Some("file"))
                .unwrap()
                .as_deref(),
            Some("second")
        );
        // The first one taken ends the search: nothing after it is read.
        let mut later = 0;
        let lazy = stored(&[Some("first"), Some("second")])
            .into_iter()
            .inspect(|_| later += 1);
        let taken = first_login(lazy, || panic!("the file is not read"), accept);
        assert_eq!(taken.unwrap().as_deref(), Some("first"));
        assert_eq!(later, 1);
        // A refused login gives way to the next place, and the file has the
        // last word, its own refusal included.
        assert_eq!(
            read(&[Some("expired"), Some("second")], None)
                .unwrap()
                .as_deref(),
            Some("second")
        );
        assert_eq!(
            read(&[Some("expired")], Some("file")).unwrap().as_deref(),
            Some("file")
        );
        assert_eq!(
            read(&[Some("expired")], Some("broken"))
                .unwrap_err()
                .message,
            "broken"
        );
        // With no file the last refusal is the answer.
        assert_eq!(
            read(&[Some("expired"), Some("broken")], None)
                .unwrap_err()
                .message,
            "broken"
        );
        // A keychain that does not answer ends the read.
        let unanswered = vec![Err(refuse("timeout")), Ok(Some(b"second".to_vec()))];
        let failed = first_login(unanswered, || panic!("the file is not read"), accept);
        assert_eq!(failed.unwrap_err().message, "timeout");
        let unreadable = first_login(stored(&[]), || Err(refuse("unreadable")), accept);
        assert_eq!(unreadable.unwrap_err().message, "unreadable");
    }
    #[test]
    fn the_credentials_file_is_the_login_of_a_settings_directory() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(file_login(root.path()).unwrap(), None);
        std::fs::write(root.path().join(".credentials.json"), b"{}").unwrap();
        assert_eq!(
            file_login(root.path()).unwrap().as_deref(),
            Some(&b"{}"[..])
        );
    }
    #[test]
    fn a_login_tells_its_account_and_an_earlier_one_takes_the_recorded_account() {
        let told = |document: Value, profile: Value| {
            identity(&document, &profile)
                .map(|identity| (identity.account_uuid, identity.organization_uuid))
        };
        let both = |account: &str, organization: &str| {
            Some((account.to_owned(), Some(organization.to_owned())))
        };
        let recorded =
            json!({"accountUuid": "fixture-recorded", "organizationUuid": "fixture-org"});
        // The login names its account, whatever the global file says.
        assert_eq!(
            told(
                json!({"claudeAiOauth": {"accountUuid": "fixture-account", "organizationUuid": "fixture-inner"}, "organizationUuid": "fixture-outer"}),
                recorded.clone()
            ),
            both("fixture-account", "fixture-inner")
        );
        assert_eq!(
            told(
                json!({"claudeAiOauth": {"accountUuid": "fixture-account"}, "organizationUuid": "fixture-outer"}),
                recorded.clone()
            ),
            both("fixture-account", "fixture-outer")
        );
        assert_eq!(
            told(
                json!({"claudeAiOauth": {"accountUuid": "fixture-account"}}),
                recorded.clone()
            ),
            Some(("fixture-account".to_owned(), None))
        );
        // An earlier login names none: the recorded account stands in.
        assert_eq!(
            told(
                json!({"claudeAiOauth": {"accessToken": "fixture-token"}}),
                recorded.clone()
            ),
            both("fixture-recorded", "fixture-org")
        );
        assert_eq!(
            told(
                json!({"claudeAiOauth": {"accountUuid": ""}, "organizationUuid": "fixture-org"}),
                json!({"accountUuid": "fixture-recorded"})
            ),
            both("fixture-recorded", "fixture-org")
        );
        assert_eq!(
            told(
                json!({"claudeAiOauth": {}}),
                json!({"accountUuid": "fixture-recorded"})
            ),
            Some(("fixture-recorded".to_owned(), None))
        );
        // Unless the two are about different organizations.
        assert_eq!(
            told(
                json!({"claudeAiOauth": {}, "organizationUuid": "fixture-other"}),
                recorded
            ),
            None
        );
        // Nobody can be told from the rest.
        for (document, profile) in [
            (
                json!({"claudeAiOauth": {"accessToken": "fixture-token"}}),
                Value::Null,
            ),
            (
                json!({"claudeAiOauth": {"accountUuid": 7}}),
                json!({"accountUuid": ""}),
            ),
            (json!({}), json!({"organizationUuid": "fixture-org"})),
            (json!("fixture"), json!([])),
        ] {
            assert_eq!(told(document, profile), None);
        }
    }
    #[test]
    fn account_key_is_stable_and_tells_organizations_apart() {
        // Kept beside saved quota and told to windows: it must not change.
        assert_eq!(
            account_key("fixture-account", Some("fixture-org")),
            "1c8b05034b5dde36"
        );
        assert_eq!(account_key("fixture-account", None), "4aeca5df4350e92e");
        assert_eq!(
            account_key("fixture-account", Some("")),
            account_key("fixture-account", None)
        );
        assert_ne!(
            account_key("fixture-account", Some("fixture-other")),
            account_key("fixture-account", Some("fixture-org"))
        );
        // The line between the two keeps one identifier from running into
        // the other.
        assert_ne!(
            account_key("fixture", Some("account")),
            account_key("fixtureaccount", None)
        );
        let identity = Identity {
            account_uuid: "fixture-account".into(),
            organization_uuid: Some("fixture-org".into()),
        };
        assert_eq!(identity.key(), "1c8b05034b5dde36");
    }
}
