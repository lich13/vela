use super::*;
use std::{collections::HashSet, fs};

/// Waits only a moment for a lock someone else holds.
const QUICK: Terms = Terms {
    stale: Duration::from_secs(60),
    wait: Duration::from_millis(150),
};

/// A pi home and Vela's directory for pi, both under one temporary root.
fn places() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("agent");
    let data = root.path().join("vela").join("pi");
    fs::create_dir_all(&home).unwrap();
    (root, home, data)
}

/// A models.json as people write it: comments, trailing commas, custom
/// headers at each of the three places pi takes them, and the gateway's node.
const MODELS: &str = r#"{
  // the relay
  "providers": {
    "relay": {
      "baseUrl": "https://relay.example.invalid/v1", // where it is
      "api": "openai-completions",
      "apiKey": "fixture-relay-key",
      "headers": { "X-Fixture": "fixture-header-value" },
      "models": [
        { "id": "fixture-model", "headers": { "X-Model": "fixture-model-header" }, },
      ],
      "modelOverrides": {
        "fixture-base": { "headers": { "X-Override": "fixture-override-header" } },
      },
    },
    "vela": {
      "baseUrl": "http://127.0.0.1:43721/v1",
      "api": "openai-completions",
      "apiKey": "fixture-local-token",
      "models": [{ "id": "fixture-gateway-model" }]
    },
  },
}
"#;

#[test]
fn settings_and_models_read_as_they_are_and_auth_only_as_a_summary() {
    let (_root, home, data) = places();
    let settings = "{\n  \"defaultModel\": \"fixture-model\"\n}\n";
    fs::write(home.join("settings.json"), settings).unwrap();
    fs::write(home.join("models.json"), MODELS).unwrap();
    let auth = json!({
        "anthropic": {"type": "oauth", "access": "fixture-access-one", "refresh": "fixture-refresh-one", "expires": 1},
        "openai-codex": {"type": "oauth", "access": "fixture-access-two", "refresh": "fixture-refresh-two", "expires": 4_102_444_800_000u64, "accountId": "fixture-account"},
        "openrouter": {"type": "api_key", "key": "fixture-api-key"},
        "cloudflare": {"type": "api_key", "key": "!fixture-command", "env": {"ACCOUNT": "fixture-env"}},
        "fixture odd\nname": {"type": "api_key", "key": "fixture-odd-key"},
    })
    .to_string();
    fs::write(home.join("auth.json"), &auth).unwrap();

    let read = read_at(&home, &data, PiFileKey::Settings).unwrap();
    assert_eq!(read.text, settings);
    assert_eq!(read.revision, storage::revision(Some(settings.as_bytes())));
    assert!(!read.read_only && !read.can_restore && !read.managed_node);
    assert_eq!(read.warning, None);

    // models.json comes whole, keys and the headers of all three kinds with
    // it: the page masks them, and can show them.
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert_eq!(read.text, MODELS);
    assert!(read.managed_node && !read.read_only);
    assert_eq!(read.warning, None);

    let read = read_at(&home, &data, PiFileKey::Auth).unwrap();
    assert!(read.read_only && !read.can_restore && !read.managed_node);
    assert_eq!(read.revision, storage::revision(Some(auth.as_bytes())));
    assert_eq!(
        serde_json::from_str::<Value>(&read.text).unwrap(),
        json!({
            "anthropic": {"type": "oauth", "expired": true},
            "openai-codex": {"type": "oauth", "expired": false},
            "openrouter": {"type": "api_key"},
            "cloudflare": {"type": "api_key"},
        })
    );
    for secret in [
        "fixture-access",
        "fixture-refresh",
        "fixture-api-key",
        "fixture-account",
        "fixture-command",
        "fixture-env",
        "fixture-odd",
    ] {
        assert!(!read.text.contains(secret), "{secret}");
    }
    // Nothing of auth.json is written, kept or put back.
    for error in [
        save_at(&home, &data, PiFileKey::Auth, "{}", &read.revision).unwrap_err(),
        restore_at(&home, &data, PiFileKey::Auth, &read.revision).unwrap_err(),
        previous_at(&data, PiFileKey::Auth).unwrap_err(),
    ] {
        assert_eq!(error.code, code::CONFIG);
    }
    assert_eq!(fs::read_to_string(home.join("auth.json")).unwrap(), auth);
    assert!(!data.exists());

    // A half-written file says so, and still nothing of what it holds.
    fs::write(
        home.join("auth.json"),
        "{\"anthropic\": {\"access\": \"fixture-torn",
    )
    .unwrap();
    let read = read_at(&home, &data, PiFileKey::Auth).unwrap();
    assert!(!read.text.contains("fixture-torn"));
    assert!(read.text.contains("无法读取"));
}

#[test]
fn files_not_there_read_as_empty_ones() {
    let (_root, home, data) = places();
    let missing = home.join("absent");
    let read = read_at(&missing, &data, PiFileKey::Settings).unwrap();
    assert_eq!(
        (read.text.as_str(), read.revision.as_str()),
        ("{}\n", "missing")
    );
    let read = read_at(&missing, &data, PiFileKey::Models).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&read.text).unwrap(),
        json!({"providers": {}})
    );
    assert!(!read.managed_node);
    let read = read_at(&missing, &data, PiFileKey::Auth).unwrap();
    assert_eq!(
        (read.text.as_str(), read.revision.as_str()),
        ("{}\n", "missing")
    );
    // Saving makes the directory, as pi would.
    save_at(&missing, &data, PiFileKey::Settings, "{}\n", "missing").unwrap();
    assert_eq!(
        fs::read_to_string(missing.join("settings.json")).unwrap(),
        "{}\n"
    );
}

#[test]
fn settings_save_by_revision_keep_the_file_before_and_put_it_back() {
    let (_root, home, data) = places();
    let dark = "{\"theme\": \"dark\"}\n";
    let light = "{\"theme\": \"light\"}\n";
    let first = save_with(&home, &data, PiFileKey::Settings, dark, "missing", QUICK).unwrap();
    assert!(!first.can_restore);
    assert_eq!(first.revision, storage::revision(Some(dark.as_bytes())));

    let stale = save_with(&home, &data, PiFileKey::Settings, light, "missing", QUICK).unwrap_err();
    assert_eq!(stale.code, code::CONFLICT);
    assert_eq!(
        fs::read_to_string(home.join("settings.json")).unwrap(),
        dark
    );

    let second = save_with(
        &home,
        &data,
        PiFileKey::Settings,
        light,
        &first.revision,
        QUICK,
    )
    .unwrap();
    assert!(second.can_restore);
    assert_eq!(
        fs::read_to_string(data.join("previous-settings.json")).unwrap(),
        dark
    );
    assert_eq!(previous_at(&data, PiFileKey::Settings).unwrap().text, dark);
    assert!(
        read_at(&home, &data, PiFileKey::Settings)
            .unwrap()
            .can_restore
    );

    // Putting it back is a save like any other: by the revision on disk.
    let stale = restore_at(&home, &data, PiFileKey::Settings, &first.revision).unwrap_err();
    assert_eq!(stale.code, code::CONFLICT);
    let restored = restore_at(&home, &data, PiFileKey::Settings, &second.revision).unwrap();
    assert_eq!(restored.text, dark);
    assert_eq!(
        fs::read_to_string(home.join("settings.json")).unwrap(),
        dark
    );
    assert_eq!(previous_at(&data, PiFileKey::Settings).unwrap().text, light);

    // A draft pi would not read is refused, and says where, not what.
    for (text, expected) in [
        ("{\"enabledModels\": \"vela/*\"}", code::CONFIG_TYPE),
        (
            "{\"compaction\": {\"reserveTokens\": -1}}",
            code::CONFIG_TYPE,
        ),
        ("{\"httpIdleTimeoutMs\": \"never\"}", code::CONFIG_TYPE),
        ("{\"packages\": [{\"extensions\": []}]}", code::CONFIG_TYPE),
        ("{\"theme\": \"dark\",}", code::JSON),
        ("{\"theme\": fixture-secret}", code::JSON),
    ] {
        let error =
            save_at(&home, &data, PiFileKey::Settings, text, &restored.revision).unwrap_err();
        assert_eq!(error.code, expected, "{text}");
        assert!(!error.message.contains("fixture-secret"));
    }
    assert_eq!(
        fs::read_to_string(home.join("settings.json")).unwrap(),
        dark
    );
    // What pi itself writes is taken as it is.
    validate(
        PiFileKey::Settings,
        r#"{"httpIdleTimeoutMs": "disabled", "quietStartup": "header", "packages": ["npm:fixture", {"source": "git:fixture", "skills": []}], "compaction": {"modelOverrides": {"vela/fixture": {"reserveTokens": 400000}}}, "future": {"key": 1}}"#,
    )
    .unwrap();
    assert!(!home.join("settings.json.lock").exists());
}

#[test]
fn settings_wait_for_pis_lock_and_take_over_one_left_behind() {
    let (_root, home, data) = places();
    let lock = home.join("settings.json.lock");
    fs::create_dir(&lock).unwrap();
    let busy = save_with(&home, &data, PiFileKey::Settings, "{}\n", "missing", QUICK).unwrap_err();
    assert_eq!(busy.code, code::BUSY);
    assert!(!home.join("settings.json").exists());
    assert!(lock.is_dir());

    // A pi that stopped marking it long ago is gone.
    crate::locks::touch(&lock, SystemTime::now() - Duration::from_secs(120)).unwrap();
    save_with(&home, &data, PiFileKey::Settings, "{}\n", "missing", QUICK).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("settings.json")).unwrap(),
        "{}\n"
    );
    assert!(!lock.exists());

    // pi takes no lock around models.json.
    fs::create_dir(&lock).unwrap();
    save_with(
        &home,
        &data,
        PiFileKey::Models,
        "{\"providers\": {}}",
        "missing",
        QUICK,
    )
    .unwrap();
}

#[test]
fn models_are_saved_with_their_comments_and_trailing_commas() {
    let (_root, home, data) = places();
    fs::write(home.join("models.json"), MODELS).unwrap();
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    let named = MODELS.replace(
        "\"api\": \"openai-completions\",\n      \"apiKey\": \"fixture-relay-key\",",
        "\"api\": \"openai-completions\",\n      \"name\": \"Relay\", // shown in /model\n      \"apiKey\": \"fixture-relay-key\",",
    );
    assert_ne!(named, MODELS);
    let saved = save_at(&home, &data, PiFileKey::Models, &named, &read.revision).unwrap();
    assert_eq!(fs::read_to_string(home.join("models.json")).unwrap(), named);
    assert_eq!(
        fs::read_to_string(data.join("previous-models.json")).unwrap(),
        MODELS
    );
    assert!(saved.managed_node && saved.can_restore);
    assert_eq!(saved.warning, None);

    // A block comment is kept too, with what it means for pi.
    let blocked = named.replacen("// the relay", "/* the relay */", 1);
    let saved = save_at(&home, &data, PiFileKey::Models, &blocked, &saved.revision).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        blocked
    );
    assert_eq!(saved.warning.as_deref(), Some(BLOCK_COMMENT));
    assert_eq!(
        read_at(&home, &data, PiFileKey::Models)
            .unwrap()
            .warning
            .as_deref(),
        Some(BLOCK_COMMENT)
    );

    let restored = restore_at(&home, &data, PiFileKey::Models, &saved.revision).unwrap();
    assert_eq!(restored.text, named);
    assert_eq!(restored.warning, None);
}

#[test]
fn models_pi_would_drop_whole_are_refused() {
    for text in [
        "{}",
        "{\"providers\": []}",
        "{\"providers\": {\"x\": []}}",
        "{\"providers\": {\"x\": {\"baseUrl\": \"\"}}}",
        "{\"providers\": {\"x\": {\"api\": 1}}}",
        "{\"providers\": {\"x\": {\"oauth\": \"other\"}}}",
        "{\"providers\": {\"x\": {\"authHeader\": \"yes\"}}}",
        "{\"providers\": {\"x\": {\"headers\": {\"X-Fixture\": 1}}}}",
        "{\"providers\": {\"x\": {\"models\": {}}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"name\": \"m\"}]}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"id\": \"\"}]}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"id\": \"m\", \"cost\": {\"input\": 1}}]}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"id\": \"m\", \"input\": [\"audio\"]}]}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"id\": \"m\", \"contextWindow\": 0}]}}}",
        "{\"providers\": {\"x\": {\"models\": [{\"id\": \"m\", \"headers\": {\"X\": true}}]}}}",
        "{\"providers\": {\"x\": {\"modelOverrides\": {\"m\": {\"headers\": []}}}}}",
    ] {
        assert_eq!(
            validate(PiFileKey::Models, text).unwrap_err().code,
            code::CONFIG_TYPE,
            "{text}"
        );
    }
    for text in [
        "{\"providers\": {\"x\": {}, \"x\": {}}}",
        "{\"providers\": {\"x\": {\"apiKey\": fixture-secret}}}",
        // pi takes out one trailing comma, not two.
        "{\"providers\": {\"x\": {},, }}",
    ] {
        let error = validate(PiFileKey::Models, text).unwrap_err();
        assert_eq!(error.code, code::JSON, "{text}");
        assert!(!error.message.contains("fixture-secret"));
    }
    // A line number counts the comments taken out.
    let error = validate(
        PiFileKey::Models,
        "{\n  // note\n  \"providers\": {\n    \"x\": oops\n  }\n}",
    )
    .unwrap_err();
    assert_eq!(error.line, Some(4));
    // An override names only what it changes.
    validate(
        PiFileKey::Models,
        "{\"providers\": {\"x\": {\"modelOverrides\": {\"m\": {\"cost\": {\"input\": 1}}}}}}",
    )
    .unwrap();
    validate(PiFileKey::Models, MODELS).unwrap();
}

#[test]
fn the_vela_node_is_changed_on_the_gateway_page_only() {
    let (_root, home, data) = places();
    fs::write(home.join("models.json"), MODELS).unwrap();
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    let refused = |text: &str| {
        let error = save_at(&home, &data, PiFileKey::Models, text, &read.revision).unwrap_err();
        assert_eq!(error.code, code::MANAGED);
        assert_eq!(error.message, MANAGED);
        assert_eq!(
            fs::read_to_string(home.join("models.json")).unwrap(),
            MODELS
        );
    };
    refused(&MODELS.replace("fixture-local-token", "fixture-other-token"));
    refused(&MODELS.replace("fixture-gateway-model", "fixture-other-model"));
    let start = MODELS.find("    \"vela\"").unwrap();
    let end = MODELS.find("    },\n  },\n}").unwrap() + "    },\n".len();
    refused(&format!("{}{}", &MODELS[..start], &MODELS[end..]));
    assert!(!data.join("previous-models.json").exists());

    // The same node laid out anew is the same node; other providers are free.
    let relaid = MODELS
        .replace(
            "[{ \"id\": \"fixture-gateway-model\" }]",
            "[\n        { \"id\": \"fixture-gateway-model\" }\n      ]",
        )
        .replace("fixture-relay-key", "fixture-new-key");
    let saved = save_at(&home, &data, PiFileKey::Models, &relaid, &read.revision).unwrap();
    assert!(saved.managed_node);

    // Nor is one added by hand, to a file or as a new file.
    let (_root, home, data) = places();
    let own = "{\"providers\": {\"relay\": {\"baseUrl\": \"https://relay.example.invalid\"}}}";
    let with_node = "{\"providers\": {\"vela\": {\"baseUrl\": \"http://127.0.0.1:43721/v1\"}}}";
    let error = save_at(&home, &data, PiFileKey::Models, with_node, "missing").unwrap_err();
    assert_eq!(error.code, code::MANAGED);
    let saved = save_at(&home, &data, PiFileKey::Models, own, "missing").unwrap();
    assert!(!saved.managed_node);
    let error = save_at(&home, &data, PiFileKey::Models, with_node, &saved.revision).unwrap_err();
    assert_eq!(error.code, code::MANAGED);
    // A file on disk pi could not read either has no node to keep.
    fs::write(home.join("models.json"), "{\"providers\": {\"vela\": ").unwrap();
    let broken = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert!(!broken.managed_node);
    save_at(&home, &data, PiFileKey::Models, own, &broken.revision).unwrap();
}

#[test]
fn the_nodes_of_pi_s_links_are_the_gateway_s_too() {
    let (_root, home, data) = places();
    let linked =
        "{\"providers\": {\"vela-codex\": {\"apiKey\": \"fixture-link-key\"}, \"own\": {}}}";
    fs::write(home.join("models.json"), linked).unwrap();
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert!(read.managed_node);
    for text in [
        linked.replace("fixture-link-key", "fixture-other-key"),
        linked.replace("\"vela-codex\": {\"apiKey\": \"fixture-link-key\"}, ", ""),
        linked.replace("\"own\": {}", "\"own\": {}, \"vela-claude\": {}"),
    ] {
        let error = save_at(&home, &data, PiFileKey::Models, &text, &read.revision).unwrap_err();
        assert_eq!(error.code, code::MANAGED, "{text}");
        assert_eq!(error.message, MANAGED);
    }
    // A provider that only looks like one is the user's.
    let own = linked.replace("\"own\": {}", "\"vela-own\": {}");
    let saved = save_at(&home, &data, PiFileKey::Models, &own, &read.revision).unwrap();
    assert!(saved.managed_node);
}

#[test]
fn comments_and_trailing_commas_blank_out_where_they_are() {
    let text = "\u{feff}{\n  \"a\": \"// not a comment, /* nor this */\", // note\n  \"b\": [1, 2,], /* 中文 */\n  \"c\": \"\\\"}\",\n  \"d\": {\"e\": 1, // last\n  },\n}\r\n";
    let (blank, block) = blank_jsonc(text);
    assert!(block);
    assert_eq!(blank.len(), text.len());
    assert_eq!(blank.lines().count(), text.lines().count());
    assert_eq!(
        serde_json::from_str::<Value>(&blank).unwrap(),
        json!({"a": "// not a comment, /* nor this */", "b": [1, 2], "c": "\"}", "d": {"e": 1}})
    );
    let (blank, block) = blank_jsonc("{\"a\": [1, /* open");
    assert!(block);
    assert_eq!(blank, format!("{{\"a\": [1,{}", " ".repeat(8)));
    assert!(!blank_jsonc("{\"a\": 1, // x\n}").1);
    // A comma that is not the last stays.
    assert_eq!(
        blank_jsonc("[1, // x\n 2]").0,
        format!("[1,{}\n 2]", " ".repeat(5))
    );
}

#[test]
fn the_poll_sees_each_of_pis_files_change() {
    let (_root, home, _data) = places();
    let stamp = || config_stamp(&home).unwrap();
    let first = stamp();
    assert_eq!(first, stamp());
    assert!(!first.2);
    let mut seen = HashSet::from([first.1]);
    for file in ["settings.json", "models.json", "auth.json"] {
        fs::write(home.join(file), "{}").unwrap();
        assert!(seen.insert(stamp().1), "{file}");
    }
}

#[tokio::test]
async fn the_runtime_reads_and_saves_pis_files_in_its_home_and_polls_them() {
    /// Keeps the configuration notices it is told.
    #[derive(Default)]
    struct Notices(parking_lot::Mutex<Vec<Value>>);
    impl crate::runtime::Sink for Notices {
        fn emit(&self, event: crate::runtime::Event<'_>) {
            if let crate::runtime::Event::Config(state) = event {
                assert_eq!(event.name(), "config-state");
                self.0.lock().push(state.clone());
            }
        }
        fn attentive(&self) -> bool {
            false
        }
    }
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let at = |name: &str| root.join(name).to_string_lossy().into_owned();
    fs::create_dir_all(root.join(".vela")).unwrap();
    fs::write(
        root.join(".vela/accounts.json"),
        json!({
            "schema": 1,
            "profiles": [],
            "preferences": {
                "codexHome": at(".codex"),
                "claudeHome": at(".claude"),
                "grokHome": at(".grok"),
                "dshHome": at(".dsh"),
                "piHome": at(".pi/agent"),
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    let notices = Arc::new(Notices::default());
    let rt = Runtime::at(notices.clone(), root.to_path_buf(), root.join(".codex")).unwrap();
    let mut cache = Default::default();
    let before = rt.editor_config_stamp(ClientId::Pi, &mut cache).unwrap();
    let saved = save_pi_file(
        &rt,
        PiFileKey::Models,
        "{\"providers\": {}}\n".into(),
        "missing".into(),
    )
    .await
    .unwrap();
    let home = root.join(".pi/agent");
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        "{\"providers\": {}}\n"
    );
    let after = rt.editor_config_stamp(ClientId::Pi, &mut cache).unwrap();
    assert_ne!(before.1, after.1);
    // What the poll tells of a change it saw.
    rt.publish_config(ClientId::Pi, &after.1, after.2);
    assert_eq!(
        *notices.0.lock(),
        [json!({"clientId": "pi", "revision": after.1, "guarded": false})]
    );
    assert_eq!(read_pi_file(&rt, PiFileKey::Models).unwrap(), saved);

    let saved = save_pi_file(
        &rt,
        PiFileKey::Models,
        "{\"providers\": {\"x\": {}}}\n".into(),
        saved.revision,
    )
    .await
    .unwrap();
    assert_eq!(
        read_previous_pi_file(&rt, PiFileKey::Models).unwrap().text,
        "{\"providers\": {}}\n"
    );
    assert!(root.join(".vela/pi/previous-models.json").is_file());
    restore_pi_file(&rt, PiFileKey::Models, saved.revision)
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        "{\"providers\": {}}\n"
    );
}
