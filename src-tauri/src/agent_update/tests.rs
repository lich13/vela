use super::*;
use latest::{agy_platform, manifest, npm, pi, pointer, Latest};
use locate::{by_path, by_script, dsh_source, refusal, Found};
use output::{clean, masked, report, shown};
use process::{kept, Capture};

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
    let verdict_of = |installed: &str, latest: &str| verdict(Some(&v(installed)), Some(&v(latest)));
    assert_eq!(verdict_of("1.0.106", "1.0.112"), Status::Available);
    assert_eq!(verdict_of("2.1.346", "2.1.346"), Status::UpToDate);
    // DSH ahead of npm's `latest` tag has nothing newer.
    assert_eq!(verdict_of("0.3.0-rc.1", "0.2.2-rc.5"), Status::UpToDate);
    assert_eq!(verdict_of("0.3.0-rc.1", "0.3.0"), Status::Available);
    assert_eq!(verdict_of("0.3.0-rc.1", "0.3.0-rc.2"), Status::Available);
    assert_eq!(verdict(Some(&v("1.0.0")), None), Status::Unknown);
    assert_eq!(verdict(None, Some(&v("1.0.0"))), Status::Unknown);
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
            false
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
    let shown_text = report(&out, &Capture::default()).unwrap();
    assert_eq!(shown_text, "npm error token=***");
    // Where the start was let go, its first line goes too: it may be the
    // end of a token cut in two.
    let mut long = Capture::default();
    long.push(b"secret=");
    long.push(&vec![b'x'; 70 * 1024]);
    long.push(b"\nlast line\n");
    let (_, dropped) = long.last();
    assert!(dropped);
    assert_eq!(report(&long, &Capture::default()).unwrap(), "last line");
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
    assert_eq!(report(&Capture::default(), &Capture::default()), None);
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
        perform(ClientId::Grok, program, &argv, limit).await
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
