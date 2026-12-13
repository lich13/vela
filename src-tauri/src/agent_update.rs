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

/// One update at a time, whichever platform: two at once may share npm.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

/// Where a CLI came from, as the user knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Origin {
    Npm,
    Homebrew,
    Official,
    Winget,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UpdateStatus {
    /// The version went up.
    Updated,
    /// The update said it succeeded, and the version stayed.
    Unchanged,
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

/// The directories the platforms keep their files in, as Vela knows them.
#[derive(Clone, Debug, Default)]
struct Places {
    pub codex: PathBuf,
    pub claude: PathBuf,
    pub grok: PathBuf,
    pub dsh: PathBuf,
    pub pi: PathBuf,
}

impl Places {
    fn of(r: &Runtime) -> Result<Self> {
        Ok(Self {
            codex: r.home(ClientId::Codex)?,
            claude: r.home(ClientId::Claude)?,
            grok: r.home(ClientId::Grok)?,
            dsh: r.home(ClientId::Dsh)?,
            pi: r.home(ClientId::Pi)?,
        })
    }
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

async fn check(client: ClientId, places: Places, deadline: Instant) -> AgentVersion {
    let mut view = AgentVersion::new(client);
    if client == ClientId::Dsh {
        check_dsh(&mut view, places, deadline).await;
        return view;
    }
    let looked = {
        let places = places.clone();
        tokio::task::spawn_blocking(move || {
            locate::find(client, &places).map(|found| {
                let settings = settings(client, &places, &found.source);
                (found, settings)
            })
        })
        .await
    };
    let Ok(Some((found, settings))) = looked else {
        view.status = Status::Missing;
        return view;
    };
    view.source = Some(found.source.origin());
    let probing = async {
        match found.refused {
            Some(_) => None,
            None => Some(probe(client, &found.entry, deadline).await),
        }
    };
    let (installed, latest) =
        tokio::join!(probing, latest::fetch(client, settings.channel, deadline));
    let mut errors = Vec::new();
    let installed = match installed {
        Some(Ok(version)) => Some(version),
        Some(Err(error)) => {
            errors.push(error);
            None
        }
        None => None,
    };
    let latest = match latest {
        Ok(latest) => Some(latest),
        Err(error) => {
            errors.push(error);
            None
        }
    };
    view.installed = installed.as_ref().map(ToString::to_string);
    view.latest = latest.as_ref().map(|latest| latest.version.to_string());
    if client == ClientId::Pi {
        if let Some(version) = view.installed.clone() {
            forget_pi(Some(version)).await;
        }
    }
    view.status = match found.refused {
        Some(_) => Status::Unchecked,
        None => verdict(
            installed.as_ref(),
            latest.as_ref().map(|latest| &latest.version),
        ),
    };
    let wanted = latest.as_ref().and_then(|latest| latest.package.as_deref());
    match locate::action(client, &found, locate::as_root(), settings.disabled, wanted) {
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
async fn check_dsh(view: &mut AgentVersion, places: Places, deadline: Instant) {
    let home = places.dsh;
    let found =
        tokio::task::spawn_blocking(move || crate::gateway::dsh::official::installed(&home))
            .await
            .ok()
            .flatten();
    let Some((installed, file)) = found else {
        view.status = Status::Missing;
        return;
    };
    let source = locate::dsh_source(&file);
    let latest = latest::fetch(ClientId::Dsh, Channel::Latest, deadline).await;
    view.installed = Some(installed.to_string());
    view.source = Some(source.origin());
    match latest {
        Ok(latest) => {
            view.status = verdict(Some(&installed), Some(&latest.version));
            view.latest = Some(latest.version.to_string());
        }
        Err(error) => view.error = Some(error.to_owned()),
    }
    if let Action::Manual { command, note } = locate::dsh_action(&source) {
        view.command = command;
        view.note = note;
    }
}

/// Whether there is a newer version than the one installed. Prereleases
/// count, so DSH's `-rc` releases compare as npm orders them.
fn verdict(installed: Option<&semver::Version>, latest: Option<&semver::Version>) -> Status {
    match (installed, latest) {
        (Some(installed), Some(latest)) if latest > installed => Status::Available,
        (Some(_), Some(_)) => Status::UpToDate,
        _ => Status::Unknown,
    }
}

/// Runs the update of `client`'s CLI where it is safe to, then reads its
/// version again through the same entry: only a higher one is an update.
/// One runs at a time; a server running as root runs none.
pub(crate) async fn update_agent(r: &Runtime, client: ClientId) -> Result<UpdateOutcome> {
    let _turn = TURN
        .try_lock()
        .map_err(|_| AppError::new(code::BUSY, "另一个 Agent 正在更新，请稍候"))?;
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
    let places = Places::of(r)?;
    let looked = tokio::task::spawn_blocking(move || {
        locate::find(client, &places).map(|found| {
            let settings = settings(client, &places, &found.source);
            (found, settings)
        })
    })
    .await
    .ok()
    .flatten();
    let (found, settings) = looked.ok_or_else(|| {
        AppError::new(code::CLI, &format!("未找到 {} 的命令行程序", client.name()))
    })?;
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
    let outcome = perform(client, &found.entry, &argv, UPDATE).await;
    if client == ClientId::Pi {
        forget_pi(outcome.after.clone()).await;
    }
    Ok(outcome)
}

/// Runs `argv`, an update, between two reads of the version `entry` reports.
async fn perform(
    client: ClientId,
    entry: &Path,
    argv: &[OsString],
    limit: Duration,
) -> UpdateOutcome {
    let before = probe(client, entry, Instant::now() + PROBE).await.ok();
    let program = PathBuf::from(&argv[0]);
    let command = process::command(argv, &[program.as_path(), entry], &[]);
    let ran = process::run(command, Instant::now() + limit).await;
    let after = probe(client, entry, Instant::now() + PROBE).await.ok();
    outcome(client, before, after, ran)
}

fn outcome(
    client: ClientId,
    before: Option<semver::Version>,
    after: Option<semver::Version>,
    ran: std::io::Result<process::Ran>,
) -> UpdateOutcome {
    let mut outcome = UpdateOutcome {
        client,
        status: UpdateStatus::Failed,
        before: before.as_ref().map(ToString::to_string),
        after: after.as_ref().map(ToString::to_string),
        code: None,
        output: None,
    };
    match ran {
        Err(_) => outcome.output = Some("无法启动更新命令".into()),
        Ok(ran) => {
            outcome.code = ran.code;
            outcome.status = if ran.timed_out {
                UpdateStatus::TimedOut
            } else if !ran.success {
                UpdateStatus::Failed
            } else if after > before {
                UpdateStatus::Updated
            } else {
                UpdateStatus::Unchanged
            };
            if outcome.status != UpdateStatus::Updated {
                outcome.output = output::report(&ran.out, &ran.err);
            }
        }
    }
    outcome
}

/// The version `entry --version` prints, read the way `client` prints it.
async fn probe(
    client: ClientId,
    entry: &Path,
    deadline: Instant,
) -> std::result::Result<semver::Version, &'static str> {
    let argv = [entry.as_os_str().to_owned(), OsString::from("--version")];
    let command = process::command(&argv, &[entry], process::QUIET);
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
