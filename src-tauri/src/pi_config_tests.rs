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

/// Puts back the file kept from before the last save as the page does: it is
/// read into the draft, and the draft saved by the revision on disk.
fn put_back(home: &Path, data: &Path, key: PiFileKey, expected: &str) -> Result<PiFileView> {
    let previous = previous_at(data, key)?;
    save_at(home, data, key, &previous.text, expected)
}
/// The same by the two commands the page calls, for `models.json`.
async fn put_back_by_command(rt: &Arc<Runtime>, expected: String) -> PiFileView {
    let previous = read_previous_pi_file(rt, PiFileKey::Models).unwrap();
    save_pi_file(rt, PiFileKey::Models, previous.text, expected)
        .await
        .unwrap()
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

    // models.json comes whole, the user's keys and the headers of all three
    // kinds with it: the page masks them, and can show them. The key of the
    // gateway's node stays here.
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert_eq!(
        read.text,
        MODELS.replace("\"fixture-local-token\"", &hidden())
    );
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
        put_back(&home, &data, PiFileKey::Auth, &read.revision).unwrap_err(),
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
    let stale = put_back(&home, &data, PiFileKey::Settings, &first.revision).unwrap_err();
    assert_eq!(stale.code, code::CONFLICT);
    let restored = put_back(&home, &data, PiFileKey::Settings, &second.revision).unwrap();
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
    let named = |text: &str| {
        text.replace(
            "\"api\": \"openai-completions\",\n      \"apiKey\": \"fixture-relay-key\",",
            "\"api\": \"openai-completions\",\n      \"name\": \"Relay\", // shown in /model\n      \"apiKey\": \"fixture-relay-key\",",
        )
    };
    assert_ne!(named(MODELS), MODELS);
    let saved = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &named(&read.text),
        &read.revision,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        named(MODELS)
    );
    assert_eq!(saved.text, named(&read.text));
    assert_eq!(
        fs::read_to_string(data.join("previous-models.json")).unwrap(),
        MODELS
    );
    assert!(saved.managed_node && saved.can_restore);
    assert_eq!(saved.warning, None);

    // A block comment is kept too, with what it means for pi.
    let blocked = |text: &str| named(text).replacen("// the relay", "/* the relay */", 1);
    let saved = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &blocked(&read.text),
        &saved.revision,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        blocked(MODELS)
    );
    assert_eq!(saved.warning.as_deref(), Some(BLOCK_COMMENT));
    assert_eq!(
        read_at(&home, &data, PiFileKey::Models)
            .unwrap()
            .warning
            .as_deref(),
        Some(BLOCK_COMMENT)
    );

    let restored = put_back(&home, &data, PiFileKey::Models, &saved.revision).unwrap();
    assert_eq!(restored.text, named(&read.text));
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        named(MODELS)
    );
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
    let shown = read.text.clone();
    refused(&shown.replace(&hidden(), "\"fixture-other-token\""));
    refused(&shown.replace("fixture-gateway-model", "fixture-other-model"));
    let start = shown.find("    \"vela\"").unwrap();
    let end = shown.find("    },\n  },\n}").unwrap() + "    },\n".len();
    refused(&format!("{}{}", &shown[..start], &shown[end..]));
    // The page never has the key: one sent in its place is not the node.
    refused(MODELS);
    assert!(!data.join("previous-models.json").exists());

    // The same node laid out anew is the same node; other providers are free.
    let relaid = |text: &str| {
        text.replace(
            "[{ \"id\": \"fixture-gateway-model\" }]",
            "[\n        { \"id\": \"fixture-gateway-model\" }\n      ]",
        )
        .replace("fixture-relay-key", "fixture-new-key")
    };
    let saved = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &relaid(&shown),
        &read.revision,
    )
    .unwrap();
    assert!(saved.managed_node);
    assert_eq!(saved.text, relaid(&shown));
    // The node keeps its key.
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        relaid(MODELS)
    );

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
    let shown = read.text.clone();
    assert_eq!(shown, linked.replace("\"fixture-link-key\"", &hidden()));
    for text in [
        shown.replace(&hidden(), "\"fixture-other-key\""),
        linked.into(),
        shown.replace(
            &format!("\"vela-codex\": {{\"apiKey\": {}}}, ", hidden()),
            "",
        ),
        shown.replace("\"own\": {}", "\"own\": {}, \"vela-claude\": {}"),
        // A placeholder where the file has no key is no key either.
        shown.replace(
            "\"own\": {}",
            &format!(
                "\"own\": {{}}, \"vela-claude\": {{\"apiKey\": {}}}",
                hidden()
            ),
        ),
    ] {
        let error = save_at(&home, &data, PiFileKey::Models, &text, &read.revision).unwrap_err();
        assert_eq!(error.code, code::MANAGED, "{text}");
        assert_eq!(error.message, MANAGED);
    }
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        linked
    );
    // A provider that only looks like one is the user's.
    let own = |text: &str| text.replace("\"own\": {}", "\"vela-own\": {}");
    let saved = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &own(&shown),
        &read.revision,
    )
    .unwrap();
    assert!(saved.managed_node);
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        own(linked)
    );
}

/// pi's own node and two links', as the gateway escapes their keys, among
/// comments, trailing commas and a provider of the user's, in CRLF.
const LINKED: &str = "{\r\n  // the gateway's\r\n  \"providers\": {\r\n    \"vela\": {\"apiKey\": \"fixture-local-$$token\", \"models\": [{\"id\": \"m\"}]},\r\n    \"vela-codex\": {\r\n      \"name\": \"apiKey\",\r\n      \"apiKey\": \"$!fixture-link-codex\", // the link's key\r\n      \"models\": [{\"id\": \"c\"},],\r\n    },\r\n    \"own\": {\"apiKey\": \"fixture-own-key\", \"headers\": {\"apiKey\": \"fixture-own-header\"}},\r\n    \"vela-claude\": {\"apiKey\": \"fixture-link-\\\"claude\\\"\"},\r\n  },\r\n}\r\n";
const LINKED_KEYS: [&str; 3] = [
    "\"fixture-local-$$token\"",
    "\"$!fixture-link-codex\"",
    "\"fixture-link-\\\"claude\\\"\"",
];
/// `text` with the keys of `LINKED`'s nodes as the page is given them.
fn shown(text: &str) -> String {
    LINKED_KEYS
        .iter()
        .fold(text.to_owned(), |text, key| text.replace(key, &hidden()))
}

#[test]
fn the_keys_of_the_gateway_s_nodes_reach_the_page_by_no_way() {
    let (_root, home, data) = places();
    fs::write(home.join("models.json"), LINKED).unwrap();
    let secret = |view: &PiFileView| {
        ["fixture-local", "fixture-link"]
            .iter()
            .any(|key| view.text.contains(key))
    };
    // Read: every other byte as it is, the user's own keys for the page to mask.
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert_eq!(read.text, shown(LINKED));
    assert!(!secret(&read));
    assert!(read.text.contains("fixture-own-key") && read.text.contains("fixture-own-header"));
    assert!(read.managed_node);

    // Saved: what the page changed is written, the nodes' keys as they were.
    let edited = |text: &str| text.replace("fixture-own-key", "fixture-own-new");
    let saved = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &edited(&read.text),
        &read.revision,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        edited(LINKED)
    );
    assert_eq!(saved.text, edited(&read.text));
    assert!(!secret(&saved));

    // The file before, kept to be put back, comes as the file does, and is
    // put back through the draft, as the page does.
    let previous = previous_at(&data, PiFileKey::Models).unwrap();
    assert_eq!(previous.text, read.text);
    let back = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &previous.text,
        &saved.revision,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        LINKED
    );
    assert_eq!(back.text, read.text);
    let again = put_back(&home, &data, PiFileKey::Models, &back.revision).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        edited(LINKED)
    );
    for view in [&previous, &back, &again] {
        assert!(!secret(view));
    }
}

#[test]
fn putting_an_earlier_file_back_keeps_the_keys_the_nodes_have_now() {
    let (_root, home, data) = places();
    let first = "{\"providers\": {\"vela-codex\": {\"apiKey\": \"fixture-old-key\", \"models\": [{\"id\": \"c\"}]}, \"own\": {\"name\": \"Old\"}}}";
    fs::write(home.join("models.json"), first).unwrap();
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    save_at(
        &home,
        &data,
        PiFileKey::Models,
        &read.text.replace("Old", "New"),
        &read.revision,
    )
    .unwrap();
    // Linked again since, with a key of its own.
    let relinked = |text: &str| text.replace("fixture-old-key", "fixture-new-key");
    fs::write(
        home.join("models.json"),
        relinked(&first.replace("Old", "New")),
    )
    .unwrap();
    let current = read_at(&home, &data, PiFileKey::Models).unwrap();
    let previous = previous_at(&data, PiFileKey::Models).unwrap();
    assert!(!previous.text.contains("fixture-old-key"));
    let restored = put_back(&home, &data, PiFileKey::Models, &current.revision).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        relinked(first)
    );
    assert!(!restored.text.contains("fixture-new-key"));

    // A node otherwise not as it is now is not put back.
    fs::write(
        home.join("models.json"),
        relinked(first).replace("\"c\"", "\"d\""),
    )
    .unwrap();
    let current = read_at(&home, &data, PiFileKey::Models).unwrap();
    let error = put_back(&home, &data, PiFileKey::Models, &current.revision).unwrap_err();
    assert_eq!(error.code, code::MANAGED);
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        relinked(first).replace("\"c\"", "\"d\"")
    );
}

#[test]
fn a_file_pi_cannot_read_keeps_the_keys_of_the_gateway_s_nodes_too() {
    let (_root, home, data) = places();
    let broken = "{\"providers\": {\"vela\": {\"apiKey\": \"fixture-local-token\", \"models\": [}, \"own\": {\"apiKey\": \"fixture-own-key\"}}}\n";
    fs::write(home.join("models.json"), broken).unwrap();
    let read = read_at(&home, &data, PiFileKey::Models).unwrap();
    assert_eq!(
        read.text,
        broken.replace("\"fixture-local-token\"", &hidden())
    );
    assert!(!read.managed_node);
    // Mended on the page, it is saved with the key in its place.
    let mended = |text: &str| text.replace("[}", "[]}");
    save_at(
        &home,
        &data,
        PiFileKey::Models,
        &mended(&read.text),
        &read.revision,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        mended(broken)
    );
    // A placeholder where it has no key to put back is refused.
    fs::write(home.join("models.json"), broken).unwrap();
    let error = save_at(
        &home,
        &data,
        PiFileKey::Models,
        &mended(&read.text).replace(
            "\"own\"",
            &format!("\"vela-codex\": {{\"apiKey\": {}}}, \"own\"", hidden()),
        ),
        &read.revision,
    )
    .unwrap_err();
    assert_eq!(error.code, code::MANAGED);
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        broken
    );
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
    put_back_by_command(&rt, saved.revision).await;
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        "{\"providers\": {}}\n"
    );

    // What the commands answer, here and to another instance's page, holds
    // none of the gateway's keys.
    fs::write(home.join("models.json"), LINKED).unwrap();
    let read = read_pi_file(&rt, PiFileKey::Models).unwrap();
    assert_eq!(read.text, shown(LINKED));
    let saved = save_pi_file(
        &rt,
        PiFileKey::Models,
        read.text.replace("fixture-own-key", "fixture-own-new"),
        read.revision,
    )
    .await
    .unwrap();
    assert_eq!(
        saved.text,
        shown(LINKED).replace("fixture-own-key", "fixture-own-new")
    );
    assert_eq!(
        read_previous_pi_file(&rt, PiFileKey::Models).unwrap().text,
        shown(LINKED)
    );
    let restored = put_back_by_command(&rt, saved.revision).await;
    assert_eq!(restored.text, shown(LINKED));
    assert_eq!(
        fs::read_to_string(home.join("models.json")).unwrap(),
        LINKED
    );
}
