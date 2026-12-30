//! One SSH channel to another machine's Vela. The system `ssh` runs
//! `rpc-stdio` there, of the Linux server or of the Mac app, which joins its
//! input and output to that Vela's socket, and the messages of `wire.rs`
//! cross it.
use crate::{
    errors::code,
    notice::{Missed, Since},
    storage::{AppError, Result},
    wire::{self, Capabilities},
};
use parking_lot::Mutex;
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Weak,
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf},
    sync::{mpsc, oneshot, Notify},
    task::AbortHandle,
    time::Instant,
};

/// The code of every failure of the channel itself, as opposed to an error
/// the server answered.
pub(crate) const SSH: &str = "SSH";
const SERVER: &str = "/usr/local/bin/vela-server rpc-stdio";
/// The app where the macOS installer puts it.
const MAC_APP: &str = "/Applications/Vela.app/Contents/MacOS/vela rpc-stdio";
#[cfg(windows)]
const PROGRAM: &str = "ssh.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "/usr/bin/ssh";
const HANDSHAKE: Duration = Duration::from_secs(15);
const CALL: Duration = Duration::from_secs(60);
/// An agent's update runs for up to ten minutes on the server.
const AGENT_UPDATE: Duration = Duration::from_secs(11 * 60);
/// A fingerprint bank is megabytes the server has to download first.
const BANK_UPDATE: Duration = Duration::from_secs(5 * 60);
/// What pricing history anew would come to is worked out over all of it.
const REPRICE_TRIAL: Duration = Duration::from_secs(5 * 60);
/// How long the first alias has to answer before the fallback is dialed
/// beside it.
const HEAD_START: Duration = Duration::from_secs(2);
/// How long a connection is quiet, with nothing arriving and nothing asked of
/// it, before it is asked whether it is still there.
const QUIET: Duration = Duration::from_secs(5);
/// The same of a connection that only hears of notices: nobody waits on it,
/// and `ssh` itself finds out sooner that the way there is gone.
const NOTICES_QUIET: Duration = Duration::from_secs(60);
/// What a quiet connection is asked. It names no command of any server, so
/// each answers at once that it does not support it, which is all it is for.
pub(crate) const PING: &str = "system.ping";
/// How long after that question nothing at all may arrive before the
/// connection is taken for dead.
const SILENCE: Duration = Duration::from_secs(10);
/// How long a closed channel waits for the transport to say why.
const LAST_WORDS: Duration = Duration::from_secs(1);
const ALIAS_LIMIT: usize = 255;
const SAID_BYTES: usize = 4096;
const SAID_LINES: usize = 3;
const SAID_CHARS: usize = 200;

fn failure(message: &str) -> AppError {
    AppError::new(SSH, message)
}

/// How long the answer to `name` is waited for.
fn patience(name: &str) -> Duration {
    match name {
        "update_agent" => AGENT_UPDATE,
        "provider_test_update_bank" => BANK_UPDATE,
        "preview_reprice" => REPRICE_TRIAL,
        _ => CALL,
    }
}

/// The machine a channel reaches, by the aliases of the user's SSH
/// configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub host: String,
    /// Dialed beside `host` once that has gone `HEAD_START` without an
    /// answer, or at once when it could not be reached.
    pub fallback: Option<String>,
    pub runs: Program,
}

/// How a connection came about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    /// The alias that answered.
    pub alias: String,
    /// Whether that is the fallback alias.
    pub spare: bool,
    /// From the start of its transport to the answer to its handshake.
    pub took: Duration,
}

/// A call that came to no result.
#[derive(Debug)]
pub(crate) struct Unanswered {
    pub error: AppError,
    /// The connection ended and left the call without an answer. The server
    /// answered no error, and nothing says whether the request reached it.
    pub cut: bool,
}

/// What an alias is asked to run. Each is a fixed command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Program {
    /// The Linux server's bridge, by a user who may open its socket.
    Server,
    /// The same through `sudo -n`.
    ServerWithSudo,
    /// The bridge of the Vela app of the user who logs in to a Mac.
    MacApp,
}

/// An alias goes to `ssh` as an argument, so it is held to what a `Host` name
/// needs and can never read as an option or reach a shell.
pub(crate) fn check_alias(alias: &str) -> Result<()> {
    let plain = alias
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if alias.is_empty() || alias.len() > ALIAS_LIMIT || alias.starts_with('-') || !plain {
        return Err(failure(
            "SSH 别名只能包含字母、数字、点、下划线和连字符，不能以连字符开头，最长 255 个字符",
        ));
    }
    Ok(())
}

/// Everything after the program name.
pub(crate) fn arguments(alias: &str, runs: Program) -> Result<Vec<String>> {
    check_alias(alias)?;
    let mut arguments = vec!["-T".to_string()];
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=2",
        "ClearAllForwardings=yes",
        "RequestTTY=no",
        "RemoteCommand=none",
        "ControlMaster=no",
        "ControlPath=none",
    ] {
        arguments.extend(["-o".to_string(), option.to_string()]);
    }
    arguments.extend([
        "--".to_string(),
        alias.to_string(),
        match runs {
            Program::Server => SERVER.to_string(),
            Program::ServerWithSudo => format!("sudo -n {SERVER}"),
            Program::MacApp => MAC_APP.to_string(),
        },
    ]);
    Ok(arguments)
}

/// The two directions of one connection. Dropping all three parts ends it.
pub(crate) struct Transport {
    pub reader: Box<dyn AsyncRead + Send + Unpin>,
    pub writer: Box<dyn AsyncWrite + Send + Unpin>,
    /// Settles once the connection is over, with what it said about why.
    pub ended: Pin<Box<dyn Future<Output = String> + Send>>,
}

/// Starts a transport to an alias that runs a program there.
pub(crate) type Dialer = Arc<dyn Fn(&str, Program) -> Result<Transport> + Send + Sync>;

/// The dialer of the app: the system's own `ssh`.
pub(crate) fn system() -> Dialer {
    Arc::new(ssh)
}

fn ssh(alias: &str, runs: Program) -> Result<Transport> {
    let mut command = tokio::process::Command::new(PROGRAM);
    command
        .args(arguments(alias, runs)?)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // No console window.
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let missing = || failure("无法启动 ssh，请确认系统已安装 OpenSSH 客户端");
    let mut child = command.spawn().map_err(|_| missing())?;
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(missing());
    };
    let said = tokio::spawn(collect(stderr));
    Ok(Transport {
        reader: Box::new(stdout),
        writer: Box::new(stdin),
        // The process lives as long as this is held and is killed with it.
        ended: Box::pin(async move {
            let said = said.await.unwrap_or_default();
            drop(child);
            said
        }),
    })
}

/// Reads a process's error output to its end and keeps the last of it.
async fn collect(mut from: impl AsyncRead + Unpin) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        match from.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > SAID_BYTES {
                    kept.drain(..kept.len() - SAID_BYTES);
                }
            }
        }
    }
    last_lines(&kept)
}

/// The last lines of an error output as one line of an error message.
fn last_lines(said: &[u8]) -> String {
    let text = String::from_utf8_lossy(said);
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            line.chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect();
    let kept = lines[lines.len().saturating_sub(SAID_LINES)..].join(" ");
    let length = kept.chars().count();
    if length > SAID_CHARS {
        let end: String = kept.chars().skip(length - SAID_CHARS).collect();
        format!("…{end}")
    } else {
        kept
    }
}

/// What a channel tells whoever opened it. Called from the channel's own
/// tasks, never while the channel holds a lock.
pub(crate) trait Listener: Send + Sync + 'static {
    /// The server sent an event nobody asked for.
    fn event(&self, _event: String, _payload: Value) {}
    /// A connection finished its handshake.
    fn connected(&self, _capabilities: &Capabilities, _route: &Route) {}
    /// A connection that had finished its handshake is gone.
    fn offline(&self, _error: &AppError) {}
}

/// For a channel nobody watches.
pub(crate) struct Silent;
impl Listener for Silent {}

/// How a request ends other than by its time running out.
enum Ended {
    /// What the server answered, an error of its own included.
    Answered(Result<Value>),
    /// The connection went first, for this reason.
    Cut(AppError),
}

enum Waiting {
    Open(HashMap<u64, oneshot::Sender<Ended>>),
    /// Why every later request fails.
    Closed(AppError),
}

/// When a connection last showed it is alive or was last made use of, on the
/// clock its waits run by.
struct Pulse {
    last: Mutex<Instant>,
    /// Wakes whoever waits for the next of them.
    beats: Notify,
}

impl Pulse {
    fn beat(&self) {
        *self.last.lock() = Instant::now();
        self.beats.notify_waiters();
    }

    fn last(&self) -> Instant {
        *self.last.lock()
    }
}

/// What arrives over a connection, every piece of it noted: the bytes of a
/// message still on its way show the connection alive as much as the whole
/// message does, however long it takes to arrive.
struct Arriving {
    reader: Box<dyn AsyncRead + Send + Unpin>,
    pulse: Arc<Pulse>,
}

impl AsyncRead for Arriving {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let had = buf.filled().len();
        let polled = Pin::new(&mut this.reader).poll_read(cx, buf);
        if buf.filled().len() > had {
            this.pulse.beat();
        }
        polled
    }
}

/// One connection, from its start to its first transport error.
struct Link {
    alias: String,
    requests: mpsc::UnboundedSender<wire::Request>,
    waiting: Mutex<Waiting>,
    next: AtomicU64,
    tasks: Mutex<Vec<AbortHandle>>,
    /// Set after the handshake: from then on the listener hears of the end.
    online: AtomicBool,
    listener: Arc<dyn Listener>,
    pulse: Arc<Pulse>,
    /// The events of a connection not yet chosen for its channel, kept from
    /// the listener: one of two dialed side by side is dropped with its
    /// events unheard. `None` once it is chosen.
    kept: Mutex<Option<Vec<(String, Value)>>>,
}

impl Link {
    /// A connection quiet for `quiet` is asked whether it is still there.
    fn start(
        alias: &str,
        transport: Transport,
        listener: Arc<dyn Listener>,
        quiet: Duration,
    ) -> Arc<Self> {
        let (requests, queue) = mpsc::unbounded_channel();
        let pulse = Arc::new(Pulse {
            last: Mutex::new(Instant::now()),
            beats: Notify::new(),
        });
        let link = Arc::new(Self {
            alias: alias.to_string(),
            requests,
            waiting: Mutex::new(Waiting::Open(HashMap::new())),
            next: AtomicU64::new(1),
            tasks: Mutex::new(Vec::new()),
            online: AtomicBool::new(false),
            listener,
            pulse: pulse.clone(),
            kept: Mutex::new(Some(Vec::new())),
        });
        let broken = Arc::new(Notify::new());
        let arriving = Arriving {
            reader: transport.reader,
            pulse: pulse.clone(),
        };
        let reader = tokio::spawn(receive(
            Arc::downgrade(&link),
            arriving,
            transport.ended,
            broken.clone(),
        ));
        let writer = tokio::spawn(transmit(transport.writer, queue, broken));
        let watch = tokio::spawn(keep_watch(Arc::downgrade(&link), pulse, quiet));
        *link.tasks.lock() = vec![
            reader.abort_handle(),
            writer.abort_handle(),
            watch.abort_handle(),
        ];
        link
    }

    fn is_open(&self) -> bool {
        matches!(*self.waiting.lock(), Waiting::Open(_))
    }

    /// Whether a request waits for its answer.
    fn busy(&self) -> bool {
        matches!(&*self.waiting.lock(), Waiting::Open(waiting) if !waiting.is_empty())
    }

    /// Sends one request and waits for its answer. The request is written
    /// once: when the connection goes after that, the answer is the error.
    /// `internal` marks it as asked by this app's Rust and by no window.
    async fn request(
        &self,
        command: &str,
        args: Value,
        internal: bool,
        limit: Duration,
    ) -> std::result::Result<Value, Unanswered> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        match &mut *self.waiting.lock() {
            Waiting::Open(waiting) => waiting.insert(id, answer),
            Waiting::Closed(error) => {
                let error = error.clone();
                return Err(Unanswered { error, cut: true });
            }
        };
        struct WaitGuard<'a>(&'a Link, u64, bool);
        impl Drop for WaitGuard<'_> {
            fn drop(&mut self) {
                if !self.2 {
                    if let Waiting::Open(waiting) = &mut *self.0.waiting.lock() {
                        waiting.remove(&self.1);
                    }
                }
                // The quiet of a connection is counted from its last use.
                self.0.pulse.beat();
            }
        }
        let mut guard = WaitGuard(self, id, false);
        // The writer task only stops with the link, which answers `answered`.
        let _ = self.requests.send(wire::Request {
            id,
            command: command.to_string(),
            args,
            internal,
        });
        match tokio::time::timeout(limit, answered).await {
            Ok(Ok(Ended::Answered(answer))) => {
                guard.2 = true;
                answer.map_err(|error| Unanswered { error, cut: false })
            }
            Ok(Ok(Ended::Cut(error))) => {
                guard.2 = true;
                Err(Unanswered { error, cut: true })
            }
            Ok(Err(_)) => {
                guard.2 = true;
                let error = self.lost("");
                Err(Unanswered { error, cut: true })
            }
            Err(_) => {
                let waited = format!("{} 在 {} 秒内没有应答", self.alias, limit.as_secs());
                let error = failure(&if self.online.load(Ordering::SeqCst) {
                    // The request was sent and may still be carried out.
                    format!("{waited}，操作可能仍在进行，请稍后刷新确认")
                } else {
                    waited
                });
                Err(Unanswered { error, cut: false })
            }
        }
    }

    /// Asks for a sign of life, for the sake of any answer: no server knows
    /// `PING` by name, and each says so at once in some hundred bytes, where
    /// its capabilities are kilobytes that an idle connection would be sent
    /// every few seconds. Nothing waits for the answer, and it has shown the
    /// connection alive by the time it is dropped.
    fn ping(&self) {
        let _ = self.requests.send(wire::Request {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            command: PING.to_string(),
            args: Value::Object(Default::default()),
            internal: false,
        });
    }

    fn deliver(&self, reply: wire::Reply) {
        match reply {
            wire::Reply::Answer { id, result, error } => {
                let waiter = match &mut *self.waiting.lock() {
                    Waiting::Open(waiting) => waiting.remove(&id),
                    Waiting::Closed(_) => None,
                };
                if let Some(waiter) = waiter {
                    let _ = waiter.send(Ended::Answered(match error {
                        Some(error) => Err(error),
                        None => Ok(result.unwrap_or(Value::Null)),
                    }));
                }
            }
            wire::Reply::Event { event, payload } => {
                if let Some(kept) = &mut *self.kept.lock() {
                    kept.push((event, payload));
                    return;
                }
                self.listener.event(event, payload);
            }
        }
    }

    /// Hands the listener the events kept from it, in their order, and every
    /// later one as it arrives. For the connection its channel chose.
    fn release(&self) {
        loop {
            let kept = {
                let mut kept = self.kept.lock();
                match kept.as_mut() {
                    Some(events) if !events.is_empty() => std::mem::take(events),
                    _ => {
                        *kept = None;
                        return;
                    }
                }
            };
            for (event, payload) in kept {
                self.listener.event(event, payload);
            }
        }
    }

    /// Tells the listener of all there is from here on: what the server told
    /// since its first answer, then the rest, and the end, exactly once and
    /// wherever around these lines it falls. The error of one that has ended
    /// by now.
    fn go_online(&self) -> Result<()> {
        self.online.store(true, Ordering::SeqCst);
        self.release();
        let ended = match &*self.waiting.lock() {
            Waiting::Closed(error) => error.clone(),
            Waiting::Open(_) => return Ok(()),
        };
        if self.online.swap(false, Ordering::SeqCst) {
            self.listener.offline(&ended);
        }
        Err(ended)
    }

    /// The error of a connection that ended, with what the transport said.
    fn lost(&self, said: &str) -> AppError {
        let what = if self.online.load(Ordering::SeqCst) {
            format!("与 {} 的连接已断开", self.alias)
        } else {
            format!("无法连接 {}", self.alias)
        };
        failure(&if said.is_empty() {
            what
        } else {
            format!("{what}：{said}")
        })
    }

    /// Ends the connection: every waiting request gets `error`, and so does
    /// the listener of a connection that was online. Only the first call acts.
    fn fail(&self, error: AppError) {
        let waiting = {
            let mut waiting = self.waiting.lock();
            if matches!(*waiting, Waiting::Closed(_)) {
                return;
            }
            std::mem::replace(&mut *waiting, Waiting::Closed(error.clone()))
        };
        if let Waiting::Open(waiting) = waiting {
            for waiter in waiting.into_values() {
                let _ = waiter.send(Ended::Cut(error.clone()));
            }
        }
        for task in self.tasks.lock().drain(..) {
            task.abort();
        }
        if self.online.swap(false, Ordering::SeqCst) {
            self.listener.offline(&error);
        }
    }

    /// Ends the connection without telling the listener.
    fn discard(&self) {
        self.online.store(false, Ordering::SeqCst);
        self.fail(failure("连接已关闭"));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        for task in self.tasks.lock().drain(..) {
            task.abort();
        }
    }
}

/// Hands answers to their requests and events to the listener until the
/// transport ends, then fails the link with the reason.
async fn receive(
    link: Weak<Link>,
    mut reader: Arriving,
    ended: Pin<Box<dyn Future<Output = String> + Send>>,
    broken: Arc<Notify>,
) {
    let malformed = loop {
        let reply = tokio::select! {
            reply = wire::read::<wire::Reply>(&mut reader) => reply,
            _ = broken.notified() => break false,
        };
        match reply {
            Ok(Some(reply)) => {
                let Some(link) = link.upgrade() else { return };
                link.deliver(reply);
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => break true,
            Ok(None) | Err(_) => break false,
        }
    };
    let said = if malformed {
        "服务器的应答无法识别".to_string()
    } else {
        tokio::time::timeout(LAST_WORDS, ended)
            .await
            .unwrap_or_default()
    };
    if let Some(link) = link.upgrade() {
        link.fail(link.lost(&said));
    }
}

/// The only writer: requests go out whole, one after another.
async fn transmit(
    mut writer: Box<dyn AsyncWrite + Send + Unpin>,
    mut queue: mpsc::UnboundedReceiver<wire::Request>,
    broken: Arc<Notify>,
) {
    while let Some(request) = queue.recv().await {
        if wire::write(&mut writer, &request).await.is_err() {
            // The reader ends the link, so one place words the reason.
            broken.notify_one();
            return;
        }
    }
}

/// Ends a connection that has gone silent. Whatever arrives shows it alive,
/// and a request under way is left to its own patience: the server may work
/// on it for minutes, and what is written after it waits behind its bytes. So
/// only a connection with nothing asked of it and nothing heard for `quiet`
/// is asked for a sign of life, and ended when `SILENCE` later there has been
/// none, with still nothing asked of it.
async fn keep_watch(link: Weak<Link>, pulse: Arc<Pulse>, quiet: Duration) {
    loop {
        let seen = pulse.last();
        tokio::time::sleep_until(seen + quiet).await;
        // Heard of from here on, so that the quiet is counted anew from
        // whatever arrives and not from the end of the wait for it.
        let alive = pulse.beats.notified();
        {
            let Some(link) = link.upgrade() else { return };
            if link.busy() {
                drop(link);
                tokio::time::sleep(quiet).await;
                continue;
            }
            if pulse.last() != seen {
                continue;
            }
            link.ping();
        }
        tokio::select! {
            _ = alive => continue,
            _ = tokio::time::sleep(SILENCE) => {}
        }
        let Some(link) = link.upgrade() else { return };
        if pulse.last() == seen && !link.busy() {
            let silent = format!("{} 秒内没有任何应答", SILENCE.as_secs());
            link.fail(link.lost(&silent));
            return;
        }
    }
}

/// The channel to one target. It is offline until a connection finished its
/// handshake and again after any transport error; `call` reconnects.
pub(crate) struct Channel {
    target: Target,
    dialer: Dialer,
    listener: Arc<dyn Listener>,
    current: Mutex<Option<(Arc<Link>, Capabilities)>>,
    /// Held by the one caller that connects; keeps the error of the last
    /// attempt for the callers that waited behind it.
    connecting: tokio::sync::Mutex<Option<AppError>>,
    closed: AtomicBool,
    /// Wakes the caller that connects when the channel is closed under it.
    closing: Notify,
}

impl Channel {
    /// Nothing is started until `connect` or `call`.
    pub(crate) fn new(target: Target, dialer: Dialer, listener: Arc<dyn Listener>) -> Self {
        Self {
            target,
            dialer,
            listener,
            current: Mutex::new(None),
            connecting: tokio::sync::Mutex::new(None),
            closed: AtomicBool::new(false),
            closing: Notify::new(),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open().is_some()
    }

    pub(crate) fn target(&self) -> &Target {
        &self.target
    }

    /// What the server answered in the handshake, connecting first when the
    /// channel is offline.
    pub(crate) async fn connect(&self) -> Result<Capabilities> {
        Ok(self.link().await?.1)
    }

    /// Runs a command on the server. An offline channel reconnects once
    /// before it sends; a request that was sent is never sent again.
    /// `internal` is true only where this app's Rust asks for itself: what a
    /// window asked for is sent without it, whatever the command.
    pub(crate) async fn call(&self, name: &str, args: Value, internal: bool) -> Result<Value> {
        self.attempt(name, args, internal)
            .await
            .map_err(|unanswered| unanswered.error)
    }

    /// As `call`, and says of a call without a result whether its connection
    /// ended before the answer.
    pub(crate) async fn attempt(
        &self,
        name: &str,
        args: Value,
        internal: bool,
    ) -> std::result::Result<Value, Unanswered> {
        let (link, _) = self
            .link()
            .await
            .map_err(|error| Unanswered { error, cut: false })?;
        link.request(name, args, internal, patience(name)).await
    }

    /// The connection of the channel, connecting first when it is offline,
    /// kept for requests that must all reach the server of its handshake.
    pub(crate) async fn hold(&self) -> Result<Held> {
        let (link, capabilities) = self.link().await?;
        Ok(Held { link, capabilities })
    }

    /// The connection that is up, kept as `hold` keeps it. None is made.
    pub(crate) fn held(&self) -> Option<Held> {
        let (link, capabilities) = self.open()?;
        Some(Held { link, capabilities })
    }

    /// Ends the connection for good and without telling the listener, and
    /// with it a dial under way: its transports end where they are, and no
    /// alias is dialed for the channel after this.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.closing.notify_waiters();
        if let Some((link, _)) = self.current.lock().take() {
            link.discard();
        }
    }

    fn open(&self) -> Option<(Arc<Link>, Capabilities)> {
        self.current
            .lock()
            .as_ref()
            .filter(|(link, _)| link.is_open())
            .cloned()
    }

    async fn link(&self) -> Result<(Arc<Link>, Capabilities)> {
        let (waited, mut last) = match self.connecting.try_lock() {
            Ok(last) => (false, last),
            Err(_) => (true, self.connecting.lock().await),
        };
        if let Some(open) = self.open() {
            return Ok(open);
        }
        let closed = || failure("连接已关闭");
        // Listened for before the look, so that no close falls between them.
        let closing = self.closing.notified();
        tokio::pin!(closing);
        closing.as_mut().enable();
        if self.closed.load(Ordering::SeqCst) {
            return Err(closed());
        }
        // Whoever waited behind a failed attempt takes its error instead of
        // starting another one.
        if let (true, Some(error)) = (waited, last.as_ref()) {
            return Err(error.clone());
        }
        *last = None;
        // A close gives the dial up where it is: the handshakes under way
        // are dropped with their transports, and the fallback alias is not
        // dialed for a channel that nobody is left to use.
        let dialed = tokio::select! {
            biased;
            _ = &mut closing => return Err(closed()),
            dialed = self.dial() => dialed,
        };
        let (link, capabilities, route) = match dialed {
            Ok(opened) => opened,
            Err(error) => {
                *last = Some(error.clone());
                return Err(error);
            }
        };
        {
            let mut current = self.current.lock();
            if self.closed.load(Ordering::SeqCst) {
                drop(current);
                link.discard();
                return Err(closed());
            }
            *current = Some((link.clone(), capabilities.clone()));
        }
        // `connected` comes first: its end is reported after it.
        self.listener.connected(&capabilities, &route);
        link.go_online()?;
        Ok((link, capabilities))
    }

    async fn dial(&self) -> Result<Dialed> {
        race(&self.target, |alias, spare| self.handshake(alias, spare)).await
    }

    async fn handshake(&self, alias: &str, spare: bool) -> Result<Dialed> {
        let started = Instant::now();
        let transport = (self.dialer)(alias, self.target.runs)?;
        let link = Link::start(alias, transport, self.listener.clone(), QUIET);
        let answer = link
            .request(
                wire::CAPABILITIES,
                Value::Object(Default::default()),
                false,
                HANDSHAKE,
            )
            .await
            .map_err(|unanswered| unanswered.error);
        let capabilities = answer.and_then(|answer| {
            serde_json::from_value::<Capabilities>(answer).map_err(|_| incompatible(None))
        });
        match capabilities {
            Ok(capabilities)
                if capabilities.protocol == wire::PROTOCOL && recent(&capabilities.version) =>
            {
                let route = Route {
                    alias: alias.to_string(),
                    spare,
                    took: started.elapsed(),
                };
                Ok((link, capabilities, route))
            }
            Ok(capabilities) => {
                link.discard();
                Err(incompatible(Some(&capabilities)))
            }
            Err(error) => {
                link.discard();
                Err(error)
            }
        }
    }
}

/// Connects by the first alias, and by the fallback beside it once the first
/// has gone `HEAD_START` without an answer, or at once when it could not be
/// reached. `greet` starts a connection and asks its first request; whichever
/// is answered first is the connection, and the other is dropped unheard,
/// which ends its transport. A server's own refusal settles it as well: the
/// other alias would reach the same server.
async fn race<'a, T, F>(target: &'a Target, greet: impl Fn(&'a str, bool) -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    check_alias(&target.host)?;
    let Some(fallback) = &target.fallback else {
        return greet(&target.host, false).await;
    };
    check_alias(fallback)?;
    let first = greet(&target.host, false);
    tokio::pin!(first);
    let early = tokio::select! {
        biased;
        settled = &mut first => Some(settled),
        _ = tokio::time::sleep(HEAD_START) => None,
    };
    match early {
        Some(Err(first)) if first.code == SSH => {
            let second = greet(fallback, true).await;
            return second.map_err(|second| neither(first, second, true));
        }
        Some(settled) => return settled,
        None => {}
    }
    let second = greet(fallback, true);
    tokio::pin!(second);
    // The first alias is taken when both have answered by now.
    let (settled, spare) = tokio::select! {
        biased;
        settled = &mut first => (settled, false),
        settled = &mut second => (settled, true),
    };
    match settled {
        // One could not be reached: the other is all there is.
        Err(second) if second.code == SSH && spare => {
            first.await.map_err(|first| neither(first, second, false))
        }
        Err(first) if first.code == SSH => {
            second.await.map_err(|second| neither(first, second, true))
        }
        settled => settled,
    }
}

/// Hears the notices of one connection, and its end.
struct Ear<F> {
    heard: F,
    ended: mpsc::UnboundedSender<AppError>,
}
impl<F: Fn(Value) + Send + Sync + 'static> Listener for Ear<F> {
    fn event(&self, event: String, payload: Value) {
        if event == wire::NOTICE {
            (self.heard)(payload);
        }
    }
    fn offline(&self, error: &AppError) {
        let _ = self.ended.send(error.clone());
    }
}

/// Listens to the notices of the Vela at `target` over a connection of their
/// own, for which nobody is taken to watch there. `missed` is told those after
/// `since` once it is connected, then `heard` each that follows. Answers why
/// it is over; a Vela that knows no notices refuses with `UNSUPPORTED`.
/// Dropping this ends the connection.
pub(crate) async fn listen(
    target: &Target,
    dialer: &Dialer,
    since: &Since,
    missed: impl FnOnce(Missed),
    heard: impl Fn(Value) + Send + Sync + 'static,
) -> AppError {
    let (ended, mut over) = mpsc::unbounded_channel();
    let ear = Arc::new(Ear { heard, ended });
    let greet = async |alias: &str| {
        let transport = dialer(alias, target.runs)?;
        let link = Link::start(alias, transport, ear.clone(), NOTICES_QUIET);
        let since = serde_json::to_value(since).unwrap_or_default();
        let answer = link
            .request(wire::WATCH_NOTICES, since, true, HANDSHAKE)
            .await
            .map_err(|unanswered| unanswered.error);
        let missed = answer.and_then(|answer| {
            serde_json::from_value::<Missed>(answer).map_err(|_| incompatible(None))
        });
        match missed {
            Ok(missed) => Ok((link, missed)),
            Err(error) => {
                link.discard();
                Err(error)
            }
        }
    };
    let (link, answer) = match race(target, |alias, _| greet(alias)).await {
        Ok(greeted) => greeted,
        Err(error) => return error,
    };
    missed(answer);
    // Whether it has ended by now or ends later, the ear is told once.
    let _ = link.go_online();
    match over.recv().await {
        Some(error) => error,
        None => failure("连接已关闭"),
    }
}

/// One connection of a channel, held by `Channel::hold` or `Channel::held`.
/// It never connects again: once it ended, every request fails with the
/// reason it ended.
pub(crate) struct Held {
    link: Arc<Link>,
    capabilities: Capabilities,
}

impl Held {
    /// What the server answered in the handshake of this connection.
    pub(crate) fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Runs a command on this connection, as `Channel::call` does.
    pub(crate) async fn call(&self, name: &str, args: Value, internal: bool) -> Result<Value> {
        self.link
            .request(name, args, internal, patience(name))
            .await
            .map_err(|unanswered| unanswered.error)
    }
}

/// A connection that answered its handshake, with that answer and how it
/// came about.
type Dialed = (Arc<Link>, Capabilities, Route);

/// Why neither alias gave a connection: what both said of it, the first
/// alias's before the fallback's, unless the one that settled last, the
/// fallback when `spare_last`, was refused by the server itself.
fn neither(first: AppError, second: AppError, spare_last: bool) -> AppError {
    let last = if spare_last { &second } else { &first };
    if last.code != SSH {
        return last.clone();
    }
    failure(&format!("{}；{}", first.message, second.message))
}

/// The oldest version of Vela a server may run: every command of that one is
/// taken to be there, and only what came later is asked after by name.
const OLDEST: semver::Version = semver::Version::new(0, 65, 0);

fn recent(version: &str) -> bool {
    semver::Version::parse(version).is_ok_and(|version| version >= OLDEST)
}

fn incompatible(capabilities: Option<&Capabilities>) -> AppError {
    let message = match capabilities {
        Some(server) if server.protocol > wire::PROTOCOL => format!(
            "服务器版本不兼容（服务器为 {}），请升级本机的 Vela",
            server.version
        ),
        Some(server) => format!(
            "服务器版本不兼容（服务器为 {}，最低支持 {OLDEST}），请升级服务器上的 Vela",
            server.version
        ),
        None => "服务器版本不兼容，请升级服务器上的 Vela".to_string(),
    };
    AppError::new(code::UNSUPPORTED, &message)
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
