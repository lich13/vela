//! Compact immutable metadata without changing records, SQL filters or IPC shapes.
use super::model::{database, failure};
use crate::storage::{self, Result};
use rusqlite::{params, Connection};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::collections::HashSet;

// SQL needs only these small projections; pages/details restore the lossless
// payload. Keep JSON expressions indexable without decompressing every record.
fn projection(value: &Value) -> Value {
    let mut projected = serde_json::Map::new();
    if let Some(example) = value.get("example") {
        for key in [
            "scope", "client", "provider", "model", "source", "status", "entryKey",
        ] {
            if let Some(field) = value.get(key) {
                projected.insert(key.into(), field.clone());
            }
        }
        projected.insert("example".into(), projection(example));
        if value.get("sums").is_some() {
            // Requests that differ in usage share this rollup, all of them priced.
            projected.insert("merged".into(), true.into());
        } else {
            projected.insert(
                "totals".into(),
                serde_json::json!({"unpriced": value.pointer("/totals/unpriced")}),
            );
        }
    } else {
        if let Some(attempts) = value.get("attempts").and_then(Value::as_array) {
            projected.insert(
                "attempts".into(),
                Value::Array(
                    attempts
                        .iter()
                        .map(|attempt| {
                            let mut fields = serde_json::Map::new();
                            for key in ["operation", "compactionKind"] {
                                if let Some(field) = attempt
                                    .get(key)
                                    .filter(|v| !v.is_null() && v.as_str() != Some("model"))
                                {
                                    fields.insert(key.into(), field.clone());
                                }
                            }
                            if attempt.get("price").is_some_and(Value::is_object) {
                                fields.insert("price".into(), serde_json::json!({}));
                            }
                            Value::Object(fields)
                        })
                        .collect(),
                ),
            );
        }
        if value.get("gatewayReported").is_some_and(Value::is_object) {
            projected.insert("gatewayReported".into(), serde_json::json!({}));
        }
        if let Some(sources) = value
            .get("mergedSources")
            .filter(|v| v.as_array().is_some_and(|v| !v.is_empty()))
        {
            projected.insert("mergedSources".into(), sources.clone());
        }
    }
    Value::Object(projected)
}

fn pack(connection: &Connection, value: &Value) -> Result<String> {
    if value.get("example").is_some() {
        let id = super::storage_v12::save_archive(connection, value)?;
        let mut projected = projection(value);
        projected["_usageArchive"] = id.into();
        return serde_json::to_string(&projected).map_err(|_| failure("用量归档元数据无效"));
    }
    serde_json::to_string(value).map_err(|_| failure("用量元数据无效"))
}

pub(super) fn unpack(connection: &Connection, body: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(body).map_err(|_| failure("用量元数据无效"))?;
    if let Some(id) = value.get("_usageRow").and_then(Value::as_i64) {
        return super::storage_v12::load(connection, id);
    }
    if let Some(id) = value.get("_usageArchive").and_then(Value::as_i64) {
        return super::storage_v12::load_archive(connection, id);
    }
    Ok(value)
}

fn prices(value: &mut Value, apply: &mut impl FnMut(&mut Value) -> Result<()>) -> Result<()> {
    if let Some(example) = value.get_mut("example") {
        return prices(example, apply);
    }
    if let Some(attempts) = value.get_mut("attempts").and_then(Value::as_array_mut) {
        for attempt in attempts {
            if let Some(price) = attempt.get_mut("price").filter(|v| v.is_object()) {
                apply(price)?;
            }
        }
    }
    if let Some(price) = value
        .get_mut("gatewayReported")
        .and_then(|a| a.get_mut("price"))
        .filter(|v| v.is_object())
    {
        apply(price)?;
    }
    Ok(())
}

pub(super) fn encode(connection: &Connection, value: &impl Serialize) -> Result<String> {
    let mut value = serde_json::to_value(value).map_err(|_| failure("用量元数据无效"))?;
    // Duplicate session rows are evidence donors, not another gateway trace.
    // Retain every attempt's counters, identity, timing and price so a later
    // conflicting donor or source rebuild can still undo/re-evaluate the join.
    if value.get("duplicateOf").is_some_and(Value::is_string)
        && value
            .get("source")
            .and_then(Value::as_str)
            .is_some_and(|s| s != "proxy" && s != "grok")
    {
        if let Some(object) = value.as_object_mut() {
            object.remove("failoverEvidence");
            object.remove("gatewayReported");
        }
        if let Some(attempts) = value.get_mut("attempts").and_then(Value::as_array_mut) {
            for attempt in attempts {
                if let Some(object) = attempt.as_object_mut() {
                    for key in [
                        "transfer",
                        "end",
                        "threadHash",
                        "upstreamRequestHash",
                        "routingDecision",
                        "routingEvidence",
                    ] {
                        object.remove(key);
                    }
                }
            }
        }
    }
    detach_bases(connection, &mut value)?;
    pack(connection, &value)
}

pub(super) fn detach_price_basis(connection: &Connection, price: &mut Value) -> Result<()> {
    let Some(basis) = price.get("basis").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let body = serde_json::to_string(basis).map_err(|_| failure("价格快照无效"))?;
    let hash = storage::digest(body.as_bytes());
    connection
        .prepare_cached("INSERT OR IGNORE INTO price_bases(hash,body) VALUES(?1,?2)")
        .and_then(|mut stmt| stmt.execute(params![hash, body]))
        .map_err(|error| database(error, "价格快照保存失败"))?;
    let object = price
        .as_object_mut()
        .ok_or_else(|| failure("价格快照无效"))?;
    object.remove("basis");
    object.insert("basisRef".into(), Value::String(hash));
    Ok(())
}

pub(super) fn attach_price_basis(connection: &Connection, price: &mut Value) -> Result<()> {
    let Some(reference) = price.get("basisRef") else {
        return Ok(());
    };
    let reference = reference
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| failure("价格快照引用无效，记录已保留"))?;
    let basis: String = connection
        .prepare_cached("SELECT body FROM price_bases WHERE hash=?1")
        .and_then(|mut statement| statement.query_row([reference], |row| row.get(0)))
        .map_err(|error| database(error, "价格快照缺失，记录已保留"))?;
    let basis = serde_json::from_str(&basis).map_err(|_| failure("价格快照无效"))?;
    let object = price
        .as_object_mut()
        .ok_or_else(|| failure("价格快照无效"))?;
    object.remove("basisRef");
    object.insert("basis".into(), basis);
    Ok(())
}

/// Keeps each price basis once; the price refers to it by its hash. A value
/// already holding references is left as it is.
pub(super) fn detach_bases(connection: &Connection, value: &mut Value) -> Result<()> {
    prices(value, &mut |price| detach_price_basis(connection, price))
}

/// Deletes the archived payload of a stored daily body that is going away,
/// and notes that what it referred to may go as well.
pub(super) fn retire(connection: &Connection, body: &str) -> Result<()> {
    let value: Value = serde_json::from_str(body).map_err(|_| failure("用量元数据无效"))?;
    if let Some(id) = value.get("_usageArchive").and_then(Value::as_i64) {
        connection
            .prepare_cached("DELETE FROM v12_archives WHERE rid=?1")
            .and_then(|mut statement| statement.execute([id]))
            .map_err(|error| database(error, "用量归档清理失败"))?;
    }
    super::storage_v12::mark_orphans(connection)
}

pub(super) fn decode<T: DeserializeOwned>(connection: &Connection, body: &str) -> Result<T> {
    let mut value = unpack(connection, body)?;
    prices(&mut value, &mut |price| {
        attach_price_basis(connection, price)
    })?;
    serde_json::from_value(value).map_err(|_| failure("用量记录无效"))
}

/// Deletes the price bases nothing refers to any more. Where something stored
/// cannot be read, what it refers to is not known: every basis stays, and the
/// mark `price_bases_kept` has the maintenance status say so.
pub(super) fn prune_orphan_price_bases(connection: &Connection) -> Result<()> {
    let any: bool = connection
        .query_row("SELECT EXISTS(SELECT 1 FROM price_bases)", [], |row| {
            row.get(0)
        })
        .map_err(|_| failure("价格快照检查失败"))?;
    if !any {
        return Ok(());
    }
    let mark = match referenced_bases(connection)? {
        Some(referenced) => {
            delete_bases_except(connection, &referenced)?;
            "DELETE FROM metadata WHERE key='price_bases_kept'"
        }
        None => "INSERT OR IGNORE INTO metadata VALUES('price_bases_kept','1')",
    };
    connection
        .execute(mark, [])
        .map_err(|_| failure("价格快照清理失败"))?;
    Ok(())
}
/// The bases that rollups and records refer to, or none where one of those
/// cannot be read.
fn referenced_bases(connection: &Connection) -> Result<Option<HashSet<String>>> {
    let mut rollups = {
        let mut stmt = connection
            .prepare("SELECT body FROM daily")
            .map_err(|_| failure("用量汇总读取失败"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| failure("用量汇总读取失败"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| failure("用量汇总读取失败"))?
    };
    rollups.sort_by_cached_key(|body| {
        serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|stored| stored["_usageArchive"].as_i64())
    });
    let mut referenced = HashSet::new();
    for body in rollups {
        let Ok(mut payload) = unpack(connection, &body) else {
            return Ok(None);
        };
        let _ = prices(&mut payload, &mut |price| {
            if let Some(hash) = price.get("basisRef").and_then(Value::as_str) {
                referenced.insert(hash.to_owned());
            }
            Ok(())
        });
    }
    {
        let mut stmt = connection
            .prepare(
                "SELECT value FROM v12_dictionary WHERE id IN (
                    SELECT shape FROM v12_attempt_rows
                    UNION SELECT shape FROM v12_session_rows
                    UNION SELECT shape FROM v12_original WHERE shape IS NOT NULL
                )",
            )
            .map_err(|_| failure("价格快照读取失败"))?;
        let mut rows = stmt.query([]).map_err(|_| failure("价格快照读取失败"))?;
        while let Some(row) = rows.next().map_err(|_| failure("价格快照读取失败"))? {
            let Ok(Ok(bytes)) = row.get_ref(0).map(|v| v.as_blob()) else {
                return Ok(None);
            };
            let Some(mut shape) = super::storage_v12::shared_value(bytes) else {
                return Ok(None);
            };
            if let Some(hash) = shape.pointer("/price/basisRef").and_then(Value::as_str) {
                referenced.insert(hash.to_owned());
            }
            let _ = prices(&mut shape, &mut |price| {
                if let Some(hash) = price.get("basisRef").and_then(Value::as_str) {
                    referenced.insert(hash.to_owned());
                }
                Ok(())
            });
        }
    }
    Ok(Some(referenced))
}
fn delete_bases_except(connection: &Connection, referenced: &HashSet<String>) -> Result<()> {
    let hashes = {
        let mut stmt = connection
            .prepare("SELECT hash FROM price_bases")
            .map_err(|_| failure("价格快照读取失败"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| failure("价格快照读取失败"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| failure("价格快照读取失败"))?
    };
    let mut delete = connection
        .prepare_cached("DELETE FROM price_bases WHERE hash=?1")
        .map_err(|_| failure("价格快照清理失败"))?;
    for hash in hashes {
        if !referenced.contains(&hash) {
            delete
                .execute([hash])
                .map_err(|_| failure("价格快照清理失败"))?;
        }
    }
    Ok(())
}
