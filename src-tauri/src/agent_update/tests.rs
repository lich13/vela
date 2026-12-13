use super::*;
use latest::{agy_platform, combined, manifest, npm, pi, pointer, Latest, Told};
use locate::{by_path, by_script, classify, dsh_source, refusal, started, written, Absent, Found};
use output::{clean, fit, homes_of, masked, report, shown, LEFT_OUT};
use process::{kept, Capture, Ran};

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
    }
}

/// Where `real` came from, reached through `entry`, with nothing beside it.
fn source(client: ClientId, entry: &str, real: &str) -> Source {
    by_path(client, Path::new(entry), Path::new(real), &places(), |_| {
        false
    })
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
        started(ClientId::Claude, shared, Some(home)),
        vec![PathBuf::from("/home/fixture/.local/bin/claude")]
    );
    assert!(started(ClientId::Codex, shared, Some(home)).is_empty());
    // Under `$HOME`, with braces or without; comments are passed over.
    let homed =
        "#!/bin/sh\n# exec /opt/old/codex \"$@\"\nexec \"$HOME/.local/bin/codex\" \"$@\"\nexec ${HOME}/bin/codex\n";
    assert_eq!(
        started(ClientId::Codex, homed, Some(home)),
        vec![home.join(".local/bin/codex"), home.join("bin/codex")]
    );
    assert!(started(ClientId::Codex, homed, None).is_empty());
    // A relative path, or a file not named as the CLI, is no copy of it.
    assert!(started(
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
    let classified = |places: &Places| classify(ClientId::Codex, &wrapper, &wrapper, places, None);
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

fn found(entry: &str, source: Source) -> Found {
    Found {
        entry: entry.into(),
        source,
        refused: None,
        writable: true,
        brew: None,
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
        brew: Some("/opt/homebrew/bin/brew".into()),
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
        Some("npm install -g @earendil-works/pi-coding-agent")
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
    let found = locate::find(ClientId::Codex, &with(Some(cli.clone()))).unwrap();
    assert_eq!(found.entry, cli);
    // One chosen and gone is said to be, and no other stands in for it.
    for gone in [dir.path().join("gone"), PathBuf::from("codex")] {
        assert_eq!(
            locate::find(ClientId::Codex, &with(Some(gone))).err(),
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
fn a_cmd_runs_only_as_npm_s() {
    let cmd = Path::new("C:\\fixture\\npm\\codex.cmd");
    assert!(refusal(cmd, cmd, &Source::Unknown, 1000).is_some());
    assert_eq!(
        refusal(
            cmd,
            cmd,
            &Source::Npm {
                package: "@openai/codex"
            },
            1000
        ),
        None
    );
}

#[cfg(unix)]
#[test]
fn as_root_only_what_root_alone_could_have_put_there_runs() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("codex");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o777)).unwrap();
    // Anyone may write it: refused to root, run for anyone else.
    assert!(refusal(&program, &program, &Source::Unknown, 0).is_some());
    assert_eq!(refusal(&program, &program, &Source::Unknown, 1000), None);
    if std::fs::metadata(&program).unwrap().uid() != 0 {
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refusal(&program, &program, &Source::Unknown, 0).is_some());
    }
    // The system's own shell is root's alone.
    let shell = std::fs::canonicalize("/bin/sh").unwrap();
    if std::fs::metadata(&shell).unwrap().uid() == 0 {
        assert_eq!(
            refusal(Path::new("/bin/sh"), &shell, &Source::Unknown, 0),
            None
        );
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
        perform(ClientId::Grok, program, &argv, limit).await.0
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
