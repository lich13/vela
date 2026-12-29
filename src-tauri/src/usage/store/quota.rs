//! What is kept beside the records of the accounts' quotas and models.
use super::super::{antigravity, model::*, pi_sessions};
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

impl Store {
    /// Whether the periods differed from the saved ones and were written.
    #[cfg(test)]
    pub(in crate::usage) fn save_antigravity_quota(
        &mut self,
        id: &str,
        periods: &antigravity::quota::Periods,
    ) -> Result<bool> {
        self.save_antigravity_quota_at(id, periods, None)
    }
    pub(in crate::usage) fn save_antigravity_quota_at(
        &mut self,
        id: &str,
        periods: &antigravity::quota::Periods,
        refreshed_at: Option<i64>,
    ) -> Result<bool> {
        let key = format!("antigravity_quota:{id}");
        let body = serde_json::to_string(periods).map_err(|_| failure("当前周期无法保存"))?;
        let tx = db(self.connection.transaction())?;
        let current: Option<String> = db(tx
            .query_row("SELECT value FROM metadata WHERE key=?1", [&key], |r| {
                r.get(0)
            })
            .optional())?;
        let changed = current.as_deref() != Some(&body);
        if !changed && refreshed_at.is_none() {
            return Ok(false);
        }
        if changed {
            db(tx.execute(
                "INSERT INTO metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, body],
            ))?;
        }
        if let Some(at) = refreshed_at {
            let refresh_key = format!("antigravity_quota_refreshed:{id}");
            db(tx.execute(
                "INSERT INTO metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE metadata.value<>excluded.value",
                params![refresh_key, at.to_string()],
            ))?;
        }
        db(tx.commit())?;
        Ok(changed)
    }
    /// The quota periods saved for the account, none where it was never read.
    pub(super) fn antigravity_quota(&self, id: &str) -> Result<antigravity::quota::Periods> {
        let raw: Option<String> = db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key=?1",
                [format!("antigravity_quota:{id}")],
                |r| r.get(0),
            )
            .optional())?;
        Ok(raw
            .map(|s| serde_json::from_str(&s).map_err(|_| failure("已保存的账号周期无法读取")))
            .transpose()?
            .unwrap_or_default())
    }
    fn antigravity_quota_refreshed(&self, id: &str) -> Result<Option<i64>> {
        let raw: Option<String> = db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key=?1",
                [format!("antigravity_quota_refreshed:{id}")],
                |r| r.get(0),
            )
            .optional())?;
        Ok(raw.and_then(|s| s.parse::<i64>().ok()).filter(|&at| at > 0))
    }
    /// The saved accounts in their order, each with the saved periods that
    /// are running at `now_ms` and when its quota was last refreshed.
    pub(in crate::usage) fn antigravity_quotas(
        &self,
        now_ms: i64,
    ) -> Result<
        Vec<(
            antigravity::quota::Account,
            antigravity::quota::Periods,
            Option<i64>,
        )>,
    > {
        let _snapshot = self.read_snapshot()?;
        let Some(data) = self.data_dir() else {
            return Ok(Vec::new());
        };
        crate::antigravity::auth::usage_accounts(data)?
            .into_iter()
            .map(|account| {
                let mut periods = self.antigravity_quota(&account.id)?;
                periods.retain(|_, period| period.current(now_ms));
                let refreshed_at = self.antigravity_quota_refreshed(&account.id)?;
                Ok((account, periods, refreshed_at))
            })
            .collect()
    }
    pub(in crate::usage) fn antigravity_models(&self) -> Result<Option<String>> {
        db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key='antigravity_models'",
                [],
                |r| r.get(0),
            )
            .optional())
    }
    pub(in crate::usage) fn save_antigravity_models(&mut self, models: &str) -> Result<()> {
        db(self.connection.execute("INSERT INTO metadata(key,value) VALUES('antigravity_models',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [models]))?;
        Ok(())
    }
    /// Keeps what a provider of pi's said last of its allowance being used
    /// up, unless what is kept is no older.
    pub(in crate::usage) fn save_pi_allowance(
        &mut self,
        told: &pi_sessions::Exhausted,
    ) -> Result<()> {
        let key = format!("pi_allowance:{}", told.provider);
        let kept = self
            .metadata_value(&key)?
            .and_then(|kept| serde_json::from_str::<Value>(&kept).ok());
        if kept.is_some_and(|kept| kept["at"].as_i64().is_some_and(|at| at >= told.at)) {
            return Ok(());
        }
        let body = serde_json::json!({"at": told.at, "resetsAt": told.resets_at});
        self.save_metadata_value(&key, &body.to_string())?;
        Ok(())
    }
    /// What a provider of pi's said last of its allowance being used up:
    /// when, and when it said the allowance comes back.
    pub(in crate::usage) fn pi_allowance(
        &self,
        provider: &str,
    ) -> Result<Option<(i64, Option<i64>)>> {
        let kept = self
            .metadata_value(&format!("pi_allowance:{provider}"))?
            .and_then(|kept| serde_json::from_str::<Value>(&kept).ok());
        Ok(kept.and_then(|kept| Some((kept["at"].as_i64()?, kept["resetsAt"].as_i64()))))
    }
}
