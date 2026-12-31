//! What a notification says, in the language the app is shown in. A notice
//! has codes alone, and each matter has its words here: whether requests get
//! through and why not in the title, on which machine under it, and what comes
//! of it and what to do below, in two lines at the most.
use super::{
    book::{Left, Matter, Part, Post, Told},
    Action, Page, Target,
};
use crate::{
    i18n::tr,
    instances::LOCAL,
    notice::{Cause, Notice, Reason, Window},
    storage::now_secs,
};

/// One told of this long after it happened says when that was.
const LATE: u64 = 10 * 60;
/// Names are given in a row up to so many.
const ROW: usize = 3;
/// How long an outage lasted is told in minutes, and beyond these not at all.
const MINUTES: u64 = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Words {
    pub title: String,
    /// Which machine it is of, where there is more than this one.
    pub machine: Option<String>,
    pub body: String,
}

/// The words for `post`; `name` knows the machines besides this one, and
/// `others` whether there are any.
pub(super) fn words(post: &Post, others: bool, name: impl Fn(&str) -> Option<String>) -> Words {
    let machine = |instance: &str| {
        if instance == LOCAL {
            tr!("本机")
        } else {
            name(instance).unwrap_or_else(|| tr!("已删除的实例"))
        }
    };
    let first = &post.told[0];
    let instance = &first.key.instance;
    let alone = post.told.iter().all(|told| told.key.instance == *instance);
    // A server's own connection has its name in the title already.
    let named = |told: &Told| told.key.matter == Matter::Machine;
    let subtitle = (others && alone && !post.told.iter().all(named)).then(|| machine(instance));
    let (title, lines) = text(first, &machine(instance));
    if post.told.len() == 1 {
        return Words {
            title,
            machine: subtitle,
            body: lines.join("\n"),
        };
    }
    let line = |told: &Told| {
        let machine = machine(&told.key.instance);
        let (title, _) = text(told, &machine);
        if alone || named(told) {
            title
        } else {
            format!("{machine} · {title}")
        }
    };
    let rest: Vec<_> = post.listed()[1..].iter().map(line).collect();
    Words {
        title: tr!("{}，另有 {} 件", line(first), post.told.len() - 1),
        machine: subtitle,
        body: rest.join("\n"),
    }
}

/// Where a click on `post` goes, but for opening the window.
pub(super) fn target(post: &Post) -> Option<Target> {
    let first = &post.told[0];
    let to = |page| Target {
        instance: first.key.instance.clone(),
        page,
        client_id: None,
        provider_id: None,
        action: None,
    };
    if post.told.iter().all(|t| t.key.matter == Matter::Machine) {
        return Some(to(Page::Instances));
    }
    if post.told.len() > 1 {
        // Several are looked up in the log they are all in.
        let of_first = |told: &Told| told.key.instance == first.key.instance;
        return post.told.iter().all(of_first).then(|| to(Page::Logs));
    }
    let part = &first.parts[0].notice;
    let of_platform = |page| Target {
        client_id: part.platform,
        ..to(page)
    };
    let of_provider = |action| Target {
        provider_id: part.provider.as_ref().map(|p| p.id.clone()),
        action,
        ..of_platform(Page::Gateway)
    };
    let alone = first
        .parts
        .iter()
        .all(|other| other.notice.platform == part.platform);
    Some(match first.key.matter {
        Matter::Requests if !alone => to(Page::Overview),
        Matter::Requests => {
            let one = |other: &Part| other.notice.provider == part.provider;
            if first.parts.iter().all(one) {
                of_provider(None)
            } else {
                of_platform(Page::Gateway)
            }
        }
        Matter::Key => of_provider((first.stands && alone).then_some(Action::Edit)),
        Matter::Quota => of_provider(None),
        Matter::Gateway | Matter::Config => of_platform(Page::Gateway),
        Matter::Login => of_platform(Page::Accounts),
        Matter::Routing => to(Page::Logs),
        Matter::Freeze => to(Page::Overview),
        // The update is offered beside every page.
        Matter::Machine | Matter::Update => return None,
    })
}

/// What is the matter and, a line each, what comes of it and what to do.
/// `machine` is the name of the one it is of.
fn text(told: &Told, machine: &str) -> (String, Vec<String>) {
    let parts: Vec<_> = told.parts.iter().collect();
    let notice = &told.parts[0].notice;
    let (title, mut lines) = match told.key.matter {
        Matter::Requests if told.stands => unanswered(&parts),
        Matter::Requests => answered(told, &parts),
        Matter::Gateway => gateway(told.stands, &parts),
        Matter::Key => key(told.stands, &parts),
        Matter::Quota => quota(told.stands, &parts),
        Matter::Config if told.stands => (
            tr!("{} 没有走网关", platforms(&parts)),
            vec![
                tr!("配置被其他程序改掉，请求可能直接发往别处"),
                tr!("要继续用网关，请在网关页重新启用"),
            ],
        ),
        Matter::Config => (
            tr!("{} 已重新走网关", platforms(&parts)),
            vec![tr!("客户端的配置已改回")],
        ),
        Matter::Login if told.stands => (
            tr!("{} 登录已过期", platforms(&parts)),
            vec![tr!("请在 {} 里重新登录", platforms(&parts))],
        ),
        Matter::Login => (
            tr!("{} 登录已更新", platforms(&parts)),
            vec![tr!("账号可以继续使用")],
        ),
        Matter::Machine if !told.stands => {
            (tr!("{} 已重新连上", machine), vec![tr!("它的通知恢复接收")])
        }
        Matter::Machine if notice.reason == Reason::InstanceRefused => (
            tr!("{} 拒绝了连接", machine),
            vec![tr!("已停止自动重连，请在“管理实例”里测试连接")],
        ),
        Matter::Machine => (
            tr!("{} 连不上", machine),
            vec![
                tr!("已断开超过 5 分钟，Vela 会继续重连"),
                tr!("期间收不到它的通知"),
            ],
        ),
        Matter::Freeze if notice.reason == Reason::FreezeDone => (
            tr!("可以合盖了"),
            vec![
                tr!("进行中的请求已全部收尾"),
                tr!("新请求会暂存，解冻后继续"),
            ],
        ),
        Matter::Freeze => (
            tr!("{} 仍在冻结，有请求在等", platforms(&parts)),
            vec![
                tr!("有请求已等待 5 分钟"),
                tr!("请在总览解冻，或设置恢复时间"),
            ],
        ),
        Matter::Routing if notice.reason == Reason::ThreadHandedOver => (
            tr!("{} 的线程改由 {} 继续", platforms(&parts), provider(notice)),
            vec![tr!("压缩后换了供应商")],
        ),
        Matter::Routing => (
            tr!("{} 改用 {}", platforms(&parts), provider(notice)),
            vec![tr!("前一家供应商没有完成请求")],
        ),
        Matter::Update => {
            let version = notice.version.as_deref().unwrap_or_default();
            (
                tr!("Vela {} 可以更新", version),
                vec![tr!("点击侧栏的“更新到 v{}”即可安装", version)],
            )
        }
    };
    if told.stands && now_secs().saturating_sub(told.at) > LATE {
        lines.push(tr!("发生于 {}", clock(told.at)));
    }
    (title, lines)
}

/// A client was given no failure of that one yet.
fn waits(notice: &Notice) -> bool {
    notice.waiting || notice.reason == Reason::NetworkHold
}
fn unconnected(notice: &Notice) -> bool {
    notice.reason == Reason::NetworkHold || notice.cause == Some(Cause::Connection)
}
/// Requests that are not answered: a platform whose client was given a
/// failure has failed, and the others wait.
fn unanswered(parts: &[&Part]) -> (String, Vec<String>) {
    let only_waits = |part: &&Part| {
        let of = |other: &&Part| other.notice.platform == part.notice.platform;
        !parts.iter().any(|other| of(other) && !waits(&other.notice))
    };
    let (waiting, failed): (Vec<_>, Vec<_>) = parts.iter().copied().partition(only_waits);
    if failed.is_empty() {
        return held(&waiting);
    }
    let who = platforms(&failed);
    let tried = providers(&failed);
    let given = |part: &&&Part| part.notice.provider.is_some();
    let lead = failed
        .iter()
        .filter(given)
        .find(|part| !waits(&part.notice))
        .or_else(|| failed.iter().find(given))
        .map(|part| &part.notice);
    let cause = lead.and_then(|lead| {
        if unconnected(lead) {
            Some(Cause::Connection)
        } else {
            lead.cause
        }
    });
    let mut back = None;
    let (title, next) = match tried.as_slice() {
        [] => (
            tr!("{} 用不了：没有可用的供应商", who),
            tr!("请在网关页加入或启用支持该模型的供应商"),
        ),
        [one] => {
            back = lead.and_then(ends);
            let title = match cause {
                Some(Cause::Connection) => tr!("{} 用不了：{} 连不上", who, one),
                Some(Cause::Service) => tr!("{} 用不了：{} 服务出错", who, one),
                Some(Cause::Timeout) => tr!("{} 用不了：{} 响应超时", who, one),
                Some(Cause::Interrupted) => tr!("{} 用不了：{} 中途断开了响应", who, one),
                Some(Cause::RateLimit) => tr!("{} 用不了：{} 限制了请求频率", who, one),
                Some(Cause::UsageLimit) => tr!("{} 用不了：{} 已到用量上限", who, one),
                Some(Cause::Capacity) => tr!("{} 用不了：{} 容量不足", who, one),
                Some(Cause::ModelUnavailable) => {
                    tr!("{} 用不了：{} 没有所请求的模型", who, one)
                }
                Some(Cause::Protocol) => tr!("{} 用不了：{} 的响应无法识别", who, one),
                _ => tr!("{} 用不了：{} 没有完成请求", who, one),
            };
            let next = if cause == Some(Cause::ModelUnavailable) {
                tr!("请换一个模型，或换用其他供应商")
            } else if back.is_some() {
                tr!("着急可以换用其他供应商")
            } else {
                tr!("可以等它恢复，或换用其他供应商")
            };
            (title, next)
        }
        several => (
            tr!("{} 用不了：{} 家供应商都没有完成请求", who, several.len()),
            tr!("可以等它们恢复，或加入其他供应商"),
        ),
    };
    let first = match back {
        Some(at) => tr!("预计 {} 恢复", clock(at)),
        None if tried.len() > 1 => {
            let tried = row(&tried, |first, all| tr!("{} 等 {} 家", first, all));
            tr!("试过 {}，客户端已收到错误", tried)
        }
        None => tr!("请求失败，客户端已收到错误"),
    };
    let next = if waiting.is_empty() {
        next
    } else {
        tr!("{} 在等待，恢复后自动继续", platforms(&waiting))
    };
    (title, vec![first, next])
}
/// Requests that all wait.
fn held(parts: &[&Part]) -> (String, Vec<String>) {
    let who = platforms(parts);
    let waited_for = providers(parts);
    let lead = &parts[0].notice;
    let [one] = waited_for.as_slice() else {
        if parts.iter().all(|part| unconnected(&part.notice)) {
            return (
                tr!("{} 在等待：网络不通", who),
                vec![tr!("网络恢复后自动继续，不用处理")],
            );
        }
        return (
            tr!(
                "{} 在等待：{} 家供应商都没有完成请求",
                who,
                waited_for.len()
            ),
            vec![
                tr!("请求没有丢，恢复后自动继续"),
                tr!("着急可以加入其他供应商"),
            ],
        );
    };
    let title = match lead.cause {
        _ if unconnected(lead) => tr!("{} 在等待：{} 连不上", who, one),
        Some(Cause::Service) => tr!("{} 在等待：{} 服务出错", who, one),
        Some(Cause::Timeout) => tr!("{} 在等待：{} 响应超时", who, one),
        Some(Cause::RateLimit) => tr!("{} 在等待：{} 限制了请求频率", who, one),
        Some(Cause::UsageLimit) => tr!("{} 在等待：{} 已到用量上限", who, one),
        Some(Cause::Capacity) => tr!("{} 在等待：{} 容量不足", who, one),
        _ => tr!("{} 在等待：{} 没有完成请求", who, one),
    };
    let kept = match ends(lead) {
        Some(at) => tr!("请求没有丢，预计 {} 恢复后自动继续", clock(at)),
        None => tr!("请求没有丢，恢复后自动继续"),
    };
    (title, vec![kept, tr!("着急可以换用其他供应商")])
}
/// Requests that are answered again.
fn answered(told: &Told, parts: &[&Part]) -> (String, Vec<String>) {
    let minutes = (told.at.saturating_sub(told.since) + 30) / 60;
    let long = minutes > MINUTES;
    let minutes = minutes.max(1);
    let line = match (parts.iter().all(|part| waits(&part.notice)), long) {
        (true, false) => tr!("中断了约 {} 分钟，等待的请求已自动继续", minutes),
        (true, true) => tr!("等待的请求已自动继续"),
        (false, false) => tr!("中断了约 {} 分钟，已停下的任务需要重新发送", minutes),
        (false, true) => tr!("已停下的任务需要重新发送"),
    };
    (tr!("{} 已恢复", platforms(parts)), vec![line])
}

fn gateway(stands: bool, parts: &[&Part]) -> (String, Vec<String>) {
    if !stands {
        return (
            tr!("网关已启动"),
            vec![tr!("{} 的请求重新经过网关", platforms(parts))],
        );
    }
    let mut taken = parts.to_vec();
    taken.retain(|part| part.notice.port.is_some());
    if let Some(port) = taken.first().and_then(|part| part.notice.port) {
        return (
            tr!("网关没有启动：端口 {} 被占用", port),
            vec![
                tr!("{} 的请求发不出去", platforms(&taken)),
                tr!("请关闭占用端口的程序，或在网关页换一个端口"),
            ],
        );
    }
    let changed = |part: &&Part| part.notice.cause == Some(Cause::Changed);
    let why = if parts.iter().all(changed) {
        tr!("Vela 没有运行时，客户端的配置被改动过")
    } else {
        tr!("请求可能没有经过网关")
    };
    (
        tr!("{} 的网关没有启动", platforms(parts)),
        vec![why, tr!("请在网关页重新启用")],
    )
}

fn key(stands: bool, parts: &[&Part]) -> (String, Vec<String>) {
    let mut failed = parts.to_vec();
    failed.retain(|part| !part.notice.passed_on);
    let lead = &failed.first().unwrap_or(&parts[0]).notice;
    let name = provider(lead);
    if !stands {
        return (
            tr!("{} 的 Key 可以用了", name),
            vec![tr!("{} 的请求已恢复正常", platforms(parts))],
        );
    }
    let forbidden = lead.cause == Some(Cause::Permission);
    if failed.is_empty() {
        let (title, next) = if forbidden {
            (
                tr!("{} 的 Key 没有权限", name),
                tr!("请检查它的权限，或更换 Key"),
            )
        } else {
            (tr!("{} 的 Key 失效", name), tr!("请更换 Key"))
        };
        return (title, vec![passed_on(parts), next]);
    }
    let who = platforms(&failed);
    (
        if forbidden {
            tr!("{} 用不了：{} 的 Key 没有权限", who, name)
        } else {
            tr!("{} 用不了：{} 的 Key 失效", who, name)
        },
        vec![tr!("请更换 Key，或换用其他供应商")],
    )
}
fn passed_on(parts: &[&Part]) -> String {
    tr!("{} 已改用其他供应商", platforms(parts))
}

fn quota(stands: bool, parts: &[&Part]) -> (String, Vec<String>) {
    let of = |wanted: &dyn Fn(&Part) -> bool| {
        let mut some = parts.to_vec();
        some.retain(|part| wanted(part));
        some
    };
    let refused = |part: &Part| part.notice.reason == Reason::QuotaExhausted;
    // The one with the least left speaks for them.
    let least = |parts: &[&Part]| {
        let left = |part: &Part| {
            let notice = &part.notice;
            notice.percent.or(notice.usd).unwrap_or(f64::INFINITY)
        };
        let of = parts.iter().min_by(|a, b| left(a).total_cmp(&left(b)));
        of.map(|part| part.notice.clone())
    };
    let in_use = || tr!("{} 在用", platforms(parts));
    if !stands {
        let read = of(&|part| !refused(part));
        let now = least(&read).and_then(|read| match (read.percent, read.usd) {
            (Some(left), _) => Some(tr!("目前剩 {}%", percent(left))),
            (None, left) => left.map(|left| tr!("目前剩 ${}", format!("{left:.2}"))),
        });
        return (
            tr!("{} 额度已恢复", provider(&parts[0].notice)),
            vec![now.unwrap_or_else(|| tr!("{} 的请求已恢复正常", platforms(parts)))],
        );
    }
    let spent = of(&|part| part.left == Left::Nothing);
    if spent.is_empty() {
        let Some(read) = least(parts) else {
            return Default::default();
        };
        let name = provider(&read);
        let (title, next) = match (read.percent, read.usd) {
            (Some(left), _) => (
                tr!("{} 额度剩 {}%", name, percent(left)),
                resets(&read).unwrap_or_else(|| tr!("用完后请求会失败")),
            ),
            (None, Some(left)) => (
                tr!("{} 余额剩 ${}", name, format!("{left:.2}")),
                tr!("用完后请求会失败，请及时充值"),
            ),
            _ => (tr!("{} 额度不多了", name), tr!("用完后请求会失败")),
        };
        return (title, vec![next, in_use()]);
    }
    let failed = of(&|part| refused(part) && !part.notice.passed_on);
    let taken_on = of(&|part| refused(part));
    let lead = &[&failed, &taken_on, &spent]
        .into_iter()
        .find_map(|parts| parts.first())
        .expect("something is spent")
        .notice;
    let name = provider(lead);
    let back = back(lead);
    let balance = back.is_none()
        && (lead.cause == Some(Cause::Balance) || (lead.percent.is_none() && lead.usd.is_some()));
    if !failed.is_empty() {
        let who = platforms(&failed);
        return (
            if balance {
                tr!("{} 用不了：{} 余额不足", who, name)
            } else {
                tr!("{} 用不了：{} 额度已用完", who, name)
            },
            match back {
                Some(back) => vec![back, tr!("着急可以换用其他供应商")],
                None => vec![refill(balance)],
            },
        );
    }
    let title = if balance {
        tr!("{} 余额不足", name)
    } else {
        tr!("{} 额度已用完", name)
    };
    let lines = if taken_on.is_empty() {
        vec![back.unwrap_or_else(|| refill(balance)), in_use()]
    } else {
        let next = back.or_else(|| balance.then(|| tr!("要继续用它，请充值")));
        std::iter::once(passed_on(&taken_on)).chain(next).collect()
    };
    (title, lines)
}
fn refill(balance: bool) -> String {
    if balance {
        tr!("请充值，或换用其他供应商")
    } else {
        tr!("请等额度重置，或换用其他供应商")
    }
}
/// When a quota that is low starts over.
fn resets(notice: &Notice) -> Option<String> {
    let at = clock(ends(notice)?);
    Some(match notice.window {
        Some(Window::FiveHours) => tr!("5 小时额度 {} 重置", at),
        Some(Window::Day) => tr!("每日额度 {} 重置", at),
        Some(Window::Week) => tr!("每周额度 {} 重置", at),
        Some(Window::Month) => tr!("每月额度 {} 重置", at),
        Some(Window::Unknown) | None => tr!("{} 重置", at),
    })
}
/// When one that is spent has some again.
fn back(notice: &Notice) -> Option<String> {
    let at = clock(ends(notice)?);
    Some(match notice.window {
        Some(Window::FiveHours) => tr!("5 小时额度 {} 恢复", at),
        Some(Window::Day) => tr!("每日额度 {} 恢复", at),
        Some(Window::Week) => tr!("每周额度 {} 恢复", at),
        Some(Window::Month) => tr!("每月额度 {} 恢复", at),
        Some(Window::Unknown) | None => tr!("预计 {} 恢复", at),
    })
}
fn ends(notice: &Notice) -> Option<u64> {
    notice.retry_at.filter(|at| *at > now_secs())
}

/// `names` in a row, or `many` of the first and how many there are.
fn row(names: &[String], many: impl Fn(&str, usize) -> String) -> String {
    if names.len() > ROW {
        many(&names[0], names.len())
    } else {
        names.join(&tr!("、"))
    }
}
fn each(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut each = Vec::new();
    for name in names {
        if !each.contains(&name) {
            each.push(name);
        }
    }
    each
}
fn platforms(parts: &[&Part]) -> String {
    let named = parts.iter().filter_map(|part| part.notice.platform);
    row(&each(named.map(|p| p.name().to_owned())), |first, all| {
        tr!("{} 等 {} 个平台", first, all)
    })
}
fn providers(parts: &[&Part]) -> Vec<String> {
    let of = parts.iter().map(|part| &part.notice);
    each(of.filter(|n| n.provider.is_some()).map(provider))
}
/// What the provider is called.
fn provider(notice: &Notice) -> String {
    match &notice.provider {
        Some(provider) if provider.name.is_empty() => {
            let id: String = provider.id.chars().take(8).collect();
            tr!("供应商 {}", id)
        }
        Some(provider) => provider.name.clone(),
        None => String::new(),
    }
}

fn percent(left: f64) -> String {
    let digits = usize::from(left > 0. && left < 1.);
    format!("{left:.digits$}")
}
/// The time of day, with the day where it is not today.
fn clock(at: u64) -> String {
    use chrono::{DateTime, Local};
    let Some(at) = DateTime::from_timestamp(at as i64, 0).map(|at| at.with_timezone(&Local)) else {
        return String::new();
    };
    let today = at.date_naive() == Local::now().date_naive();
    at.format(if today { "%H:%M" } else { "%m-%d %H:%M" })
        .to_string()
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
