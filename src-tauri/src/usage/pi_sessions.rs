//! What pi's own sessions under `sessions/` tell of its use. Reading them
//! into the usage database is pi's usage work (B3); until then pi shows no
//! use.
use super::model::Filter;
use crate::{runtime::Runtime, storage::Result};

/// pi's figures take the shape of Antigravity's; `providers` names pi's own
/// providers.
pub type PiUsageStats = super::antigravity::AntigravityUsageStats;

pub async fn get_pi_usage_stats(_r: &Runtime, _filter: Filter) -> Result<PiUsageStats> {
    Ok(PiUsageStats {
        cost_usd: "0".into(),
        ..PiUsageStats::default()
    })
}
