//! The runtime's look at an app's accounts, and what comes of it.
use super::Vault;
use crate::{
    errors::code,
    events::Reason,
    gateway::ClientId,
    runtime::{Event, PollFailure, Runtime},
    storage::{AppError, Result},
};
use serde::Serialize;

/// Accounts whose state goes to whoever watches, with a notice where a login
/// nobody had saved joined them.
pub(crate) trait Watched: Vault<State: Serialize + Send + 'static> {
    const CLIENT: ClientId;
    const ADDED_NOTICE: &'static str;
    fn added(state: &Self::State) -> bool;
    fn event(state: &Self::State) -> Event<'_>;
}
/// What the runtime's poll keeps of an app's logins between rounds.
#[derive(Default)]
pub(crate) struct Watch<M> {
    /// What tells a round that nothing changed since the logins were read.
    memo: M,
    /// The state whoever watches was last told, as it was told.
    told: Option<String>,
    failure: PollFailure,
}
/// One round of the runtime's poll. A login nobody had saved joins the
/// accounts whether or not anyone is watching; whoever watches is told the
/// state when it differs from the one told last, and of a login that newly
/// joined in a notice beside it. A failure goes to the journal once. `look`
/// may wait, and answers `None` where it looked at nothing.
pub(crate) async fn poll<V: Watched, M: Default + Send + 'static>(
    r: &Runtime,
    watch: &mut Watch<M>,
    look: impl FnOnce(&mut M) -> Result<Option<V::State>> + Send + 'static,
) {
    let mut memo = std::mem::take(&mut watch.memo);
    let polled = tokio::task::spawn_blocking(move || {
        let polled = look(&mut memo);
        (memo, polled)
    })
    .await;
    let polled = match polled {
        Ok((memo, polled)) => {
            watch.memo = memo;
            polled
        }
        Err(_) => Err(interrupted::<V>()),
    };
    match polled {
        // Nothing was looked at: what was told still stands.
        Ok(None) => {}
        Ok(Some(state)) => {
            watch.failure.over();
            let told = serde_json::to_string(&state).ok();
            if watch.told != told {
                watch.told = told;
                r.emit(V::event(&state));
            }
            if V::added(&state) {
                r.notice(V::ADDED_NOTICE);
            }
        }
        Err(error) => watch.failure.tell(
            &r.diagnostics,
            Some(V::CLIENT.into()),
            Reason::AccountSync,
            error,
        ),
    }
}
/// Tells whoever watches the accounts, and of a login that newly joined
/// them.
pub(crate) fn tell<V: Watched>(r: &Runtime, state: &V::State) {
    r.emit(V::event(state));
    if V::added(state) {
        r.notice(V::ADDED_NOTICE);
    }
}
/// Said where a look at the accounts did not come to its end.
pub(crate) fn interrupted<V: Vault>() -> AppError {
    let message = format!("读取 {} 账号任务异常中断", V::APP);
    AppError::new(code::PROCESS, &message)
}
