//! The CLIs of the platforms Vela serves, as installed where it runs: the
//! version each is at, the latest one, and each one's own update, run for
//! the user where that is safe and only named for them where it is not.
//!
//! A CLI is run through the entry the user runs it by, never its target: the
//! target only tells where it came from. Nothing here is sent anywhere but
//! the public addresses that say which version is the latest.
use crate::{
    errors::code,
    gateway::ClientId,
    runtime::Runtime,
    storage::{AppError, Result},
};
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;

mod latest;
mod locate;
mod output;
mod process;
mod system;

use latest::Channel;
use locate::{Action, Source};

/// One check of all the platforms asked for, latest versions included.
const CHECK_BUDGET: Duration = Duration::from_secs(40);
/// Kept back from the budget for ending what still runs when it is spent.
const CLEANUP: Duration = Duration::from_secs(4);
/// How long `--version` has, before and after an update.
const PROBE: Duration = Duration::from_secs(15);
/// How long an update has.
const UPDATE: Duration = Duration::from_secs(10 * 60);
/// How long a version manager has to say which file its shim starts.
const WHICH: Duration = Duration::from_secs(5);

static TURN: Turn = Turn(Mutex::new(None));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Updating {
    Agent,
    #[cfg(any(feature = "desktop", test))]
    Vela,
}

/// What is being updated here, one thing at a time: two platforms at once may
/// share npm, and Vela's own update restarts the app a platform's runs in.
struct Turn(Mutex<Option<Updating>>);

/// The turn, until it is dropped.
pub(crate) struct Taken<'a>(&'a Turn);

impl Turn {
    fn take(&self, what: Updating) -> Result<Taken<'_>> {
        let mut held = self.0.lock();
        let refusal = match (*held, what) {
            (None, _) => {
                *held = Some(what);
                return Ok(Taken(self));
            }
            (Some(Updating::Agent), Updating::Agent) => "另一个 Agent 正在更新，请稍候",
            #[cfg(any(feature = "desktop", test))]
            (Some(Updating::Agent), Updating::Vela) => "平台 CLI 正在更新，完成后才能更新 Vela",
            #[cfg(any(feature = "desktop", test))]
            (Some(Updating::Vela), Updating::Agent) => "Vela 正在更新，重新启动后才能更新平台 CLI",
            #[cfg(any(feature = "desktop", test))]
            (Some(Updating::Vela), Updating::Vela) => "更新正在进行",
        };
        Err(AppError::new(code::BUSY, refusal))
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        *self.0 .0.lock() = None;
    }
}

/// Keeps the platforms' updates back while Vela's own is on its way.
#[cfg(feature = "desktop")]
pub(crate) fn hold_for_vela() -> Result<Taken<'static>> {
    TURN.take(Updating::Vela)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Status {
    UpToDate,
    Available,
    /// No CLI was found.
    Missing,
    /// The installed or the latest version could not be told.
    Unknown,
    /// The CLI was found and left alone: see the note.
    Unchecked,
}

/// Where a CLI came from, as the user knows it: the manager that installed
/// it, the platform's own installer, an app, or none that is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Origin {
    Npm,
    Pnpm,
    Yarn,
    Bun,
    Volta,
    Mise,
    Homebrew,
    MacPorts,
    Scoop,
    Chocolatey,
    Winget,
    Apt,
    Dnf,
    Apk,
    Pacman,
    Rpm,
    Snap,
    Nix,
    Deno,
    Official,
    App,
    Unknown,
}

/// One platform's CLI. Paths stay here: the window learns only versions,
/// where the CLI came from and what to run.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentVersion {
    pub client: ClientId,
    pub status: Status,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub source: Option<Origin>,
    /// Whether `update_agent` runs its update.
    pub updatable: bool,
    /// What the user runs instead, where Vela does not.
    pub command: Option<String>,
    /// Why Vela leaves it to the user, or left it alone.
    pub note: Option<String>,
    /// What could not be told, and why.
    pub error: Option<String>,
}

impl AgentVersion {
    fn new(client: ClientId) -> Self {
        Self {
            client,
            status: Status::Unknown,
            installed: None,
            latest: None,
            source: None,
            updatable: false,
            command: None,
            note: None,
            error: None,
        }
    }
}

/// How an update went, as the versions read before and after it tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UpdateStatus {
    /// Both versions were read, and the one after is higher.
    Updated,
    /// The update said it succeeded, and the version stayed.
    Unchanged,
    /// The update said it succeeded, and the version went down.
    Downgraded,
    /// The update said it succeeded, and a version could not be read: see
    /// the error.
    Unverified,
    Failed,
    TimedOut,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateOutcome {
    pub client: ClientId,
    pub status: UpdateStatus,
    pub before: Option<String>,
    pub after: Option<String>,
    pub code: Option<i32>,
    /// The end of what the update printed, masked, where it did not update.
    pub output: Option<String>,
    /// Which version could not be read, and why.
    pub error: Option<String>,
    /// The platform as checked again once the update was done: what the
    /// window shows of it from then on.
    pub version: Option<AgentVersion>,
}

/// What each platform's CLI is called and how it is updated.
struct Spec {
    /// The names it is looked for by, on this system.
    pub names: &'static [&'static str],
    /// The npm packages that install it, today's first.
    pub packages: &'static [&'static str],
    /// What the user runs to update it where Vela does not.
    pub command: &'static str,
}

fn spec(client: ClientId) -> Spec {
    let names = |unix: &'static [&'static str], windows: &'static [&'static str]| {
        if cfg!(windows) {
            windows
        } else {
            unix
        }
    };
    match client {
        ClientId::Codex => Spec {
            names: names(&["codex"], &["codex.exe", "codex.cmd"]),
            packages: &["@openai/codex"],
            command: "codex update",
        },
        ClientId::Claude => Spec {
            names: names(&["claude"], &["claude.exe", "claude.cmd"]),
            packages: &["@anthropic-ai/claude-code"],
            command: "claude update",
        },
        ClientId::Agy => Spec {
            names: names(&["agy"], &["agy.exe", "agy.cmd"]),
            packages: &[],
            command: "agy update",
        },
        ClientId::Grok => Spec {
            names: names(&["grok"], &["grok.exe", "grok.cmd"]),
            packages: &["@xai-official/grok"],
            command: "grok update",
        },
        ClientId::Dsh => Spec {
            names: names(&["dsh"], &["dsh.cmd", "dsh.exe"]),
            packages: &["@deepseek-ai/dsh"],
            command: "npm install -g @deepseek-ai/dsh@latest",
        },
        ClientId::Pi => Spec {
            names: names(&["pi"], &["pi.cmd", "pi.exe"]),
            packages: &[
                "@earendil-works/pi-coding-agent",
                "@mariozechner/pi-coding-agent",
            ],
            command: "pi update",
        },
    }
}

/// The directories the platforms keep their files in, as Vela knows them,
/// the Codex CLI chosen in the settings, and where the managers a CLI may
/// come from keep theirs.
#[derive(Clone, Debug, Default)]
struct Places {
    pub codex: PathBuf,
    pub claude: PathBuf,
    pub grok: PathBuf,
    pub dsh: PathBuf,
    pub pi: PathBuf,
    pub codex_cli: Option<PathBuf>,
    pub managers: Managers,
}

impl Places {
    fn of(r: &Runtime) -> Result<Self> {
        Ok(Self {
            codex: r.home(ClientId::Codex)?,
            claude: r.home(ClientId::Claude)?,
            grok: r.home(ClientId::Grok)?,
            dsh: r.home(ClientId::Dsh)?,
            pi: r.home(ClientId::Pi)?,
            codex_cli: chosen(locate::as_root(), || r.core.lock().preferences().cli_path),
            managers: Managers::here(),
        })
    }
}

/// Where the managers a CLI may come from keep their files, as their own
/// variables or their defaults say.
#[derive(Clone, Debug, Default)]
struct Managers {
    /// What the system's package records are under: `/` but in tests.
    pub root: PathBuf,
    pub volta: Option<PathBuf>,
    pub mise: Option<PathBuf>,
    pub asdf: Option<PathBuf>,
    pub nodenv: Option<PathBuf>,
    pub bun: Option<PathBuf>,
}

impl Managers {
    fn here() -> Self {
        let home = dirs::home_dir();
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let under = |path: &str| home.as_ref().map(|home| home.join(path));
        let local = |name: &str| dirs::data_local_dir().map(|dir| dir.join(name));
        Self {
            root: PathBuf::from("/"),
            volta: var("VOLTA_HOME").or_else(|| {
                if cfg!(windows) {
                    local("Volta")
                } else {
                    under(".volta")
                }
            }),
            mise: var("MISE_DATA_DIR")
                .or_else(|| var("XDG_DATA_HOME").map(|data| data.join("mise")))
                .or_else(|| {
                    if cfg!(windows) {
                        local("mise")
                    } else {
                        under(".local/share/mise")
                    }
                }),
            asdf: var("ASDF_DATA_DIR").or_else(|| under(".asdf")),
            nodenv: var("NODENV_ROOT").or_else(|| under(".nodenv")),
            bun: var("BUN_INSTALL").or_else(|| under(".bun")),
        }
    }
}

/// The Codex CLI chosen in the settings, which Vela's login runs too, where
/// one is. Root never reads it: the settings are not root's alone.
fn chosen(root: bool, configured: impl FnOnce() -> String) -> Option<PathBuf> {
    if root {
        return None;
    }
    Some(configured())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// What a platform's own settings say about its updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Settings {
    pub channel: Channel,
    /// Claude Code was told to refuse every update.
    pub disabled: bool,
}

/// The installed and latest versions of `clients`, the platforms the
/// instance has on, all at once and within one budget. A platform that
/// cannot be told says why in its own entry.
pub(crate) async fn check_agent_versions(
    r: &Runtime,
    clients: Vec<ClientId>,
) -> Result<Vec<AgentVersion>> {
    let mut asked: Vec<ClientId> = Vec::new();
    for client in clients {
        if !asked.contains(&client) {
            asked.push(client);
        }
    }
    let places = Places::of(r)?;
    let deadline = Instant::now() + CHECK_BUDGET - CLEANUP;
    let checks = asked
        .into_iter()
        .map(|client| check(client, places.clone(), deadline));
    Ok(futures_util::future::join_all(checks).await)
}

/// A version read from a CLI, or why it could not be.
type Probed = std::result::Result<semver::Version, &'static str>;

async fn check(client: ClientId, places: Places, deadline: Instant) -> AgentVersion {
    if client == ClientId::Dsh {
        return check_dsh(places, deadline).await;
    }
    let (found, settings) = match look(client, places, deadline).await {
        Ok(looked) => looked,
        Err(absent) => return missing(client, absent),
    };
    let probing = async {
        match found.refused {
            Some(_) => None,
            None => Some(probe(client, &found, deadline).await),
        }
    };
    let (installed, told) =
        tokio::join!(probing, latest::fetch(client, settings.channel, deadline));
    let view = described(client, &found, settings, installed, told);
    if client == ClientId::Pi {
        if let Some(version) = view.installed.clone() {
            forget_pi(Some(version)).await;
        }
    }
    view
}

/// The CLI of `client` and what its platform's settings say, looked for
/// off the runtime; a version manager asked for its shim's file by
/// `deadline`.
async fn look(
    client: ClientId,
    places: Places,
    deadline: Instant,
) -> std::result::Result<(locate::Found, Settings), locate::Absent> {
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let which = |tool: &Path, name: &str, env: &[(&'static str, OsString)]| {
            which(&handle, tool, name, env, deadline)
        };
        let found = locate::find(client, &places, &which)?;
        let settings = settings(client, &places, &found.source);
        Ok((found, settings))
    })
    .await
    .unwrap_or(Err(locate::Absent::Nowhere))
}

/// The file a version manager says its shim of `name` starts, from
/// `<tool> which <name>`, waited for off the runtime with little time.
/// Never as root: the manager would be the user's.
fn which(
    handle: &tokio::runtime::Handle,
    tool: &Path,
    name: &str,
    env: &[(&'static str, OsString)],
    deadline: Instant,
) -> Option<PathBuf> {
    if locate::as_root() {
        return None;
    }
    let argv = [tool.into(), OsString::from("which"), name.into()];
    let command = process::command(&argv, &[tool], env);
    let deadline = deadline.min(Instant::now() + WHICH);
    let ran = handle.block_on(process::run(command, deadline)).ok()?;
    if !ran.success {
        return None;
    }
    let printed = String::from_utf8_lossy(&ran.out.head);
    let path = PathBuf::from(
        printed
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())?,
    );
    (path.is_absolute() && path.is_file()).then_some(path)
}

fn missing(client: ClientId, absent: locate::Absent) -> AgentVersion {
    let mut view = AgentVersion::new(client);
    view.status = Status::Missing;
    if absent != locate::Absent::Nowhere {
        view.error = Some(absent.message(client));
    }
    view
}

/// What is said of the CLI found: the version it was read at, unless it was
/// left alone, what the latest is, and what Vela does about its update.
fn described(
    client: ClientId,
    found: &locate::Found,
    settings: Settings,
    installed: Option<Probed>,
    told: latest::Told,
) -> AgentVersion {
    let mut view = AgentVersion::new(client);
    view.source = Some(found.source.origin());
    let mut errors = Vec::new();
    let installed = match installed {
        Some(Ok(version)) => Some(version),
        Some(Err(error)) => {
            errors.push(error);
            None
        }
        None => None,
    };
    errors.extend(told.error);
    let latest = told.latest;
    view.installed = installed.as_ref().map(ToString::to_string);
    view.latest = latest.as_ref().map(|latest| latest.version.to_string());
    view.status = match found.refused {
        Some(_) => Status::Unchecked,
        None => verdict(
            installed.as_ref(),
            latest.as_ref().map(|latest| &latest.version),
            told.error.is_none(),
        ),
    };
    let wanted = latest.as_ref().and_then(|latest| latest.package.as_deref());
    match locate::action(client, found, locate::as_root(), settings.disabled, wanted) {
        Action::Run(_) => view.updatable = found.refused.is_none(),
        Action::Manual { command, note } => {
            view.command = command;
            view.note = note;
        }
    }
    if let Some(refused) = found.refused {
        view.note = Some(refused.to_owned());
    }
    if !errors.is_empty() {
        view.error = Some(errors.join("；"));
    }
    view
}

/// DSH is told from its files, never run: it has no update of its own.
/// Where the gateway's search finds none, it is looked for where the other
/// CLIs are, off the PATH an app opened from the desktop has, and told as
/// they are.
async fn check_dsh(places: Places, deadline: Instant) -> AgentVersion {
    let mut view = AgentVersion::new(ClientId::Dsh);
    let handle = tokio::runtime::Handle::current();
    let found = tokio::task::spawn_blocking(move || {
        let which = |tool: &Path, name: &str, env: &[(&'static str, OsString)]| {
            which(&handle, tool, name, env, deadline)
        };
        dsh_found(&places, &which)
    })
    .await
    .unwrap_or(Err(locate::Absent::Nowhere));
    let (installed, source) = match found {
        Ok(found) => found,
        Err(absent) => return missing(ClientId::Dsh, absent),
    };
    let told = latest::fetch(ClientId::Dsh, Channel::Latest, deadline).await;
    view.installed = Some(installed.to_string());
    view.source = Some(source.origin());
    view.status = verdict(
        Some(&installed),
        told.latest.as_ref().map(|latest| &latest.version),
        told.error.is_none(),
    );
    view.latest = told.latest.map(|latest| latest.version.to_string());
    view.error = told.error.map(str::to_owned);
    if let Action::Manual { command, note } = locate::dsh_action(&source) {
        view.command = command;
        view.note = note;
    }
    view
}

/// The version of the DSH found and where it came from: the one the
/// gateway's search finds, told by the file that gave its version; else the
/// one the other CLIs' search finds, told as they are, its version read from
/// the files it leads to.
fn dsh_found(
    places: &Places,
    which: locate::Which,
) -> std::result::Result<(semver::Version, Source), locate::Absent> {
    use crate::gateway::dsh::official;
    if let Some((installed, file)) = official::installed(&places.dsh) {
        return Ok((installed, locate::dsh_source(&file)));
    }
    let entry = locate::entry(spec(ClientId::Dsh).names).ok_or(locate::Absent::Nowhere)?;
    let (_, install) = locate::located(ClientId::Dsh, &entry, places, which)?;
    let (installed, file) =
        official::installed_from(&install.target).ok_or(locate::Absent::Nowhere)?;
    let source = match install.source {
        Source::Unknown => locate::dsh_source(&file),
        source => source,
    };
    Ok((installed, source))
}

/// Whether there is a newer version than the one installed. Prereleases
/// count, so DSH's `-rc` releases compare as npm orders them. Unless every
/// address told, `latest` may not be the latest: only a higher one says
/// anything then.
fn verdict(
    installed: Option<&semver::Version>,
    latest: Option<&semver::Version>,
    told_all: bool,
) -> Status {
    match (installed, latest) {
        (Some(installed), Some(latest)) if latest > installed => Status::Available,
        (Some(_), Some(_)) if told_all => Status::UpToDate,
        _ => Status::Unknown,
    }
}

/// Runs the update of `client`'s CLI where it is safe to, then reads its
/// version again through the same entry: only a higher one is an update.
/// One runs at a time; a server running as root runs none.
pub(crate) async fn update_agent(r: &Runtime, client: ClientId) -> Result<UpdateOutcome> {
    let _turn = TURN.take(Updating::Agent)?;
    if locate::as_root() {
        return Err(AppError::new(
            code::UNSUPPORTED,
            "以 root 运行的实例只检测、不执行更新，请以该用户身份更新",
        ));
    }
    if client == ClientId::Dsh {
        return Err(AppError::new(
            code::UNSUPPORTED,
            "DSH 没有自身的更新命令，请按提示手动更新",
        ));
    }
    let (found, settings) = look(client, Places::of(r)?, Instant::now() + PROBE)
        .await
        .map_err(|absent| AppError::new(code::CLI, &absent.message(client)))?;
    if let Some(refused) = found.refused {
        return Err(AppError::new(code::UNSUPPORTED, refused));
    }
    let argv = match locate::action(client, &found, false, settings.disabled, None) {
        Action::Run(argv) => argv,
        Action::Manual { command, note } => {
            let mut message = note.unwrap_or_else(|| "请手动更新".into());
            if let Some(command) = command {
                message = format!("{message}：{command}");
            }
            return Err(AppError::new(code::UNSUPPORTED, &message));
        }
    };
    // The latest is asked for while the update runs: the platform is told
    // again from both once it is done, the window's row with it.
    let ((mut outcome, after), told) = tokio::join!(
        perform(client, &found, &argv, UPDATE),
        latest::fetch(client, settings.channel, Instant::now() + PROBE),
    );
    outcome.version = Some(described(client, &found, settings, Some(after), told));
    if client == ClientId::Pi {
        forget_pi(outcome.after.clone()).await;
    }
    Ok(outcome)
}

/// Runs `argv`, an update, between two reads of the version the entry of
/// `found` reports; the second read comes back with it. The update has the
/// programs of the manager that installed it ahead on the path.
async fn perform(
    client: ClientId,
    found: &locate::Found,
    argv: &[OsString],
    limit: Duration,
) -> (UpdateOutcome, Probed) {
    let before = probe(client, found, Instant::now() + PROBE).await;
    let program = PathBuf::from(&argv[0]);
    let mut first = vec![program.as_path(), found.entry.as_path()];
    first.extend(found.tool.as_deref());
    first.extend(found.path.iter().map(PathBuf::as_path));
    let command = process::command(argv, &first, &found.env);
    let ran = process::run(command, Instant::now() + limit).await;
    let after = probe(client, found, Instant::now() + PROBE).await;
    (outcome(client, &before, &after, ran), after)
}

/// An update that ran through is `Updated` only where both versions were
/// read and the one after is higher.
fn outcome(
    client: ClientId,
    before: &Probed,
    after: &Probed,
    ran: std::io::Result<process::Ran>,
) -> UpdateOutcome {
    let mut outcome = UpdateOutcome {
        client,
        status: UpdateStatus::Failed,
        before: before.as_ref().ok().map(ToString::to_string),
        after: after.as_ref().ok().map(ToString::to_string),
        code: None,
        output: None,
        error: None,
        version: None,
    };
    let ran = match ran {
        Ok(ran) => ran,
        Err(_) => {
            outcome.output = Some("无法启动更新命令".into());
            return outcome;
        }
    };
    outcome.code = ran.code;
    outcome.status = if ran.timed_out {
        UpdateStatus::TimedOut
    } else if !ran.success {
        UpdateStatus::Failed
    } else {
        match (before, after) {
            (Ok(before), Ok(after)) if after > before => UpdateStatus::Updated,
            (Ok(before), Ok(after)) if after == before => UpdateStatus::Unchanged,
            (Ok(_), Ok(_)) => UpdateStatus::Downgraded,
            (Err(error), _) => {
                outcome.error = Some(format!("更新前{error}"));
                UpdateStatus::Unverified
            }
            (_, Err(error)) => {
                outcome.error = Some(format!("更新后{error}"));
                UpdateStatus::Unverified
            }
        }
    };
    if outcome.status != UpdateStatus::Updated {
        outcome.output = output::report(&ran.out, &ran.err, &output::homes());
    }
    outcome
}

/// The version `<entry> --version` prints, read the way `client` prints it,
/// with what a shim it is started through needs.
async fn probe(
    client: ClientId,
    found: &locate::Found,
    deadline: Instant,
) -> std::result::Result<semver::Version, &'static str> {
    let entry = found.entry.as_path();
    let argv = [entry.as_os_str().to_owned(), OsString::from("--version")];
    let mut first = vec![entry];
    first.extend(found.path.iter().map(PathBuf::as_path));
    let mut extra = found.env.clone();
    extra.extend(
        process::QUIET
            .iter()
            .map(|(name, value)| (*name, OsString::from(value))),
    );
    let command = process::command(&argv, &first, &extra);
    let ran = process::run(command, deadline)
        .await
        .map_err(|_| "无法运行命令行程序")?;
    if ran.timed_out {
        return Err("读取已装版本超时");
    }
    if !ran.success {
        return Err("读取已装版本失败");
    }
    let read = [&ran.out.head, &ran.err.head]
        .into_iter()
        .find_map(|printed| version(client, &String::from_utf8_lossy(printed)));
    read.ok_or("无法识别已装版本")
}

/// The version in what `--version` printed: `codex-cli 0.175.0`,
/// `2.1.346 (Claude Code)`, `grok 1.0.106 (f5c6f2a85b5a)`, `1.10.0`.
fn version(client: ClientId, printed: &str) -> Option<semver::Version> {
    let line = printed
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let mut words = line.split_whitespace();
    let word = match client {
        ClientId::Codex => {
            let first = words.next()?;
            if first.starts_with("codex") {
                words.next()?
            } else {
                first
            }
        }
        ClientId::Grok => {
            let first = words.next()?;
            if first.eq_ignore_ascii_case("grok") {
                words.next()?
            } else {
                first
            }
        }
        ClientId::Claude | ClientId::Pi | ClientId::Dsh => words.next()?,
        // How agy prints its version is not documented: the first version
        // anywhere in it.
        ClientId::Agy => {
            static ANY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?")
                    .unwrap()
            });
            ANY.find(printed)?.as_str()
        }
    };
    semver::Version::parse(word.trim_start_matches('v')).ok()
}

/// What the platform's own settings say: Claude Code's channel, unless its
/// cask names one, and whether it refuses updates; Grok's channel.
fn settings(client: ClientId, places: &Places, source: &Source) -> Settings {
    match client {
        ClientId::Claude => {
            let raw = locate::small(&places.claude.join("settings.json"));
            let mut settings = claude_settings(raw.as_deref());
            if let Source::Brew {
                cask: true, name, ..
            } = source
            {
                settings.channel = if name.ends_with("@latest") {
                    Channel::Latest
                } else {
                    Channel::Stable
                };
            }
            settings
        }
        ClientId::Grok => Settings {
            channel: grok_channel(locate::small(&places.grok.join("config.toml")).as_deref()),
            disabled: false,
        },
        _ => Settings::default(),
    }
}

fn claude_settings(raw: Option<&str>) -> Settings {
    let value = raw
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .unwrap_or_default();
    let disabled = match &value["env"]["DISABLE_UPDATES"] {
        serde_json::Value::String(s) => {
            !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false")
        }
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64() != Some(0.0),
        _ => false,
    };
    Settings {
        channel: if value["autoUpdatesChannel"] == "stable" {
            Channel::Stable
        } else {
            Channel::Latest
        },
        disabled,
    }
}

fn grok_channel(raw: Option<&str>) -> Channel {
    let alpha = raw
        .and_then(|raw| raw.parse::<toml_edit::DocumentMut>().ok())
        .is_some_and(|doc| {
            doc.get("cli")
                .and_then(|cli| cli.get("channel"))
                .and_then(|channel| channel.as_str())
                == Some("alpha")
        });
    if alpha {
        Channel::Alpha
    } else {
        Channel::Stable
    }
}

/// Lets the pi gateway's page and `User-Agent` find pi again where its
/// version is no longer the one they found.
async fn forget_pi(seen: Option<String>) {
    let _ = tokio::task::spawn_blocking(move || crate::pi_version::forget(seen.as_deref())).await;
}

#[cfg(test)]
mod tests;
