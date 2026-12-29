//! A source read again from its files, in a table of its own until it is whole.
use super::super::{dedup, model::*, pi_links::Links, query, storage_v12};
use super::write::{claude_failure, insert, insert_claude_failures, preserve_record};
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;

impl Store {
    pub fn begin_rebuild(&mut self, source: &str) -> Result<()> {
        if !matches!(source, "codex" | "claude" | "grok" | "pi") {
            return Err(failure("只可重建会话来源"));
        }
        let tx = db(self.connection.transaction())?;
        db(tx.execute_batch("CREATE TABLE IF NOT EXISTS source_stage(source TEXT NOT NULL,id TEXT NOT NULL,body BLOB NOT NULL,PRIMARY KEY(source,id)) WITHOUT ROWID; CREATE TABLE IF NOT EXISTS source_stage_cursors(source TEXT NOT NULL,id TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(source,id)) WITHOUT ROWID;"))?;
        db(tx.execute("DELETE FROM source_stage WHERE source=?1", [source]))?;
        db(tx.execute("DELETE FROM source_stage_cursors WHERE source=?1", [source]))?;
        db(tx.commit())
    }
    pub fn stage_rebuild(
        &mut self,
        source: &str,
        records: &[Record],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        let tx = db(self.connection.transaction())?;
        for r in records {
            if r.source != source {
                return Err(failure("重建来源不一致"));
            }
            let mut r = preserve_existing(&tx, r)?;
            let staged: Option<Vec<u8>> = db(tx
                .query_row(
                    "SELECT body FROM source_stage WHERE source=?1 AND id=?2",
                    params![source, r.id],
                    |row| row.get(0),
                )
                .optional())?;
            if let Some(bytes) = staged {
                r = preserve_record(&r, Some(storage_v12::decode_stage(&bytes)?))?;
            }
            db(tx.execute("INSERT INTO source_stage VALUES(?1,?2,?3) ON CONFLICT(source,id) DO UPDATE SET body=excluded.body", params![source,r.id,storage_v12::encode_stage(&r)?]))?;
        }
        if let Some((id, body)) = cursor {
            db(tx.execute("INSERT INTO source_stage_cursors VALUES(?1,?2,?3) ON CONFLICT(source,id) DO UPDATE SET body=excluded.body",params![source,id,body]))?;
        }
        db(tx.commit())
    }
    pub fn finish_rebuild(&mut self, source: &str) -> Result<()> {
        let links = self.links();
        let tx = db(self.connection.transaction())?;
        let archived: bool = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE source=?1)",
            [source],
            |r| r.get(0),
        ))?;
        let cutoff:i64=db(tx.query_row("SELECT coalesce((SELECT cast(value AS INTEGER) FROM metadata WHERE key='detail_since'),0)",[],|r|r.get(0)))?;
        for rid in untold(&tx, source)? {
            // One too damaged to be read goes without a look at what it was
            // one with.
            let gone = storage_v12::load_record(&tx, rid).ok();
            storage_v12::remove_row(&tx, rid)?;
            if let Some(gone) = gone {
                dedup::reconcile(&tx, &links, &gone)?;
            }
        }
        // What stood for a request of the source's does so again, and what
        // is read again is old from the start.
        storage_v12::cold_restart(&tx)?;
        // Claude's and pi's details stay until a bill is cleaned up.
        let since = (archived && !matches!(source, "claude" | "pi")).then_some(cutoff);
        insert_staged(&tx, &links, source, since)?;
        // Older cursors have no source tag. The generation invalidates those
        // safely if a missing file returns, without touching another source.
        for id in cursors_of(&tx, source, "[]")? {
            db(tx.execute("DELETE FROM cursors WHERE id=?1", [id]))?;
        }
        db(tx.execute("INSERT INTO cursors SELECT id,usage_compress(body) FROM source_stage_cursors WHERE source=?1 ON CONFLICT(id) DO UPDATE SET body=excluded.body",[source]))?;
        db(tx.execute("INSERT INTO metadata VALUES(?1,'1') ON CONFLICT(key) DO UPDATE SET value=cast(value AS INTEGER)+1",[format!("source_generation_{source}")]))?;
        db(tx.execute("DELETE FROM source_stage WHERE source=?1", [source]))?;
        db(tx.execute("DELETE FROM source_stage_cursors WHERE source=?1", [source]))?;
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES(?1,?2)",
            params![
                format!("historical_{source}"),
                if archived { cutoff } else { 0 }
            ],
        ))?;
        query::changed(&tx)?;
        db(tx.commit())
    }
}
/// Writes what was read of `source`, from `since` on where there is one.
fn insert_staged(
    tx: &rusqlite::Transaction<'_>,
    links: &Links,
    source: &str,
    since: Option<i64>,
) -> Result<()> {
    let mut after = String::new();
    let mut failures = Vec::new();
    loop {
        let rows = {
            let mut s = db(tx.prepare(
                "SELECT id,body FROM source_stage WHERE source=?1 AND id>?2 ORDER BY id LIMIT 256",
            ))?;
            let it = db(s.query_map(params![source, after], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            }))?;
            db(it.collect::<rusqlite::Result<Vec<_>>>())?
        };
        for (_, body) in &rows {
            let r = storage_v12::decode_stage(body)?;
            if since.is_some_and(|since| r.started_at < since) {
                continue;
            }
            if claude_failure(&r) {
                failures.push(r);
            } else {
                insert(tx, links, &r)?;
            }
        }
        let Some((last, _)) = rows.into_iter().last() else {
            break;
        };
        after = last;
    }
    insert_claude_failures(tx, links, failures.iter().collect())?;
    Ok(())
}
fn preserve_existing(tx: &rusqlite::Transaction<'_>, incoming: &Record) -> Result<Record> {
    let existing = storage_v12::record(tx, &incoming.id)?;
    preserve_record(incoming, existing)
}
/// What a cursor says of itself: its source, and the session of its file.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Owner {
    source: String,
    session: Option<String>,
    pi: PiOwner,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct PiOwner {
    session: Option<String>,
}
/// The cursors of `source`'s that are not among `found`, a list of ids as
/// JSON. Whose a cursor is is told only by opening it, and one that cannot
/// be read is not known to be the source's.
pub(super) fn cursors_of(c: &Connection, source: &str, found: &str) -> Result<Vec<String>> {
    let mut statement = db(
        c.prepare("SELECT id,body FROM cursors WHERE id NOT IN (SELECT value FROM json_each(?1))")
    )?;
    let mut rows = db(statement.query([found]))?;
    let mut ids = Vec::new();
    while let Some(row) = db(rows.next())? {
        let owner = db(row.get_ref(1))?
            .as_blob()
            .ok()
            .and_then(storage_v12::expand)
            .and_then(|text| serde_json::from_str::<Owner>(&text).ok());
        if owner.is_some_and(|owner| owner.source == source) {
            ids.push(db(row.get(0))?);
        }
    }
    Ok(ids)
}
/// The rows of `source` that its files no longer tell of: those of a session
/// whose file a rebuild has read, that the reading did not give again. A
/// session is known to have been read by the cursor its file was left with.
/// Its rows alone may name another: what a fork of a pi session copied stays
/// with the session that made the request, whose file may be gone.
fn untold(c: &Connection, source: &str) -> Result<Vec<i64>> {
    let mut read = std::collections::BTreeSet::new();
    {
        let mut statement = db(c.prepare("SELECT body FROM source_stage_cursors WHERE source=?1"))?;
        let mut rows = db(statement.query([source]))?;
        while let Some(row) = db(rows.next())? {
            let body: String = db(row.get(0))?;
            let owner = serde_json::from_str::<Owner>(&body).unwrap_or_default();
            read.extend(owner.session.or(owner.pi.session));
        }
    }
    let read = serde_json::to_string(&read).map_err(|_| failure("会话重建失败"))?;
    let mut statement = db(c.prepare(
        "SELECT rid FROM v12_rows WHERE source=usage_label(?1) AND session IN (SELECT usage_key(value) FROM json_each(?2)) AND usage_text(key) NOT IN (SELECT id FROM source_stage WHERE source=?1)",
    ))?;
    let rows = db(statement.query_map(params![source, read], |row| row.get(0)))?;
    db(rows.collect())
}
