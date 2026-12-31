use super::*;
use serde_json::json;

/// A server over a home directory of its own, listening on a socket in it.
struct Fixture {
    server: Arc<Server>,
    socket: PathBuf,
    _home: tempfile::TempDir,
}

/// A home directory whose clients are all under it.
fn home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    std::fs::write(
        root.join(".vela/accounts.json"),
        json!({
            "schema": 1,
            "profiles": [],
            "preferences": {
                "codexHome": client(".codex"),
                "claudeHome": client(".claude"),
                "grokHome": client(".grok"),
                "dshHome": client(".dsh"),
                "piHome": client(".pi"),
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    home
}

/// Every directory the services look into is under the temporary home, and
/// nothing runs in the background: `start` is never called.
async fn fixture() -> Fixture {
    let home = home();
    let root = home.path();
    let hub = Arc::new(Hub::default());
    let runtime = Runtime::at(hub.clone(), root.to_path_buf(), root.join(".codex")).unwrap();
    let server = Arc::new(Server { runtime, hub });
    let socket = root.join("rpc.sock");
    let listener = bind(&socket).unwrap();
    let accepting = server.clone();
    tokio::spawn(async move {
        accepting
            .accept(listener, std::future::pending::<()>())
            .await
    });
    Fixture {
        server,
        socket,
        _home: home,
    }
}

struct Client(UnixStream);
impl Client {
    async fn connect(fixture: &Fixture) -> Self {
        Self::at(&fixture.socket).await
    }
    async fn at(socket: &Path) -> Self {
        Self(UnixStream::connect(socket).await.unwrap())
    }
    /// Sends what a window asked for.
    async fn ask(&mut self, id: u64, command: &str, args: Value) {
        self.send(id, command, args, false).await;
    }
    async fn send(&mut self, id: u64, command: &str, args: Value, internal: bool) {
        let request = Request {
            id,
            command: command.into(),
            args,
            internal,
        };
        wire::write(&mut self.0, &request).await.unwrap();
    }
    /// The next message, or `None` once the server has closed the connection.
    async fn next(&mut self) -> Option<Reply> {
        tokio::time::timeout(Duration::from_secs(20), wire::read(&mut self.0))
            .await
            .expect("the server says something in time")
            .unwrap_or(None)
    }
    /// The next answer and the names of the events that came before it.
    async fn answer(&mut self) -> (u64, std::result::Result<Value, AppError>, Vec<String>) {
        let mut events = Vec::new();
        loop {
            match self.next().await.expect("the connection stays open") {
                Reply::Event { event, .. } => events.push(event),
                Reply::Answer { id, result, error } => {
                    let outcome = error.map_or(Ok(result.unwrap_or(Value::Null)), Err);
                    return (id, outcome, events);
                }
            }
        }
    }
    async fn call(&mut self, command: &str, args: Value) -> std::result::Result<Value, AppError> {
        self.ask(9, command, args).await;
        self.answer().await.1
    }
    /// A call of another Vela's own Rust.
    async fn own(&mut self, command: &str, args: Value) -> std::result::Result<Value, AppError> {
        self.send(9, command, args, true).await;
        self.answer().await.1
    }
    async fn shake_hands(&mut self) -> Capabilities {
        let result = self.call(wire::CAPABILITIES, Value::Null).await.unwrap();
        serde_json::from_value(result).unwrap()
    }
}

#[tokio::test]
async fn the_handshake_names_the_protocol_the_version_and_every_command() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let capabilities = client.shake_hands().await;
    assert_eq!(capabilities.protocol, wire::PROTOCOL);
    assert_eq!(capabilities.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(capabilities.commands, rpc::names());
    assert!(fixture.server.hub.attentive());
    drop(client);
    for _ in 0..200 {
        if !fixture.server.hub.attentive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("a closed connection still counts as someone watching");
}

#[tokio::test]
async fn a_handshake_sends_the_polling_on_its_round() {
    let fixture = fixture().await;
    let wake = &fixture.server.runtime.poll_wake;
    let mut client = Client::connect(&fixture).await;
    // A connection that has not shaken hands is nobody yet.
    let frozen = client.call("get_gateway_freeze", json!({})).await;
    assert!(frozen.is_ok(), "{frozen:?}");
    assert!(!fixture.server.hub.attentive());
    let woken = tokio::time::timeout(Duration::ZERO, wake.notified()).await;
    assert!(woken.is_err(), "the polling was woken for nobody");

    client.shake_hands().await;
    tokio::time::timeout(Duration::from_secs(20), wake.notified())
        .await
        .expect("the polling is woken for whoever shook hands");
    // Once for a connection, however often it asks.
    client.shake_hands().await;
    let again = tokio::time::timeout(Duration::ZERO, wake.notified()).await;
    assert!(
        again.is_err(),
        "the polling was woken twice for one connection"
    );
}

#[tokio::test]
async fn a_change_is_answered_and_told_to_every_connection_that_shook_hands() {
    let fixture = fixture().await;
    let mut writer = Client::connect(&fixture).await;
    let mut watcher = Client::connect(&fixture).await;
    let mut stranger = Client::connect(&fixture).await;
    writer.shake_hands().await;
    watcher.shake_hands().await;
    // A connection is known to the server once it has been answered.
    let frozen = stranger.call("get_gateway_freeze", json!({})).await;
    assert!(frozen.is_ok(), "{frozen:?}");

    let gateway = writer
        .call("get_gateway", json!({"clientId": "claude"}))
        .await
        .unwrap();
    assert_eq!(gateway["running"], false, "{gateway}");

    writer
        .ask(
            2,
            "set_quota_refresh",
            json!({"seconds": 120, "expectedSeconds": 60}),
        )
        .await;
    // The event and the answer come in either order.
    let (mut answered, mut told) = (false, false);
    while !(answered && told) {
        match writer.next().await.unwrap() {
            Reply::Answer { id, result, error } => {
                assert!(error.is_none(), "{error:?}");
                assert_eq!(id, 2);
                assert_eq!(result.unwrap()["preferences"]["quotaRefreshSeconds"], 120);
                answered = true;
            }
            Reply::Event { event, payload } => {
                assert_eq!(event, "switch-state");
                assert_eq!(payload["preferences"]["quotaRefreshSeconds"], 120);
                told = true;
            }
        }
    }
    let Some(Reply::Event { event, payload }) = watcher.next().await else {
        panic!("the other connection is told too");
    };
    assert_eq!(event, "switch-state");
    assert_eq!(payload["preferences"]["quotaRefreshSeconds"], 120);
    assert_eq!(
        fixture
            .server
            .runtime
            .state()
            .unwrap()
            .preferences
            .quota_refresh_seconds,
        120
    );

    // One that never shook hands was told nothing: its next message is the
    // answer to its handshake.
    stranger.ask(3, wire::CAPABILITIES, Value::Null).await;
    assert!(matches!(
        stranger.next().await,
        Some(Reply::Answer { id: 3, .. })
    ));
}

#[tokio::test]
async fn an_unknown_command_and_the_agy_gateway_are_unsupported() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    for (command, args) in [
        ("no_such_command", json!({})),
        (
            "start_gateway",
            json!({"clientId": "agy", "expectedRevision": ""}),
        ),
        ("stop_gateway", json!({"clientId": "agy"})),
        (
            "set_pi_link",
            json!({"clientId": "agy", "enabled": true, "expectedRevision": ""}),
        ),
        (
            "set_gateway_pi_only",
            json!({"clientId": "agy", "enabled": true, "expectedRevision": ""}),
        ),
    ] {
        let error = client.call(command, args).await.unwrap_err();
        assert_eq!(error.code, code::UNSUPPORTED, "{command}");
    }
    // The rest of what concerns `agy` is answered as for any client.
    let gateway = client.call("get_gateway", json!({"clientId": "agy"})).await;
    assert!(gateway.is_ok(), "{gateway:?}");
    let missing = client.call("get_gateway", json!({})).await.unwrap_err();
    assert_eq!(missing.message, "缺少参数 clientId");
}

#[tokio::test]
async fn a_provider_is_handed_over_whole_and_taken_in_as_a_copy() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let gateway = client
        .call("get_gateway", json!({"clientId": "claude"}))
        .await
        .unwrap();
    let saved = client
        .call(
            "update_gateway",
            json!({
                "clientId": "claude",
                "expectedRevision": gateway["revision"],
                "edit": {
                    "op": "saveProvider",
                    "name": "Fixture",
                    "baseUrl": "https://provider.example.invalid",
                    "token": "fixture-token",
                },
            }),
        )
        .await
        .unwrap();
    let id = saved["providers"][0]["id"].clone();
    assert!(!saved.to_string().contains("fixture-token"));

    let named = json!({"clientId": "claude", "providerId": id});
    // A request that does not say it is internal is a window's, whoever sent
    // it: the tokens stay where they are.
    let refused = client.call("export_provider_copy", named.clone()).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    assert!(!refused.message.contains("fixture-token"));
    let copy = client.own("export_provider_copy", named).await.unwrap();
    assert_eq!(copy["provider"]["token"], "fixture-token");
    let handed = json!({"clientId": "claude", "copy": copy});
    let refused = client.call("import_provider_copy", handed.clone()).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    let gateway = client
        .call("get_gateway", json!({"clientId": "claude"}))
        .await
        .unwrap();
    assert_eq!(gateway["providers"].as_array().unwrap().len(), 1);
    let taken = client.own("import_provider_copy", handed).await;
    assert_eq!(taken.unwrap(), Value::Null);
    let gateway = client
        .call("get_gateway", json!({"clientId": "claude"}))
        .await
        .unwrap();
    let names: Vec<_> = gateway["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Fixture", "Fixture"]);
    assert_ne!(gateway["providers"][1]["id"], id);

    let missing = json!({"clientId": "claude", "providerId": "missing"});
    let error = client.own("export_provider_copy", missing).await;
    assert_eq!(error.unwrap_err().code, code::PROVIDER);
}

#[tokio::test]
async fn a_key_is_handed_out_by_name_and_read_only_by_a_request_that_says_it_is_internal() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let gateway = client
        .call("get_gateway", json!({"clientId": "claude"}))
        .await
        .unwrap();
    assert_eq!(gateway["entryKeys"], json!([]));
    let edit = |revision: &Value, edit: Value| {
        json!({
            "clientId": "claude",
            "expectedRevision": revision,
            "edit": edit,
        })
    };
    let handed = json!({"op": "saveEntryKey", "name": "fixture-partner"});
    let saved = client
        .call("update_gateway", edit(&gateway["revision"], handed))
        .await
        .unwrap();
    // A window is told the id and the name of a key and nothing else of it.
    let id = saved["entryKeys"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        saved["entryKeys"],
        json!([{"id": id, "name": "fixture-partner"}])
    );

    let named = json!({"clientId": "claude", "keyId": id});
    let refused = client.call("export_gateway_key", named.clone()).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    let key = client.own("export_gateway_key", named.clone()).await;
    let key = key.unwrap().as_str().unwrap().to_owned();
    assert!(key.starts_with("gs_") && key.len() == 67, "{}", key.len());
    assert!(!saved.to_string().contains(&key));
    // It is a key of the client that handed it out and of no other.
    let other = json!({"clientId": "codex", "keyId": id});
    let error = client.own("export_gateway_key", other).await;
    assert_eq!(error.unwrap_err().code, code::MISSING);

    // Whoever read the gateway before the key was there has to read it again.
    let renaming = json!({"op": "saveEntryKey", "id": id, "name": "fixture-renamed"});
    let stale = client
        .call(
            "update_gateway",
            edit(&gateway["revision"], renaming.clone()),
        )
        .await;
    assert_eq!(stale.unwrap_err().code, code::CONFLICT);
    // A new name leaves the key what it was, and taken back it is not read.
    let renamed = client
        .call("update_gateway", edit(&saved["revision"], renaming))
        .await
        .unwrap();
    assert_eq!(
        renamed["entryKeys"],
        json!([{"id": id, "name": "fixture-renamed"}])
    );
    let again = client.own("export_gateway_key", named.clone()).await;
    assert_eq!(again.unwrap(), json!(key));
    let taking = json!({"op": "deleteEntryKey", "id": id});
    let taken = client
        .call("update_gateway", edit(&renamed["revision"], taking))
        .await
        .unwrap();
    assert_eq!(taken["entryKeys"], json!([]));
    let error = client.own("export_gateway_key", named).await;
    assert_eq!(error.unwrap_err().code, code::MISSING);
}

/// A ChatGPT login as Codex keeps it: unsigned tokens of a made-up account.
fn login() -> Value {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let token = |claims: Value| {
        let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
        format!("e30.{claims}.fixture-signature")
    };
    let auth = "https://api.openai.com/auth";
    let account =
        json!({"chatgpt_account_id": "fixture-workspace", "chatgpt_user_id": "fixture-user"});
    json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "id_token": token(json!({"sub": "fixture-subject", "email": "fixture@example.invalid", auth: account})),
            "access_token": token(json!({"sub": "fixture-subject", "exp": 1_900_000_000, auth: account})),
            "refresh_token": "fixture-refresh-token",
            "account_id": "fixture-workspace",
        },
    })
}

#[tokio::test]
async fn account_documents_cross_only_in_requests_that_say_they_are_internal() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let secret = "fixture-refresh-token";

    // The documents of an import come in from another Vela's Rust. A window
    // gets the list of them and commits it, and sees no login either time.
    let read = json!({"documents": [login()]});
    let refused = client.call("preview_account_documents", read.clone()).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    let preview = client.own("preview_account_documents", read).await.unwrap();
    assert_eq!(preview["rows"][0]["error"], Value::Null, "{preview}");
    assert!(!preview.to_string().contains(secret));
    let chosen = json!({
        "token": preview["token"],
        "selected": [{"id": 0, "update": false}],
        "expectedRevision": preview["revision"],
    });
    let state = client.call("commit_account_import", chosen).await.unwrap();
    let ids = json!([state["accounts"][0]["id"]]);
    assert!(!state.to_string().contains(secret));

    // The documents of an export go out to nothing else. An app from before
    // these commands sends their names as a window's request: it is refused.
    let listed = client.call("preview_account_export", json!({})).await;
    let listed = listed.unwrap();
    assert_eq!(listed["rows"][0]["error"], Value::Null, "{listed}");
    assert!(!listed.to_string().contains(secret));
    let revision = &listed["revision"];
    let export = |format: &str| json!({"ids": ids, "expectedRevision": revision, "format": format});
    let refused = client
        .call("export_account_documents", export("cliproxyapi"))
        .await
        .unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    assert!(!refused.message.contains(secret));
    let files = client
        .own("export_account_documents", export("cliproxyapi"))
        .await
        .unwrap();
    assert_eq!(files[0]["refresh_token"], secret);

    // Sub2API needs a template first, taken out of a document as well.
    let named = json!({"ids": ids});
    let ready = client.call("account_template_ready", named.clone()).await;
    assert_eq!(ready.unwrap(), false);
    let template = json!({"document": {
        "accounts": [{"name": "Fixture", "platform": "openai", "type": "oauth", "credentials": {}}],
    }});
    let refused = client
        .call("prepare_account_template_document", template.clone())
        .await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    let prepared = client
        .own("prepare_account_template_document", template)
        .await
        .unwrap();
    assert_eq!(prepared["ready"], true);
    let ready = client.call("account_template_ready", named).await;
    assert_eq!(ready.unwrap(), true);
    let file = client
        .own("export_account_documents", export("sub2api"))
        .await
        .unwrap();
    assert_eq!(
        file[0]["accounts"][0]["credentials"]["refresh_token"],
        secret
    );
}

#[tokio::test]
async fn antigravity_account_documents_cross_only_in_requests_that_say_they_are_internal() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let secret = "fixture-antigravity-token";
    let login = json!({"email": "fixture@example.invalid", "access_token": secret});
    let exported = json!({
        "schema": "vela-antigravity-accounts",
        "version": 1,
        "accounts": [{"name": "Fixture", "payload": login.to_string()}],
    });

    // The document of an import comes in from another Vela's Rust. Its
    // answer, and what every connection is told, lists the account without
    // its login.
    let empty = client.call("get_antigravity_auth_state", json!({})).await;
    let read = json!({"document": exported, "expectedRevision": empty.unwrap()["revision"]});
    let name = "import_antigravity_account_document";
    let refused = client.call(name, read.clone()).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    client.shake_hands().await;
    client.send(2, name, read, true).await;
    // The event and the answer come in either order.
    let (mut imported, mut told) = (None, None);
    while imported.is_none() || told.is_none() {
        match client.next().await.unwrap() {
            Reply::Answer { result, error, .. } => {
                assert!(error.is_none(), "{error:?}");
                imported = result;
            }
            Reply::Event { event, payload } => {
                assert_eq!(event, "antigravity-auth-state");
                told = Some(payload);
            }
        }
    }
    let (imported, told) = (imported.unwrap(), told.unwrap());
    assert_eq!(imported["added"], 1, "{imported}");
    assert_eq!(imported["state"], told);
    assert_eq!(told["accounts"][0]["email"], "fixture@example.invalid");
    assert!(!imported.to_string().contains(secret));

    // The document of an export goes out to nothing else.
    let named = json!({"ids": [told["accounts"][0]["id"]], "expectedRevision": told["revision"]});
    let name = "export_antigravity_account_document";
    let refused = client.call(name, named.clone()).await.unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    assert!(!refused.message.contains(secret));
    assert_eq!(client.own(name, named).await.unwrap(), exported);
}

#[tokio::test]
async fn claude_account_documents_cross_only_in_requests_that_say_they_are_internal() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let secret = "fixture-claude-token";
    let login = json!({"claudeAiOauth": {
        "accessToken": secret,
        "refreshToken": "fixture-claude-refresh",
        "expiresAt": 1_900_000_000_000_i64,
        "accountUuid": "fixture-account",
        "organizationUuid": "fixture-org",
    }});
    let profile = json!({
        "accountUuid": "fixture-account",
        "organizationUuid": "fixture-org",
        "emailAddress": "fixture@example.invalid",
    });
    let exported = json!({
        "schema": "vela-claude-accounts",
        "version": 1,
        "accounts": [{"name": "Fixture", "payload": login.to_string(), "profile": profile}],
    });

    // The document of an import comes in from another Vela's Rust. Its
    // answer, and what every connection is told, lists the account without
    // its login, its identifiers or its whole address.
    let empty = client.call("get_claude_auth_state", json!({})).await;
    let read = json!({"document": exported, "expectedRevision": empty.unwrap()["revision"]});
    let name = "import_claude_account_document";
    let refused = client.call(name, read.clone()).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    client.shake_hands().await;
    client.send(2, name, read, true).await;
    // The event and the answer come in either order.
    let (mut imported, mut told) = (None, None);
    while imported.is_none() || told.is_none() {
        match client.next().await.unwrap() {
            Reply::Answer { result, error, .. } => {
                assert!(error.is_none(), "{error:?}");
                imported = result;
            }
            Reply::Event { event, payload } => {
                assert_eq!(event, "claude-auth-state");
                told = Some(payload);
            }
        }
    }
    let (imported, told) = (imported.unwrap(), told.unwrap());
    assert_eq!(imported["added"], 1, "{imported}");
    assert_eq!(imported["state"], told);
    assert_eq!(told["accounts"][0]["name"], "Fixture");
    assert_eq!(told["accounts"][0]["email"], "fixture@example.invalid");
    // Taking an account in signs nobody in.
    assert_eq!(told["accounts"][0]["current"], false);
    assert_eq!(told["loginPresent"], false);
    let answered = imported.to_string();
    for kept_back in [
        secret,
        "fixture-claude-refresh",
        "fixture-account",
        "fixture-org",
    ] {
        assert!(!answered.contains(kept_back), "{kept_back}");
    }

    // The document of an export goes out to nothing else.
    let named = json!({"ids": [told["accounts"][0]["id"]], "expectedRevision": told["revision"]});
    let name = "export_claude_account_document";
    let refused = client.call(name, named.clone()).await.unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    assert!(!refused.message.contains(secret));
    assert_eq!(client.own(name, named).await.unwrap(), exported);
}

#[tokio::test]
async fn what_no_window_may_ask_is_answered_only_to_a_request_that_says_it_is_internal() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    // Listed like every other command, so the app knows the server has them.
    let listed = client.shake_hands().await.commands;
    for name in rpc::names() {
        if !rpc::internal(name) {
            continue;
        }
        assert!(listed.iter().any(|known| known == name), "{name}");
        // Refused before its arguments are looked at.
        let refused = client.call(name, json!({})).await.unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            (code::UNSUPPORTED, "此实例不支持该操作"),
            "{name}"
        );
        // Said to be internal, it gets as far as its arguments.
        let answered = client.own(name, json!({"unknown": true})).await;
        assert_ne!(
            answered.err().map(|error| error.code),
            Some(code::UNSUPPORTED.to_string()),
            "{name}"
        );
    }
    // The word opens nothing else: any other command is answered either way.
    let frozen = client.own("get_gateway_freeze", json!({})).await;
    assert!(frozen.is_ok(), "{frozen:?}");
    let unknown = client.own("no_such_command", json!({})).await;
    assert_eq!(unknown.unwrap_err().code, code::UNSUPPORTED);
}

#[tokio::test]
async fn a_connection_for_notices_is_told_nothing_else_and_is_nobody_watching() {
    use crate::{
        gateway::ClientId,
        notice::{Missed, Notice, Reason, Sent, Since, State},
    };
    let fixture = fixture().await;
    let runtime = &fixture.server.runtime;
    let notices = runtime.diagnostics.notices();
    let stand = |stands| notices.stand(ClientId::Codex, None, Reason::ConfigTaken, stands);
    stand(true);

    // No window may ask for them, and the handshake does not name it.
    let mut window = Client::connect(&fixture).await;
    let refused = window.call(wire::WATCH_NOTICES, json!({})).await;
    assert_eq!(refused.unwrap_err().code, code::UNSUPPORTED);
    let listed = window.shake_hands().await.commands;
    assert!(!listed.iter().any(|name| name == wire::WATCH_NOTICES));
    drop(window);
    for _ in 0..200 {
        if !fixture.server.hub.attentive() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let watch = async |client: &mut Client, since: &Since| -> Missed {
        let since = serde_json::to_value(since).unwrap();
        let answer = client.own(wire::WATCH_NOTICES, since).await.unwrap();
        serde_json::from_value(answer).unwrap()
    };
    let mut quiet = Client::connect(&fixture).await;
    let first = watch(&mut quiet, &Since::default()).await;
    assert_eq!((first.latest, first.notices.len()), (1, 0));
    assert!(!fixture.server.hub.attentive());
    let woken = tokio::time::timeout(Duration::ZERO, runtime.poll_wake.notified()).await;
    assert!(
        woken.is_ok(),
        "only the window's handshake woke the polling"
    );
    let woken = tokio::time::timeout(Duration::ZERO, runtime.poll_wake.notified()).await;
    assert!(
        woken.is_err(),
        "the polling was woken for a notices connection"
    );

    // What a window would be told it is not, however much there is of it.
    for _ in 0..EVENT_BACKLOG * 2 {
        runtime.notice("fixture");
    }
    let sent = Sent {
        run: first.run.clone(),
        notice: Notice::new(Reason::ResumeFailed, Some(ClientId::Codex)),
    };
    fixture.server.hub.emit(Event::Notify(&sent));
    let Some(Reply::Event { event, payload }) = quiet.next().await else {
        panic!("the connection stays open");
    };
    assert_eq!(event, wire::NOTICE);
    assert_eq!(serde_json::from_value::<Sent>(payload).unwrap(), sent);

    // One that was away is told what it missed, once per condition.
    drop(quiet);
    stand(false);
    stand(true);
    stand(false);
    let mut back = Client::connect(&fixture).await;
    let since = Since {
        run: Some(first.run),
        seq: first.latest,
    };
    let missed = watch(&mut back, &since).await;
    assert_eq!((missed.latest, missed.notices.len()), (4, 1));
    let notice: Notice = serde_json::from_value(missed.notices[0].clone()).unwrap();
    assert_eq!(
        (notice.reason, notice.state),
        (Reason::ConfigTaken, State::Cleared)
    );

    // A connection a window shares learns of them the same way and is told
    // everything still.
    let mut shown = Client::connect(&fixture).await;
    shown.shake_hands().await;
    assert_eq!(watch(&mut shown, &since).await.notices.len(), 1);
    runtime.notice("fixture");
    let Some(Reply::Event { event, .. }) = shown.next().await else {
        panic!("the connection stays open");
    };
    assert_eq!(event, "switch-notice");
}

#[tokio::test]
async fn a_request_that_waits_does_not_hold_up_the_next() {
    let fixture = fixture().await;
    let mut client = Client::connect(&fixture).await;
    let held = fixture.server.runtime.official_tx.lock().await;
    client.ask(1, "disable_official_account", json!({})).await;
    client.ask(2, "get_gateway_freeze", json!({})).await;
    let (first, outcome, _) = client.answer().await;
    assert_eq!(first, 2, "{outcome:?}");
    drop(held);
    assert_eq!(client.answer().await.0, 1);
}

#[tokio::test]
async fn a_connection_that_stops_reading_is_closed_and_the_others_miss_nothing() {
    let fixture = fixture().await;
    let mut stalled = Client::connect(&fixture).await;
    let mut reading = Client::connect(&fixture).await;
    stalled.shake_hands().await;
    reading.shake_hands().await;
    let listeners = || fixture.server.hub.listeners.lock().len();
    assert_eq!(listeners(), 2);

    let notice = "x".repeat(4096);
    let mut sent = 0;
    while listeners() == 2 {
        assert!(sent < 4096, "the stalled connection is never given up on");
        fixture.server.runtime.notice(&notice);
        sent += 1;
        // The other connection keeps up, one event at a time.
        let Some(Reply::Event { event, payload }) = reading.next().await else {
            panic!("the reading connection was closed");
        };
        assert_eq!(
            (event.as_str(), payload.as_str()),
            ("switch-notice", Some(&*notice))
        );
    }
    assert!(sent > EVENT_BACKLOG, "given up on after {sent} events");

    // What the stalled one had been sent is still there to read, then the end.
    let mut received = 0;
    while stalled.next().await.is_some() {
        received += 1;
    }
    assert!(received < sent, "{received} of {sent}");
    let frozen = reading.call("get_gateway_freeze", json!({})).await;
    assert!(frozen.is_ok(), "{frozen:?}");
}

#[tokio::test]
async fn the_socket_is_private_and_only_a_dead_one_is_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("made/rpc.sock");
    let listener = bind(&path).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);

    let taken = bind(&path).unwrap_err();
    assert!(taken.contains("已有 Vela 服务器"), "{taken}");
    drop(listener);
    assert!(path.exists(), "a listener leaves its socket behind");
    drop(bind(&path).unwrap());

    let file = directory.path().join("notes.txt");
    std::fs::write(&file, "kept").unwrap();
    assert!(bind(&file).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept");
}

/// The app's sink, as far as the machines that control it go.
#[cfg(all(feature = "desktop", target_os = "macos"))]
struct App(Arc<Control>);
#[cfg(all(feature = "desktop", target_os = "macos"))]
impl Sink for App {
    fn emit(&self, event: Event<'_>) {
        self.0.tell(&event);
    }
    fn attentive(&self) -> bool {
        self.0.listened_to()
    }
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
#[tokio::test]
async fn an_app_is_controlled_through_its_own_socket_only_while_it_is_set_to() {
    let home = home();
    let root = home.path();
    let control = Arc::new(Control::default());
    let runtime = Runtime::at(
        Arc::new(App(control.clone())),
        root.to_path_buf(),
        root.join(".codex"),
    )
    .unwrap();
    let socket = root.join(".vela/rpc.sock");
    assert!(!socket.exists());
    // Stopping what never listened is nothing.
    control.set(&runtime, false).unwrap();

    control.set(&runtime, true).unwrap();
    control.set(&runtime, true).unwrap();
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let mut client = Client::at(&socket).await;
    assert_eq!(client.shake_hands().await.commands, rpc::names());
    assert!(control.listened_to());
    client
        .ask(
            2,
            "set_quota_refresh",
            json!({"seconds": 120, "expectedSeconds": 60}),
        )
        .await;
    let (mut answered, mut told) = (false, false);
    while !(answered && told) {
        match client.next().await.unwrap() {
            Reply::Answer { id, error, .. } => {
                assert!(error.is_none(), "{error:?}");
                assert_eq!(id, 2);
                answered = true;
            }
            Reply::Event { event, payload } => {
                assert_eq!(event, "switch-state");
                assert_eq!(payload["preferences"]["quotaRefreshSeconds"], 120);
                told = true;
            }
        }
    }
    let agy = client
        .call("start_gateway", json!({"clientId": "agy"}))
        .await;
    assert_eq!(agy.unwrap_err().code, code::UNSUPPORTED);

    control.set(&runtime, false).unwrap();
    assert!(!socket.exists());
    assert!(client.next().await.is_none(), "the connection ends too");
    assert!(!control.listened_to());

    control.set(&runtime, true).unwrap();
    Client::at(&socket).await.shake_hands().await;
    control.set(&runtime, false).unwrap();
}

#[tokio::test]
async fn health_is_the_handshake_answered() {
    let fixture = fixture().await;
    assert_eq!(health(fixture.socket.clone()).await, Ok(()));
    let nowhere = fixture.socket.with_file_name("absent.sock");
    let reason = health(nowhere).await.unwrap_err();
    assert!(reason.starts_with("无法连接"), "{reason}");

    // Something that listens and never answers the handshake properly.
    let mute = fixture.socket.with_file_name("mute.sock");
    let listener = bind(&mute).unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _: Option<Request> = wire::read(&mut stream).await.unwrap();
        let reply = Reply::Answer {
            id: 1,
            result: None,
            error: Some(rpc::unsupported()),
        };
        wire::write(&mut stream, &reply).await.unwrap();
    });
    assert_eq!(health(mute).await.unwrap_err(), "服务器没有按约定应答");
}

/// On the runtime the binary builds for itself rather than the test's own.
#[test]
fn the_servers_own_runtime_serves_connections_and_answers_health() {
    let outcome = on_tokio(async {
        let fixture = fixture().await;
        health(fixture.socket.clone()).await?;
        let mut client = Client::connect(&fixture).await;
        client.shake_hands().await;
        // A request that waits leaves the runtime free for the next.
        let held = fixture.server.runtime.official_tx.lock().await;
        client.ask(1, "disable_official_account", json!({})).await;
        client
            .ask(2, "get_gateway", json!({"clientId": "claude"}))
            .await;
        let (first, gateway, _) = client.answer().await;
        assert_eq!(first, 2, "{gateway:?}");
        assert_eq!(gateway.unwrap()["running"], false);
        drop(held);
        assert_eq!(client.answer().await.0, 1);
        health(fixture.socket.clone()).await
    });
    assert_eq!(outcome, Ok(()));
}

#[test]
fn the_relay_carries_bytes_both_ways_until_one_way_ends() {
    let (near, mut far) = BlockingStream::pair().unwrap();
    let (input, mut typed) = BlockingStream::pair().unwrap();
    let (output, mut shown) = BlockingStream::pair().unwrap();
    let relaying = std::thread::spawn(move || relay(near, input, output));

    // Bytes that are no message at all pass as they are.
    let outward = [0, 0, 0, 9, b'{', 0xff, 0, b'\n', 7];
    typed.write_all(&outward).unwrap();
    let mut arrived = [0; 9];
    far.read_exact(&mut arrived).unwrap();
    assert_eq!(arrived, outward);

    far.write_all(b"back\0again").unwrap();
    let mut returned = [0; 10];
    shown.read_exact(&mut returned).unwrap();
    assert_eq!(&returned, b"back\0again");

    drop(typed);
    assert_eq!(far.read(&mut [0; 1]).unwrap(), 0);
    drop(far);
    relaying.join().unwrap().unwrap();
}

#[tokio::test]
async fn the_relay_waits_past_input_eof_for_a_slow_server_reply() {
    let fixture = fixture().await;
    let held = fixture.server.runtime.official_tx.lock().await;
    let socket = BlockingStream::connect(&fixture.socket).unwrap();
    let (input, mut typed) = BlockingStream::pair().unwrap();
    let (output, shown) = BlockingStream::pair().unwrap();
    let relaying = std::thread::spawn(move || relay(socket, input, output));

    let handshake = Request {
        id: 1,
        command: wire::CAPABILITIES.into(),
        args: Value::Null,
        internal: false,
    };
    let request = Request {
        id: 42,
        command: "disable_official_account".into(),
        args: json!({}),
        internal: false,
    };
    typed
        .write_all(&wire::encode_frame(&handshake).unwrap())
        .unwrap();
    typed
        .write_all(&wire::encode_frame(&request).unwrap())
        .unwrap();
    typed.flush().unwrap();
    drop(typed);

    // Hold the in-flight RPC past 250ms after stdin hit EOF so any premature
    // inactivity timeout in `relay` would sever the reply, even after the
    // connection registered in `hub.listeners`.
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(held);

    shown.set_nonblocking(true).unwrap();
    let mut reader = UnixStream::from_std(shown).unwrap();
    let first: Option<Reply> =
        tokio::time::timeout(Duration::from_secs(5), wire::read(&mut reader))
            .await
            .expect("handshake reply arrives before timeout")
            .unwrap();
    assert!(matches!(
        first,
        Some(Reply::Answer {
            id: 1,
            error: None,
            ..
        })
    ));
    let reply: Option<Reply> =
        tokio::time::timeout(Duration::from_secs(5), wire::read(&mut reader))
            .await
            .expect("slow server reply arrives before timeout")
            .unwrap();
    match reply.expect("full reply frame arrives before server EOF") {
        Reply::Answer { id, error, .. } => {
            assert_eq!(id, 42);
            assert_eq!(error.unwrap().code, code::OFFICIAL_MODE);
        }
        other => panic!("unexpected reply: {other:?}"),
    }
    assert!(wire::read::<Reply>(&mut reader).await.unwrap().is_none());
    tokio::task::spawn_blocking(move || relaying.join().unwrap().unwrap())
        .await
        .unwrap();
}
