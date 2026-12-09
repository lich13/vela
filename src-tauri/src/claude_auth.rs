//! The Claude Code accounts Vela saves and switches between: what a window
//! is told about them and the commands that act on them. Claude Code is
//! never ended or restarted, and no token is ever refreshed here.
use crate::{
    errors::code,
    runtime::Event,
    storage::{self, AppError, Result},
    Runtime,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

// The vault, the switch and the poll that call the rest of it are yet to be
// written.
#[allow(dead_code)]
pub(crate) mod live;
// Taken by the switch, which is yet to be written.
#[allow(dead_code)]
mod locks;
use live::Paths;

#[cfg(feature = "desktop")]
type R<'a> = tauri::State<'a, Arc<Runtime>>;
const VAULT_SCHEMA: u32 = 1;
/// What a window is told when a login nobody had saved joined the accounts.
/// The poll says it as an `Event::Notice` beside the state it marks `added`;
/// the desktop app says it again to a main window that was hidden then.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) const ADDED_NOTICE: &str = "Claude 新账号已自动加入切换列表";
fn err(c: &str, msg: &str) -> AppError {
    AppError::new(c, msg)
}
/// What a command answers until the vault behind it is written.
fn pending() -> AppError {
    err(code::UNSUPPORTED, "Claude 账号功能尚未实现")
}

/// One saved account as a window is told of it: no identifier and no token.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAccountItem {
    /// Vela's own name for the saved account.
    pub id: String,
    pub name: String,
    /// The account's address, masked.
    pub email: Option<String>,
    pub organization: Option<String>,
    pub plan: Option<String>,
    pub current: bool,
    /// The saved login's refresh token has run out; it has to be made again.
    pub expired: bool,
    pub updated_at: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAuthState {
    /// This state is the first to list a login nobody had saved. It is for
    /// the host alone and no window or other instance is told.
    #[serde(skip)]
    pub added: bool,
    pub accounts: Vec<ClaudeAccountItem>,
    pub login_present: bool,
    /// Claude Code holds a login whose account cannot be told; nothing is
    /// saved or switched.
    pub login_unidentified: bool,
    /// The switch went through but `.claude.json` still names the previous
    /// account.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub profile_pending: bool,
    /// What a change has to have been made against: the saved accounts and
    /// whose login is the current one, but no token, so that a refreshed one
    /// is no conflict.
    pub revision: String,
}
/// What taking in an exported document did.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeImport {
    pub state: ClaudeAuthState,
    pub added: usize,
    /// Accounts whose saved login gave way to a newer one in the document.
    pub updated: usize,
    /// Accounts left as they were: the signed-in one, and those whose saved
    /// login is the same or newer.
    pub skipped: usize,
}

/// The saved accounts and Claude Code's login as a window is told of them.
/// Nothing is saved or looked at yet, so this is the state of an empty vault
/// with nobody signed in.
fn state_at(_paths: &Paths) -> Result<ClaudeAuthState> {
    let digested = serde_json::json!({"schema": VAULT_SCHEMA, "accounts": [], "login": null});
    Ok(ClaudeAuthState {
        added: false,
        accounts: Vec::new(),
        login_present: false,
        login_unidentified: false,
        profile_pending: false,
        revision: storage::digest(digested.to_string().as_bytes()),
    })
}
/// Puts the saved account `id` in place of Claude Code's login.
fn switch_account_at(
    _paths: &Paths,
    _id: &str,
    _expected_revision: &str,
) -> Result<ClaudeAuthState> {
    Err(pending())
}

pub async fn get_claude_auth_state(r: &Runtime) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let state = tokio::task::spawn_blocking(move || state_at(&paths))
        .await
        .map_err(|_| err(code::PROCESS, "读取 Claude 账号任务异常中断"))??;
    r.emit(Event::ClaudeAuth(&state));
    Ok(state)
}
pub async fn switch_claude_account(
    r: &Arc<Runtime>,
    id: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let paths = r.claude_auth_paths();
    let state =
        tokio::task::spawn_blocking(move || switch_account_at(&paths, &id, &expected_revision))
            .await
            .map_err(|_| err(code::PROCESS, "切换 Claude 账号任务异常中断"))??;
    // The quota held in memory is the account's that was just switched away
    // from.
    r.usage.forget_claude_quota().await;
    r.emit(Event::ClaudeAuth(&state));
    Ok(state)
}
pub fn rename_claude_account(
    r: &Runtime,
    id: String,
    name: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let _ = (r, id, name, expected_revision);
    Err(pending())
}
pub fn delete_claude_account(
    r: &Runtime,
    id: String,
    expected_revision: String,
) -> Result<ClaudeAuthState> {
    let _ = (r, id, expected_revision);
    Err(pending())
}
/// The chosen accounts as one document with their logins, for a desktop app
/// to write into the file of an export.
pub fn export_claude_account_document(
    r: &Runtime,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Value> {
    let _ = (r, ids, expected_revision);
    Err(pending())
}
/// Takes in the accounts of the document a desktop app read from an exported
/// file, and tells whoever watches what is saved now.
pub fn import_claude_account_document(
    r: &Runtime,
    document: Value,
    expected_revision: String,
) -> Result<ClaudeImport> {
    let _ = (r, document, expected_revision);
    Err(pending())
}
/// Writes the chosen accounts of `instance` to the file the user chooses
/// here, and answers how many it holds or `None` where the user chose none.
/// The document with their logins comes from that instance's Rust to this
/// app's and reaches no window.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn export_claude_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Option<usize>> {
    let _ = (app, r, instances, instance, ids, expected_revision);
    Err(pending())
}
/// Has `instance` take in the accounts of the file the user picks here, and
/// answers its `ClaudeImport` or `None` where the user picked none. The
/// document goes from this app's Rust to that instance's.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn import_claude_accounts(
    app: tauri::AppHandle,
    r: R<'_>,
    instances: tauri::State<'_, Arc<crate::instances::Service>>,
    instance: String,
    expected_revision: String,
) -> Result<Option<Value>> {
    let _ = (app, r, instances, instance, expected_revision);
    Err(pending())
}
#[cfg(test)]
mod tests;
