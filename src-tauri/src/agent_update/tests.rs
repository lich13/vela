use super::*;
use latest::{agy_platform, combined, manifest, npm, pi, pointer, Latest, Told};
use locate::{
    by_path, by_script, classify, dsh_action, dsh_source, located, refusal, written, Absent, Found,
    Install,
};
use output::{clean, fit, homes_of, masked, report, shown, LEFT_OUT};
use process::{kept, Capture, Ran};
use system::Manager;

const CLAUDE: &str = "@anthropic-ai/claude-code";
const CODEX: &str = "@openai/codex";
const PI: &str = "@earendil-works/pi-coding-agent";
const DSH: &str = "@deepseek-ai/dsh";

fn v(text: &str) -> semver::Version {
    semver::Version::parse(text).unwrap()
}

fn places() -> Places {
    Places {
        codex: "/Users/fixture/.codex".into(),
        claude: "/Users/fixture/.claude".into(),
        grok: "/Users/fixture/.grok".into(),
        dsh: "/Users/fixture/.dsh".into(),
        pi: "/Users/fixture/.pi/agent".into(),
        codex_cli: None,
        managers: Managers {
            root: "/home/fixture/no-records".into(),
            ..Managers::default()
        },
    }
}

/// Where `real` came from, reached through `entry`, with nothing beside it.
fn source(client: ClientId, entry: &str, real: &str) -> Source {
    by_path(client, Path::new(entry), Path::new(real), &places(), |_| {
        false
    })
}

/// The one test that takes the turn itself, which all of them would share.
#[cfg(feature = "desktop")]
#[tokio::test]
async fn velas_own_update_and_a_platforms_keep_each_other_back() {
    let agent = TURN.take(Updating::Agent).unwrap();
    let refused = |turn: Result<Taken<'static>>| turn.err().map(|e| (e.code, e.message));
    let why = |message: &str| Some((code::BUSY.to_owned(), message.to_owned()));
    assert_eq!(
        refused(hold_for_vela()),
        why("平台 CLI 正在更新，完成后才能更新 Vela")
    );
    assert_eq!(
        refused(TURN.take(Updating::Agent)),
        why("另一个 Agent 正在更新，请稍候")
    );
    drop(agent);

    let vela = hold_for_vela().unwrap();
    let home = tempfile::tempdir().unwrap();
    let r = Runtime::at(
        std::sync::Arc::new(crate::runtime::Silent),
        home.path().to_path_buf(),
        home.path().join(".codex"),
    )
    .unwrap();
    let error = update_agent(&r, ClientId::Codex).await.unwrap_err();
    assert_eq!(error.code, code::BUSY);
    assert_eq!(error.message, "Vela 正在更新，重新启动后才能更新平台 CLI");
    // Refused, it has not taken the turn from who holds it.
    assert!(TURN.take(Updating::Agent).is_err());
    drop(vela);
    assert!(TURN.take(Updating::Agent).is_ok());
}

/// A version manager that says nothing.
fn nothing(_: &Path, _: &str, _: &[(&'static str, OsString)]) -> Option<PathBuf> {
    None
}

/// Where the CLI at `entry`, leading to `real`, came from, told in full.
fn classified(client: ClientId, entry: &Path, real: &Path, places: &Places) -> Install {
    classify(client, entry, real, places, None, &nothing)
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A temporary folder, as the system names it.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

#[test]
fn versions_are_read_the_way_each_cli_prints_them() {
    let read = |client, printed: &str| version(client, printed).map(|v| v.to_string());
    assert_eq!(
        read(ClientId::Codex, "codex-cli 0.175.0\n").as_deref(),
        Some("0.175.0")
    );
    assert_eq!(
        read(ClientId::Claude, "2.1.346 (Claude Code)\n").as_deref(),
        Some("2.1.346")
    );
    assert_eq!(
        read(ClientId::Grok, "grok 1.0.106 (f5c6f2a85b5a)\n").as_deref(),
        Some("1.0.106")
    );
    assert_eq!(
        read(ClientId::Grok, "grok 0.2.5 (abc1234) [stable]").as_deref(),
        Some("0.2.5")
    );
    assert_eq!(read(ClientId::Agy, "1.5.28\n").as_deref(), Some("1.5.28"));
    assert_eq!(
        read(
            ClientId::Agy,
            "Antigravity CLI v1.5.30 (build 6546581994995712)"
        )
        .as_deref(),
        Some("1.5.30")
    );
    assert_eq!(read(ClientId::Pi, "\n1.10.0\n").as_deref(), Some("1.10.0"));
    assert_eq!(
        read(ClientId::Dsh, "0.3.0-rc.1").as_deref(),
        Some("0.3.0-rc.1")
    );
    for (client, printed) in [
        (ClientId::Codex, "codex-cli"),
        (ClientId::Claude, "Claude Code"),
        (ClientId::Grok, "grok"),
        (ClientId::Pi, ""),
        (ClientId::Agy, "no version here"),
    ] {
        assert_eq!(version(client, printed), None, "{printed}");
    }
}

#[test]
fn the_install_is_told_by_where_the_cli_really_lives() {
    // npm, under Homebrew's node or nvm's.
    assert_eq!(
        source(
            ClientId::Codex,
            "/opt/homebrew/bin/codex",
            "/opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Npm {
            package: "@openai/codex"
        }
    );
    assert_eq!(
        source(
            ClientId::Pi,
            "/opt/homebrew/bin/pi",
            "/opt/homebrew/lib/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js"
        ),
        Source::Npm {
            package: "@earendil-works/pi-coding-agent"
        }
    );
    assert_eq!(
        source(
            ClientId::Pi,
            "/Users/fixture/.nvm/versions/node/v22.0.0/bin/pi",
            "/Users/fixture/.nvm/versions/node/v22.0.0/lib/node_modules/@mariozechner/pi-coding-agent/dist/cli.js"
        ),
        Source::Npm {
            package: "@mariozechner/pi-coding-agent"
        }
    );
    // Claude's native binary from its npm package's platform package.
    assert_eq!(
        source(
            ClientId::Claude,
            "/usr/local/bin/claude",
            "/usr/local/lib/node_modules/@anthropic-ai/claude-code-darwin-arm64/claude"
        ),
        Source::Npm {
            package: "@anthropic-ai/claude-code"
        }
    );
    // npm's packages in the Cellar of Homebrew's node are still npm's.
    assert_eq!(
        source(
            ClientId::Codex,
            "/usr/local/bin/codex",
            "/usr/local/Cellar/node/24.1.0/lib/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Npm {
            package: "@openai/codex"
        }
    );
    // Homebrew formulae and casks.
    assert_eq!(
        source(
            ClientId::Pi,
            "/opt/homebrew/bin/pi",
            "/opt/homebrew/Cellar/pi-coding-agent/1.10.0/bin/pi"
        ),
        Source::Brew {
            prefix: "/opt/homebrew".into(),
            cask: false,
            name: "pi-coding-agent".into()
        }
    );
    assert_eq!(
        source(
            ClientId::Claude,
            "/opt/homebrew/bin/claude",
            "/opt/homebrew/Caskroom/claude-code@latest/2.1.346/claude"
        ),
        Source::Brew {
            prefix: "/opt/homebrew".into(),
            cask: true,
            name: "claude-code@latest".into()
        }
    );
    // The platforms' own installers.
    for (client, entry, real) in [
        (
            ClientId::Claude,
            "/Users/fixture/.local/bin/claude",
            "/Users/fixture/.local/share/claude/versions/2.1.346",
        ),
        (
            ClientId::Claude,
            "C:\\Users\\fixture\\.local\\bin\\claude.exe",
            "\\\\?\\C:\\Users\\fixture\\.local\\bin\\claude.exe",
        ),
        (
            ClientId::Codex,
            "/Users/fixture/.local/bin/codex",
            "/Users/fixture/.codex/packages/standalone/releases/0.174.0-x86_64-unknown-linux-musl/bin/codex",
        ),
        (
            ClientId::Grok,
            "/usr/local/bin/grok",
            "/Users/fixture/.grok/downloads/grok-1.0.106-macos-aarch64",
        ),
        (
            ClientId::Pi,
            "/Users/fixture/.local/bin/pi",
            "/Users/fixture/.pi/agent/install/releases/1.10.0/bin/pi",
        ),
        (
            ClientId::Agy,
            "/Users/fixture/.local/bin/agy",
            "/Users/fixture/.local/bin/agy",
        ),
    ] {
        assert_eq!(source(client, entry, real), Source::Official, "{real}");
    }
    // WinGet, through its links.
    assert_eq!(
        source(
            ClientId::Grok,
            "C:\\Users\\fixture\\AppData\\Local\\Microsoft\\WinGet\\Links\\grok.exe",
            "\\\\?\\C:\\Users\\fixture\\AppData\\Local\\Microsoft\\WinGet\\Packages\\xAI.GrokBuild_Microsoft.Winget.Source_8wekyb3d8bbwe\\grok.exe"
        ),
        Source::Winget {
            id: "xAI.GrokBuild".into()
        }
    );
    // A Windows `.cmd` is npm's only with its package beside it.
    let cmd = Path::new("C:\\Users\\fixture\\AppData\\Roaming\\npm\\codex.cmd");
    assert_eq!(
        by_path(ClientId::Codex, cmd, cmd, &places(), |package| package
            == "@openai/codex"),
        Source::Npm {
            package: "@openai/codex"
        }
    );
    assert_eq!(
        by_path(ClientId::Codex, cmd, cmd, &places(), |_| false),
        Source::Unknown
    );
    // Anything else is not known.
    assert_eq!(
        source(ClientId::Claude, "/usr/bin/claude", "/usr/bin/claude"),
        Source::Unknown
    );
    assert_eq!(
        source(ClientId::Agy, "/usr/local/bin/agy", "/usr/local/bin/agy"),
        Source::Unknown
    );
    // Homebrew's wrapper of a cask, and pi's managed launcher.
    let wrapper = "#!/bin/bash\nexport AGY_CLI_DISABLE_AUTO_UPDATE=\"true\"\nexec \"/opt/homebrew/Caskroom/antigravity-cli/1.5.30,6546581994995712/antigravity\" \"$@\"\n";
    assert_eq!(
        by_script(ClientId::Agy, wrapper),
        Source::Brew {
            prefix: "/opt/homebrew".into(),
            cask: true,
            name: "antigravity-cli".into()
        }
    );
    let launcher =
        "#!/bin/sh\nPI_MANAGED_INSTALL_ROOT=\"$HOME/.pi/agent/install\" exec node \"$@\"\n";
    assert_eq!(by_script(ClientId::Pi, launcher), Source::Official);
    assert_eq!(by_script(ClientId::Codex, launcher), Source::Unknown);
    // DSH, by the file that gave its version.
    assert_eq!(
        dsh_source(Path::new(
            "/Applications/DeepSeek Harness.app/Contents/Resources/runtime/cli/package.json"
        )),
        Source::App
    );
    assert_eq!(
        dsh_source(Path::new(
            "/opt/homebrew/lib/node_modules/@deepseek-ai/dsh/package.json"
        )),
        Source::Npm {
            package: "@deepseek-ai/dsh"
        }
    );
    assert_eq!(
        dsh_source(Path::new("/Users/fixture/.dsh/runtime/package.json")),
        Source::Unknown
    );
}

// The names looked for are Unix's here.
#[cfg(unix)]
#[test]
fn a_script_is_read_for_the_copies_of_the_cli_it_starts() {
    let home = Path::new("/home/fixture");
    // One put in a shared directory for other users: root goes through sudo.
    let shared = "#!/bin/sh\nset -eu\nif [ \"$(id -u)\" -eq 0 ]; then\n    exec sudo -u fixture -H --preserve-env=TERM,HTTPS_PROXY /home/fixture/.local/bin/claude \"$@\"\nfi\nexport PATH=\"/home/fixture/.local/bin:/usr/local/bin:$PATH\"\nexec /home/fixture/.local/bin/claude \"$@\"\n";
    assert_eq!(
        locate::started(ClientId::Claude, shared, Some(home)),
        vec![PathBuf::from("/home/fixture/.local/bin/claude")]
    );
    assert!(locate::started(ClientId::Codex, shared, Some(home)).is_empty());
    // Under `$HOME`, with braces or without; comments are passed over.
    let homed =
        "#!/bin/sh\n# exec /opt/old/codex \"$@\"\nexec \"$HOME/.local/bin/codex\" \"$@\"\nexec ${HOME}/bin/codex\n";
    assert_eq!(
        locate::started(ClientId::Codex, homed, Some(home)),
        vec![home.join(".local/bin/codex"), home.join("bin/codex")]
    );
    assert!(locate::started(ClientId::Codex, homed, None).is_empty());
    // A relative path, or a file not named as the CLI, is no copy of it.
    assert!(locate::started(
        ClientId::Codex,
        "#!/bin/sh\nexec node /opt/fixture/cli.js \"$@\"\nexec bin/codex\nexec /opt/codex-old\n",
        Some(home)
    )
    .is_empty());
}

#[cfg(unix)]
#[test]
fn a_wrapper_is_told_by_the_one_copy_it_starts_and_still_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let release =
        home.join(".codex/packages/standalone/releases/0.174.0-x86_64-unknown-linux-musl/bin");
    std::fs::create_dir_all(&release).unwrap();
    std::fs::write(release.join("codex"), "fixture").unwrap();
    let local = home.join(".local/bin");
    std::fs::create_dir_all(&local).unwrap();
    std::os::unix::fs::symlink(release.join("codex"), local.join("codex")).unwrap();
    let shared = root.join("usr/local/bin");
    std::fs::create_dir_all(&shared).unwrap();
    let wrapper = shared.join("codex");
    let write = |text: String| std::fs::write(&wrapper, text).unwrap();
    write(format!(
        "#!/bin/sh\nexec {} \"$@\"\n",
        local.join("codex").display()
    ));
    let places = Places {
        codex: home.join(".codex"),
        ..places()
    };
    let classified = |places: &Places| {
        let install = classified(ClientId::Codex, &wrapper, &wrapper, places);
        (install.source, install.target)
    };
    assert_eq!(
        classified(&places),
        (Source::Official, release.join("codex"))
    );
    // It is still run through the script, and written beside the copy.
    let found = locate::find(
        ClientId::Codex,
        &Places {
            codex_cli: Some(wrapper.clone()),
            ..places.clone()
        },
        &nothing,
    )
    .unwrap();
    assert_eq!(found.entry, wrapper);
    assert_eq!(found.source, Source::Official);
    assert!(found.writable);
    // A copy that is itself not known leaves the script not known.
    let plain = root.join("opt/codex");
    std::fs::create_dir_all(plain.parent().unwrap()).unwrap();
    std::fs::write(&plain, "fixture").unwrap();
    write(format!("#!/bin/sh\nexec {} \"$@\"\n", plain.display()));
    assert_eq!(classified(&places), (Source::Unknown, wrapper.clone()));
    // Two copies leave which one runs to the script; the same one twice is one.
    write(format!(
        "#!/bin/sh\n[ -x /x ] && exec {} \"$@\"\nexec {} \"$@\"\n",
        local.join("codex").display(),
        plain.display()
    ));
    assert_eq!(classified(&places), (Source::Unknown, wrapper.clone()));
    write(format!(
        "#!/bin/sh\n[ -x /x ] && exec {} \"$@\"\nexec {} \"$@\"\n",
        local.join("codex").display(),
        release.join("codex").display()
    ));
    assert_eq!(
        classified(&places),
        (Source::Official, release.join("codex"))
    );
    // One that starts nothing that is there, or only itself, is not known.
    write(format!(
        "#!/bin/sh\nexec {} \"$@\"\nexec {} \"$@\"\n",
        root.join("gone/codex").display(),
        wrapper.display()
    ));
    assert_eq!(classified(&places), (Source::Unknown, wrapper.clone()));
}

#[test]
fn each_manager_is_told_by_its_folders_before_npm_s_own() {
    use ClientId::*;
    // pnpm's global folder, its packages linked rather than scripted.
    assert_eq!(
        source(
            Codex,
            "/Users/fixture/Library/pnpm/codex",
            "/Users/fixture/Library/pnpm/global/5/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Pnpm {
            package: CODEX,
            home: Some("/Users/fixture/Library/pnpm".into())
        }
    );
    assert_eq!(
        source(
            Codex,
            "/home/fixture/.local/bin/codex",
            "/home/fixture/project/node_modules/.pnpm/@openai+codex@0.177.4/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Pnpm {
            package: CODEX,
            home: None
        }
    );
    // Yarn 1's global folder: its own, XDG's, Windows'.
    for real in [
        "/home/fixture/.config/yarn/global/node_modules/@openai/codex/bin/codex.js",
        "/home/fixture/.local/share/yarn/global/node_modules/@openai/codex/bin/codex.js",
        "C:\\Users\\fixture\\AppData\\Local\\Yarn\\Data\\global\\node_modules\\@openai\\codex\\bin\\codex.js",
    ] {
        assert_eq!(
            source(Codex, "/home/fixture/.yarn/bin/codex", real),
            Source::Yarn { package: CODEX },
            "{real}"
        );
    }
    // Bun's, under its own folder or another `BUN_INSTALL`.
    for real in [
        "/home/fixture/.bun/install/global/node_modules/@anthropic-ai/claude-code/bin/claude.exe",
        "/opt/fixture/bun/install/global/node_modules/@anthropic-ai/claude-code/bin/claude.exe",
    ] {
        assert_eq!(
            source(Claude, "/home/fixture/.bun/bin/claude", real),
            Source::Bun { package: CLAUDE },
            "{real}"
        );
    }
    // Volta's image of a package.
    assert_eq!(
        source(
            Codex,
            "/Users/fixture/.volta/bin/codex",
            "/Users/fixture/.volta/tools/image/packages/@openai/codex/lib/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Volta {
            package: CODEX,
            home: "/Users/fixture/.volta".into()
        }
    );
    // mise's own tools, by the name mise knows them by; the node it keeps
    // holds npm's.
    assert_eq!(
        source(
            Codex,
            "/home/fixture/.local/share/mise/shims/codex",
            "/home/fixture/.local/share/mise/installs/npm-openai-codex/0.177.4/lib/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Mise {
            tool: Some("npm:@openai/codex".into())
        }
    );
    assert_eq!(
        source(
            Claude,
            "/home/fixture/.local/share/mise/shims/claude",
            "/home/fixture/.local/share/mise/installs/claude/2.1.346/claude"
        ),
        Source::Mise {
            tool: Some("claude".into())
        }
    );
    assert_eq!(
        source(
            Claude,
            "/home/fixture/.local/share/mise/shims/claude",
            "/home/fixture/.local/share/mise/installs/aqua-anthropics-claude-code/2.1.346/claude"
        ),
        Source::Mise { tool: None }
    );
    assert_eq!(
        source(
            Codex,
            "/home/fixture/.local/share/mise/shims/codex",
            "/home/fixture/.local/share/mise/installs/node/22.0.0/lib/node_modules/@openai/codex/bin/codex.js"
        ),
        Source::Npm { package: CODEX }
    );
    // Deno's, which only a CLI published on npm can be.
    assert_eq!(
        source(
            Codex,
            "/home/fixture/.deno/bin/codex",
            "/home/fixture/.deno/bin/codex"
        ),
        Source::Deno { package: CODEX }
    );
    assert_eq!(
        source(
            Agy,
            "/home/fixture/.deno/bin/agy",
            "/home/fixture/.deno/bin/agy"
        ),
        Source::Unknown
    );
    // Scoop's and Chocolatey's folders.
    assert_eq!(
        source(
            Codex,
            "C:\\Users\\fixture\\scoop\\shims\\codex.exe",
            "C:\\Users\\fixture\\scoop\\apps\\codex\\current\\codex.exe"
        ),
        Source::Scoop {
            app: "codex".into()
        }
    );
    assert_eq!(
        source(
            Agy,
            "C:\\ProgramData\\chocolatey\\bin\\agy.exe",
            "C:\\ProgramData\\chocolatey\\lib\\antigravity-cli\\tools\\agy.exe"
        ),
        Source::Chocolatey {
            package: "antigravity-cli".into()
        }
    );
    // MacPorts', for the CLIs it has a port of.
    assert_eq!(
        source(Claude, "/opt/local/bin/claude", "/opt/local/bin/claude"),
        Source::MacPorts {
            port: "claude-code"
        }
    );
    assert_eq!(
        source(Grok, "/opt/local/bin/grok", "/opt/local/bin/grok"),
        Source::Unknown
    );
    // Nix's store, and a profile leading into it.
    assert_eq!(
        source(
            Pi,
            "/home/fixture/.nix-profile/bin/pi",
            "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-pi-coding-agent-1.10.0/bin/pi"
        ),
        Source::Nix
    );
    // A snap's command leads to snapd: told by the command.
    assert_eq!(
        source(Codex, "/snap/bin/codex", "/usr/lib/snapd/snapd"),
        Source::Snap {
            name: "codex".into()
        }
    );
    assert_eq!(
        source(
            Pi,
            "/home/fixture/.local/bin/pi",
            "/snap/pi-coding-agent/42/bin/pi"
        ),
        Source::Snap {
            name: "pi-coding-agent".into()
        }
    );
    // DSH's app on Windows puts its own folder on the path.
    let app = "C:\\Users\\fixture\\AppData\\Local\\Programs\\DeepSeek Harness\\resources\\runtime\\cli\\bin\\dsh.cmd";
    assert_eq!(source(Dsh, app, app), Source::App);
}

#[test]
fn homebrew_counts_only_under_the_names_the_cli_is_published_as() {
    use ClientId::*;
    let brew = |prefix: &str, cask: bool, name: &str| Source::Brew {
        prefix: prefix.into(),
        cask,
        name: name.into(),
    };
    assert_eq!(
        source(
            Grok,
            "/opt/homebrew/bin/grok",
            "/opt/homebrew/Caskroom/grok-build/2.0.21/agent-host-2.0.21-macos-aarch64"
        ),
        brew("/opt/homebrew", true, "grok-build")
    );
    // Linux's Homebrew is Homebrew too.
    assert_eq!(
        source(
            Codex,
            "/home/linuxbrew/.linuxbrew/bin/codex",
            "/home/linuxbrew/.linuxbrew/Caskroom/codex/0.177.4/bin/codex"
        ),
        brew("/home/linuxbrew/.linuxbrew", true, "codex")
    );
    // Homebrew's `grok` is a pattern matcher, its `dsh` a distributed shell.
    let other = |package: &str| Source::Other {
        package: package.into(),
        by: "Homebrew 软件包",
    };
    assert_eq!(
        source(
            Grok,
            "/opt/homebrew/bin/grok",
            "/opt/homebrew/Cellar/grok/0.9.2/bin/grok"
        ),
        other("grok")
    );
    assert_eq!(
        source(
            Dsh,
            "/opt/homebrew/bin/dsh",
            "/opt/homebrew/Cellar/dsh/0.25.10/bin/dsh"
        ),
        other("dsh")
    );
    assert_eq!(
        Absent::Other {
            package: "grok".into(),
            by: "Homebrew 软件包"
        }
        .message(Grok),
        "找到的 grok 属于 Homebrew 软件包 grok，不是 Grok Build"
    );
    // Any other formula is not the CLI's install.
    assert_eq!(
        source(
            Codex,
            "/opt/homebrew/bin/codex",
            "/opt/homebrew/Cellar/codex-fork/1.0.0/bin/codex"
        ),
        Source::Unknown
    );
}

/// `link` made to lead to `target`, folders and all.
#[cfg(unix)]
fn link(target: impl AsRef<Path>, link: &Path) {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// What a version manager was asked, and the one answer it gives.
#[cfg(unix)]
type Asked = std::cell::RefCell<Vec<(PathBuf, String, Vec<(&'static str, OsString)>)>>;

#[cfg(unix)]
#[test]
fn a_mise_shim_is_told_by_what_mise_says_it_starts() {
    let (_dir, root) = folder();
    // mise from Homebrew: its shims lead to the Cellar's mise.
    let mise = root.join("opt/homebrew/Cellar/mise/2026.12.0/bin/mise");
    write(&mise, "fixture");
    let data = root.join("home/.local/share/mise");
    let entry = data.join("shims/codex");
    link(&mise, &entry);
    let real = entry.canonicalize().unwrap();
    assert_eq!(real, mise);
    // npm's package in the node mise keeps.
    let node = data.join("installs/node/22.0.0");
    write(
        &node.join("lib/node_modules/@openai/codex/bin/codex.js"),
        "#!/usr/bin/env node\n",
    );
    link(
        "../lib/node_modules/@openai/codex/bin/codex.js",
        &node.join("bin/codex"),
    );
    write(&node.join("bin/npm"), "fixture");
    let log = Asked::default();
    let asked = &log;
    let answer = |file: PathBuf| {
        move |tool: &Path, name: &str, env: &[(&'static str, OsString)]| {
            asked
                .borrow_mut()
                .push((tool.to_owned(), name.to_owned(), env.to_vec()));
            Some(file.clone())
        }
    };
    let install = classify(
        ClientId::Codex,
        &entry,
        &real,
        &places(),
        None,
        &answer(node.join("bin/codex")),
    );
    assert_eq!(install.source, Source::Npm { package: CODEX });
    assert_eq!(
        install.target,
        node.join("lib/node_modules/@openai/codex/bin/codex.js")
    );
    assert_eq!(install.tool, Some(node.join("bin/npm")));
    let env = vec![("MISE_DATA_DIR", OsString::from(&data))];
    assert_eq!(install.env, env);
    assert_eq!(*log.borrow(), [(mise.clone(), "codex".to_owned(), env)]);
    // Unanswered, it is not known, and never Homebrew's mise.
    let install = classified(ClientId::Codex, &entry, &real, &places());
    assert_eq!(install.source, Source::Unknown);
    assert_eq!(install.target, mise);
    // A tool mise installed itself is mise's to update.
    let own = data.join("installs/npm-openai-codex/0.177.4/bin/codex");
    write(&own, "#!/usr/bin/env node\n");
    let install = classify(
        ClientId::Codex,
        &entry,
        &real,
        &places(),
        None,
        &answer(own),
    );
    assert_eq!(
        install.source,
        Source::Mise {
            tool: Some("npm:@openai/codex".into())
        }
    );
}

#[cfg(unix)]
#[test]
fn asdf_and_nodenv_shims_are_told_by_what_they_say_they_start() {
    let (_dir, root) = folder();
    let npm_install = |prefix: &Path| {
        write(
            &prefix.join("lib/node_modules/@openai/codex/bin/codex.js"),
            "#!/usr/bin/env node\n",
        );
        link(
            "../lib/node_modules/@openai/codex/bin/codex.js",
            &prefix.join("bin/codex"),
        );
        prefix.join("bin/codex")
    };
    // asdf's shim names its asdf, which is put on the path as it runs.
    let data = root.join("home/.asdf");
    let asdf = data.join("bin/asdf");
    write(&asdf, "fixture");
    let entry = data.join("shims/codex");
    write(
        &entry,
        &format!(
            "#!/usr/bin/env bash\n# asdf-plugin: nodejs 22.0.0\nexec {} exec \"codex\" \"$@\"\n",
            asdf.display()
        ),
    );
    let started = npm_install(&data.join("installs/nodejs/22.0.0"));
    let asked = Asked::default();
    let which = |tool: &Path, name: &str, env: &[(&'static str, OsString)]| {
        asked
            .borrow_mut()
            .push((tool.to_owned(), name.to_owned(), env.to_vec()));
        Some(started.clone())
    };
    let install = classify(ClientId::Codex, &entry, &entry, &places(), None, &which);
    assert_eq!(install.source, Source::Npm { package: CODEX });
    assert_eq!(install.path, std::slice::from_ref(&asdf));
    let env = vec![("ASDF_DATA_DIR", OsString::from(&data))];
    assert_eq!(install.env, env);
    assert_eq!(asked.borrow()[0], (asdf, "codex".to_owned(), env));
    // asdf's own, in a folder of another name, by what it says it is.
    write(&root.join("opt/tools/bin/asdf"), "fixture");
    let elsewhere = root.join("opt/tools/shims/codex");
    write(
        &elsewhere,
        "#!/usr/bin/env bash\n# asdf-plugin: nodejs 22.0.0\nexec asdf exec \"codex\" \"$@\"\n",
    );
    let install = classify(
        ClientId::Codex,
        &elsewhere,
        &elsewhere,
        &places(),
        None,
        &which,
    );
    assert_eq!(install.source, Source::Npm { package: CODEX });
    // nodenv's names the nodenv it runs.
    let nodenv_root = root.join("home/.nodenv");
    let nodenv = nodenv_root.join("libexec/nodenv");
    write(&nodenv, "fixture");
    let entry = nodenv_root.join("shims/codex");
    write(
        &entry,
        &format!(
            "#!/usr/bin/env bash\nset -e\nprogram=\"${{0##*/}}\"\nexport NODENV_ROOT=\"{}\"\nexec \"{}\" exec \"$program\" \"$@\"\n",
            nodenv_root.display(),
            nodenv.display()
        ),
    );
    let started = npm_install(&nodenv_root.join("versions/22.0.0"));
    let which = |tool: &Path, _: &str, _: &[(&'static str, OsString)]| {
        (tool == nodenv).then(|| started.clone())
    };
    let install = classify(ClientId::Codex, &entry, &entry, &places(), None, &which);
    assert_eq!(install.source, Source::Npm { package: CODEX });
    assert_eq!(install.env, [("NODENV_ROOT", OsString::from(&nodenv_root))]);
    // Unanswered, as for root, a shim is not known.
    let install = classified(ClientId::Codex, &entry, &entry, &places());
    assert_eq!(install.source, Source::Unknown);
}

#[cfg(unix)]
#[test]
fn a_volta_shim_is_told_by_the_package_volta_keeps() {
    let (_dir, root) = folder();
    // Volta from Homebrew: its shims lead to the Cellar's `volta-shim`.
    let cellar = root.join("opt/homebrew/Cellar/volta/2.0.2/bin");
    write(&cellar.join("volta-shim"), "fixture");
    write(&cellar.join("volta"), "fixture");
    let home = root.join("home/.volta");
    let entry = home.join("bin/codex");
    link(cellar.join("volta-shim"), &entry);
    let real = entry.canonicalize().unwrap();
    let image = home.join("tools/image/packages/@openai/codex/lib/node_modules/@openai/codex");
    std::fs::create_dir_all(&image).unwrap();
    let install = classified(ClientId::Codex, &entry, &real, &places());
    assert_eq!(
        install.source,
        Source::Volta {
            package: CODEX,
            home: home.clone()
        }
    );
    assert_eq!(install.target, image);
    assert_eq!(install.tool, Some(cellar.join("volta")));
    assert_eq!(install.env, [("VOLTA_HOME", OsString::from(&home))]);
    // Volta's own `volta` first.
    write(&home.join("bin/volta"), "fixture");
    let install = classified(ClientId::Codex, &entry, &real, &places());
    assert_eq!(install.tool, Some(home.join("bin/volta")));
    // A package Volta does not keep is not known, and never Homebrew's.
    std::fs::remove_dir_all(home.join("tools")).unwrap();
    let install = classified(ClientId::Codex, &entry, &real, &places());
    assert_eq!(install.source, Source::Unknown);
}

// Windows spells the folders told from a note with `/`.
#[cfg(unix)]
#[test]
fn the_files_a_manager_keeps_beside_an_entry_tell_it() {
    let (_dir, root) = folder();
    let told = |client, entry: &Path| classified(client, entry, entry, &places());
    // pnpm's script notes what it starts on its last line.
    let pnpm = root.join("home/.local/share/pnpm");
    let target = pnpm.join(
        "global/v11/0123abcd/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
    );
    write(&target, "#!/usr/bin/env node\n");
    let entry = pnpm.join("bin/pi");
    write(
        &entry,
        &format!(
            "#!/bin/sh\nbasedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\nexec node \"$basedir/../global/v11/0123abcd/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js\" \"$@\"\n# cmd-shim-target={}\n",
            target.display()
        ),
    );
    let install = told(ClientId::Pi, &entry);
    assert_eq!(
        install.source,
        Source::Pnpm {
            package: PI,
            home: Some(pnpm.clone())
        }
    );
    assert_eq!(install.target, target);
    assert_eq!(install.tool, None);
    assert_eq!(install.env, [("PNPM_HOME", OsString::from(&pnpm))]);
    // Its own pnpm, in `PNPM_HOME` or the global folder beside the entry.
    write(&pnpm.join("pnpm"), "fixture");
    assert_eq!(told(ClientId::Pi, &entry).tool, Some(pnpm.join("pnpm")));
    write(&pnpm.join("bin/pnpm"), "fixture");
    assert_eq!(told(ClientId::Pi, &entry).tool, Some(pnpm.join("bin/pnpm")));
    // On Windows the shell script beside the `.cmd` notes it, or the `.cmd`
    // names pnpm's global folder.
    let windows = root.join("AppData/Local/pnpm");
    write(
        &windows.join("codex"),
        &format!(
            "#!/bin/sh\n# cmd-shim-target={}\n",
            windows
                .join("global/5/node_modules/@openai/codex/bin/codex.js")
                .display()
        ),
    );
    write(&windows.join("codex.cmd"), "@SETLOCAL\n");
    assert_eq!(
        told(ClientId::Codex, &windows.join("codex.cmd")).source,
        Source::Pnpm {
            package: CODEX,
            home: Some(windows.clone())
        }
    );
    let cmd = root.join("AppData/Local/pnpm11/bin/codex.cmd");
    write(
        &cmd,
        "@SETLOCAL\r\n\"%~dp0\\..\\global\\v11\\0123abcd\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n",
    );
    assert_eq!(
        told(ClientId::Codex, &cmd).source,
        Source::Pnpm {
            package: CODEX,
            home: Some(root.join("AppData/Local/pnpm11"))
        }
    );
    // Scoop's shim names its app's file in the `.shim` beside it.
    let shim = root.join("scoop/shims/agy.exe");
    write(&shim, "MZ");
    write(
        &shim.with_extension("shim"),
        "path = \"C:\\Users\\fixture\\scoop\\apps\\antigravity-cli\\current\\antigravity-cli.exe\"\nargs = \n",
    );
    assert_eq!(
        told(ClientId::Agy, &shim).source,
        Source::Scoop {
            app: "antigravity-cli".into()
        }
    );
    // Chocolatey's shim, by the package Chocolatey keeps.
    let choco = root.join("ProgramData/chocolatey");
    write(&choco.join("bin/agy.exe"), "MZ");
    assert_eq!(
        told(ClientId::Agy, &choco.join("bin/agy.exe")).source,
        Source::Unknown
    );
    std::fs::create_dir_all(choco.join("lib/antigravity-cli")).unwrap();
    assert_eq!(
        told(ClientId::Agy, &choco.join("bin/agy.exe")).source,
        Source::Chocolatey {
            package: "antigravity-cli".into()
        }
    );
    // Bun's shim on Windows names its package in UTF-16 beside it.
    let bun = root.join(".bun");
    write(&bun.join("bin/codex.exe"), "MZ");
    let note: Vec<u8> = "install\\global\\node_modules\\@openai\\codex\\bin\\codex.js\"\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(bun.join("bin/codex.bunx"), note).unwrap();
    let install = told(ClientId::Codex, &bun.join("bin/codex.exe"));
    assert_eq!(install.source, Source::Bun { package: CODEX });
    assert_eq!(install.env, [("BUN_INSTALL", OsString::from(&bun))]);
    // Yarn's `.cmd` on Windows, by the package in its global folder.
    let yarn = root.join("AppData/Local/Yarn");
    write(
        &yarn.join("bin/codex.cmd"),
        "@\"%~dp0\\..\\Data\\global\\node_modules\\.bin\\codex.cmd\" %*\r\n",
    );
    std::fs::create_dir_all(yarn.join("Data/global/node_modules/@openai/codex")).unwrap();
    assert_eq!(
        told(ClientId::Codex, &yarn.join("bin/codex.cmd")).source,
        Source::Yarn { package: CODEX }
    );
    // Volta's `.cmd` on Windows, by the package Volta keeps.
    let volta = root.join("AppData/Local/Volta");
    write(
        &volta.join("bin/codex.cmd"),
        "@echo off\r\nvolta run %~n0 %*\r\n",
    );
    let image = volta.join("tools/image/packages/@openai/codex/node_modules/@openai/codex");
    std::fs::create_dir_all(&image).unwrap();
    let install = told(ClientId::Codex, &volta.join("bin/codex.cmd"));
    assert_eq!(
        install.source,
        Source::Volta {
            package: CODEX,
            home: volta.clone()
        }
    );
    assert_eq!(install.target, image);
    // pi's own installer on Windows: its launcher and the note of its
    // install beside the `.cmd`.
    let agent = root.join(".pi/agent");
    let cmd = agent.join("bin/pi.cmd");
    write(&cmd, "@echo off\r\n");
    write(&agent.join("bin/pi-launcher.js"), "fixture");
    assert_eq!(told(ClientId::Pi, &cmd).source, Source::Unknown);
    write(
        &agent.join("install/managed-install.json"),
        r#"{"kind": "pi-managed-install", "schemaVersion": 1, "layout": "releases-v1"}"#,
    );
    assert_eq!(told(ClientId::Pi, &cmd).source, Source::Official);
}

#[test]
fn system_packages_are_told_by_their_managers_records() {
    use ClientId::*;
    let (_dir, root) = folder();
    let at = |name: &str| {
        let root = root.join(name);
        std::fs::create_dir_all(&root).unwrap();
        Places {
            managers: Managers {
                root,
                ..Managers::default()
            },
            ..places()
        }
    };
    let told = |client, path: &str, places: &Places| {
        classified(client, Path::new(path), Path::new(path), places).source
    };
    let system = |manager, package: Option<&str>| Source::System {
        manager,
        package: package.map(str::to_owned),
    };
    let other = |package: &str| Source::Other {
        package: package.into(),
        by: "系统软件包",
    };
    // dpkg's list of each package's files.
    let debian = at("debian");
    let info = debian.managers.root.join("var/lib/dpkg/info");
    assert_eq!(told(Claude, "/usr/bin/claude", &debian), Source::Unknown);
    write(
        &info.join("claude-code.list"),
        "/.\n/usr\n/usr/bin\n/usr/bin/claude\n/usr/share/doc/claude-code/copyright\n/opt/fixture/claude\n",
    );
    assert_eq!(
        told(Claude, "/usr/bin/claude", &debian),
        system(Manager::Apt, Some("claude-code"))
    );
    // Only where the system's packages put programs.
    assert_eq!(
        told(Claude, "/opt/fixture/claude", &debian),
        Source::Unknown
    );
    // Ubuntu's `dsh` and `pi` are other programs: under `/bin` before
    // `/usr/bin` took it in, or for one architecture of several.
    write(&info.join("dsh.list"), "/.\n/bin\n/bin/dsh\n");
    // Windows takes no `:` in a file's name; dpkg is not there anyway.
    let pi = if cfg!(windows) {
        "pi.list"
    } else {
        "pi:amd64.list"
    };
    write(&info.join(pi), "/.\n/usr/bin/pi\n");
    assert_eq!(told(Dsh, "/usr/bin/dsh", &debian), other("dsh"));
    assert_eq!(told(Pi, "/usr/bin/pi", &debian), other("pi"));
    assert_eq!(
        located(Dsh, Path::new("/usr/bin/dsh"), &debian, &nothing).err(),
        Some(Absent::Other {
            package: "dsh".into(),
            by: "系统软件包"
        })
    );
    let row = missing(
        Dsh,
        Absent::Other {
            package: "dsh".into(),
            by: "系统软件包",
        },
    );
    assert_eq!(row.status, Status::Missing);
    assert_eq!(
        row.error.as_deref(),
        Some("找到的 dsh 属于系统软件包 dsh，不是 DeepSeek Harness")
    );
    // pacman's record of each package, its own or the AUR's.
    let arch = at("arch");
    let local = arch.managers.root.join("var/lib/pacman/local");
    write(
        &local.join("openai-codex-0.177.4-1/files"),
        "%FILES%\nusr/\nusr/bin/\nusr/bin/codex\n\n%BACKUP%\n",
    );
    write(
        &local.join("claude-code-bin-2.1.346-1/files"),
        "%FILES%\nusr/bin/claude\n",
    );
    write(
        &local.join("claude-desktop-1.0.0-1/files"),
        "%FILES%\nusr/bin/agy\n",
    );
    assert_eq!(
        told(Codex, "/usr/bin/codex", &arch),
        system(Manager::Pacman, Some("openai-codex"))
    );
    assert_eq!(
        told(Claude, "/usr/bin/claude", &arch),
        system(Manager::Pacman, Some("claude-code-bin"))
    );
    assert_eq!(told(Agy, "/usr/bin/agy", &arch), Source::Unknown);
    // Alpine's one record.
    let alpine = at("alpine");
    write(
        &alpine.managers.root.join("lib/apk/db/installed"),
        "C:Q1fixture=\nP:musl\nV:1.2.5-r0\nF:lib\nR:ld-musl-x86_64.so.1\n\nC:Q2fixture=\nP:claude-code\nV:2.1.346-r0\nF:usr/bin\nR:claude\n\n",
    );
    assert_eq!(
        told(Claude, "/usr/bin/claude", &alpine),
        system(Manager::Apk, Some("claude-code"))
    );
    // RPM's database is not text: a system package of no told name, DNF's
    // where there is one.
    let fedora = at("fedora");
    std::fs::create_dir_all(fedora.managers.root.join("var/lib/rpm")).unwrap();
    assert_eq!(
        told(Claude, "/usr/bin/claude", &fedora),
        system(Manager::Rpm, None)
    );
    write(&fedora.managers.root.join("usr/bin/dnf"), "fixture");
    assert_eq!(
        told(Claude, "/usr/bin/claude", &fedora),
        system(Manager::Dnf, None)
    );
    // Beside another manager's records, RPM's are not the system's.
    write(&fedora.managers.root.join("var/lib/dpkg/status"), "");
    assert_eq!(told(Claude, "/usr/bin/claude", &fedora), Source::Unknown);
}

#[test]
fn dsh_is_told_by_the_file_that_gave_its_version() {
    for (file, expected) in [
        (
            "/home/fixture/.bun/install/global/node_modules/@deepseek-ai/dsh/package.json",
            Source::Bun { package: DSH },
        ),
        (
            "/Users/fixture/Library/pnpm/global/5/node_modules/@deepseek-ai/dsh/package.json",
            Source::Pnpm {
                package: DSH,
                home: Some("/Users/fixture/Library/pnpm".into()),
            },
        ),
        (
            "/home/fixture/.config/yarn/global/node_modules/@deepseek-ai/dsh/package.json",
            Source::Yarn { package: DSH },
        ),
        (
            "/Users/fixture/.volta/tools/image/packages/@deepseek-ai/dsh/lib/node_modules/@deepseek-ai/dsh/package.json",
            Source::Volta {
                package: DSH,
                home: "/Users/fixture/.volta".into(),
            },
        ),
        (
            "C:\\Users\\fixture\\AppData\\Local\\Programs\\DeepSeek Harness\\resources\\runtime\\cli\\package.json",
            Source::App,
        ),
        (
            "/Applications/DeepSeek Harness.app/Contents/Info.plist",
            Source::App,
        ),
    ] {
        assert_eq!(dsh_source(Path::new(file)), expected, "{file}");
    }
}

/// The program and arguments Vela runs, or the command it names.
type Done = std::result::Result<Vec<String>, Option<String>>;

/// What Vela does about `client` installed as `found`.
fn act(client: ClientId, found: &Found) -> Done {
    match locate::action(client, found, false, false, None) {
        Action::Run(argv) => Ok(argv
            .into_iter()
            .map(|word| word.into_string().unwrap())
            .collect()),
        Action::Manual { command, .. } => Err(command),
    }
}

#[test]
fn each_install_is_updated_by_what_updates_it() {
    use ClientId::*;
    let entry = "/home/fixture/bin/cli";
    let update = || -> Done { Ok(vec![entry.to_owned(), "update".to_owned()]) };
    let with = |source: Source, tool: Option<&str>| Found {
        tool: tool.map(PathBuf::from),
        ..found(entry, source)
    };
    let run =
        |words: &[&str]| -> Done { Ok(words.iter().map(|word| (*word).to_owned()).collect()) };
    let named = |command: &str| -> Done { Err(Some(command.to_owned())) };
    let npm = |package| Source::Npm { package };
    let pnpm = |package| Source::Pnpm {
        package,
        home: None,
    };
    let yarn = |package| Source::Yarn { package };
    let bun = |package| Source::Bun { package };
    let volta = |package| Source::Volta {
        package,
        home: "/home/fixture/.volta".into(),
    };
    const GROK: &str = "@xai-official/grok";
    let cases: Vec<(ClientId, Found, Done)> = vec![
        // npm: the CLI's own update, but Grok's, which may only print npm's.
        (Codex, with(npm(CODEX), None), update()),
        (Claude, with(npm(CLAUDE), None), update()),
        (Pi, with(npm(PI), None), update()),
        (
            Grok,
            with(npm(GROK), Some("/home/fixture/bin/npm")),
            run(&["/home/fixture/bin/npm", "install", "-g", "@xai-official/grok@latest"]),
        ),
        (
            Grok,
            with(npm(GROK), None),
            named("npm install -g @xai-official/grok@latest"),
        ),
        (
            Dsh,
            with(npm(DSH), None),
            named("npm install -g @deepseek-ai/dsh@latest"),
        ),
        // pnpm: Codex's and pi's own update know it; Claude's build is
        // allowed to run.
        (Codex, with(pnpm(CODEX), None), update()),
        (Pi, with(pnpm(PI), None), update()),
        (
            Claude,
            with(pnpm(CLAUDE), Some("/home/fixture/pnpm/pnpm")),
            run(&[
                "/home/fixture/pnpm/pnpm",
                "add",
                "-g",
                "@anthropic-ai/claude-code@latest",
                "--allow-build=@anthropic-ai/claude-code",
            ]),
        ),
        (
            Claude,
            with(pnpm(CLAUDE), None),
            named("pnpm add -g @anthropic-ai/claude-code@latest --allow-build=@anthropic-ai/claude-code"),
        ),
        (
            Grok,
            with(pnpm(GROK), Some("/home/fixture/pnpm/pnpm")),
            run(&["/home/fixture/pnpm/pnpm", "add", "-g", "@xai-official/grok@latest"]),
        ),
        (
            Dsh,
            with(pnpm(DSH), None),
            named("pnpm add -g @deepseek-ai/dsh@latest"),
        ),
        // Bun: likewise.
        (Codex, with(bun(CODEX), None), update()),
        (Pi, with(bun(PI), None), update()),
        (
            Claude,
            with(bun(CLAUDE), Some("/home/fixture/.bun/bin/bun")),
            run(&[
                "/home/fixture/.bun/bin/bun",
                "add",
                "-g",
                "@anthropic-ai/claude-code@latest",
            ]),
        ),
        (
            Grok,
            with(bun(GROK), None),
            named("bun add -g @xai-official/grok@latest"),
        ),
        (
            Dsh,
            with(bun(DSH), None),
            named("bun add -g @deepseek-ai/dsh@latest"),
        ),
        // Yarn: only pi's own update knows it.
        (Pi, with(yarn(PI), None), update()),
        (
            Codex,
            with(yarn(CODEX), Some("/home/fixture/bin/yarn")),
            named("yarn global add @openai/codex@latest"),
        ),
        (
            Dsh,
            with(yarn(DSH), None),
            named("yarn global add @deepseek-ai/dsh@latest"),
        ),
        // Volta: its own install, whatever the CLI's update would do.
        (
            Codex,
            with(volta(CODEX), Some("/home/fixture/.volta/bin/volta")),
            run(&["/home/fixture/.volta/bin/volta", "install", "@openai/codex@latest"]),
        ),
        (
            Claude,
            with(volta(CLAUDE), None),
            named("volta install @anthropic-ai/claude-code@latest"),
        ),
        (
            Dsh,
            with(volta(DSH), Some("/home/fixture/.volta/bin/volta")),
            named("volta install @deepseek-ai/dsh@latest"),
        ),
        // Only named: those of the system, of an administrator, or of a
        // manager's own settings.
        (
            Codex,
            with(
                Source::Scoop {
                    app: "codex".into(),
                },
                None,
            ),
            named("scoop update codex"),
        ),
        (
            Agy,
            with(
                Source::Chocolatey {
                    package: "antigravity-cli".into(),
                },
                None,
            ),
            named("choco upgrade antigravity-cli -y"),
        ),
        (
            Claude,
            with(
                Source::MacPorts {
                    port: "claude-code",
                },
                None,
            ),
            named("sudo port upgrade claude-code"),
        ),
        (Pi, with(Source::Nix, None), Err(None)),
        (
            Codex,
            with(
                Source::Snap {
                    name: "codex".into(),
                },
                None,
            ),
            named("sudo snap refresh codex"),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Apt,
                    package: Some("claude-code".into()),
                },
                None,
            ),
            named("sudo apt update && sudo apt install --only-upgrade claude-code"),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Dnf,
                    package: Some("claude-code".into()),
                },
                None,
            ),
            named("sudo dnf upgrade claude-code"),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Dnf,
                    package: None,
                },
                None,
            ),
            Err(None),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Rpm,
                    package: None,
                },
                None,
            ),
            Err(None),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Apk,
                    package: Some("claude-code".into()),
                },
                None,
            ),
            named("sudo apk upgrade claude-code"),
        ),
        (
            Codex,
            with(
                Source::System {
                    manager: Manager::Pacman,
                    package: Some("openai-codex".into()),
                },
                None,
            ),
            named("sudo pacman -Syu openai-codex"),
        ),
        (
            Claude,
            with(
                Source::System {
                    manager: Manager::Pacman,
                    package: Some("claude-code-bin".into()),
                },
                None,
            ),
            Err(None),
        ),
        (
            Claude,
            with(Source::Deno { package: CLAUDE }, None),
            named("deno install -g -f -A --allow-scripts=npm:@anthropic-ai/claude-code -n claude npm:@anthropic-ai/claude-code@latest"),
        ),
        (
            Codex,
            with(
                Source::Mise {
                    tool: Some("npm:@openai/codex".into()),
                },
                None,
            ),
            named("mise upgrade npm:@openai/codex"),
        ),
        (Codex, with(Source::Mise { tool: None }, None), Err(None)),
        (
            Dsh,
            with(
                Source::System {
                    manager: Manager::Apt,
                    package: Some("deepseek-harness".into()),
                },
                None,
            ),
            named("sudo apt update && sudo apt install --only-upgrade deepseek-harness"),
        ),
        // The platforms' own installers update themselves.
        (Agy, with(Source::Official, None), update()),
        (Codex, with(Source::Unknown, None), named("codex update")),
    ];
    for (client, found, expected) in cases {
        assert_eq!(
            act(client, &found),
            expected,
            "{client:?} {:?}",
            found.source
        );
    }
    // Why each is only named.
    let note = |client, source: Source| match locate::action(
        client,
        &found(entry, source),
        false,
        false,
        None,
    ) {
        Action::Manual { note, .. } => note.unwrap(),
        Action::Run(argv) => panic!("runs {argv:?}"),
    };
    assert_eq!(
        note(Pi, Source::Nix),
        "由 Nix 管理，请用你的 Nix 配置或 nix profile upgrade 更新"
    );
    assert_eq!(
        note(
            Claude,
            Source::System {
                manager: Manager::Pacman,
                package: Some("claude-code-bin".into())
            }
        ),
        "由 AUR 软件包 claude-code-bin 安装，请用你的 AUR 助手更新"
    );
    assert_eq!(
        note(
            Claude,
            Source::System {
                manager: Manager::Apt,
                package: Some("claude-code".into())
            }
        ),
        "由系统软件包 claude-code 安装，需要管理员权限，请用 APT 更新"
    );
    assert!(note(
        Agy,
        Source::Chocolatey {
            package: "antigravity-cli".into()
        }
    )
    .contains("管理员"));
    assert_eq!(note(Grok, npm(GROK)), "未找到安装它的 npm，请自行更新");
    assert_eq!(
        note(Dsh, pnpm(DSH)),
        "DSH 没有自身的更新命令，请用 pnpm 更新"
    );
    // As root, or where it cannot be written, its manager's command.
    let claude = with(pnpm(CLAUDE), Some("/home/fixture/pnpm/pnpm"));
    let (command, note) = manual(locate::action(Claude, &claude, true, false, None));
    assert_eq!(
        command.as_deref(),
        Some(
            "pnpm add -g @anthropic-ai/claude-code@latest --allow-build=@anthropic-ai/claude-code"
        )
    );
    assert!(note.unwrap().contains("root"));
    let (command, note) = manual(locate::action(
        Codex,
        &Found {
            writable: false,
            ..with(volta(CODEX), Some("/home/fixture/.volta/bin/volta"))
        },
        false,
        false,
        None,
    ));
    assert_eq!(
        command.as_deref(),
        Some("volta install @openai/codex@latest")
    );
    assert_eq!(note.as_deref(), Some("安装目录不可写，请自行更新"));
    // pi under its old name, from pnpm: installed again under its new one.
    let (command, _) = manual(locate::action(
        Pi,
        &with(pnpm("@mariozechner/pi-coding-agent"), None),
        false,
        false,
        Some(PI),
    ));
    assert_eq!(
        command.as_deref(),
        Some("pnpm add -g @earendil-works/pi-coding-agent@latest")
    );
    // DSH's app updates it.
    assert_eq!(
        dsh_action(&Source::App),
        Action::Manual {
            command: None,
            note: Some("随 DeepSeek Harness App 更新".into())
        }
    );
}

/// Folders as written, whatever the system's separator.
fn spelled(dirs: Vec<PathBuf>) -> Vec<String> {
    dirs.iter()
        .map(|dir| dir.display().to_string().replace('\\', "/"))
        .collect()
}

#[test]
fn off_the_path_the_folders_of_managers_and_installers_are_searched_in_order() {
    let unset = |_: &str| None;
    let linux = spelled(locate::unix_dirs(
        Some(Path::new("/home/fixture")),
        &unset,
        false,
    ));
    assert_eq!(
        linux,
        [
            "/home/fixture/.bun/bin",
            "/home/fixture/.local/share/pnpm/bin",
            "/home/fixture/.local/share/pnpm",
            "/home/fixture/.yarn/bin",
            "/home/fixture/.config/yarn/global/node_modules/.bin",
            "/home/fixture/.volta/bin",
            "/home/fixture/.local/share/mise/shims",
            "/home/fixture/.asdf/shims",
            "/home/fixture/.nodenv/shims",
            "/home/fixture/.local/share/fnm/aliases/default/bin",
            "/home/fixture/.fnm/aliases/default/bin",
            "/home/fixture/.deno/bin",
            "/home/fixture/.pi/agent/bin",
            "/home/fixture/.grok/bin",
            "/home/fixture/.nix-profile/bin",
            "/nix/var/nix/profiles/default/bin",
            "/run/current-system/sw/bin",
            "/home/linuxbrew/.linuxbrew/bin",
            "/home/fixture/.linuxbrew/bin",
            "/opt/local/bin",
            "/snap/bin",
            "/usr/bin",
            "/bin",
        ]
    );
    // The managers' own variables first; one set empty is not set.
    let env = |name: &str| {
        let value = match name {
            "BUN_INSTALL" => "/opt/fixture/bun",
            "PNPM_HOME" => "/opt/fixture/pnpm",
            "VOLTA_HOME" => "",
            "MISE_DATA_DIR" => "/opt/fixture/mise",
            "ASDF_DATA_DIR" => "/opt/fixture/asdf",
            "NODENV_ROOT" => "/opt/fixture/nodenv",
            "FNM_DIR" => "/opt/fixture/fnm",
            "PI_CODING_AGENT_DIR" => "/opt/fixture/pi",
            "GROK_HOME" => "/opt/fixture/grok",
            "USER" => "fixture",
            _ => return None,
        };
        Some(OsString::from(value))
    };
    let mac = spelled(locate::unix_dirs(
        Some(Path::new("/Users/fixture")),
        &env,
        true,
    ));
    assert_eq!(
        mac[..17],
        [
            "/opt/fixture/bun/bin",
            "/opt/fixture/pnpm/bin",
            "/opt/fixture/pnpm",
            "/Users/fixture/.yarn/bin",
            "/Users/fixture/.config/yarn/global/node_modules/.bin",
            "/Users/fixture/.volta/bin",
            "/opt/fixture/mise/shims",
            "/opt/fixture/asdf/shims",
            "/opt/fixture/nodenv/shims",
            "/opt/fixture/fnm/aliases/default/bin",
            "/Users/fixture/.deno/bin",
            "/opt/fixture/pi/bin",
            "/opt/fixture/grok/bin",
            "/Users/fixture/.nix-profile/bin",
            "/etc/profiles/per-user/fixture/bin",
            "/nix/var/nix/profiles/default/bin",
            "/run/current-system/sw/bin",
        ]
    );
    // macOS's own defaults for pnpm and the fnm of old.
    let mac = spelled(locate::unix_dirs(
        Some(Path::new("/Users/fixture")),
        &unset,
        true,
    ));
    assert_eq!(
        mac[1..3],
        [
            "/Users/fixture/Library/pnpm/bin",
            "/Users/fixture/Library/pnpm"
        ]
    );
    assert_eq!(
        mac[9..12],
        [
            "/Users/fixture/.local/share/fnm/aliases/default/bin",
            "/Users/fixture/Library/Application Support/fnm/aliases/default/bin",
            "/Users/fixture/.fnm/aliases/default/bin",
        ]
    );
    // The XDG data folder, where it is set, holds pnpm's, mise's and fnm's.
    let xdg = |name: &str| (name == "XDG_DATA_HOME").then(|| OsString::from("/opt/fixture/data"));
    let linux = spelled(locate::unix_dirs(
        Some(Path::new("/home/fixture")),
        &xdg,
        false,
    ));
    assert_eq!(
        [&linux[1], &linux[2], &linux[6], &linux[9]],
        [
            "/opt/fixture/data/pnpm/bin",
            "/opt/fixture/data/pnpm",
            "/opt/fixture/data/mise/shims",
            "/opt/fixture/data/fnm/aliases/default/bin",
        ]
    );
    // Without a home, only the folders of the system.
    assert_eq!(
        spelled(locate::unix_dirs(None, &unset, false))[..2],
        [
            "/nix/var/nix/profiles/default/bin",
            "/run/current-system/sw/bin"
        ]
    );
    let local = |name: &str| {
        (name == "LOCALAPPDATA").then(|| OsString::from("C:\\Users\\fixture\\AppData\\Local"))
    };
    let windows = spelled(locate::windows_dirs(
        Some(Path::new("C:\\Users\\fixture")),
        &local,
    ));
    assert_eq!(
        windows,
        [
            "C:/Users/fixture/.bun/bin",
            "C:/Users/fixture/AppData/Local/pnpm/bin",
            "C:/Users/fixture/AppData/Local/pnpm",
            "C:/Users/fixture/AppData/Local/Yarn/bin",
            "C:/Users/fixture/.yarn/bin",
            "C:/Users/fixture/AppData/Local/Volta/bin",
            "C:/Users/fixture/scoop/shims",
            "C:/ProgramData/chocolatey/bin",
            "C:/Users/fixture/AppData/Local/Microsoft/WinGet/Links",
            "C:/Users/fixture/AppData/Local/mise/shims",
            "C:/Users/fixture/.deno/bin",
            "C:/Users/fixture/.pi/agent/bin",
            "C:/Users/fixture/.local/bin",
            "C:/Users/fixture/AppData/Local/Programs/OpenAI/Codex/bin",
            "C:/Users/fixture/AppData/Local/agy/bin",
            "C:/Users/fixture/.grok/bin",
            "C:/Users/fixture/AppData/Local/Programs/DeepSeek Harness/resources/runtime/cli/bin",
        ]
    );
    // Scoop's and Chocolatey's own variables.
    let moved = |name: &str| match name {
        "SCOOP" => Some(OsString::from("D:\\scoop")),
        "ChocolateyInstall" => Some(OsString::from("D:\\chocolatey")),
        _ => None,
    };
    let windows = spelled(locate::windows_dirs(
        Some(Path::new("C:\\Users\\fixture")),
        &moved,
    ));
    assert_eq!(windows[6..8], ["D:/scoop/shims", "D:/chocolatey/bin"]);
    // Where `LOCALAPPDATA` is not told, it is the home's.
    assert_eq!(windows[1], "C:/Users/fixture/AppData/Local/pnpm/bin");
}

#[test]
fn a_cli_off_the_path_is_found_where_its_manager_put_it() {
    let (_dir, home) = folder();
    let names = spec(ClientId::Codex).names;
    let unset = |_: &str| None;
    let bun = home.join(".bun/bin").join(names[0]);
    // Volta keeps its programs in the local app data on Windows.
    let volta = if cfg!(windows) {
        home.join("AppData/Local/Volta/bin")
    } else {
        home.join(".volta/bin")
    }
    .join(names[0]);
    write(&volta, "fixture");
    write(&bun, "fixture");
    // Not on the path: Bun's folder, searched before Volta's.
    assert_eq!(
        locate::entry_from(names, || None, Some(&home), &unset),
        Some(bun.clone())
    );
    // On the path: that one, as the gateways' login finds it.
    let on_path = home.join("path").join(names[0]);
    assert_eq!(
        locate::entry_from(names, || Some(on_path.clone()), Some(&home), &unset),
        Some(on_path)
    );
    // Bun moved elsewhere: its folder in the home is not Bun's.
    let elsewhere =
        |name: &str| (name == "BUN_INSTALL").then(|| home.join("other").into_os_string());
    assert_eq!(
        locate::entry_from(names, || None, Some(&home), &elsewhere),
        Some(volta)
    );
    // A folder that is not there is passed over.
    assert_eq!(
        locate::entry_from(&["vela-fixture-cli"], || None, Some(&home), &unset),
        None
    );
}

#[test]
fn each_source_is_sent_under_the_name_the_window_knows() {
    use Origin::*;
    let sent = |origin: Origin| serde_json::to_value(origin).unwrap();
    let names = [
        (Npm, "npm"),
        (Pnpm, "pnpm"),
        (Yarn, "yarn"),
        (Bun, "bun"),
        (Volta, "volta"),
        (Mise, "mise"),
        (Homebrew, "homebrew"),
        (MacPorts, "macports"),
        (Scoop, "scoop"),
        (Chocolatey, "chocolatey"),
        (Winget, "winget"),
        (Apt, "apt"),
        (Dnf, "dnf"),
        (Apk, "apk"),
        (Pacman, "pacman"),
        (Rpm, "rpm"),
        (Snap, "snap"),
        (Nix, "nix"),
        (Deno, "deno"),
        (Official, "official"),
        (App, "app"),
        (Unknown, "unknown"),
    ];
    for (origin, name) in names {
        assert_eq!(sent(origin), name);
    }
    // A package of another program is not told as anything.
    let other = Source::Other {
        package: "dsh".into(),
        by: "系统软件包",
    };
    assert_eq!(other.origin(), Unknown);
    let system = |manager| Source::System {
        manager,
        package: None,
    };
    assert_eq!(system(Manager::Rpm).origin(), Rpm);
    assert_eq!(system(Manager::Dnf).origin(), Dnf);
}

#[test]
fn latest_versions_are_read_from_each_answer() {
    assert_eq!(
        npm(br#"{"latest":"0.177.4","alpha":"0.178.0-alpha.1"}"#),
        Some(v("0.177.4"))
    );
    assert_eq!(
        npm(br#"{"latest":"0.2.2-rc.5","next":"0.3.0-rc.1"}"#),
        Some(v("0.2.2-rc.5"))
    );
    assert_eq!(npm(br#"{"next":"1.0.0"}"#), None);
    assert_eq!(pointer(b"2.1.346\n"), Some(v("2.1.346")));
    assert_eq!(pointer(b"<html>moved</html>"), None);
    assert_eq!(
        pi(br#"{"ok":true,"version":"1.10.0","packageName":"@earendil-works/pi-coding-agent"}"#),
        Some(Latest {
            version: v("1.10.0"),
            package: Some("@earendil-works/pi-coding-agent".into())
        })
    );
    assert_eq!(
        pi(br#"{"ok":true,"version":"1.10.0","packageName":"rm -rf /"}"#),
        Some(Latest {
            version: v("1.10.0"),
            package: None
        })
    );
    assert_eq!(pi(br#"{"ok":false,"version":"1.10.0"}"#), None);
    assert_eq!(
        manifest(
            br#"{"version":"1.5.30","url":"https://storage.googleapis.com/fixture","sha512":"00"}"#
        ),
        Some(v("1.5.30"))
    );
    assert_eq!(manifest(b"not json"), None);
    assert_eq!(agy_platform("macos", "aarch64"), Some("darwin_arm64"));
    assert_eq!(agy_platform("linux", "x86_64"), Some("linux_amd64"));
    assert_eq!(agy_platform("windows", "aarch64"), Some("windows_arm64"));
    assert_eq!(agy_platform("freebsd", "x86_64"), None);
    // Each platform's address, and its channel's.
    assert_eq!(
        latest::addresses(ClientId::Claude, Channel::Stable).unwrap(),
        ["https://downloads.claude.ai/claude-code-releases/stable"]
    );
    assert_eq!(
        latest::addresses(ClientId::Grok, Channel::Alpha).unwrap(),
        ["https://x.ai/cli/alpha", "https://x.ai/cli/stable"]
    );
    assert_eq!(
        latest::addresses(ClientId::Dsh, Channel::Latest).unwrap(),
        ["https://registry.npmjs.org/-/package/@deepseek-ai/dsh/dist-tags"]
    );
}

#[test]
fn the_channel_is_the_one_the_platform_follows() {
    assert_eq!(claude_settings(None), Settings::default());
    assert_eq!(
        claude_settings(Some(r#"{"autoUpdatesChannel":"stable"}"#)).channel,
        Channel::Stable
    );
    assert!(claude_settings(Some(r#"{"env":{"DISABLE_UPDATES":"1"}}"#)).disabled);
    assert!(!claude_settings(Some(r#"{"env":{"DISABLE_UPDATES":"0"}}"#)).disabled);
    assert_eq!(
        grok_channel(Some("[cli]\nchannel = \"alpha\"\n")),
        Channel::Alpha
    );
    assert_eq!(
        grok_channel(Some("[cli]\ninstaller = \"internal\"\n")),
        Channel::Stable
    );
    assert_eq!(grok_channel(Some("not = [toml")), Channel::Stable);
    // A cask says which line it is, whatever the settings say.
    let places = places();
    let cask = |name: &str| Source::Brew {
        prefix: "/opt/homebrew".into(),
        cask: true,
        name: name.into(),
    };
    assert_eq!(
        settings(ClientId::Claude, &places, &cask("claude-code")).channel,
        Channel::Stable
    );
    assert_eq!(
        settings(ClientId::Claude, &places, &cask("claude-code@latest")).channel,
        Channel::Latest
    );
}

#[test]
fn versions_compare_with_their_prereleases() {
    let verdict_of =
        |installed: &str, latest: &str| verdict(Some(&v(installed)), Some(&v(latest)), true);
    assert_eq!(verdict_of("1.0.106", "1.0.112"), Status::Available);
    assert_eq!(verdict_of("2.1.346", "2.1.346"), Status::UpToDate);
    // DSH ahead of npm's `latest` tag has nothing newer.
    assert_eq!(verdict_of("0.3.0-rc.1", "0.2.2-rc.5"), Status::UpToDate);
    assert_eq!(verdict_of("0.3.0-rc.1", "0.3.0"), Status::Available);
    assert_eq!(verdict_of("0.3.0-rc.1", "0.3.0-rc.2"), Status::Available);
    assert_eq!(verdict(Some(&v("1.0.0")), None, false), Status::Unknown);
    assert_eq!(verdict(None, Some(&v("1.0.0")), true), Status::Unknown);
}

#[test]
fn a_latest_told_by_some_addresses_only_says_what_is_newer() {
    let latest = |version: &str| Latest {
        version: v(version),
        package: None,
    };
    // Grok's alpha line: alpha out of reach, stable at what is installed.
    let told = combined(vec![Err("获取最新版本超时"), Ok(latest("1.0.106"))]);
    assert_eq!(
        told,
        Told {
            latest: Some(latest("1.0.106")),
            error: Some("获取最新版本超时")
        }
    );
    assert_eq!(
        verdict(
            Some(&v("1.0.106")),
            told.latest.as_ref().map(|l| &l.version),
            told.error.is_none()
        ),
        Status::Unknown
    );
    // What is told to be higher is newer, whatever else was not told.
    assert_eq!(
        verdict(Some(&v("1.0.100")), Some(&v("1.0.106")), false),
        Status::Available
    );
    // Both told: the higher.
    assert_eq!(
        combined(vec![Ok(latest("1.1.0-alpha.2")), Ok(latest("1.0.106"))]),
        Told {
            latest: Some(latest("1.1.0-alpha.2")),
            error: None
        }
    );
    assert_eq!(
        combined(vec![
            Err("最新版本的发布地址返回错误"),
            Err("获取最新版本超时")
        ]),
        Told {
            latest: None,
            error: Some("最新版本的发布地址返回错误")
        }
    );
    assert_eq!(
        combined(vec![]),
        Told {
            latest: None,
            error: Some("无法获取最新版本")
        }
    );
}

fn ran(success: bool, timed_out: bool) -> std::io::Result<Ran> {
    Ok(Ran {
        code: Some(if success { 0 } else { 1 }),
        success,
        timed_out,
        out: Capture::default(),
        err: Capture::default(),
    })
}

#[test]
fn an_update_counts_only_where_both_versions_were_read_and_went_up() {
    let of =
        |before: Probed, after: Probed| outcome(ClientId::Grok, &before, &after, ran(true, false));
    assert_eq!(
        of(Ok(v("1.0.106")), Ok(v("1.0.112"))).status,
        UpdateStatus::Updated
    );
    assert_eq!(
        of(Ok(v("1.0.106")), Ok(v("1.0.106"))).status,
        UpdateStatus::Unchanged
    );
    let down = of(Ok(v("1.0.112")), Ok(v("1.0.106")));
    assert_eq!(down.status, UpdateStatus::Downgraded);
    assert_eq!(
        (down.before.as_deref(), down.after.as_deref()),
        (Some("1.0.112"), Some("1.0.106"))
    );
    // Unread before: what is read after proves nothing.
    let unread = of(Err("读取已装版本失败"), Ok(v("1.0.112")));
    assert_eq!(unread.status, UpdateStatus::Unverified);
    assert_eq!(unread.error.as_deref(), Some("更新前读取已装版本失败"));
    assert_eq!(unread.before, None);
    assert_eq!(unread.after.as_deref(), Some("1.0.112"));
    let unread = of(Ok(v("1.0.106")), Err("读取已装版本超时"));
    assert_eq!(unread.status, UpdateStatus::Unverified);
    assert_eq!(unread.error.as_deref(), Some("更新后读取已装版本超时"));
    // What the update itself said comes first.
    let failed = outcome(
        ClientId::Grok,
        &Ok(v("1.0.106")),
        &Ok(v("1.0.112")),
        ran(false, false),
    );
    assert_eq!(failed.status, UpdateStatus::Failed);
    assert_eq!(failed.error, None);
    let late = outcome(
        ClientId::Grok,
        &Err("读取已装版本失败"),
        &Ok(v("1.0.112")),
        ran(false, true),
    );
    assert_eq!(late.status, UpdateStatus::TimedOut);
}

#[test]
fn the_row_after_an_update_is_told_as_a_check_tells_it() {
    let grok = found("/Users/fixture/.local/bin/grok", Source::Official);
    let told = |version: &str| Told {
        latest: Some(Latest {
            version: v(version),
            package: None,
        }),
        error: None,
    };
    let row = described(
        ClientId::Grok,
        &grok,
        Settings::default(),
        Some(Ok(v("1.0.3"))),
        told("1.0.2"),
    );
    // Ahead of the latest is not behind it.
    assert_eq!(row.status, Status::UpToDate);
    assert_eq!(row.installed.as_deref(), Some("1.0.3"));
    assert_eq!(row.latest.as_deref(), Some("1.0.2"));
    assert!(row.updatable);
    let row = described(
        ClientId::Grok,
        &grok,
        Settings::default(),
        Some(Ok(v("1.0.3"))),
        told("1.0.4"),
    );
    assert_eq!(row.status, Status::Available);
    let row = described(
        ClientId::Grok,
        &grok,
        Settings::default(),
        Some(Err("读取已装版本失败")),
        told("1.0.4"),
    );
    assert_eq!(row.status, Status::Unknown);
    assert_eq!(row.installed, None);
    assert_eq!(row.error.as_deref(), Some("读取已装版本失败"));
}

fn found(entry: impl Into<PathBuf>, source: Source) -> Found {
    Found {
        entry: entry.into(),
        source,
        refused: None,
        writable: true,
        tool: None,
        path: Vec::new(),
        env: Vec::new(),
    }
}

fn manual(action: Action) -> (Option<String>, Option<String>) {
    match action {
        Action::Manual { command, note } => (command, note),
        Action::Run(argv) => panic!("runs {argv:?}"),
    }
}

#[test]
fn what_cannot_be_updated_here_is_only_named() {
    let npm_codex = found(
        "/opt/homebrew/bin/codex",
        Source::Npm {
            package: "@openai/codex",
        },
    );
    // The CLI's own update, through its entry.
    assert_eq!(
        locate::action(ClientId::Codex, &npm_codex, false, false, None),
        Action::Run(vec!["/opt/homebrew/bin/codex".into(), "update".into()])
    );
    // As root, nothing runs.
    let (command, note) = manual(locate::action(
        ClientId::Codex,
        &npm_codex,
        true,
        false,
        None,
    ));
    assert_eq!(command.as_deref(), Some("codex update"));
    assert!(note.unwrap().contains("root"));
    // Nor where its files cannot be written.
    let unwritable = Found {
        writable: false,
        ..found("/usr/bin/claude", Source::Official)
    };
    let (command, _) = manual(locate::action(
        ClientId::Claude,
        &unwritable,
        false,
        false,
        None,
    ));
    assert_eq!(command.as_deref(), Some("claude update"));
    // Nor where Claude Code refuses updates.
    let claude = found("/Users/fixture/.local/bin/claude", Source::Official);
    let (command, note) = manual(locate::action(ClientId::Claude, &claude, false, true, None));
    assert_eq!(command, None);
    assert!(note.unwrap().contains("DISABLE_UPDATES"));
    // DSH only ever says how.
    let dsh = found(
        "/opt/homebrew/bin/dsh",
        Source::Npm {
            package: "@deepseek-ai/dsh",
        },
    );
    let (command, _) = manual(locate::action(ClientId::Dsh, &dsh, false, false, None));
    assert_eq!(
        command.as_deref(),
        Some("npm install -g @deepseek-ai/dsh@latest")
    );
    let (command, note) = manual(locate::action(
        ClientId::Dsh,
        &found("/usr/local/bin/dsh", Source::App),
        false,
        false,
        None,
    ));
    assert_eq!(command, None);
    assert_eq!(note.as_deref(), Some("随 DeepSeek Harness App 更新"));
    // WinGet's are WinGet's to update.
    let (command, _) = manual(locate::action(
        ClientId::Grok,
        &found(
            "C:\\fixture\\grok.exe",
            Source::Winget {
                id: "xAI.GrokBuild".into(),
            },
        ),
        false,
        false,
        None,
    ));
    assert_eq!(
        command.as_deref(),
        Some("winget upgrade --id xAI.GrokBuild -e")
    );
    // Homebrew's, by that Homebrew, where it is there.
    let cask = Source::Brew {
        prefix: "/opt/homebrew".into(),
        cask: true,
        name: "antigravity-cli".into(),
    };
    let brewed = Found {
        tool: Some("/opt/homebrew/bin/brew".into()),
        ..found("/opt/homebrew/bin/agy", cask.clone())
    };
    assert_eq!(
        locate::action(ClientId::Agy, &brewed, false, false, None),
        Action::Run(vec![
            "/opt/homebrew/bin/brew".into(),
            "upgrade".into(),
            "--cask".into(),
            "antigravity-cli".into()
        ])
    );
    let (command, _) = manual(locate::action(
        ClientId::Agy,
        &found("/opt/homebrew/bin/agy", cask),
        false,
        false,
        None,
    ));
    assert_eq!(
        command.as_deref(),
        Some("brew upgrade --cask antigravity-cli")
    );
    // pi under its old name is installed again under its new one.
    let old = found(
        "/usr/local/bin/pi",
        Source::Npm {
            package: "@mariozechner/pi-coding-agent",
        },
    );
    let (command, note) = manual(locate::action(
        ClientId::Pi,
        &old,
        false,
        false,
        Some("@earendil-works/pi-coding-agent"),
    ));
    assert_eq!(
        command.as_deref(),
        Some("npm install -g @earendil-works/pi-coding-agent@latest")
    );
    assert!(note.unwrap().contains("改名"));
    // Where it came from is not known: only named.
    let (command, _) = manual(locate::action(
        ClientId::Grok,
        &found("/usr/bin/grok", Source::Unknown),
        false,
        false,
        None,
    ));
    assert_eq!(command.as_deref(), Some("grok update"));
}

#[test]
fn the_codex_cli_chosen_in_the_settings_is_the_one_checked() {
    // Root never reads the settings; an empty choice is no choice.
    assert_eq!(chosen(true, || unreachable!("read as root")), None);
    assert_eq!(chosen(false, String::new), None);
    assert_eq!(
        chosen(false, || "/opt/fixture/codex".into()),
        Some(PathBuf::from("/opt/fixture/codex"))
    );
    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join("codex");
    std::fs::write(&cli, "#!/bin/sh\n").unwrap();
    let with = |codex_cli: Option<PathBuf>| Places {
        codex_cli,
        ..places()
    };
    let found = locate::find(ClientId::Codex, &with(Some(cli.clone())), &nothing).unwrap();
    assert_eq!(found.entry, cli);
    // One chosen and gone is said to be, and no other stands in for it.
    for gone in [dir.path().join("gone"), PathBuf::from("codex")] {
        assert_eq!(
            locate::find(ClientId::Codex, &with(Some(gone)), &nothing).err(),
            Some(Absent::Chosen)
        );
    }
    let row = missing(ClientId::Codex, Absent::Chosen);
    assert_eq!(row.status, Status::Missing);
    assert_eq!(
        row.error.as_deref(),
        Some("设置中选择的 Codex CLI 不存在，请重新选择")
    );
    assert_eq!(missing(ClientId::Codex, Absent::Nowhere).error, None);
}

#[test]
fn a_directory_is_writable_only_where_a_file_could_be_made() {
    let dir = tempfile::tempdir().unwrap();
    assert!(written(dir.path()));
    // Nothing is left behind.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(!written(&dir.path().join("gone")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shut = dir.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
        if !locate::as_root() {
            assert!(!written(&shut));
        }
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_cmd_runs_only_as_a_node_package_manager_s_or_pi_s_own() {
    let cmd = Path::new("C:\\fixture\\npm\\codex.cmd");
    let refused = |client, source: Source| refusal(client, cmd, cmd, &source, 1000);
    for source in [
        Source::Unknown,
        Source::Scoop {
            app: "codex".into(),
        },
        Source::Deno { package: CODEX },
    ] {
        assert!(
            refused(ClientId::Codex, source.clone()).is_some(),
            "{source:?}"
        );
    }
    for source in [
        Source::Npm { package: CODEX },
        Source::Pnpm {
            package: CODEX,
            home: None,
        },
        Source::Yarn { package: CODEX },
        Source::Volta {
            package: CODEX,
            home: "C:\\fixture\\Volta".into(),
        },
    ] {
        assert_eq!(refused(ClientId::Codex, source.clone()), None, "{source:?}");
    }
    // Only pi's own installer writes a `.cmd` it starts itself from.
    assert_eq!(refused(ClientId::Pi, Source::Official), None);
    assert!(refused(ClientId::Grok, Source::Official).is_some());
}

#[cfg(unix)]
#[test]
fn as_root_only_what_root_alone_could_have_put_there_runs() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("codex");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = |entry: &Path, real: &Path, euid| {
        refusal(ClientId::Codex, entry, real, &Source::Unknown, euid)
    };
    // Anyone may write it: refused to root, run for anyone else.
    assert!(refused(&program, &program, 0).is_some());
    assert_eq!(refused(&program, &program, 1000), None);
    if std::fs::metadata(&program).unwrap().uid() != 0 {
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refused(&program, &program, 0).is_some());
    }
    // The system's own shell is root's alone.
    let shell = std::fs::canonicalize("/bin/sh").unwrap();
    if std::fs::metadata(&shell).unwrap().uid() == 0 {
        assert_eq!(refused(Path::new("/bin/sh"), &shell, 0), None);
    }
}

#[test]
fn only_the_listed_variables_reach_the_cli() {
    let vars = [
        ("HOME", "/Users/fixture"),
        ("PATH", "/usr/bin"),
        ("LANG", "zh_CN.UTF-8"),
        ("LC_ALL", "zh_CN.UTF-8"),
        ("https_proxy", "http://127.0.0.1:7890"),
        ("SystemRoot", "C:\\Windows"),
        ("CODEX_HOME", "/Users/fixture/.codex"),
        ("PI_CODING_AGENT_DIR", "/Users/fixture/.pi/agent"),
        ("OPENAI_API_KEY", "fixture-key"),
        ("ANTHROPIC_AUTH_TOKEN", "fixture-token"),
        ("GITHUB_TOKEN", "fixture-token"),
        ("npm_config__authToken", "fixture-token"),
        ("NODE_OPTIONS", "--require /tmp/fixture.js"),
        ("DISABLE_UPDATES", "1"),
        ("PI_OFFLINE", "1"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let names: Vec<_> = kept(vars)
        .into_iter()
        .map(|(name, _)| name.into_string().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "HOME",
            "LANG",
            "LC_ALL",
            "https_proxy",
            "SystemRoot",
            "CODEX_HOME",
            "PI_CODING_AGENT_DIR"
        ]
    );
}

#[test]
fn printed_output_is_cleaned_cut_and_masked() {
    // What a terminal would show: no colours, a progress bar's last state.
    assert_eq!(
        clean(
            b"\x1b[32mok\x1b[0m\r\nfetching 10%\rfetching 100%\n\x1b]0;title\x07done\n",
            false,
            &[]
        ),
        ["ok", "fetching 100%", "done"]
    );
    for (line, expected) in [
        (
            "GET https://user:pw@registry.example.invalid/pkg?token=abc#frag failed",
            "GET https://***@registry.example.invalid/pkg?***#*** failed",
        ),
        ("token=abc", "token=***"),
        ("password: hunter2", "password: ***"),
        (r#"{"apiKey": "sk-1"}"#, r#"{"apiKey": ***}"#),
        ("Authorization: Bearer abc.def", "Authorization: *** ***"),
        (
            "signed in as someone@example.invalid",
            "signed in as ***@***",
        ),
        (
            "session 0123456789abcdefABCDEF0123456789xyz ended",
            "session *** ended",
        ),
        // Paths, versions and names stay.
        (
            "installed @openai/codex@0.177.4 to /opt/homebrew/lib/node_modules",
            "installed @openai/codex@0.177.4 to /opt/homebrew/lib/node_modules",
        ),
    ] {
        assert_eq!(masked(line), expected, "{line}");
    }
    // A credential split across two reads is one when masked.
    let mut out = Capture::default();
    out.push(b"npm error tok");
    out.push(b"en=fixture-short\n");
    let shown_text = report(&out, &Capture::default(), &[]).unwrap();
    assert_eq!(shown_text, "npm error token=***");
    // Where the start was let go, its first line goes too: it may be the
    // end of a token cut in two.
    let mut long = Capture::default();
    long.push(b"secret=");
    long.push(&vec![b'x'; 70 * 1024]);
    long.push(b"\nlast line\n");
    let (_, dropped) = long.last();
    assert!(dropped);
    assert_eq!(
        report(&long, &Capture::default(), &[]).unwrap(),
        "last line"
    );
    // Twenty lines at most, and two kilobytes.
    let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
    let text = shown(lines).unwrap();
    assert_eq!(text.lines().count(), 20);
    assert!(text.starts_with("line 10"));
    let wide: Vec<String> = (0..20)
        .map(|n| format!("{n} {}", "宽".repeat(100)))
        .collect();
    let text = shown(wide).unwrap();
    assert!(text.len() <= 2048 + "…".len());
    assert!(text.starts_with('…'));
    assert_eq!(report(&Capture::default(), &Capture::default(), &[]), None);
}

#[test]
fn printed_output_shows_no_home_and_leaves_out_what_it_cannot_mask() {
    assert_eq!(
        homes_of([Some("/Users/fixture/".into()), None]),
        ["/Users/fixture"]
    );
    // A root is no one's home.
    assert!(homes_of([Some("/".into()), Some("C:\\".into())]).is_empty());
    assert_eq!(
        homes_of([Some("C:\\Users\\fixture".into())]),
        [
            "C:\\\\Users\\\\fixture",
            "C:\\Users\\fixture",
            "C:/Users/fixture"
        ]
    );
    let homes = homes_of([
        Some("/Users/fixture".into()),
        Some("C:\\Users\\fixture".into()),
    ]);
    for (line, expected) in [
        (
            "npm error A complete log of this run can be found in: /Users/fixture/.npm/_logs/debug-0.log",
            "npm error A complete log of this run can be found in: ~/.npm/_logs/debug-0.log",
        ),
        ("cd /Users/fixture && npm i", "cd ~ && npm i"),
        // Another user's home, beside this one's, stays.
        ("/Users/fixture2/.npm", "/Users/fixture2/.npm"),
        (
            "EPERM: operation not permitted, open 'c:\\users\\FIXTURE\\AppData\\Roaming\\npm'",
            "EPERM: operation not permitted, open '~\\AppData\\Roaming\\npm'",
        ),
        (
            r#"{"path":"C:\\Users\\fixture\\.grok"}"#,
            r#"{"path":"~\\.grok"}"#,
        ),
        // Masked as given: shown.
        ("npm error token=fixture-short", "npm error token=***"),
        ("Authorization: Bearer abc.def", "Authorization: *** ***"),
        // Named, and not given by `=` or `:`: left out.
        ("npm error --token fixture-short", LEFT_OUT),
        ("export GITHUB_TOKEN fixture-short", LEFT_OUT),
        ("your api key fixture-short was refused", LEFT_OUT),
        ("Set-Cookie session fixture-short", LEFT_OUT),
    ] {
        assert_eq!(fit(line, &homes), expected, "{line}");
    }
    // Lines left out one after another stand as one.
    assert_eq!(
        clean(
            b"step 1\n--password a\n--password b\nstep 2\n--token c\n",
            false,
            &homes
        ),
        ["step 1", LEFT_OUT, "step 2", LEFT_OUT]
    );
}

#[cfg(unix)]
mod fake {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A `grok` at `version` whose `update` does `update`.
    fn cli(dir: &Path, version: &str, update: &str) -> PathBuf {
        let program = dir.join("grok");
        std::fs::write(dir.join("state"), version).unwrap();
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nhere=\"$(dirname \"$0\")\"\ncase \"$1\" in\n  --version) echo \"grok $(cat \"$here/state\") (f5c6f2a85b5a)\";;\n  update) {update};;\n  *) exit 2;;\nesac\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    async fn update(program: &Path, limit: Duration) -> UpdateOutcome {
        let argv = [program.as_os_str().to_owned(), OsString::from("update")];
        let grok = found(program, Source::Official);
        perform(ClientId::Grok, &grok, &argv, limit).await.0
    }

    #[tokio::test]
    async fn a_version_manager_is_asked_with_its_settings_and_little_time() {
        let (_dir, root) = folder();
        let started = root.join("installs/codex.js");
        write(&started, "fixture");
        // It answers only with the folder it was told it keeps.
        let tool = root.join("mise");
        write(
            &tool,
            &format!(
                "#!/bin/sh\n[ \"$1 $2 $MISE_DATA_DIR\" = \"which codex {}\" ] || exit 1\necho\necho \"{}\"\n",
                root.display(),
                started.display()
            ),
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let slow = root.join("slow");
        write(&slow, "#!/bin/sh\nsleep 30\n");
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let handle = tokio::runtime::Handle::current();
        let ask = move |tool: PathBuf, name: &'static str, data: PathBuf, within: Duration| {
            let handle = handle.clone();
            tokio::task::spawn_blocking(move || {
                let env = [("MISE_DATA_DIR", data.into_os_string())];
                which(&handle, &tool, name, &env, Instant::now() + within)
            })
        };
        let asked = ask(tool.clone(), "codex", root.clone(), Duration::from_secs(30));
        let answer = asked.await.unwrap();
        if locate::as_root() {
            // Root's version manager would be the user's: never asked.
            assert_eq!(answer, None);
            return;
        }
        assert_eq!(answer, Some(started));
        // Another folder, another name, or none to show: no answer.
        let elsewhere = ask(
            tool.clone(),
            "codex",
            root.join("other"),
            Duration::from_secs(30),
        );
        assert_eq!(elsewhere.await.unwrap(), None);
        let other = ask(tool, "claude", root.clone(), Duration::from_secs(30));
        assert_eq!(other.await.unwrap(), None);
        // Out of time, it is ended and not waited for.
        let began = Instant::now();
        let late = ask(slow, "codex", root, Duration::from_millis(300));
        assert_eq!(late.await.unwrap(), None);
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn an_update_is_read_again_through_the_same_entry() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(
            dir.path(),
            "1.0.106",
            "echo \"downloading token=fixture-secret\"; echo 1.0.112 > \"$here/state\"",
        );
        let outcome = update(&program, Duration::from_secs(30)).await;
        assert_eq!(outcome.status, UpdateStatus::Updated);
        assert_eq!(outcome.before.as_deref(), Some("1.0.106"));
        assert_eq!(outcome.after.as_deref(), Some("1.0.112"));
        assert_eq!(outcome.code, Some(0));
        assert_eq!(outcome.output, None);
    }

    #[tokio::test]
    async fn an_update_that_leaves_the_version_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(dir.path(), "1.0.106", "echo \"already up to date\"");
        let outcome = update(&program, Duration::from_secs(30)).await;
        assert_eq!(outcome.status, UpdateStatus::Unchanged);
        assert_eq!(outcome.after.as_deref(), Some("1.0.106"));
        assert_eq!(outcome.output.as_deref(), Some("already up to date"));
    }

    #[tokio::test]
    async fn an_update_whose_version_cannot_be_read_after_is_not_counted() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(dir.path(), "1.0.106", "rm \"$here/state\"");
        let outcome = update(&program, Duration::from_secs(30)).await;
        assert_eq!(outcome.status, UpdateStatus::Unverified);
        assert_eq!(outcome.before.as_deref(), Some("1.0.106"));
        assert_eq!(outcome.after, None);
        assert_eq!(outcome.error.as_deref(), Some("更新后无法识别已装版本"));
    }

    #[tokio::test]
    async fn an_update_that_goes_back_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(dir.path(), "1.0.112", "echo 1.0.106 > \"$here/state\"");
        let outcome = update(&program, Duration::from_secs(30)).await;
        assert_eq!(outcome.status, UpdateStatus::Downgraded);
        assert_eq!(outcome.after.as_deref(), Some("1.0.106"));
    }

    #[test]
    fn a_dsh_off_the_path_is_told_from_its_package() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("lib/node_modules/@deepseek-ai/dsh");
        std::fs::create_dir_all(package.join("bin")).unwrap();
        std::fs::write(package.join("bin/dsh.js"), "#!/usr/bin/env node\n").unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh","version":"0.3.0-rc.1"}"#,
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        let entry = dir.path().join("bin/dsh");
        std::os::unix::fs::symlink("../lib/node_modules/@deepseek-ai/dsh/bin/dsh.js", &entry)
            .unwrap();
        let (version, file) = crate::gateway::dsh::official::installed_from(&entry).unwrap();
        assert_eq!(version, v("0.3.0-rc.1"));
        assert_eq!(
            dsh_source(&file),
            Source::Npm {
                package: "@deepseek-ai/dsh"
            }
        );
        assert_eq!(
            crate::gateway::dsh::official::installed_from(&dir.path().join("bin/gone")),
            None
        );
    }

    #[tokio::test]
    async fn a_failed_update_shows_the_end_of_its_output_masked() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(
            dir.path(),
            "1.0.106",
            "echo progress; echo \"fetch https://user:pw@example.invalid/x?sig=abc failed\" >&2; exit 3",
        );
        let outcome = update(&program, Duration::from_secs(30)).await;
        assert_eq!(outcome.status, UpdateStatus::Failed);
        assert_eq!(outcome.code, Some(3));
        assert_eq!(
            outcome.output.as_deref(),
            Some("progress\nfetch https://***@example.invalid/x?*** failed")
        );
    }

    #[tokio::test]
    async fn an_update_out_of_time_is_ended_with_all_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let program = cli(
            dir.path(),
            "1.0.106",
            "sleep 30 & echo $! > \"$here/child\"; echo waiting; sleep 30",
        );
        let started = std::time::Instant::now();
        let outcome = update(&program, Duration::from_secs(1)).await;
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(outcome.status, UpdateStatus::TimedOut);
        assert_eq!(outcome.output.as_deref(), Some("waiting"));
        let child: libc::pid_t = std::fs::read_to_string(dir.path().join("child"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let gone = std::time::Instant::now() + Duration::from_secs(5);
        // SAFETY: signal 0 only asks whether the process is there.
        while unsafe { libc::kill(child, 0) } == 0 {
            assert!(
                std::time::Instant::now() < gone,
                "the background sleep lives on"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn a_program_that_closes_its_outputs_and_stays_is_ended_at_its_deadline() {
        let argv = ["/bin/sh", "-c", "exec >&- 2>&-; sleep 30"].map(OsString::from);
        let command = process::command(&argv, &[], &[]);
        let started = std::time::Instant::now();
        let ran = process::run(command, Instant::now() + Duration::from_secs(1))
            .await
            .unwrap();
        assert!(ran.timed_out);
        assert!(!ran.success);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
