//! What was used over time, split by model, provider, client or key.
use super::model::{Filter, Totals};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Split {
    Model,
    Provider,
    Client,
    EntryKey,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // Until the query below is written.
pub enum Unit {
    Hour,
    Day,
    Month,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    /// A model, a provider's or client's id, or a key's (`OWN_ENTRY_KEY` for
    /// the client's own). Empty for the ones past the first hundred, summed.
    pub id: String,
    pub totals: Totals,
    /// Slot, cost in dollars, tokens and requests, of the slots with any.
    pub points: Vec<(usize, String, u64, u64)>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trend {
    pub unit: Unit,
    /// Where each slot begins; the last one ends at `end`.
    pub slots: Vec<i64>,
    pub end: i64,
    pub totals: Totals,
    /// The costliest first.
    pub series: Vec<Series>,
    /// The same filter over as long a time right before.
    pub previous: Option<Totals>,
    pub detail_since: i64,
    /// Requests that are counted but no longer kept one by one.
    pub archived: u64,
}
pub fn trend(
    _: &rusqlite::Connection,
    _: &Filter,
    _: Split,
    _: i64,
) -> crate::storage::Result<Trend> {
    Err(super::model::failure("用量趋势尚未提供"))
}
