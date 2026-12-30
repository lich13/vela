use super::*;
use crate::{remote::Transport, wire};
use serde_json::json;
use std::{fs, path::Path, time::Duration};
use tempfile::{tempdir, TempDir};
use tokio::{
    io::{DuplexStream, WriteHalf},
    task::AbortHandle,
};

const HOST: &str = "server.example.invalid";
const SPARE: &str = "spare.example.invalid";
const OTHER: &str = "other.example.invalid";
/// The shared commands of the app in these tests.
const COMMANDS: &[&str] = &["get_state", "refuse", "start_gateway"];

struct Line {
    alias: String,
    writer: Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>,
    task: AbortHandle,
}

/// The servers behind the aliases, in place of `ssh`. Every connection
/// answers the handshake, refuses `refuse` and echoes anything else, with
/// `internal` in the echo of a request that said so; a command given an
/// answer of its own gets that one.
struct Fleet {
    /// Aliases that cannot be reached.
    down: Mutex<Vec<&'static str>>,
    protocol: Mutex<u32>,
    /// What the servers say they answer.
    commands: Mutex<Vec<&'static str>>,
    /// The answers given in place of the echo, by command.
    given: Mutex<HashMap<&'static str, Result<Value>>>,
    /// The aliases cut off before a command is answered, by command.
    cuts: Mutex<HashMap<&'static str, &'static str>>,
    /// How many more times a command ends the connection it came by in
    /// place of an answer, by command. The alias stays up.
    drops: Mutex<HashMap<&'static str, u32>>,
    /// Aliases that take requests from now on and answer none of them.
    silent: Mutex<Vec<&'static str>>,
    /// How long an alias takes to answer a handshake.
    slow: Mutex<HashMap<&'static str, Duration>>,
    dialed: Mutex<Vec<(String, Program)>>,
    /// Every request after the handshake, as `alias command`.
    asked: Mutex<Vec<String>>,
    /// The command and the arguments of each of them, and whether it said it
    /// is internal.
    requests: Mutex<Vec<(String, Value, bool)>>,
    lines: Mutex<Vec<Line>>,
}

impl Fleet {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            down: Mutex::new(Vec::new()),
            protocol: Mutex::new(wire::PROTOCOL),
            commands: Mutex::new(vec!["get_state", "refuse"]),
            given: Mutex::new(HashMap::new()),
            cuts: Mutex::new(HashMap::new()),
            drops: Mutex::new(HashMap::new()),
            silent: Mutex::new(Vec::new()),
            slow: Mutex::new(HashMap::new()),
            dialed: Mutex::new(Vec::new()),
            asked: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
            lines: Mutex::new(Vec::new()),
        })
    }

    /// Has the servers list `command` and answer it with `answer` from now on.
    fn answers(&self, command: &'static str, answer: Result<Value>) {
        let mut commands = self.commands.lock();
        if !commands.contains(&command) {
            commands.push(command);
        }
        self.given.lock().insert(command, answer);
    }

    /// The arguments of the one request for `command`, which has to have said
    /// it is internal.
    fn own(&self, command: &str) -> Value {
        let requests = self.requests.lock();
        let mut asked = requests.iter().filter(|(name, ..)| name == command);
        let (_, args, internal) = asked.next().expect(command);
        assert!(*internal, "{command} says it is internal");
        assert!(asked.next().is_none(), "{command} is asked once");
        args.clone()
    }

    /// Forgets the requests so far.
    fn forget(&self) {
        self.asked.lock().clear();
        self.requests.lock().clear();
    }

    fn dialer(self: &Arc<Self>) -> Dialer {
        let fleet = self.clone();
        Arc::new(move |alias: &str, runs: Program| {
            fleet.dialed.lock().push((alias.to_string(), runs));
            if fleet.down.lock().contains(&alias) {
                return Err(AppError::new(
                    remote::SSH,
                    &format!("无法连接 {alias}：fixture"),
                ));
            }
            let (near, far) = tokio::io::duplex(64 * 1024);
            let (reader, writer) = tokio::io::split(far);
            let writer = Arc::new(tokio::sync::Mutex::new(writer));
            let task = tokio::spawn(serve(
                fleet.clone(),
                alias.to_string(),
                reader,
                writer.clone(),
            ));
            fleet.lines.lock().push(Line {
                alias: alias.to_string(),
                writer,
                task: task.abort_handle(),
            });
            let (reader, writer) = tokio::io::split(near);
            Ok(Transport {
                reader: Box::new(reader),
                writer: Box::new(writer),
                ended: Box::pin(async { "fixture: closed".to_string() }),
            })
        })
    }

    fn dialed(&self) -> Vec<String> {
        let dialed = self.dialed.lock();
        dialed.iter().map(|(alias, _)| alias.clone()).collect()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().clone()
    }

    /// Pushes an event on the newest connection.
    async fn event(&self, event: &str, payload: Value) {
        let alias = self.lines.lock().last().unwrap().alias.clone();
        self.event_on(&alias, event, payload).await;
    }

    /// Pushes an event on the newest connection to `alias`.
    async fn event_on(&self, alias: &str, event: &str, payload: Value) {
        let writer = {
            let lines = self.lines.lock();
            let line = lines.iter().rev().find(|line| line.alias == alias);
            line.unwrap().writer.clone()
        };
        let event = wire::Reply::Event {
            event: event.into(),
            payload,
        };
        wire::write(&mut *writer.lock().await, &event)
            .await
            .unwrap();
    }

    /// Ends every connection from the servers' side.
    fn hang_up(&self) {
        for line in self.lines.lock().drain(..) {
            line.task.abort();
        }
    }

    /// Ends every connection to `alias` from the server's side and takes the
    /// alias down, then lets the app hear of it.
    async fn cut(&self, alias: &'static str) {
        self.down.lock().push(alias);
        let ended: Vec<Line> = {
            let mut lines = self.lines.lock();
            let (ended, kept) = lines.drain(..).partition(|line| line.alias == alias);
            *lines = kept;
            ended
        };
        for line in ended {
            line.task.abort();
        }
        settle().await;
    }

    /// The aliases whose connection the app has not ended.
    async fn connected(&self) -> Vec<String> {
        settle().await;
        let lines = self.lines.lock();
        lines
            .iter()
            .filter(|line| !line.task.is_finished())
            .map(|line| line.alias.clone())
            .collect()
    }
}

async fn serve(
    fleet: Arc<Fleet>,
    alias: String,
    mut reader: tokio::io::ReadHalf<DuplexStream>,
    writer: Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>,
) {
    while let Ok(Some(request)) = wire::read::<wire::Request>(&mut reader).await {
        if fleet.silent.lock().contains(&alias.as_str()) {
            continue;
        }
        let (result, error) = match request.command.as_str() {
            wire::CAPABILITIES => {
                let slow = fleet.slow.lock().get(alias.as_str()).copied();
                if let Some(slow) = slow {
                    tokio::time::sleep(slow).await;
                }
                let capabilities = json!({
                    "protocol": *fleet.protocol.lock(),
                    "version": "0.65.0",
                    "commands": *fleet.commands.lock(),
                });
                (Some(capabilities), None)
            }
            // The sign of life a quiet connection is asked for: answered as
            // any command no server knows, and no request of a test's.
            remote::PING => (None, Some(crate::rpc::unsupported())),
            command => {
                let cut = fleet.cuts.lock().get(command).copied();
                if let Some(cut) = cut {
                    fleet.cut(cut).await;
                }
                fleet.asked.lock().push(format!("{alias} {command}"));
                let heard = (command.to_string(), request.args.clone(), request.internal);
                fleet.requests.lock().push(heard);
                let dropped = match fleet.drops.lock().get_mut(command) {
                    Some(left) if *left > 0 => {
                        *left -= 1;
                        true
                    }
                    _ => false,
                };
                if dropped {
                    // Nothing of this connection is left open.
                    let mut lines = fleet.lines.lock();
                    lines.retain(|line| !Arc::ptr_eq(&line.writer, &writer));
                    return;
                }
                let given = fleet.given.lock().get(command).cloned();
                if let Some(given) = given {
                    match given {
                        Ok(answer) => (Some(answer), None),
                        Err(error) => (None, Some(error)),
                    }
                } else if command == "refuse" {
                    let refused = AppError {
                        line: Some(3),
                        ..AppError::new(code::CONFLICT, "fixture: refused")
                    };
                    (None, Some(refused))
                } else {
                    let mut echo = json!({"host": alias, "args": request.args});
                    if request.internal {
                        echo["internal"] = json!(true);
                    }
                    (Some(echo), None)
                }
            }
        };
        let reply = wire::Reply::Answer {
            id: request.id,
            result,
            error,
        };
        if wire::write(&mut *writer.lock().await, &reply)
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Lets everything that can run without the clock run.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

#[derive(Default)]
struct Seen {
    states: Mutex<Vec<InstanceState>>,
    events: Mutex<Vec<Value>>,
    journal: Mutex<Vec<Record>>,
    /// The machines that refused the connection itself.
    refused: Mutex<Vec<String>>,
}

impl Seen {
    /// The states sent since the last look, as `active status`.
    fn take(&self) -> Vec<String> {
        let states = std::mem::take(&mut *self.states.lock());
        states.iter().map(brief).collect()
    }

    /// What the journal was told since the last look, as `level action
    /// attempt message`.
    fn told(&self) -> Vec<String> {
        let records = std::mem::take(&mut *self.journal.lock());
        let brief = |record: &Record| {
            assert_eq!(record.reason, Reason::InstanceLink);
            let word = |value: Value| value.as_str().unwrap().to_string();
            format!(
                "{} {} {} {}",
                word(serde_json::to_value(record.level).unwrap()),
                word(serde_json::to_value(record.action).unwrap()),
                record.attempt.unwrap_or(0),
                record.details.message.as_deref().unwrap()
            )
        };
        records.iter().map(brief).collect()
    }
}

impl Sink for Seen {
    fn state(&self, state: &InstanceState) {
        self.states.lock().push(state.clone());
    }
    fn remote(&self, event: &RemoteEvent<'_>) {
        self.events
            .lock()
            .push(serde_json::to_value(event).unwrap());
    }
    fn journal(&self, record: Record) {
        self.journal.lock().push(record);
    }
    fn refused(&self, machine: &str) {
        self.refused.lock().push(machine.into());
    }
}

fn brief(state: &InstanceState) -> String {
    let status = serde_json::to_value(state.connection.status).unwrap();
    format!("{} {}", state.active, status.as_str().unwrap())
}

struct Bench {
    folder: TempDir,
    fleet: Arc<Fleet>,
    seen: Arc<Seen>,
    service: Arc<Service>,
}

impl Bench {
    fn new() -> Self {
        Self::over(tempdir().unwrap())
    }

    /// The app as it starts over a data folder.
    fn over(folder: TempDir) -> Self {
        Self::knowing(folder, COMMANDS)
    }

    /// An app whose own table holds `commands`.
    fn knowing(folder: TempDir, commands: &'static [&'static str]) -> Self {
        let fleet = Fleet::new();
        let seen = Arc::new(Seen::default());
        let service = Service::new(
            folder.path().to_path_buf(),
            commands,
            fleet.dialer(),
            seen.clone(),
        );
        Self {
            folder,
            fleet,
            seen,
            service,
        }
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join(FILE)
    }

    fn on_disk(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
    }

    fn state(&self) -> InstanceState {
        self.service.state().unwrap()
    }

    /// Saves a new machine and answers its id.
    async fn add(&self, name: &str, host: &str) -> String {
        let state = self
            .service
            .save(&self.state().revision, input(None, name, host))
            .await
            .unwrap();
        state.machines.last().unwrap().id.clone()
    }

    async fn select(&self, id: &str) -> Result<InstanceState> {
        self.service.select(&self.state().revision, id).await
    }
}

fn input(id: Option<&str>, name: &str, host: &str) -> MachineInput {
    MachineInput {
        id: id.map(Into::into),
        name: name.into(),
        kind: Kind::Linux,
        ssh_host: host.into(),
        fallback_host: None,
        use_sudo: false,
    }
}

fn stored(folder: &Path, content: &Value) {
    fs::write(folder.join(FILE), serde_json::to_vec(content).unwrap()).unwrap();
}

fn machine(id: &str, host: &str) -> Value {
    json!({"id": id, "name": id, "sshHost": host, "fallbackHost": null, "useSudo": false})
}

#[tokio::test(start_paused = true)]
async fn without_a_file_there_is_only_this_machine() {
    let bench = Bench::new();
    let state = bench.state();
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        json!({
            "revision": "missing",
            "active": "local",
            "machines": [],
            "connection": {"status": "local", "version": null, "error": null, "unsupported": []},
        })
    );
    assert!(!bench.file().exists());
    assert!(bench.fleet.dialed().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_machine_is_added_changed_and_removed_in_the_file() {
    let bench = Bench::new();
    let added = bench
        .service
        .save(
            "missing",
            MachineInput {
                fallback_host: Some(SPARE.into()),
                use_sudo: true,
                ..input(None, "  Tokyo  ", HOST)
            },
        )
        .await
        .unwrap();
    let id = added.machines[0].id.clone();
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    let saved = json!({
        "id": id, "name": "Tokyo", "kind": "linux", "sshHost": HOST,
        "fallbackHost": SPARE, "useSudo": true,
    });
    assert_eq!(
        bench.on_disk(),
        json!({"active": "local", "machines": [saved]})
    );
    assert_eq!(
        added.revision,
        storage::digest(&fs::read(bench.file()).unwrap())
    );
    assert_eq!(added.active, LOCAL);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(bench.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let second = bench.add("Osaka", OTHER).await;
    assert_ne!(second, id);
    let changed = bench
        .service
        .save(
            &bench.state().revision,
            input(Some(&id), "Tokyo 2", "new.example.invalid"),
        )
        .await
        .unwrap();
    assert_ne!(changed.revision, added.revision);
    assert_eq!(
        bench.on_disk()["machines"],
        json!([
            {"id": id, "name": "Tokyo 2", "kind": "linux", "sshHost": "new.example.invalid", "fallbackHost": null, "useSudo": false},
            {"id": second, "name": "Osaka", "kind": "linux", "sshHost": OTHER, "fallbackHost": null, "useSudo": false},
        ])
    );

    let removed = bench.service.delete(&changed.revision, &id).await.unwrap();
    assert_eq!(removed.machines.len(), 1);
    assert_eq!(bench.on_disk()["machines"][0]["id"], json!(second));
    // The first read and every change went to the windows, and nothing was
    // dialed for any of it.
    assert_eq!(bench.seen.take(), ["local local"; 5]);
    assert!(bench.fleet.dialed().is_empty());

    // The next start reads the same list.
    let again = Bench::over(bench.folder);
    assert_eq!(again.state(), removed);
}

#[tokio::test(start_paused = true)]
async fn a_stale_revision_an_unknown_id_or_a_bad_field_changes_nothing() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let before = fs::read(bench.file()).unwrap();
    let revision = bench.state().revision;
    bench.seen.take();

    let stale = [
        bench
            .service
            .save("missing", input(None, "Osaka", OTHER))
            .await,
        bench.service.delete("missing", &id).await,
        bench.service.select("missing", &id).await,
        bench.service.select("missing", LOCAL).await,
    ];
    for outcome in stale {
        let error = outcome.unwrap_err();
        assert_eq!(error.code, code::CONFLICT);
        assert_eq!(error.message, "实例列表已更新，请重试");
    }

    let unknown = [
        bench
            .service
            .save(&revision, input(Some("nobody"), "Osaka", OTHER))
            .await,
        bench.service.delete(&revision, "nobody").await,
        bench.service.delete(&revision, LOCAL).await,
        bench.service.select(&revision, "nobody").await,
    ];
    for outcome in unknown {
        assert_eq!(outcome.unwrap_err().code, code::MISSING);
    }

    for (name, host, fallback, expected) in [
        ("", HOST, None, code::NAME),
        ("   ", HOST, None, code::NAME),
        (&*"名".repeat(65), HOST, None, code::NAME),
        ("Osaka", "", None, remote::SSH),
        ("Osaka", "-oProxyCommand=id", None, remote::SSH),
        ("Osaka", "two words", None, remote::SSH),
        ("Osaka", HOST, Some("host;id"), remote::SSH),
        ("Osaka", HOST, Some(""), remote::SSH),
    ] {
        let machine = MachineInput {
            fallback_host: fallback.map(Into::into),
            ..input(None, name, host)
        };
        let error = bench.service.save(&revision, machine).await.unwrap_err();
        assert_eq!(error.code, expected, "{name:?} {host:?} {fallback:?}");
    }

    assert_eq!(fs::read(bench.file()).unwrap(), before);
    assert_eq!(bench.state().revision, revision);
    assert!(bench.seen.take().is_empty());
    assert!(bench.fleet.dialed().is_empty());

    let longest = "名".repeat(64);
    let state = bench
        .service
        .save(&revision, input(None, &longest, OTHER))
        .await
        .unwrap();
    assert_eq!(state.machines[1].name, longest);
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_is_not_selected_is_asked_over_a_channel_of_its_own() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.seen.take();

    let answer = bench
        .service
        .ask(&osaka, "get_state", json!({"n": 1}))
        .await
        .unwrap();
    assert_eq!(
        answer,
        json!({"host": OTHER, "args": {"n": 1}, "internal": true})
    );
    // It was closed with the answer, and the selection never moved.
    assert_eq!(bench.fleet.connected().await, [HOST]);
    assert_eq!(bench.state().active, tokyo);
    assert!(bench.seen.take().is_empty());

    // The selected one is asked over the channel it has.
    let dialed = bench.fleet.dialed().len();
    let answer = bench.service.ask(&tokyo, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], HOST);
    assert_eq!(bench.fleet.dialed().len(), dialed);

    // What the machine does not list is not sent to it.
    let error = bench
        .service
        .ask(&osaka, "start_gateway", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, code::UNSUPPORTED);
    assert!(!bench
        .fleet
        .asked
        .lock()
        .iter()
        .any(|asked| asked.ends_with("start_gateway")));
    assert_eq!(bench.fleet.connected().await, [HOST]);
    let unknown = bench.service.ask("nobody", "get_state", json!({})).await;
    assert_eq!(unknown.unwrap_err().code, code::MISSING);
}

#[tokio::test(start_paused = true)]
async fn a_mac_is_asked_for_its_app_and_never_for_sudo() {
    let bench = Bench::new();
    let state = bench
        .service
        .save(
            "missing",
            MachineInput {
                kind: Kind::Mac,
                use_sudo: true,
                ..input(None, "Studio", HOST)
            },
        )
        .await
        .unwrap();
    assert_eq!(bench.on_disk()["machines"][0]["kind"], "mac");
    assert_eq!(bench.on_disk()["machines"][0]["useSudo"], false);
    let id = state.machines[0].id.clone();
    bench.service.select(&state.revision, &id).await.unwrap();
    assert_eq!(
        *bench.fleet.dialed.lock(),
        [(HOST.to_string(), Program::MacApp)]
    );

    // A list written before there were Macs is of Linux servers.
    let folder = tempdir().unwrap();
    stored(
        folder.path(),
        &json!({
            "active": LOCAL,
            "machines": [{
                "id": "m1",
                "name": "Tokyo",
                "sshHost": HOST,
                "fallbackHost": null,
                "useSudo": true,
            }],
        }),
    );
    let older = Bench::over(folder);
    assert_eq!(older.state().machines[0].kind, Kind::Linux);
}

#[tokio::test(start_paused = true)]
async fn a_server_is_selected_once_it_answered_the_handshake() {
    let bench = Bench::new();
    let state = bench
        .service
        .save(
            "missing",
            MachineInput {
                use_sudo: true,
                ..input(None, "Tokyo", HOST)
            },
        )
        .await
        .unwrap();
    let id = state.machines[0].id.clone();
    bench.seen.take();

    let selected = bench.service.select(&state.revision, &id).await.unwrap();
    assert_eq!(selected.active, id);
    assert_ne!(selected.revision, state.revision);
    assert_eq!(
        serde_json::to_value(&selected.connection).unwrap(),
        json!({
            "status": "connected",
            "version": "0.65.0",
            "error": null,
            "unsupported": ["start_gateway"],
        })
    );
    assert_eq!(bench.on_disk()["active"], json!(id));
    assert_eq!(
        *bench.fleet.dialed.lock(),
        [(HOST.to_string(), Program::ServerWithSudo)]
    );
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);
    assert_eq!(bench.state(), selected);

    // Selecting it again while it is connected changes nothing.
    assert_eq!(bench.select(&id).await.unwrap(), selected);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.dialed().len(), 1);

    // This machine is selected at once; the connection is parked.
    let local = bench.select(LOCAL).await.unwrap();
    assert_eq!(local.active, LOCAL);
    assert_eq!(local.connection, Connection::new(Status::Local));
    assert_eq!(bench.on_disk()["active"], json!(LOCAL));
    assert_eq!(bench.seen.take(), ["local local"]);
    assert_eq!(bench.fleet.connected().await, [HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_does_not_answer_is_not_selected() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    *bench.fleet.down.lock() = vec![OTHER];

    // From this machine.
    let before = fs::read(bench.file()).unwrap();
    bench.seen.take();
    let error = bench.select(&osaka).await.unwrap_err();
    assert_eq!(error.code, remote::SSH);
    assert!(error.message.contains(OTHER), "{error}");
    assert_eq!(bench.state().active, LOCAL);
    assert_eq!(fs::read(bench.file()).unwrap(), before);
    assert!(bench.seen.take().is_empty());

    // From another server, which stays selected, connected and in use.
    let selected = bench.select(&tokyo).await.unwrap();
    let before = fs::read(bench.file()).unwrap();
    bench.seen.take();
    assert_eq!(bench.select(&osaka).await.unwrap_err().code, remote::SSH);
    assert_eq!(bench.state(), selected);
    assert_eq!(fs::read(bench.file()).unwrap(), before);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.connected().await, [HOST]);
    let answer = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(HOST));

    // A server of another protocol is not selected either.
    *bench.fleet.down.lock() = Vec::new();
    *bench.fleet.protocol.lock() = wire::PROTOCOL + 1;
    let error = bench.select(&osaka).await.unwrap_err();
    assert_eq!(error.code, code::UNSUPPORTED);
    assert!(error.message.contains("服务器版本不兼容"), "{error}");
    assert_eq!(bench.state(), selected);
    assert_eq!(bench.fleet.connected().await, [HOST]);

    // Once it answers, it is selected and the former server's connection is
    // parked.
    *bench.fleet.protocol.lock() = wire::PROTOCOL;
    let moved = bench.select(&osaka).await.unwrap();
    assert_eq!(moved.active, osaka);
    assert_eq!(bench.on_disk()["active"], json!(osaka));
    assert_eq!(bench.seen.take(), [format!("{osaka} connected")]);
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);
}

#[tokio::test(start_paused = true)]
async fn the_fallback_alias_reaches_a_server_whose_first_alias_is_down() {
    let bench = Bench::new();
    let state = bench
        .service
        .save(
            "missing",
            MachineInput {
                fallback_host: Some(SPARE.into()),
                ..input(None, "Tokyo", HOST)
            },
        )
        .await
        .unwrap();
    *bench.fleet.down.lock() = vec![HOST];
    let id = state.machines[0].id.clone();
    let selected = bench.service.select(&state.revision, &id).await.unwrap();
    assert_eq!(selected.connection.status, Status::Connected);
    assert_eq!(bench.fleet.dialed(), [HOST, SPARE]);
}

/// The connection of the newest state, as the windows get it.
fn shown(seen: &Seen) -> Value {
    serde_json::to_value(&seen.states.lock().last().unwrap().connection).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_dialed_again_within_the_grace_without_ever_showing_offline() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let selected = bench.select(&id).await.unwrap();
    bench.seen.take();

    bench.fleet.hang_up();
    settle().await;
    // Connecting, with what is known of the server kept.
    assert_eq!(
        shown(&bench.seen),
        json!({
            "status": "connecting",
            "version": "0.65.0",
            "error": null,
            "unsupported": ["start_gateway"],
        })
    );
    assert_eq!(bench.seen.take(), [format!("{id} connecting")]);
    assert_eq!(bench.fleet.dialed().len(), 1);

    tokio::time::sleep(Duration::from_secs(REDIAL[0])).await;
    settle().await;
    // Between two connections the windows are always told of the one lost.
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);
    assert_eq!(bench.state(), selected);
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
    assert_eq!(bench.fleet.connected().await, [HOST]);

    // Nothing is left of it: no later dial, and no offline at the grace.
    tokio::time::sleep(GRACE * 6).await;
    settle().await;
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.dialed().len(), 2);
    assert_eq!(
        bench.seen.told(),
        [
            format!("warning reconnecting 0 Tokyo：与 {HOST} 的连接已断开：fixture: closed"),
            format!(
                "info reconnecting 1 Tokyo：已重新连接：经主别名 {HOST} 握手 0 毫秒，\
                 自动重连失败 0 次，中断 1 秒"
            ),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_stays_away_is_shown_offline_after_the_grace_and_dialed_on() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let selected = bench.select(&id).await.unwrap();
    bench.seen.take();
    let lost = tokio::time::Instant::now();
    let dials = |seconds: u64| {
        let fleet = bench.fleet.clone();
        async move {
            tokio::time::sleep_until(lost + Duration::from_secs(seconds)).await;
            settle().await;
            fleet.dialed().len()
        }
    };

    bench.fleet.cut(HOST).await;
    assert_eq!(bench.seen.take(), [format!("{id} connecting")]);
    // Dialed after 1, 2 and 5 seconds, each from the dial before.
    assert_eq!(dials(0).await, 1);
    assert_eq!(dials(1).await, 2);
    assert_eq!(dials(2).await, 2);
    assert_eq!(dials(3).await, 3);
    assert_eq!(dials(7).await, 3);
    assert_eq!(dials(8).await, 4);
    // None of them reached it, and the windows still wait.
    assert_eq!(dials(9).await, 4);
    assert!(bench.seen.take().is_empty());

    // The grace is over: offline, with why the last dial failed.
    assert_eq!(dials(10).await, 4);
    let unreachable = format!("无法连接 {HOST}：fixture");
    assert_eq!(
        shown(&bench.seen),
        json!({
            "status": "offline",
            "version": "0.65.0",
            "error": unreachable,
            "unsupported": ["start_gateway"],
        })
    );
    assert_eq!(bench.seen.take(), [format!("{id} offline")]);

    // Dialed on, ten seconds later and then every thirty, and the same
    // failure again is not news.
    assert_eq!(dials(17).await, 4);
    assert_eq!(dials(18).await, 5);
    assert_eq!(dials(47).await, 5);
    assert_eq!(dials(48).await, 6);
    assert_eq!(dials(78).await, 7);
    assert!(bench.seen.take().is_empty());

    // A retry of the user's own that fails says why and leaves the server
    // selected.
    let error = bench.select(&id).await.unwrap_err();
    assert_eq!(
        (error.code.as_str(), &error.message),
        (remote::SSH, &unreachable)
    );
    assert_eq!(
        bench.seen.take(),
        [format!("{id} connecting"), format!("{id} offline")]
    );
    assert_eq!(bench.state().active, id);
    assert_eq!(bench.state().connection.error, Some(error.message));
    assert_eq!(bench.on_disk()["active"], json!(id));
    assert_eq!(bench.fleet.dialed().len(), 8);

    // The server is back: the next dial finds it.
    *bench.fleet.down.lock() = Vec::new();
    assert_eq!(dials(107).await, 8);
    assert_eq!(dials(108).await, 9);
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);
    assert_eq!(bench.state(), selected);
    assert_eq!(dials(600).await, 9);
    assert!(bench.seen.take().is_empty());
    assert_eq!(
        bench.seen.told(),
        [
            format!("warning reconnecting 0 Tokyo：与 {HOST} 的连接已断开：fixture: closed"),
            format!("warning waiting 1 Tokyo：重连失败：{unreachable}"),
            format!(
                "info reconnecting 7 Tokyo：已重新连接：经主别名 {HOST} 握手 0 毫秒，\
                 自动重连失败 6 次，中断 108 秒"
            ),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_retry_of_the_users_own_does_not_wait_for_the_next_dial() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let selected = bench.select(&id).await.unwrap();
    bench.seen.take();
    bench.fleet.cut(HOST).await;
    tokio::time::sleep(GRACE + Duration::from_secs(5)).await;
    settle().await;
    assert_eq!(
        bench.seen.take(),
        [format!("{id} connecting"), format!("{id} offline")]
    );
    let dialed = bench.fleet.dialed().len();

    *bench.fleet.down.lock() = Vec::new();
    let again = bench.select(&id).await.unwrap();
    assert_eq!(again, selected);
    assert_eq!(
        bench.seen.take(),
        [format!("{id} connecting"), format!("{id} connected")]
    );
    assert_eq!(bench.fleet.dialed().len(), dialed + 1);
    // That was the end of the outage: the server is dialed no more.
    tokio::time::sleep(GRACE * 12).await;
    assert_eq!(bench.fleet.dialed().len(), dialed + 1);
    assert_eq!(bench.fleet.connected().await, [HOST]);
}

#[tokio::test(start_paused = true)]
async fn removing_the_selected_server_selects_this_machine() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    let selected = bench.select(&tokyo).await.unwrap();

    // Another machine goes without touching the connection.
    let state = bench
        .service
        .delete(&selected.revision, &osaka)
        .await
        .unwrap();
    assert_eq!(state.active, tokyo);
    assert_eq!(state.connection, selected.connection);
    assert_eq!(bench.fleet.connected().await, [HOST]);
    bench.seen.take();

    let state = bench.service.delete(&state.revision, &tokyo).await.unwrap();
    assert_eq!(state.active, LOCAL);
    assert!(state.machines.is_empty());
    assert_eq!(state.connection, Connection::new(Status::Local));
    assert_eq!(bench.on_disk(), json!({"active": "local", "machines": []}));
    assert_eq!(bench.seen.take(), ["local local"]);
    assert!(bench.fleet.connected().await.is_empty());
    let error = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(error.unwrap_err().code, code::STALE);
}

#[tokio::test(start_paused = true)]
async fn a_new_address_for_the_selected_server_ends_its_connection() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let selected = bench.select(&id).await.unwrap();
    bench.seen.take();

    // A new name is not a new address.
    let renamed = bench
        .service
        .save(&selected.revision, input(Some(&id), "Tokyo 2", HOST))
        .await
        .unwrap();
    assert_eq!(renamed.connection, selected.connection);
    assert_eq!(bench.fleet.connected().await, [HOST]);
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);

    let moved = bench
        .service
        .save(&renamed.revision, input(Some(&id), "Tokyo 2", OTHER))
        .await
        .unwrap();
    assert_eq!(moved.active, id);
    assert_eq!(
        serde_json::to_value(&moved.connection).unwrap(),
        json!({
            "status": "offline",
            "version": null,
            "error": "连接设置已修改，请重新连接",
            "unsupported": [],
        })
    );
    assert_eq!(bench.seen.take(), [format!("{id} offline")]);
    assert!(bench.fleet.connected().await.is_empty());
    // The ended connection reports nothing of its own.
    assert!(bench.seen.take().is_empty());

    // The next call connects to the new address.
    let answer = bench.service.call(&id, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(OTHER));
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
}

#[tokio::test(start_paused = true)]
async fn a_call_goes_to_the_selected_server_and_nowhere_else() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;

    // Nothing is selected yet.
    for instance in [LOCAL, &*tokyo] {
        let error = bench
            .service
            .call(instance, "get_state", json!({}))
            .await
            .unwrap_err();
        assert_eq!(error.code, code::STALE);
        assert_eq!(error.message, "实例已切换，请重试");
    }
    assert!(bench.fleet.dialed().is_empty());

    bench.select(&tokyo).await.unwrap();
    let args = json!({"clientId": "codex", "cost": 0.1});
    let answer = bench.service.call(&tokyo, "get_state", args.clone()).await;
    assert_eq!(answer.unwrap(), json!({"host": HOST, "args": args}));

    // The server's own error comes back as it was.
    let error = bench
        .service
        .call(&tokyo, "refuse", json!({}))
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap(),
        json!({"code": "CONFLICT", "message": "fixture: refused", "line": 3, "column": null})
    );

    // What the server does not answer is not sent.
    let error = bench
        .service
        .call(&tokyo, "start_gateway", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, code::UNSUPPORTED);

    for instance in [LOCAL, &*osaka, "nobody"] {
        let error = bench.service.call(instance, "get_state", json!({})).await;
        assert_eq!(error.unwrap_err().code, code::STALE);
    }
    assert_eq!(
        bench.fleet.asked(),
        [format!("{HOST} get_state"), format!("{HOST} refuse")]
    );

    // After the switch the former instance is refused.
    bench.select(&osaka).await.unwrap();
    let error = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(error.unwrap_err().code, code::STALE);
    let answer = bench.service.call(&osaka, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(OTHER));
}

#[tokio::test(start_paused = true)]
async fn only_what_the_apps_own_rust_asks_says_it_is_internal() {
    let bench = Bench::new();
    // The servers answer every command no window may ask.
    let internal: Vec<_> = crate::rpc::names()
        .iter()
        .copied()
        .filter(|name| crate::rpc::internal(name))
        .collect();
    assert!(internal.contains(&"export_account_documents"));
    bench.fleet.commands.lock().extend(&internal);
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();

    // A window's call is the request it always was.
    let window = bench.service.call(&tokyo, "get_state", json!({"n": 1}));
    assert_eq!(
        window.await.unwrap(),
        json!({"host": HOST, "args": {"n": 1}})
    );
    for name in internal {
        // What only Rust may ask is refused to it before anything is sent.
        let refused = bench
            .service
            .call(&tokyo, name, json!({}))
            .await
            .unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            (code::UNSUPPORTED, "此实例不支持该操作"),
            "{name}"
        );
        assert_eq!(bench.fleet.asked(), [format!("{HOST} get_state")]);

        // The app's own Rust says so to the selected machine and to any other.
        for (machine, host) in [(&tokyo, HOST), (&osaka, OTHER)] {
            let args = json!({"documents": [{"fixture": name}]});
            let own = bench.service.ask(machine, name, args.clone()).await;
            assert_eq!(
                own.unwrap(),
                json!({"host": host, "args": args, "internal": true}),
                "{name}"
            );
        }
        bench.fleet.asked.lock().truncate(1);
    }
}

#[tokio::test(start_paused = true)]
async fn the_apps_own_rust_asks_this_machines_table_or_another_machine_as_internal() {
    let bench = Bench::new();
    let name = "preview_account_documents";
    bench.fleet.commands.lock().push(name);
    let tokyo = bench.add("Tokyo", HOST).await;
    bench.select(&tokyo).await.unwrap();
    let home = tempdir().unwrap();
    let runtime = crate::runtime::Runtime::at(
        Arc::new(crate::runtime::Silent),
        home.path().to_path_buf(),
        home.path().join(".codex"),
    )
    .unwrap();
    let read = json!({"documents": [{"fixture": "document"}]});

    // What was read from files here goes to another machine as a request
    // that says it is internal, and to this machine's own table as it is.
    let far = on(&bench.service, &runtime, &tokyo, name, read.clone()).await;
    assert_eq!(
        far.unwrap(),
        json!({"host": HOST, "args": read, "internal": true})
    );
    let near = on(&bench.service, &runtime, LOCAL, name, read).await;
    assert_eq!(near.unwrap()["rows"].as_array().unwrap().len(), 1);
    assert_eq!(bench.fleet.asked(), [format!("{HOST} {name}")]);
}

#[tokio::test(start_paused = true)]
async fn a_server_from_before_the_account_documents_is_asked_for_none_of_them() {
    // The app knows its whole table; the servers answer what they always did.
    let bench = Bench::knowing(tempdir().unwrap(), crate::rpc::names());
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    let state = bench.select(&tokyo).await.unwrap();
    for name in [
        "preview_account_documents",
        "prepare_account_template_document",
        "export_account_documents",
        "export_antigravity_account_document",
        "import_antigravity_account_document",
    ] {
        assert!(crate::rpc::internal(name), "{name}");
        // The windows read this and offer no import or export.
        let lacking = &state.connection.unsupported;
        assert!(lacking.iter().any(|lacked| lacked == name), "{name}");
        // Asked for all the same, the selected machine and any other refuse
        // before anything is sent.
        for machine in [&tokyo, &osaka] {
            let refused = bench.service.ask(machine, name, json!({})).await;
            let refused = refused.unwrap_err();
            assert_eq!(
                (refused.code.as_str(), refused.message.as_str()),
                (
                    code::UNSUPPORTED,
                    "服务器版本不支持此操作，请升级服务器上的 Vela"
                ),
                "{name}"
            );
        }
    }
    assert!(bench.fleet.asked().is_empty());
}

/// This machine for a copy: a home of its own with every client under it.
fn this_machine() -> (TempDir, Arc<crate::runtime::Runtime>) {
    let home = tempdir().unwrap();
    let root = home.path();
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    fs::create_dir_all(root.join(".vela")).unwrap();
    let saved = json!({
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
    });
    fs::write(root.join(".vela/accounts.json"), saved.to_string()).unwrap();
    let silent = Arc::new(crate::runtime::Silent);
    let runtime = crate::runtime::Runtime::at(silent, root.to_path_buf(), root.join(".codex"));
    (home, runtime.unwrap())
}

/// What this machine's own table answers.
async fn here(runtime: &Arc<crate::runtime::Runtime>, name: &str, args: Value) -> Value {
    crate::rpc::call(runtime, name, args).await.expect(name)
}

async fn copy(
    bench: &Bench,
    runtime: &Arc<crate::runtime::Runtime>,
    client: AccountClient,
    from: &str,
    id: &str,
    to: &str,
) -> Result<Copied> {
    copy_account_between(&bench.service, runtime, from, client, id, to).await
}

/// In the login of every made-up account but Codex's.
const LOGIN: &str = "fixture-login-token";
/// In the login of Codex's.
const REFRESH: &str = "fixture-refresh-token";

/// A client that hands an account over as one document, by the commands it
/// has for it.
struct Kept {
    client: AccountClient,
    state: &'static str,
    export: &'static str,
    import: &'static str,
    /// The export of an account named `Fixture`, with `LOGIN` in its login.
    document: Value,
    /// Where the state lists that account.
    listed: &'static str,
}

fn kept() -> [Kept; 3] {
    let claude = json!({"claudeAiOauth": {
        "accessToken": LOGIN,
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
    let antigravity = json!({"email": "fixture@example.invalid", "access_token": LOGIN});
    [
        Kept {
            client: AccountClient::Claude,
            state: "get_claude_auth_state",
            export: "export_claude_account_document",
            import: "import_claude_account_document",
            document: json!({
                "schema": "vela-claude-accounts",
                "version": 1,
                "accounts": [{"name": "Fixture", "payload": claude.to_string(), "profile": profile}],
            }),
            listed: "/accounts/0",
        },
        Kept {
            client: AccountClient::Antigravity,
            state: "get_antigravity_auth_state",
            export: "export_antigravity_account_document",
            import: "import_antigravity_account_document",
            document: json!({
                "schema": "vela-antigravity-accounts",
                "version": 1,
                "accounts": [{"name": "Fixture", "payload": antigravity.to_string()}],
            }),
            listed: "/accounts/0",
        },
        Kept {
            client: AccountClient::Pi,
            state: "get_pi_auth_state",
            export: "export_pi_account_document",
            import: "import_pi_account_document",
            document: json!({
                "schema": "vela-pi-accounts",
                "version": 1,
                "accounts": [{
                    "provider": "openrouter",
                    "name": "Fixture",
                    "credential": {"type": "api_key", "key": LOGIN},
                }],
            }),
            listed: "/groups/0/accounts/0",
        },
    ]
}

/// The tokens of a made-up ChatGPT account, unsigned.
fn chatgpt_tokens() -> Value {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let token = |claims: Value| {
        let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
        format!("e30.{claims}.fixture-signature")
    };
    let auth = "https://api.openai.com/auth";
    let account =
        json!({"chatgpt_account_id": "fixture-workspace", "chatgpt_user_id": "fixture-user"});
    json!({
        "id_token": token(json!({"sub": "fixture-subject", "email": "fixture@example.invalid", auth: account})),
        "access_token": token(json!({"sub": "fixture-subject", "exp": 1_900_000_000, auth: account})),
        "refresh_token": REFRESH,
        "account_id": "fixture-workspace",
    })
}

/// What a target answers to the document of one Codex account.
fn listed(duplicate: bool, error: Value) -> Result<Value> {
    Ok(json!({
        "token": "fixture-token",
        "revision": "fixture-target",
        "rows": [{
            "id": 0,
            "name": "Work",
            "format": "cliproxyapi",
            "identityHint": null,
            "duplicate": duplicate,
            "error": error,
        }],
    }))
}

#[tokio::test]
async fn an_account_comes_to_this_machine_and_leaves_it_as_the_document_of_an_export() {
    for kept in kept() {
        let bench = Bench::new();
        let (_home, runtime) = this_machine();
        let fleet = &bench.fleet;
        fleet.answers(kept.state, Ok(json!({"revision": "fixture-revision"})));
        fleet.answers(kept.export, Ok(kept.document.clone()));
        let taken = json!({"state": {"revision": "fixture-next"}, "added": 1, "skipped": 0});
        fleet.answers(kept.import, Ok(taken));
        let tokyo = bench.add("Tokyo", HOST).await;
        let osaka = bench.add("Osaka", OTHER).await;
        bench.select(&tokyo).await.unwrap();

        // From the selected machine, over the connection it has: the account
        // is asked for against the revision that machine gave.
        let copied = copy(&bench, &runtime, kept.client, &tokyo, "fixture-id", LOCAL).await;
        assert_eq!(copied.unwrap(), Copied::Added, "{}", kept.import);
        assert_eq!(
            fleet.asked(),
            [
                format!("{HOST} {}", kept.state),
                format!("{HOST} {}", kept.export)
            ]
        );
        assert_eq!(
            fleet.own(kept.export),
            json!({"ids": ["fixture-id"], "expectedRevision": "fixture-revision"})
        );
        assert_eq!(fleet.dialed(), [HOST]);
        // Saved once, the same login changes nothing.
        let again = copy(&bench, &runtime, kept.client, &tokyo, "fixture-id", LOCAL).await;
        assert_eq!(again.unwrap(), Copied::Skipped, "{}", kept.import);
        // It was taken in as from a file: under its name, signing nobody in.
        let state = here(&runtime, kept.state, json!({})).await;
        let account = state.pointer(kept.listed).expect(kept.listed);
        assert_eq!(account["name"], "Fixture", "{}", kept.import);
        assert_eq!(account["current"], false, "{}", kept.import);

        // To a machine that is not selected: its revision is read first, and
        // the document goes to it as this machine exports it.
        fleet.forget();
        let id = account["id"].as_str().unwrap();
        let named = json!({"ids": [id], "expectedRevision": state["revision"]});
        let exported = here(&runtime, kept.export, named).await;
        assert!(exported.to_string().contains(LOGIN), "{}", kept.export);
        let copied = copy(&bench, &runtime, kept.client, LOCAL, id, &osaka).await;
        // The window hears what became of the account and nothing of it.
        assert_eq!(
            serde_json::to_value(copied.unwrap()).unwrap(),
            json!("added")
        );
        assert_eq!(
            fleet.asked(),
            [
                format!("{OTHER} {}", kept.state),
                format!("{OTHER} {}", kept.import)
            ]
        );
        assert_eq!(fleet.own(kept.state), json!({}));
        assert_eq!(
            fleet.own(kept.import),
            json!({"document": exported, "expectedRevision": "fixture-revision"})
        );
        // One connection for both requests, ended with the copy.
        assert_eq!(fleet.dialed(), [HOST, OTHER]);
        assert_eq!(fleet.connected().await, [HOST]);
    }
}

#[tokio::test(start_paused = true)]
async fn every_clients_account_goes_between_two_machines_in_the_fewest_requests() {
    let bench = Bench::new();
    let (_home, runtime) = this_machine();
    let fleet = &bench.fleet;
    for kept in kept() {
        fleet.answers(kept.state, Ok(json!({"revision": "fixture-revision"})));
        fleet.answers(kept.export, Ok(json!({"fixture": kept.export})));
        fleet.answers(kept.import, Ok(Value::Null));
    }
    let rows = json!([{"id": "fixture-id", "name": "Work", "error": null}]);
    let exports = json!({"revision": "fixture-revision", "rows": rows});
    fleet.answers("preview_account_export", Ok(exports));
    fleet.answers("export_account_documents", Ok(json!([{"type": "codex"}])));
    fleet.answers("preview_account_documents", listed(false, Value::Null));
    fleet.answers("commit_account_import", Ok(json!({"accounts": []})));
    fleet.answers("cancel_account_exchange", Ok(Value::Null));
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();

    for kept in kept() {
        // What the target says it did with the account is all that is told.
        for (taken, expected) in [
            (
                json!({"added": 1, "updated": 0, "skipped": 0}),
                Copied::Added,
            ),
            (
                json!({"added": 0, "updated": 1, "skipped": 0}),
                Copied::Updated,
            ),
            (json!({"added": 0, "skipped": 1}), Copied::Skipped),
        ] {
            fleet.forget();
            fleet.answers(kept.import, Ok(taken));
            let copied = copy(&bench, &runtime, kept.client, &tokyo, "fixture-id", &osaka).await;
            assert_eq!(copied.unwrap(), expected, "{}", kept.import);
            // The target is asked first, and for the import last.
            assert_eq!(
                fleet.asked(),
                [
                    format!("{OTHER} {}", kept.state),
                    format!("{HOST} {}", kept.state),
                    format!("{HOST} {}", kept.export),
                    format!("{OTHER} {}", kept.import),
                ]
            );
        }
        assert_eq!(
            fleet.own(kept.import),
            json!({"document": {"fixture": kept.export}, "expectedRevision": "fixture-revision"})
        );
    }
    fleet.forget();
    let codex = AccountClient::Codex;
    let copied = copy(&bench, &runtime, codex, &tokyo, "fixture-id", &osaka).await;
    assert_eq!(copied.unwrap(), Copied::Added);
    assert_eq!(
        fleet.asked(),
        [
            format!("{HOST} preview_account_export"),
            format!("{HOST} export_account_documents"),
            format!("{OTHER} preview_account_documents"),
            format!("{OTHER} commit_account_import"),
        ]
    );
    // The selected machine was asked over the connection it has. Each of the
    // ten copies made one to the target, and ended it.
    assert_eq!(fleet.dialed()[0], HOST);
    assert_eq!(fleet.dialed()[1..], [OTHER; 10]);
    assert_eq!(fleet.connected().await, [HOST]);

    // Into the selected machine it is the other way around.
    fleet.forget();
    let kept = &kept()[0];
    let copied = copy(&bench, &runtime, kept.client, &osaka, "fixture-id", &tokyo).await;
    assert_eq!(copied.unwrap(), Copied::Skipped);
    assert_eq!(
        fleet.asked(),
        [
            format!("{HOST} {}", kept.state),
            format!("{OTHER} {}", kept.state),
            format!("{OTHER} {}", kept.export),
            format!("{HOST} {}", kept.import),
        ]
    );
    assert_eq!(fleet.dialed().len(), 12);
    assert_eq!(fleet.connected().await, [HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_target_that_cannot_take_the_account_in_ends_the_copy_before_anything_is_asked() {
    let bench = Bench::new();
    let (_home, runtime) = this_machine();
    // Servers from before the imports: they list their accounts and export
    // them, and take none in.
    bench.fleet.commands.lock().extend([
        "get_claude_auth_state",
        "export_claude_account_document",
        "get_antigravity_auth_state",
        "export_antigravity_account_document",
        "get_pi_auth_state",
        "export_pi_account_document",
        "preview_account_export",
        "export_account_documents",
        "preview_account_documents",
        "cancel_account_exchange",
    ]);
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    let clients = [
        AccountClient::Codex,
        AccountClient::Claude,
        AccountClient::Antigravity,
        AccountClient::Pi,
    ];
    for client in clients {
        // To a machine that is not selected and to the selected one, from
        // another machine and from this one, which has no such account and
        // would say so were it asked.
        for (from, to) in [
            (&*tokyo, &*osaka),
            (LOCAL, &*osaka),
            (&*osaka, &*tokyo),
            (LOCAL, &*tokyo),
        ] {
            let refused = copy(&bench, &runtime, client, from, "fixture-id", to).await;
            let refused = refused.unwrap_err();
            assert_eq!(
                (refused.code.as_str(), refused.message.as_str()),
                (
                    code::UNSUPPORTED,
                    "服务器版本不支持此操作，请升级服务器上的 Vela"
                ),
                "{client:?} {from} {to}"
            );
        }
    }
    // Neither the target heard a request nor the source, whose export would
    // have come next.
    assert!(bench.fleet.asked().is_empty());
    assert_eq!(bench.fleet.connected().await, [HOST]);

    // Nor is the source asked for anything when the target cannot be reached.
    *bench.fleet.down.lock() = vec![OTHER];
    for client in clients {
        let offline = copy(&bench, &runtime, client, &tokyo, "fixture-id", &osaka).await;
        assert_eq!(offline.unwrap_err().code, remote::SSH, "{client:?}");
    }
    assert!(bench.fleet.asked().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_account_is_not_copied_to_the_instance_it_is_on() {
    let bench = Bench::new();
    let (_home, runtime) = this_machine();
    let tokyo = bench.add("Tokyo", HOST).await;
    bench.select(&tokyo).await.unwrap();
    for client in [
        AccountClient::Codex,
        AccountClient::Claude,
        AccountClient::Antigravity,
        AccountClient::Pi,
    ] {
        for instance in [LOCAL, &*tokyo] {
            let refused = copy(&bench, &runtime, client, instance, "fixture-id", instance).await;
            let refused = refused.unwrap_err();
            assert_eq!(
                (refused.code.as_str(), refused.message.as_str()),
                (code::STALE, "请选择另一个实例"),
                "{client:?} {instance}"
            );
        }
    }
    assert!(bench.fleet.asked().is_empty());
    assert_eq!(bench.fleet.dialed(), [HOST]);
}

#[tokio::test]
async fn a_codex_account_of_another_machine_is_saved_here_under_its_name() {
    let bench = Bench::new();
    let (_home, runtime) = this_machine();
    let fleet = &bench.fleet;
    let codex = AccountClient::Codex;
    let rows = json!([
        {"id": "fixture-id", "name": "Work", "error": null},
        {"id": "fixture-key", "name": "Key", "error": "仅支持 ChatGPT/Codex 官方 OAuth 账号"},
    ]);
    let exports = json!({"revision": "fixture-revision", "rows": rows});
    fleet.answers("preview_account_export", Ok(exports));
    // The file CLIProxyAPI reads, which names no account.
    let mut file = chatgpt_tokens();
    file["type"] = json!("codex");
    fleet.answers("export_account_documents", Ok(json!([file])));
    let tokyo = bench.add("Tokyo", HOST).await;
    bench.select(&tokyo).await.unwrap();

    let copied = copy(&bench, &runtime, codex, &tokyo, "fixture-id", LOCAL).await;
    assert_eq!(copied.unwrap(), Copied::Added);
    assert_eq!(
        fleet.asked(),
        [
            format!("{HOST} preview_account_export"),
            format!("{HOST} export_account_documents"),
        ]
    );
    assert_eq!(fleet.own("preview_account_export"), json!({}));
    assert_eq!(
        fleet.own("export_account_documents"),
        json!({"ids": ["fixture-id"], "expectedRevision": "fixture-revision", "format": "cliproxyapi"})
    );
    // Taken in as from a file: under the name it has there, signing nobody in.
    let state = here(&runtime, "get_state", json!({})).await;
    assert_eq!(state["accounts"].as_array().unwrap().len(), 1, "{state}");
    let account = &state["accounts"][0];
    assert_eq!(account["name"], "Work");
    assert_eq!(account["kind"], "chatgpt");
    assert_eq!(account["current"], false);
    assert!(!state.to_string().contains(REFRESH));

    // The next copy finds it saved here and gives it the login again.
    let again = copy(&bench, &runtime, codex, &tokyo, "fixture-id", LOCAL).await;
    assert_eq!(again.unwrap(), Copied::Updated);
    let state = here(&runtime, "get_state", json!({})).await;
    assert_eq!(state["accounts"].as_array().unwrap().len(), 1, "{state}");
    assert_eq!(state["accounts"][0]["id"], account["id"]);
    assert_eq!(state["accounts"][0]["name"], "Work");

    // An account whose line of the export says why it cannot go is not asked
    // for, and neither is one that is not there.
    fleet.forget();
    let refused = copy(&bench, &runtime, codex, &tokyo, "fixture-key", LOCAL).await;
    let refused = refused.unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        (
            code::ACCOUNT_EXCHANGE,
            "仅支持 ChatGPT/Codex 官方 OAuth 账号"
        )
    );
    let unknown = copy(&bench, &runtime, codex, &tokyo, "nobody", LOCAL).await;
    let unknown = unknown.unwrap_err();
    assert_eq!(
        (unknown.code.as_str(), unknown.message.as_str()),
        (code::ACCOUNT, "账号不存在")
    );
    assert_eq!(
        fleet.asked(),
        vec![format!("{HOST} preview_account_export"); 2]
    );
}

#[tokio::test]
async fn a_codex_account_is_listed_on_the_target_then_committed_or_let_go_of() {
    let bench = Bench::new();
    let (home, runtime) = this_machine();
    let fleet = &bench.fleet;
    let codex = AccountClient::Codex;
    let osaka = bench.add("Osaka", OTHER).await;
    // A ChatGPT account, given a name here, and an API key account.
    let login = json!({"auth_mode": "chatgpt", "tokens": chatgpt_tokens()});
    let read = json!({"documents": [login]});
    let preview = here(&runtime, "preview_account_documents", read).await;
    let chosen = json!({
        "token": preview["token"],
        "selected": [{"id": 0, "update": false}],
        "expectedRevision": preview["revision"],
    });
    let state = here(&runtime, "commit_account_import", chosen).await;
    let work = state["accounts"][0]["id"].as_str().unwrap();
    let renamed = json!({"id": work, "name": "Work"});
    here(&runtime, "rename_account", renamed).await;
    let key = json!({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-fixture-key"});
    fs::create_dir_all(home.path().join(".codex")).unwrap();
    fs::write(home.path().join(".codex/auth.json"), key.to_string()).unwrap();
    let state = here(&runtime, "import_current", json!({})).await;
    let accounts = state["accounts"].as_array().unwrap();
    let key = accounts.iter().find(|account| account["kind"] == "apiKey");
    let key = key.expect("an API key account")["id"].as_str().unwrap();

    // New to the target: its document goes there under the name it has here,
    // and what the target listed of it is committed.
    fleet.answers("preview_account_documents", listed(false, Value::Null));
    fleet.answers("commit_account_import", Ok(json!({"accounts": []})));
    fleet.answers("cancel_account_exchange", Ok(Value::Null));
    let copied = copy(&bench, &runtime, codex, LOCAL, work, &osaka).await;
    assert_eq!(
        serde_json::to_value(copied.unwrap()).unwrap(),
        json!("added")
    );
    let both = [
        format!("{OTHER} preview_account_documents"),
        format!("{OTHER} commit_account_import"),
    ];
    assert_eq!(fleet.asked(), both);
    let read = fleet.own("preview_account_documents");
    assert_eq!(read["documents"].as_array().unwrap().len(), 1, "{read}");
    let document = &read["documents"][0];
    assert_eq!(document["type"], "codex");
    assert_eq!(document["name"], "Work");
    assert_eq!(document["refresh_token"], REFRESH);
    assert_eq!(
        fleet.own("commit_account_import"),
        json!({
            "token": "fixture-token",
            "selected": [{"id": 0, "update": false}],
            "expectedRevision": "fixture-target",
        })
    );

    // Saved on the target already: it is told to take this login for it.
    fleet.forget();
    fleet.answers("preview_account_documents", listed(true, Value::Null));
    let copied = copy(&bench, &runtime, codex, LOCAL, work, &osaka).await;
    assert_eq!(copied.unwrap(), Copied::Updated);
    assert_eq!(fleet.asked(), both);
    assert_eq!(
        fleet.own("commit_account_import")["selected"],
        json!([{"id": 0, "update": true}])
    );

    // The target lists it with a reason not to take it: nothing is committed,
    // what the target kept is let go of, and the reason is the error.
    fleet.forget();
    let older = "导入凭据早于账号库版本，已阻止覆盖";
    fleet.answers("preview_account_documents", listed(false, json!(older)));
    let refused = copy(&bench, &runtime, codex, LOCAL, work, &osaka).await;
    let refused = refused.unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        (code::ACCOUNT_EXCHANGE, older)
    );
    assert_eq!(
        fleet.asked(),
        [
            format!("{OTHER} preview_account_documents"),
            format!("{OTHER} cancel_account_exchange"),
        ]
    );
    assert_eq!(
        fleet.own("cancel_account_exchange"),
        json!({"token": "fixture-token"})
    );

    // A commit that fails is not sent again. What the target kept is let go
    // of all the same, and a failure of that does not stand in for the first.
    fleet.forget();
    fleet.answers("preview_account_documents", listed(true, Value::Null));
    let changed = AppError::new(code::CONFLICT, "账号库或凭据已变化，请重新预览后选择");
    fleet.answers("commit_account_import", Err(changed.clone()));
    let lost = AppError::new(code::PROCESS, "fixture: not let go of");
    fleet.answers("cancel_account_exchange", Err(lost));
    let failed = copy(&bench, &runtime, codex, LOCAL, work, &osaka).await;
    let failed = failed.unwrap_err();
    assert_eq!(
        (failed.code.as_str(), failed.message.as_str()),
        (changed.code.as_str(), changed.message.as_str())
    );
    assert_eq!(
        fleet.asked(),
        [
            format!("{OTHER} preview_account_documents"),
            format!("{OTHER} commit_account_import"),
            format!("{OTHER} cancel_account_exchange"),
        ]
    );
    assert_eq!(
        fleet.own("cancel_account_exchange"),
        json!({"token": "fixture-token"})
    );

    // An API key account has no such document, and one that is not there has
    // none either: the target is asked for nothing.
    fleet.forget();
    let refused = copy(&bench, &runtime, codex, LOCAL, key, &osaka).await;
    let refused = refused.unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        (
            code::ACCOUNT_EXCHANGE,
            "仅支持 ChatGPT/Codex 官方 OAuth 账号"
        )
    );
    let unknown = copy(&bench, &runtime, codex, LOCAL, "nobody", &osaka).await;
    let unknown = unknown.unwrap_err();
    assert_eq!(
        (unknown.code.as_str(), unknown.message.as_str()),
        (code::ACCOUNT, "账号不存在")
    );
    assert!(fleet.asked().is_empty());
    // Every copy reached the target by one connection, ended with it.
    assert_eq!(fleet.dialed(), [OTHER; 6]);
    assert!(fleet.connected().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_copy_ends_with_the_targets_connection_and_never_connects_to_it_again() {
    let claude = &kept()[0];
    let codex = ("export_account_documents", "preview_account_documents");
    for (client, export, import) in [
        (AccountClient::Claude, claude.export, claude.import),
        (AccountClient::Codex, codex.0, codex.1),
    ] {
        // The target as the selected machine and as any other.
        for selected in [true, false] {
            let bench = Bench::new();
            let (_home, runtime) = this_machine();
            let fleet = &bench.fleet;
            fleet.answers(claude.state, Ok(json!({"revision": "fixture-revision"})));
            fleet.answers(claude.export, Ok(json!({"fixture": claude.export})));
            fleet.answers(claude.import, Ok(json!({"added": 1})));
            let rows = json!([{"id": "fixture-id", "name": "Work", "error": null}]);
            let exports = json!({"revision": "fixture-revision", "rows": rows});
            fleet.answers("preview_account_export", Ok(exports));
            fleet.answers("export_account_documents", Ok(json!([{"type": "codex"}])));
            fleet.answers("preview_account_documents", listed(false, Value::Null));
            fleet.answers("commit_account_import", Ok(json!({"accounts": []})));
            fleet.answers("cancel_account_exchange", Ok(Value::Null));
            // The target has an alias to fall back on, which another
            // connection could reach.
            let spare = MachineInput {
                fallback_host: Some(SPARE.into()),
                ..input(None, "Tokyo", HOST)
            };
            let saved = bench.service.save(&bench.state().revision, spare).await;
            let tokyo = saved.unwrap().machines[0].id.clone();
            let osaka = bench.add("Osaka", OTHER).await;
            bench
                .select(if selected { &tokyo } else { &osaka })
                .await
                .unwrap();

            // The target's connection ends while the source exports the
            // account, and its first alias with it.
            fleet.cuts.lock().insert(export, HOST);
            let failed = copy(&bench, &runtime, client, &osaka, "fixture-id", &tokyo).await;
            let failed = failed.unwrap_err();
            let case = format!("{client:?} selected {selected}");
            assert_eq!(
                (failed.code.as_str(), failed.message.as_str()),
                (
                    remote::SSH,
                    &*format!("与 {HOST} 的连接已断开：fixture: closed")
                ),
                "{case}"
            );
            // The login went nowhere: the copy neither connected to the
            // target again nor asked it to take it. A selected target is
            // dialed again for the windows a second later, which is after
            // the copy and none of its business.
            let asked = fleet.asked();
            assert_eq!(asked.last(), Some(&format!("{OTHER} {export}")), "{case}");
            assert!(!asked.iter().any(|asked| asked.ends_with(import)), "{case}");
            let dialed = if selected {
                [HOST, OTHER]
            } else {
                [OTHER, HOST]
            };
            assert_eq!(fleet.dialed(), dialed, "{case}");
        }
    }
}

#[tokio::test]
async fn a_codex_account_goes_without_what_else_the_file_it_came_in_by_had() {
    let bench = Bench::new();
    let (home, runtime) = this_machine();
    let fleet = &bench.fleet;
    let rows = json!([{"id": "fixture-id", "name": "Work", "error": null}]);
    let exports = json!({"revision": "fixture-revision", "rows": rows});
    fleet.answers("preview_account_export", Ok(exports));
    // The export of an account taken in from a CLIProxyAPI file, which kept
    // what else that file had, a proxy's login among it.
    let mut file = chatgpt_tokens();
    for (key, value) in [
        ("type", json!("codex")),
        ("expired", json!("2030-03-17T17:46:40Z")),
        ("last_refresh", json!("2026-01-01T00:00:00Z")),
        ("email", json!("fixture@example.invalid")),
        ("plan_type", json!("plus")),
        (
            "proxy_url",
            json!("socks5://fixture:fixture-proxy-secret@proxy.example.invalid:1080"),
        ),
        ("prefix", json!("fixture-team")),
        ("priority", json!(3)),
    ] {
        file[key] = value;
    }
    fleet.answers("export_account_documents", Ok(json!([file])));
    let tokyo = bench.add("Tokyo", HOST).await;

    let codex = AccountClient::Codex;
    let copied = copy(&bench, &runtime, codex, &tokyo, "fixture-id", LOCAL).await;
    assert_eq!(copied.unwrap(), Copied::Added);
    // Saved here with its login and what CLIProxyAPI is told of it, under
    // its name, and with nothing else of that file.
    let saved = fs::read(home.path().join(".vela/accounts.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    let account = &saved["profiles"][0]["exchange"]["cliproxyapi"]["account"];
    let mut keys: Vec<&str> = account
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "access_token",
            "account_id",
            "email",
            "expired",
            "id_token",
            "last_refresh",
            "name",
            "plan_type",
            "refresh_token",
            "type",
        ]
    );
    assert_eq!(account["refresh_token"], REFRESH);
    assert_eq!(account["name"], "Work");
    assert!(!saved.to_string().contains("fixture-proxy-secret"));
}

#[tokio::test(start_paused = true)]
async fn a_call_reconnects_an_offline_server_and_learns_its_commands_again() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    bench.select(&id).await.unwrap();
    bench.seen.take();
    bench.fleet.cut(HOST).await;
    tokio::time::sleep(GRACE).await;
    settle().await;
    assert_eq!(
        bench.seen.take(),
        [format!("{id} connecting"), format!("{id} offline")]
    );
    let dialed = bench.fleet.dialed().len();

    // Still down: the call fails, and the state already says why.
    let error = bench
        .service
        .call(&id, "get_state", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, remote::SSH);
    assert_eq!(bench.state().connection.error, Some(error.message));
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.dialed().len(), dialed + 1);

    // Back, and upgraded meanwhile.
    *bench.fleet.down.lock() = Vec::new();
    *bench.fleet.commands.lock() = vec!["refuse", "start_gateway"];
    // Unsupported since this connection, so connected but not sent.
    let error = bench.service.call(&id, "get_state", json!({})).await;
    assert_eq!(error.unwrap_err().code, code::UNSUPPORTED);
    assert_eq!(bench.seen.take(), [format!("{id} connected")]);
    assert_eq!(bench.state().connection.unsupported, ["get_state"]);
    let answer = bench.service.call(&id, "start_gateway", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(HOST));
    assert_eq!(bench.fleet.asked(), [format!("{HOST} start_gateway")]);
    assert_eq!(bench.fleet.dialed().len(), dialed + 2);
}

#[tokio::test(start_paused = true)]
async fn a_servers_event_goes_out_under_its_machine() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench
        .fleet
        .event("gateway-state", json!({"running": true}))
        .await;
    settle().await;
    assert_eq!(
        *bench.seen.events.lock(),
        [json!({"instance": tokyo, "event": "gateway-state", "payload": {"running": true}})]
    );

    bench.select(&osaka).await.unwrap();
    bench.fleet.event("switch-state", json!(null)).await;
    settle().await;
    assert_eq!(bench.seen.events.lock().len(), 2);
    assert_eq!(
        bench.seen.events.lock()[1],
        json!({"instance": osaka, "event": "switch-state", "payload": null})
    );
}

/// Whoever hears a server's event may ask the service about it.
#[derive(Default)]
struct Asks {
    service: std::sync::OnceLock<Weak<Service>>,
    /// Whether the service was free to be asked, of each event.
    free: Mutex<Vec<bool>>,
}

impl Sink for Asks {
    fn state(&self, _: &InstanceState) {}
    fn remote(&self, _: &RemoteEvent<'_>) {
        let service = self.service.get().unwrap().upgrade().unwrap();
        let free = service.inner.try_lock().is_some();
        self.free.lock().push(free);
    }
    fn journal(&self, _: Record) {}
}

#[tokio::test(start_paused = true)]
async fn a_servers_event_is_told_with_the_service_free_to_be_asked() {
    let folder = tempdir().unwrap();
    let (fleet, sink) = (Fleet::new(), Arc::new(Asks::default()));
    let service = Service::new(
        folder.path().to_path_buf(),
        COMMANDS,
        fleet.dialer(),
        sink.clone(),
    );
    sink.service.set(Arc::downgrade(&service)).unwrap();
    let revision = service.state().unwrap().revision;
    let added = service.save(&revision, input(None, "Tokyo", HOST)).await;
    let added = added.unwrap();
    let id = &added.machines[0].id;
    service.select(&added.revision, id).await.unwrap();
    fleet.event("switch-notice", json!("fixture")).await;
    settle().await;
    assert_eq!(*sink.free.lock(), [true]);
}

#[tokio::test(start_paused = true)]
async fn switching_back_to_a_server_takes_up_its_parked_connection() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();
    // Tokyo's connection stays open while Osaka is selected.
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);
    bench.seen.take();

    let back = bench.select(&tokyo).await.unwrap();
    assert_eq!(back.active, tokyo);
    assert_eq!(back.connection.status, Status::Connected);
    assert_eq!(bench.on_disk()["active"], json!(tokyo));
    assert_eq!(bench.seen.take(), [format!("{tokyo} connected")]);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
    let answer = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(HOST));
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);
}

#[tokio::test(start_paused = true)]
async fn switching_back_from_this_machine_takes_up_the_parked_connection() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    bench.select(&tokyo).await.unwrap();

    let local = bench.select(LOCAL).await.unwrap();
    assert_eq!(local.connection.status, Status::Local);
    assert_eq!(bench.state().connection.status, Status::Local);
    assert_eq!(bench.fleet.connected().await, [HOST]);
    let error = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(error.unwrap_err().code, code::STALE);

    let back = bench.select(&tokyo).await.unwrap();
    assert_eq!(back.connection.status, Status::Connected);
    assert_eq!(back.connection.unsupported, ["start_gateway"]);
    assert_eq!(bench.fleet.dialed(), [HOST]);
    let answer = bench.service.call(&tokyo, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(HOST));
}

#[tokio::test(start_paused = true)]
async fn a_parked_server_is_heard_again_only_once_it_is_selected_again() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();
    bench.seen.take();

    bench.fleet.event_on(HOST, "gateway-state", json!(1)).await;
    settle().await;
    assert!(bench.seen.events.lock().is_empty());
    assert!(bench.seen.take().is_empty());

    bench.select(&tokyo).await.unwrap();
    bench.fleet.event_on(HOST, "gateway-state", json!(2)).await;
    bench.fleet.event_on(OTHER, "gateway-state", json!(3)).await;
    settle().await;
    assert_eq!(
        *bench.seen.events.lock(),
        [json!({"instance": tokyo, "event": "gateway-state", "payload": 2})]
    );
}

#[tokio::test(start_paused = true)]
async fn a_parked_connection_ends_after_the_parking_time() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();
    bench.seen.take();

    tokio::time::advance(PARKED_FOR - Duration::from_secs(1)).await;
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(bench.fleet.connected().await, [OTHER]);
    // Quietly: the windows still show Osaka connected.
    assert!(bench.seen.take().is_empty());

    // Switching back now connects again.
    let back = bench.select(&tokyo).await.unwrap();
    assert_eq!(back.connection.status, Status::Connected);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER, HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_connection_parked_again_gets_the_whole_parking_time_again() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();

    tokio::time::advance(Duration::from_secs(10 * 60)).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();
    // The first park's time is up, the second's is not.
    tokio::time::advance(Duration::from_secs(5 * 60)).await;
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);
    tokio::time::advance(Duration::from_secs(10 * 60)).await;
    assert_eq!(bench.fleet.connected().await, [OTHER]);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
}

#[tokio::test(start_paused = true)]
async fn a_parked_connection_ends_with_a_new_address_or_its_machine() {
    let bench = Bench::new();
    let moved = "new.example.invalid";
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();

    // A new name is not a new address.
    let revision = bench.state().revision;
    let renamed = input(Some(&tokyo), "Tokyo 2", HOST);
    bench.service.save(&revision, renamed).await.unwrap();
    assert_eq!(bench.fleet.connected().await, [HOST, OTHER]);

    let revision = bench.state().revision;
    let changed = input(Some(&tokyo), "Tokyo 2", moved);
    bench.service.save(&revision, changed).await.unwrap();
    assert_eq!(bench.fleet.connected().await, [OTHER]);
    // Switching back goes to the new address.
    let back = bench.select(&tokyo).await.unwrap();
    assert_eq!(back.connection.status, Status::Connected);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER, moved]);
    assert_eq!(bench.fleet.connected().await, [OTHER, moved]);

    // Osaka, parked now, goes with its machine.
    let revision = bench.state().revision;
    bench.service.delete(&revision, &osaka).await.unwrap();
    assert_eq!(bench.fleet.connected().await, [moved]);

    // And the selected machine with its own.
    let revision = bench.state().revision;
    let state = bench.service.delete(&revision, &tokyo).await.unwrap();
    assert_eq!(state.active, LOCAL);
    assert!(bench.fleet.connected().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn testing_an_address_leaves_the_selection_alone() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let selected = bench.select(&id).await.unwrap();
    bench.seen.take();

    let target = |host: &str, fallback: Option<&str>| Target {
        host: host.into(),
        fallback: fallback.map(Into::into),
        runs: Program::ServerWithSudo,
    };
    let tested = bench.service.test(target(OTHER, None)).await.unwrap();
    assert_eq!(
        serde_json::to_value(&tested).unwrap(),
        json!({"version": "0.65.0"})
    );
    assert_eq!(
        bench.fleet.dialed.lock()[1],
        (OTHER.to_string(), Program::ServerWithSudo)
    );
    // Only the selected server's connection is left.
    assert_eq!(bench.fleet.connected().await, [HOST]);

    *bench.fleet.down.lock() = vec![OTHER];
    let error = bench.service.test(target(OTHER, None)).await.unwrap_err();
    assert_eq!(error.code, remote::SSH);
    bench
        .service
        .test(target(OTHER, Some(SPARE)))
        .await
        .unwrap();
    let error = bench.service.test(target("host;id", None)).await;
    assert_eq!(error.unwrap_err().code, remote::SSH);

    assert_eq!(bench.state(), selected);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.connected().await, [HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_start_with_a_server_selected_connects_in_the_background() {
    let folder = tempdir().unwrap();
    let content = json!({"active": "m1", "machines": [machine("m1", HOST)]});
    stored(folder.path(), &content);
    let bench = Bench::over(folder);
    bench.service.start();
    let state = bench.state();
    assert_eq!(brief(&state), "m1 connecting");
    assert_eq!(state.connection, Connection::new(Status::Connecting));
    assert_eq!(
        state.revision,
        storage::digest(&fs::read(bench.file()).unwrap())
    );

    settle().await;
    assert_eq!(bench.seen.take(), ["m1 connecting", "m1 connected"]);
    assert_eq!(bench.state().connection.version.as_deref(), Some("0.65.0"));
    let answer = bench.service.call("m1", "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(HOST));
    assert_eq!(bench.fleet.dialed(), [HOST]);
    assert_eq!(bench.on_disk(), content);
}

#[tokio::test(start_paused = true)]
async fn a_start_that_cannot_reach_the_selected_server_keeps_it_selected() {
    let folder = tempdir().unwrap();
    let content = json!({"active": "m1", "machines": [machine("m1", HOST)]});
    stored(folder.path(), &content);
    let bench = Bench::over(folder);
    *bench.fleet.down.lock() = vec![HOST];
    bench.service.start();
    settle().await;
    assert_eq!(bench.seen.take(), ["m1 connecting", "m1 offline"]);
    let state = bench.state();
    assert_eq!(state.active, "m1");
    assert_eq!(
        state.connection.error.as_deref(),
        Some(&*format!("无法连接 {HOST}：fixture"))
    );
    assert_eq!(bench.on_disk(), content);

    // The retry is the same selection again.
    *bench.fleet.down.lock() = Vec::new();
    let retried = bench.select("m1").await.unwrap();
    assert_eq!(retried.connection.status, Status::Connected);
    assert_eq!(bench.seen.take(), ["m1 connecting", "m1 connected"]);
}

#[tokio::test(start_paused = true)]
async fn a_silent_server_at_start_is_offline_after_the_handshake_wait() {
    let folder = tempdir().unwrap();
    stored(
        folder.path(),
        &json!({"active": "m1", "machines": [machine("m1", HOST)]}),
    );
    let bench = Bench::over(folder);
    // A connection nobody serves.
    let held = Arc::new(Mutex::new(Vec::new()));
    let service = Service::new(
        bench.folder.path().to_path_buf(),
        COMMANDS,
        {
            let held = held.clone();
            Arc::new(move |_: &str, _: Program| {
                let (near, far) = tokio::io::duplex(1024);
                held.lock().push(far);
                let (reader, writer) = tokio::io::split(near);
                Ok(Transport {
                    reader: Box::new(reader),
                    writer: Box::new(writer),
                    ended: Box::pin(std::future::pending()),
                })
            })
        },
        bench.seen.clone(),
    );
    service.start();
    settle().await;
    assert_eq!(bench.seen.take(), ["m1 connecting"]);
    tokio::time::sleep(Duration::from_secs(16)).await;
    assert_eq!(bench.seen.take(), ["m1 offline"]);
    assert_eq!(service.state().unwrap().active, "m1");
}

#[tokio::test(start_paused = true)]
async fn a_damaged_file_is_an_error_until_it_is_repaired() {
    for content in [
        "{not json",
        "[]",
        r#"{"active": "local"}"#,
        r#"{"active": "local", "machines": [{"id": "m1"}]}"#,
        // Selects a machine the list does not have.
        r#"{"active": "m1", "machines": []}"#,
    ] {
        let folder = tempdir().unwrap();
        fs::write(folder.path().join(FILE), content).unwrap();
        let bench = Bench::over(folder);
        bench.service.start();
        let outcomes = [
            bench.service.state().map(|_| ()),
            bench
                .service
                .save("missing", input(None, "Tokyo", HOST))
                .await
                .map(|_| ()),
            bench.service.delete("missing", "m1").await.map(|_| ()),
            bench.service.select("missing", LOCAL).await.map(|_| ()),
            bench
                .service
                .call("m1", "get_state", json!({}))
                .await
                .map(|_| ()),
        ];
        for outcome in outcomes {
            let error = outcome.unwrap_err();
            assert_eq!(error.code, code::SETTINGS, "{content}");
            assert!(error.message.contains("instances.json"), "{error}");
        }
        assert_eq!(fs::read_to_string(bench.file()).unwrap(), content);
        assert!(bench.seen.take().is_empty());
        assert!(bench.fleet.dialed().is_empty());

        // Repaired by hand, it is read by the next command.
        stored(
            bench.folder.path(),
            &json!({"active": "local", "machines": [machine("m1", HOST)]}),
        );
        assert_eq!(bench.state().machines[0].ssh_host, HOST);
        assert_eq!(bench.seen.take(), ["local local"]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_reconnected_server_is_asked_again_what_it_answers_and_a_newer_protocol_is_told_apart() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let start = || bench.service.call(&id, "start_gateway", json!({}));
    bench.select(&id).await.unwrap();
    // Connected old server lacks `start_gateway`.
    assert_eq!(start().await.unwrap_err().code, code::UNSUPPORTED);
    assert_eq!(bench.fleet.dialed().len(), 1);

    // Server disconnects and is upgraded to support `start_gateway`.
    bench.fleet.hang_up();
    settle().await;
    *bench.fleet.commands.lock() = vec!["get_state", "refuse", "start_gateway"];
    // It is dialed, and refused nothing for the list of before.
    let answer = start().await.unwrap();
    assert_eq!(answer["host"], json!(HOST));
    assert_eq!(bench.fleet.dialed().len(), 2);

    // Disconnect again; remote protocol becomes newer than local.
    bench.fleet.hang_up();
    settle().await;
    *bench.fleet.protocol.lock() = wire::PROTOCOL + 1;
    let err = start().await.unwrap_err();
    assert_eq!(err.code, code::UNSUPPORTED);
    assert!(err.message.contains("请升级本机的 Vela"), "{err}");
}

#[tokio::test]
async fn call_on_channel_rejects_stale_channel_after_same_id_host_change() {
    let bench = Bench::new();
    let added = bench
        .service
        .save(
            &bench.service.state().unwrap().revision,
            input(None, "Prod", HOST),
        )
        .await
        .unwrap();
    let id = added.machines[0].id.clone();
    let connected = bench.service.select(&added.revision, &id).await.unwrap();
    let (ch1, first) = bench
        .service
        .call_on_channel(&id, None, "get_state", json!({}))
        .await
        .unwrap();
    assert_eq!(first["host"], json!(HOST));
    assert_eq!(bench.service.active_channel(&id), Some(ch1));

    // Edit the active server's SSH host in place (same ID).
    bench
        .service
        .save(&connected.revision, input(Some(&id), "Prod", "other-host"))
        .await
        .unwrap();
    let ch2 = bench.service.active_channel(&id).unwrap();
    assert_ne!(ch1, ch2);

    // Stage-2 calls bound to ch1 must fail with STALE without ever dialing the new host.
    let dialed_before = bench.fleet.dialed().len();
    let err = bench
        .service
        .call_on_channel(&id, Some(ch1), "get_state", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.code, code::STALE);
    assert_eq!(bench.fleet.dialed().len(), dialed_before);
}

/// An app and its servers that know `read_config`, which only reads, and
/// `save_config`, which does not, with Tokyo selected.
async fn reading() -> (Bench, String) {
    let bench = Bench::knowing(tempdir().unwrap(), &["read_config", "save_config"]);
    *bench.fleet.commands.lock() = vec!["read_config", "save_config"];
    let id = bench.add("Tokyo", HOST).await;
    bench.select(&id).await.unwrap();
    bench.seen.take();
    (bench, id)
}

#[tokio::test(start_paused = true)]
async fn what_only_reads_is_sent_once_more_when_its_connection_ended_before_the_answer() {
    let (bench, id) = reading().await;
    let started = tokio::time::Instant::now();
    let args = json!({"client": "codex"});

    bench.fleet.drops.lock().insert("read_config", 1);
    let answer = bench.service.call(&id, "read_config", args.clone()).await;
    assert_eq!(answer.unwrap(), json!({"host": HOST, "args": args}));
    let twice = [format!("{HOST} read_config"), format!("{HOST} read_config")];
    assert_eq!(bench.fleet.asked(), twice);
    // Over the connection of the dial that follows the loss, not one of
    // its own.
    assert_eq!(started.elapsed(), Duration::from_secs(REDIAL[0]));
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
    assert_eq!(
        bench.seen.take(),
        [format!("{id} connecting"), format!("{id} connected")]
    );

    // Once more and no third time: the second end is the answer.
    bench.fleet.forget();
    bench.fleet.drops.lock().insert("read_config", 2);
    let error = bench.service.call(&id, "read_config", args).await;
    let error = error.unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.message.as_str()),
        (
            remote::SSH,
            &*format!("与 {HOST} 的连接已断开：fixture: closed")
        )
    );
    assert_eq!(bench.fleet.asked(), twice);
    tokio::time::sleep(GRACE).await;
    settle().await;
    assert_eq!(bench.fleet.asked(), twice);
    assert_eq!(bench.state().connection.status, Status::Connected);
}

#[tokio::test(start_paused = true)]
async fn what_writes_or_is_asked_by_the_apps_own_rust_is_sent_once() {
    let (bench, id) = reading().await;
    let lost = format!("与 {HOST} 的连接已断开：fixture: closed");

    bench.fleet.drops.lock().insert("save_config", 1);
    let error = bench.service.call(&id, "save_config", json!({})).await;
    assert_eq!(error.unwrap_err().message, lost);
    // Not after the server is back either.
    tokio::time::sleep(GRACE).await;
    settle().await;
    assert_eq!(bench.state().connection.status, Status::Connected);
    assert_eq!(bench.fleet.asked(), [format!("{HOST} save_config")]);

    // A command that only reads, asked as the app's own.
    bench.fleet.forget();
    bench.fleet.drops.lock().insert("read_config", 1);
    let error = bench.service.ask(&id, "read_config", json!({})).await;
    assert_eq!(error.unwrap_err().message, lost);
    tokio::time::sleep(GRACE).await;
    settle().await;
    assert_eq!(bench.fleet.asked(), [format!("{HOST} read_config")]);

    // And one held for several: it ends with the connection it was held on.
    bench.fleet.forget();
    let reached = bench.service.reach(&id, &["read_config"]).await.unwrap();
    bench.fleet.drops.lock().insert("read_config", 1);
    let error = reached.ask("read_config", json!({})).await;
    assert_eq!(error.unwrap_err().message, lost);
    tokio::time::sleep(GRACE).await;
    settle().await;
    assert_eq!(bench.state().connection.status, Status::Connected);
    let error = reached.ask("read_config", json!({})).await;
    assert_eq!(error.unwrap_err().message, lost);
    assert_eq!(bench.fleet.asked(), [format!("{HOST} read_config")]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_again_to_a_server_that_no_longer_lists_it_or_is_not_back() {
    let (bench, id) = reading().await;
    let once = [format!("{HOST} read_config")];

    // The server comes back as one that does not answer the command.
    *bench.fleet.commands.lock() = vec!["save_config"];
    bench.fleet.drops.lock().insert("read_config", 1);
    let error = bench.service.call(&id, "read_config", json!({})).await;
    assert_eq!(error.unwrap_err().code, code::UNSUPPORTED);
    assert_eq!(bench.fleet.asked(), once);
    assert_eq!(bench.state().connection.unsupported, ["read_config"]);

    // It does again, and then stays away past the grace.
    *bench.fleet.commands.lock() = vec!["read_config", "save_config"];
    bench.fleet.hang_up();
    tokio::time::sleep(Duration::from_secs(REDIAL[0])).await;
    settle().await;
    assert!(bench.state().connection.unsupported.is_empty());
    bench.fleet.forget();
    bench.fleet.cuts.lock().insert("read_config", HOST);
    let started = tokio::time::Instant::now();
    let error = bench.service.call(&id, "read_config", json!({})).await;
    let error = error.unwrap_err();
    assert_eq!(
        error.message,
        format!("与 {HOST} 的连接已断开：fixture: closed")
    );
    // The call waited for the server as long as the windows do.
    assert_eq!(started.elapsed(), GRACE);
    // Not when it is back later either. The fleet notes nothing of a
    // request it cuts the connection for, so whatever it notes was sent
    // after that.
    bench.fleet.cuts.lock().clear();
    *bench.fleet.down.lock() = Vec::new();
    tokio::time::sleep(GRACE * 6).await;
    settle().await;
    assert_eq!(bench.state().connection.status, Status::Connected);
    assert!(bench.fleet.asked().is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_again_once_another_instance_is_selected() {
    let (bench, tokyo) = reading().await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.fleet.drops.lock().insert("read_config", 1);
    let (error, selected) = tokio::join!(
        bench.service.call(&tokyo, "read_config", json!({})),
        async {
            settle().await;
            bench.select(&osaka).await
        }
    );
    assert_eq!(selected.unwrap().active, osaka);
    assert_eq!(error.unwrap_err().code, remote::SSH);
    tokio::time::sleep(GRACE * 6).await;
    settle().await;
    assert_eq!(bench.fleet.asked(), [format!("{HOST} read_config")]);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
}

#[tokio::test(start_paused = true)]
async fn a_server_switched_away_from_or_removed_is_dialed_no_more() {
    // Switched away from while it is dialed again.
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.fleet.cut(HOST).await;
    bench.seen.take();
    bench.select(&osaka).await.unwrap();
    assert_eq!(bench.seen.take(), [format!("{osaka} connected")]);
    // A channel without a connection is not kept for later.
    assert!(bench.service.inner.lock().parked.is_empty());
    *bench.fleet.down.lock() = Vec::new();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.fleet.connected().await, [OTHER]);
    // Selecting it again is a dial of its own.
    bench.select(&tokyo).await.unwrap();
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER, HOST]);

    // To this machine.
    bench.fleet.cut(HOST).await;
    bench.select(LOCAL).await.unwrap();
    bench.seen.take();
    *bench.fleet.down.lock() = Vec::new();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), 3);
    assert!(bench.seen.take().is_empty());

    // Removed.
    bench.select(&tokyo).await.unwrap();
    bench.fleet.cut(HOST).await;
    bench.seen.take();
    let revision = bench.state().revision;
    bench.service.delete(&revision, &tokyo).await.unwrap();
    assert_eq!(bench.seen.take(), ["local local"]);
    *bench.fleet.down.lock() = Vec::new();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), 4);
    assert!(bench.seen.take().is_empty());

    // Moved to another address.
    let osaka_state = bench.select(&osaka).await.unwrap();
    bench.fleet.hang_up();
    settle().await;
    let moved = input(Some(&osaka), "Osaka", SPARE);
    bench
        .service
        .save(&osaka_state.revision, moved)
        .await
        .unwrap();
    bench.seen.take();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), 4);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.state().connection.status, Status::Offline);
}

#[tokio::test(start_paused = true)]
async fn a_dial_under_way_for_a_server_switched_away_from_comes_to_nothing() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.fleet.hang_up();
    settle().await;
    // Tokyo takes its time to answer the dial that follows.
    let slow = Duration::from_secs(5);
    bench.fleet.slow.lock().insert(HOST, slow);
    tokio::time::sleep(Duration::from_secs(REDIAL[0] + 1)).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
    assert_eq!(bench.fleet.connected().await, [HOST]);
    bench.seen.take();

    // Meanwhile Osaka is selected, and then this machine.
    bench.select(&osaka).await.unwrap();
    assert_eq!(bench.seen.take(), [format!("{osaka} connected")]);
    tokio::time::sleep(slow).await;
    settle().await;
    // Tokyo answered by now: its connection is ended and nobody heard of it.
    assert_eq!(bench.fleet.connected().await, [OTHER]);
    assert!(bench.seen.take().is_empty());
    assert_eq!(bench.state().active, osaka);
    assert_eq!(bench.state().connection.status, Status::Connected);
    let answer = bench.service.call(&osaka, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(OTHER));
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST, OTHER]);
    assert!(bench.seen.take().is_empty());

    // The same with the server selected again at once: its new channel
    // dials for itself and takes nothing of the old one's.
    bench.select(&tokyo).await.unwrap();
    bench.fleet.hang_up();
    settle().await;
    tokio::time::sleep(Duration::from_secs(REDIAL[0] + 1)).await;
    settle().await;
    let dialed = bench.fleet.dialed().len();
    bench.select(LOCAL).await.unwrap();
    bench.fleet.slow.lock().clear();
    bench.seen.take();
    let again = bench.select(&tokyo).await.unwrap();
    assert_eq!(again.connection.status, Status::Connected);
    assert_eq!(bench.fleet.dialed().len(), dialed + 1);
    tokio::time::sleep(slow).await;
    settle().await;
    assert_eq!(bench.fleet.connected().await, [HOST]);
    assert_eq!(bench.seen.take(), [format!("{tokyo} connected")]);
    assert_eq!(bench.state(), again);
}

#[tokio::test(start_paused = true)]
async fn a_parked_connection_that_ends_is_let_go_and_not_dialed_again() {
    let bench = Bench::new();
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    bench.select(&osaka).await.unwrap();
    assert_eq!(bench.service.inner.lock().parked.len(), 1);
    bench.seen.take();

    bench.fleet.cut(HOST).await;
    *bench.fleet.down.lock() = Vec::new();
    assert!(bench.service.inner.lock().parked.is_empty());
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER]);
    // Quietly: the windows still show Osaka connected.
    assert!(bench.seen.take().is_empty());
    assert!(bench.seen.told().is_empty());
    assert_eq!(bench.state().connection.status, Status::Connected);

    // Switching back connects anew.
    let back = bench.select(&tokyo).await.unwrap();
    assert_eq!(back.connection.status, Status::Connected);
    assert_eq!(bench.fleet.dialed(), [HOST, OTHER, HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_goes_silent_is_given_up_and_reached_by_its_other_alias() {
    let bench = Bench::new();
    let spare = MachineInput {
        fallback_host: Some(SPARE.into()),
        ..input(None, "Tokyo", HOST)
    };
    let saved = bench.service.save(&bench.state().revision, spare).await;
    let id = saved.unwrap().machines[0].id.clone();
    let selected = bench.select(&id).await.unwrap();
    assert_eq!(bench.fleet.dialed(), [HOST]);
    bench.seen.take();

    // A connection that answers stays, however long nothing is asked of it.
    tokio::time::sleep(Duration::from_secs(600)).await;
    settle().await;
    assert_eq!(bench.fleet.connected().await, [HOST]);
    assert!(bench.seen.take().is_empty());

    // The first alias takes everything from now on and answers nothing.
    let silenced = tokio::time::Instant::now();
    bench.fleet.silent.lock().push(HOST);
    let mut states = Vec::new();
    while states.len() < 2 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        settle().await;
        let secs = silenced.elapsed().as_secs();
        states.extend(bench.seen.take().into_iter().map(|state| (secs, state)));
        assert!(secs < 60, "{states:?}");
    }
    // Asked for a sign of life within five seconds, given up ten later,
    // dialed again a second after that, and reached by the other alias the
    // two seconds later that the first is given to answer.
    let (lost, back) = (states[0].0, states[1].0);
    assert!((10..=15).contains(&lost), "{states:?}");
    assert_eq!(back, lost + 3, "{states:?}");
    assert_eq!(
        [&states[0].1, &states[1].1],
        [&format!("{id} connecting"), &format!("{id} connected")]
    );
    assert_eq!(bench.state(), selected);
    assert_eq!(bench.fleet.dialed(), [HOST, HOST, SPARE]);
    assert_eq!(bench.fleet.connected().await, [SPARE]);
    assert_eq!(
        bench.seen.told(),
        [
            format!("warning reconnecting 0 Tokyo：与 {HOST} 的连接已断开：10 秒内没有任何应答"),
            format!(
                "info reconnecting 1 Tokyo：已重新连接：经备用别名 {SPARE} 握手 0 毫秒，\
                 自动重连失败 0 次，中断 3 秒"
            ),
        ]
    );
    let answer = bench.service.call(&id, "get_state", json!({})).await;
    assert_eq!(answer.unwrap()["host"], json!(SPARE));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_refuses_the_app_is_not_dialed_again() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    bench.select(&id).await.unwrap();
    bench.seen.take();

    // It comes back speaking a protocol this app does not.
    *bench.fleet.protocol.lock() = wire::PROTOCOL + 1;
    bench.fleet.hang_up();
    settle().await;
    assert_eq!(bench.seen.take(), [format!("{id} connecting")]);
    tokio::time::sleep(Duration::from_secs(REDIAL[0])).await;
    settle().await;
    // Offline at once, with what the server's answer means.
    assert_eq!(bench.seen.take(), [format!("{id} offline")]);
    let error = bench.state().connection.error.unwrap();
    assert!(error.contains("请升级本机的 Vela"), "{error}");
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
    assert!(bench.seen.take().is_empty());
    let told = bench.seen.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told[1].starts_with("error stopped 1 Tokyo：已停止自动重连："),
        "{told:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_refusal_that_a_retry_or_a_command_meets_first_ends_the_dialing_too() {
    // Who dials the server before the first dial that follows the loss: the
    // user's retry, a command of a window, or the app's own Rust.
    for asked in ["retry", "command", "reach"] {
        let bench = Bench::new();
        let id = bench.add("Tokyo", HOST).await;
        bench.select(&id).await.unwrap();
        bench.seen.take();
        let dial = || async {
            match asked {
                "retry" => bench.select(&id).await.map(drop),
                "command" => {
                    let answer = bench.service.call(&id, "get_state", json!({})).await;
                    answer.map(drop)
                }
                _ => bench.service.reach(&id, &["get_state"]).await.map(drop),
            }
        };

        // It comes back speaking a protocol this app does not.
        *bench.fleet.protocol.lock() = wire::PROTOCOL + 1;
        bench.fleet.hang_up();
        settle().await;
        assert_eq!(bench.seen.take(), [format!("{id} connecting")], "{asked}");
        let error = dial().await.unwrap_err();
        assert_eq!(error.code, code::UNSUPPORTED, "{asked}");
        assert!(error.message.contains("请升级本机的 Vela"), "{asked}");
        // Offline at once, well within the grace, with what the answer means.
        assert_eq!(bench.seen.take(), [format!("{id} offline")], "{asked}");
        let refused = Some(error.message.clone());
        assert_eq!(bench.state().connection.error, refused, "{asked}");
        assert_eq!(bench.fleet.dialed(), [HOST, HOST], "{asked}");

        // That ended the outage: no dial follows, and the journal has it once.
        tokio::time::sleep(GRACE * 12).await;
        settle().await;
        assert_eq!(bench.fleet.dialed(), [HOST, HOST], "{asked}");
        assert!(bench.seen.take().is_empty(), "{asked}");
        let told = bench.seen.told();
        assert_eq!(told.len(), 2, "{asked} {told:?}");
        let stopped = format!("error stopped 0 Tokyo：已停止自动重连：{}", error.message);
        assert_eq!(told[1], stopped, "{asked}");

        // Refused again, there is no dialing left to end and nothing to tell.
        assert_eq!(dial().await.unwrap_err().code, code::UNSUPPORTED, "{asked}");
        assert_eq!(bench.fleet.dialed().len(), 3, "{asked}");
        assert!(bench.seen.told().is_empty(), "{asked}");
        assert_eq!(bench.state().connection.status, Status::Offline, "{asked}");
        tokio::time::sleep(GRACE * 12).await;
        settle().await;
        assert_eq!(bench.fleet.dialed().len(), 3, "{asked}");
        assert_eq!(*bench.seen.refused.lock(), [id.as_str()], "{asked}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_met_while_the_dials_fail_tells_how_many_did() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    bench.select(&id).await.unwrap();
    bench.fleet.cut(HOST).await;
    // Two dials have failed by now, and the windows still wait.
    tokio::time::sleep(Duration::from_secs(REDIAL[0] + REDIAL[1])).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), 3);
    bench.seen.take();

    *bench.fleet.down.lock() = Vec::new();
    *bench.fleet.protocol.lock() = wire::PROTOCOL + 1;
    let error = bench.service.call(&id, "get_state", json!({})).await;
    let error = error.unwrap_err();
    assert_eq!(bench.seen.take(), [format!("{id} offline")]);
    assert_eq!(bench.state().connection.error, Some(error.message.clone()));
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), 4);
    assert!(bench.seen.take().is_empty());
    let told = bench.seen.told();
    assert_eq!(told.len(), 3, "{told:?}");
    assert_eq!(
        told[2],
        format!("error stopped 2 Tokyo：已停止自动重连：{}", error.message)
    );
}

#[tokio::test(start_paused = true)]
async fn the_selected_server_is_asked_what_was_missed_over_the_windows_own_connection() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    let since = notice::Since {
        run: Some("fixture-run".into()),
        seq: 3,
    };
    let asked = bench.service.missed_notices(&id, &since).await;
    assert_eq!(asked.unwrap_err().code, code::STALE);
    bench.select(&id).await.unwrap();
    // No server lists it, whether it knows it or not.
    let missed = json!({"run": "fixture-run", "latest": 4, "notices": [{"seq": 4}]});
    let give = |answer| bench.fleet.given.lock().insert(wire::WATCH_NOTICES, answer);
    give(Ok(missed.clone()));
    let asked = bench.service.missed_notices(&id, &since).await;
    assert_eq!(serde_json::to_value(asked.unwrap()).unwrap(), missed);
    let args = bench.fleet.own(wire::WATCH_NOTICES);
    assert_eq!(args, json!({"run": "fixture-run", "seq": 3}));
    give(Err(unsupported()));
    let asked = bench.service.missed_notices(&id, &since).await;
    assert_eq!(asked.unwrap_err().code, code::UNSUPPORTED);
    assert_eq!(bench.fleet.dialed(), [HOST]);
}

#[tokio::test(start_paused = true)]
async fn asking_what_was_missed_dials_nobody_ahead_of_the_wait_after_a_loss() {
    let bench = Bench::new();
    let id = bench.add("Tokyo", HOST).await;
    bench.select(&id).await.unwrap();
    // It is lost before what its handshake had asked for goes out.
    bench.fleet.hang_up();
    settle().await;
    let since = notice::Since::default();
    let asked = bench.service.missed_notices(&id, &since).await;
    assert!(asked.is_err());
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST]);
    assert!(bench.fleet.asked().is_empty());
    tokio::time::sleep(Duration::from_secs(REDIAL[0])).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
}

#[tokio::test(start_paused = true)]
async fn a_server_left_or_moved_while_its_first_alias_is_dialed_is_not_dialed_by_the_other() {
    let bench = Bench::new();
    let spare = MachineInput {
        fallback_host: Some(SPARE.into()),
        ..input(None, "Tokyo", HOST)
    };
    let saved = bench.service.save(&bench.state().revision, spare).await;
    let tokyo = saved.unwrap().machines[0].id.clone();
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    assert_eq!(bench.fleet.dialed(), [HOST]);
    // From here on the first alias takes longer to answer than the fallback
    // is kept waiting for it.
    let slow = Duration::from_secs(10);
    let spared = |fleet: &Fleet| {
        fleet
            .dialed()
            .iter()
            .filter(|alias| *alias == SPARE)
            .count()
    };

    // Switched away from a second into the dial that follows a loss.
    bench.fleet.slow.lock().insert(HOST, slow);
    bench.fleet.hang_up();
    settle().await;
    tokio::time::sleep(Duration::from_secs(REDIAL[0] + 1)).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST]);
    bench.select(&osaka).await.unwrap();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed(), [HOST, HOST, OTHER]);
    assert_eq!(bench.fleet.connected().await, [OTHER]);

    // Given another address a second into such a dial.
    bench.fleet.slow.lock().clear();
    bench.select(&tokyo).await.unwrap();
    assert_eq!(spared(&bench.fleet), 0);
    bench.fleet.slow.lock().insert(HOST, slow);
    bench.fleet.hang_up();
    settle().await;
    tokio::time::sleep(Duration::from_secs(REDIAL[0] + 1)).await;
    settle().await;
    let dialed = bench.fleet.dialed().len();
    let moved = input(Some(&tokyo), "Tokyo", "new.example.invalid");
    let revision = bench.state().revision;
    bench.service.save(&revision, moved).await.unwrap();
    tokio::time::sleep(GRACE * 12).await;
    settle().await;
    assert_eq!(bench.fleet.dialed().len(), dialed);
    assert_eq!(spared(&bench.fleet), 0);
    assert!(bench.fleet.connected().await.is_empty());

    // Left alone, such a dial does go on to the fallback.
    let back = MachineInput {
        fallback_host: Some(SPARE.into()),
        ..input(Some(&tokyo), "Tokyo", HOST)
    };
    let revision = bench.state().revision;
    bench.service.save(&revision, back).await.unwrap();
    let again = bench.select(&tokyo).await.unwrap();
    assert_eq!(again.connection.status, Status::Connected);
    assert_eq!(spared(&bench.fleet), 1);
    // The first alias finds its connection gone once it would answer.
    tokio::time::sleep(slow).await;
    assert_eq!(bench.fleet.connected().await, [SPARE]);
}

#[tokio::test(start_paused = true)]
async fn a_provider_set_as_an_older_target_cannot_keep_it_is_not_copied_there() {
    use crate::gateway::ClientId;
    let bench = Bench::new();
    let (_home, runtime) = this_machine();
    // Servers from before a provider could take no ordinary request or have
    // no quota asked for: they hand a copy out and take one in as they
    // always did.
    let whole = |fields: Value| {
        let mut provider = json!({
            "id": "fixture-id", "name": "Fixture", "baseUrl": "https://one.example.invalid/v1",
            "token": "fixture-token", "queued": true, "version": "fixture-version"
        });
        let set = fields.as_object().unwrap().clone();
        provider.as_object_mut().unwrap().extend(set);
        json!({"provider": provider})
    };
    bench.fleet.answers("import_provider_copy", Ok(Value::Null));
    bench
        .fleet
        .answers("export_provider_copy", Ok(whole(json!({}))));
    let tokyo = bench.add("Tokyo", HOST).await;
    let osaka = bench.add("Osaka", OTHER).await;
    bench.select(&tokyo).await.unwrap();
    let copied = |from: &str, to: &str| {
        let (service, runtime) = (bench.service.clone(), runtime.clone());
        let (from, to) = (from.to_owned(), to.to_owned());
        async move {
            copy_provider_between(
                &service,
                &runtime,
                &from,
                ClientId::Codex,
                "fixture-id",
                &to,
            )
            .await
        }
    };

    let mut reviewless = whole(json!({}));
    reviewless["delegate"] = json!({"auxiliary": true, "auxiliarySkipsReview": true});
    let set = [
        ("specialOnly", whole(json!({"specialOnly": true}))),
        ("quotaOff", whole(json!({"quotaOff": true}))),
        ("auxiliarySkipsReview", reviewless),
    ];
    let follows = whole(json!({"token": "", "keyFrom": "dsh"}));
    for (field, copy) in set {
        bench.fleet.answers("export_provider_copy", Ok(copy));
        // To a machine that is not selected and to the selected one.
        for (from, to) in [(&*tokyo, &*osaka), (&*osaka, &*tokyo)] {
            let refused = copied(from, to).await.unwrap_err();
            assert_eq!(
                (refused.code.as_str(), refused.message.as_str()),
                (code::UNSUPPORTED, OUTDATED),
                "{field} {to}"
            );
        }
    }
    // Nor one that follows DSH's key to a version that follows none, though
    // it can take a provider set the other ways.
    bench.fleet.commands.lock().push("add_deepseek_key");
    bench
        .fleet
        .answers("export_provider_copy", Ok(follows.clone()));
    let refused = copied(&tokyo, &osaka).await.unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        (code::UNSUPPORTED, UNFOLLOWED)
    );
    bench.fleet.commands.lock().pop();
    // Neither was asked to take anything in.
    let asked = bench.fleet.asked();
    assert_eq!(asked.len(), 7);
    assert!(asked
        .iter()
        .all(|asked| asked.ends_with(" export_provider_copy")));
    bench.fleet.forget();

    // A copy set none of the ways goes as it always did.
    let mut plain = whole(json!({"specialOnly": false}));
    plain["delegate"] = json!({"auxiliary": true});
    bench
        .fleet
        .answers("export_provider_copy", Ok(plain.clone()));
    copied(&tokyo, &osaka).await.unwrap();
    assert_eq!(
        bench.fleet.own("import_provider_copy"),
        json!({"clientId": "codex", "copy": plain})
    );
    bench.fleet.forget();

    // A target that lists the command the two settings came with takes the
    // copy in as it is set, and so does this machine.
    bench.fleet.commands.lock().push("add_deepseek_key");
    let mut kept = whole(json!({"specialOnly": true, "quotaOff": true}));
    kept["delegate"] = json!({"auxiliary": true});
    bench
        .fleet
        .answers("export_provider_copy", Ok(kept.clone()));
    copied(&tokyo, &osaka).await.unwrap();
    assert_eq!(
        bench.fleet.own("import_provider_copy"),
        json!({"clientId": "codex", "copy": kept})
    );
    copied(&tokyo, LOCAL).await.unwrap();
    let taken = here(&runtime, "get_gateway", json!({"clientId": "codex"})).await;
    assert_eq!(
        (
            &taken["providers"][0]["specialOnly"],
            &taken["providers"][0]["quotaOff"]
        ),
        (&json!(true), &json!(true))
    );
    // One that follows DSH's key goes without it to one that follows it too.
    bench.fleet.forget();
    bench.fleet.commands.lock().push("get_dsh_deepseek_key");
    let mut follows = follows;
    follows["provider"]["baseUrl"] = json!("https://api.deepseek.com/v1");
    bench
        .fleet
        .answers("export_provider_copy", Ok(follows.clone()));
    copied(&tokyo, &osaka).await.unwrap();
    assert_eq!(
        bench.fleet.own("import_provider_copy"),
        json!({"clientId": "codex", "copy": follows})
    );
    copied(&tokyo, LOCAL).await.unwrap();
    let taken = here(&runtime, "get_gateway", json!({"clientId": "codex"})).await;
    assert_eq!(taken["providers"][1]["keyFrom"], "dsh");
}
