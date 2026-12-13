//! Where a platform's CLI is, where it came from, and what may be run of it.
use super::{
    spec,
    system::{self, Manager},
    Origin, Places,
};
use crate::gateway::ClientId;
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

/// A script launcher is read for what it starts; nothing larger is one.
const SCRIPT_LIMIT: u64 = 64 * 1024;
/// Claude Code's package, whose build puts its binary in place.
const CLAUDE: &str = "@anthropic-ai/claude-code";
/// DSH's package.
const DSH: &str = "@deepseek-ai/dsh";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// Installed by npm, as `package`.
    Npm {
        package: &'static str,
    },
    /// Installed by pnpm into its global folder, whose `PNPM_HOME` is
    /// `home` where it is told.
    Pnpm {
        package: &'static str,
        home: Option<PathBuf>,
    },
    /// Installed by Yarn 1 into its global folder.
    Yarn {
        package: &'static str,
    },
    /// Installed by Bun into its global folder.
    Bun {
        package: &'static str,
    },
    /// Installed by the Volta at `home`.
    Volta {
        package: &'static str,
        home: PathBuf,
    },
    /// A tool mise installed itself, by the name mise knows it by where
    /// that is told.
    Mise {
        tool: Option<String>,
    },
    /// A formula or, with `cask`, a cask of the Homebrew at `prefix`.
    Brew {
        prefix: String,
        cask: bool,
        name: String,
    },
    /// A port of MacPorts.
    MacPorts {
        port: &'static str,
    },
    /// A Scoop app.
    Scoop {
        app: String,
    },
    /// A Chocolatey package.
    Chocolatey {
        package: String,
    },
    /// WinGet's package `id`.
    Winget {
        id: String,
    },
    /// A package of the system's own manager, by its name where it is told.
    System {
        manager: Manager,
        package: Option<String>,
    },
    /// A snap.
    Snap {
        name: String,
    },
    /// In Nix's store.
    Nix,
    /// Installed by `deno install`.
    Deno {
        package: &'static str,
    },
    /// The platform's own installer.
    Official,
    /// Inside an app, which updates it.
    App,
    /// Something else of the same name: `package`, one of `by`'s.
    Other {
        package: String,
        by: &'static str,
    },
    Unknown,
}

impl Source {
    pub(super) fn origin(&self) -> Origin {
        match self {
            Self::Npm { .. } => Origin::Npm,
            Self::Pnpm { .. } => Origin::Pnpm,
            Self::Yarn { .. } => Origin::Yarn,
            Self::Bun { .. } => Origin::Bun,
            Self::Volta { .. } => Origin::Volta,
            Self::Mise { .. } => Origin::Mise,
            Self::Brew { .. } => Origin::Homebrew,
            Self::MacPorts { .. } => Origin::MacPorts,
            Self::Scoop { .. } => Origin::Scoop,
            Self::Chocolatey { .. } => Origin::Chocolatey,
            Self::Winget { .. } => Origin::Winget,
            Self::System { manager, .. } => match manager {
                Manager::Apt => Origin::Apt,
                Manager::Dnf => Origin::Dnf,
                Manager::Rpm => Origin::Rpm,
                Manager::Apk => Origin::Apk,
                Manager::Pacman => Origin::Pacman,
            },
            Self::Snap { .. } => Origin::Snap,
            Self::Nix => Origin::Nix,
            Self::Deno { .. } => Origin::Deno,
            Self::Official => Origin::Official,
            Self::App => Origin::App,
            Self::Other { .. } | Self::Unknown => Origin::Unknown,
        }
    }

    /// The package a node package manager installed it as.
    fn package(&self) -> Option<&'static str> {
        match self {
            Self::Npm { package }
            | Self::Pnpm { package, .. }
            | Self::Yarn { package }
            | Self::Bun { package }
            | Self::Volta { package, .. } => Some(package),
            _ => None,
        }
    }
}

/// Where a CLI came from, and what running its update needs.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Install {
    pub source: Source,
    /// The file an update of it writes beside.
    pub target: PathBuf,
    /// The program of the manager that installed it, where it is there.
    pub tool: Option<PathBuf>,
    /// Programs that what it is started through needs on the path.
    pub path: Vec<PathBuf>,
    /// What its manager needs to find its files.
    pub env: Vec<(&'static str, OsString)>,
}

impl Install {
    fn of(source: Source, target: &Path) -> Self {
        Self {
            source,
            target: target.to_owned(),
            tool: None,
            path: Vec::new(),
            env: Vec::new(),
        }
    }
}

/// A CLI found: the entry it is run by and what it came from.
#[derive(Debug)]
pub(super) struct Found {
    pub entry: PathBuf,
    pub source: Source,
    /// Why it is not run at all, where it is not.
    pub refused: Option<&'static str>,
    /// Whether the directory of its target can be written.
    pub writable: bool,
    /// The program of the manager that installed it, where it is there:
    /// Homebrew's `brew`, npm, pnpm, Bun or Volta.
    pub tool: Option<PathBuf>,
    /// Programs that what it is started through needs on the path.
    pub path: Vec<PathBuf>,
    /// What its manager needs to find its files.
    pub env: Vec<(&'static str, OsString)>,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Absent {
    /// None where CLIs are looked for.
    Nowhere,
    /// The Codex CLI chosen in the settings is not there.
    Chosen,
    /// What was found by the CLI's name is something else: `package`, one
    /// of `by`'s.
    Other { package: String, by: &'static str },
}

impl Absent {
    pub(super) fn message(&self, client: ClientId) -> String {
        match self {
            Self::Nowhere => format!("未找到 {} 的命令行程序", client.name()),
            Self::Chosen => "设置中选择的 Codex CLI 不存在，请重新选择".into(),
            Self::Other { package, by } => {
                let gap = if by.starts_with(|c: char| c.is_ascii()) {
                    " "
                } else {
                    ""
                };
                format!(
                    "找到的 {} 属于{gap}{by} {package}，不是 {}",
                    command_name(client),
                    client.name()
                )
            }
        }
    }
}

/// Asks a version manager which file its shim of a CLI starts, as
/// `<tool> which <name>` with these variables; nothing where it cannot.
pub(super) type Which<'a> = &'a dyn Fn(&Path, &str, &[(&'static str, OsString)]) -> Option<PathBuf>;

/// What a platform's CLI is called on every system.
pub(super) fn command_name(client: ClientId) -> &'static str {
    match client {
        ClientId::Codex => "codex",
        ClientId::Claude => "claude",
        ClientId::Agy => "agy",
        ClientId::Grok => "grok",
        ClientId::Dsh => "dsh",
        ClientId::Pi => "pi",
    }
}

/// What else a platform's CLI is known by.
struct Known {
    /// The Homebrew formulae and casks that install it.
    brew: &'static [&'static str],
    /// Homebrew's of its name that are something else.
    brew_others: &'static [&'static str],
    /// The system packages that install it; pacman's may end in `-bin` and
    /// the like.
    system: &'static [&'static str],
    /// System packages of its name that are something else.
    others: &'static [&'static str],
    /// Its MacPorts port.
    port: Option<&'static str>,
    /// Its Chocolatey packages.
    choco: &'static [&'static str],
}

fn known_as(client: ClientId) -> Known {
    match client {
        ClientId::Codex => Known {
            brew: &["codex"],
            brew_others: &[],
            system: &["openai-codex"],
            others: &[],
            port: Some("codex"),
            choco: &["codex", "openai-codex"],
        },
        ClientId::Claude => Known {
            brew: &["claude-code", "claude-code@latest"],
            brew_others: &[],
            system: &["claude-code"],
            others: &[],
            port: Some("claude-code"),
            choco: &["claude-code"],
        },
        ClientId::Agy => Known {
            brew: &["antigravity-cli"],
            brew_others: &[],
            system: &["antigravity-cli"],
            others: &[],
            port: Some("antigravity-cli"),
            choco: &["antigravity-cli"],
        },
        ClientId::Grok => Known {
            brew: &["grok-build"],
            brew_others: &["grok"],
            system: &["grok-build"],
            others: &[],
            port: None,
            choco: &["grok-build"],
        },
        // DSH's app is put in the applications folder, not in Homebrew's.
        ClientId::Dsh => Known {
            brew: &[],
            brew_others: &["dsh"],
            system: &[],
            others: &["dsh"],
            port: None,
            choco: &[],
        },
        ClientId::Pi => Known {
            brew: &["pi-coding-agent"],
            brew_others: &[],
            system: &["pi-coding-agent"],
            others: &["pi"],
            port: Some("pi-coding-agent"),
            choco: &["pi-coding-agent"],
        },
    }
}

/// The CLI of `client` the user would run: for Codex the one chosen in the
/// settings, where one is, as Vela's login runs it; otherwise the one
/// [`entry`] finds. A chosen one that is not there is not stood in for.
pub(super) fn find(client: ClientId, places: &Places, which: Which) -> Result<Found, Absent> {
    let entry = match (client, &places.codex_cli) {
        (ClientId::Codex, Some(chosen)) if chosen.is_absolute() && chosen.is_file() => {
            chosen.clone()
        }
        (ClientId::Codex, Some(_)) => return Err(Absent::Chosen),
        _ => entry(spec(client).names).ok_or(Absent::Nowhere)?,
    };
    let (real, install) = located(client, &entry, places, which)?;
    let refused = refusal(client, &entry, &real, &install.source, euid());
    let writable = install.target.parent().is_some_and(writable);
    Ok(Found {
        entry,
        source: install.source,
        refused,
        writable,
        tool: install.tool,
        path: install.path,
        env: install.env,
    })
}

/// Reads an environment variable: the process's, or a test's.
pub(super) type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// The program by one of `names` the user would run: the one the gateways'
/// login finds, else the first in the folders managers and installers put
/// theirs in. An app opened from the desktop has not the shell's path.
pub(super) fn entry(names: &[&str]) -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name);
    entry_from(
        names,
        || crate::login::find_cli(names),
        dirs::home_dir().as_deref(),
        &env,
    )
}

/// [`entry`], with what is on the path, the home and the environment given.
pub(super) fn entry_from(
    names: &[&str],
    on_path: impl FnOnce() -> Option<PathBuf>,
    home: Option<&Path>,
    env: Env,
) -> Option<PathBuf> {
    on_path().or_else(|| {
        let dirs = if cfg!(windows) {
            windows_dirs(home, env)
        } else {
            unix_dirs(home, env, cfg!(target_os = "macos"))
        };
        dirs.iter()
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .find(|path| path.is_file())
    })
}

/// `name` as set and not empty.
fn set(env: Env, name: &str) -> Option<PathBuf> {
    env(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Where managers and installers put programs on macOS and Linux, beyond
/// the folders `find_cli` searches: Node's package and version managers
/// first, then the CLIs' own installers, Nix, the other package managers
/// and the system's.
pub(super) fn unix_dirs(home: Option<&Path>, env: Env, macos: bool) -> Vec<PathBuf> {
    let at = |path: &str| home.map(|home| home.join(path));
    let or = |name: &str, default: &str| set(env, name).or_else(|| at(default));
    // The XDG data folder, where it is set, else its default.
    let data = |name: &str| {
        set(env, "XDG_DATA_HOME")
            .map(|data| data.join(name))
            .or_else(|| at(&format!(".local/share/{name}")))
    };
    let mut dirs: Vec<Option<PathBuf>> = vec![or("BUN_INSTALL", ".bun").map(|bun| bun.join("bin"))];
    // pnpm 11 keeps its programs in `bin`, where 10's were beside it.
    let pnpm = set(env, "PNPM_HOME").or_else(|| {
        if macos {
            at("Library/pnpm")
        } else {
            data("pnpm")
        }
    });
    dirs.extend([pnpm.as_ref().map(|pnpm| pnpm.join("bin")), pnpm]);
    dirs.extend([
        at(".yarn/bin"),
        at(".config/yarn/global/node_modules/.bin"),
        or("VOLTA_HOME", ".volta").map(|volta| volta.join("bin")),
        set(env, "MISE_DATA_DIR")
            .or_else(|| data("mise"))
            .map(|mise| mise.join("shims")),
        or("ASDF_DATA_DIR", ".asdf").map(|asdf| asdf.join("shims")),
        or("NODENV_ROOT", ".nodenv").map(|nodenv| nodenv.join("shims")),
    ]);
    // fnm's default node; on macOS once under Application Support.
    let fnm = |root: Option<PathBuf>| root.map(|root| root.join("aliases/default/bin"));
    match set(env, "FNM_DIR") {
        Some(root) => dirs.push(fnm(Some(root))),
        None => {
            dirs.push(fnm(data("fnm")));
            if macos {
                dirs.push(fnm(at("Library/Application Support/fnm")));
            }
            dirs.push(fnm(at(".fnm")));
        }
    }
    dirs.extend([
        at(".deno/bin"),
        or("PI_CODING_AGENT_DIR", ".pi/agent").map(|pi| pi.join("bin")),
        or("GROK_HOME", ".grok").map(|grok| grok.join("bin")),
        at(".nix-profile/bin"),
        set(env, "USER")
            .or_else(|| set(env, "LOGNAME"))
            .map(|user| Path::new("/etc/profiles/per-user").join(user).join("bin")),
    ]);
    dirs.extend(
        [
            "/nix/var/nix/profiles/default/bin",
            "/run/current-system/sw/bin",
            "/home/linuxbrew/.linuxbrew/bin",
        ]
        .map(|dir| Some(PathBuf::from(dir))),
    );
    dirs.push(at(".linuxbrew/bin"));
    dirs.extend(
        ["/opt/local/bin", "/snap/bin", "/usr/bin", "/bin"].map(|dir| Some(PathBuf::from(dir))),
    );
    dirs.into_iter().flatten().collect()
}

/// Where managers and installers put programs on Windows, beyond the
/// folders `find_cli` searches: Node's package and version managers, the
/// other package managers, then the CLIs' own installers.
pub(super) fn windows_dirs(home: Option<&Path>, env: Env) -> Vec<PathBuf> {
    let at = |path: &str| home.map(|home| home.join(path));
    let local = set(env, "LOCALAPPDATA").or_else(|| at("AppData/Local"));
    let local_at = |path: &str| local.as_ref().map(|local| local.join(path));
    let mut dirs: Vec<Option<PathBuf>> = vec![set(env, "BUN_INSTALL")
        .or_else(|| at(".bun"))
        .map(|bun| bun.join("bin"))];
    let pnpm = set(env, "PNPM_HOME").or_else(|| local_at("pnpm"));
    dirs.extend([pnpm.as_ref().map(|pnpm| pnpm.join("bin")), pnpm]);
    dirs.extend([
        local_at("Yarn/bin"),
        at(".yarn/bin"),
        set(env, "VOLTA_HOME")
            .or_else(|| local_at("Volta"))
            .map(|volta| volta.join("bin")),
        set(env, "SCOOP")
            .or_else(|| at("scoop"))
            .map(|scoop| scoop.join("shims")),
        Some(
            set(env, "ChocolateyInstall")
                .unwrap_or_else(|| PathBuf::from("C:\\ProgramData\\chocolatey"))
                .join("bin"),
        ),
        local_at("Microsoft/WinGet/Links"),
        set(env, "MISE_DATA_DIR")
            .or_else(|| local_at("mise"))
            .map(|mise| mise.join("shims")),
        at(".deno/bin"),
        set(env, "PI_CODING_AGENT_DIR")
            .or_else(|| at(".pi/agent"))
            .map(|pi| pi.join("bin")),
        at(".local/bin"),
        local_at("Programs/OpenAI/Codex/bin"),
        local_at("agy/bin"),
        set(env, "GROK_HOME")
            .or_else(|| at(".grok"))
            .map(|grok| grok.join("bin")),
        local_at("Programs/DeepSeek Harness/resources/runtime/cli/bin"),
    ]);
    dirs.into_iter().flatten().collect()
}

/// Where the CLI `entry` starts came from, with the file `entry` leads to.
/// Something else by its name is no CLI of `client`'s.
pub(super) fn located(
    client: ClientId,
    entry: &Path,
    places: &Places,
    which: Which,
) -> Result<(PathBuf, Install), Absent> {
    let real = std::fs::canonicalize(entry).unwrap_or_else(|_| entry.to_owned());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let install = classify(client, entry, &real, places, home.as_deref(), which);
    if let Source::Other { package, by } = &install.source {
        return Err(Absent::Other {
            package: package.clone(),
            by,
        });
    }
    Ok((real, install))
}

/// Where a CLI reached through `entry` came from: a version manager's shim
/// by what the manager says it starts; then by the entry, the file it leads
/// to and the files beside them; then, for a script that only starts
/// another copy of the CLI, as one put in a shared directory for other users
/// does, by that copy, one step deep; last by the system's packages. It is
/// still run through `entry`.
pub(super) fn classify(
    client: ClientId,
    entry: &Path,
    real: &Path,
    places: &Places,
    home: Option<&Path>,
    which: Which,
) -> Install {
    if let Some(install) = shim(client, entry, real, places, home, which) {
        return install;
    }
    let install = known(client, entry, real, places);
    if install.source != Source::Unknown {
        return install;
    }
    if let Some(install) = wrapped(client, real, places, home, which) {
        return install;
    }
    system(client, entry, real, places)
}

/// The one copy of the CLI a script starts, told as a shim, by its files
/// or by the system's packages.
fn wrapped(
    client: ClientId,
    real: &Path,
    places: &Places,
    home: Option<&Path>,
    which: Which,
) -> Option<Install> {
    let text = script(real)?;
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
    let [(path, target)] = copies.as_slice() else {
        return None;
    };
    let install = match shim(client, path, target, places, home, which) {
        Some(install) => install,
        None => match known(client, path, target, places) {
            install if install.source == Source::Unknown => system(client, path, target, places),
            install => install,
        },
    };
    (install.source != Source::Unknown).then_some(install)
}

/// Where a CLI came from, told by its entry, the file it leads to and the
/// files its manager keeps beside them.
fn known(client: ClientId, entry: &Path, real: &Path, places: &Places) -> Install {
    let (source, target) = match by_files(client, entry, real) {
        Some(told) => told,
        None => {
            let source = match by_path(client, entry, real, places, |package| {
                entry
                    .parent()
                    .is_some_and(|dir| dir.join("node_modules").join(package).is_dir())
            }) {
                Source::Unknown => {
                    script(real).map_or(Source::Unknown, |text| by_script(client, &text))
                }
                known => known,
            };
            (source, real.to_owned())
        }
    };
    equip(Install::of(source, &target), entry, real, places)
}

/// What running the manager of `install` needs: its program, where it is
/// there, and the variables that say where its files are.
fn equip(mut install: Install, entry: &Path, real: &Path, places: &Places) -> Install {
    let dir = entry.parent();
    let lower = slashed(real).to_ascii_lowercase();
    match &install.source {
        Source::Brew { prefix, .. } => {
            install.tool =
                Some(Path::new(prefix).join("bin").join("brew")).filter(|brew| brew.is_file());
        }
        Source::Npm { .. } => install.tool = dir.and_then(|dir| program(dir, "npm")),
        Source::Pnpm { home, .. } => {
            let bin = dir.filter(|dir| dir.file_name().is_some_and(|name| name == "bin"));
            install.tool = dir
                .and_then(|dir| program(dir, "pnpm"))
                .or_else(|| home.as_deref().and_then(|home| program(home, "pnpm")))
                .or_else(|| {
                    bin.and_then(Path::parent)
                        .and_then(|home| program(home, "pnpm"))
                });
            if let Some(home) = home {
                install.env.push(("PNPM_HOME", home.into()));
            }
        }
        Source::Bun { .. } => {
            let home = match lower.find("/install/global/node_modules/") {
                Some(at) => Some(PathBuf::from(&slashed(real)[..at])),
                None => dir
                    .filter(|dir| dir.file_name().is_some_and(|name| name == "bin"))
                    .and_then(Path::parent)
                    .map(Path::to_owned),
            };
            install.tool = dir
                .and_then(|dir| program(dir, "bun"))
                .or_else(|| {
                    home.as_deref()
                        .and_then(|home| program(&home.join("bin"), "bun"))
                })
                .or_else(|| {
                    let bun = places.managers.bun.as_deref()?;
                    program(&bun.join("bin"), "bun")
                });
            if let Some(home) = home {
                install.env.push(("BUN_INSTALL", home.into()));
            }
        }
        Source::Volta { home, .. } => {
            let shim = real
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("volta-shim"));
            install.tool = program(&home.join("bin"), "volta").or_else(|| {
                real.parent()
                    .filter(|_| shim)
                    .and_then(|dir| program(dir, "volta"))
            });
            install.env.push(("VOLTA_HOME", home.into()));
        }
        _ => {}
    }
    install
}

/// `name` in `dir`, as this system names programs.
fn program(dir: &Path, name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd")]
    } else {
        vec![name.to_owned()]
    };
    names
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// A version manager's shim of the CLI, told by the manager it belongs to:
/// Volta's by the package it keeps; mise's, asdf's and nodenv's by asking the
/// manager, once, which file it starts. A shim that cannot be told is not
/// known, and never the install of the manager itself.
fn shim(
    client: ClientId,
    entry: &Path,
    real: &Path,
    places: &Places,
    home: Option<&Path>,
    which: Which,
) -> Option<Install> {
    let managers = &places.managers;
    let dir = entry.parent().unwrap_or(Path::new(""));
    let lower = slashed(dir).to_ascii_lowercase();
    let lower = lower.trim_end_matches('/');
    let named = real
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let shims_of = |root: &Option<PathBuf>| {
        root.as_ref()
            .is_some_and(|root| same(dir, &root.join("shims")))
    };
    // The folder a shim is in belongs to its manager.
    let owner = || {
        dir.file_name()
            .is_some_and(|name| name == "shims")
            .then(|| dir.parent().map(Path::to_owned))
            .flatten()
    };
    if named == "volta-shim" || named == "volta-shim.exe" || volta_cmd(entry) {
        return Some(volta(client, entry, real, places));
    }
    if lower.ends_with("/mise/shims")
        || shims_of(&managers.mise)
        || named == "mise"
        || named == "mise.exe"
    {
        let tool = if named == "mise" || named == "mise.exe" {
            Some(real.to_owned())
        } else {
            crate::login::find_cli(if cfg!(windows) {
                &["mise.exe"]
            } else {
                &["mise"]
            })
        };
        let data = owner().or_else(|| managers.mise.clone());
        let env = data
            .map(|data| ("MISE_DATA_DIR", data.into()))
            .into_iter()
            .collect();
        return Some(asked(client, real, places, tool, Vec::new(), env, which));
    }
    let text = script(real).unwrap_or_default();
    if lower.ends_with("/.asdf/shims")
        || shims_of(&managers.asdf)
        || text.contains("# asdf-plugin: ")
        || text.contains("asdf exec \"")
    {
        let data = owner().or_else(|| managers.asdf.clone());
        let tool = named_in(&text, &["asdf"], home)
            .into_iter()
            .find(|path| path.is_file())
            .or_else(|| {
                data.as_ref()
                    .map(|data| data.join("bin").join("asdf"))
                    .filter(|path| path.is_file())
            })
            .or_else(|| crate::login::find_cli(&["asdf"]));
        // asdf's own shims start it by its name.
        let path = tool.iter().cloned().collect();
        let env = data
            .map(|data| ("ASDF_DATA_DIR", data.into()))
            .into_iter()
            .collect();
        return Some(asked(client, real, places, tool, path, env, which));
    }
    if lower.ends_with("/.nodenv/shims")
        || shims_of(&managers.nodenv)
        || (text.contains("NODENV_ROOT") && text.contains("nodenv\" exec"))
    {
        let root = owner().or_else(|| managers.nodenv.clone());
        let tool = named_in(&text, &["nodenv"], home)
            .into_iter()
            .find(|path| path.is_file())
            .or_else(|| {
                let root = root.as_ref()?;
                [root.join("bin/nodenv"), root.join("libexec/nodenv")]
                    .into_iter()
                    .find(|path| path.is_file())
            })
            .or_else(|| crate::login::find_cli(&["nodenv"]));
        let env = root
            .map(|root| ("NODENV_ROOT", root.into()))
            .into_iter()
            .collect();
        return Some(asked(client, real, places, tool, Vec::new(), env, which));
    }
    None
}

/// What a version manager's `tool` says its shim starts, told by its files
/// or the system's packages: never by another shim.
fn asked(
    client: ClientId,
    real: &Path,
    places: &Places,
    tool: Option<PathBuf>,
    path: Vec<PathBuf>,
    env: Vec<(&'static str, OsString)>,
    which: Which,
) -> Install {
    let started = tool.and_then(|tool| which(&tool, command_name(client), &env));
    let mut install = match started {
        Some(file) => {
            let target = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            match known(client, &file, &target, places) {
                install if install.source == Source::Unknown => {
                    system(client, &file, &target, places)
                }
                install => install,
            }
        }
        None => Install::of(Source::Unknown, real),
    };
    install.path.extend(path);
    install.env.extend(env);
    install
}

/// A Windows script of Volta's, which only has Volta run its name.
fn volta_cmd(entry: &Path) -> bool {
    has_extension(entry, "cmd") && text(entry).is_some_and(|text| text.contains("volta run"))
}

/// The package a Volta shim starts, told by Volta's image of it: in the
/// Volta whose `bin` the shim is in, else the one Vela knows.
fn volta(client: ClientId, entry: &Path, real: &Path, places: &Places) -> Install {
    let mut homes: Vec<PathBuf> = Vec::new();
    if let Some(dir) = entry
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|name| name == "bin"))
    {
        homes.extend(dir.parent().map(Path::to_owned));
    }
    homes.extend(places.managers.volta.clone());
    for home in homes {
        for package in spec(client).packages {
            let image = home
                .join("tools")
                .join("image")
                .join("packages")
                .join(package);
            if !image.is_dir() {
                continue;
            }
            // Its own folder in the image, on Unix under `lib`.
            let root = [
                image.join("lib").join("node_modules").join(package),
                image.join("node_modules").join(package),
            ]
            .into_iter()
            .find(|root| root.is_dir())
            .unwrap_or(image);
            let source = Source::Volta { package, home };
            return equip(Install::of(source, &root), entry, real, places);
        }
    }
    Install::of(Source::Unknown, real)
}

/// Where a CLI came from, told by files its manager writes beside the entry:
/// pnpm's note of what its script starts, Scoop's of what its shim starts,
/// Bun's on Windows, Chocolatey's packages, Yarn's folder on Windows, and
/// pi's own installer on Windows. With the file it leads to.
fn by_files(client: ClientId, entry: &Path, real: &Path) -> Option<(Source, PathBuf)> {
    let cmd = has_extension(entry, "cmd");
    let dir = entry.parent()?;
    let lower = slashed(dir).to_ascii_lowercase();
    if client == ClientId::Pi && cmd && pi_managed(entry) {
        return Some((Source::Official, real.to_owned()));
    }
    if let Some(told) = pnpm(client, entry, real, cmd) {
        return Some(told);
    }
    if lower.ends_with("/scoop/shims") {
        if let Some(app) = scoop_app(entry) {
            return Some((Source::Scoop { app }, real.to_owned()));
        }
    }
    if lower.ends_with("/chocolatey/bin") {
        let root = dir.parent()?;
        if let Some(package) = known_as(client)
            .choco
            .iter()
            .find(|package| root.join("lib").join(package).is_dir())
        {
            let package = (*package).to_owned();
            return Some((Source::Chocolatey { package }, real.to_owned()));
        }
    }
    if let Some(package) = bunx(client, entry) {
        return Some((Source::Bun { package }, real.to_owned()));
    }
    if cmd && lower.ends_with("/yarn/bin") {
        let global = dir
            .parent()?
            .join("Data")
            .join("global")
            .join("node_modules");
        if let Some(package) = spec(client)
            .packages
            .iter()
            .find(|package| global.join(package).is_dir())
        {
            return Some((Source::Yarn { package }, real.to_owned()));
        }
    }
    None
}

/// What a pnpm script starts: its last line notes it, or, on Windows, the
/// shell script beside the `.cmd` does; else the `.cmd` names a folder of
/// pnpm's global one.
fn pnpm(client: ClientId, entry: &Path, real: &Path, cmd: bool) -> Option<(Source, PathBuf)> {
    let noted = if cmd {
        text(&entry.with_extension(""))
    } else {
        script(real)
    }
    .and_then(|text| {
        let line = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("# cmd-shim-target="))?;
        Some(PathBuf::from(line.trim()))
    });
    if let Some(target) = noted {
        let target = match entry.parent() {
            Some(dir) if !target.is_absolute() => dir.join(target),
            _ => target,
        };
        let path = slashed(&target);
        let package = package_in(client, &path.to_ascii_lowercase())?;
        let home = path
            .to_ascii_lowercase()
            .find("/global/")
            .map(|at| PathBuf::from(&path[..at]));
        return Some((Source::Pnpm { package, home }, target));
    }
    if !cmd {
        return None;
    }
    let lower = text(entry)?.replace('\\', "/").to_ascii_lowercase();
    let global = ["/global/v11/", "/global/5/"]
        .iter()
        .any(|folder| lower.contains(folder));
    let package = package_in(client, &lower).filter(|_| global)?;
    let dir = entry.parent()?;
    let home = if dir.file_name().is_some_and(|name| name == "bin") {
        dir.parent()
    } else {
        Some(dir)
    };
    let home = home.map(Path::to_owned);
    Some((Source::Pnpm { package, home }, real.to_owned()))
}

/// The app a Scoop shim starts, as the `.shim` beside it names its file:
/// `path = "<scoop>\apps\<app>\current\<file>"`.
fn scoop_app(entry: &Path) -> Option<String> {
    let text = text(&entry.with_extension("shim"))?;
    let path = text.lines().find_map(|line| {
        let value = line
            .trim()
            .strip_prefix("path")?
            .trim_start()
            .strip_prefix('=')?;
        Some(value.trim().trim_matches('"').replace('\\', "/"))
    })?;
    segment_after(&path, "/apps/")
}

/// The package a Bun shim on Windows starts, as the `.bunx` beside it names
/// it in UTF-16.
fn bunx(client: ClientId, entry: &Path) -> Option<&'static str> {
    if !has_extension(entry, "exe") {
        return None;
    }
    let bytes = bounded(&entry.with_extension("bunx"))?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16_lossy(&units).replace('\\', "/");
    package_in(client, &format!("/{}", text.to_ascii_lowercase()))
}

/// Whether a `pi.cmd` is the one pi's own installer writes on Windows: its
/// launcher beside it and the note of the install it manages.
fn pi_managed(entry: &Path) -> bool {
    let named = entry
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("pi"));
    let Some(bin) = entry
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|name| name == "bin"))
    else {
        return false;
    };
    let noted = bin.parent().is_some_and(|agent| {
        text(&agent.join("install").join("managed-install.json"))
            .is_some_and(|note| note.contains("\"pi-managed-install\""))
    });
    named && bin.join("pi-launcher.js").is_file() && noted
}

/// The copies of the CLI a script names by path: absolute paths, or paths
/// under `$HOME`, that end in one of the CLI's names. Comments are passed
/// over, and a `$HOME` with no home to stand for.
pub(super) fn started(client: ClientId, text: &str, home: Option<&Path>) -> Vec<PathBuf> {
    named_in(text, spec(client).names, home)
}

/// The paths a script names, as [`started`] reads them, that end in one of
/// `names`.
fn named_in(text: &str, names: &[&str], home: Option<&Path>) -> Vec<PathBuf> {
    static PATH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?:^|[\s"'=(])((?:\$\{HOME\}|\$HOME)?/[^\s"'`;|&<>()$:]+)"#).unwrap()
    });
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

/// Whether two paths name the same folder, as written.
fn same(a: &Path, b: &Path) -> bool {
    slashed(a)
        .trim_end_matches('/')
        .eq_ignore_ascii_case(slashed(b).trim_end_matches('/'))
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// The folder named in `path` right after `marker`, as written, where
/// `marker` is in it, compared without case.
fn segment_after(path: &str, marker: &str) -> Option<String> {
    let at = path.to_ascii_lowercase().find(marker)?;
    let name = path[at + marker.len()..].split('/').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// The package of `client`'s whose folder `lower` is in, after
/// `/node_modules/`: the package itself, or one of its platform packages.
fn package_in(client: ClientId, lower: &str) -> Option<&'static str> {
    for package in spec(client).packages {
        let marker = format!("/node_modules/{package}");
        let mut from = 0;
        while let Some(at) = lower[from..].find(&marker) {
            let end = from + at + marker.len();
            if matches!(lower.as_bytes().get(end), None | Some(b'/') | Some(b'-')) {
                return Some(package);
            }
            from = end;
        }
    }
    None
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
    if let Some(brew) = brew_in(client, &path) {
        return brew;
    }
    if let Some(source) = marked(client, entry, &path, &lower) {
        return source;
    }
    if let Some(package) = package_in(client, &lower) {
        return Source::Npm { package };
    }
    if has_extension(entry, "cmd") {
        return spec(client)
            .packages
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

/// Where a CLI came from, told by the folders of its manager in its path,
/// all but npm's own.
fn marked(client: ClientId, entry: &Path, path: &str, lower: &str) -> Option<Source> {
    let at_entry = slashed(entry).to_ascii_lowercase();
    let package = || package_in(client, lower);
    // DSH's app runs its own copy, on macOS in the bundle.
    if client == ClientId::Dsh
        && [lower, at_entry.as_str()]
            .iter()
            .any(|path| path.contains(".app/contents/") || path.contains("/resources/runtime/cli/"))
    {
        return Some(Source::App);
    }
    // pnpm's global folder, where its packages are linked rather than
    // started by a script.
    if let Some(at) = lower.find("/pnpm/global/") {
        if let Some(package) = package() {
            let home = Some(PathBuf::from(&path[..at + "/pnpm".len()]));
            return Some(Source::Pnpm { package, home });
        }
    }
    if lower.contains("/.pnpm/") {
        if let Some(package) = package() {
            return Some(Source::Pnpm {
                package,
                home: None,
            });
        }
    }
    if lower.contains("/yarn/global/node_modules/")
        || lower.contains("/yarn/data/global/node_modules/")
    {
        if let Some(package) = package() {
            return Some(Source::Yarn { package });
        }
    }
    if lower.contains("/install/global/node_modules/") {
        if let Some(package) = package() {
            return Some(Source::Bun { package });
        }
    }
    if let Some(at) = lower.find("/tools/image/packages/") {
        if lower[..at].ends_with("volta") {
            if let Some(package) = spec(client).packages.iter().find(|package| {
                lower[at + "/tools/image/packages/".len()..]
                    .strip_prefix(**package)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }) {
                let home = PathBuf::from(&path[..at]);
                return Some(Source::Volta { package, home });
            }
        }
    }
    // mise's own tools; node's are npm's.
    if let Some(tool) = segment_after(lower, "/mise/installs/").filter(|tool| tool != "node") {
        let npm = spec(client)
            .packages
            .iter()
            .find(|package| {
                tool == format!("npm-{}", package.trim_start_matches('@').replace('/', "-"))
            })
            .map(|package| format!("npm:{package}"));
        let tool = npm.or_else(|| (tool == command_name(client)).then_some(tool));
        return Some(Source::Mise { tool });
    }
    if lower.contains("/.deno/bin/") || at_entry.contains("/.deno/bin/") {
        if let Some(package) = spec(client).packages.first() {
            return Some(Source::Deno { package });
        }
    }
    if let Some(app) = segment_after(path, "/scoop/apps/") {
        return Some(Source::Scoop { app });
    }
    if let Some(package) = segment_after(path, "/chocolatey/lib/") {
        return Some(Source::Chocolatey { package });
    }
    if lower.starts_with("/opt/local/") {
        if let Some(port) = known_as(client).port {
            return Some(Source::MacPorts { port });
        }
    }
    if lower.starts_with("/nix/store/") || at_entry.contains("/.nix-profile/") {
        return Some(Source::Nix);
    }
    // A snap's command leads to snapd, which says nothing of the snap: its
    // name is the command's, or the one its alias leads to.
    if at_entry.starts_with("/snap/bin/") {
        let link = std::fs::read_link(entry).ok();
        let name = link
            .as_deref()
            .and_then(Path::file_name)
            .filter(|name| *name != "snap")
            .or_else(|| entry.file_name())?
            .to_string_lossy()
            .split('.')
            .next()
            .unwrap_or_default()
            .to_owned();
        return (!name.is_empty()).then_some(Source::Snap { name });
    }
    lower
        .strip_prefix("/snap/")
        .and_then(|rest| rest.split('/').next())
        .filter(|name| !name.is_empty() && *name != "bin")
        .map(|name| Source::Snap {
            name: name.to_owned(),
        })
}

/// A formula or cask of Homebrew in `path`, its `Cellar/<name>` or
/// `Caskroom/<name>`, where that name is one the CLI is published as there;
/// one of its name that is something else is said to be.
fn brew_in(client: ClientId, path: &str) -> Option<Source> {
    static BREW: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(/[^\s"'=:]*?)/(Caskroom|Cellar)/([A-Za-z0-9][A-Za-z0-9@._+-]*)/"#)
            .unwrap()
    });
    let known = known_as(client);
    for found in BREW.captures_iter(path) {
        let name = &found[3];
        if known.brew.contains(&name) {
            return Some(Source::Brew {
                prefix: found[1].to_owned(),
                cask: &found[2] == "Caskroom",
                name: name.to_owned(),
            });
        }
        if known.brew_others.contains(&name) {
            return Some(Source::Other {
                package: name.to_owned(),
                by: "Homebrew 软件包",
            });
        }
    }
    None
}

/// Where a script launcher leads: Homebrew wraps some casks in one, and
/// pi's own installer starts the release it manages from one.
pub(super) fn by_script(client: ClientId, text: &str) -> Source {
    if let Some(brew) = brew_in(client, text) {
        return brew;
    }
    if client == ClientId::Pi && text.contains("PI_MANAGED_INSTALL_ROOT") {
        return Source::Official;
    }
    Source::Unknown
}

/// The package of the system's own manager that put the CLI where it is, of
/// those it is published as and those of its name that are something else;
/// only for the folders the system's packages fill.
fn system(client: ClientId, entry: &Path, real: &Path, places: &Places) -> Install {
    let path = slashed(real);
    if !system::holds(&path) {
        return Install::of(Source::Unknown, real);
    }
    let known = known_as(client);
    let mut paths = system::spellings(&path);
    let at_entry = slashed(entry);
    if system::holds(&at_entry) {
        paths.extend(system::spellings(&at_entry));
    }
    let names: Vec<&str> = known.system.iter().chain(known.others).copied().collect();
    let wanted = |name: &str| {
        known.others.contains(&name)
            || known.system.iter().any(|published| {
                name.strip_prefix(published)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
    };
    let root = &places.managers.root;
    let source = match system::owner(root, &paths, &names, wanted) {
        Some((_, package)) if known.others.contains(&package.as_str()) => Source::Other {
            package,
            by: "系统软件包",
        },
        Some((manager, package)) => Source::System {
            manager,
            package: Some(package),
        },
        None => match system::rpm(root) {
            Some(manager) => Source::System {
                manager,
                package: None,
            },
            None => Source::Unknown,
        },
    };
    Install::of(source, real)
}

/// The text of `path` if it is a small script.
fn script(path: &Path) -> Option<String> {
    text(path).filter(|text| text.starts_with("#!"))
}

/// The text of `path` if it is a small file.
fn text(path: &Path) -> Option<String> {
    String::from_utf8(bounded(path)?).ok()
}

/// The bytes of `path` if it is a small file.
fn bounded(path: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > SCRIPT_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(SCRIPT_LIMIT)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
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
    if let Some(source) = marked(ClientId::Dsh, file, &path, &lower) {
        source
    } else if lower.contains(&format!("/node_modules/{DSH}/")) {
        Source::Npm { package: DSH }
    } else {
        Source::Unknown
    }
}

/// What a node package manager runs to install `package` at its latest: its
/// name and the arguments after it.
fn installing(source: &Source, package: &str) -> Option<(&'static str, Vec<String>)> {
    let latest = format!("{package}@latest");
    let (program, mut args): (&str, Vec<&str>) = match source {
        Source::Npm { .. } => ("npm", vec!["install", "-g"]),
        Source::Pnpm { .. } => ("pnpm", vec!["add", "-g"]),
        Source::Yarn { .. } => ("yarn", vec!["global", "add"]),
        Source::Bun { .. } => ("bun", vec!["add", "-g"]),
        Source::Volta { .. } => ("volta", vec!["install"]),
        _ => return None,
    };
    args.push(&latest);
    let mut args: Vec<String> = args.into_iter().map(str::to_owned).collect();
    // pnpm runs no package's build unless told to, and Claude Code's build
    // puts its binary in place.
    if matches!(source, Source::Pnpm { .. }) && package == CLAUDE {
        args.push(format!("--allow-build={CLAUDE}"));
    }
    Some((program, args))
}

/// `program` and `args` as one line to type.
fn typed((program, args): (&str, Vec<String>)) -> String {
    std::iter::once(program.to_owned())
        .chain(args)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A node package manager's name as the user knows it.
fn manager_name(source: &Source) -> &'static str {
    match source {
        Source::Pnpm { .. } => "pnpm",
        Source::Yarn { .. } => "Yarn",
        Source::Bun { .. } => "Bun",
        Source::Volta { .. } => "Volta",
        _ => "npm",
    }
}

/// Whether the CLI's own update updates it as `source` installed it: each
/// knows its own installer, and some the node package managers.
fn updates_itself(client: ClientId, source: &Source) -> bool {
    match source {
        Source::Official => true,
        Source::Npm { .. } => matches!(client, ClientId::Codex | ClientId::Claude | ClientId::Pi),
        Source::Pnpm { .. } | Source::Bun { .. } => {
            matches!(client, ClientId::Codex | ClientId::Pi)
        }
        Source::Yarn { .. } => client == ClientId::Pi,
        _ => false,
    }
}

/// What the user runs, and why, where the update belongs to a manager Vela
/// never runs: the system's, WinGet's, Scoop's, those that need an
/// administrator, and those whose own settings say how.
fn named(client: ClientId, source: &Source) -> Option<(Option<String>, String)> {
    let told = |command: String, note: &str| Some((Some(command), note.to_owned()));
    match source {
        Source::Winget { id } => told(
            format!("winget upgrade --id {id} -e"),
            "由 WinGet 安装，请用 WinGet 更新",
        ),
        Source::Scoop { app } => told(
            format!("scoop update {app}"),
            "由 Scoop 安装，请用 Scoop 更新",
        ),
        Source::Chocolatey { package } => told(
            format!("choco upgrade {package} -y"),
            "由 Chocolatey 安装，需要在管理员终端中用 Chocolatey 更新",
        ),
        Source::MacPorts { port } => told(
            format!("sudo port upgrade {port}"),
            "由 MacPorts 安装，需要管理员权限，请用 MacPorts 更新",
        ),
        Source::Snap { name } => told(
            format!("sudo snap refresh {name}"),
            "由 Snap 安装，需要管理员权限，请用 snap 更新",
        ),
        Source::Nix => Some((
            None,
            "由 Nix 管理，请用你的 Nix 配置或 nix profile upgrade 更新".into(),
        )),
        Source::System { manager, package } => Some(by_system(*manager, package.as_deref())),
        Source::Deno { package } => {
            let scripts = if *package == CLAUDE {
                format!(" --allow-scripts=npm:{CLAUDE}")
            } else {
                String::new()
            };
            told(
                format!(
                    "deno install -g -f -A{scripts} -n {} npm:{package}@latest",
                    command_name(client)
                ),
                "由 Deno 安装，请用 Deno 重新安装；原来另加了参数的，请照原参数",
            )
        }
        Source::Mise { tool } => Some((
            tool.as_ref().map(|tool| format!("mise upgrade {tool}")),
            "由 mise 管理，请用 mise 更新".into(),
        )),
        Source::Yarn { package } if client != ClientId::Pi => told(
            typed(installing(source, package)?),
            "由 Yarn 全局安装，请用 Yarn 更新",
        ),
        Source::App => Some((None, "随所在的 App 更新".into())),
        _ => None,
    }
}

/// The system package manager's update of `package`, which needs an
/// administrator; an RPM system's package is not told.
fn by_system(manager: Manager, package: Option<&str>) -> (Option<String>, String) {
    let Some(package) = package else {
        let note = match manager {
            Manager::Dnf => "由系统软件包安装，无法确认软件包名，请用 DNF 更新",
            _ => "由系统软件包安装，无法确认软件包名，请用系统的软件包管理器更新",
        };
        return (None, note.into());
    };
    let (command, name) = match manager {
        Manager::Apt => (
            format!("sudo apt update && sudo apt install --only-upgrade {package}"),
            "APT",
        ),
        Manager::Dnf | Manager::Rpm => (format!("sudo dnf upgrade {package}"), "DNF"),
        Manager::Apk => (format!("sudo apk upgrade {package}"), "APK"),
        Manager::Pacman if system::official(package) => {
            (format!("sudo pacman -Syu {package}"), "Pacman")
        }
        Manager::Pacman => {
            return (
                None,
                format!("由 AUR 软件包 {package} 安装，请用你的 AUR 助手更新"),
            )
        }
    };
    (
        Some(command),
        format!("由系统软件包 {package} 安装，需要管理员权限，请用 {name} 更新"),
    )
}

/// DSH has no update of its own: its manager's is named, an app's is the
/// app's.
pub(super) fn dsh_action(source: &Source) -> Action {
    let manual = |command: Option<String>, note: String| Action::Manual {
        command,
        note: Some(note),
    };
    if *source == Source::App {
        return manual(None, "随 DeepSeek Harness App 更新".into());
    }
    if let Some(install) = installing(source, DSH) {
        return manual(
            Some(typed(install)),
            format!("DSH 没有自身的更新命令，请用 {} 更新", manager_name(source)),
        );
    }
    match named(ClientId::Dsh, source) {
        Some((command, note)) => manual(command, note),
        None => manual(
            Some(spec(ClientId::Dsh).command.into()),
            "DSH 没有自身的更新命令，请用 npm 更新".into(),
        ),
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
    if client == ClientId::Dsh {
        return dsh_action(&found.source);
    }
    if let Some((command, note)) = named(client, &found.source) {
        return Action::Manual {
            command,
            note: Some(note),
        };
    }
    let spec = spec(client);
    let manual = |command: Option<String>, note: &str| Action::Manual {
        command,
        note: Some(note.to_owned()),
    };
    let source = &found.source;
    // What the user runs where Vela does not: the CLI's own update where it
    // updates it, else its manager's.
    let own = match (source, source.package()) {
        (source, _) if updates_itself(client, source) => Some(spec.command.to_owned()),
        (Source::Brew { cask, name, .. }, _) => Some(format!(
            "brew upgrade {}{name}",
            if *cask { "--cask " } else { "" }
        )),
        (source, Some(package)) => installing(source, package).map(typed),
        _ => Some(spec.command.to_owned()),
    };
    if root {
        return manual(
            own,
            "以 root 运行的实例只检测、不执行更新，请以该用户身份更新",
        );
    }
    if disabled {
        return manual(None, "Claude Code 设置了 DISABLE_UPDATES，已禁止更新");
    }
    if let Source::Brew { cask, name, .. } = source {
        return match &found.tool {
            Some(brew) if found.writable => {
                let mut argv: Vec<OsString> = vec![brew.into(), "upgrade".into()];
                if *cask {
                    argv.push("--cask".into());
                }
                argv.push(name.into());
                Action::Run(argv)
            }
            _ => manual(own, "由 Homebrew 安装，请用 Homebrew 更新"),
        };
    }
    if !found.writable {
        return manual(own, "安装目录不可写，请自行更新");
    }
    let update = || Action::Run(vec![found.entry.clone().into(), "update".into()]);
    let Some(package) = source.package() else {
        return match source {
            Source::Official => update(),
            _ => manual(own, "无法确认安装方式，请自行更新"),
        };
    };
    let wanted = wanted.or(spec.packages.first().copied()).unwrap_or(package);
    if wanted != package {
        return manual(
            installing(source, wanted).map(typed),
            &format!("{} 已改名为 {wanted}，请改装新包", client.name()),
        );
    }
    if updates_itself(client, source) {
        return update();
    }
    match (installing(source, package), &found.tool) {
        (Some((_, args)), Some(tool)) => Action::Run(
            std::iter::once(tool.into())
                .chain(args.into_iter().map(OsString::from))
                .collect(),
        ),
        _ => manual(
            own,
            &format!("未找到安装它的 {}，请自行更新", manager_name(source)),
        ),
    }
}

/// Why a CLI found is not run at all. A `.cmd` is run only as a node package
/// manager's or pi's own installer's, told by the files beside it; a server
/// running as root runs only what root alone could have put there.
pub(super) fn refusal(
    client: ClientId,
    entry: &Path,
    real: &Path,
    source: &Source,
    euid: u32,
) -> Option<&'static str> {
    let told = match source {
        Source::Npm { .. } | Source::Pnpm { .. } | Source::Yarn { .. } | Source::Volta { .. } => {
            true
        }
        Source::Official => client == ClientId::Pi,
        _ => false,
    };
    if has_extension(entry, "cmd") && !told {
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
