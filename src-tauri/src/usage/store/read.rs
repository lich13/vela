//! What is asked of the records and their rollups.
use super::super::{
    antigravity, curves, model::*, pi_links, pi_sessions, query, reprice, speed, storage_v12, trend,
};
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub rows: Vec<Record>,
    pub total: u64,
    /// What all of them cost in dollars, on every page, and how many of them
    /// have no price. One that may be another's is listed and not counted.
    pub cost: String,
    pub unpriced: u64,
    pub page: u32,
    pub detail_since: i64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub totals: Totals,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub totals: Totals,
    pub providers: Vec<Group>,
    pub models: Vec<Group>,
    /// By gateway key, `OWN_ENTRY_KEY` for the client's own. Unlike the other
    /// groups these are of every key, whichever one the filter names.
    pub entry_keys: Vec<Group>,
    pub detail_since: i64,
    pub sources: BTreeMap<String, u64>,
}
impl Store {
    pub fn source_counts(&self, source: &str) -> Result<(u64, u64, i64)> {
        let ver = query::version(&self.connection)?;
        {
            let cache = self.shared.source_counts.lock();
            if cache.0 == Some(ver) {
                if let Some(&counts) = cache.1.get(source) {
                    return Ok(counts);
                }
            }
        }
        let (merged, pending) = db(self.connection.query_row(
            "SELECT count(*) FILTER (WHERE effective=0),count(*) FILTER (WHERE effective=2) FROM v12_rows WHERE source=usage_label(?1) AND effective IN (0,2)",
            [source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        let historical = db(self.connection.query_row(
            "SELECT coalesce((SELECT cast(value as integer) FROM metadata WHERE key=?1),0)",
            [format!("historical_{source}")],
            |r| r.get(0),
        ))?;
        let counts = (merged, pending, historical);
        let mut cache = self.shared.source_counts.lock();
        if cache.0 != Some(ver) {
            cache.0 = Some(ver);
            cache.1.clear();
        }
        cache.1.insert(source.to_owned(), counts);
        Ok(counts)
    }
    pub fn detail(&self, id: &str) -> Result<Record> {
        let _snapshot = self.read_snapshot()?;
        storage_v12::record(&self.connection, id)?.ok_or_else(|| failure("用量记录不存在"))
    }
    pub(super) fn read_snapshot(&self) -> Result<Option<rusqlite::Transaction<'_>>> {
        self.connection
            .is_autocommit()
            .then(|| db(self.connection.unchecked_transaction()))
            .transpose()
    }
    /// `f` as asked, told the keys pi reaches other clients' providers with
    /// where it is about pi: what pi set off is one set wherever it is shown.
    fn whole(&self, f: &Filter) -> Filter {
        Filter {
            linked: (f.client.as_deref() == Some("pi")).then(|| self.links().json()),
            ..f.clone()
        }
    }
    /// What an answer to `f` is kept under: the records it was given of, and
    /// the prices that say which of them want one.
    fn asked(&self, f: &Filter) -> Result<String> {
        let prices = self.shared.prices.as_ref().map(|p| p.stamp());
        Ok(format!(
            "{}:{}",
            prices.unwrap_or_default(),
            query::overview_key(&self.connection, f)?
        ))
    }
    pub fn logs(&self, f: &Filter) -> Result<Page> {
        let _snapshot = self.read_snapshot()?;
        let f = &self.whole(f);
        let (condition, args) = query::conditions(f, "r", true);
        // Ambiguous records remain inspectable, but are excluded from aggregates.
        let eligible = query::eligible(f, "r", true);
        let where_sql = format!("{eligible} AND {condition}");
        // Every page of a filter has the same count and cost, which take a look
        // at all it lists; a page itself stops at its twentieth.
        let asked = format!("{}:{:?}:{}", self.asked(f)?, f.status, f.any_attempt);
        let (total, cost, unpriced) = self.shared.lists.get(asked, || {
            let total = db(self.connection.query_row(
                &format!(
                    "SELECT count(*) FROM {} r WHERE {where_sql}",
                    query::RECORD_ROWS
                ),
                rusqlite::params_from_iter(args.iter()),
                |r| r.get(0),
            ))?;
            let (cost, unpriced) = query::listed_cost(&self.connection, f)?;
            Ok((total, cost, unpriced))
        })?;
        let page = f.page.clamp(1, (total.div_ceil(20) as u32).max(1));
        // Of a long list the latest few are soon come upon going back in time.
        // `+` keeps SQLite from another index, by which it would have to look
        // at every row and sort them all.
        let where_sql = if total > 2_000 {
            where_sql.replacen("r.effective IN (1,2)", "+r.effective IN (1,2)", 1)
        } else {
            where_sql
        };
        let rids: Vec<i64> = if total == 0 {
            Vec::new()
        } else {
            let mut stmt = db(self.connection.prepare(&format!(
                "SELECT r.rid FROM {} r WHERE {where_sql} ORDER BY time DESC,local_sequence DESC,id DESC LIMIT 20 OFFSET {}",
                query::RECORD_ROWS,
                u64::from(page - 1) * 20
            )))?;
            let rows = db(stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0)))?;
            db(rows.collect::<rusqlite::Result<_>>())?
        };
        let mut records = storage_v12::load_records_batch(&self.connection, &rids)?;
        if f.source.as_deref() == Some("proxy") {
            for r in &mut records {
                r.gateway_only();
            }
        }
        Ok(Page {
            rows: records,
            total,
            cost,
            unpriced,
            page,
            detail_since: self.detail_since()?,
        })
    }
    pub(crate) fn recent_gateway_requests(
        &self,
        client: &str,
        at: i64,
    ) -> Result<BTreeMap<String, u64>> {
        // Verify the logical `records` view is intact before running the indexed base-table scan.
        let mut guard = db(self
            .connection
            .prepare_cached("SELECT 1 FROM records LIMIT 0"))?;
        db(guard.query_row([], |_| Ok(())).optional())?;
        // A logical gateway record counts once, regardless of retry attempts or
        // correlated client-session records. The existing time index bounds this read.
        let mut stmt = db(self.connection.prepare_cached(
            "SELECT usage_value(p.value),count(*) FROM v12_records r LEFT JOIN v12_attempt_rows a ON a.owner=r.rid AND a.ordinal=r.last LEFT JOIN v12_dimensions dim ON dim.shape=a.shape JOIN v12_dictionary p ON p.id=dim.provider WHERE r.client=usage_label(?1) AND r.source=0 AND r.effective=1 AND r.time>?2 AND r.time<=?3 GROUP BY dim.provider",
        ))?;
        let rows = db(stmt.query_map(params![client, at - 3_600_000, at], |row| {
            Ok((row.get(0)?, row.get(1)?))
        }))?;
        db(rows.collect())
    }
    pub fn dashboard(&self, f: &Filter) -> Result<Dashboard> {
        let _snapshot = self.read_snapshot()?;
        let f = &self.whole(f);
        self.shared.dashboards.get(self.asked(f)?, || {
            query::dashboard(&self.connection, f, self.detail_since()?)
        })
    }
    /// What `f` counts over time.
    pub fn trend(&self, f: &Filter, split: trend::Split) -> Result<trend::Trend> {
        let _snapshot = self.read_snapshot()?;
        let f = &self.whole(f);
        // Until when it goes on is part of the answer, and so is the time it
        // is told beside, which goes on along with it.
        let end = f.end.unwrap_or(i64::MAX).min(now());
        let before = trend::earlier(f, end);
        let asked = format!("{split:?}:{}:{before:?}:{}", end / 60_000, self.asked(f)?);
        self.shared.trends.get(asked, || {
            trend::trend(&self.connection, f, split, end, self.detail_since()?)
        })
    }
    /// What `f` counts that has nothing to price it by.
    pub fn unpriced(&self, f: &Filter) -> Result<reprice::Unpriced> {
        let _snapshot = self.read_snapshot()?;
        reprice::unpriced(&self.connection, &self.whole(f))
    }
    pub fn curves(
        &self,
        f: &Filter,
        failures_since: i64,
        failures: &[crate::events::UpstreamFailure],
        hosts: &BTreeMap<String, String>,
        now: i64,
    ) -> Result<curves::Curves> {
        let _snapshot = self.read_snapshot()?;
        curves::read(
            &self.connection,
            f,
            failures_since,
            failures,
            hosts,
            self.detail_since()?,
            now,
            self.data_dir(),
        )
    }
    pub fn antigravity_stats(
        &self,
        f: &Filter,
        now_ms: i64,
    ) -> Result<antigravity::AntigravityUsageStats> {
        self.client_stats("antigravity", f, now_ms)
    }
    pub fn claude_stats(
        &self,
        f: &Filter,
        now_ms: i64,
    ) -> Result<antigravity::AntigravityUsageStats> {
        self.client_stats("claude", f, now_ms)
    }
    /// pi's figures: by the provider each request went to, and by the
    /// account of it then signed in where Vela keeps pi's accounts.
    pub fn pi_stats(&self, f: &Filter, now_ms: i64) -> Result<antigravity::AntigravityUsageStats> {
        let f = &Filter {
            client: Some("pi".into()),
            ..f.clone()
        };
        let _snapshot = self.read_snapshot()?;
        let vault = self
            .data_dir()
            .map(pi_sessions::Vault::load)
            .unwrap_or_default();
        let mut agg = antigravity::UsageStatsAggregator::new(f, now_ms);
        let mut labels = BTreeMap::new();
        storage_v12::scan_client_attempts(
            &self.connection,
            "pi",
            f.start.unwrap_or(0),
            f.end.unwrap_or(now_ms),
            f.operation.as_deref(),
            |mut row| {
                labels.extend(vault.group(&mut row));
                agg.ingest(row);
                Ok(())
            },
        )?;
        // pi's requests through a node for another client are that
        // client's, each in a group of the node's.
        let links = self.links();
        for client in links.clients() {
            let node = pi_links::node_of(client);
            storage_v12::scan_client_attempts_with(
                &self.connection,
                client,
                Some(&links.json_of(client)),
                f.start.unwrap_or(0),
                f.end.unwrap_or(now_ms),
                f.operation.as_deref(),
                |mut row| {
                    row.api_provider = node.map(str::to_owned);
                    labels.extend(vault.group(&mut row));
                    agg.ingest(row);
                    Ok(())
                },
            )?;
        }
        let mut stats = agg.finish();
        for group in &mut stats.providers {
            group.label = labels.get(&group.id).cloned();
        }
        Ok(stats)
    }
    fn client_stats(
        &self,
        client: &str,
        f: &Filter,
        now_ms: i64,
    ) -> Result<antigravity::AntigravityUsageStats> {
        let f = &Filter {
            client: Some(client.into()),
            ..f.clone()
        };
        let _snapshot = self.read_snapshot()?;
        let mut agg = antigravity::UsageStatsAggregator::new(f, now_ms);
        let data = (client == "antigravity").then(|| self.data_dir()).flatten();
        if let Some(data) = data {
            agg.timeline = crate::antigravity::auth::provider_timeline(data, None);
        }
        let accounts = data
            .map(crate::antigravity::auth::usage_accounts)
            .transpose()?
            .unwrap_or_default();
        let mut min_time = f.start.unwrap_or(0);
        let mut max_time = f.end.unwrap_or(now_ms);
        for (order, account) in accounts.into_iter().enumerate() {
            let periods = self.antigravity_quota(&account.id)?;
            let id = account.id.clone();
            let acc = antigravity::quota::AccountAccumulator::new(account, periods, now_ms);
            if let Some(start) = acc.earliest() {
                min_time = min_time.min(start);
                max_time = max_time.max(now_ms);
            }
            agg.accounts.insert(id, (order, acc));
        }
        storage_v12::scan_client_attempts(
            &self.connection,
            client,
            min_time,
            max_time,
            f.operation.as_deref(),
            |row| {
                agg.ingest(row);
                Ok(())
            },
        )?;
        Ok(agg.finish())
    }
    /// How fast the clients are spending at `now_ms`. `sessions` is when the
    /// reading of each client's sessions that last came to an end began.
    pub fn speed(&self, now_ms: i64, sessions: &BTreeMap<String, i64>) -> Result<speed::Speed> {
        let _snapshot = self.read_snapshot()?;
        speed::read(&self.connection, self.data_dir(), now_ms, sessions)
    }
    pub fn detail_since(&self) -> Result<i64> {
        let value = self.metadata_value("detail_since")?;
        Ok(value.and_then(|s| s.parse().ok()).unwrap_or(0))
    }
}
