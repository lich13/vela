//! pi's three files on the configuration page: `settings.json`, `models.json`
//! and a masked summary of `auth.json`. Reading, saving and restoring them
//! are pi's configuration work (B4); until then each reads as an empty file
//! that cannot be changed.
use crate::{
    runtime::Runtime,
    storage::{self, Result},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PiFileKey {
    Settings,
    Models,
    Auth,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiFileView {
    pub key: PiFileKey,
    /// Masked where the file holds secrets; `auth` is a masked summary, never
    /// the file.
    pub text: String,
    pub revision: String,
    pub read_only: bool,
    pub can_restore: bool,
    /// `models` only: the gateway's `vela` node is in the file and belongs to
    /// it.
    pub managed_node: bool,
}

fn empty(key: PiFileKey) -> PiFileView {
    PiFileView {
        key,
        text: String::new(),
        revision: storage::revision(None),
        read_only: true,
        can_restore: false,
        managed_node: false,
    }
}

pub fn read_pi_file(_r: &Runtime, key: PiFileKey) -> Result<PiFileView> {
    Ok(empty(key))
}
pub fn read_previous_pi_file(_r: &Runtime, key: PiFileKey) -> Result<PiFileView> {
    Ok(empty(key))
}
pub async fn save_pi_file(
    _r: &Arc<Runtime>,
    _key: PiFileKey,
    _text: String,
    _expected_revision: String,
) -> Result<PiFileView> {
    Err(crate::rpc::unsupported())
}
pub async fn restore_pi_file(
    _r: &Arc<Runtime>,
    _key: PiFileKey,
    _expected_revision: String,
) -> Result<PiFileView> {
    Err(crate::rpc::unsupported())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reads_in_the_shape_of_the_contract() {
        let key: PiFileKey = serde_json::from_value("models".into()).unwrap();
        assert_eq!(
            serde_json::to_value(empty(key)).unwrap(),
            serde_json::json!({
                "key": "models",
                "text": "",
                "revision": "missing",
                "readOnly": true,
                "canRestore": false,
                "managedNode": false,
            })
        );
        assert!(serde_json::from_value::<PiFileKey>("other".into()).is_err());
    }
}
