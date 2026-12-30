//! What is asked of the records and their rollups.
use super::super::{
    antigravity, curves, model::*, pi_links, pi_sessions, query, speed, storage_v12,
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
            let cache = self.source_counts_cache.lock();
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
        let mut cache = self.source_counts_cache.lock();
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
    pub fn logs(&self, f: &Filter) -> Result<Page> {
        let _snapshot = self.read_snapshot()?;
        let (condition, args) = query::conditions(f, "r", true);
        // Ambiguous records remain inspectable, but are excluded from aggregates.
        let eligible = query::eligible(f, "r", true);
        let where_sql = format!("{eligible} AND {condition}");
        let requested_page = f.page.max(1);
        let offset = u64::from(requested_page - 1) * 20;
        let query_page = |offset: u64| -> Result<(Vec<i64>, Option<u64>)> {
            let mut stmt = db(self.connection.prepare(&format!(
                "SELECT r.rid,COUNT(*) OVER () FROM {} r WHERE {where_sql} ORDER BY time DESC,local_sequence DESC,id DESC LIMIT 20 OFFSET {offset}",
                query::RECORD_ROWS
            )))?;
            let mut rows = db(stmt.query(rusqlite::params_from_iter(args.iter())))?;
            let mut rids = Vec::new();
            let mut total = None;
            while let Some(row) = db(rows.next())? {
                rids.push(db(row.get(0))?);
                if total.is_none() {
                    total = Some(db(row.get(1))?);
                }
            }
            Ok((rids, total))
        };
        let (mut rids, counted) = query_page(offset)?;
        let (total, page) = match counted {
            Some(total) => (total, requested_page),
            None if offset == 0 => (0, 1),
            None => {
                let total: u64 = db(self.connection.query_row(
                    &format!(
                        "SELECT count(*) FROM {} r WHERE {where_sql}",
                        query::RECORD_ROWS
                    ),
                    rusqlite::params_from_iter(args.iter()),
                    |r| r.get(0),
                ))?;
                let clamped = (total.div_ceil(20) as u32).max(1);
                if total > 0 {
                    (rids, _) = query_page(u64::from(clamped - 1) * 20)?;
                }
                (total, clamped)
            }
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
        let key = query::overview_key(&self.connection, f)?;
        if let Some((saved, view)) = self.overview_cache.lock().as_ref() {
            if saved == &key {
                return Ok(view.clone());
            }
        }
        let view = query::dashboard(&self.connection, f, self.detail_since()?)?;
        *self.overview_cache.lock() = Some((key, view.clone()));
        Ok(view)
    }
    /// The curves of `f`, given what the journal says failed in its range
    /// and which host each provider is on.
    pub fn trend(
        &self,
        f: &Filter,
        split: super::super::trend::Split,
    ) -> Result<super::super::trend::Trend> {
        super::super::trend::trend(&self.connection, f, split, self.detail_since()?)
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
