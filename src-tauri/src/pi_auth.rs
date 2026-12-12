//! pi's logins in `auth.json` and the accounts Vela keeps from them. Keeping,
//! switching and moving them between instances are pi's accounts work (B2);
//! until then the logins read as none and every change is refused.
use crate::{
    runtime::Runtime,
    storage::{self, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

#[allow(dead_code)] // Made once pi's accounts are kept (B2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PiCredentialKind {
    Oauth,
    ApiKey,
}

#[allow(dead_code)] // Made once pi's accounts are kept (B2).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiAccountItem {
    pub id: String,
    /// pi's provider id, as it is keyed in `auth.json`.
    pub provider: String,
    pub kind: PiCredentialKind,
    pub name: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub current: bool,
    /// The access token is past its expiry; pi renews it when it next uses
    /// the login.
    pub stale: bool,
    /// Taken for a renewal of this account without proof; the login before
    /// it is kept and can be split off.
    pub splittable: bool,
    pub updated_at: i64,
}

#[allow(dead_code)] // Made once pi's accounts are kept (B2).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiLoginGroup {
    pub provider: String,
    /// The provider's display name.
    pub label: String,
    /// `auth.json` holds a login for this provider now.
    pub login_present: bool,
    /// Vela can read a quota for this provider's logins.
    pub quota: bool,
    pub accounts: Vec<PiAccountItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiAuthState {
    pub groups: Vec<PiLoginGroup>,
    /// `auth.json` is there but cannot be read whole; nothing is saved or
    /// switched.
    pub unreadable: bool,
    pub revision: String,
}

/// What an import of an account file came to.
#[allow(dead_code)] // Made once pi's accounts are kept (B2).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImport {
    pub state: PiAuthState,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

fn nothing_kept() -> PiAuthState {
    PiAuthState {
        groups: Vec::new(),
        unreadable: false,
        revision: storage::revision(None),
    }
}

pub async fn get_pi_auth_state(_r: &Runtime) -> Result<PiAuthState> {
    Ok(nothing_kept())
}
pub async fn switch_pi_account(
    _r: &Arc<Runtime>,
    _id: String,
    _expected_revision: String,
) -> Result<PiAuthState> {
    Err(crate::rpc::unsupported())
}
pub fn rename_pi_account(
    _r: &Runtime,
    _id: String,
    _name: String,
    _expected_revision: String,
) -> Result<PiAuthState> {
    Err(crate::rpc::unsupported())
}
pub fn delete_pi_account(
    _r: &Runtime,
    _id: String,
    _expected_revision: String,
) -> Result<PiAuthState> {
    Err(crate::rpc::unsupported())
}
/// Parts the login an account took without proof from the account it was
/// taken for.
pub fn split_pi_account(
    _r: &Runtime,
    _id: String,
    _expected_revision: String,
) -> Result<PiAuthState> {
    Err(crate::rpc::unsupported())
}
/// The chosen accounts as a document with their logins, for the desktop app
/// to write into the file of an export.
pub fn export_pi_account_document(
    _r: &Runtime,
    _ids: Vec<String>,
    _expected_revision: String,
) -> Result<Value> {
    Err(crate::rpc::unsupported())
}
/// Takes in the accounts of a document the desktop app read from a file.
pub fn import_pi_account_document(
    _r: &Runtime,
    _document: Value,
    _expected_revision: String,
) -> Result<PiImport> {
    Err(crate::rpc::unsupported())
}
/// Writes the chosen accounts of `instance` to a file the user chooses here,
/// as `export_claude_accounts` does for Claude's.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn export_pi_accounts(
    instance: String,
    ids: Vec<String>,
    expected_revision: String,
) -> Result<Option<usize>> {
    let _ = (instance, ids, expected_revision);
    Err(crate::rpc::unsupported())
}
/// Has `instance` take in the accounts of a file the user picks here, as
/// `import_claude_accounts` does for Claude's.
#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn import_pi_accounts(
    instance: String,
    expected_revision: String,
) -> Result<Option<PiImport>> {
    let _ = (instance, expected_revision);
    Err(crate::rpc::unsupported())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_state_serializes_in_the_shape_of_the_contract() {
        assert_eq!(
            serde_json::to_value(nothing_kept()).unwrap(),
            serde_json::json!({"groups": [], "unreadable": false, "revision": "missing"})
        );
        let item = PiAccountItem {
            id: "a1".into(),
            provider: "anthropic".into(),
            kind: PiCredentialKind::ApiKey,
            name: "fixture".into(),
            email: None,
            plan: None,
            current: true,
            stale: false,
            splittable: false,
            updated_at: 1,
        };
        let group = PiLoginGroup {
            provider: "anthropic".into(),
            label: "Anthropic".into(),
            login_present: true,
            quota: false,
            accounts: vec![item],
        };
        let value = serde_json::to_value(group).unwrap();
        assert_eq!(value["loginPresent"], true);
        assert_eq!(value["accounts"][0]["kind"], "apiKey");
        assert_eq!(value["accounts"][0]["updatedAt"], 1);
        assert_eq!(
            serde_json::to_value(PiCredentialKind::Oauth).unwrap(),
            "oauth"
        );
    }
}
