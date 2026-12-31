//! What a notification says, in the language the app is shown in. A notice
//! has codes alone, and each has its words here: what is the matter in the
//! title, on which machine under it, and why and what comes of it below.
use super::{
    book::{Left, Post, Told},
    Page, Target,
};
use crate::{
    i18n::tr,
    instances::LOCAL,
    notice::{Category, Cause, Reason},
    storage::now_secs,
};

/// One told of this long after it happened says when that was.
const LATE: u64 = 10 * 60;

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
    let title = |told: &Told| headline(told, &machine);
    let first = &post.told[0];
    let alone = post.told.iter().all(|told| told.instance == first.instance);
    // A server's own connection has its name in the title already.
    let named = first.notice.category == Category::Instances;
    if post.told.len() == 1 {
        return Words {
            title: title(first),
            machine: (others && !named).then(|| machine(&first.instance)),
            body: body(first).join("\n"),
        };
    }
    let mut lines: Vec<_> = post
        .listed()
        .iter()
        .map(|told| {
            if alone || told.notice.category == Category::Instances {
                title(told)
            } else {
                format!("{} · {}", machine(&told.instance), title(told))
            }
        })
        .collect();
    let more = post.told.len() - lines.len();
    if more > 0 {
        lines.push(tr!("另有 {} 条", more));
    }
    Words {
        title: tr!("{} 条新通知", post.told.len()),
        machine: (others && alone && !named).then(|| machine(&first.instance)),
        body: lines.join("\n"),
    }
}

/// Where a click on `post` goes, but for opening the window.
pub(super) fn target(post: &Post) -> Option<Target> {
    let first = &post.told[0];
    let notice = &first.notice;
    // What became of the connection to a server is in this machine's own log:
    // the server's is out of reach with it.
    let machine = |told: &Told| match told.notice.category {
        Category::Instances => LOCAL.to_owned(),
        _ => told.instance.clone(),
    };
    let at = |page| Target {
        instance: machine(first),
        page,
        client_id: notice.platform,
        provider_id: None,
    };
    if post.told.len() > 1 {
        // Several are looked up in the log they are all in.
        let alone = post.told.iter().all(|told| machine(told) == machine(first));
        return alone.then(|| Target {
            client_id: None,
            ..at(Page::Logs)
        });
    }
    let of_provider = |page| Target {
        provider_id: notice.provider.as_ref().map(|p| p.id.clone()),
        ..at(page)
    };
    Some(match notice.reason {
        Reason::CircuitOpen
        | Reason::KeyRejected
        | Reason::QuotaReading
        | Reason::QuotaExhausted => of_provider(Page::Gateway),
        Reason::RequestFailed
        | Reason::NoProvider
        | Reason::NetworkHold
        | Reason::ThreadHandedOver
        | Reason::ProviderSwitched => of_provider(Page::Logs),
        Reason::InstanceUnreachable | Reason::InstanceRefused => at(Page::Logs),
        Reason::LoginExpired => at(Page::Accounts),
        Reason::StartFailed | Reason::ResumeFailed | Reason::PortInUse | Reason::ConfigTaken => {
            at(Page::Gateway)
        }
        Reason::FreezeDone | Reason::StillFrozen => Target {
            client_id: None,
            ..at(Page::Overview)
        },
        // The update is offered beside every page.
        Reason::UpdateAvailable | Reason::Unknown => return None,
    })
}

/// Whose it is and what is the matter.
fn headline(told: &Told, machine: &impl Fn(&str) -> String) -> String {
    let notice = &told.notice;
    if notice.reason == Reason::UpdateAvailable {
        let version = notice.version.as_deref().unwrap_or_default();
        return tr!("Vela {} 可以更新", version);
    }
    if notice.reason == Reason::FreezeDone {
        return tr!("可以合盖了");
    }
    let whose = if notice.category == Category::Instances {
        machine(&told.instance)
    } else {
        let platform = notice.platform.map_or("Vela", |platform| platform.name());
        match &notice.provider {
            Some(provider) if provider.name.is_empty() => {
                let id: String = provider.id.chars().take(8).collect();
                format!("{platform} · {}", tr!("供应商 {}", id))
            }
            Some(provider) => format!("{platform} · {}", provider.name),
            None => platform.into(),
        }
    };
    let matter = if told.stands {
        matter(told)
    } else {
        over(told)
    };
    tr!("{}：{}", whose, matter)
}
fn matter(told: &Told) -> String {
    let notice = &told.notice;
    match notice.reason {
        Reason::CircuitOpen => match &notice.model {
            Some(model) => tr!("模型 {} 已熔断", model),
            None => tr!("已熔断"),
        },
        Reason::RequestFailed => tr!("请求失败"),
        Reason::NoProvider => tr!("没有可用的供应商"),
        Reason::NetworkHold => tr!("网络不通"),
        Reason::KeyRejected => tr!("Key 被拒绝"),
        Reason::StartFailed => tr!("网关启动失败"),
        Reason::ResumeFailed => tr!("网关未能恢复"),
        Reason::PortInUse => match notice.port {
            Some(port) => tr!("端口 {} 被占用", port),
            None => tr!("端口被占用"),
        },
        Reason::ConfigTaken => tr!("配置被其他程序修改"),
        Reason::QuotaReading | Reason::QuotaExhausted if told.left == Left::Nothing => {
            tr!("额度已用尽")
        }
        Reason::QuotaReading | Reason::QuotaExhausted => match (notice.percent, notice.usd) {
            (Some(left), _) => tr!("额度剩余 {}%", percent(left)),
            (None, Some(left)) => tr!("余额剩余 ${}", format!("{left:.2}")),
            _ => tr!("额度不足"),
        },
        Reason::LoginExpired => tr!("登录已过期"),
        Reason::ThreadHandedOver => tr!("已接管线程"),
        Reason::ProviderSwitched => tr!("已接替处理请求"),
        Reason::InstanceUnreachable => tr!("已连不上 5 分钟"),
        Reason::InstanceRefused => tr!("已停止自动重连"),
        Reason::StillFrozen => tr!("仍在冻结，有请求在等"),
        Reason::UpdateAvailable | Reason::FreezeDone | Reason::Unknown => String::new(),
    }
}
/// What is well again.
fn over(told: &Told) -> String {
    let notice = &told.notice;
    match notice.reason {
        Reason::CircuitOpen => match &notice.model {
            Some(model) => tr!("模型 {} 的熔断已解除", model),
            None => tr!("熔断已解除"),
        },
        Reason::NoProvider => tr!("已有可用的供应商"),
        Reason::NetworkHold => tr!("网络已恢复"),
        Reason::KeyRejected => tr!("Key 已可用"),
        Reason::StartFailed | Reason::ResumeFailed | Reason::PortInUse => tr!("网关已启动"),
        Reason::ConfigTaken => tr!("配置已改回网关"),
        Reason::QuotaReading | Reason::QuotaExhausted => tr!("额度已恢复"),
        Reason::LoginExpired => tr!("登录已更新"),
        Reason::InstanceUnreachable | Reason::InstanceRefused => tr!("已重新连接"),
        _ => tr!("请求已恢复正常"),
    }
}

/// Why, and what comes of it, a line each.
fn body(told: &Told) -> Vec<String> {
    let notice = &told.notice;
    if !told.stands {
        return vec![match (notice.reason, notice.percent, notice.usd) {
            (Reason::QuotaReading, Some(left), _) => tr!("额度剩余 {}%", percent(left)),
            (Reason::QuotaReading, None, Some(left)) => {
                tr!("余额剩余 ${}", format!("{left:.2}"))
            }
            (Reason::ConfigTaken, ..) => tr!("客户端的请求重新经过网关"),
            (Reason::StartFailed | Reason::ResumeFailed | Reason::PortInUse, ..) => {
                tr!("网关重新接收请求")
            }
            (Reason::NetworkHold, ..) => tr!("暂存的请求已重新发送"),
            (Reason::CircuitOpen, ..) => tr!("它重新接收请求"),
            (Reason::LoginExpired, ..) => tr!("账号可以继续使用"),
            (Reason::InstanceUnreachable | Reason::InstanceRefused, ..) => {
                tr!("它的通知恢复接收")
            }
            _ => tr!("最近的请求已正常完成"),
        }];
    }
    let why = notice.cause.and_then(why);
    let count = notice.count;
    let mut lines = Vec::new();
    match notice.reason {
        Reason::CircuitOpen => {
            lines.extend(why);
            lines.push(match notice.retry_at {
                Some(at) if at > now_secs() => {
                    tr!("{} 之前不再向它发送请求，之后自动试探", clock(at))
                }
                _ => tr!("下一个请求会试探它是否恢复"),
            });
        }
        Reason::RequestFailed => {
            if count > 1 {
                lines.push(tr!("近 5 分钟 {} 个请求失败", count));
                lines.extend(why);
            } else {
                lines.extend(why);
                lines.push(tr!("这次请求没有完成，客户端已收到错误"));
            }
        }
        Reason::NoProvider => {
            if count > 1 {
                lines.push(tr!("近 5 分钟 {} 个请求没有供应商可用", count));
            }
            lines.push(tr!("请检查供应商是否熔断、停用或不支持所请求的模型"));
        }
        Reason::NetworkHold => lines.push(tr!("请求已暂存，网络恢复后自动重发")),
        Reason::KeyRejected => {
            if count > 1 {
                lines.push(tr!("近 5 分钟被拒绝 {} 次", count));
            }
            lines.extend(why);
            lines.push(tr!("请更换 Key 或检查它的权限"));
        }
        Reason::StartFailed => {
            lines.extend(why);
            lines.push(tr!("请求没有经过网关，请在网关页重新启用"));
        }
        Reason::ResumeFailed => {
            lines.extend(why);
            lines.push(tr!("请求没有经过网关，请在网关页处理后重新启用"));
        }
        Reason::PortInUse => {
            lines.push(tr!("另一个程序正在使用它，网关无法接收请求"));
            lines.push(tr!("请关闭那个程序，或在网关页更换端口"));
        }
        Reason::ConfigTaken => {
            lines.push(tr!("客户端的请求可能已不经过网关"));
            lines.push(tr!("需要网关时，请在网关页重新启用"));
        }
        Reason::QuotaReading | Reason::QuotaExhausted if told.left == Left::Nothing => {
            if notice.reason == Reason::QuotaExhausted {
                lines.push(tr!("上游以额度不足拒绝了请求"));
            }
            lines.push(tr!("请充值、等待额度重置或换用其他供应商"));
        }
        Reason::QuotaReading | Reason::QuotaExhausted => {
            lines.push(tr!("已低于设定的提醒值，用尽后请求会被拒绝"));
        }
        Reason::LoginExpired => lines.push(tr!("请在客户端重新登录")),
        Reason::ThreadHandedOver => lines.push(if count > 1 {
            tr!("近 5 分钟 {} 个线程改由它继续", count)
        } else {
            tr!("压缩后的线程改由它继续")
        }),
        Reason::ProviderSwitched => lines.push(if count > 1 {
            tr!("近 5 分钟 {} 个请求改由它完成", count)
        } else {
            tr!("前面的供应商没有完成请求，已改由它完成")
        }),
        Reason::InstanceUnreachable => lines.push(tr!("期间收不到它的通知")),
        Reason::InstanceRefused => lines.push(tr!("服务器拒绝了连接，请打开 Vela 查看原因")),
        Reason::UpdateAvailable => lines.push(tr!(
            "点击侧栏的“更新到 v{}”即可安装",
            notice.version.as_deref().unwrap_or_default()
        )),
        Reason::FreezeDone => {
            lines.push(tr!("进行中的请求已全部收尾"));
            lines.push(tr!("新请求会暂存，解冻后继续"));
        }
        Reason::StillFrozen => {
            lines.push(tr!("有请求已等待 5 分钟"));
            lines.push(tr!("请在总览解冻，或设置恢复时间"));
        }
        Reason::Unknown => {}
    }
    if now_secs().saturating_sub(notice.at) > LATE {
        lines.push(tr!("发生于 {}", clock(notice.at)));
    }
    lines
}
fn why(cause: Cause) -> Option<String> {
    Some(match cause {
        Cause::Authentication => tr!("上游不接受所用的凭据"),
        Cause::Permission => tr!("所用的凭据没有访问权限"),
        Cause::Balance => tr!("上游账户余额不足"),
        Cause::RateLimit => tr!("上游限制了请求频率"),
        Cause::UsageLimit => tr!("已达到上游的用量上限"),
        Cause::Capacity => tr!("上游容量不足"),
        Cause::ModelUnavailable => tr!("上游没有所请求的模型"),
        Cause::Service => tr!("上游服务出错"),
        Cause::Connection => tr!("无法连接上游"),
        Cause::Timeout => tr!("上游响应超时"),
        Cause::Interrupted => tr!("上游中途断开了响应"),
        Cause::Protocol => tr!("上游的响应无法识别"),
        Cause::Changed => tr!("客户端的配置已被改动"),
        Cause::Unknown => return None,
    })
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
