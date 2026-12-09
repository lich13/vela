//! One-to-one cross-source matching, based on CC Switch 5ae6ad38's ten-minute
//! fingerprint window. Ambiguous sessions remain inspectable and never double bill.
use super::{model::*, pricing::Quote, storage_v12};
use crate::storage::Result;
use rusqlite::{params, Connection};
const WINDOW: i64 = 600_000;
fn db<T>(v: rusqlite::Result<T>) -> Result<T> {
    v.map_err(|_| failure("用量关联失败"))
}
fn end(r: &Record) -> i64 {
    r.final_attempt()
        .map(|a| a.started_at.saturating_add(a.duration_ms as i64))
        .unwrap_or(r.started_at)
}
fn response(r: &Record) -> Option<&str> {
    r.final_attempt().and_then(|a| a.response_id.as_deref())
}
fn provider(r: &Record) -> Option<&str> {
    // A CLI session row names the account that was signed in, which says
    // nothing of the gateway provider that may have served the request.
    r.final_attempt()
        .filter(|a| a.transport != "cli_file")
        .and_then(|a| a.provider.as_deref())
}
fn compatible(a: &Record, b: &Record) -> bool {
    a.source != "grok"
        && b.source != "grok"
        && a.client == b.client
        && a.final_attempt().map(|a| a.operation) == b.final_attempt().map(|a| a.operation)
        && (provider(a).is_none() || provider(b).is_none() || provider(a) == provider(b))
}
fn exact(a: &Record, b: &Record) -> bool {
    response(a).is_some()
        && response(a) == response(b)
        && compatible(a, b)
        // What came in through the gateway with two keys is two requests,
        // whatever the upstream called its answers.
        && (a.source != "proxy" || b.source != "proxy" || a.entry_key == b.entry_key)
}
fn fingerprint(a: &Record, b: &Record) -> bool {
    a.source != b.source
        && (a.source == "proxy" || b.source == "proxy")
        && compatible(a, b)
        && (response(a).is_none() || response(b).is_none())
        && a.signature().is_some()
        && a.correlation_signatures().iter().flatten().any(|s| {
            b.correlation_signatures()
                .iter()
                .flatten()
                .any(|other| s == other)
        })
        && end(a).abs_diff(end(b)) <= WINDOW as u64
        && [a, b].iter().filter(|r| r.source == "proxy").all(|r| {
            r.final_attempt().is_some_and(|a| {
                a.status
                    .is_some_and(|s| (200..300).contains(&s) || s == 101)
            })
        })
}
fn rows(c: &Connection, seed: &Record) -> Result<Vec<Record>> {
    storage_v12::candidates(c, seed)
}
fn state(
    c: &Connection,
    r: &Record,
    effective: i64,
    target: Option<&str>,
    rule: &str,
    sources: Vec<String>,
) -> Result<()> {
    let mut r = r.clone();
    r.duplicate_of = target.map(str::to_string);
    r.deduplication = rule.into();
    r.merged_sources = sources;
    storage_v12::set_state(c, &r, effective)
}

pub(super) fn prepare_session(c: &Connection, record: &mut Record) -> Result<Option<Vec<Record>>> {
    if matches!(record.source.as_str(), "proxy" | "grok") {
        return Ok(None);
    }
    // A known exact proxy lets the first INSERT use the compact donor body.
    // reconcile below still determines the final state inside the same transaction.
    let peers = rows(c, record)?;
    if let Some(target) = peers
        .iter()
        .filter(|peer| peer.source == "proxy" && exact(record, peer))
        .min_by(|a, b| a.id.cmp(&b.id))
    {
        record.duplicate_of = Some(target.id.clone());
        record.deduplication = "response_id".into();
    }
    Ok(Some(peers))
}
pub fn reconcile(c: &Connection, seed: &Record) -> Result<()> {
    reconcile_with(c, seed, None)
}
pub(super) fn reconcile_with(
    c: &Connection,
    seed: &Record,
    prepared: Option<Vec<Record>>,
) -> Result<()> {
    if seed.source == "grok" {
        return Ok(());
    }
    let mut peer_cache = std::collections::HashMap::<String, Vec<Record>>::new();
    let mut all = match prepared {
        Some(mut peers) => {
            if let Some(slot) = peers.iter_mut().find(|r| r.id == seed.id) {
                *slot = seed.clone();
            } else {
                peers.push(seed.clone());
            }
            peer_cache.insert(seed.id.clone(), peers.clone());
            peers
        }
        None => {
            let fetched = rows(c, seed)?;
            peer_cache.insert(seed.id.clone(), fetched.clone());
            fetched
        }
    };
    if seed.source != "proxy" {
        let mut seen: std::collections::BTreeSet<String> =
            all.iter().map(|r| r.id.clone()).collect();
        let mut connected = Vec::new();
        for p in all.iter().filter(|r| r.source == "proxy") {
            let p_rows = if let Some(cached) = peer_cache.get(&p.id) {
                cached.clone()
            } else {
                let fetched = rows(c, p)?;
                peer_cache.insert(p.id.clone(), fetched.clone());
                fetched
            };
            for row in p_rows {
                if seen.insert(row.id.clone()) {
                    connected.push(row);
                }
            }
        }
        all.extend(connected);
    }
    for r in &all {
        let signatures = r.correlation_signatures();
        // A receipt holds its identifiers as keys. The order is that of their text.
        // One left of a gateway request is another request to one that came in
        // with another key, as a record of it would be (`exact`).
        let mut archived_stmt=db(c.prepare_cached("SELECT usage_text(id),usage_text(response) FROM (SELECT id,response FROM receipts WHERE effective=1 AND operation=?8 AND client=?1 AND ?2 IS NOT NULL AND response=usage_key(?2) AND (provider IS NULL OR ?3 IS NULL OR provider=usage_key(?3)) AND (source<>'proxy' OR ?4<>'proxy' OR entry IS usage_key(?10)) UNION SELECT id,response FROM receipts WHERE effective=1 AND operation=?8 AND client=?1 AND ?5 IS NOT NULL AND signature IN (usage_key(?5),usage_key(?9)) AND ended BETWEEN ?6 AND ?7 AND (provider IS NULL OR ?3 IS NULL OR provider=usage_key(?3)) AND source<>'grok' AND source<>?4 AND (source='proxy' OR ?4='proxy') AND (response IS NULL OR ?2 IS NULL)) ORDER BY CASE WHEN response=usage_key(?2) THEN 0 ELSE 1 END,usage_text(id) LIMIT 3"))?;
        let archived = db(archived_stmt.query_map(
            params![
                r.client,
                response(r),
                provider(r),
                r.source,
                signatures[0],
                end(r) - WINDOW,
                end(r) + WINDOW,
                r.final_attempt()
                    .map(|a| a.operation)
                    .unwrap_or_default()
                    .as_str(),
                signatures[1],
                r.entry_key
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        ))?;
        let archived = db(archived.collect::<rusqlite::Result<Vec<_>>>())?;
        if let Some((id, _)) = archived
            .iter()
            .find(|(_, id)| id.as_deref().is_some() && id.as_deref() == response(r))
        {
            state(c, r, 0, Some(id), "archived_match", vec![])?;
            continue;
        }
        if !archived.is_empty() {
            // A compacted fallback candidate cannot be proven one-to-one after
            // the peer window was discarded. Keep it reviewable, never bill twice.
            state(c, r, 2, None, "ambiguous", vec![])?;
            continue;
        }
        // The seed's candidate window may omit a peer's already-linked proxy.
        // Resolve each row against its own IDs before changing its effective state.
        let peers = if let Some(cached) = peer_cache.get(&r.id) {
            cached.clone()
        } else {
            let fetched = rows(c, r)?;
            peer_cache.insert(r.id.clone(), fetched.clone());
            fetched
        };
        let mut same: Vec<_> = peers.iter().filter(|b| exact(r, b)).collect();
        same.sort_by(|a, b| (a.source != "proxy", &a.id).cmp(&(b.source != "proxy", &b.id)));
        if let Some(canonical) = same.first().filter(|_| same.len() > 1) {
            let mut sources: Vec<_> = same.iter().map(|r| r.source.clone()).collect();
            sources.sort();
            sources.dedup();
            state(
                c,
                r,
                if canonical.id == r.id { 1 } else { 0 },
                if canonical.id == r.id {
                    None
                } else {
                    Some(&canonical.id)
                },
                "response_id",
                sources,
            )?;
            continue;
        }
        if r.source == "proxy" {
            state(c, r, 1, None, "", vec![])?;
            continue;
        }
        let candidates: Vec<_> = peers
            .iter()
            .filter(|b| b.id != r.id && fingerprint(r, b))
            .collect();
        if candidates.len() == 1 {
            let p = candidates[0];
            // Re-evaluate against the complete candidate window, not just live
            // effective rows: a later import can invalidate an earlier pairing.
            let p_peers = if let Some(cached) = peer_cache.get(&p.id) {
                cached.clone()
            } else {
                let fetched = rows(c, p)?;
                peer_cache.insert(p.id.clone(), fetched.clone());
                fetched
            };
            let reverse = p_peers
                .iter()
                .filter(|s| s.source != "proxy" && (fingerprint(p, s) || exact(p, s)))
                .count();
            if reverse == 1 {
                state(
                    c,
                    r,
                    0,
                    Some(&p.id),
                    "strict_match",
                    vec![r.source.clone(), "proxy".into()],
                )?;
                continue;
            }
        }
        state(
            c,
            r,
            if candidates.is_empty() { 1 } else { 2 },
            None,
            if candidates.is_empty() {
                ""
            } else {
                "ambiguous"
            },
            vec![],
        )?;
    }
    // Preserve the gateway's actual status/timing. A reliable response ID may
    // supply usage the gateway did not receive, but never replace a real zero.
    for p in all.iter().filter(|r| r.source == "proxy") {
        supplement(c, &p.id)?;
    }
    Ok(())
}

fn save_projection(c: &Connection, r: &Record) -> Result<()> {
    storage_v12::update(c, r)
}
fn attempt_supplement_eq(a: Option<&Attempt>, b: Option<&Attempt>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.tokens == b.tokens
                && a.usage_sources == b.usage_sources
                && a.usage_status == b.usage_status
                && a.response_model == b.response_model
                && a.pricing_model == b.pricing_model
                && a.reasoning_effort == b.reasoning_effort
                && a.availability == b.availability
                && a.price == b.price
        }
        (None, None) => true,
        _ => false,
    }
}
pub(super) fn supplement(c: &Connection, id: &str) -> Result<()> {
    let mut current = storage_v12::record(c, id)?.ok_or_else(|| failure("用量关联记录缺失"))?;
    let prev_merged_sources = current.merged_sources.clone();
    let prev_deduplication = current.deduplication.clone();
    let prev_has_gateway_reported = current.gateway_reported.is_some();
    let prev_final_attempt = current.final_attempt().cloned();
    let previous_price = prev_final_attempt.as_ref().and_then(|a| a.price.clone());
    current.gateway_only();
    let peers = storage_v12::peers(c, id)?;
    current.merged_sources = peers.iter().map(|r| r.source.clone()).collect();
    if !peers.is_empty() {
        current.merged_sources.push("proxy".into());
        current.merged_sources.sort();
        current.merged_sources.dedup();
        if current.deduplication.is_empty() {
            current.deduplication = "strict_match".into();
        }
    }
    if current.final_attempt().is_some() {
        let donors: Vec<_> = peers
            .iter()
            .filter(|p| exact(&current, p))
            .filter_map(|p| p.final_attempt())
            .collect();
        if !donors.is_empty() {
            let original = current
                .final_attempt()
                .cloned()
                .expect("checked final attempt");
            let last = current.attempts.last_mut().expect("checked final attempt");
            let mut consensus = Tokens::default();
            macro_rules! agree { ($($f:ident),*) => {$(
                let values: std::collections::BTreeSet<_> = donors.iter().filter_map(|a| a.tokens.$f).collect();
                if values.len() == 1 { consensus.$f = values.first().copied(); }
            )*}; }
            agree!(
                inclusive_input,
                input,
                output,
                reasoning,
                cache_read,
                cache_write,
                cache_write_5m,
                cache_write_1h,
                image_input,
                image_cache_read,
                image_output,
                audio_input,
                audio_output
            );
            let mut fields = last.tokens.fill_missing(&consensus);
            if let Some(inclusive) = last.inclusive_input_tokens.or(last.tokens.inclusive_input) {
                let cache = last
                    .tokens
                    .cache_read
                    .unwrap_or(0)
                    .saturating_add(last.tokens.cache_write.unwrap_or(0));
                if cache <= inclusive {
                    let input = Some(inclusive - cache);
                    if last.tokens.input != input && original.tokens.input.is_none() {
                        last.tokens.input = input;
                        fields.push("input".into());
                    }
                } else {
                    // An inconsistent donor cannot expand a reported inclusive
                    // total. Preserve the original unknown cache categories.
                    last.tokens.cache_read = original.tokens.cache_read;
                    last.tokens.cache_write = original.tokens.cache_write;
                    last.tokens.cache_write_5m = original.tokens.cache_write_5m;
                    last.tokens.cache_write_1h = original.tokens.cache_write_1h;
                    fields.retain(|field| {
                        !matches!(
                            field.as_str(),
                            "cache_read" | "cache_write" | "cache_write_5m" | "cache_write_1h"
                        )
                    });
                }
            }
            for field in &fields {
                last.usage_sources.insert(field.clone(), "session".into());
            }
            if !fields.is_empty() {
                last.usage_status = "session_supplemented".into();
            }
            let models: std::collections::BTreeSet<_> = donors
                .iter()
                .filter_map(|a| a.response_model.as_deref())
                .collect();
            if last.response_model.is_none() && models.len() == 1 {
                last.response_model = models.first().map(|v| (*v).to_owned());
            }
            let priced: std::collections::BTreeSet<_> = donors
                .iter()
                .filter_map(|a| a.pricing_model.as_deref())
                .collect();
            if last.pricing_model.is_none() && priced.len() == 1 {
                last.pricing_model = priced.first().map(|v| (*v).to_owned());
            }
            // The gateway records the effort a request names. One that
            // names none, or was recorded before the gateway read it, takes
            // the effort its session ran with.
            let efforts: std::collections::BTreeSet<_> = donors
                .iter()
                .filter_map(|a| a.reasoning_effort.as_deref())
                .collect();
            if last.reasoning_effort.is_none() && efforts.len() == 1 {
                last.reasoning_effort = efforts.first().map(|v| (*v).to_owned());
            }
            last.annotate_availability("proxy");
            // Existing billed snapshots are immutable. A previously unpriced
            // record uses a matching known rate snapshot with its own multiplier.
            if last.price.is_none() && last.operation != super::model::Operation::WebSearch {
                last.price = previous_price
                    .as_ref()
                    .or_else(|| {
                        donors
                            .iter()
                            .filter_map(|a| a.price.as_ref())
                            .find(|p| Some(p.model.as_str()) == last.pricing_model.as_deref())
                    })
                    .filter(|p| Some(p.model.as_str()) == last.pricing_model.as_deref())
                    .and_then(|p| {
                        Quote {
                            model: p.model.clone(),
                            data: p.basis.clone(),
                            version: p.version.clone(),
                            source: p.source.clone(),
                            multiplier: last.cost_multiplier.clone(),
                        }
                        .calculate(&last.tokens, last.price_tier())
                    });
            }
            current.gateway_reported = Some(original);
        }
    }
    let changed = current.merged_sources != prev_merged_sources
        || current.deduplication != prev_deduplication
        || current.gateway_reported.is_some() != prev_has_gateway_reported
        || !attempt_supplement_eq(current.final_attempt(), prev_final_attempt.as_ref());
    if changed {
        save_projection(c, &current)?;
    }
    Ok(())
}

/// Source rebuilding must not leave session-derived consumption on gateway rows
/// if the source is removed or no longer matches after re-parsing.
pub fn reset_source_supplements(c: &Connection, source: &str) -> Result<()> {
    let mut stmt = db(c.prepare(
        "SELECT rid FROM v12_records r WHERE r.source=0 AND r.client=usage_label(?1) AND (r.original OR EXISTS(SELECT 1 FROM v12_rows child WHERE child.duplicate=r.rid))",
    ))?;
    let rows = db(stmt.query_map([source], |r| r.get::<_, i64>(0)))?;
    let rows = db(rows.collect::<rusqlite::Result<Vec<_>>>())?;
    for rid in rows {
        let mut r = storage_v12::load_record(c, rid)?;
        r.gateway_only();
        r.merged_sources.clear();
        r.deduplication.clear();
        save_projection(c, &r)?;
    }
    Ok(())
}
