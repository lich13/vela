//! What goes into the usage database one record at a time: written, mended,
//! or taken out again.
use super::super::{
    antigravity::Learned,
    dedup,
    model::*,
    pi_links::Links,
    pricing::{Pricing, Quote},
    query, storage_v12,
};
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, BTreeSet};

/// Set once the Antigravity requests kept without a model have been gone
/// through (`Store::repair_antigravity_models`).
const ANTIGRAVITY_MODELS: &str = "antigravity_model_repair";

impl Store {
    pub fn write_batch(&mut self, records: &[Record], cursor: Option<(&str, &str)>) -> Result<()> {
        self.write_batch_with_superseded(records, &[], cursor)
    }
    /// Writes the records, and tells the places of those that cannot be: one
    /// with something wrong of its own holds up none of the others. A fault
    /// of the database as a whole is an error and says nothing of any of them.
    pub fn write_each(&mut self, records: &[Record]) -> Result<Vec<usize>> {
        match self.write_batch(records, None) {
            Ok(()) => return Ok(Vec::new()),
            Err(error) if database_failed(&error) => return Err(error),
            Err(_) => {}
        }
        let mut refused = Vec::new();
        for (place, record) in records.iter().enumerate() {
            match self.write_batch(std::slice::from_ref(record), None) {
                Ok(()) => {}
                Err(error) if database_failed(&error) => return Err(error),
                Err(_) => refused.push(place),
            }
        }
        Ok(refused)
    }
    pub fn write_batch_with_superseded(
        &mut self,
        records: &[Record],
        superseded_ids: &[String],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        if records.is_empty() && superseded_ids.is_empty() {
            match cursor {
                None => return Ok(()),
                Some((id, body)) if self.cursor(id)?.as_deref() == Some(body) => return Ok(()),
                _ => {}
            }
        }
        // Whatever is written may meet a record of the gateway's of a
        // request pi made through a node for another client, already kept:
        // a line of that client's own sessions is not one with it, so the
        // keys are wanted in every write, not only in one that holds such a
        // record or a line of pi's.
        let links = if records.is_empty() {
            Links::default()
        } else {
            self.links()
        };
        let tx = db(self.connection.transaction())?;
        let mut changed = false;
        let mut failures = Vec::new();
        for r in records {
            if claude_failure(r) {
                failures.push(r);
            } else {
                changed |= insert(&tx, &links, r)?;
            }
        }
        changed |= insert_claude_failures(&tx, &links, failures)?;
        changed |= Self::remove_superseded_in_tx(&tx, superseded_ids)?;
        if let Some((id, body)) = cursor {
            db(tx.execute("INSERT INTO cursors(id,body) VALUES(?1,usage_compress(?2)) ON CONFLICT(id) DO UPDATE SET body=excluded.body WHERE cursors.body<>excluded.body",params![id,body]))?;
        }
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())
    }
    fn remove_superseded_in_tx(tx: &Connection, ids: &[String]) -> Result<bool> {
        if ids.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        let mut verified_sessions = std::collections::BTreeSet::new();
        for raw_id in ids {
            let id = raw_id.trim();
            if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(failure("待清理的历史记录标识越界或格式无效"));
            }
            let Some(existing) = storage_v12::record(tx, id)? else {
                continue;
            };
            if existing.source != "antigravity"
                || existing.attempts.is_empty()
                || !existing
                    .attempts
                    .iter()
                    .all(|a| a.transport == "history_file")
            {
                return Err(failure("拒绝删除非 Antigravity 历史文件来源的用量记录"));
            }
            let Some(session_id) = existing.session_id.as_deref() else {
                return Err(failure("待清理的历史记录缺少会话标识"));
            };
            if !verified_sessions.contains(session_id) {
                if !storage_v12::has_local_api_for_session(tx, session_id)? {
                    return Err(failure("未找到替代的本地接口用量记录，拒绝删除历史记录"));
                }
                verified_sessions.insert(session_id.to_owned());
            }
            storage_v12::remove_record(tx, id)?;
            changed = true;
        }
        Ok(changed)
    }
    /// How many records the gateway kept under the handed-out key
    /// `entry_key` of a request that tells nothing of what it asked for
    /// (`unmodeled`). They are removed as well unless `dry_run`.
    pub fn forget_unmodeled(&mut self, entry_key: &str, dry_run: bool) -> Result<u64> {
        let tx = db(self.connection.transaction())?;
        let mut found = 0;
        for rids in storage_v12::keyed_gateway_rows(&tx, entry_key)?.chunks(256) {
            for r in storage_v12::load_records_batch(&tx, rids)? {
                if r.entry_key.as_deref() != Some(entry_key) || !unmodeled(&r) {
                    continue;
                }
                found += 1;
                if !dry_run {
                    storage_v12::remove_record(&tx, &r.id)?;
                }
            }
        }
        if found > 0 && !dry_run {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(found)
    }
    /// Mends, once, what versions before the second way of reading Claude
    /// Code sessions kept of an API error whose file is gone by now: a
    /// request turned away with a status, kept with no model and no usage.
    /// It asked for the model of the latest request before it in its session
    /// that names one, and consumed what Claude Code writes of such a
    /// request, zeros, priced as any usage is. One with no such request
    /// stays as it is, as does all that is archived. Run once the files that
    /// are left have been read again: they tell of their own errors, which
    /// are then no longer without usage. Whether anything changed.
    pub(in crate::usage) fn repair_claude_errors(&mut self, pricing: &Pricing) -> Result<bool> {
        let tx = db(self.connection.transaction())?;
        let pending = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='claude_error_repair')",
            [],
            |row| row.get::<_, bool>(0),
        ))?;
        if !pending {
            return Ok(false);
        }
        let rids = {
            let mut stmt = db(tx.prepare(
                "SELECT DISTINCT a.owner,r.time FROM v12_all_attempts a JOIN v12_rows r ON r.rid=a.owner WHERE r.source=usage_label('claude') AND a.model IS NULL AND a.status BETWEEN 400 AND 599 AND a.input IS NULL AND a.output IS NULL ORDER BY r.time,a.owner",
            ))?;
            let rows = db(stmt.query_map([], |row| row.get::<_, i64>(0)))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        let mut changed = false;
        for rid in rids {
            let mut r = storage_v12::load_record(&tx, rid)?;
            let (client, source) = (r.client.clone(), r.source.clone());
            let target = client == "claude"
                && source == "claude"
                && !r.detail_archived
                && r.attempts.len() == 1
                && r.attempts.iter().all(|a| {
                    a.transport == "session"
                        && a.outcome == "failed"
                        && a.status.is_some_and(|status| (400..600).contains(&status))
                        && a.requested_model.is_none()
                        && a.response_model.is_none()
                        && a.tokens == Tokens::default()
                });
            if !target {
                continue;
            }
            let Some(model) = Self::claude_model_before(&tx, rid)? else {
                continue;
            };
            let a = &mut r.attempts[0];
            a.requested_model = Some(model.clone());
            a.pricing_model = Some(model);
            a.tokens = parse_tokens(
                &serde_json::json!({"input_tokens": 0, "output_tokens": 0,
                    "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}),
                true,
            );
            // It names what was asked for and no more, whichever is preferred.
            a.price_again(pricing, &client, "request");
            a.annotate_availability(&source);
            storage_v12::update(&tx, &r)?;
            changed = true;
        }
        db(tx.execute("DELETE FROM metadata WHERE key='claude_error_repair'", []))?;
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(changed)
    }
    /// The model the latest request of a Claude Code session before the
    /// record `rid` asked for, or with none named the one that answered it.
    fn claude_model_before(c: &Connection, rid: i64) -> Result<Option<String>> {
        let mut stmt = db(c.prepare(
            "SELECT p.rid FROM v12_rows t JOIN v12_rows p ON p.session=t.session AND p.source=t.source WHERE t.rid=?1 AND (p.time<t.time OR p.time=t.time AND p.rid<t.rid) ORDER BY p.time DESC,p.rid DESC",
        ))?;
        let mut rows = db(stmt.query([rid]))?;
        while let Some(row) = db(rows.next())? {
            let before = storage_v12::load_record(c, db(row.get::<_, i64>(0))?)?;
            let model = before.final_attempt().and_then(|a| {
                a.requested_model
                    .clone()
                    .or_else(|| a.response_model.clone())
            });
            if model.is_some() {
                return Ok(model);
            }
        }
        Ok(None)
    }
    /// Names, once, the model of what earlier versions kept of Antigravity's
    /// requests without one: the model its label stands for in the app's own
    /// list, or with no label either, the only one its session used, where that
    /// was a while ago. One neither tells stays as it is, and so does whatever
    /// has a price. What is named is priced, and set against the gateway's
    /// records by its new signature, as if it were read now. Run once there is
    /// a list and the files that are left have been read. Whether anything
    /// changed.
    pub(in crate::usage) fn repair_antigravity_models(
        &mut self,
        learned: &Learned,
        pricing: &Pricing,
        preference: &str,
    ) -> Result<bool> {
        if self.marked(ANTIGRAVITY_MODELS)? {
            return Ok(false);
        }
        let links = self.links();
        let tx = db(self.connection.transaction())?;
        let rids = {
            let mut stmt = db(tx.prepare(
                "SELECT DISTINCT a.owner FROM v12_sessions a JOIN v12_rows r ON r.rid=a.owner WHERE r.source=usage_label('antigravity') AND a.model IS NULL AND a.cost IS NULL ORDER BY a.owner",
            ))?;
            let rows = db(stmt.query_map([], |row| row.get::<_, i64>(0)))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        let mut changed = false;
        let mut mend = |model: &dyn Fn(&Record, &Attempt) -> Option<String>| -> Result<()> {
            for rid in &rids {
                let mut r = storage_v12::load_record(&tx, *rid)?;
                let models: Vec<_> = r
                    .attempts
                    .iter()
                    .map(|a| {
                        (a.price.is_none() && nameless(a))
                            .then(|| model(&r, a))
                            .flatten()
                    })
                    .collect();
                let mut named = false;
                for (a, model) in r.attempts.iter_mut().zip(models) {
                    if model.is_some() {
                        a.response_model = model;
                        // Files it under that model too, as a new one is.
                        a.price(pricing, &r.client, preference);
                        named = true;
                    }
                }
                if named {
                    changed |= insert(&tx, &links, &r)?;
                }
            }
            Ok(())
        };
        // What a request of late ran on, its conversation's database may have
        // yet to tell.
        let settled = now() - 24 * 60 * 60 * 1000;
        // Labels first: what they name is among what a session used.
        mend(&|_, a| learned.named(a.model_display_name.as_deref()?))?;
        let used = antigravity_session_models(&tx, &rids)?;
        mend(&|r, a| {
            let models = used.get(r.session_id.as_deref()?)?;
            let only = models.first().filter(|_| models.len() == 1)?;
            only.clone()
                .filter(|_| a.model_display_name.is_none() && r.event_time() < settled)
        })?;
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES(?1,'1')",
            [ANTIGRAVITY_MODELS],
        ))?;
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(changed)
    }
}
/// The models used in each session of the records `rids`, all Antigravity's.
/// A request known by a label alone used another, whichever that is: `None`.
fn antigravity_session_models(
    c: &Connection,
    rids: &[i64],
) -> Result<BTreeMap<String, BTreeSet<Option<String>>>> {
    let mut stmt = db(c.prepare(
        "SELECT usage_text(s.session),d.value FROM (SELECT DISTINCT r.session,a.shape FROM v12_rows r JOIN v12_sessions a ON a.owner=r.rid WHERE r.source=usage_label('antigravity') AND r.session IN (SELECT session FROM v12_rows WHERE rid IN (SELECT value FROM json_each(?1)))) s JOIN v12_dictionary d ON d.id=s.shape",
    ))?;
    let rids = serde_json::to_string(rids).unwrap_or_default();
    let mut rows = db(stmt.query([rids]))?;
    let mut used = BTreeMap::<_, BTreeSet<_>>::new();
    while let Some(row) = db(rows.next())? {
        let shape = storage_v12::shared_value(&db(row.get::<_, Vec<u8>>(1))?)
            .ok_or_else(|| failure("用量共享元数据损坏"))?;
        let told = |key: &str| shape[key].as_str().map(str::to_owned);
        let model = told("responseModel").or_else(|| told("requestedModel"));
        if model.is_some() || told("modelDisplayName").is_some() {
            used.entry(db(row.get::<_, String>(0))?)
                .or_default()
                .insert(model);
        }
    }
    Ok(used)
}
/// Whether an attempt names no model at all.
fn nameless(a: &Attempt) -> bool {
    a.requested_model.is_none() && a.response_model.is_none() && a.pricing_model.is_none()
}
/// A record the gateway kept of a request that tells nothing of what it asked
/// for: one attempt over HTTP, answered whole and well, that named no model
/// and no response and counted no tokens. A question of what a key has left
/// was kept so before the gateway knew one for what it is
/// (`gateway::routing::balance_query`), and so is whatever else is asked for
/// without a model.
fn unmodeled(r: &Record) -> bool {
    let [a] = r.attempts.as_slice() else {
        return false;
    };
    r.source == "proxy"
        && r.completed
        && r.gateway_reported.is_none()
        && a.repeat_count == 1
        && a.transport == "http"
        && !a.stream
        && a.operation == Operation::Model
        && a.requested_model.is_none()
        && a.upstream_model.is_none()
        && a.response_model.is_none()
        && a.pricing_model.is_none()
        && a.model_display_name.is_none()
        && a.response_id.is_none()
        && a.tokens == Tokens::default()
        && a.raw_input_tokens.is_none()
        && a.inclusive_input_tokens.is_none()
        && a.status.is_some_and(|status| (200..300).contains(&status))
        && a.outcome == "success"
}
/// An API error Claude Code wrote into a session file in place of an answer.
pub(super) fn claude_failure(r: &Record) -> bool {
    r.source == "claude" && r.final_attempt().is_some_and(|a| a.outcome == "failed")
}
/// Whether the request went through the gateway that Claude Code wrote the
/// API error `id` of, at `at`, in a session file of `client`. The way it went
/// is that of the request before it: the last one its session made in the
/// six hours before, which went through the gateway where its row is one of
/// a gateway record's; and with no such request, through the gateway where
/// the gateway recorded a failure of the client in the minute before. What
/// came after says nothing, a failure being what routes are changed for.
pub(in crate::usage) fn claude_failure_through_gateway(
    c: &rusqlite::Connection,
    id: &str,
    session: Option<&str>,
    client: &str,
    at: i64,
) -> Result<bool> {
    let before = match session {
        Some(session) => storage_v12::claude_route(c, id, session, at)?,
        None => None,
    };
    match before {
        Some(through_gateway) => Ok(through_gateway),
        None => storage_v12::gateway_failed_before(c, client, at),
    }
}
/// Claude Code writes an API error down whichever way the request went, and
/// of one that went through the gateway the gateway keeps its own record:
/// see `claude_failure_through_gateway` for how the way it went is told. So
/// these are written once everything else of the same write is, each after
/// those that happened before it, and one that went through the gateway is
/// not written, nor left where an earlier reading wrote it.
pub(super) fn insert_claude_failures(
    tx: &rusqlite::Transaction<'_>,
    links: &Links,
    mut failures: Vec<&Record>,
) -> Result<bool> {
    failures.sort_by_key(|r| (r.event_time(), &r.id));
    let mut changed = false;
    for r in failures {
        let at = r.event_time();
        let through_gateway =
            claude_failure_through_gateway(tx, &r.id, r.session_id.as_deref(), &r.client, at)?;
        if !through_gateway {
            changed |= insert(tx, links, r)?;
        } else if storage_v12::owner(tx, &r.id)?.is_some() {
            storage_v12::remove_record(tx, &r.id)?;
            changed = true;
        }
    }
    Ok(changed)
}
pub(super) fn insert(
    tx: &rusqlite::Transaction<'_>,
    links: &Links,
    incoming: &Record,
) -> Result<bool> {
    if db(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM receipts WHERE id=usage_key(?1))",
        [&incoming.id],
        |row| row.get::<_, bool>(0),
    ))? {
        return Ok(false);
    }
    let previous = storage_v12::record(tx, &incoming.id)?;
    let mut r = preserve_record(incoming, previous.clone())?;
    if r.source != "antigravity" {
        r.finished_at = Some(r.event_time());
    }
    if r.source == "antigravity"
        && previous
            .as_ref()
            .is_some_and(|old| serde_json::to_value(old).ok() == serde_json::to_value(&r).ok())
    {
        return Ok(false);
    }
    let mut prepared = dedup::prepare_session(tx, links, &mut r)?;
    let r = &r;
    db(tx.execute("INSERT INTO metadata(key,value) VALUES('record_sequence','1') ON CONFLICT(key) DO UPDATE SET value=cast(value as integer)+1", []))?;
    let sequence: i64 = db(tx.query_row(
        "SELECT cast(value AS INTEGER) FROM metadata WHERE key='record_sequence'",
        [],
        |r| r.get(0),
    ))?;
    storage_v12::save(tx, r, 1, sequence)?;
    if let Some(old) = previous {
        if old.signature() != r.signature() {
            dedup::reconcile(tx, links, &old)?;
            prepared = None;
        }
    }
    dedup::reconcile_with(tx, links, r, prepared)?;
    Ok(true)
}
/// Whether the conversation database of a CLI session told anything of this
/// attempt's step: the line of the session file tells none of these.
fn told_by_conversation(a: &Attempt) -> bool {
    a.response_id.is_some()
        || a.first_token_ms.is_some()
        || a.tokens.reasoning.is_some()
        || a.tokens.cache_write.is_some()
}
/// Whether what is kept tells more of the request than what is read of it.
fn stands(old: &Record, r: &Record) -> bool {
    if r.source == "antigravity"
        && old.attempts.iter().any(|a| a.transport == "local_api")
        && r.attempts.iter().all(|a| a.transport == "history_file")
    {
        // Transcript summaries do not replace the API's individual retries.
        return true;
    }
    if r.source == "proxy" {
        return false;
    }
    // Every line taken from a CLI session file is final, so a smaller
    // count there is a correction: a row that held the second run of a
    // rewound step returns to its first.
    let finished = r.attempts.iter().all(|a| a.transport == "cli_file");
    (r.source != "antigravity" && old.completed && !r.completed)
        || (!finished
            && old.final_attempt().and_then(|a| a.tokens.output)
                > r.final_attempt().and_then(|a| a.tokens.output))
}
/// Takes over from what is kept what reading its source again does not tell.
fn carry_over(r: &mut Record, old: &Record) {
    r.started_at = r.started_at.min(old.started_at);
    if r.source == "pi" && old.session_id.is_some() {
        // A fork of a pi session copies the entries before it: what
        // they tell of stays with the session that made the request.
        r.session_id = old.session_id.clone();
    }
    let antigravity = r.source == "antigravity";
    for (index, a) in r.attempts.iter_mut().enumerate() {
        let previous = if antigravity {
            old.attempts.iter().find(|b| b.id == a.id)
        } else {
            old.attempts.get(index)
        };
        let Some(b) = previous else {
            continue;
        };
        // A line of a CLI session file read again once its
        // conversation database is gone is still the line it was:
        // what the database told of its step stays, and the line
        // says only how the step ended. Of a line that names no
        // model the database may have told the model and no more.
        if a.transport == "cli_file"
            && b.transport == "cli_file"
            && !told_by_conversation(a)
            && (told_by_conversation(b)
                || (a.response_model.is_none() && b.response_model.is_some()))
            && (a.tokens.input, a.tokens.output, a.tokens.cache_read)
                == (b.tokens.input, b.tokens.output, b.tokens.cache_read)
        {
            let ended = (std::mem::take(&mut a.outcome), a.error_code.take());
            *a = b.clone();
            (a.outcome, a.error_code) = ended;
            continue;
        }
        if antigravity && a.provider.is_none() && b.provider.is_some() {
            a.provider = b.provider.clone();
        }
        // Reading a request again that names no model does not take away the
        // one it was given (`Store::repair_antigravity_models`).
        if antigravity && nameless(a) {
            a.requested_model = b.requested_model.clone();
            a.response_model = b.response_model.clone();
            a.pricing_model = b.pricing_model.clone();
        }
        if let Some(price) = &b.price {
            a.cost_multiplier = b.cost_multiplier.clone();
            a.price = if a.tokens == b.tokens || price.basis.is_none() {
                Some(price.clone())
            } else {
                // Late session fragments keep the original unit prices,
                // version and multiplier, even after automatic updates.
                Quote {
                    model: price.model.clone(),
                    data: price.basis.clone(),
                    version: price.version.clone(),
                    source: price.source.clone(),
                    multiplier: price.multiplier.clone(),
                }
                .calculate(&a.tokens, a.price_tier())
            };
            a.pricing_model = b.pricing_model.clone();
            a.pricing_basis = b.pricing_basis.clone();
            a.mapping_revision = b.mapping_revision.clone();
        }
    }
}
pub(super) fn preserve_record(incoming: &Record, existing: Option<Record>) -> Result<Record> {
    let mut r = incoming.clone();
    if let Some(old) = existing {
        if stands(&old, &r) {
            return Ok(old);
        }
        if r.source != "proxy" {
            carry_over(&mut r, &old);
        }
    }
    for attempt in &mut r.attempts {
        attempt.annotate_availability(&r.source);
    }
    Ok(r)
}
