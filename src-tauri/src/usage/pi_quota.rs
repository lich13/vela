//! The quotas of pi's logins, for the usage page and the tray. Reading them
//! is pi's usage work (B3); until then there are none.
use crate::{
    runtime::Runtime,
    storage::Result,
    tray_quota_rpc::{TrayQuotaAccount, TrayQuotaResponse},
};
use serde::Serialize;
use std::sync::Arc;

/// One login's quota, with the pi provider it belongs to.
#[allow(dead_code)] // Made once pi's quotas are read (B3).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiQuotaAccount {
    #[serde(flatten)]
    pub account: TrayQuotaAccount,
    pub provider: String,
    pub provider_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiUsageQuota {
    pub accounts: Vec<PiQuotaAccount>,
}

/// The quota of the saved account `account`, or of every login in use.
pub async fn get_pi_usage_quota(
    _r: &Runtime,
    _refresh: bool,
    _account: Option<String>,
) -> Result<PiUsageQuota> {
    Ok(PiUsageQuota::default())
}

/// pi's logins for the tray menu, each named `<provider> · <account>`.
pub(crate) async fn tray(
    _runtime: &Arc<Runtime>,
    _ask: bool,
    _account_key: Option<String>,
) -> Result<TrayQuotaResponse> {
    Ok(TrayQuotaResponse::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_carries_the_tray_fields_and_its_provider() {
        let account = PiQuotaAccount {
            account: TrayQuotaAccount {
                id: "a1".into(),
                name: Some("Anthropic · fixture".into()),
                current: true,
                ..TrayQuotaAccount::default()
            },
            provider: "anthropic".into(),
            provider_label: "Anthropic".into(),
        };
        let value = serde_json::to_value(PiUsageQuota {
            accounts: vec![account],
        })
        .unwrap();
        let account = &value["accounts"][0];
        assert_eq!(account["id"], "a1");
        assert_eq!(account["current"], true);
        assert_eq!(account["refreshedAt"], serde_json::Value::Null);
        assert_eq!(account["provider"], "anthropic");
        assert_eq!(account["providerLabel"], "Anthropic");
    }
}
