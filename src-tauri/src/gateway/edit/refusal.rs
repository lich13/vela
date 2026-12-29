//! Which edits are of which client. One that is another's is refused before
//! anything else is looked at, in words that name whose it is.
use super::super::{
    code,
    model::{Delegated, Edit, Store},
    provider_protocol::Protocol,
    AppError, ClientId, Result,
};

/// Refuses `edit` where it is none of `client`'s, or asks of one of its
/// providers what they cannot do. `account_saved` tells whether Vela's account
/// list holds a login.
pub(super) fn check(
    client: ClientId,
    store: &Store,
    edit: &Edit,
    account_saved: impl Fn(&str) -> bool,
) -> Result<()> {
    conversations(client, store, edit)?;
    operation(client, edit)?;
    account(client, edit, account_saved)?;
    delegated(client, edit)?;
    added(client, edit)
}
fn refuse(told: &str) -> Result<()> {
    Err(AppError::new(code::CLIENT, told))
}

/// The conversations a provider is to take over.
fn conversations(client: ClientId, store: &Store, edit: &Edit) -> Result<()> {
    let (id, compacted, new, asked) = match edit {
        Edit::TakeoverProvider {
            id,
            handoff_after_compaction,
            take_new_threads,
        } => (id, handoff_after_compaction, take_new_threads, true),
        Edit::PolicyProvider {
            id,
            handoff_after_compaction,
            take_new_threads,
            ..
        } => (id, handoff_after_compaction, take_new_threads, false),
        _ => return Ok(()),
    };
    let (compacted, new) = (*compacted == Some(true), *new == Some(true));
    let told = if !client.hands_over_new() && (asked || compacted || new) {
        "接管策略仅适用于 Codex 和 Claude Code"
    } else if !client.hands_over_compacted() && compacted {
        "pi 不适用压缩后接管"
    } else if new
        && store
            .connection(client, id)
            .is_some_and(|c| c.protocol == Protocol::GeminiNative)
    {
        "Gemini 协议的请求不带会话标识，不能接收新线程"
    } else {
        return Ok(());
    };
    Err(AppError::new(code::SETTINGS, told))
}

/// The operations only some clients' gateways have.
fn operation(client: ClientId, edit: &Edit) -> Result<()> {
    use ClientId::{Claude, Codex, Dsh, Grok, Pi};
    let (of, told): (&[ClientId], _) = match edit {
        Edit::ModelCatalog { .. } => (&[Codex, Grok], "接管模型列表仅适用于 Codex 和 Grok Build"),
        Edit::ModelCatalogSource { .. } => (&[Codex], "官方模型列表仅适用于 Codex"),
        Edit::OfficialLogin { .. } => (&[Claude], "官方登录仅适用于 Claude Code"),
        Edit::SaveGrokProvider { .. } => (&[Grok], "此操作仅适用于 Grok Build"),
        Edit::SaveDshProvider { .. } | Edit::DshModelsProvider { .. } => {
            (&[Dsh], "此操作仅适用于 DSH")
        }
        Edit::SavePiProvider { .. }
        | Edit::SetPiDefault { .. }
        | Edit::RewritePiNode { .. }
        | Edit::SetPiWeb { .. } => (&[Pi], "此操作仅适用于 pi"),
        Edit::ModelMapProvider { .. } => (&[Claude], "此操作仅适用于 Claude Code"),
        _ => return Ok(()),
    };
    if of.contains(&client) {
        Ok(())
    } else {
        refuse(told)
    }
}

/// An account provider is only of the client its account is for, and is
/// bound only to a login the account list holds.
fn account(client: ClientId, edit: &Edit, saved: impl Fn(&str) -> bool) -> Result<()> {
    let of_client = match edit {
        Edit::SaveProvider { kind, .. } | Edit::SaveDshProvider { kind, .. } => {
            kind.is_none_or(|kind| kind.client() == client)
        }
        Edit::ImportCopy { copy } => copy.of_client(client),
        Edit::ImportCopies { copies } => copies.iter().all(|copy| copy.of_client(client)),
        _ => true,
    };
    if !of_client {
        return refuse("所选账号类型不适用于此客户端");
    }
    match edit {
        Edit::SaveProvider {
            account: Some(id), ..
        } if !id.is_empty() && !saved(id) => Err(AppError::new(
            code::ACCOUNT,
            "所选 ChatGPT 账号不在账号列表中，请刷新后重试",
        )),
        _ => Ok(()),
    }
}

/// The requests a provider form asks that the provider take over.
fn delegated(client: ClientId, edit: &Edit) -> Result<()> {
    let asked = |kind| match edit {
        Edit::SaveProvider { delegate, .. } | Edit::SaveGrokProvider { delegate, .. } => {
            delegate.enables(kind)
        }
        Edit::SaveDshProvider {
            take_web_search,
            take_web_fetch,
            ..
        } => match kind {
            Delegated::WebSearch => *take_web_search == Some(true),
            Delegated::WebFetch => *take_web_fetch == Some(true),
            Delegated::Compaction | Delegated::Auxiliary => false,
        },
        _ => false,
    };
    const SIDE: &str = "压缩与辅助请求接管仅适用于 Codex 和 Claude Code";
    for (kind, told) in [
        (Delegated::Compaction, SIDE),
        (Delegated::Auxiliary, SIDE),
        (
            Delegated::WebSearch,
            "网络搜索请求接管仅适用于 Codex、Claude Code、Antigravity、Grok Build 和 DSH",
        ),
        (Delegated::WebFetch, "网页抓取请求接管仅适用于 DSH"),
    ] {
        if asked(kind) && !client.delegates(kind) {
            return refuse(told);
        }
    }
    Ok(())
}

/// How a provider is added: not every client has a connection of its own to
/// take one from, and DeepSeek Harness's come through a form of their own.
fn added(client: ClientId, edit: &Edit) -> Result<()> {
    match (client, edit) {
        (ClientId::Dsh, Edit::SaveProvider { .. } | Edit::Import) => {
            refuse("请在 DSH 供应商表单添加 Chat Completions 连接")
        }
        (ClientId::Agy, Edit::Import) => refuse("请添加 Antigravity API 供应商"),
        // Each of pi's own is a node by itself.
        (ClientId::Pi, Edit::Import) => refuse("请添加 pi 供应商"),
        _ => Ok(()),
    }
}
