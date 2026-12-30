//! Hears what the machines on the list have to notify of. The selected one
//! tells it over the connection the windows use; every other one over a
//! connection of its own that carries nothing else. Whichever it is, what was
//! missed between two connections is asked for by its number.
//!
//! Whether a machine can be reached at all is told of from here too. None of
//! this reaches into how the selected machine is dialed again.
use crate::{
    errors::code,
    instances::{InstanceState, Status, LOCAL},
    notice::{Missed, Notice, Reason, Sent, Since, State},
    remote::{self, Dialer, Target},
    storage::Result,
};
use parking_lot::Mutex;
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{task::AbortHandle, time::Instant};

/// The seconds waited before each dial that follows a failed one. The last is
/// waited before every later one.
const REDIAL: [u64; 6] = [1, 5, 15, 60, 120, 300];
/// A connection that lasted this long was no failure: the waits begin anew.
const LASTED: Duration = Duration::from_secs(60);
/// How long a machine is out of reach before that is told of.
const UNREACHABLE: Duration = Duration::from_secs(5 * 60);
/// Between two looks at how long each has been.
const LOOK: Duration = Duration::from_secs(60);

/// Where what is heard goes, and what is asked of the rest of the app.
pub(crate) trait Host: Send + Sync + 'static {
    fn hear(&self, machine: &str, sent: Sent);
    /// The machine is no longer on the list, or is another one now.
    fn gone(&self, machine: &str);
    /// What the selected `machine` told since, over its own connection.
    fn ask(&self, machine: String, since: Since) -> Asked;
    /// Whether this machine is on any network.
    fn online(&self) -> bool;
}
pub(crate) type Asked = Pin<Box<dyn Future<Output = Result<Missed>> + Send>>;

struct Machine {
    target: Target,
    /// Up to where it was heard.
    since: Since,
    /// What comes now goes on from `since`: what was missed before it has
    /// been asked for.
    caught_up: bool,
    /// Its Vela knows no notices. It is left alone until one that does
    /// answers as the selected machine, or Vela starts over.
    old: bool,
    /// The connection of its own, or the wait for the next.
    link: Option<AbortHandle>,
    /// Out of reach since, and whether it was dialed in vain meanwhile.
    down: Option<Instant>,
    tried: bool,
    /// What was told of it last, until it is back.
    told: Option<Reason>,
}
impl Machine {
    fn new(target: Target) -> Self {
        Self {
            target,
            since: Since::default(),
            caught_up: false,
            old: false,
            link: None,
            down: None,
            tried: false,
            told: None,
        }
    }
    fn unlink(&mut self) {
        if let Some(link) = self.link.take() {
            link.abort();
        }
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        self.unlink();
    }
}

#[derive(Default)]
struct Inner {
    /// Whether the user wants to be told of anything a machine tells.
    wanted: bool,
    machines: HashMap<String, Machine>,
    /// The selected machine, and whether its connection is up.
    selected: Option<(String, bool)>,
}

pub(crate) struct Links {
    me: Weak<Self>,
    dialer: Dialer,
    host: Arc<dyn Host>,
    inner: Mutex<Inner>,
}
impl Links {
    /// Needs the tokio runtime. Nothing is dialed until `wanted`.
    pub(crate) fn new(dialer: Dialer, host: Arc<dyn Host>) -> Arc<Self> {
        let links = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            dialer,
            host,
            inner: Mutex::default(),
        });
        let looking = Arc::downgrade(&links);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(links) = looking.upgrade() else {
                    return;
                };
                links.look();
            }
        });
        links
    }

    /// Whether anything a machine tells of is to be shown. What happened
    /// while it was not is no news later.
    pub(crate) fn wanted(&self, wanted: bool) {
        let mut inner = self.inner.lock();
        if std::mem::replace(&mut inner.wanted, wanted) == wanted {
            return;
        }
        if !wanted {
            for machine in inner.machines.values_mut() {
                let old = machine.old;
                *machine = Machine::new(machine.target.clone());
                machine.old = old;
            }
        }
        self.catch_up(&mut inner);
        self.link(&mut inner);
    }

    /// The list, the selection or the selected machine's connection changed.
    /// Called while the instances are held: nothing is asked of them here.
    pub(crate) fn state(&self, state: &InstanceState) {
        let mut inner = self.inner.lock();
        let inner = &mut *inner;
        let listed: HashMap<_, _> = state
            .machines
            .iter()
            .map(|machine| (machine.id.as_str(), machine.target()))
            .collect();
        inner.machines.retain(|id, machine| {
            let kept = listed.get(id.as_str()) == Some(&machine.target);
            if !kept {
                self.host.gone(id);
            }
            kept
        });
        for (id, target) in listed {
            let known = inner.machines.entry(id.to_owned());
            known.or_insert_with(|| Machine::new(target));
        }
        let selected = (state.active != LOCAL).then(|| {
            let connected = state.connection.status == Status::Connected;
            (state.active.clone(), connected)
        });
        if inner.selected == selected {
            self.link(inner);
            return;
        }
        inner.selected = selected;
        if let Some((id, connected)) = &inner.selected {
            if let Some(machine) = inner.machines.get_mut(id) {
                machine.unlink();
                if *connected {
                    self.up(id, machine);
                } else {
                    // It is dialed without pause until it answers.
                    machine.down.get_or_insert_with(Instant::now);
                    machine.tried = true;
                }
            }
        }
        self.catch_up(inner);
        self.link(inner);
    }

    /// The selected machine's Vela refused the connection, and it is not
    /// dialed again. That it could not be reached is over with that.
    pub(crate) fn refused(&self, id: &str) {
        if let Some(machine) = self.inner.lock().machines.get_mut(id) {
            machine.down = None;
            machine.tried = false;
            machine.told = Some(Reason::InstanceRefused);
            self.tell(id, Reason::InstanceRefused, State::Raised);
        }
    }

    /// `id` told of `payload`, over whichever connection.
    pub(crate) fn heard(&self, id: &str, payload: Value) {
        // One of a newer Vela that makes no sense here is passed over.
        let Ok(sent) = serde_json::from_value::<Sent>(payload) else {
            return;
        };
        {
            let mut inner = self.inner.lock();
            if !inner.wanted {
                return;
            }
            let Some(machine) = inner.machines.get_mut(id) else {
                return;
            };
            if machine.caught_up && machine.since.run.as_ref() == Some(&sent.run) {
                machine.since.seq = machine.since.seq.max(sent.notice.seq);
            }
        }
        self.host.hear(id, sent);
    }

    /// What `id` told while nobody listened. It has a Vela that knows
    /// notices, and it can be reached.
    fn missed(&self, id: &str, missed: Missed) {
        {
            let mut inner = self.inner.lock();
            if !inner.wanted {
                return;
            }
            let Some(machine) = inner.machines.get_mut(id) else {
                return;
            };
            machine.old = false;
            machine.since = Since {
                run: Some(missed.run.clone()),
                seq: missed.latest,
            };
            machine.caught_up = true;
            self.up(id, machine);
        }
        for notice in missed.notices {
            if let Ok(notice) = serde_json::from_value::<Notice>(notice) {
                let run = missed.run.clone();
                self.host.hear(id, Sent { run, notice });
            }
        }
    }

    /// Asks the selected machine, once its connection is up, for what it told
    /// since it was last heard.
    fn catch_up(&self, inner: &mut Inner) {
        let (true, Some((id, true))) = (inner.wanted, &inner.selected) else {
            return;
        };
        let Some(machine) = inner.machines.get_mut(id) else {
            return;
        };
        machine.caught_up = false;
        let asked = self.host.ask(id.clone(), machine.since.clone());
        let (links, id) = (self.me.clone(), id.clone());
        tokio::spawn(async move {
            let answer = asked.await;
            let Some(links) = links.upgrade() else {
                return;
            };
            match answer {
                Ok(missed) => links.missed(&id, missed),
                Err(error) if error.code == code::UNSUPPORTED => links.old(&id),
                // Its connection has ended, and the next one asks again.
                Err(_) => {}
            }
        });
    }

    /// Has every machine but the selected one listened to, where it is wanted.
    fn link(&self, inner: &mut Inner) {
        for (id, machine) in &mut inner.machines {
            let selected = inner
                .selected
                .as_ref()
                .is_some_and(|(active, _)| active == id);
            if !inner.wanted || selected || machine.old || machine.link.is_some() {
                continue;
            }
            let listening = listen(self.me.clone(), id.clone(), machine.target.clone());
            machine.link = Some(tokio::spawn(listening).abort_handle());
        }
    }

    fn old(&self, id: &str) {
        if let Some(machine) = self.inner.lock().machines.get_mut(id) {
            machine.old = true;
            machine.link = None;
            self.up(id, machine);
        }
    }

    fn up(&self, id: &str, machine: &mut Machine) {
        machine.down = None;
        machine.tried = false;
        if let Some(reason) = machine.told.take() {
            self.tell(id, reason, State::Cleared);
        }
    }

    /// Tells of the machines that have been out of reach for long. Where none
    /// can be reached, or this machine is on no network, the fault is here,
    /// and each is given its time anew.
    fn look(&self) {
        let mut inner = self.inner.lock();
        let inner = &mut *inner;
        let selected = inner.selected.as_ref().map(|(id, _)| id);
        // The selected one is dialed until it refuses, and is no sign of
        // anything after that.
        let dialed = |id: &String, machine: &Machine| {
            Some(id) == selected && machine.told != Some(Reason::InstanceRefused)
        };
        let mut watched: Vec<_> = inner
            .machines
            .iter_mut()
            .filter(|(id, machine)| machine.link.is_some() || dialed(id, machine))
            .collect();
        let down = watched.iter().filter(|(_, m)| m.down.is_some()).count();
        if down == 0 {
            return;
        }
        let here = !self.host.online() || (watched.len() > 1 && down == watched.len());
        for (id, machine) in &mut watched {
            let Some(since) = machine.down else {
                continue;
            };
            if here {
                machine.down = Some(Instant::now());
                machine.tried = Some(*id) == selected;
            } else if machine.tried
                && machine.told != Some(Reason::InstanceUnreachable)
                && since.elapsed() >= UNREACHABLE
            {
                machine.told = Some(Reason::InstanceUnreachable);
                self.tell(id, Reason::InstanceUnreachable, State::Raised);
            }
        }
    }

    /// Of this machine's own making, so it is of no run and has no number.
    fn tell(&self, id: &str, reason: Reason, state: State) {
        let notice = Notice {
            state,
            ..Notice::new(reason, None)
        };
        let run = String::new();
        self.host.hear(id, Sent { run, notice });
    }
}

/// Keeps a connection to the machine `id` for as long as it is wanted, which
/// its `AbortHandle` ends.
async fn listen(links: Weak<Links>, id: String, target: Target) {
    let mut failed = 0;
    loop {
        let Some(this) = links.upgrade() else {
            return;
        };
        let (dialer, since) = {
            let mut inner = this.inner.lock();
            let Some(machine) = inner.machines.get_mut(&id) else {
                return;
            };
            machine.caught_up = false;
            (this.dialer.clone(), machine.since.clone())
        };
        drop(this);
        let started = Instant::now();
        let missed = |missed| {
            if let Some(links) = links.upgrade() {
                links.missed(&id, missed);
            }
        };
        let heard = {
            let (links, id) = (links.clone(), id.clone());
            move |payload| {
                if let Some(links) = links.upgrade() {
                    links.heard(&id, payload);
                }
            }
        };
        let error = remote::listen(&target, &dialer, &since, missed, heard).await;
        let Some(this) = links.upgrade() else {
            return;
        };
        if error.code == code::UNSUPPORTED {
            this.old(&id);
            return;
        }
        if let Some(machine) = this.inner.lock().machines.get_mut(&id) {
            machine.tried |= machine.down.is_some();
            machine.down.get_or_insert_with(Instant::now);
        }
        drop(this);
        if started.elapsed() >= LASTED {
            failed = 0;
        }
        let wait = REDIAL[failed.min(REDIAL.len() - 1)];
        failed += 1;
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

#[cfg(test)]
#[path = "notice_links_tests.rs"]
mod tests;
