use super::*;
use crate::{
    instances::LOCAL,
    notice::{Cause, Provider},
};

const SERVER: &str = "fixture-server";
const MINUTE: u64 = 60;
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
        self.of(ClientId::Codex, reason, provider)
    }
    fn of(&mut self, platform: ClientId, reason: Reason, provider: &str) -> Notice {
        self.seq += 1;
        Notice {
            seq: self.seq,
            provider: (!provider.is_empty()).then(|| Provider {
                id: format!("{}-{provider}", platform.name()),
                name: provider.into(),
            }),
            ..Notice::new(reason, Some(platform))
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
fn part(post: &Post) -> &Notice {
    &post.told[0].parts[0].notice
}

#[test]
fn a_fault_sounds_once_is_changed_in_place_and_ends_without_a_sound() {
    let mut f = Fixture::new();
    assert!(f.raise(Reason::RequestFailed, "a", 1));
    let first = f.take();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].loudness, Loudness::Sound);
    // How often by now is no news.
    assert!(!f.raise(Reason::RequestFailed, "a", 12));
    let other = Notice {
        cause: Some(Cause::Timeout),
        ..f.notice(Reason::RequestFailed, "a")
    };
    f.hear(LOCAL, other);
    let next = f.take();
    assert_eq!(next[0].id, first[0].id);
    assert_eq!(next[0].loudness, Loudness::Quiet);
    assert_eq!(part(&next[0]).cause, Some(Cause::Timeout));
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

/// Whatever keeps the requests of an instance from being answered is one
/// notification.
#[test]
fn all_that_keeps_requests_from_being_answered_is_one() {
    use ClientId::{Claude, Codex, Grok};
    let all = [
        (Codex, Reason::RequestFailed, "a"),
        (Codex, Reason::RequestFailed, "b"),
        (Codex, Reason::NoProvider, ""),
        (Claude, Reason::NetworkHold, "a"),
        (Grok, Reason::NetworkHold, "c"),
    ];
    let mut f = Fixture::new();
    for (platform, reason, provider) in all {
        let notice = f.of(platform, reason, provider);
        f.hear(LOCAL, notice);
    }
    let posts = f.take();
    assert_eq!((posts.len(), posts[0].loudness), (1, Loudness::Sound));
    assert_eq!(posts[0].told[0].parts.len(), all.len());

    // One after the other it sounds once, and shows each platform that joins.
    let mut f = Fixture::new();
    let mut id = None;
    for ((platform, reason, provider), loudness) in all.into_iter().zip([
        Loudness::Sound,
        Loudness::Quiet,
        Loudness::Quiet,
        Loudness::Banner,
        Loudness::Banner,
    ]) {
        let notice = f.of(platform, reason, provider);
        f.hear(LOCAL, notice);
        let post = f.take().remove(0);
        assert_eq!(post.loudness, loudness, "{platform:?} {provider}");
        assert_eq!(*id.get_or_insert(post.id.clone()), post.id);
    }
    // A platform that is well again has it say so quietly, and is no news as
    // it fails again.
    for (state, stand) in [(State::Cleared, 4), (State::Raised, 5)] {
        let notice = f.of(Grok, Reason::NetworkHold, "c");
        f.hear(LOCAL, Notice { state, ..notice });
        let post = f.take().remove(0);
        assert_eq!(post.loudness, Loudness::Quiet);
        assert_eq!(post.told[0].parts.len(), stand);
    }
    for (platform, reason, provider) in all {
        let state = State::Cleared;
        let notice = f.of(platform, reason, provider);
        f.hear(LOCAL, Notice { state, ..notice });
    }
    let over = f.take().remove(0);
    assert_eq!(
        (Some(&over.id), over.loudness),
        (id.as_ref(), Loudness::Banner)
    );
    assert_eq!(over.told[0].parts.len(), all.len());

    // Another instance has its own.
    f.raise(Reason::RequestFailed, "a", 1);
    let there = f.notice(Reason::RequestFailed, "a");
    f.hear(SERVER, there);
    assert_eq!(f.take().len(), 2);
}

#[test]
fn a_provider_has_one_for_its_key_and_one_for_its_quota_on_every_platform() {
    let mut f = Fixture::new();
    let mut ids = Vec::new();
    for reason in [Reason::KeyRejected, Reason::QuotaExhausted] {
        for platform in [ClientId::Codex, ClientId::Claude] {
            let notice = f.of(platform, reason, "a");
            f.hear(LOCAL, notice);
        }
        let posts = f.take();
        assert_eq!((posts.len(), posts[0].told[0].parts.len()), (1, 2));
        ids.push(posts[0].id.clone());
    }
    assert_ne!(ids[0], ids[1]);
    // It goes by another name since.
    let mut renamed = f.notice(Reason::KeyRejected, "a");
    renamed.provider.as_mut().unwrap().name = "b".into();
    f.hear(LOCAL, renamed);
    let posts = f.take();
    assert_eq!((posts.len(), &posts[0].id), (1, &ids[0]));
    // Another provider's key is another matter.
    f.raise(Reason::KeyRejected, "c", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn a_key_another_provider_stood_in_for_sounds_once_no_other_does() {
    let mut f = Fixture::new();
    let say = |f: &mut Fixture, passed_on| {
        let notice = f.notice(Reason::KeyRejected, "a");
        f.hear(
            LOCAL,
            Notice {
                passed_on,
                ..notice
            },
        );
        f.heard()
    };
    assert_eq!(say(&mut f, true), [(Loudness::Banner, true)]);
    assert_eq!(say(&mut f, false), [(Loudness::Sound, true)]);
    assert_eq!(say(&mut f, true), [(Loudness::Quiet, true)]);
    assert_eq!(say(&mut f, false), [(Loudness::Quiet, true)]);
}

#[test]
fn what_ended_before_it_was_shown_is_not_shown_at_all() {
    let mut f = Fixture::new();
    f.raise(Reason::KeyRejected, "a", 1);
    assert!(!f.clear(Reason::KeyRejected, "a"));
    assert!(f.take().is_empty());
    // Neither is the end of what the user was never told of.
    assert!(!f.clear(Reason::ConfigTaken, "a"));
    assert!(f.take().is_empty());
}

#[test]
fn an_end_is_shown_to_who_heard_it_begin_and_wants_to_know() {
    // Those who do not have it changed where it stands: a fault that is over
    // is not left there.
    let mut f = Fixture::new();
    f.rules.recovery = false;
    f.raise(Reason::KeyRejected, "a", 1);
    f.take();
    f.clear(Reason::KeyRejected, "a");
    assert_eq!(f.heard(), [(Loudness::Quiet, false)]);
    f.raise(Reason::KeyRejected, "a", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);

    // One that was shown without a sound ends so.
    let mut f = Fixture::new();
    f.raise(Reason::ConfigTaken, "", 1);
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    f.clear(Reason::ConfigTaken, "");
    assert_eq!(f.heard(), [(Loudness::Quiet, false)]);
}

/// The first answer in the morning is no news of what failed the night
/// before. What waited went on by itself just now.
#[test]
fn an_answer_long_after_the_last_failure_is_not_shown() {
    for (reason, waiting, minutes, loudness) in [
        (Reason::RequestFailed, false, 29, Loudness::Banner),
        (Reason::RequestFailed, false, 31, Loudness::Quiet),
        (Reason::RequestFailed, true, 31, Loudness::Banner),
        (Reason::NetworkHold, false, 31, Loudness::Banner),
    ] {
        let mut f = Fixture::new();
        let failed = Notice {
            waiting,
            ..f.notice(reason, "a")
        };
        let state = State::Cleared;
        let at = failed.at + minutes * MINUTE;
        f.hear(LOCAL, failed.clone());
        f.take();
        let seq = failed.seq + 1;
        let over = Notice {
            seq,
            state,
            at,
            ..failed
        };
        f.hear(LOCAL, over);
        assert_eq!(f.heard(), [(loudness, false)], "{reason:?} {minutes}");
    }
}

#[test]
fn a_failure_met_with_again_after_a_long_rest_is_news() {
    // How long whoever failed first goes on for, and what the first failure
    // of another is half an hour after it was told of.
    for (lasts, loudness) in [
        (AFRESH.as_secs() - REST, Loudness::Sound),
        (AFRESH.as_secs() - REST + 1, Loudness::Quiet),
    ] {
        let mut f = Fixture::new();
        let first = f.notice(Reason::RequestFailed, "a");
        let start = f.now;
        let mut fails = |after: u64, provider| {
            f.now = start + Duration::from_secs(after);
            let at = first.at + after;
            let notice = f.notice(Reason::RequestFailed, provider);
            f.hear(LOCAL, Notice { at, ..notice });
            f.heard()
        };
        assert_eq!(fails(0, "a"), [(Loudness::Sound, true)]);
        // Neither is it news before that, whatever rest there was.
        assert_eq!(fails(REST, "a"), []);
        assert_eq!(fails(lasts, "a"), []);
        assert_eq!(fails(AFRESH.as_secs(), "b"), [(loudness, true)]);
    }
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
fn what_was_missed_is_taken_in_after_what_happened_since() {
    // A quota is read after requests were refused for it.
    let mut f = Fixture::new();
    let refused = f.notice(Reason::QuotaExhausted, "fixture");
    assert!(!f.read(Some(80.), None));
    f.hear(LOCAL, refused);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);

    // A provider that is gone stays so.
    let mut f = Fixture::new();
    let rejected = f.notice(Reason::KeyRejected, "a");
    let gone = Notice {
        state: State::Cleared,
        gone: true,
        ..f.notice(Reason::KeyRejected, "a")
    };
    assert!(!f.hear(LOCAL, gone));
    assert!(!f.hear(LOCAL, rejected));
    assert!(f.take().is_empty());
}

#[test]
fn who_had_a_part_in_what_is_over_is_not_kept_for_good() {
    let mut f = Fixture::new();
    for provider in ["a", "b", "c"] {
        f.raise(Reason::RequestFailed, provider, 1);
        f.take();
        f.clear(Reason::RequestFailed, provider);
        f.take();
        let entry = f.book.entries.values().next().unwrap();
        assert_eq!(entry.held.len(), 1);
    }
}

#[test]
fn many_at_once_are_one_and_what_counts_on_in_it_stays_silent() {
    let mut f = Fixture::new();
    for provider in ["a", "b", "c"] {
        f.raise(Reason::KeyRejected, provider, 1);
    }
    assert_eq!(f.take().len(), 3);

    let mut f = Fixture::new();
    for provider in ["a", "b", "c", "d", "e"] {
        f.raise(Reason::KeyRejected, provider, 1);
    }
    f.raise(Reason::RequestFailed, "f", 1);
    let posts = f.take();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].loudness, Loudness::Sound);
    assert_eq!((posts[0].told.len(), posts[0].listed().len()), (6, TOLD));
    // The gravest comes first.
    assert_eq!(part(&posts[0]).reason, Reason::RequestFailed);
    f.raise(Reason::RequestFailed, "f", 9);
    assert!(f.take().is_empty());
    // Its end is told by itself.
    f.clear(Reason::RequestFailed, "f");
    assert_eq!(f.heard(), [(Loudness::Banner, false)]);
    // One that was only counted was not shown, and has no end either.
    f.clear(Reason::KeyRejected, "d");
    assert!(f.take().is_empty());
    f.raise(Reason::KeyRejected, "e", 2);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_could_not_be_shown_is_tried_again_when_next_met_with() {
    let mut f = Fixture::new();
    f.raise(Reason::KeyRejected, "a", 1);
    let post = f.take().remove(0);
    f.book.unseen(&post);
    f.raise(Reason::KeyRejected, "a", 2);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_ended_before_it_could_be_shown_has_no_end_to_tell_of() {
    let mut f = Fixture::new();
    f.raise(Reason::KeyRejected, "a", 1);
    let post = f.take().remove(0);
    f.clear(Reason::KeyRejected, "a");
    f.book.unseen(&post);
    assert!(f.take().is_empty());

    // One that changed meanwhile is told of as it would have been.
    f.raise(Reason::KeyRejected, "a", 1);
    let post = f.take().remove(0);
    let forbidden = Notice {
        cause: Some(Cause::Permission),
        ..f.notice(Reason::KeyRejected, "a")
    };
    f.hear(LOCAL, forbidden);
    f.book.unseen(&post);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.clear(Reason::KeyRejected, "a");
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
    let say = |f: &mut Fixture, reason, state| {
        let sent = Sent {
            run: String::new(),
            notice: Notice {
                state,
                ..Notice::new(reason, None)
            },
        };
        f.book.hear(LOCAL, sent, &f.rules, f.now)
    };
    for _ in 0..2 {
        for reason in [Reason::FreezeDone, Reason::StillFrozen] {
            assert!(say(&mut f, reason, State::Raised));
            assert_eq!(f.heard(), [(Loudness::Sound, true)]);
            // Whoever thaws it knows.
            assert!(!say(&mut f, reason, State::Cleared));
            assert!(f.take().is_empty());
            assert!(say(&mut f, reason, State::Raised));
            assert!(!say(&mut f, reason, State::Cleared));
            assert!(f.take().is_empty());
        }
    }
}

#[test]
fn a_machine_that_refuses_after_it_was_out_of_reach_is_shown_and_is_back_once() {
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
    assert_eq!(first.loudness, Loudness::Banner);
    say(&mut f, Reason::InstanceRefused, State::Raised);
    let refused = f.take().remove(0);
    assert_eq!((refused.id, refused.loudness), (first.id, Loudness::Banner));
    say(&mut f, Reason::InstanceRefused, State::Cleared);
    assert_eq!(f.heard(), [(Loudness::Quiet, false)]);
    // The next time is news again.
    say(&mut f, Reason::InstanceUnreachable, State::Raised);
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
}

#[test]
fn a_quota_is_told_of_where_it_crosses_a_limit_and_not_as_it_moves_about_it() {
    let mut f = Fixture::new();
    assert!(!f.read(Some(20.), None));
    f.read(Some(19.), None);
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    f.read(Some(24.), None);
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    // The same again changes nothing where it stands.
    assert!(!f.read(Some(24.), None));
    f.read(Some(0.), None);
    let spent = f.take();
    assert_eq!(spent[0].loudness, Loudness::Banner);
    assert_eq!(spent[0].told[0].parts[0].left, Left::Nothing);
    f.read(Some(3.), None);
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    // Nobody heard it, and nobody hears that it is over.
    f.read(Some(100.), None);
    assert_eq!(f.heard(), [(Loudness::Quiet, false)]);

    let mut f = Fixture::new();
    f.rules.balance_usd = 10;
    assert!(!f.read(None, Some(10.)));
    f.read(None, Some(9.99));
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    f.read(None, Some(11.9));
    assert_eq!(f.heard(), [(Loudness::Quiet, true)]);
    f.read(None, Some(12.));
    assert_eq!(f.heard(), [(Loudness::Quiet, false)]);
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
    assert_eq!(over[0].loudness, Loudness::Banner);
    assert_eq!(part(&over[0]).percent, Some(80.));

    // Little was left of it before: that is how it stands again.
    f.read(Some(10.), None);
    f.take();
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.clear(Reason::QuotaExhausted, "fixture");
    let again = f.take();
    assert_eq!(again[0].loudness, Loudness::Quiet);
    assert_eq!(again[0].told[0].parts[0].left, Left::Little);
}

#[test]
fn what_was_read_of_a_quota_as_spent_is_no_more_once_requests_are_answered() {
    let resets = crate::storage::now_secs() + 3_600;
    let mut f = Fixture::new();
    let read = Notice {
        percent: Some(0.),
        exhausted: true,
        retry_at: Some(resets),
        window: Some(crate::notice::Window::FiveHours),
        ..f.notice(Reason::QuotaReading, "fixture")
    };
    f.hear(LOCAL, read);
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    let refused = f.take().remove(0);
    assert_eq!(refused.loudness, Loudness::Sound);
    // The refusal does not say when there is some again, but the reading did.
    let told = part(&refused);
    assert_eq!(told.reason, Reason::QuotaExhausted);
    assert_eq!(told.retry_at, Some(resets));
    assert_eq!(told.window, Some(crate::notice::Window::FiveHours));
    f.clear(Reason::QuotaExhausted, "fixture");
    let over = f.take().remove(0);
    assert_eq!(
        (over.loudness, over.told[0].stands),
        (Loudness::Banner, false)
    );
    assert_eq!((part(&over).percent, part(&over).usd), (None, None));
}

#[test]
fn a_vela_that_starts_over_tells_its_faults_anew_and_no_quota_twice() {
    let mut f = Fixture::new();
    f.raise(Reason::KeyRejected, "a", 1);
    f.read(Some(10.), None);
    f.take();
    let rules = f.rules.clone();
    let read = Notice {
        seq: 1,
        percent: Some(10.),
        ..f.notice(Reason::QuotaReading, "fixture")
    };
    let refused = Notice {
        seq: 2,
        ..f.notice(Reason::KeyRejected, "a")
    };
    let mut again = |notice: Notice| {
        let run = "another-run".into();
        f.book.hear(LOCAL, Sent { run, notice }, &rules, f.now)
    };
    assert!(!again(read));
    assert!(again(refused));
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
    assert_eq!(f.heard(), [(Loudness::Banner, true)]);
    // One nothing is read of has no other end to go by.
    again(&mut f, Reason::QuotaExhausted, "unread", None);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn what_the_user_turned_off_is_neither_shown_nor_waits_to_be() {
    let mut f = Fixture::new();
    assert!(!f.raise(Reason::ThreadHandedOver, "a", 1));
    f.raise(Reason::KeyRejected, "a", 1);
    f.rules.faults = false;
    assert!(f.take().is_empty());
    f.rules.faults = true;
    assert!(f.take().is_empty());
    let unknown = f.notice(Reason::Unknown, "a");
    assert!(!f.hear(LOCAL, unknown));
}

#[test]
fn a_quota_that_has_run_out_is_a_fault_as_well() {
    let mut f = Fixture::new();
    f.rules.quota = false;
    assert!(!f.read(Some(1.), None));
    f.raise(Reason::QuotaExhausted, "fixture", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
    f.rules.faults = false;
    f.raise(Reason::QuotaExhausted, "another", 1);
    assert!(f.take().is_empty());
    f.rules.quota = true;
    f.raise(Reason::QuotaExhausted, "another", 1);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);

    // It is none where another provider has the requests, but for its end.
    let mut f = Fixture::new();
    f.rules.quota = false;
    let mut say = |state, passed_on| {
        let notice = f.notice(Reason::QuotaExhausted, "fixture");
        f.hear(
            LOCAL,
            Notice {
                state,
                passed_on,
                ..notice
            },
        );
        f.heard()
    };
    assert_eq!(say(State::Raised, true), []);
    assert_eq!(say(State::Raised, false), [(Loudness::Sound, true)]);
    assert_eq!(say(State::Raised, true), []);
    assert_eq!(say(State::Cleared, true), [(Loudness::Banner, false)]);
}

/// Nothing is well again of a provider that was removed.
#[test]
fn the_part_of_a_provider_that_is_gone_goes_without_a_word() {
    let mut f = Fixture::new();
    let gone = |f: &mut Fixture, platform, reason| {
        let notice = f.of(platform, reason, "fixture");
        let state = State::Cleared;
        let gone = true;
        f.hear(
            LOCAL,
            Notice {
                state,
                gone,
                ..notice
            },
        )
    };
    f.raise(Reason::KeyRejected, "fixture", 1);
    let there = f.of(ClientId::Claude, Reason::KeyRejected, "fixture");
    f.hear(LOCAL, there);
    f.read(Some(1.), None);
    assert_eq!(f.take().len(), 2);
    // The other platform still has it.
    assert!(gone(&mut f, ClientId::Codex, Reason::KeyRejected));
    let left = f.take().remove(0);
    assert_eq!(
        (left.loudness, left.told[0].parts.len()),
        (Loudness::Quiet, 1)
    );
    assert_eq!(part(&left).platform, Some(ClientId::Claude));
    assert!(!gone(&mut f, ClientId::Claude, Reason::KeyRejected));
    assert!(!gone(&mut f, ClientId::Codex, Reason::QuotaReading));
    assert!(f.take().is_empty());

    // Nor where one that was well again before had a part in it.
    f.raise(Reason::KeyRejected, "fixture", 1);
    let there = f.of(ClientId::Claude, Reason::KeyRejected, "fixture");
    f.hear(LOCAL, there);
    f.take();
    f.clear(Reason::KeyRejected, "fixture");
    f.take();
    assert!(!gone(&mut f, ClientId::Claude, Reason::KeyRejected));
    assert!(f.take().is_empty());
}

/// A server before v0.70 tells of its circuits, and of each failure at once.
#[test]
fn what_an_older_server_tells_of_a_failure_is_one() {
    let mut f = Fixture::new();
    let mut heard = Vec::new();
    for reason in ["circuit_open", "request_failed", "network_hold"] {
        let mut value = serde_json::to_value(Sent {
            run: "fixture-run".into(),
            notice: f.notice(Reason::RequestFailed, "a"),
        })
        .unwrap();
        value["reason"] = reason.into();
        value["category"] = "fault".into();
        value["model"] = "fixture-model".into();
        let sent = serde_json::from_value(value).unwrap();
        heard.push(f.book.hear(SERVER, sent, &f.rules, f.now));
    }
    assert_eq!(heard, [false, true, true]);
    assert_eq!(f.heard(), [(Loudness::Sound, true)]);
}

#[test]
fn a_machine_that_is_gone_takes_its_notices_along() {
    let mut f = Fixture::new();
    let notice = f.notice(Reason::KeyRejected, "a");
    f.hear(SERVER, notice);
    f.raise(Reason::KeyRejected, "a", 1);
    f.book.forget(SERVER);
    let posts = f.take();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].told[0].key.instance, LOCAL);
}
