//! Bounded, checksummed diagnostic blocks. Facts remain ordinary SQL columns;
//! only detail payloads share a compression frame. Updating or deleting a row
//! retires its old slot transactionally, without changing any surviving slot.
use super::*;
use parking_lot::Mutex;
use rusqlite::types::Value as Sql;
use std::{collections::VecDeque, sync::LazyLock};

// IDs are valid only for the single SELECT snapshot that owns this cache.
#[derive(Default)]
pub(super) struct ScanCache {
    blocks: VecDeque<(i64, Value)>,
    templates: TemplateCache,
}
#[derive(Default)]
pub(super) struct TemplateCache(VecDeque<(i64, &'static str, Option<usize>)>);
impl TemplateCache {
    pub(super) fn index(
        &mut self,
        c: &Connection,
        id: i64,
        field: &'static str,
    ) -> Result<Option<usize>> {
        if let Some((_, _, index)) = self
            .0
            .iter()
            .find(|(saved, key, _)| *saved == id && *key == field)
        {
            return Ok(*index);
        }
        let bytes: Vec<u8> = db(db(
            c.prepare_cached("SELECT body FROM v12_templates WHERE id=?1")
        )?
        .query_row([id], |r| r.get(0)))?;
        let index = unpack(&bytes)?[field]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok());
        if self.0.len() == 8 {
            self.0.pop_front();
        }
        self.0.push_back((id, field, index));
        Ok(index)
    }
}
impl ScanCache {
    pub(super) fn inspect<T>(
        &mut self,
        c: &Connection,
        body: Sql,
        read: impl FnOnce(u8, &Value, &mut TemplateCache) -> Result<T>,
    ) -> Result<T> {
        let Sql::Integer(reference) = body else {
            return inspect(c, body, |tag, value| read(tag, value, &mut self.templates));
        };
        if reference < 2048 {
            return inspect(c, body, |tag, value| read(tag, value, &mut self.templates));
        }
        let id = reference / 2048;
        let index = if let Some(index) = self.blocks.iter().position(|(saved, _)| *saved == id) {
            index
        } else {
            let bytes: Vec<u8> = db(db(
                c.prepare_cached("SELECT body FROM v12_diagnostics WHERE id=?1")
            )?
            .query_row([id], |r| r.get(0)))?;
            let value = unpack(&bytes)?;
            if self.blocks.len() == 4 {
                self.blocks.pop_front();
            }
            self.blocks.push_back((id, value));
            self.blocks.len() - 1
        };
        read_entry(&self.blocks[index].1, reference, |tag, value| {
            read(tag, value, &mut self.templates)
        })
    }
}

fn read_entry<T>(
    block: &Value,
    reference: i64,
    read: impl FnOnce(u8, &Value) -> Result<T>,
) -> Result<T> {
    let entry = block
        .as_array()
        .and_then(|a| a.get((reference % 2048) as usize))
        .ok_or_else(|| failure("用量诊断块缺失，原数据已保留"))?;
    let a = entry
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| failure("用量诊断块字段损坏，原数据已保留"))?;
    let tag = a[0]
        .as_u64()
        .filter(|tag| matches!(tag, 0..=4))
        .ok_or_else(|| failure("用量诊断块版本无效，原数据已保留"))? as u8;
    read(tag, &a[1])
}

type CachedBlock = (Vec<u8>, std::sync::Arc<Value>);
// Shared bounded LRU keyed by the checked compressed bytes (not DB-local ID),
// safe across connections, rollback, and readers while bounding process RAM.
static SHARED_CACHE: LazyLock<Mutex<VecDeque<CachedBlock>>> =
    LazyLock::new(|| Mutex::new(VecDeque::with_capacity(4)));

pub(super) fn read(c: &Connection, body: Sql) -> Result<(u8, Value)> {
    inspect(c, body, |tag, value| Ok((tag, value.clone())))
}

pub(super) fn inspect<T>(
    c: &Connection,
    body: Sql,
    read: impl FnOnce(u8, &Value) -> Result<T>,
) -> Result<T> {
    match body {
        Sql::Integer(0) => read(0, &json!({})),
        Sql::Blob(bytes) => read(bytes.first().copied().unwrap_or(255), &unpack(&bytes)?),
        Sql::Integer(reference) if reference >= 2048 => {
            let bytes: Vec<u8> = db(db(
                c.prepare_cached("SELECT body FROM v12_diagnostics WHERE id=?1")
            )?
            .query_row([reference / 2048], |r| r.get(0)))?;
            let block = {
                let mut cache = SHARED_CACHE.lock();
                if let Some(index) = cache.iter().position(|(b, _)| *b == bytes) {
                    let item = cache.remove(index).expect("checked index");
                    let arc = item.1.clone();
                    cache.push_back(item);
                    Some(arc)
                } else {
                    None
                }
            };
            let block = match block {
                Some(arc) => arc,
                None => {
                    let arc = std::sync::Arc::new(unpack(&bytes)?);
                    let mut cache = SHARED_CACHE.lock();
                    if !cache.iter().any(|(b, _)| *b == bytes) {
                        if cache.len() == 4 {
                            cache.pop_front();
                        }
                        cache.push_back((bytes, arc.clone()));
                    }
                    arc
                }
            };
            read_entry(&block, reference, read)
        }
        _ => Err(failure("用量诊断引用无效，原数据已保留")),
    }
}

fn templates(entries: &Value) -> Result<String> {
    let entries = entries
        .as_array()
        .ok_or_else(|| failure("用量诊断块无效"))?;
    let mut ids = std::collections::BTreeSet::new();
    for entry in entries.iter().filter(|entry| !entry.is_null()) {
        let a = entry
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| failure("用量诊断块无效"))?;
        if a[0] == 4 {
            ids.insert(
                a[1].as_array()
                    .and_then(|v| v.first())
                    .and_then(Value::as_i64)
                    .ok_or_else(|| failure("用量诊断结构缺失"))?,
            );
        }
    }
    serde_json::to_string(&ids).map_err(json_error)
}

/// How many diagnostics fill a block.
const BLOCK: usize = 256;
/// How long those too few to fill one wait for more: a block of a few takes
/// as many pages to write as a full one.
const WAIT: i64 = 3_600_000;
/// What is packed this time of what waits.
#[derive(PartialEq)]
enum Due {
    Nothing,
    /// The blocks it fills.
    Blocks,
    /// All of it, the last block however little is in it.
    All,
}
fn due(c: &Connection) -> Result<Due> {
    const UNPACKED: &str = "WHERE typeof(body)='blob' AND body<>x'00'";
    let waiting: usize = db(db(c.prepare_cached(&format!(
        "SELECT count(*) FROM (SELECT 1 FROM v12_rows {UNPACKED}
           UNION ALL SELECT 1 FROM v12_archives {UNPACKED}
           UNION ALL SELECT 1 FROM v12_attempt_rows {UNPACKED}
           UNION ALL SELECT 1 FROM v12_session_rows {UNPACKED}
           UNION ALL SELECT 1 FROM v12_original {UNPACKED} LIMIT {BLOCK})"
    )))?
    .query_row([], |r| r.get(0)))?;
    if waiting == 0 {
        return Ok(Due::Nothing);
    }
    // The file written again as a whole is to hold nothing unpacked.
    let repack: bool = db(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='storage_repack')",
        [],
        |r| r.get(0),
    ))?;
    Ok(if repack || rested(c, "storage_packed", WAIT)? {
        Due::All
    } else if waiting == BLOCK {
        Due::Blocks
    } else {
        Due::Nothing
    })
}

struct Pending {
    table: &'static str,
    owner: i64,
    ordinal: i64,
    value: Value,
}
fn write(c: &Connection, entries: &[Pending]) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let values = Value::Array(entries.iter().map(|p| p.value.clone()).collect());
    let bytes = pack(&values)?;
    db(c.execute(
        "INSERT INTO v12_diagnostics(body,templates) VALUES(?1,?2)",
        params![bytes, templates(&values)?],
    ))?;
    let block = c
        .last_insert_rowid()
        .checked_mul(2048)
        .ok_or_else(|| failure("用量诊断引用超过安全上限"))?;
    for (slot, entry) in entries.iter().enumerate() {
        let where_key = if matches!(entry.table, "v12_rows" | "v12_archives") {
            "rid=?2 AND ?3=0"
        } else {
            "owner=?2 AND ordinal=?3"
        };
        db(c.execute(
            &format!("UPDATE {} SET body=?1 WHERE {where_key}", entry.table),
            params![block + slot as i64, entry.owner, entry.ordinal],
        ))?;
    }
    Ok(())
}

pub(super) fn compact(c: &Connection) -> Result<usize> {
    let due = due(c)?;
    if due == Due::Nothing {
        return Ok(0);
    }
    if !has_room(c)? {
        return Err(failure("用量诊断整理等待可用磁盘空间，原数据已保留"));
    }
    let tx = db(c.unchecked_transaction())?;
    let mut pending = Vec::new();
    let mut count = 0;
    let mut size = 0;
    for table in [
        "v12_rows",
        "v12_archives",
        "v12_attempt_rows",
        "v12_session_rows",
        "v12_original",
    ] {
        let columns = if matches!(table, "v12_rows" | "v12_archives") {
            "rid,0"
        } else {
            "owner,ordinal"
        };
        let rows = {
            let mut stmt = db(tx.prepare(&format!("SELECT {columns},body FROM {table} WHERE typeof(body)='blob' AND body<>x'00' LIMIT ?1")))?;
            let rows = db(stmt.query_map([2000 - count], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            }))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        for (owner, ordinal, bytes) in rows {
            let value = json!([bytes.first().copied().unwrap_or(255), unpack(&bytes)?]);
            let len = wire::encode_v13(&value).len();
            if !pending.is_empty() && (pending.len() == BLOCK || size + len > 1024 * 1024) {
                write(&tx, &pending)?;
                pending.clear();
                size = 0;
            }
            pending.push(Pending {
                table,
                owner,
                ordinal,
                value,
            });
            size += len;
            count += 1;
        }
        if count == 2000 {
            break;
        }
    }
    if due == Due::All || pending.len() == BLOCK {
        write(&tx, &pending)?;
    } else {
        count -= pending.len();
    }
    db(tx.execute(
        "INSERT OR REPLACE INTO metadata VALUES('storage_packed',?1)",
        [now().to_string()],
    ))?;
    db(tx.commit())?;
    Ok(count)
}

pub(super) fn dead_pending(c: &Connection) -> Result<bool> {
    let mut stmt =
        db(c.prepare_cached("SELECT EXISTS(SELECT 1 FROM v12_dead_diagnostics LIMIT 1)"))?;
    db(stmt.query_row([], |r| r.get::<_, bool>(0)))
}

pub(super) fn pending(c: &Connection) -> Result<bool> {
    Ok(due(c)? != Due::Nothing)
}

pub(super) fn prune(c: &Connection) -> Result<()> {
    // At most 2,000 retired slots are committed at a time. Surviving references
    // never move, including references visible to concurrent read snapshots.
    loop {
        let tx = db(c.unchecked_transaction())?;
        let retired = {
            let mut stmt = db(tx.prepare(
                "SELECT block,slot FROM v12_dead_diagnostics ORDER BY block,slot LIMIT 2000",
            ))?;
            let rows =
                db(stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, usize>(1)?))))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        if retired.is_empty() {
            return Ok(());
        }
        let mut groups = std::collections::BTreeMap::<i64, Vec<usize>>::new();
        for (block, slot) in retired {
            groups.entry(block).or_default().push(slot);
        }
        for (block, slots) in groups {
            let bytes: Vec<u8> = db(tx.query_row(
                "SELECT body FROM v12_diagnostics WHERE id=?1",
                [block],
                |r| r.get(0),
            ))?;
            let mut value = unpack(&bytes)?;
            let array = value
                .as_array_mut()
                .ok_or_else(|| failure("用量诊断块无效"))?;
            for slot in &slots {
                *array
                    .get_mut(*slot)
                    .ok_or_else(|| failure("用量诊断块引用无效"))? = Value::Null;
            }
            if array.iter().all(Value::is_null) {
                db(tx.execute("DELETE FROM v12_diagnostics WHERE id=?1", [block]))?;
            } else {
                db(tx.execute(
                    "UPDATE v12_diagnostics SET body=?2,templates=?3 WHERE id=?1",
                    params![block, pack(&value)?, templates(&value)?],
                ))?;
            }
            for slot in slots {
                db(tx.execute(
                    "DELETE FROM v12_dead_diagnostics WHERE block=?1 AND slot=?2",
                    params![block, slot],
                ))?;
            }
        }
        db(tx.commit())?;
    }
}
