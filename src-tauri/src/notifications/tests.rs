use super::*;
use crate::{gateway::ClientId, notice::Category};

/// A desk that heard of a fault and of the quotas of four providers, and the
/// one notification that makes.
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
        let quotas = |told: &&book::Told| told.notice.category == Category::Quota;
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
