//! Claude Code's own login, where Claude Code keeps it: the macOS keychain
//! or `.credentials.json` in its settings directory, and the account it
//! recorded in its global file. The login is replaced only through a
//! `LoginStore`, and of the global file only what names the account is
//! rewritten.
use crate::{
    errors::code,
    gateway::claude_config,
    locks::{self, DirLock, Terms},
    storage::{self, AppError, Result},
};
use serde_json::Value;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

const CREDENTIALS_FILE: &str = ".credentials.json";
/// The file of Vela's data directory the saved accounts are kept in.
pub(crate) const VAULT_FILE: &str = "claude-accounts.json";
/// The largest global file that is read. Claude Code keeps every project's
/// history in it, so it outgrows what a settings file is allowed.
const GLOBAL_LIMIT: u64 = 16 * 1024 * 1024;
/// The largest credential document that is read or written.
const LOGIN_LIMIT: u64 = 256 * 1024;
/// The keys of a credential document that go with the account. Every other
/// one, the logins of MCP servers among them, belongs to the machine and
/// stays where it is when the account changes.
pub(crate) const ACCOUNT_KEYS: [&str; 7] = [
    "claudeAiOauth",
    "organizationUuid",
    "trustedDeviceToken",
    "enterpriseGateway",
    "designOauth",
    "trustedDeviceEnrolledAfterRefusalAtMs",
    "cloudSessionsOauth",
];
/// What Claude Code keeps in its global file about the account that was
/// signed in, beside `oauthAccount`. It asks for each again once it is gone.
const ACCOUNT_CACHE_KEYS: [&str; 19] = [
    "additionalModelOptionsCache",
    "additionalModelOptionsAnsweredAt",
    "additionalModelCostsCache",
    "modelAccessCache",
    "orgModelDefaultCache",
    "cachedArtifactRoster",
    "artifactRosterDenied",
    "lastSeenOrgDefaultUpdatedAt",
    "clientDataCache",
    "clientDataCacheSlots",
    "autoCompactWindowsCache",
    "cachedUsageUtilization",
    "metricsStatusCache",
    "metricsStatusCacheByPrincipal",
    "githubWebConnectionStatusCache",
    "unusedLimitResetStatusCache",
    "startupPrefetchedAt",
    "cachedExtraUsageDisabledReason",
    "penguinModeOrgEnabled",
];
/// How long Claude Code may leave the lock of its global file unmarked.
const CONFIG_STALE: Duration = Duration::from_secs(10);
fn err(c: &str, msg: &str) -> AppError {
    AppError::new(c, msg)
}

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
        self.data_dir.join(VAULT_FILE)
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
/// What Claude Code's global file tells of accounts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Recorded {
    /// `oauthAccount`: the account it holds as signed in. Null where it
    /// holds none.
    pub account: Value,
    /// `knownAccounts`: what it has learnt of each account it has seen, by
    /// account identifier.
    pub known: Value,
}
/// What the global file `global` tells of accounts; nothing where the file
/// is not there or cannot be read.
pub(crate) fn recorded(global: &Path) -> Recorded {
    let Some(mut value) = storage::read_user_bounded(global, GLOBAL_LIMIT)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
    else {
        return Recorded::default();
    };
    let mut taken = |key: &str| value.get_mut(key).map(Value::take).unwrap_or_default();
    Recorded {
        account: taken("oauthAccount"),
        known: taken("knownAccounts"),
    }
}
/// The account Claude Code recorded in its global file `global`, null where
/// it recorded none or the file cannot be read.
pub(crate) fn oauth_account(global: &Path) -> Value {
    recorded(global).account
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
    if printed.is_empty() || !printed.len().is_multiple_of(2) {
        return printed.to_vec();
    }
    printed
        .as_chunks::<2>()
        .0
        .iter()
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

/// Whether the credential document `document` signs anyone in: it holds a
/// token of Claude's own login.
pub(crate) fn signed_in(document: &Value) -> bool {
    let oauth = &document["claudeAiOauth"];
    ["accessToken", "refreshToken"]
        .iter()
        .any(|key| oauth[*key].as_str().is_some_and(|token| !token.is_empty()))
}
/// Whether two stored documents say the same, however they are written.
pub(crate) fn same_document(one: &str, other: &str) -> bool {
    one == other
        || matches!(
            (serde_json::from_str::<Value>(one), serde_json::from_str::<Value>(other)),
            (Ok(one), Ok(other)) if one == other
        )
}
fn document_text(raw: Vec<u8>) -> Result<String> {
    String::from_utf8(raw).map_err(|_| err(code::UTF8, "Claude 登录凭据不是有效的 UTF-8 文本"))
}
fn unverified() -> AppError {
    err(code::AUTH, "Claude 登录凭据写入后校验失败")
}

/// Where Claude Code keeps its login. Everything that changes the login goes
/// through one, so that what is tested never touches the place a real login
/// is kept.
pub(crate) trait LoginStore: Send + Sync {
    /// The whole stored document, every top-level key; `None` where nothing
    /// is kept. An `interactive` read may wait for the user to let it
    /// through.
    fn read(&self, interactive: bool) -> Result<Option<String>>;
    /// Puts `document` in place of the stored one if that still has the
    /// revision `expected`, and reads it back. Right before it writes, once
    /// it has looked at the stored one again, it asks `held` whether the
    /// locks it writes under are still the writer's, and writes nothing
    /// where they are not.
    fn write(&self, document: &str, expected: &str, held: &dyn Fn() -> bool) -> Result<()>;
    /// What changes whenever the stored document may have: looked at each
    /// round of the poll, which reads only then.
    fn stamp(&self) -> Result<String>;
    /// The least a poll nobody watches leaves between two reads, where a
    /// read costs more than looking at a file.
    fn idle_pace(&self) -> Option<Duration> {
        None
    }
}
/// The login in `.credentials.json` of a settings directory, where Claude
/// Code keeps it off macOS and wherever the keychain will not hold it.
pub(crate) struct FileStore {
    file: PathBuf,
}
impl FileStore {
    pub fn new(paths: &Paths) -> Self {
        Self {
            file: paths.credentials_file(),
        }
    }
    /// Whether Claude Code keeps the login sealed beside where the file
    /// would be. Nothing is read from that and nothing may be written over
    /// it.
    fn sealed(&self) -> bool {
        let mut name = self.file.clone().into_os_string();
        name.push(".sealed");
        let sealed = storage::user_file_stamp(Path::new(&name), u64::MAX);
        !matches!(sealed, Ok(storage::UserPathStamp::Missing))
    }
    fn unsupported() -> AppError {
        err(
            code::UNSUPPORTED,
            "此版本的 Claude Code 使用了 Vela 尚不支持的凭据存储方式",
        )
    }
}
impl LoginStore for FileStore {
    fn read(&self, _interactive: bool) -> Result<Option<String>> {
        match storage::read_user_bounded(&self.file, LOGIN_LIMIT)? {
            Some(raw) => document_text(raw).map(Some),
            None if self.sealed() => Err(Self::unsupported()),
            None => Ok(None),
        }
    }
    fn write(&self, document: &str, expected: &str, held: &dyn Fn() -> bool) -> Result<()> {
        if expected == storage::revision(None) && self.sealed() {
            return Err(Self::unsupported());
        }
        if !held() {
            return Err(super::busy(super::LOCK_LOST));
        }
        storage::atomic_write_user(&self.file, document.as_bytes(), Some(expected))?;
        let kept = self.read(true)?;
        kept.is_some_and(|kept| same_document(&kept, document))
            .then_some(())
            .ok_or_else(unverified)
    }
    fn stamp(&self) -> Result<String> {
        Ok(match storage::user_file_stamp(&self.file, LOGIN_LIMIT)? {
            storage::UserPathStamp::Missing => format!("file:0:{}", self.sealed()),
            storage::UserPathStamp::File(st) => format!(
                "file:1:{}:{}:{}:{:?}:{:?}",
                st.len, st.modified_sec, st.modified_nsec, st.file, st.owner_uid
            ),
        })
    }
}

/// The line that has `security -i` put `document` in the keychain item
/// `service` of `account`, replacing what the item holds. It is given to
/// `security` as input and never as an argument, which every process of the
/// machine may read; a line longer than `security` takes is refused for that
/// reason and not passed some other way.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn keychain_write_command(
    account: &str,
    service: &str,
    document: &str,
) -> Result<String> {
    // Neither is escaped: a name that would need it is not one Claude Code
    // files a login under.
    let plain = |name: &str| {
        !name.is_empty()
            && !name
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '\\'))
    };
    if !plain(account) || !plain(service) {
        return Err(unnamed_item());
    }
    let digits: String = document.bytes().map(|byte| format!("{byte:02x}")).collect();
    let command =
        format!("add-generic-password -U -a \"{account}\" -s \"{service}\" -X \"{digits}\"\n");
    if command.len() > crate::keychain::KEYCHAIN_COMMAND_LIMIT {
        return Err(err(code::AUTH, "Claude 登录凭据过大，无法写入钥匙串"));
    }
    Ok(command)
}
#[cfg(any(target_os = "macos", test))]
fn unnamed_item() -> AppError {
    err(
        code::AUTH,
        "钥匙串中 Claude 登录凭据的账户名无法识别，未写入",
    )
}
/// The login in the macOS keychain, where Claude Code keeps it there, with
/// `.credentials.json` behind it as Claude Code has it.
#[cfg(target_os = "macos")]
pub(crate) struct KeychainStore {
    /// The items the login may be under, the likelier first.
    services: Vec<String>,
    file: FileStore,
}
/// Where a login was found, which is where it is written back.
#[cfg(target_os = "macos")]
enum Kept {
    /// A keychain item and the account it is filed under, where
    /// `security` could tell it.
    Item(String, Option<String>),
    File,
    Nowhere,
}
#[cfg(target_os = "macos")]
impl KeychainStore {
    pub fn new(paths: &Paths) -> Self {
        Self {
            services: keychain_services(&paths.home, dirs::home_dir().as_deref()),
            file: FileStore::new(paths),
        }
    }
    fn security(
        args: &[&str],
        input: Option<&str>,
        timeout: Duration,
    ) -> Result<std::process::Output> {
        use crate::keychain::SecurityFailure;
        crate::keychain::security(args, input, timeout).map_err(|failure| match failure {
            SecurityFailure::TimedOut => err(code::AUTH, "访问 macOS 钥匙串超时，请重试"),
            SecurityFailure::Unavailable => {
                err(code::AUTH, "无法访问 macOS 钥匙串中的 Claude 登录凭据")
            }
        })
    }
    /// The account the item `service` is filed under and the document in
    /// it; `None` where there is no such item. An item that is there and
    /// will not be read is an error: taken for no login, the next write
    /// would replace it unseen.
    fn item(service: &str, timeout: Duration) -> Result<Option<(Option<String>, String)>> {
        let unreadable = || err(code::AUTH, "无法读取 macOS 钥匙串中的 Claude 登录凭据");
        // errSecItemNotFound
        const ABSENT: Option<i32> = Some(44);
        // Without `-w` only the attributes of the item are printed.
        let found = Self::security(&["find-generic-password", "-s", service], None, timeout)?;
        match found.status.code() {
            Some(0) => {}
            ABSENT => return Ok(None),
            _ => return Err(unreadable()),
        }
        let account = keychain_account(&String::from_utf8_lossy(&found.stdout));
        let mut args = vec!["find-generic-password"];
        if let Some(account) = &account {
            args.extend(["-a", account]);
        }
        args.extend(["-s", service, "-w"]);
        let output = Self::security(&args, None, timeout)?;
        match output.status.code() {
            Some(0) => document_text(printed_secret(&output.stdout))
                .map(|document| Some((account, document))),
            ABSENT => Ok(None),
            _ => Err(unreadable()),
        }
    }
    /// Where the login is and the document there: the first place that
    /// signs somebody in, else the first that holds anything, the keychain
    /// items before the file.
    fn kept(&self, interactive: bool) -> Result<(Kept, Option<String>)> {
        let timeout = Duration::from_secs(if interactive { 60 } else { 5 });
        let holds_login = |document: &str| {
            serde_json::from_str::<Value>(document).is_ok_and(|document| signed_in(&document))
        };
        let mut first = None;
        for service in &self.services {
            if let Some((account, document)) = Self::item(service, timeout)? {
                let kept = Kept::Item(service.clone(), account);
                if holds_login(&document) {
                    return Ok((kept, Some(document)));
                }
                first.get_or_insert((kept, document));
            }
        }
        Ok(match (first, self.file.read(interactive)?) {
            (Some(_), Some(document)) if holds_login(&document) => (Kept::File, Some(document)),
            (Some((kept, document)), _) => (kept, Some(document)),
            (None, Some(document)) => (Kept::File, Some(document)),
            (None, None) => (Kept::Nowhere, None),
        })
    }
}
#[cfg(target_os = "macos")]
impl LoginStore for KeychainStore {
    fn read(&self, interactive: bool) -> Result<Option<String>> {
        self.kept(interactive).map(|(_, document)| document)
    }
    fn write(&self, document: &str, expected: &str, held: &dyn Fn() -> bool) -> Result<()> {
        let (kept, current) = self.kept(true)?;
        if storage::revision(current.as_deref().map(str::as_bytes)) != expected {
            return Err(err(
                code::CONFLICT,
                "Claude 登录凭据已被其他程序修改，请重新读取后再操作",
            ));
        }
        let (service, account) = match kept {
            Kept::File => return self.file.write(document, expected, held),
            Kept::Item(service, account) => (service, account.ok_or_else(unnamed_item)?),
            // Nobody is signed in: the login goes where Claude Code itself
            // would put it.
            Kept::Nowhere => (
                self.services[0].clone(),
                fallback_account(std::env::var("USER").ok().as_deref()),
            ),
        };
        let command = keychain_write_command(&account, &service, document)?;
        // The look above may have waited for its user as long as a minute.
        if !held() {
            return Err(super::busy(super::LOCK_LOST));
        }
        let timeout = Duration::from_secs(60);
        Self::security(&["-i"], Some(&command), timeout)?;
        // What `security -i` answers says little of the command it was
        // given: the item is read again instead.
        let written = Self::item(&service, timeout)?;
        written
            .is_some_and(|(_, written)| same_document(&written, document))
            .then_some(())
            .ok_or_else(|| err(code::AUTH, "无法写入 macOS 钥匙串中的 Claude 登录凭据"))
    }
    fn stamp(&self) -> Result<String> {
        // Any write to the keychain moves its file. Where that file cannot
        // be looked at the login is read every half a minute.
        let keychain = match crate::keychain::keychain_fingerprint() {
            Some(fingerprint) => format!("{fingerprint:?}"),
            None => format!("unseen:{}", storage::now_secs() / 30),
        };
        Ok(format!("keychain:{keychain}:{}", self.file.stamp()?))
    }
    fn idle_pace(&self) -> Option<Duration> {
        // A read starts `security`, twice for each item.
        Some(Duration::from_secs(30))
    }
}
/// Where Claude Code keeps the login of `paths` on this system.
pub(crate) fn system_store(paths: &Paths) -> Box<dyn LoginStore> {
    // A test never comes near the keychain, whatever it runs on.
    #[cfg(target_os = "macos")]
    if !cfg!(test) {
        return Box::new(KeychainStore::new(paths));
    }
    Box::new(FileStore::new(paths))
}

fn unreadable_global() -> AppError {
    err(
        code::CLAUDE_CONFIG,
        "Claude Code 的 .claude.json 无法解析，未写入账号资料",
    )
}
/// The text of Claude Code's global file with `account` as the account it
/// holds as signed in, or with none where `account` is `None`, and without
/// what it kept about the account before. Every other byte stays as it is:
/// the file holds the history of every project, in an order and with numbers
/// that reading and writing it whole would not keep.
pub(crate) fn patch_profile(text: &str, account: Option<&Value>) -> Result<String> {
    let _: serde::de::IgnoredAny = serde_json::from_str(text).map_err(|_| unreadable_global())?;
    let start = text.len() - text.trim_start().len();
    let members = claude_config::object(text, start, unreadable_global)?;
    let mut named = (0..members.len()).filter(|index| members[*index].key == "oauthAccount");
    let recorded = named.next();
    if named.next().is_some() {
        return Err(err(
            code::CLAUDE_CONFIG,
            "Claude Code 的 .claude.json 有重复的 oauthAccount，未写入账号资料",
        ));
    }
    let gone: Vec<bool> = (0..members.len())
        .map(|index| {
            ACCOUNT_CACHE_KEYS.contains(&members[index].key.as_str())
                || (account.is_none() && recorded == Some(index))
        })
        .collect();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    // A member goes with the comma after it. Those after the last one kept
    // go together, with the comma before them.
    let tail = gone
        .iter()
        .rposition(|gone| !gone)
        .map_or(0, |kept| kept + 1);
    for index in (0..tail).filter(|index| gone[*index]) {
        edits.push((
            members[index].start..members[index + 1].start,
            String::new(),
        ));
    }
    if let Some(last) = members.last().filter(|_| tail < members.len()) {
        let from = match tail {
            0 => members[0].start,
            tail => members[tail - 1].span.end,
        };
        edits.push((from..last.span.end, String::new()));
    }
    if let Some(account) = account {
        let value = account.to_string();
        match recorded {
            Some(index) => edits.push((members[index].span.clone(), value)),
            None => {
                let kept: Vec<claude_config::Member> = members
                    .into_iter()
                    .zip(&gone)
                    .filter_map(|(member, gone)| (!gone).then_some(member))
                    .collect();
                let added = vec![("oauthAccount".to_owned(), value)];
                edits.push(claude_config::insertion(text, start, &kept, added));
            }
        }
    }
    // From the end backwards, so that no edit moves another; where a member
    // is added at the point others are removed from, they are removed first.
    edits.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    let mut patched = text.to_owned();
    for (range, value) in edits {
        patched.replace_range(range, &value);
    }
    Ok(patched)
}
/// Leaves `account` as the account Claude Code's global file `global` holds
/// as signed in, see `patch_profile`, under the lock Claude Code takes to
/// write the file and only over the file as it was read. A file that is not
/// there is not made.
pub(crate) fn write_profile(global: &Path, account: Option<&Value>, wait: Duration) -> Result<()> {
    if storage::read_user_bounded(global, GLOBAL_LIMIT)?.is_none() {
        return Ok(());
    }
    let busy = || {
        err(
            code::BUSY,
            "Claude Code 正在改写 .claude.json，账号资料稍后再写入",
        )
    };
    let terms = Terms {
        stale: CONFIG_STALE,
        wait,
    };
    let _held = match locks::config_lock(global)? {
        Some(lock) => Some(DirLock::acquire(&lock, terms)?.ok_or_else(busy)?),
        None => None,
    };
    for _ in 0..3 {
        let Some(raw) = storage::read_user_bounded(global, GLOBAL_LIMIT)? else {
            return Ok(());
        };
        let text = String::from_utf8(raw).map_err(|_| unreadable_global())?;
        let patched = patch_profile(&text, account)?;
        let read = storage::revision(Some(text.as_bytes()));
        match storage::atomic_write_user(global, patched.as_bytes(), Some(&read)) {
            Err(error) if error.code == code::CONFLICT => continue,
            written => return written,
        }
    }
    Err(busy())
}

/// What the lock of the global file `global` looks like: whether it is held,
/// since when, and whether whoever took it has left it behind. A write that
/// gave up waiting for the lock is worth trying again once that changes.
pub(crate) fn config_lock_state(global: &Path) -> String {
    let marked = locks::config_lock(global)
        .ok()
        .flatten()
        .and_then(|lock| std::fs::symlink_metadata(lock).ok())
        .and_then(|lock| lock.modified().ok());
    match marked {
        Some(marked) => {
            let abandoned = marked.elapsed().is_ok_and(|age| age > CONFIG_STALE);
            format!("held:{marked:?}:{abandoned}")
        }
        None => "free".to_owned(),
    }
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
        // Written out, not joined: the name is taken from the text of the
        // path, and a join puts in whatever separates directories here.
        let default = Path::new("/fixture/user/.claude");
        let custom = Path::new("/fixture/claude");
        assert_eq!(
            keychain_services(default, Some(user)),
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
            keychain_services(default, None),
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
    #[test]
    fn a_document_signs_somebody_in_only_with_a_token_of_claudes_own_login() {
        for somebody in [
            json!({"claudeAiOauth": {"accessToken": "fixture-access"}}),
            json!({"claudeAiOauth": {"accessToken": "", "refreshToken": "fixture-refresh"}}),
        ] {
            assert!(signed_in(&somebody), "{somebody}");
        }
        for nobody in [
            json!({}),
            json!({"claudeAiOauth": {}}),
            json!({"claudeAiOauth": {"accessToken": "", "refreshToken": ""}}),
            json!({"claudeAiOauth": {"accessToken": 7}}),
            json!({"mcpOAuth": {"fixture-server": {"accessToken": "fixture-mcp-token"}}}),
            json!([]),
        ] {
            assert!(!signed_in(&nobody), "{nobody}");
        }
    }
    #[test]
    fn what_the_global_file_knows_of_accounts_is_read_beside_the_one_signed_in() {
        let root = tempfile::tempdir().unwrap();
        let global = root.path().join(".claude.json");
        assert_eq!(recorded(&global), Recorded::default());
        let known = json!({"fixture-other": {"emailAddress": "other@example.invalid"}});
        let account = json!({"accountUuid": "fixture-account"});
        std::fs::write(
            &global,
            json!({"oauthAccount": account, "knownAccounts": known, "projects": {}}).to_string(),
        )
        .unwrap();
        assert_eq!(recorded(&global), Recorded { account, known });
        std::fs::write(&global, "{\"oauthAccount\": {").unwrap();
        assert_eq!(recorded(&global), Recorded::default());
    }
    fn fixture_paths(root: &Path) -> Paths {
        let home = root.join(".claude");
        std::fs::create_dir_all(&home).unwrap();
        Paths::resolve(&home, root, &root.join(".vela"))
    }
    #[test]
    fn the_login_file_is_replaced_only_while_it_is_the_one_that_was_read() {
        let root = tempfile::tempdir().unwrap();
        let paths = fixture_paths(root.path());
        let file = paths.credentials_file();
        let store = FileStore::new(&paths);
        let (one, two) = (r#"{"fixture": 1}"#, r#"{"fixture": 2}"#);
        assert_eq!(store.read(true).unwrap(), None);
        let absent = store.stamp().unwrap();
        let held = || true;
        // Written where nothing was, for the user alone.
        let refused = store.write(one, "fixture-stale", &held).unwrap_err();
        assert_eq!(refused.code, code::CONFLICT);
        assert!(!file.exists());
        store.write(one, &storage::revision(None), &held).unwrap();
        assert_eq!(store.read(false).unwrap().as_deref(), Some(one));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let first = store.stamp().unwrap();
        assert_ne!(first, absent);
        assert_eq!(store.stamp().unwrap(), first);
        // Somebody wrote since: what they wrote stays.
        let refused = store
            .write(two, &storage::revision(None), &held)
            .unwrap_err();
        assert_eq!(refused.code, code::CONFLICT);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), one);
        // So does the login where the locks of the write are someone
        // else's by the time it would be written.
        let after = storage::revision(Some(one.as_bytes()));
        let lost = store.write(two, &after, &|| false).unwrap_err();
        assert_eq!(lost.code, code::BUSY);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), one);
        store.write(two, &after, &held).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), two);
        assert_ne!(store.stamp().unwrap(), first);
        // A file costs nothing to read: the poll is not paced.
        assert_eq!(store.idle_pace(), None);
        // What is no text is no login.
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(store.read(true).unwrap_err().code, code::UTF8);
        // Neither is a file too large to be one, of which nothing is read.
        std::fs::write(&file, vec![b' '; LOGIN_LIMIT as usize + 1]).unwrap();
        assert!(store.read(true).is_err());
    }
    #[test]
    fn a_sealed_login_is_neither_read_nor_written_over() {
        let root = tempfile::tempdir().unwrap();
        let paths = fixture_paths(root.path());
        let store = FileStore::new(&paths);
        let open = store.stamp().unwrap();
        let sealed = paths.home.join(".credentials.json.sealed");
        std::fs::write(&sealed, b"fixture-sealed").unwrap();
        let unsupported = |refused: AppError| {
            assert_eq!(refused.code, code::UNSUPPORTED);
            assert_eq!(
                refused.message,
                "此版本的 Claude Code 使用了 Vela 尚不支持的凭据存储方式"
            );
        };
        unsupported(store.read(true).unwrap_err());
        unsupported(
            store
                .write(r#"{"fixture": 1}"#, &storage::revision(None), &|| true)
                .unwrap_err(),
        );
        assert!(!paths.credentials_file().exists());
        assert_eq!(std::fs::read(&sealed).unwrap(), b"fixture-sealed");
        // The poll sees the seal come and go.
        assert_ne!(store.stamp().unwrap(), open);
    }
    #[test]
    fn the_keychain_line_holds_the_login_as_digits_and_one_too_long_is_refused() {
        let service = "Claude Code-credentials";
        let line = keychain_write_command("fixture", service, "{\"a\":\"é\"}\n").unwrap();
        assert_eq!(
            line,
            "add-generic-password -U -a \"fixture\" -s \"Claude Code-credentials\" \
             -X \"7b2261223a22c3a9227d0a\"\n"
        );
        // Whatever the document holds, the line is one line of plain text.
        let quoted = keychain_write_command("fixture", service, "\" -w \\\n\"x").unwrap();
        assert_eq!(quoted.matches('"').count(), 6);
        assert_eq!(quoted.matches('\n').count(), 1);
        assert!(quoted.is_ascii());

        // The longest line `security` takes, and one byte more.
        let limit = crate::keychain::KEYCHAIN_COMMAND_LIMIT;
        let empty = keychain_write_command("fixture", service, "")
            .unwrap()
            .len();
        let fits = "x".repeat((limit - empty) / 2);
        let longest = keychain_write_command("fixture", service, &fits).unwrap();
        assert!(longest.len() <= limit && longest.len() + 2 > limit);
        let refused = keychain_write_command("fixture", service, &format!("{fits}x")).unwrap_err();
        assert_eq!(refused.code, code::AUTH);
        assert_eq!(refused.message, "Claude 登录凭据过大，无法写入钥匙串");
        // The error does not hold what was refused.
        let secret = "fixture-secret".repeat(limit);
        let refused = keychain_write_command("fixture", service, &secret).unwrap_err();
        assert!(!format!("{refused:?}").contains("fixture-secret"));

        // A name that would end the quotes or the line is not written under.
        for (account, service) in [
            ("fix\"ture", service),
            ("fix\\ture", service),
            ("fix\nture", service),
            ("", service),
            ("fixture", "Claude Code\"-credentials"),
            ("fixture", ""),
        ] {
            let refused = keychain_write_command(account, service, "{}").unwrap_err();
            assert_eq!(refused.code, code::AUTH, "{account:?} {service:?}");
            assert_eq!(
                refused.message,
                "钥匙串中 Claude 登录凭据的账户名无法识别，未写入"
            );
        }
        // A name of several words or of other letters is.
        assert!(keychain_write_command("fixture user", service, "{}").is_ok());
        assert!(keychain_write_command("用户", service, "{}").is_ok());
    }
    #[test]
    fn the_account_of_the_global_file_is_replaced_and_every_other_byte_kept() {
        let account = json!({"emailAddress": "new@example.invalid", "accountUuid": "fixture-new"});
        let written = r#"{"accountUuid":"fixture-new","emailAddress":"new@example.invalid"}"#;
        let text = concat!(
            "{\n",
            "  \"numStartups\": 12,\n",
            "  \"cachedUsageUtilization\": {\"five_hour\": 3},\n",
            "  \"oauthAccount\": {\n",
            "    \"accountUuid\": \"fixture-old\",\n",
            "    \"emailAddress\": \"old@example.invalid\"\n",
            "  },\n",
            "  \"modelAccessCache\": {\"fixture\": true},\n",
            "  \"projects\": {\"/fixture\": {\"b\": 2.50, \"a\": 12345678901234567890123}},\n",
            "  \"startupPrefetchedAt\": 1765432100000,\n",
            "  \"penguinModeOrgEnabled\": false\n",
            "}\n",
        );
        let kept = |account: &str| {
            format!(
                "{{\n  \"numStartups\": 12,\n{account}  \"projects\": {{\"/fixture\": {{\"b\": 2.50, \"a\": 12345678901234567890123}}}}\n}}\n"
            )
        };
        // Replaced where it was; what was kept about the account before is
        // gone, wherever in the file it was.
        assert_eq!(
            patch_profile(text, Some(&account)).unwrap(),
            kept(&format!("  \"oauthAccount\": {written},\n"))
        );
        // Taken out, for an account nothing is recorded of.
        assert_eq!(patch_profile(text, None).unwrap(), kept(""));
        // Added after the last member, in the layout the file has.
        let signed_out = kept("");
        assert_eq!(
            patch_profile(&signed_out, Some(&account)).unwrap(),
            format!(
                "{{\n  \"numStartups\": 12,\n  \"projects\": {{\"/fixture\": {{\"b\": 2.50, \"a\": 12345678901234567890123}}}},\n  \"oauthAccount\": {written}\n}}\n"
            )
        );
        assert_eq!(patch_profile(&signed_out, None).unwrap(), signed_out);
        // On one line, and with nothing else in the file.
        assert_eq!(
            patch_profile(
                r#"{"a":1,"clientDataCache":[1,2],"oauthAccount":null}"#,
                Some(&account)
            )
            .unwrap(),
            format!(r#"{{"a":1,"oauthAccount":{written}}}"#)
        );
        assert_eq!(
            patch_profile(r#"{"a":1}"#, Some(&account)).unwrap(),
            format!(r#"{{"a":1, "oauthAccount": {written}}}"#)
        );
        assert_eq!(
            patch_profile(
                r#"  {"oauthAccount": {"x": "}"}, "clientDataCache": {}}  "#,
                None
            )
            .unwrap(),
            "  {}  "
        );
        for (emptied, added) in [("{}", &account), ("{\"modelAccessCache\": {}\n}", &account)] {
            let patched = patch_profile(emptied, Some(added)).unwrap();
            let read: Value = serde_json::from_str(&patched).unwrap();
            assert_eq!(read, json!({"oauthAccount": account}), "{patched}");
        }
        // A key inside another object is not the account's.
        let nested = r#"{"projects": {"oauthAccount": 1, "modelAccessCache": 2}}"#;
        assert_eq!(patch_profile(nested, None).unwrap(), nested);

        // What cannot be told apart or read is left for Claude Code.
        for unreadable in [
            r#"{"oauthAccount": 1, "a": 2, "oauthAccount": 3}"#,
            "{\"oauthAccount\": ",
            "[]",
            "",
            "{} trailing",
        ] {
            let refused = patch_profile(unreadable, Some(&account)).unwrap_err();
            assert_eq!(refused.code, code::CLAUDE_CONFIG, "{unreadable}");
        }
    }
    #[test]
    fn the_global_file_is_written_under_its_lock_and_never_made() {
        let root = tempfile::tempdir().unwrap();
        let global = root.path().join(".claude.json");
        let account = json!({"accountUuid": "fixture-new"});
        let brief = Duration::from_millis(40);
        // No file: Claude Code makes its own when it runs.
        write_profile(&global, Some(&account), brief).unwrap();
        assert!(!global.exists());
        assert_eq!(config_lock_state(&global), "free");

        let text = "{\n  \"numStartups\": 12,\n  \"oauthAccount\": {\"accountUuid\": \"fixture-old\"}\n}\n";
        std::fs::write(&global, text).unwrap();
        // Claude Code holds the lock: the file is left to it.
        let lock = locks::config_lock(&global).unwrap().unwrap();
        std::fs::create_dir(&lock).unwrap();
        let held = config_lock_state(&global);
        assert!(
            held.starts_with("held:") && held.ends_with(":false"),
            "{held}"
        );
        let busy = write_profile(&global, Some(&account), brief).unwrap_err();
        assert_eq!(busy.code, code::BUSY);
        assert_eq!(
            busy.message,
            "Claude Code 正在改写 .claude.json，账号资料稍后再写入"
        );
        assert_eq!(std::fs::read_to_string(&global).unwrap(), text);
        assert!(lock.is_dir());
        // Left behind by something that is gone, the lock is taken over.
        let long_ago = std::time::SystemTime::now() - CONFIG_STALE - Duration::from_secs(5);
        locks::touch(&lock, long_ago).unwrap();
        let abandoned = config_lock_state(&global);
        assert!(
            abandoned.ends_with(":true") && abandoned != held,
            "{abandoned}"
        );
        write_profile(&global, Some(&account), brief).unwrap();
        assert_eq!(
            std::fs::read_to_string(&global).unwrap(),
            "{\n  \"numStartups\": 12,\n  \"oauthAccount\": {\"accountUuid\":\"fixture-new\"}\n}\n"
        );
        assert!(!lock.exists());
        assert_eq!(config_lock_state(&global), "free");
        // A file that does not read is left as it is, and so is its lock.
        std::fs::write(&global, "{\"oauthAccount\": ").unwrap();
        let refused = write_profile(&global, None, brief).unwrap_err();
        assert_eq!(refused.code, code::CLAUDE_CONFIG);
        assert_eq!(
            std::fs::read_to_string(&global).unwrap(),
            "{\"oauthAccount\": "
        );
        assert!(!lock.exists());
    }
}
