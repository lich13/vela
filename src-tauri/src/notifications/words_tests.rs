// words: off
use super::*;
use crate::{
    gateway::ClientId::{self, *},
    notice::{Provider, Sent, State},
};
use std::time::Instant;
use Reason::*;

const HOUR: u64 = 3_600;

/// What `notices`, each of its instance, come to, and what their end does.
fn both(notices: Vec<(&str, Notice)>) -> (Vec<Post>, Vec<Post>) {
    let rules = crate::core::NoticePreferences {
        routing: true,
        ..Default::default()
    };
    let mut book = super::super::book::Book::default();
    let mut seq = 0;
    let mut say = |state| {
        for (instance, notice) in &notices {
            seq += 1;
            let notice = Notice {
                seq,
                state,
                ..notice.clone()
            };
            let run = (*instance).into();
            book.hear(instance, Sent { run, notice }, &rules, Instant::now());
        }
        book.take(&rules, Instant::now())
    };
    (say(State::Raised), say(State::Cleared))
}
/// The one notification `notices` come to.
fn post(notices: Vec<(&str, Notice)>) -> Post {
    let mut posts = both(notices).0;
    assert_eq!(posts.len(), 1);
    posts.remove(0)
}
fn of(platform: ClientId, reason: Reason, provider: &str) -> Notice {
    Notice {
        provider: (!provider.is_empty()).then(|| Provider {
            id: format!("{provider}-id"),
            name: provider.into(),
        }),
        ..Notice::new(reason, Some(platform))
    }
}
fn notice(reason: Reason) -> Notice {
    of(Codex, reason, "Fixture")
}
fn failed(platform: ClientId, provider: &str, cause: Cause) -> Notice {
    Notice {
        cause: Some(cause),
        ..of(platform, RequestFailed, provider)
    }
}
fn waiting(platform: ClientId, provider: &str, cause: Cause) -> Notice {
    Notice {
        waiting: true,
        ..failed(platform, provider, cause)
    }
}
fn name(id: &str) -> Option<String> {
    (id == "server").then(|| "Tokyo".into())
}
/// Has `notices` of this machine alone say so as they stand.
fn says(notices: impl Into<Vec<Notice>>, title: &str, body: &str) {
    let here = notices.into().into_iter().map(|notice| (LOCAL, notice));
    check(&post(here.collect()), title, body);
}
/// The same as they have ended, `after` seconds from when they began.
fn ends(notices: impl Into<Vec<Notice>>, after: u64, title: &str, body: &str) {
    let here = notices.into().into_iter().map(|notice| (LOCAL, notice));
    let mut over = both(here.collect()).1;
    assert_eq!(over.len(), 1, "{title}");
    over[0].told[0].at = over[0].told[0].since + after;
    assert!(!over[0].told[0].stands);
    check(&over[0], title, body);
}
fn check(post: &Post, title: &str, body: &str) {
    let said = words(post, false, name);
    assert_eq!((said.title.as_str(), said.body.as_str()), (title, body));
    assert!(said.body.lines().count() <= 2, "{body}");
}

#[test]
fn requests_that_fail_say_whose_and_why() {
    let given = "请求失败，客户端已收到错误";
    let general = format!("{given}\n可以等它恢复，或换用其他供应商");
    for (cause, why) in [
        (Cause::Connection, "Fixture 连不上"),
        (Cause::Service, "Fixture 服务出错"),
        (Cause::Timeout, "Fixture 响应超时"),
        (Cause::Interrupted, "Fixture 中途断开了响应"),
        (Cause::RateLimit, "Fixture 限制了请求频率"),
        (Cause::UsageLimit, "Fixture 已到用量上限"),
        (Cause::Capacity, "Fixture 容量不足"),
        (Cause::Protocol, "Fixture 的响应无法识别"),
        (Cause::Unknown, "Fixture 没有完成请求"),
    ] {
        let title = format!("Codex 用不了：{why}");
        says([failed(Codex, "Fixture", cause)], &title, &general);
    }
    says(
        [failed(Codex, "Fixture", Cause::ModelUnavailable)],
        "Codex 用不了：Fixture 没有所请求的模型",
        &format!("{given}\n请换一个模型，或换用其他供应商"),
    );
    says(
        [notice(RequestFailed)],
        "Codex 用不了：Fixture 没有完成请求",
        &general,
    );
    let at = now_secs() + HOUR;
    let limited = Notice {
        retry_at: Some(at),
        ..failed(Codex, "Fixture", Cause::UsageLimit)
    };
    says(
        [limited],
        "Codex 用不了：Fixture 已到用量上限",
        &format!("预计 {} 恢复\n着急可以换用其他供应商", clock(at)),
    );
    let unserved = of(Codex, NoProvider, "");
    says(
        [unserved.clone()],
        "Codex 用不了：没有可用的供应商",
        &format!("{given}\n请在网关页加入或启用支持该模型的供应商"),
    );
    // The provider that failed says more than that none was left.
    says(
        [unserved, failed(Codex, "Fixture", Cause::Service)],
        "Codex 用不了：Fixture 服务出错",
        &general,
    );
}

#[test]
fn several_platforms_and_providers_are_one_sentence() {
    let down = |platform| failed(platform, "Fixture", Cause::Service);
    let general = "请求失败，客户端已收到错误\n可以等它恢复，或换用其他供应商";
    for (platforms, who) in [
        (vec![Codex], "Codex"),
        (vec![Codex, Claude], "Codex、Claude Code"),
        (vec![Codex, Claude, Grok], "Codex、Claude Code、Grok Build"),
        (vec![Codex, Claude, Grok, Pi], "Codex 等 4 个平台"),
    ] {
        let title = format!("{who} 用不了：Fixture 服务出错");
        let all: Vec<_> = platforms.into_iter().map(down).collect();
        says(all, &title, general);
    }
    // One was passed by, and the client had the failure of the next.
    says(
        [
            waiting(Codex, "Fixture", Cause::Service),
            failed(Codex, "Backup", Cause::Timeout),
        ],
        "Codex 用不了：2 家供应商都没有完成请求",
        "试过 Fixture、Backup，客户端已收到错误\n可以等它们恢复，或加入其他供应商",
    );
    let many = ["A", "B", "C", "D"].map(|name| failed(Codex, name, Cause::Service));
    says(
        many,
        "Codex 用不了：4 家供应商都没有完成请求",
        "试过 A 等 4 家，客户端已收到错误\n可以等它们恢复，或加入其他供应商",
    );
    // What only waits on another platform is not told of as failed.
    says(
        [
            down(Codex),
            waiting(Claude, "Fixture", Cause::Service),
            of(Grok, NetworkHold, "Fixture"),
        ],
        "Codex 用不了：Fixture 服务出错",
        "请求失败，客户端已收到错误\nClaude Code、Grok Build 在等待，恢复后自动继续",
    );
}

#[test]
fn requests_that_wait_say_that_none_is_lost() {
    let kept = "请求没有丢，恢复后自动继续\n着急可以换用其他供应商";
    says(
        [of(Codex, NetworkHold, "Fixture")],
        "Codex 在等待：Fixture 连不上",
        kept,
    );
    for (cause, why) in [
        (Cause::Connection, "连不上"),
        (Cause::Service, "服务出错"),
        (Cause::Timeout, "响应超时"),
        (Cause::RateLimit, "限制了请求频率"),
        (Cause::UsageLimit, "已到用量上限"),
        (Cause::Capacity, "容量不足"),
        (Cause::Protocol, "没有完成请求"),
    ] {
        let title = format!("Codex 在等待：Fixture {why}");
        says([waiting(Codex, "Fixture", cause)], &title, kept);
    }
    let at = now_secs() + HOUR;
    says(
        [Notice {
            retry_at: Some(at),
            ..waiting(Codex, "Fixture", Cause::UsageLimit)
        }],
        "Codex 在等待：Fixture 已到用量上限",
        &format!(
            "请求没有丢，预计 {} 恢复后自动继续\n着急可以换用其他供应商",
            clock(at)
        ),
    );
    // Two that are out of reach at once are the network's affair.
    says(
        [
            of(Codex, NetworkHold, "Fixture"),
            of(Claude, NetworkHold, "Backup"),
        ],
        "Codex、Claude Code 在等待：网络不通",
        "网络恢复后自动继续，不用处理",
    );
    says(
        [
            waiting(Codex, "Fixture", Cause::Service),
            of(Codex, NetworkHold, "Backup"),
        ],
        "Codex 在等待：2 家供应商都没有完成请求",
        "请求没有丢，恢复后自动继续\n着急可以加入其他供应商",
    );
}

#[test]
fn requests_that_are_answered_again_say_for_how_long_they_were_not() {
    let gave_up = || [failed(Codex, "Fixture", Cause::Service)];
    let waited = || {
        [
            of(Codex, NetworkHold, "Fixture"),
            waiting(Claude, "Fixture", Cause::Service),
        ]
    };
    ends(
        gave_up(),
        12 * 60 + 20,
        "Codex 已恢复",
        "中断了约 12 分钟，已停下的任务需要重新发送",
    );
    ends(
        gave_up(),
        10,
        "Codex 已恢复",
        "中断了约 1 分钟，已停下的任务需要重新发送",
    );
    ends(
        waited(),
        12 * 60,
        "Codex、Claude Code 已恢复",
        "中断了约 12 分钟，等待的请求已自动继续",
    );
    ends(
        gave_up(),
        3 * HOUR,
        "Codex 已恢复",
        "已停下的任务需要重新发送",
    );
    ends(
        waited(),
        3 * HOUR,
        "Codex、Claude Code 已恢复",
        "等待的请求已自动继续",
    );
}

#[test]
fn a_key_says_whether_another_provider_stood_in() {
    let key = |cause, passed_on| Notice {
        cause: Some(cause),
        passed_on,
        ..notice(KeyRejected)
    };
    let claude = |notice| Notice {
        platform: Some(Claude),
        ..notice
    };
    says(
        [key(Cause::Authentication, false)],
        "Codex 用不了：Fixture 的 Key 失效",
        "请更换 Key，或换用其他供应商",
    );
    says(
        [key(Cause::Permission, false)],
        "Codex 用不了：Fixture 的 Key 没有权限",
        "请更换 Key，或换用其他供应商",
    );
    says(
        [
            key(Cause::Authentication, true),
            claude(key(Cause::Authentication, true)),
        ],
        "Fixture 的 Key 失效",
        "Codex、Claude Code 已改用其他供应商\n请更换 Key",
    );
    says(
        [key(Cause::Permission, true)],
        "Fixture 的 Key 没有权限",
        "Codex 已改用其他供应商\n请检查它的权限，或更换 Key",
    );
    // Of two platforms the one that is left without is told of.
    says(
        [
            key(Cause::Authentication, true),
            claude(key(Cause::Authentication, false)),
        ],
        "Claude Code 用不了：Fixture 的 Key 失效",
        "请更换 Key，或换用其他供应商",
    );
    ends(
        [key(Cause::Authentication, false)],
        60,
        "Fixture 的 Key 可以用了",
        "Codex 的请求已恢复正常",
    );
}

#[test]
fn a_quota_that_is_low_says_how_low_and_when_it_starts_over() {
    let read = |percent, usd| Notice {
        percent,
        usd,
        ..notice(QuotaReading)
    };
    let at = now_secs() + HOUR;
    let of_window = |window| Notice {
        retry_at: Some(at),
        window,
        ..read(Some(12.4), None)
    };
    let title = "Fixture 额度剩 12%";
    for (window, resets) in [
        (Some(Window::FiveHours), "5 小时额度 {} 重置"),
        (Some(Window::Day), "每日额度 {} 重置"),
        (Some(Window::Week), "每周额度 {} 重置"),
        (Some(Window::Month), "每月额度 {} 重置"),
        (Some(Window::Unknown), "{} 重置"),
        (None, "{} 重置"),
    ] {
        let body = format!("{}\nCodex 在用", resets.replace("{}", &clock(at)));
        says([of_window(window)], title, &body);
    }
    says(
        [read(Some(0.4), None)],
        "Fixture 额度剩 0.4%",
        "用完后请求会失败\nCodex 在用",
    );
    // The platform with the least left speaks for them all.
    let there = Notice {
        platform: Some(Claude),
        ..read(None, Some(3.5))
    };
    says(
        [read(None, Some(4.)), there],
        "Fixture 余额剩 $3.50",
        "用完后请求会失败，请及时充值\nCodex、Claude Code 在用",
    );
}

#[test]
fn a_quota_that_has_run_out_says_what_comes_of_it() {
    let at = now_secs() + HOUR;
    let refused = |cause, passed_on, window: Option<Window>| Notice {
        cause: Some(cause),
        passed_on,
        window,
        retry_at: window.is_some().then_some(at),
        ..notice(QuotaExhausted)
    };
    for (window, back) in [
        (Window::FiveHours, "5 小时额度 {} 恢复"),
        (Window::Day, "每日额度 {} 恢复"),
        (Window::Week, "每周额度 {} 恢复"),
        (Window::Month, "每月额度 {} 恢复"),
        (Window::Unknown, "预计 {} 恢复"),
    ] {
        let back = back.replace("{}", &clock(at));
        says(
            [refused(Cause::UsageLimit, false, Some(window))],
            "Codex 用不了：Fixture 额度已用完",
            &format!("{back}\n着急可以换用其他供应商"),
        );
        says(
            [refused(Cause::UsageLimit, true, Some(window))],
            "Fixture 额度已用完",
            &format!("Codex 已改用其他供应商\n{back}"),
        );
    }
    says(
        [refused(Cause::UsageLimit, false, None)],
        "Codex 用不了：Fixture 额度已用完",
        "请等额度重置，或换用其他供应商",
    );
    says(
        [refused(Cause::UsageLimit, true, None)],
        "Fixture 额度已用完",
        "Codex 已改用其他供应商",
    );
    says(
        [refused(Cause::Balance, false, None)],
        "Codex 用不了：Fixture 余额不足",
        "请充值，或换用其他供应商",
    );
    says(
        [refused(Cause::Balance, true, None)],
        "Fixture 余额不足",
        "Codex 已改用其他供应商\n要继续用它，请充值",
    );
    // No request was refused yet.
    let spent = |percent, usd, retry_at| Notice {
        percent,
        usd,
        retry_at,
        window: retry_at.map(|_| Window::FiveHours),
        exhausted: true,
        ..notice(QuotaReading)
    };
    says(
        [spent(Some(0.), None, Some(at))],
        "Fixture 额度已用完",
        &format!("5 小时额度 {} 恢复\nCodex 在用", clock(at)),
    );
    says(
        [spent(None, Some(0.), None)],
        "Fixture 余额不足",
        "请充值，或换用其他供应商\nCodex 在用",
    );
    ends(
        [refused(Cause::UsageLimit, false, None)],
        60,
        "Fixture 额度已恢复",
        "Codex 的请求已恢复正常",
    );
}

/// The last notification `steps` come to, each shown before the next is
/// heard.
fn last(steps: Vec<Notice>) -> Post {
    let rules = crate::core::NoticePreferences::default();
    let mut book = super::super::book::Book::default();
    let mut last = None;
    for (at, notice) in steps.into_iter().enumerate() {
        let seq = at as u64 + 1;
        let run = LOCAL.into();
        let notice = Notice { seq, ..notice };
        book.hear(LOCAL, Sent { run, notice }, &rules, Instant::now());
        last = book.take(&rules, Instant::now()).pop().or(last);
    }
    last.unwrap()
}

#[test]
fn a_quota_that_is_back_says_what_is_left() {
    let refused = |state| Notice {
        state,
        ..notice(QuotaExhausted)
    };
    let read = |percent, usd| Notice {
        percent,
        usd,
        exhausted: percent == Some(0.) || usd == Some(0.),
        ..notice(QuotaReading)
    };
    let title = "Fixture 额度已恢复";
    for (percent, usd, left) in [
        (Some(100.), None, "目前剩 100%"),
        (None, Some(20.), "目前剩 $20.00"),
    ] {
        let steps = vec![
            refused(State::Raised),
            read(percent, usd),
            refused(State::Cleared),
        ];
        check(&last(steps), title, left);
        // The next reading is what tells of it, where nobody was refused.
        let steps = vec![
            read(percent.map(|_| 0.), usd.map(|_| 0.)),
            read(percent, usd),
        ];
        check(&last(steps), title, left);
    }
    // What was read as spent has no say once requests are answered.
    for (percent, usd) in [(Some(0.), None), (None, Some(0.))] {
        let steps = vec![
            read(percent, usd),
            refused(State::Raised),
            refused(State::Cleared),
        ];
        check(&last(steps), title, "Codex 的请求已恢复正常");
    }
}

/// A time of another day has its date.
#[test]
fn a_time_is_told_by_the_clock() {
    use chrono::{Days, Local};
    let tomorrow = Local::now().checked_add_days(Days::new(1)).unwrap();
    let at = tomorrow
        .date_naive()
        .and_hms_opt(14, 49, 39)
        .and_then(|at| at.and_local_timezone(Local).single())
        .unwrap();
    let spent = Notice {
        retry_at: Some(at.timestamp() as u64),
        window: Some(Window::FiveHours),
        ..notice(QuotaExhausted)
    };
    says(
        [spent],
        "Codex 用不了：Fixture 额度已用完",
        &format!(
            "5 小时额度 {} 14:49 恢复\n着急可以换用其他供应商",
            at.format("%m-%d")
        ),
    );
    let now = Local::now();
    assert_eq!(
        clock(now.timestamp() as u64),
        now.format("%H:%M").to_string()
    );
}

#[test]
fn gateways_and_their_clients_say_where_the_requests_go() {
    let with = |platform, reason, cause: Option<Cause>, port| Notice {
        cause,
        port,
        ..of(platform, reason, "")
    };
    says(
        [
            with(Codex, PortInUse, None, Some(43_721)),
            with(Claude, PortInUse, None, Some(43_721)),
        ],
        "网关没有启动：端口 43721 被占用",
        "Codex、Claude Code 的请求发不出去\n请关闭占用端口的程序，或在网关页换一个端口",
    );
    says(
        [with(Codex, ResumeFailed, Some(Cause::Changed), None)],
        "Codex 的网关没有启动",
        "Vela 没有运行时，客户端的配置被改动过\n请在网关页重新启用",
    );
    says(
        [with(Codex, ResumeFailed, None, None)],
        "Codex 的网关没有启动",
        "请求可能没有经过网关\n请在网关页重新启用",
    );
    ends(
        [
            with(Codex, PortInUse, None, Some(43_721)),
            with(Claude, ResumeFailed, None, None),
        ],
        60,
        "网关已启动",
        "Codex、Claude Code 的请求重新经过网关",
    );
    says(
        [with(Codex, ConfigTaken, None, None)],
        "Codex 没有走网关",
        "配置被其他程序改掉，请求可能直接发往别处\n要继续用网关，请在网关页重新启用",
    );
    ends(
        [with(Codex, ConfigTaken, None, None)],
        60,
        "Codex 已重新走网关",
        "客户端的配置已改回",
    );
    says(
        [with(Claude, LoginExpired, None, None)],
        "Claude Code 登录已过期",
        "请在 Claude Code 里重新登录",
    );
    ends(
        [with(Claude, LoginExpired, None, None)],
        60,
        "Claude Code 登录已更新",
        "账号可以继续使用",
    );
}

#[test]
fn machines_versions_and_what_went_another_way_have_their_words() {
    let machine = |reason| vec![("server", Notice::new(reason, None))];
    check(
        &post(machine(InstanceUnreachable)),
        "Tokyo 连不上",
        "已断开超过 5 分钟，Vela 会继续重连\n期间收不到它的通知",
    );
    check(
        &post(machine(InstanceRefused)),
        "Tokyo 拒绝了连接",
        "已停止自动重连，请在“管理实例”里测试连接",
    );
    check(
        &both(machine(InstanceUnreachable)).1[0],
        "Tokyo 已重新连上",
        "它的通知恢复接收",
    );
    // The title has its name, and no other line says it again.
    let said = words(&post(machine(InstanceUnreachable)), true, name);
    assert_eq!(said.machine, None);

    let update = Notice {
        version: Some("9.9.9".into()),
        ..Notice::new(UpdateAvailable, None)
    };
    says(
        [update],
        "Vela 9.9.9 可以更新",
        "点击侧栏的“更新到 v9.9.9”即可安装",
    );
    says(
        [notice(ProviderSwitched)],
        "Codex 改用 Fixture",
        "前一家供应商没有完成请求",
    );
    says(
        [notice(ThreadHandedOver)],
        "Codex 的线程改由 Fixture 继续",
        "压缩后换了供应商",
    );
    says(
        [Notice::new(FreezeDone, None)],
        "可以合盖了",
        "进行中的请求已全部收尾\n新请求会暂存，解冻后继续",
    );
    says(
        [of(Codex, StillFrozen, "")],
        "Codex 仍在冻结，有请求在等",
        "有请求已等待 5 分钟\n请在总览解冻，或设置恢复时间",
    );
}

#[test]
fn the_machine_has_a_line_of_its_own_where_there_is_more_than_one() {
    let failed = failed(Codex, "Fixture", Cause::Service);
    let of = |instance, others| words(&post(vec![(instance, failed.clone())]), others, name);
    assert_eq!(of("server", true).machine.as_deref(), Some("Tokyo"));
    assert_eq!(of(LOCAL, true).machine.as_deref(), Some("本机"));
    assert_eq!(of(LOCAL, false).machine, None);
}

#[test]
fn a_provider_without_a_name_goes_by_its_number() {
    let mut nameless = failed(Codex, "", Cause::Service);
    nameless.provider = Some(Provider {
        id: "0123456789".into(),
        name: String::new(),
    });
    let said = words(&post(vec![(LOCAL, nameless)]), false, name);
    assert_eq!(said.title, "Codex 用不了：供应商 01234567 服务出错");
}

#[test]
fn one_told_of_late_says_when_it_was() {
    let mut post = post(vec![(LOCAL, of(Codex, ConfigTaken, ""))]);
    post.told[0].at = now_secs() - LATE - 60;
    let said = words(&post, false, name);
    let at = clock(post.told[0].at);
    assert!(said.body.ends_with(&format!("\n发生于 {at}")), "{said:?}");
}

#[test]
fn several_are_listed_by_their_titles_with_the_gravest_first() {
    let key = |provider: &str| Notice {
        cause: Some(Cause::Authentication),
        passed_on: true,
        ..of(Codex, KeyRejected, provider)
    };
    let down = || failed(Codex, "Fixture", Cause::Service);
    let mut one: Vec<_> = ["A", "B", "C", "D"].map(|p| ("server", key(p))).into();
    one.push(("server", down()));
    let said = words(&post(one), true, name);
    assert_eq!(said.title, "Codex 用不了：Fixture 服务出错，另有 4 件");
    assert_eq!(said.machine.as_deref(), Some("Tokyo"));
    assert_eq!(said.body, "A 的 Key 失效\nB 的 Key 失效\nC 的 Key 失效");
    // Of several machines each line says which.
    let several = post(vec![
        ("server", down()),
        (LOCAL, key("A")),
        ("server", Notice::new(InstanceUnreachable, None)),
        (LOCAL, key("B")),
    ]);
    let said = words(&several, true, name);
    assert_eq!(said.machine, None);
    assert_eq!(
        said.title,
        "Tokyo · Codex 用不了：Fixture 服务出错，另有 3 件"
    );
    assert_eq!(
        said.body,
        "本机 · A 的 Key 失效\n本机 · B 的 Key 失效\nTokyo 连不上"
    );
}

#[test]
fn a_click_goes_where_the_matter_can_be_seen_to() {
    let to = |notices: Vec<Notice>| {
        let there = notices.into_iter().map(|notice| ("server", notice));
        target(&post(there.collect())).unwrap()
    };
    let at = |page, client_id, provider: Option<&str>| Target {
        instance: "server".into(),
        page,
        client_id,
        provider_id: provider.map(Into::into),
        action: None,
    };
    let (codex, fixture) = (Some(Codex), Some("Fixture-id"));
    let down = |platform, provider| failed(platform, provider, Cause::Service);
    assert_eq!(
        to(vec![down(Codex, "Fixture")]),
        at(Page::Gateway, codex, fixture)
    );
    assert_eq!(
        to(vec![down(Codex, "Fixture"), down(Codex, "Backup")]),
        at(Page::Gateway, codex, None)
    );
    assert_eq!(
        to(vec![of(Codex, NoProvider, "")]),
        at(Page::Gateway, codex, None)
    );
    assert_eq!(
        to(vec![down(Codex, "Fixture"), down(Claude, "Fixture")]),
        at(Page::Overview, None, None)
    );
    // A key is replaced where it is edited, one of two platforms at a time.
    let edit = Target {
        action: Some(Action::Edit),
        ..at(Page::Gateway, codex, fixture)
    };
    let key = |platform| of(platform, KeyRejected, "Fixture");
    assert_eq!(to(vec![key(Codex)]), edit);
    assert_eq!(
        to(vec![key(Codex), key(Claude)]),
        at(Page::Gateway, codex, fixture)
    );
    let over = &both(vec![("server", key(Codex))]).1[0];
    assert_eq!(target(over), Some(at(Page::Gateway, codex, fixture)));
    assert_eq!(
        to(vec![notice(QuotaExhausted)]),
        at(Page::Gateway, codex, fixture)
    );
    for reason in [PortInUse, ResumeFailed, ConfigTaken] {
        assert_eq!(
            to(vec![of(Codex, reason, "")]),
            at(Page::Gateway, codex, None)
        );
    }
    assert_eq!(
        to(vec![of(Codex, LoginExpired, "")]),
        at(Page::Accounts, codex, None)
    );
    for reason in [ProviderSwitched, ThreadHandedOver] {
        assert_eq!(to(vec![notice(reason)]), at(Page::Logs, None, None));
    }
    // Every freeze is seen on the overview, whichever platform it is of.
    for frozen in [Notice::new(FreezeDone, None), of(Codex, StillFrozen, "")] {
        assert_eq!(to(vec![frozen]), at(Page::Overview, None, None));
    }
    // The window is all there is to open: the update is offered on every page.
    let update = Notice {
        version: Some("9.9.9".into()),
        ..Notice::new(UpdateAvailable, None)
    };
    assert_eq!(target(&post(vec![(LOCAL, update)])), None);
    // Several of one instance are all in its log.
    let keys = ["A", "B", "C", "D"].map(|provider| of(Codex, KeyRejected, provider));
    assert_eq!(to(keys.clone().into()), at(Page::Logs, None, None));
    let [first, second, ..] = keys;
    let mixed = vec![
        ("server", first.clone()),
        ("server", second.clone()),
        (LOCAL, first),
        (LOCAL, second),
    ];
    assert_eq!(target(&post(mixed)), None);
    // What a click hands back is read as it was written, by an app that
    // knows of no action as well.
    let read = serde_json::to_string(&edit).unwrap();
    assert_eq!(serde_json::from_str::<Target>(&read).unwrap(), edit);
    let plain = serde_json::to_value(at(Page::Logs, None, None)).unwrap();
    assert!(plain.get("action").is_none());
}

/// What became of a machine is seen to in the list of them, which opens over
/// whichever instance is shown.
#[test]
fn a_click_on_a_machine_opens_the_list_of_them() {
    for reason in [InstanceUnreachable, InstanceRefused] {
        let one = post(vec![("server", Notice::new(reason, None))]);
        assert_eq!(target(&one).unwrap().page, Page::Instances);
    }
    let all = ["a", "b", "c", "d"].map(|id| (id, Notice::new(InstanceUnreachable, None)));
    assert_eq!(target(&post(all.into())).unwrap().page, Page::Instances);
    assert_eq!(
        serde_json::to_value(Page::Instances).unwrap(),
        serde_json::json!("instances")
    );
}
// words: on
