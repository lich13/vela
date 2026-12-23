//! Accounting facts are stored once. Optional diagnostics use a bounded binary
//! codec; SQL views preserve the established query and detail contracts.
use super::{model::*, query};
use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

#[path = "storage_v12_diagnostics.rs"]
mod diagnostics;
use super::body_wire as wire;
const LIMIT: usize = 16 * 1024 * 1024;
const ATTEMPT_COLUMNS: [&str; 25] = [
    "owner",
    "ordinal",
    "shape",
    "body",
    "inclusive_input",
    "input",
    "output",
    "cache_read",
    "cache_write",
    "cache_write_5m",
    "cache_write_1h",
    "image_input",
    "image_output",
    "audio_input",
    "audio_output",
    "cost",
    "unpriced",
    "duration",
    "first_token",
    "repeat_count",
    "provider",
    "model",
    "status",
    "stream",
    "operation",
];
const TOKENS: [&str; 11] = [
    "inclusiveInput",
    "input",
    "output",
    "cacheRead",
    "cacheWrite",
    "cacheWrite5m",
    "cacheWrite1h",
    "imageInput",
    "imageOutput",
    "audioInput",
    "audioOutput",
];
fn db<T>(v: rusqlite::Result<T>) -> Result<T> {
    v.map_err(|error| {
        #[cfg(test)]
        eprintln!("v12 sqlite: {error}");
        let _ = error;
        failure("用量 v12 存储操作失败，原数据已保留")
    })
}
fn json_error(_: serde_json::Error) -> crate::storage::AppError {
    failure("用量 v12 元数据无效，原数据已保留")
}
pub(super) fn ready(c: &Connection) -> Result<bool> {
    Ok(db(c
        .query_row(
            "SELECT value='ready' FROM metadata WHERE key='storage_v12'",
            [],
            |r| r.get::<_, bool>(0),
        )
        .optional())?
    .unwrap_or(false))
}
fn key(s: &str) -> Vec<u8> {
    if s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        let mut out = vec![1];
        for pair in s.as_bytes().as_chunks::<2>().0 {
            out.push(
                (pair[0] as char).to_digit(16).unwrap() as u8 * 16
                    + (pair[1] as char).to_digit(16).unwrap() as u8,
            );
        }
        out
    } else if s.len() == 36 && uuid::Uuid::parse_str(s).is_ok_and(|u| u.to_string() == s) {
        let mut out = vec![2];
        out.extend(uuid::Uuid::parse_str(s).unwrap().as_bytes());
        out
    } else {
        let mut out = vec![0];
        out.extend(s.as_bytes());
        out
    }
}
fn text(bytes: &[u8]) -> Option<String> {
    match bytes.first()? {
        0 => String::from_utf8(bytes[1..].to_vec()).ok(),
        1 if bytes.len() == 33 => Some(bytes[1..].iter().map(|b| format!("{b:02x}")).collect()),
        2 if bytes.len() == 17 => uuid::Uuid::from_slice(&bytes[1..])
            .ok()
            .map(|u| u.to_string()),
        _ => None,
    }
}
fn hint(bytes: &[u8]) -> i64 {
    // This is only an index bucket. Every lookup also compares the complete
    // identifier; collisions never merge records or discard hash bytes.
    i64::from(
        bytes.iter().fold(2_166_136_261u32, |hash, b| {
            (hash ^ u32::from(*b)).wrapping_mul(16_777_619)
        }) & 0x7fff,
    )
}
fn label(value: rusqlite::types::Value) -> rusqlite::Result<rusqlite::types::Value> {
    use rusqlite::types::Value as Sql;
    const LABELS: [&str; 4] = ["proxy", "codex", "claude", "grok"];
    match value {
        Sql::Text(value) => Ok(LABELS
            .iter()
            .position(|s| *s == value)
            .map_or(Sql::Text(value), |i| Sql::Integer(i as i64))),
        Sql::Integer(index) => LABELS
            .get(usize::try_from(index).map_err(|_| rusqlite::Error::InvalidQuery)?)
            .map(|s| Sql::Text((*s).into()))
            .ok_or(rusqlite::Error::InvalidQuery),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}
fn label_text(value: rusqlite::types::Value) -> Result<String> {
    match value {
        rusqlite::types::Value::Text(text) => Ok(text),
        other => match db(label(other))? {
            rusqlite::types::Value::Text(text) => Ok(text),
            _ => Err(failure("用量来源无效")),
        },
    }
}
pub(super) fn register(c: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    db(c.create_scalar_function("usage_hint", 1, flags, |ctx| {
        Ok(ctx.get_raw(0).as_blob_or_null()?.map(hint))
    }))?;
    db(c.create_scalar_function("usage_label", 1, flags, |ctx| label(ctx.get(0)?)))?;
    // Of each shape: its model, and the client a line of pi's of it reached
    // through Vela's node for one.
    let sig_models = parking_lot::Mutex::new(std::collections::HashMap::<
        [u8; 32],
        (Box<str>, Option<&'static str>),
    >::new());
    db(
        c.create_scalar_function("usage_signature", 7, flags, move |ctx| {
            let client = label_text(ctx.get(0)?).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let shape = ctx.get_raw(1).as_blob_or_null()?;
            let input: Option<u64> = ctx.get(2)?;
            let output: Option<u64> = ctx.get(3)?;
            let read: Option<u64> = ctx.get(4)?;
            let write: Option<u64> = ctx.get(5)?;
            let operation: Option<i64> = ctx.get(6)?;
            let Some((shape, input, output)) =
                shape.zip(input).zip(output).map(|((s, i), o)| (s, i, o))
            else {
                return Ok(None::<String>);
            };
            if operation
                .and_then(Operation::from_code)
                .is_some_and(Operation::tool)
                || input
                    .saturating_add(output)
                    .saturating_add(read.unwrap_or(0))
                    .saturating_add(write.unwrap_or(0))
                    == 0
            {
                return Ok(None);
            }
            let Some(digest) = shape.first_chunk::<32>() else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            let mut models = sig_models.lock();
            if !models.contains_key(digest) {
                if models.len() >= 4096 {
                    models.clear();
                }
                let parsed = shared_value(shape).ok_or(rusqlite::Error::InvalidQuery)?;
                let model = ["responseModel", "requestedModel", "pricingModel"]
                    .into_iter()
                    .find_map(|key| parsed[key].as_str().map(Box::from))
                    .unwrap_or_default();
                let through = super::pi_links::through(
                    parsed["transport"].as_str().unwrap_or_default(),
                    parsed["apiProvider"].as_str(),
                );
                models.insert(*digest, (model, through));
            }
            let (model, through) = &models[digest];
            if model.is_empty() {
                return Ok(None);
            }
            // As `Record::signature` tells it: a line of pi's through a node
            // for another client as that client's record of it. Only pi's
            // own lines name the provider they asked.
            let client = through.filter(|_| client == "pi").unwrap_or(&client);
            Ok(Some(correlation_key(
                client, model, input, output, read, write,
            )))
        }),
    )?;
    db(c.create_scalar_function("usage_template", 1, flags, |ctx| {
        let rusqlite::types::ValueRef::Blob(body) = ctx.get_raw(0) else {
            return Ok(None::<i64>);
        };
        if body.first() != Some(&4) {
            return Ok(None);
        }
        unpack(body)
            .ok()
            .and_then(|v| v.as_array().and_then(|a| a.first()).and_then(Value::as_i64))
            .ok_or(rusqlite::Error::InvalidQuery)
            .map(Some)
    }))?;
    db(c.create_scalar_function("usage_key", 1, flags, |ctx| {
        Ok(ctx.get_raw(0).as_str_or_null()?.map(key))
    }))?;
    db(c.create_scalar_function("usage_text", 1, flags, |ctx| {
        ctx.get_raw(0)
            .as_blob_or_null()?
            .map(|b| text(b).ok_or(rusqlite::Error::InvalidQuery))
            .transpose()
    }))?;
    // A cursor is kept compressed; these two are its way in and out.
    db(c.create_scalar_function("usage_compress", 1, flags, |ctx| {
        ctx.get_raw(0)
            .as_str_or_null()?
            .map(|s| zstd::encode_all(s.as_bytes(), zstd::DEFAULT_COMPRESSION_LEVEL))
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)
    }))?;
    db(c.create_scalar_function("usage_expand", 1, flags, |ctx| {
        ctx.get_raw(0)
            .as_blob_or_null()?
            .map(|b| expand(b).ok_or(rusqlite::Error::InvalidQuery))
            .transpose()
    }))
}
pub(super) fn expand(bytes: &[u8]) -> Option<String> {
    let mut plain = Vec::new();
    zstd::stream::read::Decoder::new(bytes)
        .ok()?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut plain)
        .ok()?;
    (plain.len() <= LIMIT)
        .then(|| String::from_utf8(plain).ok())
        .flatten()
}
fn pack(v: &Value) -> Result<Vec<u8>> {
    let bytes = wire::encode_v13(v);
    if v.as_object().is_some_and(|v| v.is_empty()) {
        return Ok(vec![0]);
    }
    if bytes.len() > LIMIT {
        return Err(failure("用量元数据超过安全上限"));
    }
    let mut encoder =
        zstd::stream::write::Encoder::with_prepared_dictionary(Vec::new(), diagnostic_cdict())
            .map_err(|_| failure("用量压缩失败"))?;
    encoder
        .include_checksum(true)
        .map_err(|_| failure("用量压缩失败"))?;
    encoder
        .write_all(&bytes)
        .map_err(|_| failure("用量压缩失败"))?;
    let compressed = encoder.finish().map_err(|_| failure("用量压缩失败"))?;
    let mut out = vec![2];
    out.extend(compressed);
    Ok(out)
}
fn unpack(bytes: &[u8]) -> Result<Value> {
    if bytes == [0] {
        return Ok(json!({}));
    }
    if !matches!(bytes.first(), Some(2..=4)) || bytes.len() > LIMIT {
        return Err(failure("用量诊断编码无效，原数据已保留"));
    }
    let decoder =
        zstd::stream::read::Decoder::with_prepared_dictionary(&bytes[1..], diagnostic_ddict())
            .map_err(|_| failure("用量诊断损坏，原数据已保留"))?;
    let mut plain = Vec::new();
    decoder
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut plain)
        .map_err(|_| failure("用量诊断损坏，原数据已保留"))?;
    if plain.len() > LIMIT {
        return Err(failure("用量诊断超过安全上限"));
    }
    wire::decode(&plain).ok_or_else(|| failure("用量诊断损坏，原数据已保留"))
}
fn diagnostic_dictionary() -> &'static [u8] {
    static DICTIONARY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    DICTIONARY.get_or_init(|| {
        let source: Value = serde_json::from_slice(include_bytes!("body-dictionary-v1.json"))
            .expect("immutable diagnostic dictionary");
        wire::encode(&source)
    })
}
fn diagnostic_cdict() -> &'static zstd::dict::EncoderDictionary<'static> {
    static CDICT: std::sync::OnceLock<zstd::dict::EncoderDictionary<'static>> =
        std::sync::OnceLock::new();
    CDICT.get_or_init(|| zstd::dict::EncoderDictionary::copy(diagnostic_dictionary(), 6))
}
fn diagnostic_ddict() -> &'static zstd::dict::DecoderDictionary<'static> {
    static DDICT: std::sync::OnceLock<zstd::dict::DecoderDictionary<'static>> =
        std::sync::OnceLock::new();
    DDICT.get_or_init(|| zstd::dict::DecoderDictionary::copy(diagnostic_dictionary()))
}
fn relative_times(value: &mut Value, anchor: i64, restore: bool) -> Result<()> {
    match value {
        Value::Object(fields) => {
            for (key, v) in fields {
                if matches!(
                    key.as_str(),
                    "at" | "startedAt"
                        | "receivedAt"
                        | "sentAt"
                        | "firstByteAt"
                        | "terminalAt"
                        | "endedAt"
                ) {
                    if let Some(n) = v.as_i64() {
                        *v = json!(if restore {
                            n.checked_add(anchor)
                        } else {
                            n.checked_sub(anchor)
                        }
                        .ok_or_else(|| failure("用量事件时间超过安全范围"))?);
                    }
                } else {
                    relative_times(v, anchor, restore)?;
                }
            }
        }
        Value::Array(values) => {
            for v in values {
                relative_times(v, anchor, restore)?;
            }
        }
        _ => (),
    }
    Ok(())
}
// Diagnostic shapes repeat across requests, while their identifiers and counters
// do not. Keep the complete shape once and compress only its changing values.
// Identifiers still use the lossless wire encoding, including all hash bytes.
fn diagnostic_shape(value: &Value, field: &str, values: &mut Vec<Value>) -> Value {
    match value {
        Value::Number(_) => {
            let position = values.len();
            values.push(value.clone());
            json!(position)
        }
        Value::String(_) if field == "id" || field.ends_with("Id") || field.ends_with("Hash") => {
            let position = values.len();
            values.push(value.clone());
            json!(position)
        }
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), diagnostic_shape(value, key, values)))
                .collect(),
        ),
        Value::Array(array) => Value::Array(
            array
                .iter()
                .map(|value| diagnostic_shape(value, field, values))
                .collect(),
        ),
        _ => value.clone(),
    }
}
fn restore_diagnostic(shape: Value, values: &[Value]) -> Result<Value> {
    match shape {
        Value::Number(index) => index
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| values.get(i))
            .cloned()
            .ok_or_else(|| failure("用量诊断字段缺失")),
        Value::Object(object) => object
            .into_iter()
            .map(|(key, value)| Ok((key, restore_diagnostic(value, values)?)))
            .collect::<Result<serde_json::Map<_, _>>>()
            .map(Value::Object),
        Value::Array(array) => array
            .into_iter()
            .map(|value| restore_diagnostic(value, values))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array),
        other => Ok(other),
    }
}
fn pack_diagnostic(
    c: &Connection,
    mut value: Value,
    anchor: i64,
) -> Result<rusqlite::types::Value> {
    relative_times(&mut value, anchor, false)?;
    let mut bytes = pack(&value)?;
    if bytes[0] != 0 {
        bytes[0] = 3;
    }
    if bytes.len() > 96 {
        let mut values = Vec::new();
        let shape = diagnostic_shape(&value, "", &mut values);
        let shape = pack(&shape)?;
        let existing: Option<i64> = db(db(c.prepare_cached(
            "SELECT id FROM v12_templates WHERE usage_hint(body)=usage_hint(?1) AND body=?1",
        ))?
        .query_row([&shape], |row| row.get(0))
        .optional())?;
        let id = match existing {
            Some(id) => id,
            None => db(
                db(c.prepare_cached("SELECT coalesce(max(id),0)+1 FROM v12_templates"))?
                    .query_row([], |row| row.get(0)),
            )?,
        };
        values.insert(0, json!(id));
        let mut compact = pack(&Value::Array(values))?;
        compact[0] = 4;
        if compact.len() < bytes.len() {
            if existing.is_none() {
                db(
                    db(c.prepare_cached("INSERT INTO v12_templates(id,body) VALUES(?1,?2)"))?
                        .execute(params![id, shape]),
                )?;
            }
            bytes = compact;
        }
    }
    Ok(if bytes == [0] {
        rusqlite::types::Value::Integer(0)
    } else {
        rusqlite::types::Value::Blob(bytes)
    })
}
fn unpack_diagnostic(c: &Connection, body: rusqlite::types::Value, anchor: i64) -> Result<Value> {
    let (tag, mut v) = diagnostics::read(c, body)?;
    if tag == 4 {
        let values = v.as_array().ok_or_else(|| failure("用量诊断字段无效"))?;
        let id = values
            .first()
            .and_then(Value::as_i64)
            .ok_or_else(|| failure("用量诊断结构缺失"))?;
        let shape: Vec<u8> = db(db(
            c.prepare_cached("SELECT body FROM v12_templates WHERE id=?1")
        )?
        .query_row([id], |row| row.get(0)))?;
        v = restore_diagnostic(unpack(&shape)?, &values[1..])?;
    }
    if matches!(tag, 3 | 4) {
        relative_times(&mut v, anchor, true)?;
    }
    Ok(v)
}

fn diagnostic_u64(
    c: &Connection,
    body: rusqlite::types::Value,
    cache: &mut diagnostics::ScanCache,
    field: &'static str,
) -> Result<Option<u64>> {
    cache.inspect(c, body, |tag, value, templates| {
        if tag != 4 {
            return Ok(value[field].as_u64());
        }
        let values = value
            .as_array()
            .ok_or_else(|| failure("用量诊断字段无效"))?;
        let id = values
            .first()
            .and_then(Value::as_i64)
            .ok_or_else(|| failure("用量诊断结构缺失"))?;
        templates
            .index(c, id, field)?
            .map(|index| {
                values
                    .get(index + 1)
                    .and_then(Value::as_u64)
                    .ok_or_else(|| failure("用量诊断字段缺失"))
            })
            .transpose()
    })
}

pub(super) struct AntigravityAttemptRow {
    pub final_provider: Option<String>,
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub time: i64,
    pub is_final: bool,
    pub model: Option<String>,
    pub display_name: Option<String>,
    pub tokens: Tokens,
    pub cache_savings_rates: Option<(rust_decimal::Decimal, rust_decimal::Decimal)>,
    pub cost: Option<String>,
    pub request_unpriced: bool,
    pub provider_unpriced: bool,
    /// The provider of the client's own the request went to, where the
    /// client's records tell it: pi's sessions do.
    pub api_provider: Option<String>,
    /// How the attempt was read: whether one of pi's went through Vela.
    pub transport: Option<String>,
}

struct StatsShape {
    display_name: Option<String>,
    cache_savings_rates: Option<(rust_decimal::Decimal, rust_decimal::Decimal)>,
    api_provider: Option<String>,
    transport: Option<String>,
}
#[derive(serde::Deserialize)]
struct StatsPrice {
    rates: std::collections::BTreeMap<String, String>,
    multiplier: String,
}

// A request is the filtering/counting unit, while costs and missing prices belong
// to the provider that actually made each attempt. Buffer only this request.
pub(super) fn visit_request_attempts(
    rows: &mut Vec<AntigravityAttemptRow>,
    mut visit: impl FnMut(AntigravityAttemptRow) -> Result<()>,
) -> Result<()> {
    let provider = rows.last().and_then(|row| row.provider.clone());
    let unpriced = rows.iter().any(|row| row.request_unpriced);
    let mut providers = std::collections::BTreeSet::new();
    for mut row in rows.drain(..) {
        row.final_provider = provider.clone();
        row.provider_unpriced = row.request_unpriced && providers.insert(row.provider.clone());
        row.request_unpriced = unpriced;
        visit(row)?;
    }
    Ok(())
}

pub(super) fn scan_client_attempts(
    c: &Connection,
    client: &str,
    min_time: i64,
    max_time: i64,
    operation: Option<&str>,
    visit: impl FnMut(AntigravityAttemptRow) -> Result<()>,
) -> Result<()> {
    scan_client_attempts_with(c, client, None, min_time, max_time, operation, visit)
}
/// As `scan_client_attempts`, of the requests that came in with one of the
/// keys `entries`, a JSON list of their ids, where it is given.
pub(super) fn scan_client_attempts_with(
    c: &Connection,
    client: &str,
    entries: Option<&str>,
    min_time: i64,
    max_time: i64,
    operation: Option<&str>,
    mut visit: impl FnMut(AntigravityAttemptRow) -> Result<()>,
) -> Result<()> {
    // A request's attempts come together and in turn. What the order is by
    // is also selected, the ordinal last: SQLite reads the view of both
    // attempt tables by the requests of the range only when it is.
    let mut stmt = db(c.prepare_cached(
        "SELECT r.rid,r.session,r.time,CASE WHEN a.ordinal=r.last THEN 1 ELSE 0 END,
         usage_value(m.value),a.shape,shape_value.value,a.body,
         a.inclusive_input,a.input,a.output,a.cache_read,a.cache_write,a.cost,a.unpriced,
         usage_value(p.value),a.operation,r.compaction,a.ordinal
         FROM v12_records r
         JOIN v12_all_attempts a ON a.owner=r.rid
         LEFT JOIN v12_dictionary m ON m.id=a.model
         LEFT JOIN v12_dictionary p ON p.id=a.provider
         LEFT JOIN v12_dictionary shape_value ON shape_value.id=a.shape
         WHERE r.client=usage_label(?3) AND r.effective=1 AND r.time>=?1 AND r.time<=?2
           AND (?4 IS NULL OR r.entry IN (SELECT usage_key(value) FROM json_each(?4)))
         ORDER BY r.rid,a.ordinal",
    ))?;
    let mut diagnostics = diagnostics::ScanCache::default();
    let mut shapes: std::collections::BTreeMap<i64, std::sync::Arc<StatsShape>> =
        std::collections::BTreeMap::new();
    let mut rows = db(stmt.query(params![min_time, max_time, client, entries]))?;
    let mut request_id = None;
    let mut attempts = Vec::new();
    let mut request_operation = "model";
    let flush = |attempts: &mut Vec<AntigravityAttemptRow>, actual: &str, visit: &mut _| {
        if operation
            .filter(|s| !s.is_empty())
            .is_none_or(|wanted| wanted == actual)
        {
            visit_request_attempts(attempts, visit)
        } else {
            attempts.clear();
            Ok(())
        }
    };
    while let Some(row) = db(rows.next())? {
        let id: i64 = db(row.get(0))?;
        if request_id != Some(id) {
            flush(&mut attempts, request_operation, &mut visit)?;
            request_id = Some(id);
        }
        let opt_u64 = |idx: usize| -> Result<Option<u64>> {
            Ok(db(row.get::<_, Option<i64>>(idx))?.and_then(|n| u64::try_from(n).ok()))
        };
        let shape_id = db(row.get::<_, Option<i64>>(5))?;
        let shape = if let Some(sid) = shape_id {
            if let Some(cached) = shapes.get(&sid) {
                Some(cached.clone())
            } else {
                let value = db(row.get::<_, Option<Vec<u8>>>(6))?
                    .as_deref()
                    .and_then(shared_value)
                    .unwrap_or_else(|| json!({}));
                let price = value
                    .get("price")
                    .filter(|p| !p.is_null())
                    .map(|p| serde_json::from_value::<StatsPrice>(p.clone()).map_err(json_error))
                    .transpose()?;
                let decoded = std::sync::Arc::new(StatsShape {
                    display_name: value["modelDisplayName"].as_str().map(str::to_owned),
                    api_provider: value["apiProvider"].as_str().map(str::to_owned),
                    transport: value["transport"].as_str().map(str::to_owned),
                    cache_savings_rates: price
                        .as_ref()
                        .and_then(|p| super::pricing::cache_savings_rates(&p.rates, &p.multiplier)),
                });
                shapes.insert(sid, decoded.clone());
                Some(decoded)
            }
        } else {
            None
        };
        let output = opt_u64(10)?;
        let reasoning = if output.is_some_and(|n| n > 0) {
            diagnostic_u64(c, db(row.get(7))?, &mut diagnostics, "reasoningTokens")?
        } else {
            None
        };
        let is_final = db(row.get::<_, i64>(3))? != 0;
        if is_final {
            request_operation = match Operation::from_code(db(row.get::<_, i64>(16))?) {
                Some(Operation::Model) | None if db(row.get::<_, bool>(17))? => "compaction",
                Some(operation) => operation.as_str(),
                None => "model",
            };
        }
        attempts.push(AntigravityAttemptRow {
            final_provider: None,
            session_id: identifier(db(row.get(1))?)?,
            provider: db(row.get(15))?,
            time: db(row.get(2))?,
            is_final,
            model: db(row.get(4))?,
            display_name: shape.as_ref().and_then(|s| s.display_name.clone()),
            tokens: {
                let input = opt_u64(9)?;
                let mut cache_read = opt_u64(11)?;
                let cache_write = opt_u64(12)?;
                let mut inclusive_input = opt_u64(8)?;
                if client == "antigravity" {
                    if let Some(inp) = input {
                        if cache_read.is_none() {
                            cache_read = Some(0);
                        }
                        if inclusive_input.is_none() {
                            inclusive_input = Some(
                                inp.saturating_add(cache_read.unwrap_or(0))
                                    .saturating_add(cache_write.unwrap_or(0)),
                            );
                        }
                    }
                }
                Tokens {
                    inclusive_input,
                    input,
                    output,
                    reasoning,
                    cache_read,
                    cache_write,
                    ..Default::default()
                }
            },
            cache_savings_rates: shape.as_ref().and_then(|s| s.cache_savings_rates),
            cost: db(row.get(13))?,
            request_unpriced: opt_u64(14)?.unwrap_or(0) > 0,
            provider_unpriced: false,
            api_provider: shape.as_ref().and_then(|s| s.api_provider.clone()),
            transport: shape.as_ref().and_then(|s| s.transport.clone()),
        });
    }
    flush(&mut attempts, request_operation, &mut visit)
}

/// One attempt of a request that reached no gateway, as the Antigravity app,
/// either kind of its session files or a Claude Code session tells of it.
pub(super) struct DirectAttempt<'a> {
    pub client: &'a str,
    pub source: &'a str,
    /// The time of its request.
    pub time: i64,
    /// Whether its request completed.
    pub completed: bool,
    /// Whether it is the last of its request.
    pub is_final: bool,
    pub provider: Option<String>,
    /// The provider of pi's a request of its sessions asked directly.
    pub api_provider: Option<&'a str>,
    pub status: Option<u16>,
    pub outcome: &'a str,
    pub error_code: Option<&'a str>,
    /// How long its first token took, where the totals take that for a sample.
    pub first_token: Option<u64>,
}

/// Every attempt of the requests in `min_time..=max_time` that reached no
/// gateway, in no order: those of `client`, or of both clients that have such
/// requests where none is named. A session's copy of a request a gateway
/// recorded counts with the gateway's and is not among them.
pub(super) fn scan_direct_attempts(
    c: &Connection,
    client: Option<&str>,
    min_time: i64,
    max_time: i64,
    mut visit: impl FnMut(DirectAttempt<'_>) -> Result<()>,
) -> Result<()> {
    use std::collections::btree_map::{BTreeMap, Entry};
    // One client is named thrice, so that the statement is the same for it.
    let clients = match client {
        None => ["antigravity", "claude", "pi"],
        Some(client @ ("antigravity" | "claude" | "pi")) => [client; 3],
        Some(_) => return Ok(()),
    };
    // The first token is a sample where `metric_select` counts it one. No
    // order is asked for: with one, the view of both attempt tables is read
    // in whole rather than by the requests of the range.
    let mut stmt = db(c.prepare_cached(
        "SELECT usage_label(r.client),usage_label(r.source),r.time,r.completed,a.ordinal=r.last,
         usage_value(p.value),a.status,a.shape,
         CASE WHEN a.ordinal=r.last AND r.source=usage_label('antigravity') AND a.stream AND a.operation=0 THEN a.first_token END
         FROM v12_records r
         JOIN v12_all_attempts a ON a.owner=r.rid
         LEFT JOIN v12_dictionary p ON p.id=a.provider
         WHERE r.effective=1 AND r.time>=?1 AND r.time<=?2
         AND r.client IN (usage_label(?3),usage_label(?4),usage_label(?5))
         AND r.source IN (usage_label('antigravity'),usage_label('claude'),usage_label('pi'))",
    ))?;
    // How an attempt ended, the error it gave and the way it went are kept
    // in its shape, which many attempts share.
    type Shape = (String, Option<String>, Option<String>, Option<String>);
    let mut shapes: BTreeMap<i64, Shape> = BTreeMap::new();
    let mut rows = db(stmt.query(params![
        min_time, max_time, clients[0], clients[1], clients[2]
    ]))?;
    while let Some(row) = db(rows.next())? {
        let shape: i64 = db(row.get(7))?;
        let (outcome, error_code, transport, api_provider) = match shapes.entry(shape) {
            Entry::Occupied(read) => read.into_mut(),
            Entry::Vacant(unread) => {
                let value = dictionary(c, shape)?;
                let text = |key: &str| value[key].as_str().map(str::to_owned);
                unread.insert((
                    text("outcome").unwrap_or_default(),
                    text("errorCode"),
                    text("transport"),
                    text("apiProvider"),
                ))
            }
        };
        let client: String = db(row.get(0))?;
        let source: String = db(row.get(1))?;
        // Of pi's, only what went to a provider directly reached no gateway.
        if source == "pi" && transport.as_deref() != Some(super::pi_sessions::DIRECT) {
            continue;
        }
        visit(DirectAttempt {
            client: &client,
            source: &source,
            time: db(row.get(2))?,
            completed: db(row.get(3))?,
            is_final: db(row.get(4))?,
            provider: db(row.get(5))?,
            api_provider: api_provider.as_deref(),
            status: db(row.get(6))?,
            outcome,
            error_code: error_code.as_deref(),
            first_token: db(row.get(8))?,
        })?;
    }
    Ok(())
}

pub(super) fn dictionary_blob(v: &Value) -> Result<Vec<u8>> {
    let payload = wire::encode_v13(v);
    if payload.len() > LIMIT {
        return Err(failure("用量共享元数据超过安全上限"));
    }
    let mut bytes = Sha256::digest(&payload).to_vec();
    bytes.extend(payload);
    Ok(bytes)
}
fn intern(c: &Connection, v: &Value) -> Result<i64> {
    let bytes = dictionary_blob(v)?;
    intern_blob(c, "v12_dictionary", "value", &bytes)
}
fn intern_blob(c: &Connection, table: &str, column: &str, bytes: &[u8]) -> Result<i64> {
    if let Some(id) = db(db(c.prepare_cached(&format!(
        "SELECT id FROM {table} WHERE usage_hint({column})=usage_hint(?1) AND {column}=?1"
    )))?
    .query_row([bytes], |row| row.get(0))
    .optional())?
    {
        return Ok(id);
    }
    db(
        db(c.prepare_cached(&format!("INSERT INTO {table}({column}) VALUES(?1)")))?
            .execute([bytes]),
    )?;
    Ok(c.last_insert_rowid())
}

fn dictionary(c: &Connection, id: i64) -> Result<Value> {
    let bytes: Vec<u8> = db(
        db(c.prepare_cached("SELECT value FROM v12_dictionary WHERE id=?1"))?
            .query_row([id], |r| r.get(0)),
    )?;
    shared_value(&bytes).ok_or_else(|| failure("用量共享元数据损坏"))
}
pub(super) fn shared_value(bytes: &[u8]) -> Option<Value> {
    if bytes.len() < 32 || bytes.len() > LIMIT + 32 {
        return None;
    }
    wire::decode(&bytes[32..])
}
/// The models a client asked the gateway for since `since`, with how many
/// requests named each, most requested first. The indexed model column holds
/// the pricing model, which a model mapping changes; the requested one is kept
/// in the attempt's shape, so this reads the final attempt of each request.
pub(super) fn requested_models(
    c: &Connection,
    client: &str,
    since: i64,
    limit: usize,
) -> Result<Vec<(String, u64)>> {
    let mut stmt = db(c.prepare(
        "SELECT d.value,count(*) FROM v12_records r
         JOIN v12_attempt_rows a ON a.owner=r.rid AND a.ordinal=r.last
         JOIN v12_dictionary d ON d.id=a.shape
         WHERE r.time>?2 AND r.client=usage_label(?1) AND r.source=0 AND r.effective=1
         GROUP BY a.shape",
    ))?;
    let rows = db(stmt.query_map(params![client, since], |row| {
        Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, u64>(1)?))
    }))?;
    let mut counts = std::collections::BTreeMap::<String, u64>::new();
    for row in rows {
        let (shape, count) = db(row)?;
        let shape = shared_value(&shape).ok_or_else(|| failure("用量记录无法读取"))?;
        if let Some(model) = shape["requestedModel"].as_str().filter(|m| !m.is_empty()) {
            *counts.entry(model.to_owned()).or_default() += count;
        }
    }
    let mut models: Vec<_> = counts.into_iter().collect();
    models.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    models.truncate(limit);
    Ok(models)
}
fn intern_text(c: &Connection, v: Option<&str>) -> Result<Option<i64>> {
    v.map(|v| intern(c, &json!(v))).transpose()
}

fn create_tables(c: &Connection) -> Result<()> {
    db(c.execute_batch("CREATE TABLE v12_dictionary(id INTEGER PRIMARY KEY,value BLOB NOT NULL);
      CREATE INDEX v12_dictionary_hint ON v12_dictionary(usage_hint(value));
      CREATE TABLE v12_templates(id INTEGER PRIMARY KEY,body BLOB NOT NULL);
      CREATE INDEX v12_templates_hint ON v12_templates(usage_hint(body));
      CREATE TABLE v12_diagnostics(id INTEGER PRIMARY KEY,body BLOB NOT NULL,templates TEXT NOT NULL);
      CREATE TABLE v12_archives(rid INTEGER PRIMARY KEY,body BLOB NOT NULL);
      CREATE TABLE v12_dead_diagnostics(block INTEGER NOT NULL,slot INTEGER NOT NULL,PRIMARY KEY(block,slot)) WITHOUT ROWID;
      CREATE TABLE v12_record_states(id INTEGER PRIMARY KEY,started INTEGER NOT NULL,finished INTEGER,completed INTEGER NOT NULL,last INTEGER NOT NULL,archived INTEGER NOT NULL,original INTEGER NOT NULL,compaction INTEGER NOT NULL,ended INTEGER NOT NULL);
      CREATE UNIQUE INDEX v12_record_state_values ON v12_record_states(started,finished,completed,last,archived,original,compaction,ended);
      CREATE TABLE v12_rows(rid INTEGER PRIMARY KEY,key BLOB NOT NULL,client BLOB NOT NULL,source BLOB NOT NULL,time INTEGER NOT NULL,response BLOB,signature INTEGER,effective INTEGER NOT NULL,duplicate INTEGER,archived_duplicate TEXT,sequence INTEGER NOT NULL,shape INTEGER NOT NULL,body BLOB NOT NULL,session BLOB,state INTEGER NOT NULL,entry BLOB);
      CREATE INDEX v12_key_hint ON v12_rows(usage_hint(key));
      CREATE INDEX v12_time ON v12_rows(time);
      CREATE INDEX v12_response ON v12_rows(usage_hint(response)) WHERE response IS NOT NULL;
      CREATE INDEX v12_signature ON v12_rows(signature,source) WHERE signature IS NOT NULL;
      CREATE INDEX v12_duplicate ON v12_rows(duplicate) WHERE duplicate IS NOT NULL;
      CREATE INDEX v12_archived_duplicate ON v12_rows(archived_duplicate,time) WHERE archived_duplicate IS NOT NULL;
      CREATE INDEX IF NOT EXISTS v12_effective_time ON v12_rows(effective,time);
      CREATE INDEX IF NOT EXISTS v12_effective_client_time ON v12_rows(effective,client,time);
      CREATE INDEX IF NOT EXISTS v12_source_non_effective ON v12_rows(source,effective) WHERE effective IN (0,2);"))?;
    db(c.execute_batch("CREATE TABLE v12_measures(id INTEGER PRIMARY KEY,hint INTEGER NOT NULL,
      inclusive_input INTEGER,input INTEGER,output INTEGER,cache_read INTEGER,cache_write INTEGER,cache_write_5m INTEGER,cache_write_1h INTEGER,image_input INTEGER,image_output INTEGER,audio_input INTEGER,audio_output INTEGER,
      cost TEXT,unpriced INTEGER NOT NULL,duration INTEGER NOT NULL,repeat_count INTEGER NOT NULL);
      CREATE INDEX v12_measure_hint ON v12_measures(hint);
      CREATE TABLE v12_dimensions(shape INTEGER PRIMARY KEY,provider INTEGER,model INTEGER,status INTEGER,stream INTEGER NOT NULL,operation INTEGER NOT NULL);"))?;
    for (table, view) in [
        ("v12_attempt_rows", "v12_attempts"),
        ("v12_session_rows", "v12_sessions"),
    ] {
        db(c.execute_batch(&format!("CREATE TABLE {table}(owner INTEGER NOT NULL,ordinal INTEGER NOT NULL,shape INTEGER NOT NULL,body BLOB NOT NULL,measure INTEGER NOT NULL,first_token INTEGER,PRIMARY KEY(owner,ordinal)) WITHOUT ROWID;
          CREATE INDEX {table}_shape ON {table}(shape);
          CREATE VIEW {view} AS SELECT a.owner,a.ordinal,a.shape,a.body,m.inclusive_input,m.input,m.output,m.cache_read,m.cache_write,m.cache_write_5m,m.cache_write_1h,m.image_input,m.image_output,m.audio_input,m.audio_output,m.cost,m.unpriced,m.duration,a.first_token,m.repeat_count,d.provider,d.model,d.status,d.stream,d.operation FROM {table} a JOIN v12_measures m ON m.id=a.measure JOIN v12_dimensions d ON d.shape=a.shape;")))?;
    }
    db(c.execute_batch("CREATE TABLE v12_original(owner INTEGER NOT NULL,ordinal INTEGER NOT NULL,shape INTEGER,body BLOB,
      inclusive_input INTEGER,input INTEGER,output INTEGER,cache_read INTEGER,cache_write INTEGER,cache_write_5m INTEGER,cache_write_1h INTEGER,image_input INTEGER,image_output INTEGER,audio_input INTEGER,audio_output INTEGER,
      cost TEXT,unpriced INTEGER,duration INTEGER,first_token INTEGER,repeat_count INTEGER,provider INTEGER,model INTEGER,status INTEGER,stream INTEGER,operation INTEGER,mask INTEGER NOT NULL DEFAULT 0,metrics_changed INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(owner,ordinal)) WITHOUT ROWID;"))?;
    db(c.execute_batch("CREATE VIEW v12_all_attempts AS SELECT * FROM v12_attempts UNION ALL SELECT * FROM v12_sessions;"))?;
    for table in [
        "v12_rows",
        "v12_archives",
        "v12_attempt_rows",
        "v12_session_rows",
        "v12_original",
    ] {
        let columns = if matches!(table, "v12_rows" | "v12_archives") {
            "rid"
        } else {
            "owner,ordinal"
        };
        db(c.execute_batch(&format!("CREATE INDEX {table}_unpacked ON {table}({columns}) WHERE typeof(body)='blob' AND body<>x'00';")))?;
        db(c.execute_batch(&format!("CREATE TRIGGER {table}_diagnostic_delete AFTER DELETE ON {table} WHEN typeof(OLD.body)='integer' AND OLD.body>=2048 BEGIN INSERT OR IGNORE INTO v12_dead_diagnostics VALUES(OLD.body/2048,OLD.body%2048); END;
          CREATE TRIGGER {table}_diagnostic_update AFTER UPDATE OF body ON {table} WHEN typeof(OLD.body)='integer' AND OLD.body>=2048 AND OLD.body IS NOT NEW.body BEGIN INSERT OR IGNORE INTO v12_dead_diagnostics VALUES(OLD.body/2048,OLD.body%2048); END;")))?;
    }
    let columns = ATTEMPT_COLUMNS
        .iter()
        .enumerate()
        .map(|(i, n)| {
            if i < 2 {
                format!("a.{n}")
            } else {
                format!(
                    "CASE WHEN o.mask & {} <> 0 THEN o.{n} ELSE a.{n} END {n}",
                    1i64 << i
                )
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    db(c.execute_batch(&format!("CREATE VIEW v12_raw_attempts AS SELECT {columns} FROM v12_all_attempts a LEFT JOIN v12_original o ON a.owner=o.owner AND a.ordinal=o.ordinal;")))?;
    Ok(())
}

pub(super) fn initialize(c: &Connection) -> Result<()> {
    // A new database holds nothing written before the current shapes.
    db(c.execute("INSERT INTO metadata VALUES('storage_shapes','ready')", []))?;
    // Nor a rollup written before the shared ones.
    db(c.execute("INSERT INTO metadata VALUES('storage_daily','ready')", []))?;
    // Nor a Claude Code session read as earlier versions read them.
    db(c.execute(
        "INSERT INTO metadata VALUES('claude_timing_backfill_version',?1)",
        [CLAUDE_TIMING],
    ))?;
    // Nor a pi session.
    db(c.execute(
        "INSERT INTO metadata VALUES('pi_session_read_version',?1)",
        [PI_SESSIONS],
    ))?;
    create_tables(c)?;
    query::metrics_schema(c, "usage_daily_metrics")?;
    create_views(c)?;
    db(c.execute_batch("CREATE INDEX v12_daily_unpacked ON daily(id) WHERE json_extract(body,'$._usageArchive') IS NULL;
      INSERT INTO metadata VALUES('storage_v12','ready'),('record_sequence','0');
      PRAGMA user_version=17;"))
}
/// Version 13 kept the identifiers of a receipt and the cursors as text.
/// The same rows are written again with identifiers as keys and cursors
/// compressed; nothing else of the database changes.
pub(super) fn upgrade_v13(c: &Connection) -> Result<()> {
    db(c.execute_batch(
        "DROP INDEX receipt_response; DROP INDEX receipt_signature;
         ALTER TABLE receipts RENAME TO receipts_v13;
         ALTER TABLE cursors RENAME TO cursors_v13;",
    ))?;
    super::store::common_schema(c)?;
    db(c.execute_batch(
        "INSERT INTO receipts(id,client,source,time,provider,response,signature,ended,effective,operation)
           SELECT usage_key(id),client,source,time,usage_key(provider),usage_key(response),usage_key(signature),ended,effective,operation FROM receipts_v13;
         INSERT INTO cursors(id,body) SELECT id,usage_compress(body) FROM cursors_v13;
         DROP TABLE receipts_v13; DROP TABLE cursors_v13;
         PRAGMA user_version=14;",
    ))
}
/// Version 14 judged a request by its status alone: one the client gave up
/// counted as failed, and a failure that came with no status as nothing. The
/// view is made again with the judgment every source now gets, and each daily
/// rollup counts its successes and known outcomes by it. A Claude session
/// file says which messages ended and which API errors were written down,
/// neither of which version 14 kept, so the files that are left are read
/// again: the next generation invalidates their cursors, as a rebuild does.
pub(super) fn upgrade_v14(c: &Connection) -> Result<()> {
    db(c.execute_batch("DROP VIEW usage_metrics;"))?;
    create_metrics_view(c)?;
    super::store::rejudge_daily(c)?;
    // Every summary may read differently from here on.
    query::changed(c)?;
    db(c.execute_batch(
        "INSERT INTO metadata VALUES('source_generation_claude','1') ON CONFLICT(key) DO UPDATE SET value=cast(value AS INTEGER)+1;
         PRAGMA user_version=15;",
    ))
}
/// Version 15 knew three operations, and its `records` view named a request
/// by the code of one of them: a fetched page would read there as a model
/// request. The view is made again with the fourth; no row is written.
pub(super) fn upgrade_v15(c: &Connection) -> Result<()> {
    db(c.execute_batch(&format!(
        "DROP VIEW records; DROP VIEW v12_records; {} PRAGMA user_version=16;",
        record_views()
    )))
}
/// Version 16 knew four operations: an image, an embedding, a page read out
/// of a document, audio written down or spoken, or a parsed document would
/// read in its `records` view as a model request. The view is made again
/// with every operation; no row is written.
pub(super) fn upgrade_v16(c: &Connection) -> Result<()> {
    db(c.execute_batch(&format!(
        "DROP VIEW records; DROP VIEW v12_records; {} PRAGMA user_version=17;",
        record_views()
    )))
}
/// How Claude Code session files are read: version 1 times a message from
/// its request to the last block of it and estimates its first token;
/// version 2 gives an API error the model of the answer before it, and a
/// rejection that consumed nothing its usage of zeros and so a price.
const CLAUDE_TIMING: &str = "2";
/// Whether the Claude Code sessions were read as this version reads them.
pub(super) fn claude_timing_current(c: &Connection) -> Result<bool> {
    db(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='claude_timing_backfill_version' AND value=?1)",
        [CLAUDE_TIMING],
        |row| row.get(0),
    ))
}
/// Earlier versions timed a Claude message by the first line of it and
/// estimated no first token, and gave an API error neither a model nor a
/// price. The files that are left are read again, once:
/// the next generation invalidates their cursors, as a rebuild does, and the
/// schema's number stays, so an earlier version still opens the database. A
/// record read again keeps the price it had where its usage is the same.
/// The API errors of files that are gone are mended once the files that
/// are left have been read (`Store::repair_claude_errors`).
pub(super) fn reread_claude_timing(c: &Connection) -> Result<()> {
    db(c.execute(
        "INSERT INTO metadata VALUES('source_generation_claude','1') ON CONFLICT(key) DO UPDATE SET value=cast(value AS INTEGER)+1",
        [],
    ))?;
    db(c.execute(
        "INSERT OR REPLACE INTO metadata VALUES('claude_timing_backfill_version',?1)",
        [CLAUDE_TIMING],
    ))?;
    db(c.execute(
        "INSERT OR REPLACE INTO metadata VALUES('claude_error_repair','1')",
        [],
    ))?;
    Ok(())
}
/// How pi's session files are read: version 1 tells the status and code of
/// a failure, a request the user stopped and a failure pi tried again, the
/// effort a request asked for and how long pi timed it.
const PI_SESSIONS: &str = "1";
/// Whether pi's sessions were read as this version reads them.
pub(super) fn pi_sessions_current(c: &Connection) -> Result<bool> {
    db(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='pi_session_read_version' AND value=?1)",
        [PI_SESSIONS],
        |row| row.get(0),
    ))
}
/// Earlier versions counted a request the user stopped and a failure pi
/// tried again as errors, and read neither the status of a failure nor the
/// effort asked. The files that are left are read again, once, as the
/// Claude Code sessions were (`reread_claude_timing`): a record read again
/// is updated where it is.
pub(super) fn reread_pi_sessions(c: &Connection) -> Result<()> {
    db(c.execute(
        "INSERT INTO metadata VALUES('source_generation_pi','1') ON CONFLICT(key) DO UPDATE SET value=cast(value AS INTEGER)+1",
        [],
    ))?;
    db(c.execute(
        "INSERT OR REPLACE INTO metadata VALUES('pi_session_read_version',?1)",
        [PI_SESSIONS],
    ))?;
    Ok(())
}
/// Whether `table` has a column for the gateway key a request came in with.
fn has_entry_column(c: &Connection, table: &str) -> Result<bool> {
    db(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name='entry')",
        [table],
        |row| row.get(0),
    ))
}
/// Whether a record, and the receipt that is left of it once it is archived,
/// have that column. A database written before a gateway had such keys lacks
/// both, at the same version: what it holds reads the same with and without.
pub(super) fn ensure_indexes(c: &Connection) -> Result<()> {
    db(c.execute_batch(
        "DROP INDEX IF EXISTS v12_client_effective_time;
         CREATE INDEX IF NOT EXISTS v12_effective_time ON v12_rows(effective,time);
         CREATE INDEX IF NOT EXISTS v12_effective_client_time ON v12_rows(effective,client,time);
         CREATE INDEX IF NOT EXISTS v12_source_non_effective ON v12_rows(source,effective) WHERE effective IN (0,2);",
    ))
}

pub(super) fn has_entry_columns(c: &Connection) -> Result<bool> {
    Ok(has_entry_column(c, "v12_rows")? && has_entry_column(c, "receipts")?)
}
/// Adds the column where it is missing, which rewrites no row. After a
/// record's, the views that list a record's columns are made again; dropping
/// a view drops its triggers with it.
pub(super) fn add_entry_columns(c: &Connection) -> Result<()> {
    if !has_entry_column(c, "v12_rows")? {
        db(c.execute_batch(&format!(
            "ALTER TABLE v12_rows ADD COLUMN entry BLOB; DROP VIEW records; DROP VIEW v12_records; {}",
            record_views()
        )))?;
    }
    if !has_entry_column(c, "receipts")? {
        db(c.execute_batch("ALTER TABLE receipts ADD COLUMN entry BLOB;"))?;
    }
    Ok(())
}

fn record_state(c: &Connection, values: &[rusqlite::types::Value]) -> Result<i64> {
    const FIELDS: &str = "started,finished,completed,last,archived,original,compaction,ended";
    if let Some(id) = db(db(c.prepare_cached(&format!(
        "SELECT id FROM v12_record_states WHERE ({FIELDS}) IS (?1,?2,?3,?4,?5,?6,?7,?8)"
    )))?
    .query_row(rusqlite::params_from_iter(values), |r| r.get(0))
    .optional())?
    {
        return Ok(id);
    }
    db(db(c.prepare_cached("INSERT INTO v12_record_states(started,finished,completed,last,archived,original,compaction,ended) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)"))?
        .execute(rusqlite::params_from_iter(values)))?;
    Ok(c.last_insert_rowid())
}
fn identifier(value: Option<Vec<u8>>) -> Result<Option<String>> {
    value
        .map(|v| text(&v).ok_or_else(|| failure("用量关联标识无效")))
        .transpose()
}
fn measure(c: &Connection, a: &Attempt, n: &[Option<i64>]) -> Result<i64> {
    use rusqlite::types::Value as Sql;
    let mut values: Vec<Sql> = n
        .iter()
        .map(|n| n.map_or(Sql::Null, Sql::Integer))
        .collect();
    values.push(
        a.price
            .as_ref()
            .map_or(Sql::Null, |p| Sql::Text(p.cost.clone())),
    );
    for n in [a.unpriced_count(), a.duration_ms, a.repeat_count] {
        values.push(Sql::Integer(
            i64::try_from(n).map_err(|_| failure("用量计量超过安全范围"))?,
        ));
    }
    let fingerprint = hint(&wire::encode_v13(&json!([
        n,
        a.price.as_ref().map(|p| &p.cost),
        a.unpriced_count(),
        a.duration_ms,
        a.repeat_count
    ])));
    values.insert(0, Sql::Integer(fingerprint));
    const COLUMNS: &str = "inclusive_input,input,output,cache_read,cache_write,cache_write_5m,cache_write_1h,image_input,image_output,audio_input,audio_output,cost,unpriced,duration,repeat_count";
    // Hashes select candidates only. Compare every nullable field and the exact
    // decimal string before sharing a measurement; true zero remains distinct.
    let sql = format!("SELECT id FROM v12_measures WHERE hint=?1 AND ({COLUMNS}) IS (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)");
    if let Some(id) = db(db(c.prepare_cached(&sql))?
        .query_row(rusqlite::params_from_iter(&values), |r| r.get(0))
        .optional())?
    {
        return Ok(id);
    }
    db(db(c.prepare_cached(&format!("INSERT INTO v12_measures(hint,{COLUMNS}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)")))?.execute(rusqlite::params_from_iter(values)))?;
    Ok(c.last_insert_rowid())
}
fn save_attempt(
    c: &Connection,
    table: &str,
    owner: i64,
    ordinal: usize,
    a: &Attempt,
    r: &Record,
) -> Result<()> {
    let mut v = serde_json::to_value(a).map_err(json_error)?;
    let fields = v.as_object_mut().ok_or_else(|| failure("用量尝试无效"))?;
    fields.remove("tokens");
    fields.remove("durationMs");
    fields.remove("firstTokenMs");
    fields.remove("repeatCount");
    if a.id == r.id {
        fields.remove("id");
    }
    if a.started_at == r.started_at {
        fields.remove("startedAt");
    }
    if a.response_id == r.final_attempt().and_then(|v| v.response_id.clone()) {
        fields.remove("responseId");
    }
    if let Some(price) = fields.get_mut("price") {
        if let Some(price_obj) = price.as_object_mut() {
            price_obj.remove("cost");
        }
        if price.is_object() {
            super::bodies::detach_price_basis(c, price)?;
        }
    }
    let mut diagnostic = serde_json::Map::new();
    // Optional counters belong to the extensible diagnostic body. Do not extend
    // the v13 SQL measures or the fixed wire dictionaries.
    if let Some(reasoning) = a.tokens.reasoning {
        diagnostic.insert("reasoningTokens".into(), json!(reasoning));
    }
    if let Some(image_cached) = a.tokens.image_cache_read {
        diagnostic.insert("imageCacheReadTokens".into(), json!(image_cached));
    }
    for field in [
        "transfer",
        "end",
        "threadHash",
        "upstreamRequestHash",
        "routingDecision",
        "routingEvidence",
        "routingOutcome",
        "id",
        "startedAt",
        "responseId",
        "inclusiveInputTokens",
        "generationMs",
        "estimatedDurationMs",
        "estimatedFirstTokenMs",
        // A counter of its own in nearly every request: kept in the shape, it
        // gave each request a shape of its own.
        "rawInputTokens",
        // The counts of a response's server-side tools and the cost its
        // provider reports differ from request to request as well.
        "toolUse",
    ] {
        if let Some(value) = fields.remove(field) {
            diagnostic.insert(field.into(), value);
        }
    }
    let shape = intern(c, &v)?;
    let t = serde_json::to_value(&a.tokens).map_err(json_error)?;
    let n: Vec<Option<i64>> = TOKENS
        .iter()
        .map(|k| {
            t[*k]
                .as_u64()
                .map(|n| i64::try_from(n).map_err(|_| failure("用量计量超过安全范围")))
                .transpose()
        })
        .collect::<Result<_>>()?;
    let body = pack_diagnostic(c, Value::Object(diagnostic), r.started_at)?;
    let provider = intern_text(c, a.provider.as_deref())?;
    let model = intern_text(c, a.grouping_model())?;
    let operation = a.operation.code();
    if table == "v12_original" {
        db(c.execute(&format!("INSERT OR REPLACE INTO {table}({}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)", ATTEMPT_COLUMNS.join(",")),params![owner,ordinal as i64,shape,body,n[0],n[1],n[2],n[3],n[4],n[5],n[6],n[7],n[8],n[9],n[10],a.price.as_ref().map(|p|p.cost.as_str()),a.unpriced_count(),a.duration_ms,a.first_token_ms,a.repeat_count,provider,model,a.status,a.stream,operation]))?;
    } else {
        db(
            db(c.prepare_cached("INSERT OR IGNORE INTO v12_dimensions VALUES(?1,?2,?3,?4,?5,?6)"))?
                .execute(params![
                    shape, provider, model, a.status, a.stream, operation
                ]),
        )?;
        let measure = measure(c, a, &n)?;
        let table = if table == "v12_sessions" {
            "v12_session_rows"
        } else {
            "v12_attempt_rows"
        };
        db(db(c.prepare_cached(&format!(
            "INSERT OR REPLACE INTO {table} VALUES(?1,?2,?3,?4,?5,?6)"
        )))?
        .execute(params![
            owner,
            ordinal as i64,
            shape,
            body,
            measure,
            a.first_token_ms
        ]))?;
    }
    Ok(())
}
pub(super) fn save(c: &Connection, r: &Record, effective: i64, sequence: i64) -> Result<i64> {
    let mut v = serde_json::to_value(r).map_err(json_error)?;
    let obj = v.as_object_mut().ok_or_else(|| failure("用量记录无效"))?;
    for k in [
        "id",
        "client",
        "source",
        "startedAt",
        "finishedAt",
        "attempts",
        "gatewayReported",
        "completed",
        "duplicateOf",
        "detailArchived",
        "sessionId",
        "entryKey",
    ] {
        obj.remove(k);
    }
    let mut diagnostic = serde_json::Map::new();
    if let Some(value) = obj
        .remove("failoverEvidence")
        .filter(|value| !value.is_null())
    {
        diagnostic.insert("failoverEvidence".into(), value);
    }
    let shape = intern(c, &v)?;
    let response = r
        .final_attempt()
        .and_then(|a| a.response_id.as_deref())
        .map(key);
    let sig = r.signature().map(|signature| hint(&key(&signature)));
    let session = r.session_id.as_deref().map(key);
    let entry = r.entry_key.as_deref().map(key);
    let previous = owner(c, &r.id)?;
    let time = r.event_time();
    let delta = |at: i64| {
        at.checked_sub(time)
            .ok_or_else(|| failure("用量时间超过安全范围"))
    };
    let ended = r
        .final_attempt()
        .map(|a| {
            a.started_at
                .saturating_add(a.duration_ms.min(i64::MAX as u64) as i64)
        })
        .unwrap_or(r.started_at);
    use rusqlite::types::Value as Sql;
    let state = record_state(
        c,
        &[
            Sql::Integer(delta(r.started_at)?),
            r.finished_at
                .map(delta)
                .transpose()?
                .map_or(Sql::Null, Sql::Integer),
            Sql::Integer(i64::from(r.completed)),
            Sql::Integer(r.attempts.len() as i64 - 1),
            Sql::Integer(i64::from(r.detail_archived)),
            Sql::Integer(i64::from(r.gateway_reported.is_some())),
            Sql::Integer(i64::from(
                r.final_attempt()
                    .is_some_and(|a| a.compaction_kind.is_some()),
            )),
            Sql::Integer(delta(ended)?),
        ],
    )?;
    db(c.execute("INSERT INTO v12_rows(key,client,source,time,response,signature,effective,sequence,shape,body,rid,session,state,entry) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) ON CONFLICT(rid) DO UPDATE SET client=excluded.client,source=excluded.source,time=excluded.time,response=excluded.response,signature=excluded.signature,effective=excluded.effective,shape=excluded.shape,body=excluded.body,session=excluded.session,state=excluded.state,entry=excluded.entry",params![key(&r.id),db(label(r.client.clone().into()))?,db(label(r.source.clone().into()))?,time,response,sig,effective,sequence,shape,pack_diagnostic(c,Value::Object(diagnostic),r.started_at)?,previous,session,state,entry]))?;
    let owner = previous.unwrap_or_else(|| c.last_insert_rowid());
    for table in ["v12_attempt_rows", "v12_session_rows", "v12_original"] {
        db(c.execute(&format!("DELETE FROM {table} WHERE owner=?1"), [owner]))?;
    }
    db(c.execute(
        "UPDATE v12_records SET duplicate=NULL,archived_duplicate=NULL WHERE rid=?1",
        [owner],
    ))?;
    if let Some(target) = &r.duplicate_of {
        let target_owner = self::owner(c, target)?;
        db(c.execute(
            "UPDATE v12_records SET duplicate=?2,archived_duplicate=?3 WHERE rid=?1",
            params![
                owner,
                target_owner,
                target_owner.is_none().then_some(target)
            ],
        ))?;
    }
    let table = if matches!(r.source.as_str(), "proxy" | "grok") {
        "v12_attempts"
    } else {
        "v12_sessions"
    };
    for (i, a) in r.attempts.iter().enumerate() {
        save_attempt(c, table, owner, i, a, r)?;
    }
    if let Some(a) = &r.gateway_reported {
        // Original metadata is necessary even when its accounting projection agrees.
        save_attempt(
            c,
            "v12_original",
            owner,
            r.attempts.len().saturating_sub(1),
            a,
            r,
        )?;
        sparse_original(c, table, owner, r.attempts.len().saturating_sub(1) as i64)?;
    }
    Ok(owner)
}
fn sparse_original(c: &Connection, table: &str, owner: i64, ordinal: i64) -> Result<()> {
    let values = |table: &str| -> Result<Vec<rusqlite::types::Value>> {
        db(c.query_row(
            &format!(
                "SELECT {} FROM {table} WHERE owner=?1 AND ordinal=?2",
                ATTEMPT_COLUMNS.join(",")
            ),
            params![owner, ordinal],
            |r| (0..25).map(|i| r.get(i)).collect(),
        ))
    };
    let base = values(table)?;
    let mut original = values("v12_original")?;
    let mut mask = 0i64;
    for i in 2..25 {
        if original[i] == base[i] {
            original[i] = rusqlite::types::Value::Null;
        } else {
            mask |= 1 << i;
        }
    }
    if mask == 0 {
        db(c.execute("DELETE FROM v12_original WHERE owner=?1", [owner]))?;
    } else {
        original.push(mask.into());
        original.push(i64::from(mask & !15 != 0).into());
        let setters = ATTEMPT_COLUMNS
            .iter()
            .enumerate()
            .skip(2)
            .map(|(i, n)| format!("{n}=?{}", i + 1))
            .collect::<Vec<_>>()
            .join(",");
        db(c.execute(&format!("UPDATE v12_original SET {setters},mask=?26,metrics_changed=?27 WHERE owner=?1 AND ordinal=?2"),rusqlite::params_from_iter(original)))?;
    }
    Ok(())
}
fn load_attempt_row(
    c: &Connection,
    row: &rusqlite::Row<'_>,
    r: &Value,
    dict: &mut std::collections::HashMap<i64, Value>,
) -> Result<Value> {
    let shape_id: i64 = db(row.get(2))?;
    let mut value = dictionary_cached(c, shape_id, dict)?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| failure("用量尝试无效"))?;
    let extra = unpack_diagnostic(
        c,
        db(row.get(3))?,
        r["startedAt"]
            .as_i64()
            .ok_or_else(|| failure("用量开始时间缺失"))?,
    )?;
    obj.extend(
        extra
            .as_object()
            .ok_or_else(|| failure("用量诊断无效"))?
            .clone(),
    );
    obj.entry("id").or_insert_with(|| r["id"].clone());
    obj.entry("startedAt")
        .or_insert_with(|| r["startedAt"].clone());
    obj.entry("responseId")
        .or_insert_with(|| r["responseId"].clone());
    let mut tokens = serde_json::Map::new();
    if let Some(reasoning) = obj.remove("reasoningTokens") {
        tokens.insert("reasoning".into(), reasoning);
    }
    if let Some(image_cached) = obj.remove("imageCacheReadTokens") {
        tokens.insert("imageCacheRead".into(), image_cached);
    }
    for (i, k) in TOKENS.iter().enumerate() {
        tokens.insert((*k).into(), json!(db(row.get::<_, Option<u64>>(4 + i))?));
    }
    if r["source"].as_str() == Some("antigravity") {
        if let Some(inp) = tokens.get("input").and_then(Value::as_u64) {
            let cr = match tokens.get("cacheRead").and_then(Value::as_u64) {
                Some(cr) => cr,
                None => {
                    tokens.insert("cacheRead".into(), json!(0u64));
                    0
                }
            };
            let cw = tokens
                .get("cacheWrite")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if tokens.get("inclusiveInput").is_none_or(Value::is_null) {
                tokens.insert(
                    "inclusiveInput".into(),
                    json!(inp.saturating_add(cr).saturating_add(cw)),
                );
            }
        }
    }
    obj.insert("tokens".into(), Value::Object(tokens));
    let cost: Option<String> = db(row.get(15))?;
    if let Some(price) = obj.get_mut("price") {
        if let Some(price_obj) = price.as_object_mut() {
            price_obj.insert(
                "cost".into(),
                json!(cost.ok_or_else(|| failure("用量价格缺失"))?),
            );
        }
        if price.is_object() {
            super::bodies::attach_price_basis(c, price)?;
        }
    }
    obj.insert("durationMs".into(), json!(db(row.get::<_, u64>(17))?));
    obj.insert(
        "firstTokenMs".into(),
        json!(db(row.get::<_, Option<u64>>(18))?),
    );
    obj.insert("repeatCount".into(), json!(db(row.get::<_, u64>(19))?));
    Ok(value)
}
fn dictionary_cached(
    c: &Connection,
    id: i64,
    cache: &mut std::collections::HashMap<i64, Value>,
) -> Result<Value> {
    if let Some(value) = cache.get(&id) {
        return Ok(value.clone());
    }
    let value = dictionary(c, id)?;
    cache.insert(id, value.clone());
    Ok(value)
}
fn load_attempt(
    c: &Connection,
    table: &str,
    owner: i64,
    ordinal: i64,
    r: &Value,
    dict: &mut std::collections::HashMap<i64, Value>,
) -> Result<Value> {
    let mut stmt = db(c.prepare_cached(&format!(
        "SELECT * FROM {table} WHERE owner=?1 AND ordinal=?2"
    )))?;
    let mut rows = db(stmt.query(params![owner, ordinal]))?;
    let row = db(rows.next())?.ok_or_else(|| failure("用量尝试缺失"))?;
    load_attempt_row(c, row, r, dict)
}
fn build_record_shell(
    c: &Connection,
    row: &rusqlite::Row<'_>,
    dup_target: Option<&[u8]>,
    dict: &mut std::collections::HashMap<i64, Value>,
) -> Result<(Value, String, i64, bool)> {
    let mut r = dictionary_cached(c, db(row.get(15))?, dict)?;
    let obj = r.as_object_mut().ok_or_else(|| failure("用量记录无效"))?;
    let time: i64 = db(row.get(4))?;
    let absolute = |delta: i64| {
        time.checked_add(delta)
            .ok_or_else(|| failure("用量时间超过安全范围"))
    };
    let started = absolute(db(row.get(11))?)?;
    let extra = unpack_diagnostic(c, db(row.get(16))?, started)?;
    obj.extend(
        extra
            .as_object()
            .ok_or_else(|| failure("用量诊断无效"))?
            .clone(),
    );
    obj.insert(
        "id".into(),
        json!(text(&db(row.get::<_, Vec<u8>>(1))?).ok_or_else(|| failure("用量标识无效"))?),
    );
    obj.insert("client".into(), json!(label_text(db(row.get(2))?)?));
    let source = label_text(db(row.get(3))?)?;
    obj.insert("source".into(), json!(source));
    obj.insert("startedAt".into(), json!(started));
    obj.insert(
        "finishedAt".into(),
        json!(db(row.get::<_, Option<i64>>(12))?
            .map(absolute)
            .transpose()?),
    );
    obj.insert("completed".into(), json!(db(row.get::<_, bool>(13))?));
    obj.insert("detailArchived".into(), json!(db(row.get::<_, bool>(17))?));
    obj.insert("responseId".into(), json!(identifier(db(row.get(5))?)?));
    obj.insert("sessionId".into(), json!(identifier(db(row.get(21))?)?));
    // A record of the client's own key reads as it did before there were others.
    if let Some(entry) = identifier(db(row.get(22))?)? {
        obj.insert("entryKey".into(), json!(entry));
    }
    obj.insert(
        "duplicateOf".into(),
        json!(dup_target
            .map(|v| text(v).ok_or_else(|| failure("用量关联标识损坏")))
            .transpose()?),
    );
    let last: i64 = db(row.get(14))?;
    let original: bool = db(row.get(18))?;
    Ok((r, source, last, original))
}
pub(super) fn load(c: &Connection, owner: i64) -> Result<Value> {
    let mut dict = std::collections::HashMap::new();
    let mut stmt = db(c.prepare_cached(
        "SELECT r.*, coalesce(d.key,usage_key(r.archived_duplicate)) FROM v12_records r LEFT JOIN v12_rows d ON d.rid=r.duplicate WHERE r.rid=?1",
    ))?;
    let mut rows = db(stmt.query([owner]))?;
    let row = db(rows.next())?.ok_or_else(|| failure("用量记录不存在"))?;
    let target: Option<Vec<u8>> = db(row.get(23))?;
    let (mut r, source, last, original) = build_record_shell(c, row, target.as_deref(), &mut dict)?;
    let table = if matches!(source.as_str(), "proxy" | "grok") {
        "v12_attempts"
    } else {
        "v12_sessions"
    };
    let attempts = (0..=last)
        .map(|i| load_attempt(c, table, owner, i, &r, &mut dict))
        .collect::<Result<Vec<_>>>()?;
    if original {
        r["gatewayReported"] = load_attempt(c, "v12_raw_attempts", owner, last, &r, &mut dict)?;
    }
    r["attempts"] = json!(attempts);
    r.as_object_mut().unwrap().remove("responseId");
    Ok(r)
}
pub(super) fn load_record(c: &Connection, owner: i64) -> Result<Record> {
    serde_json::from_value(load(c, owner)?).map_err(json_error)
}
/// Batch-loads a page of records (e.g. `logs()`) in ~4 SQLite queries total
/// while sharing decoded dictionary shapes across the page.
pub(super) fn load_records_batch(c: &Connection, rids: &[i64]) -> Result<Vec<Record>> {
    if rids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = serde_json::to_string(rids).map_err(json_error)?;
    let mut dict = std::collections::HashMap::new();
    let mut shells: std::collections::HashMap<i64, (Value, String, i64, bool)> =
        std::collections::HashMap::with_capacity(rids.len());
    {
        let mut stmt = db(c.prepare_cached(
            "SELECT r.*, coalesce(d.key,usage_key(r.archived_duplicate))
             FROM v12_records r
             LEFT JOIN v12_rows d ON d.rid=r.duplicate
             WHERE r.rid IN (SELECT value FROM json_each(?1))",
        ))?;
        let mut rows = db(stmt.query([&ids_json]))?;
        while let Some(row) = db(rows.next())? {
            let rid: i64 = db(row.get(0))?;
            let target: Option<Vec<u8>> = db(row.get(23))?;
            let shell = build_record_shell(c, row, target.as_deref(), &mut dict)?;
            shells.insert(rid, shell);
        }
    }
    let mut attempts_by_owner: std::collections::HashMap<i64, Vec<(i64, Value)>> =
        std::collections::HashMap::with_capacity(rids.len());
    let mut proxy_ids = Vec::new();
    let mut session_ids = Vec::new();
    let mut original_ids = Vec::new();
    for &rid in rids {
        let Some((_, source, _, original)) = shells.get(&rid) else {
            return Err(failure("用量记录不存在"));
        };
        if matches!(source.as_str(), "proxy" | "grok") {
            proxy_ids.push(rid);
        } else {
            session_ids.push(rid);
        }
        if *original {
            original_ids.push(rid);
        }
    }
    for (table, group) in [("v12_attempts", &proxy_ids), ("v12_sessions", &session_ids)] {
        if group.is_empty() {
            continue;
        }
        let group_json = serde_json::to_string(group).map_err(json_error)?;
        let mut stmt = db(c.prepare_cached(&format!(
            "SELECT * FROM {table} WHERE owner IN (SELECT value FROM json_each(?1)) ORDER BY owner, ordinal"
        )))?;
        let mut rows = db(stmt.query([&group_json]))?;
        while let Some(row) = db(rows.next())? {
            let owner: i64 = db(row.get(0))?;
            let ordinal: i64 = db(row.get(1))?;
            let Some((shell, _, _, _)) = shells.get(&owner) else {
                continue;
            };
            let attempt = load_attempt_row(c, row, shell, &mut dict)?;
            attempts_by_owner
                .entry(owner)
                .or_default()
                .push((ordinal, attempt));
        }
    }
    let mut reported_by_owner: std::collections::HashMap<i64, Value> =
        std::collections::HashMap::with_capacity(original_ids.len());
    if !original_ids.is_empty() {
        let orig_json = serde_json::to_string(&original_ids).map_err(json_error)?;
        let mut stmt = db(c.prepare_cached(
            "SELECT * FROM v12_raw_attempts WHERE owner IN (SELECT value FROM json_each(?1))",
        ))?;
        let mut rows = db(stmt.query([&orig_json]))?;
        while let Some(row) = db(rows.next())? {
            let owner: i64 = db(row.get(0))?;
            let ordinal: i64 = db(row.get(1))?;
            let Some((shell, _, last, _)) = shells.get(&owner) else {
                continue;
            };
            if ordinal == *last {
                reported_by_owner.insert(owner, load_attempt_row(c, row, shell, &mut dict)?);
            }
        }
    }
    let mut out = Vec::with_capacity(rids.len());
    for &rid in rids {
        let (mut r, _, last, original) = shells
            .remove(&rid)
            .ok_or_else(|| failure("用量记录不存在"))?;
        let mut attempts_raw = attempts_by_owner.remove(&rid).unwrap_or_default();
        attempts_raw.sort_by_key(|(ord, _)| *ord);
        let expected_len = usize::try_from(last + 1).map_err(|_| failure("用量尝试缺失"))?;
        if attempts_raw.len() != expected_len
            || attempts_raw
                .iter()
                .enumerate()
                .any(|(i, (ord, _))| *ord != i as i64)
        {
            return Err(failure("用量尝试缺失"));
        }
        let attempts: Vec<Value> = attempts_raw.into_iter().map(|(_, v)| v).collect();
        if original {
            let reported = reported_by_owner
                .remove(&rid)
                .ok_or_else(|| failure("用量尝试缺失"))?;
            r["gatewayReported"] = reported;
        }
        r["attempts"] = json!(attempts);
        r.as_object_mut().unwrap().remove("responseId");
        out.push(serde_json::from_value(r).map_err(json_error)?);
    }
    Ok(out)
}
pub(super) fn owner(c: &Connection, id: &str) -> Result<Option<i64>> {
    db(c.query_row(
        "SELECT rid FROM v12_records WHERE usage_hint(key)=usage_hint(?1) AND key=?1",
        [key(id)],
        |r| r.get(0),
    )
    .optional())
}

fn metric_select(table: &str, kind: i64) -> String {
    let generation = "CASE WHEN r.source=usage_label('antigravity') THEN usage_generation_ms(a.body,0) ELSE duration-first_token END";
    let cache_read = "CASE WHEN r.source=usage_label('antigravity') AND input IS NOT NULL THEN coalesce(cache_read,0) ELSE cache_read END";
    let cache_input = "CASE WHEN r.source=usage_label('antigravity') AND input IS NOT NULL THEN coalesce(inclusive_input,input+coalesce(cache_read,0)+coalesce(cache_write,0)) ELSE coalesce(inclusive_input,input+cache_read+cache_write) END";
    format!("SELECT {kind} kind,a.owner,ordinal,usage_value(p.value) provider,usage_value(m.value) model,
      CASE WHEN ordinal=r.last THEN 1 ELSE 0 END requests,repeat_count attempts,
      CASE WHEN ordinal=r.last AND usage_verdict(r.source,status,shape_value.value,r.completed)=1 THEN 1 ELSE 0 END success,
      CASE WHEN ordinal=r.last AND usage_verdict(r.source,status,shape_value.value,r.completed) IS NOT NULL THEN 1 ELSE 0 END status_known,
      CASE WHEN ordinal=r.last AND r.source<>0 THEN 1 ELSE 0 END sessions,
      input,output,cache_read,cache_write,cache_write_5m,cache_write_1h,image_input,image_output,audio_input,audio_output,
      coalesce(cost,'0') cost,unpriced,
      CASE WHEN ordinal=r.last THEN duration ELSE 0 END duration_ms,
      0 measured_outputs,
      CASE WHEN ordinal=r.last THEN max(coalesce({generation},0),0) ELSE 0 END generation_ms,
      CASE WHEN ordinal=r.last AND (r.source=0 OR r.source=usage_label('antigravity')) AND stream AND operation=0 THEN coalesce(first_token,0) ELSE 0 END first_token_sum_ms,
      CASE WHEN ordinal=r.last AND (r.source=0 OR r.source=usage_label('antigravity')) AND stream AND operation=0 AND first_token IS NOT NULL THEN 1 ELSE 0 END first_token_samples,
      CASE WHEN ({cache_read}) IS NOT NULL AND ({cache_read})<=({cache_input}) THEN ({cache_read}) ELSE 0 END cache_read_eligible,
      CASE WHEN ({cache_read}) IS NOT NULL AND ({cache_read})<=({cache_input}) THEN ({cache_input}) ELSE 0 END cache_input_eligible
      FROM {table} a JOIN v12_records r ON r.rid=a.owner LEFT JOIN v12_dictionary p ON p.id=a.provider LEFT JOIN v12_dictionary m ON m.id=a.model LEFT JOIN v12_dictionary shape_value ON shape_value.id=a.shape")
}
/// The two views that list every column of a record, and the triggers of the
/// first. A new database is given this text, and so is one whose records gain
/// a column, so the two never differ. `load` reads the first by position:
/// a new column goes last.
fn record_views() -> String {
    let operation = Operation::sql_name("dim.operation", None);
    format!("CREATE VIEW v12_records AS SELECT r.rid,r.key,r.client,r.source,r.time,r.response,r.signature,r.effective,r.duplicate,r.archived_duplicate,r.sequence,s.started,s.finished,s.completed,s.last,r.shape,r.body,s.archived,s.original,s.compaction,s.ended,r.session,r.entry FROM v12_rows r JOIN v12_record_states s ON s.id=r.state;
      CREATE TRIGGER v12_record_update INSTEAD OF UPDATE OF body,effective,duplicate,archived_duplicate ON v12_records BEGIN UPDATE v12_rows SET body=NEW.body,effective=NEW.effective,duplicate=NEW.duplicate,archived_duplicate=NEW.archived_duplicate WHERE rid=OLD.rid; END;
      CREATE TRIGGER v12_record_delete INSTEAD OF DELETE ON v12_records BEGIN DELETE FROM v12_rows WHERE rid=OLD.rid; END;
      CREATE VIEW records AS SELECT usage_text(r.key) id,r.rid,r.client client_code,r.source source_code,usage_label(r.client) client,usage_label(r.source) source,r.time,usage_value(p.value) provider,usage_value(m.value) model,dim.status status,usage_text(r.response) response,usage_signature(r.client,s.value,measure.input,measure.output,measure.cache_read,measure.cache_write,dim.operation) signature,r.effective,r.duplicate,r.archived_duplicate,r.time+r.ended ended,coalesce(usage_text(d.key),r.archived_duplicate) duplicate_of,r.sequence local_sequence,
      json_object('_usageRow',r.rid,'attempts',json_array(json_object('operation',{operation},'compactionKind',CASE WHEN r.compaction THEN 'legacy' ELSE NULL END,'price',CASE WHEN measure.cost IS NULL THEN NULL ELSE json('{{}}') END)), 'gatewayReported',CASE WHEN r.original THEN json('{{}}') ELSE NULL END,'mergedSources',CASE WHEN EXISTS(SELECT 1 FROM v12_rows child WHERE child.duplicate=r.rid) THEN json('[\"session\"]') ELSE json('[]') END) body,r.entry
      FROM v12_records r LEFT JOIN v12_attempt_rows a ON a.owner=r.rid AND a.ordinal=r.last LEFT JOIN v12_session_rows b ON b.owner=r.rid AND b.ordinal=r.last LEFT JOIN v12_dimensions dim ON dim.shape=coalesce(a.shape,b.shape) LEFT JOIN v12_measures measure ON measure.id=coalesce(a.measure,b.measure) LEFT JOIN v12_dictionary p ON p.id=dim.provider LEFT JOIN v12_dictionary m ON m.id=dim.model LEFT JOIN v12_dictionary s ON s.id=coalesce(a.shape,b.shape) LEFT JOIN v12_rows d ON d.rid=r.duplicate;")
}
/// The view every summary reads: a row for each attempt that is kept, and the
/// rows the daily rollups project. A new database is given this text, and so
/// is one that judged a request's outcome as an earlier version did.
fn create_metrics_view(c: &Connection) -> Result<()> {
    db(c.execute_batch(&format!(
        "CREATE VIEW usage_metrics AS {};",
        metric_parts().join(" UNION ALL ")
    )))
}
/// The parts of `usage_metrics`, as it joins them. Its owners are numbers in
/// the first three and text in the last, and SQLite makes such a view whole
/// before it looks a few owners up in it: a reader of a few reads each part.
pub(super) fn metric_parts() -> [String; 4] {
    [
        metric_select("v12_attempts", 0),
        metric_select("v12_sessions", 0),
        metric_select("v12_raw_attempts", 2)
            + " WHERE EXISTS(SELECT 1 FROM v12_original o WHERE o.owner=r.rid AND o.metrics_changed)",
        "SELECT * FROM usage_daily_metrics".into(),
    ]
}
/// Puts the `records` view back as a version that knew the operations of
/// codes below `known` made it, for a test that takes such a database over.
#[cfg(test)]
fn records_view_knowing(c: &Connection, known: i64) {
    let now = record_views();
    let then = Operation::ALL
        .iter()
        .filter(|op| op.code() >= known)
        .fold(now.clone(), |view, op| {
            view.replace(&format!(" WHEN {} THEN '{}'", op.code(), op.as_str()), "")
        });
    assert_ne!(then, now);
    c.execute_batch(&format!("DROP VIEW records; DROP VIEW v12_records; {then}"))
        .unwrap();
}
/// Version 15 named three operations.
#[cfg(test)]
pub(super) fn records_view_of_version_15(c: &Connection) {
    records_view_knowing(c, 3);
}
/// Version 16 named four.
#[cfg(test)]
pub(super) fn records_view_of_version_16(c: &Connection) {
    records_view_knowing(c, 4);
}
/// Puts the view back as versions 13 and 14 made it, for a test that takes
/// such a database over: it judged by the status alone, and by a function
/// that is no longer registered.
#[cfg(test)]
pub(super) fn metrics_view_of_version_14(c: &Connection) {
    let judged = "ordinal=r.last AND usage_verdict(r.source,status,shape_value.value,r.completed)";
    let now: String = c
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name='usage_metrics'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let then = now
        .replace(
            &format!("{judged}=1 THEN"),
            "ordinal=r.last AND ((status BETWEEN 200 AND 299 OR status=101) OR (r.source=usage_label('antigravity') AND usage_app_outcome(shape_value.value)=1)) AND r.completed THEN",
        )
        .replace(
            &format!("{judged} IS NOT NULL THEN"),
            "ordinal=r.last AND (status IS NOT NULL OR (r.source=usage_label('antigravity') AND usage_app_outcome(shape_value.value) IS NOT NULL)) THEN",
        );
    assert_eq!(then.matches("usage_app_outcome").count(), 6);
    assert!(!then.contains("usage_verdict"));
    c.execute_batch(&format!("DROP VIEW usage_metrics; {then};"))
        .unwrap();
}
fn create_views(c: &Connection) -> Result<()> {
    db(c.execute_batch(&record_views()))?;
    create_metrics_view(c)?;
    for column in ["provider", "model", "operation"] {
        db(c.execute_batch(&format!(
            "CREATE INDEX v12_dimensions_{column} ON v12_dimensions({column});"
        )))?;
    }
    Ok(())
}
pub(super) fn register_values(c: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    db(c.create_scalar_function(
        "usage_generation_ms",
        2,
        FunctionFlags::SQLITE_UTF8,
        |ctx| {
            // The borrowed handle stays on this SQLite callback's thread and
            // only reads the existing bounded diagnostic storage.
            let c = unsafe { ctx.get_connection()? };
            // SQLite auxiliary data belongs to this statement; the constant second
            // argument keeps its bounded cache alive across rows, never across snapshots.
            let cache = ctx.get_or_create_aux(1, |_| {
                Ok::<_, rusqlite::Error>(parking_lot::Mutex::new(diagnostics::ScanCache::default()))
            })?;
            let mut cache = cache.lock();
            diagnostic_u64(&c, ctx.get(0)?, &mut cache, "generationMs")
                .map(|value| value.filter(|ms| *ms > 50))
                .map_err(|_| rusqlite::Error::InvalidQuery)
        },
    ))?;
    // What `verdict` says of a request, from a record's source, its last
    // attempt's status and shape, and whether it completed: 1 for a success,
    // 0 for an error and NULL for neither. SQL and a record judge alike.
    // A shape is kept once for all the attempts alike in it and begins with
    // its own digest, so the outcome it holds is read once for each shape
    // rather than once for each row a summary reads.
    let outcomes = parking_lot::Mutex::new(std::collections::HashMap::<[u8; 32], Box<str>>::new());
    db(c.create_scalar_function(
        "usage_verdict",
        4,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            let source = label_text(ctx.get(0)?).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let status = ctx
                .get::<Option<i64>>(1)?
                .and_then(|status| u16::try_from(status).ok());
            let completed = ctx.get::<Option<bool>>(3)?.unwrap_or(false);
            let mut outcomes = outcomes.lock();
            let outcome: &str = match ctx.get_raw(2) {
                rusqlite::types::ValueRef::Blob(bytes) => match bytes.first_chunk::<32>() {
                    Some(digest) => {
                        if !outcomes.contains_key(digest) {
                            if outcomes.len() >= 4096 {
                                outcomes.clear();
                            }
                            let outcome = shared_value(bytes)
                                .and_then(|shape| shape["outcome"].as_str().map(Box::from))
                                .unwrap_or_default();
                            outcomes.insert(*digest, outcome);
                        }
                        &outcomes[digest]
                    }
                    None => "",
                },
                _ => "",
            };
            Ok(verdict(&source, status, outcome, completed).map(i64::from))
        },
    ))?;
    let values =
        parking_lot::Mutex::new(std::collections::HashMap::<[u8; 32], Option<Box<str>>>::new());
    db(c.create_scalar_function(
        "usage_value",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            let Some(bytes) = ctx.get_raw(0).as_blob_or_null()? else {
                return Ok(None::<String>);
            };
            let Some(digest) = bytes.first_chunk::<32>() else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            let mut values = values.lock();
            if !values.contains_key(digest) {
                if values.len() >= 4096 {
                    values.clear();
                }
                if bytes.len() > LIMIT + 32 {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                let decoded = if let Some(s) = wire::decode_str(&bytes[32..]) {
                    Some(s)
                } else if shared_value(bytes).is_some() {
                    None
                } else {
                    return Err(rusqlite::Error::InvalidQuery);
                };
                values.insert(*digest, decoded);
            }
            Ok(values[digest].as_deref().map(str::to_owned))
        },
    ))
}
fn has_room(c: &Connection) -> Result<bool> {
    super::maintenance::has_room(c, 2)
}
pub(super) fn record(c: &Connection, id: &str) -> Result<Option<Record>> {
    owner(c, id)?.map(|id| load_record(c, id)).transpose()
}
pub(super) fn update(c: &Connection, r: &Record) -> Result<()> {
    let (effective, seq): (i64, i64) = db(c.query_row(
        "SELECT effective,sequence FROM v12_records WHERE usage_hint(key)=usage_hint(?1) AND key=?1",
        [key(&r.id)],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ))?;
    save(c, r, effective, seq).map(|_| ())
}
/// The records `seed` may be one with: of the client `platform`, or of the
/// client `also` too, where a request one client made reached another's
/// providers (`dedup::also`).
pub(super) fn candidates(
    c: &Connection,
    seed: &Record,
    platform: &str,
    also: Option<&str>,
) -> Result<Vec<Record>> {
    let response = seed
        .final_attempt()
        .and_then(|a| a.response_id.as_deref())
        .map(key);
    let [sig, alternate] = seed
        .correlation_signatures()
        .map(|s| s.map(|v| hint(&key(&v))));
    // A session can only match a gateway. Use that equality in the indexed
    // lookup: a long session often contains thousands of identical deltas.
    let sources = if seed.source == "proxy" {
        "source NOT IN (0,3)"
    } else {
        "source=0"
    };
    let mut s=db(c.prepare_cached(&format!("SELECT rid FROM v12_records WHERE usage_hint(key)=usage_hint(?1) AND key=?1 UNION SELECT rid FROM v12_records WHERE ?3 IS NOT NULL AND client IN (usage_label(?2),CASE WHEN ?9 IS NOT NULL THEN usage_label(?9) END) AND response IS NOT NULL AND usage_hint(response)=usage_hint(?3) AND response=?3 UNION SELECT rid FROM v12_records WHERE ?4 IS NOT NULL AND client IN (usage_label(?2),CASE WHEN ?9 IS NOT NULL THEN usage_label(?9) END) AND signature IN (?4,?8) AND {sources} AND source<>usage_label(?5) AND time BETWEEN ?6 AND ?7")))?;
    let rows = db(s.query_map(
        params![
            key(&seed.id),
            platform,
            response,
            sig,
            seed.source,
            seed.final_attempt()
                .map(|a| a.started_at.saturating_add(a.duration_ms as i64))
                .unwrap_or(seed.started_at)
                .saturating_sub(1_200_000 + 86_400_000),
            seed.final_attempt()
                .map(|a| a.started_at.saturating_add(a.duration_ms as i64))
                .unwrap_or(seed.started_at)
                .saturating_add(1_200_000),
            alternate,
            also
        ],
        |r| r.get::<_, i64>(0),
    ))?;
    rows.map(|r| serde_json::from_value(load(c, db(r)?)?).map_err(json_error))
        .collect()
}
pub(super) fn peers(c: &Connection, id: &str) -> Result<Vec<Record>> {
    let Some(owner) = owner(c, id)? else {
        return Ok(vec![]);
    };
    let mut s = db(c.prepare(
        "SELECT rid FROM v12_records WHERE duplicate=?1 AND source<>0 ORDER BY usage_text(key)",
    ))?;
    let rows = db(s.query_map([owner], |r| r.get::<_, i64>(0)))?;
    rows.map(|r| serde_json::from_value(load(c, db(r)?)?).map_err(json_error))
        .collect()
}
pub(super) fn set_state(c: &Connection, r: &Record, effective: i64) -> Result<()> {
    let sequence: i64 = db(c.query_row(
        "SELECT sequence FROM v12_records WHERE usage_hint(key)=usage_hint(?1) AND key=?1",
        [key(&r.id)],
        |r| r.get(0),
    ))?;
    save(c, r, effective, sequence).map(|_| ())
}
// archive_ids is a bounded, connection-local selection owned by Store::archive_batch.
pub(super) fn archive_selected(c: &Connection) -> Result<()> {
    db(c.execute(&format!("INSERT OR IGNORE INTO receipts(id,client,source,time,provider,response,signature,ended,effective,operation,entry)
      SELECT r.key,usage_label(r.client),usage_label(r.source),r.time,usage_key(usage_value(p.value)),r.response,
        usage_key(usage_signature(r.client,s.value,coalesce(a.input,b.input),coalesce(a.output,b.output),coalesce(a.cache_read,b.cache_read),coalesce(a.cache_write,b.cache_write),coalesce(a.operation,b.operation))),
        r.time+r.ended,r.effective,{},r.entry
      FROM v12_records r
      LEFT JOIN v12_attempts a ON a.owner=r.rid AND a.ordinal=r.last
      LEFT JOIN v12_sessions b ON b.owner=r.rid AND b.ordinal=r.last
      LEFT JOIN v12_dictionary p ON p.id=coalesce(a.provider,b.provider)
      LEFT JOIN v12_dictionary s ON s.id=coalesce(a.shape,b.shape)
      WHERE r.rid IN (SELECT rid FROM archive_ids)",
      Operation::sql_name("coalesce(a.operation,b.operation)", None)),[]))?;
    for table in ["v12_attempt_rows", "v12_session_rows", "v12_original"] {
        db(c.execute(
            &format!("DELETE FROM {table} WHERE owner IN (SELECT rid FROM archive_ids)"),
            [],
        ))?;
    }
    db(c.execute("UPDATE v12_records SET archived_duplicate=(SELECT usage_text(target.key) FROM v12_records target WHERE target.rid=v12_records.duplicate),duplicate=NULL WHERE duplicate IN (SELECT rid FROM archive_ids)",[]))?;
    let deleted = db(c.execute(
        "DELETE FROM v12_records WHERE rid IN (SELECT rid FROM archive_ids)",
        [],
    ))?;
    if deleted > 0 {
        db(c.execute_batch(
            "INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1');
             INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');",
        ))?;
    }
    Ok(())
}
pub(super) fn prune(c: &Connection) -> Result<()> {
    db(c.execute("DELETE FROM v12_archives WHERE rid NOT IN (SELECT json_extract(body,'$._usageArchive') FROM daily WHERE json_extract(body,'$._usageArchive') IS NOT NULL)",[]))?;
    diagnostics::prune(c)?;
    db(c.execute_batch("DELETE FROM v12_measures WHERE id NOT IN (SELECT measure FROM v12_attempt_rows UNION SELECT measure FROM v12_session_rows); DELETE FROM v12_dimensions WHERE shape NOT IN (SELECT shape FROM v12_attempt_rows UNION SELECT shape FROM v12_session_rows);"))?;
    db(c.execute_batch("DELETE FROM v12_dictionary WHERE id NOT IN (SELECT shape FROM v12_records UNION SELECT shape FROM v12_attempts UNION SELECT provider FROM v12_attempts WHERE provider IS NOT NULL UNION SELECT model FROM v12_attempts WHERE model IS NOT NULL UNION SELECT shape FROM v12_sessions UNION SELECT provider FROM v12_sessions WHERE provider IS NOT NULL UNION SELECT model FROM v12_sessions WHERE model IS NOT NULL UNION SELECT shape FROM v12_original WHERE shape IS NOT NULL UNION SELECT provider FROM v12_original WHERE provider IS NOT NULL UNION SELECT model FROM v12_original WHERE model IS NOT NULL);
      DELETE FROM v12_record_states WHERE id NOT IN (SELECT state FROM v12_rows); DELETE FROM v12_templates WHERE id NOT IN (SELECT usage_template(body) FROM v12_records WHERE usage_template(body) IS NOT NULL UNION SELECT usage_template(body) FROM v12_attempts WHERE usage_template(body) IS NOT NULL UNION SELECT usage_template(body) FROM v12_sessions WHERE usage_template(body) IS NOT NULL UNION SELECT usage_template(body) FROM v12_original WHERE usage_template(body) IS NOT NULL UNION SELECT usage_template(body) FROM v12_archives WHERE usage_template(body) IS NOT NULL UNION SELECT j.value FROM v12_diagnostics d,json_each(d.templates) j);"))?;
    super::bodies::prune_orphan_price_bases(c)?;
    Ok(())
}
pub(super) fn prune_dead_diagnostics(c: &Connection) -> Result<()> {
    diagnostics::prune(c)
}
pub(super) fn dead_diagnostics_pending(c: &Connection) -> Result<bool> {
    diagnostics::dead_pending(c)
}
pub(super) fn compact_diagnostics(c: &Connection) -> Result<bool> {
    diagnostics::compact(c).map(|n| n > 0)
}
pub(super) fn packing_pending(c: &Connection) -> Result<bool> {
    diagnostics::pending(c)
}
pub(super) fn reshape_pending(c: &Connection) -> Result<bool> {
    db(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM metadata WHERE key='storage_shapes')",
        [],
        |r| r.get(0),
    ))
}
/// Attempt shapes interned while `rawInputTokens` was part of them differ by
/// that counter alone. Each call moves the counter of at most `limit` attempts
/// out of the shape and into the attempt's own diagnostics, where it is kept
/// now; nothing else of a request is written, so it loads and counts exactly
/// as before. The shapes left without an attempt go with the next prune.
/// False once none is left.
pub(super) fn reshape_batch(c: &Connection, limit: usize) -> Result<bool> {
    if !reshape_pending(c)? {
        return Ok(false);
    }
    let tx = db(c.unchecked_transaction())?;
    // The attempts to convert are listed once for this connection. Nothing is
    // saved with such a shape any more, so the list only shrinks.
    let listed: bool = db(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='v12_legacy_attempts')",
        [],
        |r| r.get(0),
    ))?;
    if !listed {
        db(tx.execute_batch(
            "CREATE TEMP TABLE v12_legacy_shapes(id INTEGER PRIMARY KEY);
             CREATE TEMP TABLE v12_legacy_attempts(owner INTEGER NOT NULL,ordinal INTEGER NOT NULL,PRIMARY KEY(owner,ordinal)) WITHOUT ROWID;",
        ))?;
        {
            let mut read = db(tx.prepare("SELECT id,value FROM v12_dictionary"))?;
            let mut list = db(tx.prepare("INSERT INTO v12_legacy_shapes VALUES(?1)"))?;
            let mut rows = db(read.query([]))?;
            while let Some(row) = db(rows.next())? {
                let legacy = db(row.get_ref(1))?
                    .as_blob()
                    .ok()
                    .and_then(shared_value)
                    .is_some_and(|shape| shape.get("rawInputTokens").is_some());
                if legacy {
                    db(list.execute([db(row.get::<_, i64>(0))?]))?;
                }
            }
        }
        for table in ["v12_attempt_rows", "v12_session_rows", "v12_original"] {
            db(tx.execute(
                &format!("INSERT OR IGNORE INTO v12_legacy_attempts SELECT owner,ordinal FROM {table} WHERE shape IN (SELECT id FROM v12_legacy_shapes)"),
                [],
            ))?;
        }
        db(tx.execute_batch("DROP TABLE v12_legacy_shapes"))?;
    }
    let attempts: Vec<(i64, i64)> = {
        let mut stmt = db(tx.prepare(
            "SELECT owner,ordinal FROM v12_legacy_attempts ORDER BY owner,ordinal LIMIT ?1",
        ))?;
        let rows = db(stmt.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?))))?;
        db(rows.collect::<rusqlite::Result<_>>())?
    };
    for (owner, ordinal) in &attempts {
        move_raw_input(&tx, *owner, *ordinal)?;
        db(tx.execute(
            "DELETE FROM v12_legacy_attempts WHERE owner=?1 AND ordinal=?2",
            params![owner, ordinal],
        ))?;
    }
    if attempts.is_empty() {
        db(tx.execute_batch(
            "DROP TABLE v12_legacy_attempts; INSERT OR REPLACE INTO metadata VALUES('storage_shapes','ready');",
        ))?;
    } else {
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES('storage_repack','1')",
            [],
        ))?;
    }
    db(tx.commit())?;
    Ok(!attempts.is_empty())
}
/// Takes `rawInputTokens` out of a shape and puts it with the diagnostics it
/// is loaded together with. False where the shape did not hold it.
fn take_raw_input(shape: &mut Value, diagnostic: &mut Value) -> Result<bool> {
    let Some(raw) = shape
        .as_object_mut()
        .and_then(|shape| shape.remove("rawInputTokens"))
    else {
        return Ok(false);
    };
    diagnostic
        .as_object_mut()
        .ok_or_else(|| failure("用量诊断无效"))?
        .entry("rawInputTokens")
        .or_insert(raw);
    Ok(true)
}
/// Converts one attempt of a request and what the gateway reported for it.
/// The reported values are kept as their differences from the attempt, so
/// they are worked out as they load now and written against the attempt as
/// it is afterwards.
fn move_raw_input(c: &Connection, owner: i64, ordinal: i64) -> Result<()> {
    use rusqlite::types::Value as Sql;
    let Some(anchor) = db(c
        .query_row(
            "SELECT time+started FROM v12_records WHERE rid=?1",
            [owner],
            |r| r.get::<_, i64>(0),
        )
        .optional())?
    else {
        return Ok(());
    };
    let mut attempt = None;
    for table in ["v12_attempt_rows", "v12_session_rows"] {
        attempt = db(c
            .query_row(
                &format!("SELECT shape,body FROM {table} WHERE owner=?1 AND ordinal=?2"),
                params![owner, ordinal],
                |r| Ok((table, r.get::<_, i64>(0)?, r.get::<_, Sql>(1)?)),
            )
            .optional())?;
        if attempt.is_some() {
            break;
        }
    }
    let Some((table, shape_id, body)) = attempt else {
        return Ok(());
    };
    let mut shape = dictionary(c, shape_id)?;
    let mut diagnostic = unpack_diagnostic(c, body, anchor)?;
    let reported = db(c
        .query_row(
            "SELECT shape,body,mask FROM v12_original WHERE owner=?1 AND ordinal=?2",
            params![owner, ordinal],
            |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, Sql>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional())?
    .map(|(own_shape, own_body, mask)| -> Result<_> {
        let reported_shape = match own_shape.filter(|_| mask & 4 != 0) {
            Some(id) => dictionary(c, id)?,
            None => shape.clone(),
        };
        let reported_diagnostic = if mask & 8 != 0 {
            unpack_diagnostic(c, own_body.clone(), anchor)?
        } else {
            diagnostic.clone()
        };
        Ok((
            reported_shape,
            reported_diagnostic,
            own_shape,
            own_body,
            mask,
        ))
    })
    .transpose()?;
    let moved = take_raw_input(&mut shape, &mut diagnostic)?;
    if moved {
        let converted = intern(c, &shape)?;
        db(c.execute(
            "INSERT OR IGNORE INTO v12_dimensions SELECT ?1,provider,model,status,stream,operation FROM v12_dimensions WHERE shape=?2",
            params![converted, shape_id],
        ))?;
        db(c.execute(
            &format!("UPDATE {table} SET shape=?3,body=?4 WHERE owner=?1 AND ordinal=?2"),
            params![
                owner,
                ordinal,
                converted,
                pack_diagnostic(c, diagnostic.clone(), anchor)?
            ],
        ))?;
    }
    let Some((mut reported_shape, mut reported_diagnostic, own_shape, own_body, mask)) = reported
    else {
        return Ok(());
    };
    let taken = take_raw_input(&mut reported_shape, &mut reported_diagnostic)?;
    if !moved && !taken {
        return Ok(());
    }
    // What still differs from the attempt stays the original's own; what was
    // its own and did not change is left as stored.
    let own_shape = if reported_shape == shape {
        None
    } else if mask & 4 != 0 && !taken {
        own_shape
    } else {
        Some(intern(c, &reported_shape)?)
    };
    let own_body = if reported_diagnostic == diagnostic {
        None
    } else if mask & 8 != 0 && !taken {
        Some(own_body)
    } else {
        Some(pack_diagnostic(c, reported_diagnostic, anchor)?)
    };
    let mask = mask & !12
        | if own_shape.is_some() { 4 } else { 0 }
        | if own_body.is_some() { 8 } else { 0 };
    if mask == 0 {
        db(c.execute(
            "DELETE FROM v12_original WHERE owner=?1 AND ordinal=?2",
            params![owner, ordinal],
        ))?;
    } else {
        db(c.execute(
            "UPDATE v12_original SET shape=?3,body=?4,mask=?5 WHERE owner=?1 AND ordinal=?2",
            params![owner, ordinal, own_shape, own_body, mask],
        ))?;
    }
    Ok(())
}
pub(super) fn save_archive(c: &Connection, value: &Value) -> Result<i64> {
    let body = pack_diagnostic(c, value.clone(), 0)?;
    db(c.execute("INSERT INTO v12_archives(body) VALUES(?1)", [body]))?;
    Ok(c.last_insert_rowid())
}
pub(super) fn load_archive(c: &Connection, id: i64) -> Result<Value> {
    let body = db(
        c.query_row("SELECT body FROM v12_archives WHERE rid=?1", [id], |r| {
            r.get(0)
        }),
    )?;
    unpack_diagnostic(c, body, 0)
}
pub(super) fn encode_stage(r: &Record) -> Result<Vec<u8>> {
    pack(&serde_json::to_value(r).map_err(json_error)?)
}
pub(super) fn decode_stage(bytes: &[u8]) -> Result<Record> {
    serde_json::from_value(unpack(bytes)?).map_err(json_error)
}
pub(super) fn has_local_api_for_session(c: &Connection, session_id: &str) -> Result<bool> {
    if session_id.trim().is_empty() {
        return Ok(false);
    }
    let mut stmt = db(c.prepare_cached(
        "SELECT r.rid FROM v12_records r WHERE r.source=usage_label('antigravity') AND r.session=?1",
    ))?;
    let rids = db(stmt.query_map([key(session_id)], |r| r.get::<_, i64>(0)))?;
    for rid in db(rids.collect::<rusqlite::Result<Vec<_>>>())? {
        let loaded: Record = serde_json::from_value(load(c, rid)?).map_err(json_error)?;
        if loaded.attempts.iter().any(|a| a.transport == "local_api") {
            return Ok(true);
        }
    }
    Ok(false)
}
/// The row a Claude Code session wrote last before a time, within six hours
/// of it, and whether that row is one of a gateway record's. The range is
/// read off `v12_time` from its end, so the first row found is the nearest.
pub(super) const CLAUDE_ROUTE: &str = "SELECT duplicate IS NOT NULL OR archived_duplicate IS NOT NULL FROM v12_rows WHERE time BETWEEN ?1 AND ?2 AND source=usage_label('claude') AND session=?3 AND key<>?4 ORDER BY time DESC,rid DESC LIMIT 1";
/// What the gateway recorded of a client within the minute before a time,
/// but for what came in under an access key: a key is given to a client
/// elsewhere, whose sessions are not read here.
pub(super) const GATEWAY_BEFORE: &str =
    "SELECT rid FROM v12_rows WHERE time BETWEEN ?1 AND ?2 AND source=0 AND client=usage_label(?3) AND entry IS NULL";
/// Whether the request a Claude Code session made last before `at` went
/// through the gateway; `None` where it made none in the six hours before.
/// `id` is the row asking, which is not a request before itself.
pub(super) fn claude_route(
    c: &Connection,
    id: &str,
    session: &str,
    at: i64,
) -> Result<Option<bool>> {
    db(db(c.prepare_cached(CLAUDE_ROUTE))?
        .query_row(
            params![at.saturating_sub(6 * 3_600_000), at, key(session), key(id)],
            |row| row.get(0),
        )
        .optional())
}
/// Whether a request of `client` that the gateway recorded in the minute
/// before `at` ended in what counts as an error.
pub(super) fn gateway_failed_before(c: &Connection, client: &str, at: i64) -> Result<bool> {
    let rids = {
        let mut statement = db(c.prepare_cached(GATEWAY_BEFORE))?;
        let rows = db(statement
            .query_map(params![at.saturating_sub(60_000), at, client], |row| {
                row.get::<_, i64>(0)
            }))?;
        db(rows.collect::<rusqlite::Result<Vec<_>>>())?
    };
    for rid in rids {
        if load_record(c, rid)?.known_success() == Some(false) {
            return Ok(true);
        }
    }
    Ok(false)
}
/// The gateway's records of one attempt that came in with the handed-out key
/// `entry`.
pub(super) fn keyed_gateway_rows(c: &Connection, entry: &str) -> Result<Vec<i64>> {
    let mut s = db(c.prepare(
        "SELECT rid FROM v12_records WHERE source=usage_label('proxy') AND last=0 AND entry=?1 ORDER BY rid",
    ))?;
    let rows = db(s.query_map([key(entry)], |r| r.get(0)))?;
    db(rows.collect())
}
pub(super) fn remove_record(c: &Connection, id: &str) -> Result<()> {
    let Some(rid) = owner(c, id)? else {
        return Ok(());
    };
    for table in ["v12_attempt_rows", "v12_session_rows", "v12_original"] {
        db(c.execute(&format!("DELETE FROM {table} WHERE owner=?1"), [rid]))?;
    }
    db(c.execute(
        "UPDATE v12_records SET effective=1,duplicate=NULL,archived_duplicate=NULL WHERE duplicate=?1",
        [rid],
    ))?;
    db(c.execute("DELETE FROM v12_records WHERE rid=?1", [rid]))?;
    db(c.execute(
        "INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1')",
        [],
    ))?;
    Ok(())
}
pub(super) fn remove_source(c: &Connection, source: &str) -> Result<()> {
    for table in ["v12_attempt_rows", "v12_session_rows", "v12_original"] {
        db(c.execute(
            &format!(
                "DELETE FROM {table} WHERE owner IN (SELECT rid FROM v12_records WHERE source=usage_label(?1))"
            ),
            [source],
        ))?;
    }
    let deleted = db(c.execute(
        "DELETE FROM v12_records WHERE source=usage_label(?1)",
        [source],
    ))?;
    db(c.execute("UPDATE v12_records SET effective=1,duplicate=NULL,archived_duplicate=NULL WHERE duplicate IS NOT NULL AND duplicate NOT IN (SELECT rid FROM v12_records)",[]))?;
    if deleted > 0 {
        db(c.execute(
            "INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1')",
            [],
        ))?;
    }
    Ok(())
}
/// What one step of taking the details off old records did.
pub(super) struct ColdStep {
    /// Whether another step may find more to do.
    pub more: bool,
    /// Whether a record was written again without its details.
    pub updated: bool,
    /// Whether diagnostics were packed.
    pub packed: bool,
}
/// Has every record old enough looked at again, where one that kept its
/// details may no longer need to: it has a price now, or stands for a request
/// again.
pub(super) fn cold_restart(c: &Connection) -> Result<()> {
    db(c.execute("DELETE FROM metadata WHERE key='cold_after'", [])).map(|_| ())
}
/// `links` is the list of the keys pi was issued to reach other clients'
/// providers with, as JSON: what came in with one stays, as pi's own do.
///
/// A record is looked at once, when it has grown old enough: `cold_after`
/// keeps the time and the row of the last one looked at, and those after it
/// are the ones that have grown old enough since.
pub(super) fn cold_batch(c: &mut Connection, at: i64, links: &str) -> Result<ColdStep> {
    let tx = db(c.transaction())?;
    let kept: Option<String> = db(tx
        .query_row(
            "SELECT value FROM metadata WHERE key='cold_after'",
            [],
            |r| r.get(0),
        )
        .optional())?;
    // What an earlier version kept there was a row alone, and of a round it
    // had not finished: this one starts over.
    let after = kept
        .as_deref()
        .and_then(|kept| kept.split_once(':'))
        .and_then(|(time, rid)| Some((time.parse::<i64>().ok()?, rid.parse::<i64>().ok()?)))
        .unwrap_or((i64::MIN, 0));
    let cutoff = at - 7 * 86_400_000;
    let rows = {
        let mut s=db(tx.prepare("SELECT rid,time FROM v12_records WHERE effective=1 AND time>=?1 AND time<?2 AND (time>?1 OR rid>?4) AND archived=0 AND client NOT IN (usage_label('claude'),usage_label('antigravity'),usage_label('pi')) AND (entry IS NULL OR entry NOT IN (SELECT usage_key(value) FROM json_each(?3))) ORDER BY time,rid LIMIT 2000"))?;
        let it = db(s.query_map(params![after.0, cutoff, links, after.1], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        }))?;
        db(it.collect::<rusqlite::Result<Vec<_>>>())?
    };
    let mut updated = false;
    for (id, _) in &rows {
        let mut r: Record = serde_json::from_value(load(&tx, *id)?).map_err(json_error)?;
        let clean = |a: &Attempt| {
            a.tokens.input.is_some()
                && a.tokens.output.is_some()
                && a.price.is_some()
                && a.unpriced_count() == 0
                && !matches!(a.usage_status.as_str(), "parse_incomplete" | "ended_early")
                && a.status.is_none_or(|s| (200..300).contains(&s) || s == 101)
                && matches!(a.outcome.as_str(), "success" | "completed")
                && a.end
                    .as_ref()
                    .is_none_or(|e| e.cause == EndCause::Completed)
                && a.transfer.as_ref().is_none_or(|t| {
                    t.downstream_error.is_none()
                        && t.incomplete_reason.is_none()
                        && t.timeout_phase.is_none()
                        && t.terminal_handed_off
                        && t.terminal_status
                            .as_deref()
                            .is_none_or(|s| s == "completed")
                        && t.terminal_event.as_deref().is_none_or(|event| {
                            matches!(
                                event,
                                "response.completed" | "response.done" | "message_stop" | "message"
                            )
                        })
                        && t.upstream_end.as_deref().is_none_or(|end| end == "EOF")
                        && t.ws_close_code
                            .is_none_or(|code| matches!(code, 1000 | 1001))
                })
        };
        if r.attempts.iter().chain(r.gateway_reported.iter()).any(|a| {
            matches!(
                a.routing_outcome,
                Some(
                    crate::events::RoutingOutcome::SaveFailed
                        | crate::events::RoutingOutcome::Failed
                        | crate::events::RoutingOutcome::Attempted
                        | crate::events::RoutingOutcome::Unknown
                )
            )
        }) || !r.completed
            || !r.attempts.iter().all(clean)
            || r.gateway_reported.as_ref().is_some_and(|a| !clean(a))
            || r.failover_evidence
                .as_ref()
                .is_some_and(|v| v.failure.is_some())
        {
            continue;
        }
        r.finished_at = Some(r.event_time());
        let mut changed = false;
        for a in r.attempts.iter_mut().chain(r.gateway_reported.iter_mut()) {
            changed |= a.thread_hash.take().is_some();
            changed |= a.upstream_request_hash.take().is_some();
            changed |= a.routing_evidence.take().is_some();
            if let Some(t) = &mut a.transfer {
                changed |= t.connection.take().is_some();
                changed |= t.client_request_hash.take().is_some();
                changed |= t.upstream_client_request_hash.take().is_some();
                changed |= t.response_hash.take().is_some();
            }
        }
        if changed {
            r.detail_archived = true;
            update(&tx, &r)?;
            updated = true;
        }
    }
    let reached = match rows.last() {
        Some((rid, time)) => Some((*time, *rid)),
        // None is left of those old enough, the ones left out among them: the
        // next round starts after the last of them all.
        None => db(tx
            .query_row(
                "SELECT time FROM v12_rows WHERE effective=1 AND time<?1 ORDER BY time DESC LIMIT 1",
                [cutoff],
                |r| r.get::<_, i64>(0),
            )
            .optional())?
        .map(|time| (time, i64::MAX)),
    };
    if let Some((time, rid)) = reached.filter(|reached| *reached > after) {
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES('cold_after',?1)",
            [format!("{time}:{rid}")],
        ))?;
    }
    if updated {
        query::changed(&tx)?;
    }
    db(tx.commit())?;
    let packed = diagnostics::compact(c)? > 0;
    Ok(ColdStep {
        more: !rows.is_empty() || packed,
        updated,
        packed,
    })
}
