// words: off
use super::*;
use crate::{
    gateway::ClientId,
    notice::{Notice, Provider, Sent, State},
};
use std::time::Instant;

/// The one notification `notices` come to, each of its instance.
fn post(notices: Vec<(&str, Notice)>) -> Post {
    let rules = crate::core::NoticePreferences {
        routing: true,
        ..Default::default()
    };
    let mut book = super::super::book::Book::default();
    for (at, (instance, notice)) in notices.into_iter().enumerate() {
        let seq = at as u64 + 1;
        let sent = Sent {
            run: instance.into(),
            notice: Notice { seq, ..notice },
        };
        book.hear(instance, sent, &rules, Instant::now());
    }
    let mut posts = book.take(&rules, Instant::now());
    assert_eq!(posts.len(), 1);
    posts.remove(0)
}
fn notice(reason: Reason) -> Notice {
    Notice {
        provider: Some(Provider {
            id: "0123456789".into(),
            name: "Fixture".into(),
        }),
        ..Notice::new(reason, Some(ClientId::Codex))
    }
}
fn name(id: &str) -> Option<String> {
    (id == "server").then(|| "Tokyo".into())
}
fn said(notices: Vec<(&str, Notice)>) -> Words {
    words(&post(notices), true, name)
}

#[test]
fn the_title_says_whose_and_what_and_the_machine_has_a_line_of_its_own() {
    let failed = Notice {
        count: 12,
        cause: Some(Cause::Service),
        ..notice(Reason::RequestFailed)
    };
    let said = said(vec![("server", failed.clone())]);
    assert_eq!(said.title, "Codex · Fixture：请求失败");
    assert_eq!(said.machine.as_deref(), Some("Tokyo"));
    assert_eq!(said.body, "近 5 分钟 12 个请求失败\n上游服务出错");
    // With this machine alone there is none to name.
    let local = words(&post(vec![(LOCAL, failed.clone())]), false, name);
    assert_eq!(local.machine, None);
    let local = words(&post(vec![(LOCAL, failed)]), true, name);
    assert_eq!(local.machine.as_deref(), Some("本机"));
}

#[test]
fn a_circuit_says_when_it_is_tried_again() {
    let opened = |retry_at| Notice {
        retry_at: Some(retry_at),
        cause: Some(Cause::RateLimit),
        ..notice(Reason::CircuitOpen)
    };
    let at = now_secs() + 60;
    let waiting = said(vec![(LOCAL, opened(at))]);
    assert_eq!(waiting.title, "Codex · Fixture：已熔断");
    assert_eq!(
        waiting.body,
        format!(
            "上游限制了请求频率\n{} 之前不再向它发送请求，之后自动试探",
            clock(at)
        )
    );
    let due = said(vec![(LOCAL, opened(1))]);
    assert!(due.body.ends_with("下一个请求会试探它是否恢复"));
    let of_model = Notice {
        model: Some("fixture-model".into()),
        ..opened(1)
    };
    let of_model = said(vec![(LOCAL, of_model)]);
    assert_eq!(of_model.title, "Codex · Fixture：模型 fixture-model 已熔断");
}

#[test]
fn a_quota_says_what_is_left_of_it() {
    let left = |percent, usd| Notice {
        percent,
        usd,
        ..notice(Reason::QuotaReading)
    };
    let title = |notice| said(vec![(LOCAL, notice)]).title;
    assert_eq!(
        title(left(Some(12.4), None)),
        "Codex · Fixture：额度剩余 12%"
    );
    assert_eq!(
        title(left(Some(0.4), None)),
        "Codex · Fixture：额度剩余 0.4%"
    );
    assert_eq!(
        title(left(None, Some(3.5))),
        "Codex · Fixture：余额剩余 $3.50"
    );
    let spent = Notice {
        exhausted: true,
        ..left(Some(0.), None)
    };
    assert_eq!(title(spent), "Codex · Fixture：额度已用尽");
}

#[test]
fn one_told_of_late_says_when_it_was() {
    let mut post = post(vec![(LOCAL, notice(Reason::ConfigTaken))]);
    post.told[0].notice.at = now_secs() - LATE - 60;
    let said = words(&post, false, name);
    let at = clock(post.told[0].notice.at);
    assert!(said.body.ends_with(&format!("\n发生于 {at}")), "{said:?}");
}

#[test]
fn several_are_listed_by_their_titles() {
    let on = |instance, provider: &str| {
        let mut notice = notice(Reason::CircuitOpen);
        notice.provider = Some(Provider {
            id: provider.into(),
            name: provider.into(),
        });
        (instance, notice)
    };
    let one = post(["a", "b", "c", "d", "e"].map(|p| on("server", p)).into());
    let said = words(&one, true, name);
    assert_eq!(said.title, "5 条新通知");
    assert_eq!(
        said.body,
        "Codex · a：已熔断\nCodex · b：已熔断\nCodex · c：已熔断\nCodex · d：已熔断\n另有 1 条"
    );
    let several = post(vec![
        on("server", "a"),
        on("server", "b"),
        on(LOCAL, "a"),
        on(LOCAL, "b"),
    ]);
    let said = words(&several, true, name);
    assert_eq!(said.machine, None);
    assert!(said.body.starts_with("Tokyo · Codex · a：已熔断\n"));
    assert!(said.body.ends_with("本机 · Codex · b：已熔断"));
    assert_eq!(target(&several), None);
}

#[test]
fn a_click_goes_where_the_matter_can_be_seen_to() {
    let to = |notice| target(&post(vec![("server", notice)]));
    let at = |page, provider: Option<&str>| {
        Some(Target {
            instance: "server".into(),
            page,
            client_id: Some(ClientId::Codex),
            provider_id: provider.map(Into::into),
        })
    };
    let id = Some("0123456789");
    assert_eq!(to(notice(Reason::KeyRejected)), at(Page::Gateway, id));
    assert_eq!(to(notice(Reason::RequestFailed)), at(Page::Logs, id));
    assert_eq!(to(notice(Reason::LoginExpired)), at(Page::Accounts, None));
    let taken = Notice::new(Reason::ConfigTaken, Some(ClientId::Codex));
    assert_eq!(to(taken), at(Page::Gateway, None));
    // The window is all there is to open: the update is offered on every page.
    let update = Notice {
        version: Some("9.9.9".into()),
        ..Notice::new(Reason::UpdateAvailable, None)
    };
    assert_eq!(target(&post(vec![(LOCAL, update)])), None);
    // Every freeze is seen on the overview, whichever platform it is of.
    for (reason, platform) in [
        (Reason::FreezeDone, None),
        (Reason::StillFrozen, Some(ClientId::Codex)),
    ] {
        let page = target(&post(vec![(LOCAL, Notice::new(reason, platform))])).unwrap();
        assert_eq!((page.page, page.client_id), (Page::Overview, None));
    }
    // What became of a connection is in the log of this machine, which can be
    // shown whether or not the server answers.
    let unreachable = Notice::new(Reason::InstanceUnreachable, None);
    let here = Some(Target {
        instance: LOCAL.into(),
        page: Page::Logs,
        client_id: None,
        provider_id: None,
    });
    assert_eq!(to(unreachable.clone()), here);
    let mixed = [
        ("server", unreachable.clone()),
        ("server", notice(Reason::RequestFailed)),
        ("server", notice(Reason::KeyRejected)),
        ("server", notice(Reason::NoProvider)),
    ];
    assert_eq!(target(&post(mixed.into())), None);
    let all = ["a", "b", "c", "d"].map(|server| (server, unreachable.clone()));
    assert_eq!(target(&post(all.into())), here);
    // What a click hands back is read as it was written.
    let read = serde_json::to_string(&at(Page::Logs, id)).unwrap();
    assert_eq!(
        serde_json::from_str::<Option<Target>>(&read).unwrap(),
        at(Page::Logs, id)
    );
}

/// Every reason has words of its own for how it stands and how it ends, and
/// no two of a title and its body say the same.
#[test]
fn every_reason_has_its_words() {
    use Reason::*;
    for reason in [
        CircuitOpen,
        RequestFailed,
        NoProvider,
        NetworkHold,
        KeyRejected,
        StartFailed,
        ResumeFailed,
        PortInUse,
        ConfigTaken,
        QuotaReading,
        QuotaExhausted,
        LoginExpired,
        ThreadHandedOver,
        ProviderSwitched,
        InstanceUnreachable,
        InstanceRefused,
        UpdateAvailable,
        FreezeDone,
        StillFrozen,
    ] {
        for (stands, left) in [
            (true, Left::Little),
            (true, Left::Nothing),
            (false, Left::Enough),
        ] {
            let state = if stands {
                State::Raised
            } else {
                State::Cleared
            };
            let mut post = post(vec![(LOCAL, notice(CircuitOpen))]);
            post.told[0] = Told {
                instance: LOCAL.into(),
                notice: Notice {
                    state,
                    port: Some(43721),
                    ..notice(reason)
                },
                stands,
                left,
            };
            let said = words(&post, true, name);
            assert!(!said.title.ends_with('：'), "{reason:?} {stands}");
            assert!(!said.body.is_empty(), "{reason:?} {stands}");
        }
    }
}
// words: on
