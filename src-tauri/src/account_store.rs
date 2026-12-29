//! What is done the same way to the accounts saved of Claude Code, of pi and
//! of Antigravity. Each has a file and a shape of its own, which other
//! versions read as well: nothing here decides what either looks like.
use crate::{
    errors::code,
    storage::{self, AppError, Result},
};
use parking_lot::Mutex;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};

mod exchange;
mod vault;
mod watch;
pub(crate) use exchange::{unusable, Exchange};
pub(crate) use vault::{change, outlasts, Vault};
pub(crate) use watch::{interrupted, poll, tell, Watch, Watched};

/// From when an account was the one signed in, as Claude Code's accounts and
/// pi's have it. Antigravity's file has the account under another name.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivationSpan {
    pub account: String,
    pub since_ms: i64,
}
/// Has `account` be the one signed in from `at` on, and answers whether it
/// was not already.
pub(crate) fn push_span(spans: &mut Vec<ActivationSpan>, account: &str, at: i64) -> bool {
    if spans.last().map(|span| span.account.as_str()) == Some(account) {
        return false;
    }
    let since_ms = at.max(spans.last().map_or(0, |span| span.since_ms));
    spans.push(ActivationSpan {
        account: account.to_owned(),
        since_ms,
    });
    true
}
/// Keeps the digest of a login whose account was deleted among the last ones.
pub(crate) fn remember_observed(observed: &mut Vec<String>, digest: String) {
    observed.retain(|seen| *seen != digest);
    if observed.len() >= 64 {
        observed.drain(..observed.len() - 63);
    }
    observed.push(digest);
}
/// The name of an account as it is kept.
pub(crate) fn clean_label(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(AppError::new(
            code::NAME,
            "名称需为 1–100 个字符，不能包含控制字符",
        ));
    }
    Ok(name.to_owned())
}
/// The version the vault `bytes` says it is of. A later one may keep what
/// this one cannot read at all, so it is looked at on its own.
pub(crate) fn schema(bytes: &[u8]) -> Option<u64> {
    let vault: Value = serde_json::from_slice(bytes).ok()?;
    vault["schema"].as_u64()
}
/// Reads `app`'s vault `file`, `None` where there is none.
pub(crate) fn load<V: DeserializeOwned>(file: &Path, app: &str, version: u32) -> Result<Option<V>> {
    let Some(bytes) = storage::read_optional(file)? else {
        return Ok(None);
    };
    let found = schema(&bytes);
    if found.is_some_and(|found| found > u64::from(version)) {
        let message = format!("{app} 账号库版本较新，请更新 Vela");
        return Err(AppError::new(code::STORE_VERSION, &message));
    }
    let vault = serde_json::from_slice(&bytes).ok();
    if found != Some(u64::from(version)) || vault.is_none() {
        let message = format!("{app} 账号库无法读取，原文件已保留");
        return Err(AppError::new(code::STORE, &message));
    }
    Ok(vault)
}
/// How long a round of the poll waits for whoever changes the vault. Tests
/// share the lock around it across threads, and a switch in one of them may
/// hold it for seconds on a slow runner: there a poll waits it out rather
/// than look like one that found nothing.
pub(crate) const POLL_LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 1 });
/// Does `work`, which may wait as long as the keychain takes to answer, and
/// has `renew` mark the locks every `beat` meanwhile, as their holder does
/// while it works: left unmarked that long they are taken for abandoned.
/// `work` is handed the same marking, for a step it must not take once the
/// locks are someone else's: it marks them then and answers whether they
/// are still this holder's. Answers what `work` gave and whether the locks
/// were this holder's to the end. Once one is someone else's nothing is
/// marked again.
pub(crate) fn kept_while<T>(
    beat: Duration,
    renew: &mut (dyn FnMut() -> bool + Send),
    work: impl FnOnce(&dyn Fn() -> bool) -> T,
) -> (T, bool) {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    // Emptied once a lock is someone else's.
    let marker = Mutex::new(Some(renew));
    let mark = || {
        let mut renew = marker.lock();
        let kept = renew.as_mut().is_some_and(|renew| renew());
        if !kept {
            *renew = None;
        }
        kept
    };
    std::thread::scope(|scope| {
        // Dropped when `work` is over, which is what ends the marking.
        let (over, wait) = channel::<()>();
        let marking = scope.spawn(move || {
            while matches!(wait.recv_timeout(beat), Err(RecvTimeoutError::Timeout)) {
                if !mark() {
                    return false;
                }
            }
            mark()
        });
        let done = work(&mark);
        drop(over);
        (done, marking.join().unwrap_or(false))
    })
}
