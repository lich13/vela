use super::*;
use crate::{
    gateway::ClientId,
    instances::{Connection, Kind, Machine as Listed},
    notice::Notices,
    remote::Transport,
    storage::AppError,
    wire,
};
use std::sync::atomic::{AtomicBool, Ordering};

const TOKYO: &str = "tokyo";
const OSAKA: &str = "osaka";

/// The Velas behind the aliases, in place of `ssh`, and the rest of the app.
/// An alias is the id of its machine.
struct Fleet {
    notices: HashMap<&'static str, Notices>,
    /// Those that know no notices.
    old: Mutex<Vec<&'static str>>,
    down: Mutex<Vec<&'static str>>,
    /// Every dial, and when after the start.
    dialed: Mutex<Vec<(String, u64)>>,
    lines: Mutex<Vec<(String, AbortHandle)>>,
    heard: Mutex<Vec<(String, Sent)>>,
    gone: Mutex<Vec<String>>,
    offline: AtomicBool,
    started: Instant,
}
impl Fleet {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            notices: [TOKYO, OSAKA].map(|id| (id, Notices::default())).into(),
            old: Mutex::default(),
            down: Mutex::default(),
            dialed: Mutex::default(),
            lines: Mutex::default(),
            heard: Mutex::default(),
            gone: Mutex::default(),
            offline: AtomicBool::new(false),
            started: Instant::now(),
        })
    }
    fn links(self: &Arc<Self>) -> Arc<Links> {
        let fleet = self.clone();
        let dialer: Dialer = Arc::new(move |alias, _| {
            let at = fleet.started.elapsed().as_secs();
            fleet.dialed.lock().push((alias.into(), at));
            if fleet.down.lock().contains(&alias) {
                return Err(AppError::new(remote::SSH, "fixture: down"));
            }
            let (near, far) = tokio::io::duplex(64 * 1024);
            let served = tokio::spawn(serve(fleet.clone(), alias.to_owned(), far));
            let mut lines = fleet.lines.lock();
            lines.push((alias.into(), served.abort_handle()));
            let (reader, writer) = tokio::io::split(near);
            Ok(Transport {
                reader: Box::new(reader),
                writer: Box::new(writer),
                ended: Box::pin(async { "fixture: closed".to_string() }),
            })
        });
        Links::new(dialer, Arc::new(Reached(self.clone())))
    }
    fn tell(&self, id: &str, reason: Reason) {
        self.notices[id].tell(Notice::new(reason, Some(ClientId::Codex)));
    }
    /// The machines a connection for notices is open to.
    async fn listening(&self) -> Vec<String> {
        settle().await;
        let lines = self.lines.lock();
        let open = lines.iter().filter(|(_, line)| !line.is_finished());
        open.map(|(id, _)| id.clone()).collect()
    }
    /// What was heard since this was last asked, as machine and number.
    async fn heard(&self) -> Vec<(String, u64)> {
        settle().await;
        let heard = std::mem::take(&mut *self.heard.lock());
        heard
            .into_iter()
            .map(|(id, s)| (id, s.notice.seq))
            .collect()
    }
    /// The same of what is of this machine's own making.
    async fn said(&self) -> Vec<(String, Reason, State)> {
        settle().await;
        let heard = std::mem::take(&mut *self.heard.lock());
        heard
            .into_iter()
            .map(|(id, s)| (id, s.notice.reason, s.notice.state))
            .collect()
    }
    fn cut(&self, id: &str) {
        self.lines.lock().retain(|(alias, line)| {
            if alias == id {
                line.abort();
            }
            alias != id
        });
    }
}
async fn serve(fleet: Arc<Fleet>, id: String, mut stream: tokio::io::DuplexStream) {
    let Ok(Some(request)) = wire::read::<wire::Request>(&mut stream).await else {
        return;
    };
    assert_eq!(request.command, wire::WATCH_NOTICES);
    assert!(request.internal);
    if fleet.old.lock().contains(&id.as_str()) {
        let refused = wire::Reply::Answer {
            id: request.id,
            result: None,
            error: Some(crate::rpc::unsupported()),
        };
        let _ = wire::write(&mut stream, &refused).await;
        let _ = wire::read::<wire::Request>(&mut stream).await;
        return;
    }
    let notices = &fleet.notices[id.as_str()];
    let mut told = notices.subscribe();
    let missed = notices.missed(&serde_json::from_value(request.args).unwrap());
    let answer = wire::Reply::Answer {
        id: request.id,
        result: serde_json::to_value(missed).ok(),
        error: None,
    };
    if wire::write(&mut stream, &answer).await.is_err() {
        return;
    }
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (asked, mut asks) = tokio::sync::mpsc::unbounded_channel();
    let reading = async {
        while let Ok(Some(request)) = wire::read::<wire::Request>(&mut reader).await {
            let _ = asked.send(request.id);
        }
    };
    let writing = async {
        loop {
            let reply = tokio::select! {
                Ok(notice) = told.recv() => wire::Reply::Event {
                    event: wire::NOTICE.into(),
                    payload: serde_json::to_value(Sent {
                        run: notices.run().into(),
                        notice,
                    })
                    .unwrap(),
                },
                // All it is asked for from here on is a sign of life.
                Some(id) = asks.recv() => wire::Reply::Answer {
                    id,
                    result: None,
                    error: Some(crate::rpc::unsupported()),
                },
            };
            if wire::write(&mut writer, &reply).await.is_err() {
                return;
            }
        }
    };
    tokio::select! { _ = writing => {}, _ = reading => {} }
}
struct Reached(Arc<Fleet>);
impl Host for Reached {
    fn hear(&self, machine: &str, sent: Sent) {
        self.0.heard.lock().push((machine.into(), sent));
    }
    fn gone(&self, machine: &str) {
        self.0.gone.lock().push(machine.into());
    }
    fn ask(&self, machine: String, since: Since) -> Asked {
        let fleet = self.0.clone();
        Box::pin(async move {
            if fleet.old.lock().contains(&machine.as_str()) {
                return Err(crate::rpc::unsupported());
            }
            Ok(fleet.notices[machine.as_str()].missed(&since))
        })
    }
    fn online(&self) -> bool {
        !self.0.offline.load(Ordering::SeqCst)
    }
}

/// The instances with `active` selected, the servers `ids` beside this one.
fn selected(active: &str, status: Status, ids: &[&str]) -> InstanceState {
    let machine = |id: &&str| Listed {
        id: id.to_string(),
        name: id.to_string(),
        kind: Kind::Linux,
        ssh_host: id.to_string(),
        fallback_host: None,
        use_sudo: false,
    };
    InstanceState {
        revision: String::new(),
        active: active.into(),
        machines: ids.iter().map(machine).collect(),
        connection: Connection {
            status,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    }
}
async fn settle() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}
async fn after(time: Duration) {
    tokio::time::sleep(time).await;
    settle().await;
}

#[tokio::test(start_paused = true)]
async fn only_the_machines_not_shown_have_a_connection_of_their_own_and_only_while_wanted() {
    let fleet = Fleet::new();
    let links = fleet.links();
    let both = [TOKYO, OSAKA];
    links.state(&selected(LOCAL, Status::Local, &both));
    assert!(fleet.listening().await.is_empty());
    links.wanted(true);
    let mut listening = fleet.listening().await;
    listening.sort();
    assert_eq!(listening, [OSAKA, TOKYO]);

    links.state(&selected(TOKYO, Status::Connected, &both));
    assert_eq!(fleet.listening().await, [OSAKA]);
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    assert!(fleet.listening().await.is_empty());
    assert_eq!(*fleet.gone.lock(), [OSAKA]);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    assert_eq!(fleet.listening().await, [TOKYO]);

    // What happens while nobody wants to know is no news later.
    links.wanted(false);
    assert!(fleet.listening().await.is_empty());
    fleet.tell(TOKYO, Reason::ConfigTaken);
    links.wanted(true);
    assert_eq!(fleet.listening().await, [TOKYO]);
    assert!(fleet.heard().await.is_empty());
    fleet.tell(TOKYO, Reason::ResumeFailed);
    assert_eq!(fleet.heard().await, [(TOKYO.to_string(), 2)]);
}

#[tokio::test(start_paused = true)]
async fn switching_loses_no_notice_and_none_is_shown_twice() {
    let fleet = Fleet::new();
    let links = fleet.links();
    let ids = [TOKYO];
    let event = |seq: u64, reason| {
        let sent = Sent {
            run: fleet.notices[TOKYO].run().into(),
            notice: Notice {
                seq,
                ..Notice::new(reason, Some(ClientId::Codex))
            },
        };
        links.heard(TOKYO, serde_json::to_value(sent).unwrap());
    };
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &ids));
    settle().await;
    fleet.tell(TOKYO, Reason::ConfigTaken);
    settle().await;

    // One is told of as the windows' own connection takes over, before that
    // is asked for what it missed.
    links.state(&selected(TOKYO, Status::Connected, &ids));
    fleet.tell(TOKYO, Reason::LoginExpired);
    event(2, Reason::LoginExpired);
    settle().await;
    fleet.tell(TOKYO, Reason::PortInUse);
    event(3, Reason::PortInUse);

    // That connection is lost and comes back.
    links.state(&selected(TOKYO, Status::Connecting, &ids));
    fleet.tell(TOKYO, Reason::ResumeFailed);
    links.state(&selected(TOKYO, Status::Connected, &ids));
    settle().await;

    // And the machine is switched away from.
    links.state(&selected(LOCAL, Status::Local, &ids));
    fleet.tell(TOKYO, Reason::NoProvider);
    settle().await;
    fleet.tell(TOKYO, Reason::KeyRejected);
    let mut numbers: Vec<_> = fleet.heard().await.iter().map(|(_, seq)| *seq).collect();
    numbers.sort_unstable();
    // The second came both ways, which the book tells by its number.
    assert_eq!(numbers, [1, 2, 2, 3, 4, 5, 6]);
}

#[tokio::test(start_paused = true)]
async fn a_vela_that_knows_no_notices_is_asked_once() {
    let fleet = Fleet::new();
    fleet.old.lock().push(TOKYO);
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    after(Duration::from_secs(3600)).await;
    assert_eq!(fleet.dialed.lock().len(), 1);
    assert!(fleet.listening().await.is_empty());
    // It does not say so again by being shown.
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    settle().await;
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    after(Duration::from_secs(3600)).await;
    assert_eq!(fleet.dialed.lock().len(), 1);

    // It was updated since, as its connection shows when it is next shown.
    fleet.old.lock().clear();
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    settle().await;
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    assert_eq!(fleet.listening().await, [TOKYO]);
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_does_not_answer_is_dialed_ever_less_often() {
    let fleet = Fleet::new();
    fleet.down.lock().push(TOKYO);
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    after(Duration::from_secs(1200)).await;
    let at =
        |fleet: &Fleet| -> Vec<u64> { fleet.dialed.lock().iter().map(|(_, at)| *at).collect() };
    assert_eq!(at(&fleet), [0, 1, 6, 21, 81, 201, 501, 801, 1101]);

    // One that lasted has the waits begin anew, and tells what was missed.
    fleet.down.lock().clear();
    after(Duration::from_secs(300)).await;
    assert_eq!(fleet.listening().await, [TOKYO]);
    fleet.tell(TOKYO, Reason::ConfigTaken);
    fleet.heard().await;
    fleet.cut(TOKYO);
    fleet.tell(TOKYO, Reason::ResumeFailed);
    fleet.dialed.lock().clear();
    after(Duration::from_secs(1)).await;
    assert_eq!(fleet.dialed.lock().len(), 1);
    assert_eq!(fleet.heard().await, [(TOKYO.to_string(), 2)]);
}

#[tokio::test(start_paused = true)]
async fn a_machine_out_of_reach_for_five_minutes_is_told_of_until_it_is_back() {
    let fleet = Fleet::new();
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO, OSAKA]));
    after(Duration::from_secs(600)).await;
    fleet.down.lock().push(TOKYO);
    fleet.cut(TOKYO);
    after(Duration::from_secs(290)).await;
    assert_eq!(fleet.said().await, []);
    after(Duration::from_secs(1000)).await;
    let told = |state| (TOKYO.to_string(), Reason::InstanceUnreachable, state);
    assert_eq!(fleet.said().await, [told(State::Raised)]);
    fleet.down.lock().clear();
    after(Duration::from_secs(300)).await;
    assert_eq!(fleet.said().await, [told(State::Cleared)]);

    // So is the one shown, whose dials are not seen from here.
    links.state(&selected(TOKYO, Status::Connecting, &[TOKYO, OSAKA]));
    links.state(&selected(TOKYO, Status::Offline, &[TOKYO, OSAKA]));
    after(Duration::from_secs(400)).await;
    assert_eq!(fleet.said().await, [told(State::Raised)]);
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO, OSAKA]));
    assert_eq!(fleet.said().await, [told(State::Cleared)]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_said_of_the_machines_while_this_one_has_no_network() {
    let fleet = Fleet::new();
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO, OSAKA]));
    settle().await;
    // Every one of them at once.
    fleet.down.lock().extend([TOKYO, OSAKA]);
    fleet.cut(TOKYO);
    fleet.cut(OSAKA);
    after(Duration::from_secs(7200)).await;
    assert_eq!(fleet.said().await, []);
    // The first is back; the other has its time from then on.
    fleet.down.lock().retain(|id| *id == OSAKA);
    after(Duration::from_secs(299)).await;
    assert_eq!(fleet.said().await, []);
    after(Duration::from_secs(600)).await;
    let told = (
        OSAKA.to_string(),
        Reason::InstanceUnreachable,
        State::Raised,
    );
    assert_eq!(fleet.said().await, [told]);

    // With one machine alone there is only the way out to go by.
    let fleet = Fleet::new();
    let links = fleet.links();
    fleet.offline.store(true, Ordering::SeqCst);
    fleet.down.lock().push(TOKYO);
    links.wanted(true);
    links.state(&selected(LOCAL, Status::Local, &[TOKYO]));
    after(Duration::from_secs(7200)).await;
    assert_eq!(fleet.said().await, []);

    // One that refused is dialed no more, and does not count.
    let fleet = Fleet::new();
    let links = fleet.links();
    let nagoya = "nagoya";
    fleet.down.lock().extend([TOKYO, OSAKA]);
    links.wanted(true);
    links.state(&selected(nagoya, Status::Offline, &[TOKYO, OSAKA, nagoya]));
    links.refused(nagoya);
    let refused = (nagoya.into(), Reason::InstanceRefused, State::Raised);
    assert_eq!(fleet.said().await, [refused]);
    after(Duration::from_secs(7200)).await;
    assert_eq!(fleet.said().await, []);
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_refused_is_told_of_until_it_is_back() {
    let fleet = Fleet::new();
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(TOKYO, Status::Offline, &[TOKYO]));
    links.refused(TOKYO);
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    let told = |state| (TOKYO.to_string(), Reason::InstanceRefused, state);
    assert_eq!(
        fleet.said().await,
        [told(State::Raised), told(State::Cleared)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_refusal_takes_the_place_of_a_machine_out_of_reach_and_ends_with_one_word() {
    let told = |reason, state| (TOKYO.to_string(), reason, state);
    // Lost, and refused before it was out of reach for long: it is not said
    // to be dialed on.
    let fleet = Fleet::new();
    let links = fleet.links();
    links.wanted(true);
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    settle().await;
    links.state(&selected(TOKYO, Status::Connecting, &[TOKYO]));
    links.refused(TOKYO);
    links.state(&selected(TOKYO, Status::Offline, &[TOKYO]));
    after(Duration::from_secs(3600)).await;
    let refused = told(Reason::InstanceRefused, State::Raised);
    assert_eq!(fleet.said().await, std::slice::from_ref(&refused));
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    let back = told(Reason::InstanceRefused, State::Cleared);
    assert_eq!(fleet.said().await, std::slice::from_ref(&back));

    // Refused after it was said to be out of reach.
    links.state(&selected(TOKYO, Status::Connecting, &[TOKYO]));
    after(Duration::from_secs(400)).await;
    let unreachable = told(Reason::InstanceUnreachable, State::Raised);
    assert_eq!(fleet.said().await, [unreachable]);
    links.refused(TOKYO);
    links.state(&selected(TOKYO, Status::Connected, &[TOKYO]));
    assert_eq!(fleet.said().await, [refused, back]);
}
