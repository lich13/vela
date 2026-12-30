//! What has no price, and pricing history anew with the prices of today.
use super::{model::Tokens, pricing};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpricedModel {
    pub model: String,
    pub clients: Vec<String>,
    pub requests: u64,
    pub tokens: Tokens,
    pub last_at: i64,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unpriced {
    /// Requests, each counted once whatever number of its attempts has no price.
    pub requests: u64,
    pub models: Vec<UnpricedModel>,
}
/// Which history, and by which prices.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Scope {
    /// Settings that are not saved yet: tried only, never written with.
    pub config: Option<pricing::Config>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub client: Option<String>,
    pub models: Option<Vec<String>>,
    /// Only what has no price yet.
    pub unpriced: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepricedModel {
    pub model: String,
    pub requests: u64,
    pub before: String,
    pub after: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// What `reprice_usage` is asked with; none where unsaved settings were tried.
    pub token: Option<String>,
    /// Requests whose cost would change.
    pub requests: u64,
    pub before: String,
    pub after: String,
    /// Requests kept only as a day's sum, which stay as they are.
    pub archived: u64,
    pub models: Vec<RepricedModel>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
}
