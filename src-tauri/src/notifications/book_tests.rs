use super::*;
use crate::{instances::LOCAL, notice::Provider};

const SERVER: &str = "fixture-server";
fn rules() -> NoticePreferences {
    NoticePreferences::default()
}
/// A book, and the notices of one run of a Vela, numbered as they are made.
struct Fixture {
    book: Book,
    rules: NoticePreferences,
    seq: u64,
    now: Instant,
}
impl Fixture {
    fn new() -> Self {
        Self {
            book: Book::default(),
            rules: rules(),
            seq: 0,
            now: Instant::now(),
        }
    }
    fn notice(&mut self, reason: Reason, provider: &str) -> Notice {
        self.seq += 1;
        Notice {
            seq: self.seq,
            provider: Some(Provider {
                id: provider.into(),
                name: provider.into(),
            }),
            ..Notice::new(reason, Some(ClientId::Codex))
        }
    }
    fn hear(&mut self, instance: &str, notice: Notice) -> bool {
        let run = "fixture-run".into();
        let sent = Sent { run, notice };
        self.book.hear(instance, sent, &self.rules, self.now)
    }
    fn raise(&mut self, reason: Reason, provider: &str, count: u32) -> bool {
        let notice = self.notice(reason, provider);
        self.hear(LOCAL, Notice { count, ..notice })
    }
    fn clear(&mut self, reason: Reason, provider: &str) -> bool {
        let state = State::Cleared;
        let notice = self.notice(reason, provider);
        self.hear(LOCAL, Notice { state, ..notice })
    }
    fn read(&mut self, percent: Option<f64>, usd: Option<f64>) -> bool {
        let notice = self.notice(Reason::QuotaReading, "fixture");
        let exhausted = percent == Some(0.) || usd == Some(0.);
        self.hear(
            LOCAL,
            Notice {
                percent,
                usd,
                exhausted,
                ..notice
            },
        )
    }
    fn take(&mut self) -> Vec<Post> {
        self.book.take(&self.rules, self.now)
    }
    /// How loud each is that is shown now, and what it says of whether the
    /// condition stands.
    fn heard(&mut self) -> Vec<(Loudness, bool)> {
        let posts = self.take();
        posts
            .iter()
            .map(|p| (p.loudness, p.told[0].stands))
            .collect()
    }
}

#[test]
fn a_fault_sounds_once_counts_on_in_place_and_ends_without_a_sound() {
    let mut f = Fixture::new();
    assert!(f.raise(Reason::RequestFailed, "a", 1));
    let first = f.take();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].loudness, Loudness::Sound);
    f.raise(Reason::RequestFailed, "a", 12);
    let next = f.take();
    assert_eq!(next[0].id, first[0].id);
    assert_eq!(next[0].loudness, Loudness::Quiet);
    assert_eq!(next[0].told[0].notice.count, 12);
    f.clear(Reason::RequestFailed, "a");
    let over = f.take();
    assert_eq!(over[0].id, first[0].id);
    assert_eq!(
        (over[0].loudness, over[0].told[0].stands),
        (Loudness::Banner, false)
    );
    // It fails again.
    f.raise(Reason::RequestFailed, "a", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_ended_before_it_was_shown_is_not_shown_at_all() {
    let mut f = Fixture::new();
    f.raise(Reason::CircuitOpen, "a", 1);
    assert!(!f.clear(Reason::CircuitOpen, "a"));
    assert!(f.take().is_empty());
    // Neither is the end of what the user was never told of.
    assert!(!f.clear(Reason::KeyRejected, "a"));
    assert!(f.take().is_empty());
}

#[test]
fn the_end_of_a_fault_is_said_only_to_who_wants_it_and_a_new_one_is_news_still() {
    let mut f = Fixture::new();
    f.rules.recovery = false;
    f.raise(Reason::CircuitOpen, "a", 1);
    f.take();
    f.clear(Reason::CircuitOpen, "a");
    assert!(f.take().is_empty());
    f.raise(Reason::CircuitOpen, "a", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn a_failure_met_with_again_after_a_long_rest_is_news() {
    let mut f = Fixture::new();
    f.raise(Reason::RequestFailed, "a", 1);
    f.take();
    f.now += AFRESH - Duration::from_secs(1);
    f.raise(Reason::RequestFailed, "a", 1);
    // The same count again changes nothing where it stands.
    assert!(f.take().is_empty());
    f.now += Duration::from_secs(1);
    f.raise(Reason::RequestFailed, "a", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn one_heard_both_as_it_happened_and_as_missed_is_taken_once() {
    let mut f = Fixture::new();
    let notice = f.notice(Reason::KeyRejected, "a");
    assert!(f.hear(SERVER, notice.clone()));
    f.take();
    assert!(!f.hear(SERVER, notice.clone()));
    assert!(f.take().is_empty());
    // The same number of another run is another notice.
    let sent = Sent {
        run: "another-run".into(),
        notice,
    };
    let rules = f.rules.clone();
    assert!(f.book.hear(SERVER, sent, &rules, f.now));
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn many_at_once_are_one_and_what_counts_on_in_it_stays_silent() {
    let mut f = Fixture::new();
    for provider in ["a", "b", "c"] {
        f.raise(Reason::CircuitOpen, provider, 1);
    }
    assert_eq!(f.take().len(), 3);

    let mut f = Fixture::new();
    f.rules.routing = true;
    for provider in ["a", "b", "c", "d", "e"] {
        f.raise(Reason::ThreadHandedOver, provider, 1);
    }
    f.raise(Reason::CircuitOpen, "f", 1);
    let posts = f.take();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].loudness, Loudness::Sound);
    assert_eq!((posts[0].told.len(), posts[0].listed().len()), (6, LINES));
    // The gravest comes first.
    assert_eq!(posts[0].told[0].notice.reason, Reason::CircuitOpen);
    f.raise(Reason::CircuitOpen, "f", 9);
    assert!(f.take().is_empty());
    // Its end is told by itself.
    f.clear(Reason::CircuitOpen, "f");
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
}

#[test]
fn what_could_not_be_shown_is_tried_again_when_next_met_with() {
    let mut f = Fixture::new();
    f.raise(Reason::CircuitOpen, "a", 1);
    let post = f.take().remove(0);
    f.book.unseen(&post);
    f.raise(Reason::CircuitOpen, "a", 2);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_ended_before_it_could_be_shown_has_no_end_to_tell_of() {
    let mut f = Fixture::new();
    f.raise(Reason::CircuitOpen, "a", 1);
    let post = f.take().remove(0);
    f.clear(Reason::CircuitOpen, "a");
    f.book.unseen(&post);
    assert!(f.take().is_empty());

    // One that went on meanwhile is told of as it would have been.
    f.raise(Reason::CircuitOpen, "a", 1);
    let post = f.take().remove(0);
    f.raise(Reason::CircuitOpen, "a", 2);
    f.book.unseen(&post);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.clear(Reason::CircuitOpen, "a");
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
}

#[test]
fn a_version_is_news_until_it_was_shown() {
    let mut f = Fixture::new();
    let found = |f: &mut Fixture, version: &str| {
        let sent = Sent {
            run: String::new(),
            notice: Notice {
                version: Some(version.into()),
                ..Notice::new(Reason::UpdateAvailable, None)
            },
        };
        f.book.hear(LOCAL, sent, &f.rules, f.now)
    };
    assert!(found(&mut f, "0.69.0"));
    let post = f.take().remove(0);
    assert!(!found(&mut f, "0.69.0"));
    f.book.unseen(&post);
    assert!(found(&mut f, "0.69.0"));
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    assert!(found(&mut f, "0.69.1"));
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
}

/// Each freeze is news of its own, and is told of with every kind of notice
/// turned off.
#[test]
fn every_freeze_is_told_of() {
    let mut f = Fixture::new();
    f.rules = NoticePreferences {
        faults: false,
        quota: false,
        routing: false,
        instances: false,
        updates: false,
        ..f.rules
    };
    for _ in 0..2 {
        for reason in [Reason::FreezeDone, Reason::StillFrozen] {
            let sent = Sent {
                run: String::new(),
                notice: Notice::new(reason, None),
            };
            assert!(f.book.hear(LOCAL, sent, &f.rules, f.now));
            assert_eq!(f.heard(), [(Loudness::Sound, true)]);
        }
    }
}

#[test]
fn a_machine_that_refuses_after_it_was_out_of_reach_is_heard_and_is_back_once() {
    let mut f = Fixture::new();
    let say = |f: &mut Fixture, reason, state| {
        let notice = Notice {
            state,
            ..Notice::new(reason, None)
        };
        f.hear(SERVER, notice)
    };
    say(&mut f, Reason::InstanceUnreachable, State::Raised);
    let first = f.take().remove(0);
    say(&mut f, Reason::InstanceRefused, State::Raised);
    let refused = f.take().remove(0);
    assert_eq!((refused.id, refused.loudness), (first.id, Loudness::Sound));
    say(&mut f, Reason::InstanceRefused, State::Cleared);
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
    // The next time is news again.
    say(&mut f, Reason::InstanceUnreachable, State::Raised);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn a_quota_is_told_of_where_it_crosses_a_limit_and_not_as_it_moves_about_it() {
    let mut f = Fixture::new();
    assert!(!f.read(Some(20.), None));
    f.read(Some(19.), None);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.read(Some(24.), None);
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    // The same again changes nothing where it stands.
    assert!(!f.read(Some(24.), None));
    f.read(Some(0.), None);
    let spent = f.take();
    assert_eq!(spent[0].loudness, Loudness::Sound);
    assert_eq!(spent[0].told[0].left, Left::Nothing);
    f.read(Some(3.), None);
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    // Its end belongs to the quotas, not to the faults.
    f.rules.recovery = false;
    f.read(Some(100.), None);
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);

    let mut f = Fixture::new();
    f.rules.balance_usd = 10;
    assert!(!f.read(None, Some(10.)));
    f.read(None, Some(9.99));
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.read(None, Some(11.9));
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    f.read(None, Some(12.));
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
}

#[test]
fn a_quota_requests_are_refused_for_is_spent_whatever_is_read_of_it() {
    let mut f = Fixture::new();
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    assert!(!f.read(Some(80.), None));
    f.clear(Reason::QuotaExhausted, "fixture");
    let over = f.take();
    assert_eq!((over.len(), over[0].told[0].stands), (1, false));
    assert_eq!(over[0].told[0].notice.percent, Some(80.));

    // Little was left of it before: that is how it stands again.
    f.read(Some(10.), None);
    f.take();
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.clear(Reason::QuotaExhausted, "fixture");
    let again = f.take();
    assert_eq!(again[0].loudness, Loudness::Quiet);
    assert_eq!(again[0].told[0].left, Left::Little);
}

#[test]
fn a_vela_that_starts_over_tells_its_faults_anew_and_no_quota_twice() {
    let mut f = Fixture::new();
    f.raise(Reason::CircuitOpen, "a", 1);
    f.read(Some(10.), None);
    f.take();
    let rules = f.rules.clone();
    let mut again = |notice: Notice| {
        let sent = Sent {
            run: "another-run".into(),
            notice,
        };
        f.book.hear(LOCAL, sent, &rules, f.now)
    };
    let new = |seq, reason, id: &str| Notice {
        seq,
        percent: Some(10.),
        provider: Some(Provider {
            id: id.into(),
            name: id.into(),
        }),
        ..Notice::new(reason, Some(ClientId::Codex))
    };
    assert!(!again(new(1, Reason::QuotaReading, "fixture")));
    assert!(again(new(2, Reason::CircuitOpen, "a")));
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn a_refusal_for_want_of_quota_ends_with_the_run_that_met_with_it() {
    let mut f = Fixture::new();
    f.read(Some(80.), None);
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    f.raise(Reason::QuotaExhausted, "unread", 1);
    assert_eq!(f.take().len(), 2);
    let rules = f.rules.clone();
    let mut seq = 0;
    let mut again = |f: &mut Fixture, reason, provider: &str, percent| {
        seq += 1;
        let notice = Notice {
            seq,
            percent,
            ..f.notice(reason, provider)
        };
        let run = "another-run".into();
        f.book.hear(LOCAL, Sent { run, notice }, &rules, f.now)
    };
    // It was filled up before that Vela started over: requests are answered,
    // and nothing says that they were not before.
    again(&mut f, Reason::QuotaReading, "fixture", Some(80.));
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
    again(&mut f, Reason::QuotaReading, "fixture", Some(10.));
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    // One nothing is read of has no other end to go by.
    again(&mut f, Reason::QuotaExhausted, "unread", None);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_the_user_turned_off_is_neither_shown_nor_waits_to_be() {
    let mut f = Fixture::new();
    assert!(!f.raise(Reason::ThreadHandedOver, "a", 1));
    f.raise(Reason::CircuitOpen, "a", 1);
    f.rules.faults = false;
    assert!(f.take().is_empty());
    f.rules.faults = true;
    assert!(f.take().is_empty());
    let unknown = f.notice(Reason::Unknown, "a");
    assert!(!f.hear(LOCAL, unknown));
}

#[test]
fn a_machine_that_is_gone_takes_its_notices_along() {
    let mut f = Fixture::new();
    let notice = f.notice(Reason::CircuitOpen, "a");
    f.hear(SERVER, notice);
    f.raise(Reason::KeyRejected, "a", 1);
    f.book.forget(SERVER);
    let posts = f.take();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].told[0].instance, LOCAL);
}
