//! Where a platform's CLI is, where it came from, and what may be run of it.
use super::{spec, Origin, Places};
use crate::gateway::ClientId;
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

/// A script launcher is read for what it starts; nothing larger is one.
const SCRIPT_LIMIT: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// Installed by npm, as `package`.
    Npm {
        package: &'static str,
    },
    /// A formula or, with `cask`, a cask of the Homebrew at `prefix`.
    Brew {
        prefix: String,
        cask: bool,
        name: String,
    },
    /// The platform's own installer.
    Official,
    /// WinGet's package `id`.
    Winget {
        id: String,
    },
    /// Inside an app, which updates it.
    App,
    Unknown,
}

impl Source {
    pub(super) fn origin(&self) -> Origin {
        match self {
            Self::Npm { .. } => Origin::Npm,
            Self::Brew { .. } => Origin::Homebrew,
            Self::Official => Origin::Official,
            Self::Winget { .. } => Origin::Winget,
            Self::App => Origin::App,
            Self::Unknown => Origin::Unknown,
        }
    }
}

/// A CLI found: the entry it is run by and the file that entry leads to.
#[derive(Debug)]
pub(super) struct Found {
    pub entry: PathBuf,
    pub source: Source,
    /// Why it is not run at all, where it is not.
    pub refused: Option<&'static str>,
    /// Whether the directory of its target can be written.
    pub writable: bool,
    /// The `brew` of the Homebrew it came from, where there is one.
    pub brew: Option<PathBuf>,
}

/// What Vela does about an update.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Runs these, the program first.
    Run(Vec<OsString>),
    /// Leaves it to the user: what to run, where there is a command, and why.
    Manual {
        command: Option<String>,
        note: Option<String>,
    },
}

/// Why no CLI was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Absent {
    /// None where CLIs are looked for.
    Nowhere,
    /// The Codex CLI chosen in the settings is not there.
    Chosen,
}

impl Absent {
    pub(super) fn message(self, client: ClientId) -> String {
        match self {
            Self::Nowhere => format!("未找到 {} 的命令行程序", client.name()),
            Self::Chosen => "设置中选择的 Codex CLI 不存在，请重新选择".into(),
        }
    }
}

/// The CLI of `client` the user would run: for Codex the one chosen in the
/// settings, where one is, as Vela's login runs it; otherwise the one
/// `find_cli` finds. A chosen one that is not there is not stood in for.
pub(super) fn find(client: ClientId, places: &Places) -> Result<Found, Absent> {
    let entry = match (client, &places.codex_cli) {
        (ClientId::Codex, Some(chosen)) if chosen.is_absolute() && chosen.is_file() => {
            chosen.clone()
        }
        (ClientId::Codex, Some(_)) => return Err(Absent::Chosen),
        _ => crate::login::find_cli(spec(client).names).ok_or(Absent::Nowhere)?,
    };
    let real = std::fs::canonicalize(&entry).unwrap_or_else(|_| entry.clone());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let (source, target) = classify(client, &entry, &real, places, home.as_deref());
    let refused = refusal(&entry, &real, &source, euid());
    let writable = target.parent().is_some_and(writable);
    let brew = match &source {
        Source::Brew { prefix, .. } => {
            Some(Path::new(prefix).join("bin").join("brew")).filter(|brew| brew.is_file())
        }
        _ => None,
    };
    Ok(Found {
        entry,
        source,
        refused,
        writable,
        brew,
    })
}

/// Where a CLI reached through `entry` came from, and the file an update of
/// it writes beside. A script that only starts another copy of the CLI, as
/// one put in a shared directory for other users does, is told by that copy,
/// one step deep; it is still run through the script.
pub(super) fn classify(
    client: ClientId,
    entry: &Path,
    real: &Path,
    places: &Places,
    home: Option<&Path>,
) -> (Source, PathBuf) {
    let source = known(client, entry, real, places);
    if source != Source::Unknown {
        return (source, real.to_owned());
    }
    let Some(text) = script(real) else {
        return (Source::Unknown, real.to_owned());
    };
    let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    for path in started(client, &text, home) {
        let Ok(target) = std::fs::canonicalize(&path) else {
            continue;
        };
        if target != real && target.is_file() && copies.iter().all(|(_, seen)| *seen != target) {
            copies.push((path, target));
        }
    }
    // More than one copy started leaves which one runs to the script.
    match copies.as_slice() {
        [(path, target)] => match known(client, path, target, places) {
            Source::Unknown => (Source::Unknown, real.to_owned()),
            source => (source, target.clone()),
        },
        _ => (Source::Unknown, real.to_owned()),
    }
}

/// Where a CLI came from, told by its entry and the file it leads to alone.
fn known(client: ClientId, entry: &Path, real: &Path, places: &Places) -> Source {
    match by_path(client, entry, real, places, |package| {
        entry
            .parent()
            .is_some_and(|dir| dir.join("node_modules").join(package).is_dir())
    }) {
        Source::Unknown => script(real).map_or(Source::Unknown, |text| by_script(client, &text)),
        known => known,
    }
}

/// The copies of the CLI a script names by path: absolute paths, or paths
/// under `$HOME`, that end in one of the CLI's names. Comments are passed
/// over, and a `$HOME` with no home to stand for.
pub(super) fn started(client: ClientId, text: &str, home: Option<&Path>) -> Vec<PathBuf> {
    static PATH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?:^|[\s"'=(])((?:\$\{HOME\}|\$HOME)?/[^\s"'`;|&<>()$:]+)"#).unwrap()
    });
    let names = spec(client).names;
    let mut found: Vec<PathBuf> = Vec::new();
    for line in text.lines().map(str::trim_start) {
        if line.starts_with('#') {
            continue;
        }
        for capture in PATH.captures_iter(line) {
            let token = &capture[1];
            let path = match token
                .strip_prefix("${HOME}")
                .or_else(|| token.strip_prefix("$HOME"))
            {
                Some(rest) => match home {
                    Some(home) => home.join(rest.trim_start_matches('/')),
                    None => continue,
                },
                None => PathBuf::from(token),
            };
            let named = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| names.contains(&name));
            if named && !found.contains(&path) {
                found.push(path);
            }
        }
    }
    found
}

/// A path as one string with forward slashes, for telling it apart.
fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    // `canonicalize` on Windows answers `\\?\C:\…`.
    match text.strip_prefix("//?/") {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

fn under(path: &str, dir: &Path) -> bool {
    let dir = slashed(dir);
    let dir = dir.trim_end_matches('/');
    !dir.is_empty()
        && path.as_bytes().get(dir.len()) == Some(&b'/')
        && path
            .get(..dir.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(dir))
}

/// Where a CLI came from, told by the entry and the file it leads to. A
/// Windows `.cmd` leads nowhere: npm writes one beside the package it starts,
/// so it is npm's only where that package is there, as `beside` says.
pub(super) fn by_path(
    client: ClientId,
    entry: &Path,
    real: &Path,
    places: &Places,
    beside: impl Fn(&str) -> bool,
) -> Source {
    let path = slashed(real);
    let lower = path.to_ascii_lowercase();
    if let Some(at) = lower.find("/winget/packages/") {
        let folder = path[at + "/winget/packages/".len()..]
            .split('/')
            .next()
            .unwrap_or_default();
        let id = folder.split('_').next().unwrap_or_default();
        if !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return Source::Winget { id: id.to_owned() };
        }
    }
    if let Some(brew) = brew_in(&path) {
        return brew;
    }
    let packages = spec(client).packages;
    for package in packages {
        let marker = format!("/node_modules/{package}");
        let mut from = 0;
        while let Some(at) = lower[from..].find(&marker) {
            let end = from + at + marker.len();
            // The package itself, or one of its platform packages.
            if matches!(lower.as_bytes().get(end), None | Some(b'/') | Some(b'-')) {
                return Source::Npm { package };
            }
            from = end;
        }
    }
    let cmd = entry
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
    if cmd {
        return packages
            .iter()
            .find(|package| beside(package))
            .map_or(Source::Unknown, |package| Source::Npm { package });
    }
    let official = match client {
        ClientId::Claude => {
            // Its native installer on Windows puts the binary itself there.
            lower.contains("/claude/versions/") || lower.ends_with("/.local/bin/claude.exe")
        }
        ClientId::Codex => {
            under(&path, &places.codex.join("packages").join("standalone"))
                || lower.contains("/packages/standalone/releases/")
                || lower.contains("/programs/openai/codex/")
        }
        ClientId::Grok => {
            under(&path, &places.grok.join("downloads"))
                || under(&path, &places.grok.join("bin"))
                || lower.contains("/.grok/downloads/")
                || lower.contains("/.grok/bin/")
        }
        ClientId::Pi => {
            under(&path, &places.pi.join("install")) || lower.contains("/.pi/agent/install/")
        }
        ClientId::Agy => {
            lower.ends_with("/.local/bin/agy") || lower.contains("/appdata/local/agy/bin/")
        }
        ClientId::Dsh => false,
    };
    if official {
        Source::Official
    } else {
        Source::Unknown
    }
}

/// A formula or cask of Homebrew in `path`, its `Cellar/<name>` or
/// `Caskroom/<name>`. Node's own formula holds npm's packages, not a CLI.
fn brew_in(path: &str) -> Option<Source> {
    static BREW: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(/[^\s"'=:]*?)/(Caskroom|Cellar)/([A-Za-z0-9][A-Za-z0-9@._+-]*)/"#)
            .unwrap()
    });
    let found = BREW.captures(path)?;
    let name = &found[3];
    if &found[2] == "Cellar" && (name == "node" || name.starts_with("node@")) {
        return None;
    }
    Some(Source::Brew {
        prefix: found[1].to_owned(),
        cask: &found[2] == "Caskroom",
        name: name.to_owned(),
    })
}

/// Where a script launcher leads: Homebrew wraps some casks in one, and
/// pi's own installer starts the release it manages from one.
pub(super) fn by_script(client: ClientId, text: &str) -> Source {
    if let Some(brew) = brew_in(text) {
        return brew;
    }
    if client == ClientId::Pi && text.contains("PI_MANAGED_INSTALL_ROOT") {
        return Source::Official;
    }
    Source::Unknown
}

/// The text of `path` if it is a small script.
fn script(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > SCRIPT_LIMIT {
        return None;
    }
    let text = small(path)?;
    text.starts_with("#!").then_some(text)
}

/// The text of a small file, at most 1 MiB of it.
pub(super) fn small(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(1 << 20)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// Where the DSH found came from, told by the file that gave its version.
pub(super) fn dsh_source(file: &Path) -> Source {
    let path = slashed(file);
    let lower = path.to_ascii_lowercase();
    if lower.contains(".app/contents/") {
        Source::App
    } else if lower.contains("/node_modules/@deepseek-ai/dsh/") {
        Source::Npm {
            package: "@deepseek-ai/dsh",
        }
    } else {
        Source::Unknown
    }
}

/// DSH has no update of its own: npm's is named, an app's is the app's.
pub(super) fn dsh_action(source: &Source) -> Action {
    match source {
        Source::App => Action::Manual {
            command: None,
            note: Some("随 DeepSeek Harness App 更新".into()),
        },
        _ => Action::Manual {
            command: Some(spec(ClientId::Dsh).command.into()),
            note: Some("DSH 没有自身的更新命令，请用 npm 更新".into()),
        },
    }
}

/// What Vela does about updating what was found. `wanted` is the package
/// the platform says it is published as now.
pub(super) fn action(
    client: ClientId,
    found: &Found,
    root: bool,
    disabled: bool,
    wanted: Option<&str>,
) -> Action {
    let spec = spec(client);
    let manual = |command: Option<String>, note: &str| Action::Manual {
        command,
        note: Some(note.to_owned()),
    };
    let own = || Some(spec.command.to_owned());
    if client == ClientId::Dsh {
        return dsh_action(&found.source);
    }
    if let Source::Winget { id } = &found.source {
        return manual(
            Some(format!("winget upgrade --id {id} -e")),
            "由 WinGet 安装，请用 WinGet 更新",
        );
    }
    if root {
        return manual(
            own(),
            "以 root 运行的实例只检测、不执行更新，请以该用户身份更新",
        );
    }
    if disabled {
        return manual(None, "Claude Code 设置了 DISABLE_UPDATES，已禁止更新");
    }
    match &found.source {
        Source::Brew { cask, name, .. } => match &found.brew {
            Some(brew) if found.writable => {
                let mut argv: Vec<OsString> = vec![brew.into(), "upgrade".into()];
                if *cask {
                    argv.push("--cask".into());
                }
                argv.push(name.into());
                Action::Run(argv)
            }
            _ => manual(
                Some(format!(
                    "brew upgrade {}{name}",
                    if *cask { "--cask " } else { "" }
                )),
                "由 Homebrew 安装，请用 Homebrew 更新",
            ),
        },
        _ if !found.writable => manual(own(), "安装目录不可写，请自行更新"),
        Source::Npm { package } => {
            let wanted = wanted.or(spec.packages.first().copied()).unwrap_or(package);
            if wanted != *package {
                manual(
                    Some(format!("npm install -g {wanted}")),
                    &format!("{} 已改名为 {wanted}，请改装新包", client.name()),
                )
            } else {
                Action::Run(vec![found.entry.clone().into(), "update".into()])
            }
        }
        Source::Official => Action::Run(vec![found.entry.clone().into(), "update".into()]),
        Source::Winget { .. } | Source::App | Source::Unknown => {
            manual(own(), "无法确认安装方式，请自行更新")
        }
    }
}

/// Why a CLI found is not run at all. A `.cmd` is run only as npm's; a
/// server running as root runs only what root alone could have put there.
pub(super) fn refusal(
    entry: &Path,
    real: &Path,
    source: &Source,
    euid: u32,
) -> Option<&'static str> {
    let cmd = entry
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
    if cmd && !matches!(source, Source::Npm { .. }) {
        return Some("无法确认这个 CMD 入口的安装方式，未运行它");
    }
    if euid == 0 && !safe_for_root(entry, real) {
        return Some("以 root 运行，只运行属于 root 且他人不可写的程序");
    }
    None
}

/// Whether the entry's directory, the file it leads to and that file's
/// directory all belong to root and are written by no one else.
fn safe_for_root(entry: &Path, real: &Path) -> bool {
    [entry.parent(), Some(real), real.parent()]
        .into_iter()
        .all(|path| path.is_some_and(root_alone))
}

#[cfg(unix)]
fn root_alone(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
}

#[cfg(not(unix))]
fn root_alone(_: &Path) -> bool {
    false
}

/// The effective user; on Windows never root's.
pub(super) fn euid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: geteuid takes no arguments and cannot fail.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

pub(super) fn as_root() -> bool {
    euid() == 0
}

/// Whether this user may write in `dir`. Windows has no answer to ask for:
/// a file is made there and taken away again.
fn writable(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(dir) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `dir` is a valid C string for the length of the call.
        unsafe { libc::access(dir.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        written(dir)
    }
}

/// Whether a file could be made in `dir`; it is gone again at once.
#[cfg(any(not(unix), test))]
pub(super) fn written(dir: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".vela-write-check-")
        .tempfile_in(dir)
        .is_ok()
}
