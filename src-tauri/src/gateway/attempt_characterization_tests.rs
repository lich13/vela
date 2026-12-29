//! Where an HTTP request and a native WebSocket turn are scheduled apart from
//! each other. Each test tells what both of them do, so that code they come to
//! share moves neither, and moving one of them on purpose changes a line here.
use super::{
    account::tests::save_vault,
    admission::{Admission, Budget},
    circuit,
    model::Edit,
    replay::{self, WireBody},
    test_support::{
        self, digest,
        downstream::{attach_observers, recorded},
        loopback::{self, next_data_frame, ws_client, COMPLETED, CREATED},
        settled, until,
    },
    ClientId, Gateway, Settings,
};
use crate::{
    errors::code,
    events::{self, Action, Reason},
    usage::model::RoutingDecision,
};
use futures_util::SinkExt;
use hyper::Response;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinHandle};

const MODEL: &str = "fixture-model";
const THREAD: &str = "fixture-thread";
/// The provider's model has no room for now.
const CAPACITY: Step = Step::Refuse(
    429,
    r#"{"error":{"code":"rate_limit_exceeded","message":"selected model is at capacity"}}"#,
);
/// The provider failed in passing.
const BROKEN: Step = Step::Refuse(500, r#"{"error":{"message":"fixture 500"}}"#);
/// The provider's account is spent, which no retry gets past.
const SPENT: Step = Step::Refuse(
    429,
    r#"{"error":{"code":"insufficient_quota","message":"insufficient balance"}}"#,
);
/// What `SPENT` says, as the first event of a turn already taken.
const SPENT_EVENT: Step = Step::Event(
    r#"{"type":"error","error":{"code":"insufficient_quota","message":"insufficient balance","status":429}}"#,
);

/// The provider does not take turns over a socket, or requests like this one.
const UNSERVED: Step = Step::Refuse(501, r#"{"error":{"message":"fixture 501"}}"#);

/// What an upstream does with one request, or with one handshake.
#[derive(Clone)]
enum Step {
    /// Answers it in full. A socket then takes the turns that follow.
    Serve,
    /// Answers one turn in full and closes the socket.
    ServeOne,
    Refuse(u16, &'static str),
    /// Refuses it and says after how many seconds to come back.
    RefuseFor(u16, &'static str, &'static str),
    /// Takes the handshake and answers the turn with this event.
    Event(&'static str),
    /// Takes the handshake and closes the socket on the turn.
    Cut,
    /// Does as the step within once it is let go on.
    Held(Arc<Semaphore>, Box<Step>),
}

struct Upstream {
    server: loopback::LoopbackServer,
    hits: Arc<AtomicUsize>,
}
impl Upstream {
    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

/// An upstream that takes `steps` one by one and repeats the last.
async fn upstream(steps: impl IntoIterator<Item = Step>) -> Upstream {
    upstream_at(0, steps).await
}
/// One at the port another left, or at any for 0.
async fn upstream_at(port: u16, steps: impl IntoIterator<Item = Step>) -> Upstream {
    let steps = Arc::new(Mutex::new(steps.into_iter().collect::<VecDeque<_>>()));
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let server = loopback::server_at(port, move |request| {
        let steps = steps.clone();
        let seen = seen.clone();
        async move {
            // The network probe asks for the list of models.
            if request.method() == hyper::Method::GET && !request.headers().contains_key("upgrade")
            {
                return refuse(401, "{}");
            }
            seen.fetch_add(1, Ordering::SeqCst);
            let mut step = {
                let mut steps = steps.lock();
                if steps.len() > 1 {
                    steps.pop_front()
                } else {
                    steps.front().cloned()
                }
                .unwrap()
            };
            if let Step::Held(release, then) = step {
                release.acquire().await.unwrap().forget();
                step = *then;
            }
            answer(request, step).await
        }
    })
    .await;
    Upstream { server, hits }
}

fn refuse(status: u16, body: &'static str) -> Response<WireBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("connection", "close")
        .body(replay::full(body))
        .unwrap()
}

async fn answer(
    mut request: hyper::Request<hyper::body::Incoming>,
    step: Step,
) -> Response<WireBody> {
    use futures_util::StreamExt;
    use http_body_util::BodyExt;
    if let Step::Refuse(status, body) = step {
        return refuse(status, body);
    }
    if let Step::RefuseFor(status, body, seconds) = step {
        let mut response = refuse(status, body);
        response
            .headers_mut()
            .insert("retry-after", seconds.parse().unwrap());
        return response;
    }
    if !request.headers().contains_key("upgrade") {
        let _ = request.into_body().collect().await;
        return Response::builder()
            .header("content-type", "application/json")
            .header("connection", "close")
            .body(replay::full(COMPLETED))
            .unwrap();
    }
    let (response, upgrade) = yawc::WebSocket::upgrade_with_options(
        &mut request,
        yawc::Options::default().with_balanced_compression(),
    )
    .unwrap();
    tokio::spawn(async move {
        let Ok(mut socket) = upgrade.await else {
            return;
        };
        while let Some(frame) = socket.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                return;
            }
            if frame.opcode().is_control() {
                continue;
            }
            let events: &[&str] = match step {
                Step::Event(event) => &[event],
                Step::Cut => &[],
                _ => &[CREATED, COMPLETED],
            };
            for event in events {
                let _ = socket.send(yawc::Frame::text((*event).to_owned())).await;
            }
            if matches!(step, Step::ServeOne | Step::Cut) {
                let _ = socket
                    .send(yawc::Frame::close(1000.into(), "fixture done"))
                    .await;
                return;
            }
        }
    });
    response.map(|_| replay::empty())
}

/// The two ways a Codex request comes to the gateway.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wire {
    Http,
    Socket,
}
const WIRES: [Wire; 2] = [Wire::Http, Wire::Socket];

/// How a request ended: its status or, of a turn that was not answered, the
/// code its connection was closed with; and what it was told.
#[derive(Debug)]
struct Answer {
    code: u16,
    text: String,
}
impl Answer {
    fn served(&self) -> bool {
        matches!(self.code, 101 | 200)
    }
}

fn first() -> Value {
    json!({"model": MODEL, "input": [{"role": "user", "content": "first"}]})
}
fn followup() -> Value {
    json!({"model": MODEL, "input": "followup"})
}
/// The thread's next request, following the response before it.
fn following() -> Value {
    json!({"model": MODEL, "input": "followup", "previous_response_id": "fixture-response"})
}

/// Sends the turn over `socket` and hears it to its end.
async fn turn(socket: &mut yawc::TcpWebSocket, mut body: Value) -> Answer {
    body["type"] = "response.create".into();
    socket
        .send(yawc::Frame::text(body.to_string()))
        .await
        .unwrap();
    let mut text = String::new();
    loop {
        let frame = next_data_frame(socket, Duration::from_secs(30)).await;
        if frame.opcode() == yawc::OpCode::Close {
            text.push_str(frame.close_reason().unwrap().unwrap_or_default());
            return Answer {
                code: frame.close_code().map(u16::from).unwrap(),
                text,
            };
        }
        text.push_str(frame.as_str());
        if frame.as_str().contains("response.completed") {
            return Answer { code: 101, text };
        }
    }
}

struct Rig {
    dir: tempfile::TempDir,
    gateway: Gateway,
}
impl Rig {
    /// A running gateway over `upstreams` in the order of its queue, in
    /// automatic mode and with every wait a second long.
    async fn new(upstreams: &[&Upstream], adjust: impl FnOnce(&mut Settings)) -> Self {
        let urls = upstreams
            .iter()
            .map(|upstream| format!("http://127.0.0.1:{}/v1", upstream.server.port))
            .collect();
        let (dir, gateway) = loopback::fixture(urls).await;
        Self::over(dir, gateway, adjust).await
    }
    /// One whose first provider is a ChatGPT account at `owner`, bound to the
    /// login `first` of `alpha`, before `backup`.
    async fn signed_in(
        owner: &Upstream,
        backup: &Upstream,
        adjust: impl FnOnce(&mut Settings),
    ) -> Self {
        let (dir, gateway) = loopback::fixture(vec![]).await;
        let url =
            |upstream: &Upstream, path| format!("http://127.0.0.1:{}{path}", upstream.server.port);
        *gateway.0.accounts.base.lock() = Some(url(owner, "/backend-api/codex"));
        let later = crate::storage::now_secs() + 3600;
        save_vault(
            dir.path(),
            &[("first", "alpha", later), ("second", "beta", later)],
        );
        for provider in [
            json!({"kind": "chatgpt_account", "account": "first", "name": "ChatGPT"}),
            json!({"baseUrl": url(backup, "/v1"), "token": "fixture-token"}),
        ] {
            loopback::update(&gateway, &dir, test_support::form(provider));
        }
        Self::over(dir, gateway, adjust).await
    }
    async fn over(
        dir: tempfile::TempDir,
        gateway: Gateway,
        adjust: impl FnOnce(&mut Settings),
    ) -> Self {
        let mut settings = Settings {
            max_retries: 3,
            capacity_retry_seconds: 1,
            websocket_retry_seconds: 1,
            queue_seconds: 1,
            rate_limit_seconds: 1,
            first_byte_seconds: 30,
            idle_seconds: 30,
            failure_threshold: 10,
            transient_failure_threshold: 10,
            ..gateway.view().settings
        };
        adjust(&mut settings);
        let rig = Self { dir, gateway };
        rig.edit(Edit::Settings { settings });
        for index in 0..rig.gateway.view().providers.len() {
            rig.edit(Edit::RpmProvider {
                id: rig.id(index),
                max_rpm: 0,
            });
        }
        loopback::start(&rig.gateway, &rig.dir).await;
        rig
    }
    fn edit(&self, edit: Edit) {
        loopback::update(&self.gateway, &self.dir, edit);
    }
    fn id(&self, index: usize) -> String {
        self.gateway.view().providers[index].id.clone()
    }
    fn queue(&self, index: usize, queued: bool) {
        self.edit(Edit::QueueProvider {
            id: self.id(index),
            queued,
        });
    }
    fn policy(&self, index: usize, handoff_after_compaction: bool, take_new_threads: bool) {
        self.edit(Edit::TakeoverProvider {
            id: self.id(index),
            handoff_after_compaction: Some(handoff_after_compaction),
            take_new_threads: Some(take_new_threads),
        });
    }
    /// Sends `body` in the thread and hears the answer out.
    fn asking(&self, wire: Wire, body: Value) -> JoinHandle<Answer> {
        let gateway = self.gateway.clone();
        tokio::spawn(async move {
            match wire {
                Wire::Http => {
                    let response = loopback::request(&gateway, THREAD, body.to_string()).await;
                    Answer {
                        code: response.status().as_u16(),
                        text: String::from_utf8_lossy(&loopback::response_bytes(response).await)
                            .into_owned(),
                    }
                }
                Wire::Socket => {
                    let mut socket = ws_client(&gateway, THREAD).await;
                    turn(&mut socket, body).await
                }
            }
        })
    }
    async fn ask(&self, wire: Wire, body: Value) -> Answer {
        self.asking(wire, body).await.unwrap()
    }
    /// Sends the thread's first request, which makes the first provider its
    /// owner.
    async fn owned(&self) {
        let answer = self.ask(Wire::Http, first()).await;
        assert!(answer.served(), "{answer:?}");
        settled(&self.gateway).await;
        assert_eq!(self.owner(), Some(self.id(0)));
    }
    /// Has the first provider, a `Step::ServeOne`, serve the thread once:
    /// over a socket, on the connection that comes back, whose upstream side
    /// is closed since.
    async fn served_once(&self, wire: Wire) -> Option<yawc::TcpWebSocket> {
        if wire == Wire::Http {
            self.owned().await;
            return None;
        }
        let mut socket = ws_client(&self.gateway, THREAD).await;
        assert!(turn(&mut socket, first()).await.served());
        settled(&self.gateway).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        Some(socket)
    }
    /// The thread's next request after `served_once`.
    fn going_on(&self, socket: Option<yawc::TcpWebSocket>) -> JoinHandle<Answer> {
        self.going_on_with(socket, followup())
    }
    fn going_on_with(&self, socket: Option<yawc::TcpWebSocket>, body: Value) -> JoinHandle<Answer> {
        match socket {
            None => self.asking(Wire::Http, body),
            Some(mut socket) => tokio::spawn(async move { turn(&mut socket, body).await }),
        }
    }
    fn owner(&self) -> Option<String> {
        self.gateway.0.compaction.owner(&digest(THREAD))
    }
    fn waits(&self) -> usize {
        let view = self.gateway.view();
        view.capacity_retries.len() + view.transient_retries.len()
    }
    fn phase(&self) -> String {
        let pending = self.gateway.view().pending_requests;
        assert_eq!(pending.len(), 1);
        pending[0].phase.clone()
    }
    /// Leaves the provider at `index` one slot and takes it.
    async fn occupy(&self, index: usize) -> Admission {
        self.edit(Edit::ConcurrencyProvider {
            id: self.id(index),
            max_concurrency: 1,
        });
        self.admission(index).await
    }
    async fn admission(&self, index: usize) -> Admission {
        self.gateway
            .0
            .admission
            .acquire(
                &[self.gateway.route(&self.id(index)).unwrap()],
                100,
                &mut Budget::new(1),
            )
            .await
            .unwrap()
    }
    /// Leaves the provider at `index` limited for `wait`.
    fn limit(&self, index: usize, wait: Duration) {
        let id = self.id(index);
        let mut permit = self
            .gateway
            .route(&id)
            .unwrap()
            .provider_circuit
            .acquire()
            .unwrap();
        permit.set_failure_event(events::Record::new(
            Some(ClientId::Codex),
            Some(&id),
            Some(MODEL),
            Reason::RateLimit,
            Action::Returned,
            Some(429),
            Some(1),
        ));
        permit.finish(
            circuit::Outcome::CapacityLimited(Some(wait)),
            &self.gateway.view().settings,
        );
    }
    /// Every event recorded of the requests that ended, oldest first.
    async fn events(&self, service: &events::Service) -> Vec<events::Record> {
        settled(&self.gateway).await;
        let last = events::Record::new(
            Some(ClientId::Codex),
            Some("fixture-barrier"),
            None,
            Reason::ProtocolError,
            Action::Returned,
            Some(599),
            None,
        );
        let id = last.id.clone();
        service.emit(last);
        let all = || service.query(events::Filter::default()).items;
        until(|| all().iter().any(|item| item.record.id == id)).await;
        let mut records: Vec<_> = all()
            .into_iter()
            .map(|item| item.record)
            .filter(|record| record.id != id)
            .collect();
        records.reverse();
        records
    }
}

/// The wait the request's own record of its routing ends with.
fn evidence(record: &crate::usage::model::Record) -> Value {
    let evidence = record.failover_evidence.as_ref().unwrap();
    serde_json::to_value(&evidence.wait).unwrap()
}

#[tokio::test]
async fn the_wait_for_a_threads_owner_is_named_and_counted_as_one() {
    for (frozen, (refusal, phase)) in [false, true]
        .into_iter()
        .flat_map(|frozen| [(CAPACITY, "capacity"), (BROKEN, "retry")].map(|wait| (frozen, wait)))
    {
        for wire in WIRES {
            let owner = upstream([Step::Serve, refusal.clone(), Step::Serve]).await;
            let backup = upstream([Step::Serve]).await;
            let rig = Rig::new(&[&owner, &backup], |s| s.retry_budget_seconds = 30).await;
            rig.owned().await;
            let freeze = &rig.gateway.0.registry.freeze;
            let counted = || {
                let codex = freeze.view().clients.swap_remove(0).status;
                (codex.waiting, codex.queued, codex.draining)
            };
            let pending = rig.asking(wire, followup());
            until(|| rig.waits() == 1).await;
            assert_eq!(rig.phase(), phase, "{wire:?}");
            assert_eq!(counted(), (1, 0, 0), "{wire:?} {phase}");
            // The wait is taken from the request's own time as before.
            let shown = rig.gateway.view().pending_requests.swap_remove(0);
            assert!(matches!(shown.remaining_seconds, Some(26..=30)), "{wire:?}");
            if frozen {
                freeze.set_selected(Some(ClientId::Codex), true).unwrap();
                assert_eq!(counted(), (0, 1, 0), "{wire:?} {phase}");
                until(|| rig.waits() == 0).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(owner.hits(), 2, "{wire:?} {phase}");
                freeze.set_selected(Some(ClientId::Codex), false).unwrap();
            }
            assert!(pending.await.unwrap().served());
            assert_eq!((owner.hits(), backup.hits()), (3, 0), "{wire:?} {phase}");
            settled(&rig.gateway).await;
            assert_eq!(counted(), (0, 0, 0), "{wire:?} {phase}");
        }
    }
}

#[tokio::test]
async fn a_backup_at_its_rate_limit_ends_an_http_request_and_leaves_a_turn_waiting_for_capacity() {
    for wire in WIRES {
        let primary = upstream([CAPACITY, Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&primary, &backup], |_| {}).await;
        rig.edit(Edit::RpmProvider {
            id: rig.id(1),
            max_rpm: 1,
        });
        let mut spent = rig.admission(1).await;
        spent.commit_rpm();
        drop(spent);
        let answer = rig.ask(wire, first()).await;
        assert_eq!(backup.hits(), 0);
        match wire {
            Wire::Http => {
                assert_eq!(answer.code, 429, "{answer:?}");
                assert_eq!(primary.hits(), 1);
            }
            Wire::Socket => {
                assert!(answer.served(), "{answer:?}");
                assert_eq!(primary.hits(), 2);
            }
        }
    }
}

#[tokio::test]
async fn a_backup_without_the_model_leaves_an_http_request_waiting_for_capacity_and_ends_a_turn() {
    for wire in WIRES {
        let primary = upstream([CAPACITY, Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&primary, &backup], |_| {}).await;
        rig.edit(Edit::ModelsProvider {
            id: rig.id(1),
            allowed_models: Some(vec!["fixture-other-model".into()]),
        });
        let answer = rig.ask(wire, first()).await;
        assert_eq!(backup.hits(), 0);
        match wire {
            Wire::Http => {
                assert!(answer.served(), "{answer:?}");
                assert_eq!(primary.hits(), 2);
            }
            Wire::Socket => {
                assert_eq!(
                    (answer.code, answer.text.as_str()),
                    (1008, code::MODEL_NOT_ALLOWED)
                );
                assert_eq!(primary.hits(), 1);
            }
        }
    }
}

#[tokio::test]
async fn an_empty_queue_is_summed_up_for_an_http_request_and_not_for_a_turn() {
    for wire in WIRES {
        let only = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&only], |_| {}).await;
        let (_usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        rig.queue(0, false);
        let answer = rig.ask(wire, first()).await;
        let summed: Vec<_> = rig
            .events(&diagnostics)
            .await
            .into_iter()
            .filter(|record| record.reason == Reason::FailoverExhausted)
            .collect();
        match wire {
            Wire::Http => {
                assert_eq!(answer.code, 503, "{answer:?}");
                assert_eq!(summed.len(), 1);
                assert_eq!(
                    summed[0].details.local_code.as_deref(),
                    Some(code::NO_ELIGIBLE_PROVIDER)
                );
            }
            Wire::Socket => {
                assert_eq!(
                    (answer.code, answer.text.as_str()),
                    (1013, "provider queue is empty")
                );
                assert_eq!(summed.len(), 0);
            }
        }
        assert_eq!(only.hits(), 0);
    }
}

#[tokio::test]
async fn a_thread_policy_closed_during_the_wait_is_told_apart_over_the_two() {
    // Before anything was sent, and once another provider had failed it.
    for (sent, wire) in [false, true]
        .into_iter()
        .flat_map(|sent| WIRES.map(|wire| (sent, wire)))
    {
        let primary = upstream([SPENT]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&primary, &backup], |s| s.queue_seconds = 5).await;
        let (_usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        if !sent {
            rig.queue(0, false);
        }
        let slot = rig.occupy(1).await;
        let pending = rig.asking(wire, first());
        until(|| rig.gateway.view().waiting_requests == 1).await;
        // The provider waited for now takes compacted threads alone.
        rig.policy(1, true, false);
        let answer = pending.await.unwrap();
        drop(slot);
        let rejected: Vec<_> = rig
            .events(&diagnostics)
            .await
            .into_iter()
            .filter(|record| {
                record.details.phase == Some(events::Phase::Admission)
                    && record.details.local_code.as_deref() == Some(code::NO_ELIGIBLE_PROVIDER)
                    && record.reason == Reason::ProtocolError
            })
            .map(|record| (record.model, record.details.message.unwrap()))
            .collect();
        match wire {
            Wire::Http => {
                assert!(!answer.served(), "{answer:?}");
                let told = (Some(MODEL.into()), "没有可接收新线程的供应商".into());
                assert_eq!(rejected, if sent { vec![] } else { vec![told] });
            }
            Wire::Socket => {
                assert_eq!(
                    (answer.code, answer.text.as_str()),
                    (1008, code::NO_ELIGIBLE_PROVIDER)
                );
                assert_eq!(
                    rejected,
                    [(None, "没有符合线程接管策略的供应商".to_owned())],
                    "sent: {sent}"
                );
            }
        }
        assert_eq!((primary.hits(), backup.hits()), (usize::from(sent), 0));
    }
}

#[tokio::test]
async fn an_endpoint_that_cannot_be_kept_leaves_a_thread_unbound_over_http_and_bound_over_a_socket()
{
    for wire in WIRES {
        let only = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&only], |_| {}).await;
        // The first replacement of the file fails on a directory in its place.
        std::fs::create_dir(rig.dir.path().join("endpoint-owners.json")).unwrap();
        let answer = rig.ask(wire, first()).await;
        match wire {
            Wire::Http => {
                assert_eq!(answer.code, 503, "{answer:?}");
                assert_eq!(rig.owner(), None);
            }
            Wire::Socket => {
                assert_eq!(
                    (answer.code, answer.text.as_str()),
                    (1013, code::ENDPOINT_AFFINITY)
                );
                assert_eq!(rig.owner(), Some(rig.id(0)));
            }
        }
        assert_eq!(only.hits(), 0);
    }
}

/// A provider that leaves the queue while the endpoint is chosen, which HTTP
/// does before the thread is bound and a turn once it is. Nothing is between
/// a turn's admission and its binding: what a provider gone just there does
/// is `websocket::tests::a_provider_gone_as_the_thread_is_bound_ends_the_turn`.
#[test]
fn a_provider_gone_as_its_endpoint_is_chosen_leaves_the_request_to_the_queue() {
    // The choice is made on a blocking thread, and there is one to hold.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for wire in WIRES {
            let primary = upstream([Step::Serve]).await;
            let backup = upstream([Step::Serve]).await;
            let rig = Rig::new(&[&primary, &backup], |_| {}).await;
            let (release, held) = std::sync::mpsc::channel::<()>();
            tokio::task::spawn_blocking(move || held.recv());
            let pending = rig.asking(wire, first());
            until(|| rig.gateway.view().providers[0].active_requests == 1).await;
            assert_eq!(
                rig.owner(),
                (wire == Wire::Socket).then(|| rig.id(0)),
                "{wire:?}"
            );
            rig.queue(0, false);
            release.send(()).unwrap();
            let answer = pending.await.unwrap();
            assert!(answer.served(), "{answer:?}");
            assert_eq!((primary.hits(), backup.hits()), (0, 1), "{wire:?}");
            assert_eq!(rig.owner(), Some(rig.id(1)), "{wire:?}");
        }
    });
}

#[tokio::test]
async fn a_circuit_its_owner_opened_moves_an_http_request_on_and_is_waited_on_over_a_socket() {
    for wire in WIRES {
        let owner = upstream([Step::Serve, BROKEN, Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], |s| s.transient_failure_threshold = 1).await;
        rig.owned().await;
        let (usage, _diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        assert!(rig.ask(wire, followup()).await.served());
        assert_eq!((owner.hits(), backup.hits()), (2, 1));
        assert_eq!(
            evidence(&recorded(&usage, 1).await[0]),
            match wire {
                Wire::Http => Value::Null,
                Wire::Socket => json!({"kind": "transient_retry", "seconds": 1}),
            }
        );
    }
}

#[tokio::test]
async fn an_event_of_a_retry_tells_its_wait_and_leaves_the_provider_its_own() {
    let later = Step::RefuseFor(503, r#"{"error":{"message":"fixture 503"}}"#, "2");
    for wire in WIRES {
        let owner = upstream([Step::Serve, later.clone(), BROKEN, CAPACITY, Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], |_| {}).await;
        rig.owned().await;
        let (_usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        let pending = rig.asking(wire, followup());
        // What each failure rests the provider for, whatever is told of it.
        for (hits, rests) in [(2, 1..=2), (3, 0..=0), (4, 1..=1)] {
            until(|| owner.hits() == hits && rig.waits() == 1).await;
            let route = rig.gateway.route(&rig.id(0)).unwrap();
            let rest = route
                .health_for(&super::routing::Requirement::Model(MODEL.into()))
                .retry_in;
            assert!(rests.contains(&rest), "{wire:?}, hit {hits}: {rest}");
        }
        assert!(pending.await.unwrap().served());
        assert_eq!((owner.hits(), backup.hits()), (5, 0));
        let told: Vec<_> = rig
            .events(&diagnostics)
            .await
            .into_iter()
            .map(|record| (record.action, record.details.wait_seconds))
            .collect();
        assert_eq!(
            told,
            [2, 2, 1].map(|seconds| (Action::RetryingSame, Some(seconds))),
            "{wire:?}"
        );
    }
}

/// A thread at a provider that cannot be reached, with nowhere else to go.
struct Cut {
    rig: Rig,
    port: u16,
    backup: Upstream,
}
impl Cut {
    async fn new() -> Self {
        Self::after(Wire::Http).await.0
    }
    /// One whose first request came over `wire`: with the socket it goes on
    /// over, where that is one.
    async fn after(wire: Wire) -> (Self, Option<yawc::TcpWebSocket>) {
        let owner = upstream([Step::ServeOne]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], |s| {
            s.network_probe = true;
            s.network_probe_attempts = 1;
            s.connect_seconds = 1;
            s.queue_seconds = 10;
            s.max_retries = 1;
        })
        .await;
        let socket = rig.served_once(wire).await;
        rig.queue(1, false);
        let port = owner.server.port;
        owner.server.stop().await;
        (Self { rig, port, backup }, socket)
    }
    /// Waits until a request is held for the network, and without a slot.
    async fn held(&self) {
        let held = |request: &super::wait_budget::PendingRequest| {
            request.phase == "held" && request.remaining_seconds.is_none()
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while !self.rig.gateway.view().pending_requests.iter().any(held) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the request was not held");
        assert_eq!(self.rig.gateway.view().providers[0].active_requests, 0);
    }
    /// The network is back.
    async fn mended(&self) -> Upstream {
        upstream_at(self.port, [Step::Serve]).await
    }
}

#[tokio::test]
async fn a_dead_network_is_waited_out_without_a_slot() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Meanwhile {
        Nothing,
        /// Another request takes the provider's only slot.
        Taken,
        /// The provider is reset by hand.
        Reset,
        /// The provider leaves the queue, and another one enters it.
        Replaced,
    }
    use Meanwhile::{Nothing, Replaced, Reset, Taken};
    let run = async |wire: Wire, meanwhile: Meanwhile| {
        let cut = Cut::new().await;
        let pending = cut.rig.asking(wire, followup());
        cut.held().await;
        let slot = match meanwhile {
            Nothing => None,
            Taken => Some(cut.rig.occupy(0).await),
            Reset => {
                cut.rig.edit(Edit::Reset { id: cut.rig.id(0) });
                None
            }
            Replaced => {
                cut.rig.queue(1, true);
                cut.rig.queue(0, false);
                assert!(pending.await.unwrap().served(), "{wire:?}");
                assert_eq!(cut.backup.hits(), 1, "{wire:?}");
                return;
            }
        };
        let owner = cut.mended().await;
        if slot.is_some() {
            // It takes a slot again, as any request does, before it is sent.
            until(|| cut.rig.gateway.view().waiting_requests == 1).await;
            assert_eq!(owner.hits(), 0, "{wire:?}");
            drop(slot);
        }
        let answer = pending.await.unwrap();
        assert!(answer.served(), "{wire:?} {meanwhile:?}: {answer:?}");
        assert_eq!(
            (owner.hits(), cut.backup.hits()),
            (1, 0),
            "{wire:?} {meanwhile:?}"
        );
    };
    futures_util::future::join_all(
        WIRES.into_iter().flat_map(|wire| {
            [Nothing, Taken, Reset, Replaced].map(|meanwhile| run(wire, meanwhile))
        }),
    )
    .await;
}

#[tokio::test]
async fn a_turn_held_for_the_network_is_cancelled_and_the_next_one_served() {
    let cut = Cut::new().await;
    let mut socket = ws_client(&cut.rig.gateway, THREAD).await;
    let mut body = followup();
    body["type"] = "response.create".into();
    for frame in [body, json!({"type": "response.cancel"})] {
        let cancelling = frame["type"] == "response.cancel";
        if cancelling {
            cut.held().await;
        }
        socket
            .send(yawc::Frame::text(frame.to_string()))
            .await
            .unwrap();
    }
    let told = next_data_frame(&mut socket, Duration::from_secs(5)).await;
    assert_eq!(told.as_str(), r#"{"type":"response.cancelled"}"#);
    until(|| cut.rig.gateway.0.links.is_empty()).await;
    let owner = cut.mended().await;
    assert!(turn(&mut socket, followup()).await.served());
    assert_eq!((owner.hits(), cut.backup.hits()), (1, 0));
}

#[tokio::test]
async fn a_thread_that_goes_on_asks_an_owner_that_fails_in_passing_twice_more() {
    struct Case {
        name: &'static str,
        then: Vec<Step>,
        adjust: fn(&mut Settings),
        /// Done to the queue before the turn, and while its owner is waited for.
        before: fn(&Rig),
        waiting: Option<fn(&Rig)>,
        /// What a request that is not served ends with, over each of `WIRES`.
        refused: Option<[u16; 2]>,
        hits: (usize, usize),
        /// The seconds told by each event of a retry at the owner.
        waits: Vec<u64>,
    }
    let case = |name, then: &[Step], hits, waits: &[u64]| Case {
        name,
        then: then.to_vec(),
        adjust: |_| {},
        before: |_| {},
        waiting: None,
        refused: None,
        hits,
        waits: waits.to_vec(),
    };
    let later = Step::RefuseFor(503, r#"{"error":{"message":"fixture 503"}}"#, "3");
    let cases = || {
        [
            case(
                "back after two",
                &[BROKEN, BROKEN, Step::Serve],
                (4, 0),
                &[1, 2],
            ),
            case("not back after two", &[BROKEN], (4, 1), &[1, 2]),
            case(
                "told to come back later",
                &[later.clone(), Step::Serve],
                (3, 0),
                &[3],
            ),
            case("out of capacity", &[CAPACITY, Step::Serve], (3, 0), &[1]),
            case(
                "out of capacity first",
                &[CAPACITY, BROKEN, BROKEN, Step::Serve],
                (5, 0),
                &[1, 1, 2],
            ),
            case("turned away for good", &[SPENT], (2, 1), &[]),
            Case {
                refused: Some([501, 1008]),
                ..case(
                    "turned down after one",
                    &[BROKEN, UNSERVED, Step::Serve],
                    (3, 0),
                    &[1],
                )
            },
            Case {
                adjust: |s| s.transient_failure_threshold = 1,
                ..case("shut by its failure", &[BROKEN], (2, 1), &[])
            },
            Case {
                adjust: |s| s.max_retries = 1,
                refused: Some([500, 1013]),
                ..case("no attempt left", &[BROKEN], (3, 0), &[1])
            },
            Case {
                before: |rig| rig.queue(1, false),
                ..case("alone", &[BROKEN, BROKEN, Step::Serve], (4, 0), &[1, 2])
            },
            Case {
                waiting: Some(|rig| rig.queue(0, false)),
                ..case(
                    "taken out of the queue meanwhile",
                    &[BROKEN, Step::Serve],
                    (2, 1),
                    &[1],
                )
            },
        ]
    };
    let run = async |wire: Wire, case: Case| {
        let owner = upstream([Step::ServeOne].into_iter().chain(case.then)).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], case.adjust).await;
        let socket = rig.served_once(wire).await;
        (case.before)(&rig);
        let (_usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        let pending = rig.going_on(socket);
        if let Some(waiting) = case.waiting {
            until(|| rig.waits() == 1).await;
            assert_eq!(rig.gateway.view().providers[0].active_requests, 0);
            waiting(&rig);
        }
        let answer = pending.await.unwrap();
        let name = format!("{wire:?}, {}", case.name);
        match case.refused {
            None => assert!(answer.served(), "{name}: {answer:?}"),
            Some(codes) => assert_eq!(answer.code, codes[wire as usize], "{name}: {answer:?}"),
        }
        assert_eq!((owner.hits(), backup.hits()), case.hits, "{name}");
        let waits: Vec<_> = rig
            .events(&diagnostics)
            .await
            .into_iter()
            .filter(|record| record.action == Action::RetryingSame)
            .filter_map(|record| record.details.wait_seconds)
            .collect();
        assert_eq!(waits, case.waits, "{name}");
    };
    futures_util::future::join_all(
        WIRES
            .into_iter()
            .flat_map(|wire| cases().map(|case| (wire, case)))
            .map(|(wire, case)| run(wire, case)),
    )
    .await;
}

#[tokio::test]
async fn a_provider_chosen_by_hand_keeps_a_turn_it_fails_in_passing() {
    for wire in WIRES {
        let chosen = upstream([Step::ServeOne, BROKEN, BROKEN, Step::Serve]).await;
        let other = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&chosen, &other], |_| {}).await;
        let socket = rig.served_once(wire).await;
        rig.edit(Edit::Mode {
            mode: "manual".into(),
        });
        let answer = rig.going_on(socket).await.unwrap();
        assert!(answer.served(), "{answer:?}");
        assert_eq!((chosen.hits(), other.hits()), (4, 0), "{wire:?}");
    }
}

#[tokio::test]
async fn a_limit_of_the_owner_lifts_the_queues_deadline_but_for_a_turn_that_follows_another() {
    // With the owner's one slot free, and with it taken for longer than the
    // queue is waited in.
    for (taken, (wire, later)) in [false, true].into_iter().flat_map(|taken| {
        [
            (Wire::Http, false),
            (Wire::Socket, false),
            (Wire::Socket, true),
        ]
        .map(|sent| (taken, sent))
    }) {
        let owner = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner], |_| {}).await;
        rig.owned().await;
        let mut socket = ws_client(&rig.gateway, THREAD).await;
        if later {
            assert!(turn(&mut socket, followup()).await.served());
            settled(&rig.gateway).await;
        }
        let sent = owner.hits();
        let (usage, _diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        let slot = if taken {
            Some(rig.occupy(0).await)
        } else {
            None
        };
        rig.limit(0, Duration::from_secs(1));
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            drop(slot);
        });
        let answer = if later {
            turn(&mut socket, followup()).await
        } else {
            rig.ask(wire, followup()).await
        };
        if taken && later {
            assert_eq!(
                (answer.code, answer.text.as_str()),
                (1013, "provider concurrency full; retry later")
            );
            assert_eq!(owner.hits(), sent);
        } else {
            assert!(answer.served(), "{wire:?} {answer:?}");
            assert_eq!(
                evidence(&recorded(&usage, 1).await[0]),
                if later {
                    Value::Null
                } else {
                    json!({"kind": "capacity_retry", "seconds": 1})
                }
            );
        }
        release.abort();
    }
}

#[tokio::test]
async fn an_errand_goes_to_a_provider_of_new_threads_but_from_a_turn_already_taken() {
    let errand = || {
        let mut body = first();
        body["generate"] = false.into();
        body
    };
    for (wire, refusal, moves) in [
        (Wire::Http, SPENT, true),
        (Wire::Socket, SPENT, true),
        (Wire::Socket, SPENT_EVENT, false),
    ] {
        let primary = upstream([refusal]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&primary, &backup], |_| {}).await;
        rig.policy(1, false, true);
        let answer = rig.ask(wire, errand()).await;
        assert_eq!(answer.served(), moves, "{wire:?} {answer:?}");
        assert_eq!((primary.hits(), backup.hits()), (1, usize::from(moves)));
        if !moves {
            assert_eq!(answer.code, 1013);
            assert!(answer.text.contains("insufficient balance"), "{answer:?}");
        }
    }
}

#[tokio::test]
async fn a_provider_of_new_threads_without_the_model_is_told_of_but_by_a_turn_sent_again() {
    use RoutingDecision::{NewThread, NewThreadModelDenied};
    for (wire, refusal, decisions) in [
        (
            Wire::Http,
            SPENT,
            [NewThreadModelDenied, NewThreadModelDenied],
        ),
        (
            Wire::Socket,
            SPENT,
            [NewThreadModelDenied, NewThreadModelDenied],
        ),
        (Wire::Socket, SPENT_EVENT, [NewThreadModelDenied, NewThread]),
    ] {
        let receiver = upstream([Step::Serve]).await;
        let primary = upstream([refusal]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&receiver, &primary, &backup], |_| {}).await;
        rig.policy(0, false, true);
        rig.edit(Edit::ModelsProvider {
            id: rig.id(0),
            allowed_models: Some(vec!["fixture-other-model".into()]),
        });
        let (usage, _diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        assert!(rig.ask(wire, first()).await.served());
        assert_eq!((receiver.hits(), primary.hits(), backup.hits()), (0, 1, 1));
        let told: Vec<_> = recorded(&usage, 1).await[0]
            .attempts
            .iter()
            .map(|attempt| attempt.routing_decision)
            .collect();
        assert_eq!(told, decisions.map(Some), "{wire:?}");
    }
}

#[tokio::test]
async fn an_owner_reset_by_hand_as_its_attempt_fails_is_asked_again_at_once() {
    for wire in WIRES {
        let release = Arc::new(Semaphore::new(0));
        let owner = upstream([
            Step::Serve,
            Step::Held(release.clone(), Box::new(BROKEN)),
            Step::Serve,
        ])
        .await;
        let backup = upstream([Step::Serve]).await;
        // A wait that is not cut short outlasts the test's.
        let rig = Rig::new(&[&owner, &backup], |_| {}).await;
        rig.owned().await;
        let pending = rig.asking(wire, followup());
        until(|| owner.hits() == 2).await;
        rig.edit(Edit::Reset { id: rig.id(0) });
        let failed = std::time::Instant::now();
        release.add_permits(1);
        assert!(pending.await.unwrap().served());
        assert!(failed.elapsed() < Duration::from_millis(900), "{wire:?}");
        assert_eq!((owner.hits(), backup.hits()), (3, 0));
    }
}

#[tokio::test]
async fn an_owner_reset_by_hand_as_its_limit_is_read_is_not_waited_for() {
    let owner = upstream([Step::Serve]).await;
    let rig = Rig::new(&[&owner], |_| {}).await;
    let id = rig.id(0);
    // The provider as a request reads it: which reset it is after, then how
    // long it is limited for. The reset comes between that and the wait.
    let source = rig.gateway.0.admission.capacity_source(&id);
    rig.limit(0, Duration::from_secs(60));
    let route = rig.gateway.route(&id).unwrap();
    rig.edit(Edit::Reset { id });
    let waited = tokio::time::timeout(
        Duration::from_secs(1),
        rig.gateway.wait_capacity_checked(
            &[source],
            Duration::from_secs(60),
            100,
            true,
            Some(&route),
            None,
        ),
    )
    .await
    .expect("the wait was not cut short");
    assert_eq!(waited, Ok(false));
}

#[tokio::test]
async fn an_owner_reset_by_hand_takes_the_turns_waiting_for_its_limit() {
    for (wire, later) in [
        (Wire::Http, false),
        (Wire::Socket, false),
        (Wire::Socket, true),
    ] {
        let owner = upstream([Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], |_| {}).await;
        rig.owned().await;
        let mut socket = ws_client(&rig.gateway, THREAD).await;
        if later {
            assert!(turn(&mut socket, followup()).await.served());
            settled(&rig.gateway).await;
        }
        rig.limit(0, Duration::from_secs(60));
        let reset = async {
            until(|| rig.waits() == 1).await;
            rig.edit(Edit::Reset { id: rig.id(0) });
        };
        let answered = async {
            if later {
                turn(&mut socket, followup()).await
            } else {
                rig.ask(wire, followup()).await
            }
        };
        let (answer, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(answered, reset)
        })
        .await
        .expect("the reset did not end the wait");
        assert!(answer.served(), "{wire:?} {answer:?}");
        assert_eq!(backup.hits(), 0);
    }
}

#[tokio::test]
async fn a_provider_that_turned_a_request_away_is_asked_again_once_it_is_edited() {
    for (edited, wire) in [false, true]
        .into_iter()
        .flat_map(|edited| WIRES.map(|wire| (edited, wire)))
    {
        let primary = upstream([SPENT, Step::Serve]).await;
        let backup = upstream([CAPACITY, Step::Serve]).await;
        let rig = Rig::new(&[&primary, &backup], |_| {}).await;
        let pending = rig.asking(wire, first());
        // Both have failed it, and the one that may recover is waited for.
        until(|| rig.waits() == 1).await;
        if edited {
            rig.edit(test_support::form(json!({
                "id": rig.id(0),
                "baseUrl": format!("http://127.0.0.1:{}/v1", primary.server.port),
                "token": "fixture-other-token",
            })));
        }
        let answer = pending.await.unwrap();
        assert!(answer.served(), "{wire:?} {answer:?}");
        assert_eq!(
            (primary.hits(), backup.hits()),
            if edited { (2, 1) } else { (1, 2) },
            "{wire:?}"
        );
    }
}

#[tokio::test]
async fn a_part_of_a_second_to_wait_is_told_as_a_whole_one() {
    let later = Step::RefuseFor(503, r#"{"error":{"message":"fixture 503"}}"#, "1.2");
    for (wire, goes_on) in [
        (Wire::Http, false),
        (Wire::Socket, false),
        (Wire::Socket, true),
    ] {
        let owner = upstream([Step::ServeOne, later.clone(), Step::Serve]).await;
        let rig = Rig::new(&[&owner], |_| {}).await;
        let socket = if goes_on {
            rig.served_once(wire).await
        } else {
            rig.owned().await;
            None
        };
        let (usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
        let answer = if goes_on {
            rig.going_on(socket).await.unwrap()
        } else {
            rig.ask(wire, followup()).await
        };
        assert!(answer.served(), "{wire:?} {answer:?}");
        assert_eq!(
            evidence(&recorded(&usage, 1).await[0]),
            json!({"kind": "transient_retry", "seconds": 2}),
            "{wire:?}, goes on: {goes_on}"
        );
        let told: Vec<_> = rig
            .events(&diagnostics)
            .await
            .into_iter()
            .map(|record| (record.action, record.details.wait_seconds))
            .collect();
        assert_eq!(
            told,
            [(Action::RetryingSame, Some(2))],
            "{wire:?}, goes on: {goes_on}"
        );
    }
}

#[tokio::test]
async fn a_limit_its_owner_is_already_under_is_told_as_the_wait_it_is() {
    for (wire, later) in [
        (Wire::Http, false),
        (Wire::Socket, false),
        (Wire::Socket, true),
    ] {
        let owner = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner], |s| s.queue_seconds = 10).await;
        let socket = if later {
            rig.served_once(wire).await
        } else {
            rig.owned().await;
            None
        };
        let slot = rig.occupy(0).await;
        rig.limit(0, Duration::from_secs(1));
        let pending = if later {
            rig.going_on(socket)
        } else {
            rig.asking(wire, followup())
        };
        until(|| rig.waits() == 1).await;
        assert_eq!(rig.phase(), "capacity", "{wire:?}, later: {later}");
        // The limit is over, and its one slot another's.
        until(|| rig.waits() == 0 && rig.gateway.view().waiting_requests == 1).await;
        assert_eq!(rig.phase(), "admission", "{wire:?}, later: {later}");
        drop(slot);
        assert!(pending.await.unwrap().served(), "{wire:?}, later: {later}");
    }
}

#[tokio::test]
async fn a_turn_that_follows_a_response_asks_its_provider_twice_more_and_no_other() {
    struct Case {
        then: &'static [Step],
        adjust: fn(&mut Settings),
        served: bool,
        hits: usize,
    }
    let case = |case: Case| async move {
        let owner = upstream([Step::ServeOne].iter().chain(case.then).cloned()).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], case.adjust).await;
        let socket = rig.served_once(Wire::Socket).await;
        let answer = rig.going_on_with(socket, following()).await.unwrap();
        assert_eq!(answer.served(), case.served, "{answer:?}");
        assert_eq!((owner.hits(), backup.hits()), (case.hits, 0));
    };
    tokio::join!(
        // Long before a turn cut off would be connected again.
        case(Case {
            then: &[BROKEN, BROKEN, Step::Serve],
            adjust: |s| s.websocket_retry_seconds = 60,
            served: true,
            hits: 4,
        }),
        case(Case {
            then: &[BROKEN],
            adjust: |_| {},
            served: false,
            hits: 5,
        }),
    );
}

#[tokio::test]
async fn a_turn_cut_off_before_its_first_event_asks_a_provider_that_then_fails_twice_more() {
    let owner = upstream([Step::ServeOne, Step::Cut, BROKEN, BROKEN, Step::Serve]).await;
    let backup = upstream([Step::Serve]).await;
    let rig = Rig::new(&[&owner, &backup], |_| {}).await;
    let socket = rig.served_once(Wire::Socket).await;
    let (_usage, diagnostics) = attach_observers(&rig.dir, &rig.gateway);
    assert!(rig.going_on(socket).await.unwrap().served());
    assert_eq!((owner.hits(), backup.hits()), (5, 0));
    let told: Vec<_> = rig
        .events(&diagnostics)
        .await
        .into_iter()
        .map(|record| (record.action, record.details.wait_seconds))
        .collect();
    assert_eq!(
        told,
        [
            (Action::Reconnecting, Some(1)),
            (Action::RetryingSame, Some(1)),
            (Action::RetryingSame, Some(2)),
        ]
    );
}

#[tokio::test]
async fn a_request_asks_its_owner_twice_more_whatever_else_it_waits_for() {
    const LIMITED: Step = Step::Event(loopback::TEMPORARY_429);
    for (wire, limited) in [(Wire::Http, CAPACITY), (Wire::Socket, LIMITED)] {
        let owner = upstream([Step::Serve, BROKEN, limited, BROKEN, BROKEN, Step::Serve]).await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::new(&[&owner, &backup], |_| {}).await;
        rig.owned().await;
        assert!(rig.ask(wire, followup()).await.served());
        assert_eq!((owner.hits(), backup.hits()), (5, 1), "{wire:?}");
    }
}

#[tokio::test]
async fn a_thread_that_goes_on_over_a_dead_network_goes_to_another_provider_at_once() {
    for wire in WIRES {
        let (cut, socket) = Cut::after(wire).await;
        cut.rig.queue(1, true);
        let (_usage, diagnostics) = attach_observers(&cut.rig.dir, &cut.rig.gateway);
        assert!(cut.rig.going_on(socket).await.unwrap().served(), "{wire:?}");
        assert_eq!(cut.backup.hits(), 1, "{wire:?}");
        let failed = cut
            .rig
            .events(&diagnostics)
            .await
            .into_iter()
            .filter(|record| record.reason == Reason::Network)
            .count();
        assert_eq!(failed, 1, "{wire:?}");
    }
}

#[tokio::test]
async fn a_turn_that_goes_on_is_held_for_the_network_where_it_may_go_nowhere_else() {
    // The owner is the whole queue; the turn follows a response of its own.
    let run = async |body: Value, alone: bool| {
        let (cut, socket) = Cut::after(Wire::Socket).await;
        cut.rig.queue(1, !alone);
        let pending = cut.rig.going_on_with(socket, body);
        cut.held().await;
        let owner = cut.mended().await;
        assert!(pending.await.unwrap().served());
        assert_eq!((owner.hits(), cut.backup.hits()), (1, 0));
    };
    tokio::join!(run(followup(), true), run(following(), false));
}

#[tokio::test]
async fn a_turn_that_goes_on_is_cancelled_while_it_is_held_and_the_next_one_served() {
    let (cut, socket) = Cut::after(Wire::Socket).await;
    let mut socket = socket.unwrap();
    let mut body = followup();
    body["type"] = "response.create".into();
    socket
        .send(yawc::Frame::text(body.to_string()))
        .await
        .unwrap();
    cut.held().await;
    socket
        .send(yawc::Frame::text(r#"{"type":"response.cancel"}"#))
        .await
        .unwrap();
    let told = next_data_frame(&mut socket, Duration::from_secs(5)).await;
    assert_eq!(told.as_str(), r#"{"type":"response.cancelled"}"#);
    until(|| cut.rig.gateway.0.links.is_empty()).await;
    let owner = cut.mended().await;
    assert!(turn(&mut socket, followup()).await.served());
    assert_eq!((owner.hits(), cut.backup.hits()), (1, 0));
}

#[tokio::test]
async fn a_turn_goes_on_as_the_login_its_connection_was_opened_as_or_not_at_all() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Wait {
        /// None: the login changes between the turns.
        None,
        /// The short one after the provider failed in passing.
        Retry,
        /// The one after the turn was cut off.
        Reconnect,
        /// The one for a limit the provider is already under.
        Limit,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        /// The provider is bound to another login.
        Bound,
        /// Another user is signed in under the login it is bound to.
        SignedIn,
        /// The login is the same user's, renewed.
        Renewed,
    }
    let run = async |wait: Wait, change: Change| {
        let then = match wait {
            Wait::None | Wait::Limit => vec![],
            Wait::Retry => vec![BROKEN],
            Wait::Reconnect => vec![Step::Cut],
        };
        let sent = 1 + then.len();
        let owner = upstream(
            [Step::ServeOne]
                .into_iter()
                .chain(then)
                .chain([Step::Serve]),
        )
        .await;
        let backup = upstream([Step::Serve]).await;
        let rig = Rig::signed_in(&owner, &backup, |s| {
            s.queue_seconds = 10;
            s.websocket_retry_seconds = 2;
        })
        .await;
        let socket = rig.served_once(Wire::Socket).await;
        let changed = || {
            let later = crate::storage::now_secs() + 7200;
            match change {
                Change::Bound => rig.edit(test_support::form(json!({
                    "id": rig.id(0),
                    "kind": "chatgpt_account",
                    "account": "second",
                    "token": "",
                }))),
                Change::SignedIn => save_vault(rig.dir.path(), &[("first", "beta", later)]),
                Change::Renewed => save_vault(rig.dir.path(), &[("first", "alpha", later)]),
            }
        };
        if wait == Wait::Limit {
            rig.limit(0, Duration::from_secs(1));
        }
        if wait == Wait::None {
            changed();
        }
        let pending = rig.going_on(socket);
        if wait != Wait::None {
            until(|| rig.waits() + rig.gateway.view().websocket_retries.len() == 1).await;
            changed();
        }
        let answer = pending.await.unwrap();
        let name = format!("{wait:?}, {change:?}: {answer:?}");
        if change == Change::Renewed {
            assert!(answer.served(), "{name}");
            assert_eq!((owner.hits(), backup.hits()), (sent + 1, 0), "{name}");
        } else {
            assert_eq!(
                (answer.code, answer.text.as_str()),
                (1008, code::ACCOUNT),
                "{name}"
            );
            assert_eq!((owner.hits(), backup.hits()), (sent, 0), "{name}");
        }
    };
    futures_util::future::join_all(
        [Wait::None, Wait::Retry, Wait::Reconnect, Wait::Limit]
            .into_iter()
            .flat_map(|wait| {
                [Change::Bound, Change::SignedIn, Change::Renewed].map(|change| run(wait, change))
            }),
    )
    .await;
}
