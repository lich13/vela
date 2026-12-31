use super::*;

/// A desk that heard of a fault and that four providers have no quota left,
/// and the one notification that makes.
fn desk() -> (Desk, Post) {
    let desk = Desk::default();
    *desk.rules.lock() = Some(NoticePreferences::default());
    let quota = |id: &str| Notice {
        provider: Some(crate::notice::Provider {
            id: id.into(),
            name: id.into(),
        }),
        exhausted: true,
        ..Notice::new(Reason::QuotaReading, Some(ClientId::Codex))
    };
    let taken = Notice::new(Reason::ConfigTaken, Some(ClientId::Codex));
    for notice in [taken, quota("a"), quota("b"), quota("c"), quota("d")] {
        let run = String::new();
        desk.hear(LOCAL, Sent { run, notice });
    }
    let post = take(&desk).unwrap();
    assert_eq!(post.told.len(), 5);
    (desk, post)
}
fn take(desk: &Desk) -> Option<Post> {
    let rules = desk.rules.lock().clone()?;
    desk.book.lock().take(&rules, Instant::now()).pop()
}
fn refused(code: &str) -> Result<()> {
    Err(AppError::new(code, "fixture"))
}

#[tokio::test(start_paused = true)]
async fn a_notification_is_tried_again_without_what_was_turned_off_meanwhile() {
    let (desk, post) = desk();
    let tried = Mutex::new(Vec::new());
    let last = deliver(&desk, post, |post| {
        let quotas = |told: &&book::Told| told.key.matter == book::Matter::Quota;
        let quotas = post.told.iter().filter(quotas).count();
        tried.lock().push((post.told.len(), quotas));
        // The faults are turned off after the first try, all after the next.
        let mut rules = desk.rules.lock();
        *rules = rules.take().filter(|rules| rules.faults);
        if let Some(rules) = &mut *rules {
            rules.faults = false;
        }
        std::future::ready(refused(code::NOTIFICATION))
    });
    let (post, result) = last.await.unwrap();
    assert_eq!(*tried.lock(), [(5, 4), (4, 4)]);
    assert_eq!((post.told.len(), result.is_err()), (4, true));
}

#[tokio::test(start_paused = true)]
async fn what_was_turned_off_before_its_turn_is_not_handed_over_at_all() {
    let (desk, post) = desk();
    *desk.rules.lock() = None;
    let last = deliver(&desk, post, |_| -> std::future::Ready<_> {
        unreachable!("nothing of it is wanted")
    });
    assert!(last.await.is_none());
}

#[tokio::test(start_paused = true)]
async fn what_the_system_did_not_take_is_told_again_when_next_met_with() {
    let desk = Desk::default();
    *desk.rules.lock() = Some(NoticePreferences::default());
    let found = || {
        let notice = Notice {
            version: Some("0.69.0".into()),
            ..Notice::new(Reason::UpdateAvailable, None)
        };
        let run = String::new();
        desk.hear(LOCAL, Sent { run, notice });
        take(&desk)
    };
    let tried = std::cell::Cell::new(0);
    let answer = |code: Option<&'static str>| {
        let tried = &tried;
        move |_: &Post| {
            tried.set(tried.get() + 1);
            std::future::ready(code.map_or(Ok(()), refused))
        }
    };
    // Nothing is tried again while the system lets nothing through.
    let denied = deliver(
        &desk,
        found().unwrap(),
        answer(Some(code::NOTIFICATION_DENIED)),
    );
    assert!(denied.await.unwrap().1.is_err());
    assert_eq!(tried.replace(0), 1);
    let failed = deliver(&desk, found().unwrap(), answer(Some(code::NOTIFICATION)));
    assert!(failed.await.unwrap().1.is_err());
    assert_eq!(tried.replace(0), TRIES.len());
    let taken = deliver(&desk, found().unwrap(), answer(None));
    assert!(taken.await.unwrap().1.is_ok());
    assert_eq!(tried.get(), 1);
    assert!(found().is_none());
}

/// What is over by the time the system would take it is not told of, and has
/// no end to tell of either.
#[tokio::test(start_paused = true)]
async fn what_ends_while_the_system_is_asked_is_left_out() {
    let desk = Desk::default();
    *desk.rules.lock() = Some(NoticePreferences::default());
    let hear = |reason, state| {
        let run = String::new();
        let notice = Notice {
            state,
            ..Notice::new(reason, Some(ClientId::Codex))
        };
        desk.hear(LOCAL, Sent { run, notice });
    };
    let rejected = |state| hear(Reason::KeyRejected, state);
    let four = [
        Reason::RequestFailed,
        Reason::KeyRejected,
        Reason::ConfigTaken,
        Reason::LoginExpired,
    ];
    for reason in four {
        hear(reason, notice::State::Raised);
    }
    let post = take(&desk).unwrap();
    assert_eq!(post.told.len(), 4);
    rejected(notice::State::Cleared);
    let last = deliver(&desk, post, |_| std::future::ready(Ok(())));
    assert_eq!(last.await.unwrap().0.told.len(), 3);
    assert!(take(&desk).is_none());

    // Neither is it told to be well again where it no longer is.
    rejected(notice::State::Raised);
    take(&desk).unwrap();
    rejected(notice::State::Cleared);
    let over = take(&desk).unwrap();
    rejected(notice::State::Raised);
    let last = deliver(&desk, over, |_| -> std::future::Ready<_> {
        unreachable!("it has begun again")
    });
    assert!(last.await.is_none());
    assert_eq!(take(&desk).unwrap().loudness, Loudness::Sound);
}

/// Whichever way a freeze came to be told of, its end takes back what the
/// system has not taken by then.
#[tokio::test(start_paused = true)]
async fn a_thaw_takes_back_what_was_not_shown_of_the_freeze() {
    let desk = Desk::default();
    *desk.rules.lock() = Some(NoticePreferences::default());
    let gate = freeze::Gate::default();
    let told = |reason, platform| desk.of_freeze(reason, platform, notice::State::Raised);
    let codex = Some(ClientId::Codex);
    let both = || {
        gate.set(true).unwrap();
        told(Reason::FreezeDone, None);
        told(Reason::StillFrozen, codex);
        desk.freeze_changed(&gate.view());
    };
    let due = || {
        let rules = NoticePreferences::default();
        desk.book.lock().take(&rules, Instant::now())
    };
    both();
    assert_eq!(due().len(), 2);
    both();
    gate.set(false).unwrap();
    desk.freeze_changed(&gate.view());
    assert!(due().is_empty());

    // One platform goes on, and the others are frozen still: that the
    // machine may sleep is over, what waits for the others is not.
    both();
    told(Reason::StillFrozen, Some(ClientId::Grok));
    gate.set_selected(codex, false).unwrap();
    desk.freeze_changed(&gate.view());
    let left = due();
    assert_eq!(left.len(), 1);
    assert_eq!(
        left[0].told[0].parts[0].notice.platform,
        Some(ClientId::Grok)
    );

    // It is thawed while the system is to be asked again.
    both();
    let tried = std::cell::Cell::new(0);
    for post in due() {
        let last = deliver(&desk, post, |_| {
            tried.set(tried.get() + 1);
            gate.set(false).unwrap();
            desk.freeze_changed(&gate.view());
            std::future::ready(refused(code::NOTIFICATION))
        });
        last.await;
    }
    assert_eq!(tried.get(), 1);
    assert!(due().is_empty());
}
