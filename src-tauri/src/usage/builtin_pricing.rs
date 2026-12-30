//! Public Token tariffs and explicit model spellings, independently adapted from
//! Wei-Shaw/sub2api a3298b46ebe239fb0720b068a1eb3383955bdac2.
use super::model::decimal;
use chrono::{Datelike, Timelike};
use rust_decimal::Decimal;
use serde_json::Value;
use std::{collections::BTreeMap, sync::OnceLock};

pub const VERSION: &str = "sub2api-a3298b4";
pub fn catalog() -> &'static BTreeMap<String, Value> {
    static CARDS: OnceLock<BTreeMap<String, Value>> = OnceLock::new();
    CARDS.get_or_init(|| {
        let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(
            &include_bytes!(concat!(env!("OUT_DIR"), "/usage-builtin-prices.json.gz"))[..],
        ));
        serde_json::from_reader(reader).expect("bundled Token prices")
    })
}

pub fn aliases() -> &'static BTreeMap<String, String> {
    static ALIASES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    ALIASES.get_or_init(|| {
        let mut aliases = BTreeMap::new();
        for model in catalog().keys() {
            aliases.insert(model.replace('.', "-"), model.clone());
        }
        for (alias, model) in [
            ("gemini-4-argon-f", "gemini-4-argon"),
            ("gpt-6", "gpt-6-astra"),
            ("gpt6", "gpt-6-astra"),
            ("gpt-5.6", "gpt-5.6-sol"),
            ("gpt-5-6", "gpt-5.6-sol"),
            ("gpt-5.3", "gpt-5.3-codex"),
            ("gpt-5.3-codex-spark", "gpt-5.3-codex"),
            ("glm-5.3flash", "glm-5.3-flash"),
            ("glm-5turbo", "glm-5-turbo"),
            ("glm-4.5x", "glm-4.5-x"),
            ("glm-4.5air", "glm-4.5-air"),
            ("glm-4.5airx", "glm-4.5-airx"),
            ("glm-4-32b", "glm-4-32b-0414-128k"),
            ("minimax-m-2", "minimax-m2"),
            ("gemini-4-argon-cyber", "gemini-4-argon-cyber-permissive"),
            ("deepseek-flash", "deepseek-v4-flash"),
            ("deepseek-v4.1-flash", "deepseek-v4-flash"),
            ("deepseek-v4.1-pro", "deepseek-v4-pro"),
            ("deepseek-pro", "deepseek-v4-pro"),
            ("deepseek-pro-latest", "deepseek-v4-pro"),
            ("deepseek-v4-pro-ga", "deepseek-v4-pro"),
            ("deepseek-chat", "deepseek-v4-flash"),
            ("deepseek-reasoner", "deepseek-v4-flash"),
            ("deepseek-v3", "deepseek-v4-flash"),
            ("deepseek-v3.1", "deepseek-v4-flash"),
            ("deepseek-v3.2", "deepseek-v4-flash"),
            ("deepseek-r1", "deepseek-v4-flash"),
            ("k3", "kimi-k3"),
            ("k3-256k", "kimi-k3"),
            ("grok", "grok-4.6"),
            ("grok-latest", "grok-4.6"),
            ("grok-4.5-latest", "grok-4.5"),
            ("grok-4.6-latest", "grok-4.6"),
            ("grok-4.7-latest", "grok-4.7"),
            ("grok-4.7-build", "grok-4.7"),
            ("grok-4.7-build-fast", "grok-4.7-fast"),
            ("grok-build", "grok-build-0.1"),
            ("grok-build-latest", "grok-build-0.1"),
            ("grok-composer", "grok-build-0.1"),
            ("grok-composer-2.5-fast", "grok-build-0.1"),
            ("composer-2.5", "grok-build-0.1"),
            ("grok-4.20-0309-reasoning", "grok-4.20"),
            ("grok-4.20-0309-non-reasoning", "grok-4.20"),
            ("grok-4.20-multi-agent-0309", "grok-4.20"),
            ("grok-4.20-reasoning", "grok-4.20"),
            ("grok-4.20-non-reasoning", "grok-4.20"),
        ] {
            aliases.insert(alias.into(), model.into());
        }
        for model in ["claude-opus-5-5", "claude-sonnet-5-5"] {
            for tier in ["high", "medium", "low"] {
                aliases.insert(format!("{model}-{tier}"), model.into());
            }
        }
        let hyphenated: Vec<_> = aliases
            .iter()
            .map(|(alias, model)| (alias.replace('.', "-"), model.clone()))
            .collect();
        for (alias, model) in hyphenated {
            aliases.entry(alias).or_insert(model);
        }
        aliases
    })
}

fn dated(suffix: &str) -> bool {
    let date = suffix.replace('-', "");
    (date.len() == 8 && date.starts_with("20") || matches!(date.len(), 4 | 6))
        && date.bytes().all(|c| c.is_ascii_digit())
}
fn codex_suffix(suffix: &str) -> bool {
    matches!(
        suffix,
        "codex"
            | "codex-high"
            | "codex-low"
            | "codex-medium"
            | "codex-xhigh"
            | "codex-max"
            | "low"
            | "medium"
            | "high"
            | "xhigh"
            | "max"
            | "openai-compact"
    )
}
/// A Gemini id without its effort and `tiered` suffix, e.g.
/// `gemini-4-hydrogen-tiered-high` -> `gemini-4-hydrogen`.
fn gemini_base(bare: &str) -> Option<&str> {
    if !bare.starts_with("gemini-") {
        return None;
    }
    let base = ["minimal", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .find_map(|tier| bare.strip_suffix(tier)?.strip_suffix('-'))
        .unwrap_or(bare);
    let base = base.strip_suffix("-tiered").unwrap_or(base);
    (base != bare).then_some(base)
}
pub fn canonical(id: &str) -> Option<String> {
    canonical_with(id, |_| None)
}
/// `known` resolves a name against the caller's own price keys. Gemini effort
/// and `tiered` suffixes are dropped only when the remaining name is priced.
pub fn canonical_with(id: &str, known: impl Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(model) = published(id) {
        return Some(model);
    }
    let id = id.trim().to_ascii_lowercase();
    let base = gemini_base(id.rsplit('/').next()?)?;
    known(base).or_else(|| published(base))
}
/// Models with prices of their own, which their names do not tell.
fn separate(bare: &str) -> bool {
    matches!(bare, "kimi-k2-0905" | "kimi-k2-0711" | "kimi-k3[1m]")
}
/// Only published cards and enumerated aliases gain suffix handling. Unknown
/// families never inherit a tariff merely because their names share a keyword.
fn published(id: &str) -> Option<String> {
    let id = id.trim().to_ascii_lowercase();
    let bare = id.rsplit('/').next()?;
    if separate(bare) {
        return None;
    }
    if catalog().contains_key(bare) {
        return Some(bare.into());
    }
    if let Some(model) = aliases().get(bare) {
        return Some(model.clone());
    }
    for variant in crate::models_dev::names(&id, true) {
        if let Some(model) = aliases().get(&variant) {
            return Some(model.clone());
        }
        if catalog().contains_key(&variant) {
            return Some(variant);
        }
        // A spelling followed by a date or a Codex suffix. Every spelling that
        // ends before a `-` is looked up, shortest first: the order in which a
        // walk of the sorted table meets the ones that match.
        let spellings = || variant.match_indices('-').map(|(at, _)| &variant[..at]);
        let suffixed = |spelling: &str| {
            let suffix = &variant[spelling.len() + 1..];
            dated(suffix) || spelling.starts_with("gpt-") && codex_suffix(suffix)
        };
        if let Some(model) = spellings().find_map(|s| aliases().get(s).filter(|_| suffixed(s))) {
            return Some(model.clone());
        }
        // Only dotted keys are left: every hyphenated key is an alias above.
        if let Some(model) = spellings().find(|s| catalog().contains_key(*s) && suffixed(s)) {
            return Some(model.into());
        }
    }
    None
}
fn rate(v: &Value, key: &str) -> Option<Decimal> {
    let v = v.get(key)?;
    decimal(v.as_str().unwrap_or(&v.to_string()))
}
fn set(v: &mut Value, key: &str, amount: Decimal) {
    v[key] = Value::String(amount.normalize().to_string());
}

/// The part of a model's name before the last thing it ends with that is no
/// part of the model: the date it was released, the effort it reasons with or
/// the tier it is served in, which is told as well. None where it ends with
/// none of them.
pub fn shorter(id: &str) -> Option<(&str, Option<&'static str>)> {
    let bare = id.rsplit('/').next()?.to_ascii_lowercase();
    // xAI's `-fast` is a model, and a cheaper one, not a tier.
    if separate(&bare) || bare.starts_with("grok-") && bare.ends_with("-fast") {
        return None;
    }
    let cut = |at: usize| {
        let rest = id.get(..at)?.trim_end_matches(['-', ':', '@']);
        (!rest.is_empty() && !rest.ends_with('/')).then_some(rest)
    };
    // `-2026-08-13`, whose last part alone is no date.
    if let Some(at) = id.len().checked_sub(11) {
        let day = id.as_bytes()[at..].iter().enumerate();
        if day.into_iter().all(|(i, c)| match i {
            0 => matches!(c, b'-' | b':' | b'@'),
            5 | 8 => *c == b'-',
            _ => c.is_ascii_digit(),
        }) && id.as_bytes()[at + 1..].starts_with(b"20")
        {
            return Some((cut(at)?, None));
        }
    }
    let at = id.rfind(['-', ':', '@'])?;
    let last = id[at + 1..].to_ascii_lowercase();
    let tier = ["flex", "fast", "priority", "ultrafast", "batch"]
        .into_iter()
        .find(|tier| *tier == last);
    let effort = matches!(
        last.as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "tiered" | "thinking"
    );
    (tier.is_some() || effort || dated(&last)).then_some((cut(at)?, tier))
}

/// Fills in the cache prices a card leaves out, which is not the same as the
/// nothing it may say they cost: with those of the bundled card of the model,
/// then those `other` source has. One neither has is an input token's
/// (`Quote::calculate`). A price that is the user's `own` says what it says.
pub fn complete(model: &str, data: &mut Value, own: bool, other: impl FnOnce() -> Option<Value>) {
    let model = canonical(model);
    if let Some(model) = model.as_deref().filter(|m| premium(m)) {
        // A cache written costs a quarter more than what it is written from.
        // A card of the 5.6 family says nothing where it has not been told.
        let told = rate(data, WRITE);
        let untold = !own && model.starts_with("gpt-5.6-") && told.is_some_and(|v| v.is_zero());
        if told.is_none() || untold {
            if let Some(input) = rate(data, INPUT) {
                set(data, WRITE, input * Decimal::new(125, 2));
            }
        }
    }
    let mut missing: Vec<_> = [WRITE, READ]
        .into_iter()
        .filter(|key| rate(data, key).is_none())
        .collect();
    if let Some(card) = model.as_ref().and_then(|m| catalog().get(m)) {
        missing.retain(|key| rate(card, key).map(|v| set(data, key, v)).is_none());
    }
    if missing.is_empty() {
        return;
    }
    let other = other();
    for key in missing {
        if let Some(value) = other.as_ref().and_then(|o| rate(o, key)) {
            set(data, key, value);
        }
    }
}

const INPUT: &str = "input_cost_per_token";
const OUTPUT: &str = "output_cost_per_token";
const READ: &str = "cache_read_input_token_cost";
const WRITE: &str = "cache_creation_input_token_cost";

fn premium(model: &str) -> bool {
    model.starts_with("gpt-5.6-")
        || matches!(
            model,
            "gpt-6-sol" | "gpt-6-luna" | "gpt-6.1-sol" | "gpt-6.1-terra"
        )
}
/// Whether DeepSeek charges its higher prices at `at`.
fn peak(at: i64) -> bool {
    chrono::DateTime::from_timestamp_millis(at).is_some_and(|utc| {
        let local = utc + chrono::Duration::hours(8);
        local.weekday().number_from_monday() <= 5 && matches!(utc.hour(), 1..=3 | 6..=9)
    })
}

/// Materialize request-time policies in the quote. Persisted snapshots then
/// remain reproducible without reapplying a new clock or a later policy.
pub fn apply(model: &str, data: &mut Value, at: i64) {
    let Some(model) = canonical(model) else {
        return;
    };
    if data["litellm_provider"].as_str() == Some("xai") {
        data["long_context_threshold_inclusive"] = Value::Bool(true);
    }
    if model.starts_with("deepseek-") {
        let peak = peak(at);
        // The synced table lists the peak prices and beside them the others;
        // a card without those lists what is charged off peak.
        let quiet = data
            .as_object_mut()
            .and_then(|data| data.remove("off_peak_pricing"));
        for key in [INPUT, OUTPUT, READ] {
            let value = match &quiet {
                Some(quiet) => rate(quiet, key).filter(|_| !peak),
                None => rate(data, key)
                    .filter(|_| peak)
                    .map(|value| value * Decimal::from(2)),
            };
            if let Some(value) = value {
                set(data, key, value);
            }
        }
        data["time_price_multiplier"] = Value::String(if peak { "2" } else { "1" }.into());
        return;
    }
    let factor = match model.as_str() {
        "gpt-5.5" => Some(Decimal::new(25, 1)),
        "gpt-5.4" | "gpt-6-astra" => Some(Decimal::from(2)),
        _ if premium(&model) => Some(Decimal::from(2)),
        _ => None,
    };
    if let Some(factor) = factor {
        for key in [INPUT, OUTPUT, READ, WRITE] {
            if let Some(value) = rate(data, key) {
                set(data, &format!("{key}_priority"), value * factor);
            }
        }
    }
    if model == "gpt-6-astra" {
        data["ultrafast_multiplier"] = Value::String("6".into());
    }
    if model == "claude-opus-5-5" && data.get("fast_multiplier").is_none() {
        data["fast_multiplier"] = Value::String("2".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{model::Tokens, pricing::Quote};
    fn quote(model: &str, at: &str) -> Quote {
        let id = canonical(model).expect("known tariff");
        let mut data = catalog()[&id].clone();
        apply(
            &id,
            &mut data,
            chrono::DateTime::parse_from_rfc3339(at)
                .unwrap()
                .timestamp_millis(),
        );
        Quote {
            model: id,
            data: Some(data),
            version: VERSION.into(),
            source: "sub2api_builtin".into(),
            multiplier: "1".into(),
        }
    }
    const OFF_PEAK: &str = "2026-10-25T02:00:00Z";
    fn tokens(input: u64, output: u64) -> Tokens {
        Tokens {
            input: Some(input),
            output: Some(output),
            ..Tokens::default()
        }
    }
    #[test]
    fn published_family_amounts_and_explicit_variants() {
        // 1,000 input + 100 output, expected USD from the pinned upstream cards.
        for (model, cost) in [
            ("gemini-4-argon-f", "0.003"),
            ("gemini-4-argon-high", "0.003"),
            ("gemini-4-argon-tiered-high", "0.003"),
            ("gemini-3.8-flash-tiered", "0.001125"),
            ("google/gemini-3.8-flash-tiered-low", "0.001125"),
            ("gemini-4-argon-cyber-permissive", "0.006"),
            ("gemini-3.8-flash", "0.001125"),
            ("claude-opus-5.5", "0.006"),
            ("claude-sonnet-5-5-high", "0.003"),
            ("claude-fable-5-1", "0.015"),
            ("gpt-6", "0.015"),
            ("gpt-6-high", "0.015"),
            ("gpt-5.6-codex-high", "0.008"),
            ("gpt-6.1-sol-codex-high", "0.003"),
            ("gpt-6.1-terra", "0.0015"),
            ("gpt-5.4-mini", "0.0012"),
            ("gpt-5.5-pro", "0.048"),
            ("gpt-5.6-luna", "0.00032"),
            ("grok-4.7-fast", "0.0052"),
            ("grok-4.20-reasoning", "0.0015"),
            ("glm-5.3", "0.00184"),
            ("glm-4.7-flash", "0"),
            ("deepseek-v4-pro-0813", "0.000858"),
            ("deepseek-v4.1-pro", "0.000858"),
            ("deepseek-v4-1-pro-260813", "0.000858"),
            ("deepseek-v4-1-flash-261017", "0.00021"),
            ("deepseek/deepseek-v4.1-flash-1017", "0.00021"),
            ("deepseek-chat", "0.00021"),
            ("k3-256k", "0.0045"),
            ("minimax-m3", "0.00084"),
            ("jev-latest", "0.000042"),
        ] {
            let mut usage = tokens(1000, 100);
            usage.reasoning = Some(75);
            assert_eq!(
                quote(model, OFF_PEAK).calculate(&usage, None).unwrap().cost,
                cost,
                "{model}"
            );
        }
        for unknown in [
            "gemini-4-unknown",
            "gpt-99",
            "deepseek-future",
            "gemini-4-argon-cyber-unknown",
            "claude-opus-999",
            "gemini-9-unknown-high",
            "gemini-9-unknown-tiered-high",
            "fixture-model-high",
            "grok-4.7-tiered-high",
        ] {
            assert!(canonical(unknown).is_none(), "{unknown}");
        }
        assert_eq!(canonical("grok-4.7-build").as_deref(), Some("grok-4.7"));
        // A caller's own price key is accepted once the Gemini suffix is dropped.
        let known = |name: &str| (name == "gemini-4-hydrogen").then(|| name.to_owned());
        for alias in [
            "gemini-4-hydrogen-tiered-high",
            "gemini-4-hydrogen-high",
            "gemini-4-hydrogen-tiered",
        ] {
            assert_eq!(
                canonical_with(alias, known).as_deref(),
                Some("gemini-4-hydrogen"),
                "{alias}"
            );
        }
        assert!(canonical_with("gemini-4-hydrogen", known).is_none());
    }
    #[test]
    fn tiers_ttl_context_boundaries_and_peak_times() {
        let base = quote("gpt-6.1-sol", OFF_PEAK);
        for (n, cost) in [(272000, "0.544"), (272001, "1.088004")] {
            assert_eq!(base.calculate(&tokens(n, 0), None).unwrap().cost, cost);
        }
        assert_eq!(
            base.calculate(&tokens(272001, 0), Some("priority"))
                .unwrap()
                .cost,
            "2.176008"
        );
        assert_eq!(
            base.calculate(&tokens(272001, 0), Some("flex"))
                .unwrap()
                .cost,
            "0.544002"
        );
        assert_eq!(
            quote("gpt-6-astra", OFF_PEAK)
                .calculate(&tokens(1000, 100), Some("ultrafast"))
                .unwrap()
                .cost,
            "0.09"
        );
        assert_eq!(
            quote("gpt-5.5", OFF_PEAK)
                .calculate(&tokens(1000, 100), Some("fast"))
                .unwrap()
                .cost,
            "0.02"
        );
        let ttl = Tokens {
            cache_write: Some(100),
            cache_write_5m: Some(30),
            cache_write_1h: Some(70),
            ..tokens(0, 0)
        };
        assert_eq!(
            quote("claude-opus-5-5", OFF_PEAK)
                .calculate(&ttl, Some("fast"))
                .unwrap()
                .cost,
            "0.00142"
        );
        for (n, cost) in [(100000, "0.01"), (100001, "0.0500005")] {
            assert_eq!(
                quote("claude-haiku-5-5", OFF_PEAK)
                    .calculate(&tokens(n, 0), None)
                    .unwrap()
                    .cost,
                cost
            );
        }
        let grok = quote("grok-4.7", OFF_PEAK);
        let high = grok.calculate(&tokens(200000, 0), None).unwrap();
        assert!(decimal(&high.cost).unwrap() > Decimal::new(4, 1));
        assert_eq!(
            grok.calculate(&tokens(199999, 0), None).unwrap().cost,
            "0.399998"
        );
        for model in ["deepseek-v4-flash", "deepseek-v4-1-flash-261017"] {
            for (at, cost) in [
                ("2026-10-26T00:59:59Z", "0.00021"),
                ("2026-10-26T01:00:00Z", "0.00042"),
                ("2026-10-26T04:00:00Z", "0.00021"),
                ("2026-10-26T06:00:00Z", "0.00042"),
                ("2026-10-26T10:00:00Z", "0.00021"),
                (OFF_PEAK, "0.00021"),
            ] {
                let snapshot = quote(model, at)
                    .calculate(&tokens(1000, 100), None)
                    .unwrap();
                assert_eq!(snapshot.cost, cost, "{model} {at}");
                assert!(snapshot
                    .basis
                    .unwrap()
                    .get("time_price_multiplier")
                    .is_some());
            }
        }
    }
    #[test]
    fn image_token_tariffs_use_existing_token_counts() {
        let image = Tokens {
            image_input: Some(400),
            image_output: Some(100),
            ..tokens(1000, 100)
        };
        assert_eq!(
            quote("gpt-image-2.5-flare", OFF_PEAK)
                .calculate(&image, None)
                .unwrap()
                .cost,
            "0.0092"
        );
        assert_eq!(
            quote("doubao-embedding-vision", OFF_PEAK)
                .calculate(
                    &Tokens {
                        image_input: Some(400),
                        ..tokens(1000, 0)
                    },
                    None
                )
                .unwrap()
                .cost,
            "0.0001596"
        );
        assert_eq!(
            quote("gemini-4-argon-f", OFF_PEAK)
                .calculate(&image, None)
                .unwrap()
                .cost,
            "0.003"
        );
        let cached = super::super::model::parse_tokens(
            &serde_json::json!({
                "input_tokens": 1200, "output_tokens": 100,
                "input_tokens_details": {
                    "image_tokens": 500, "cached_tokens": 200,
                    "cached_tokens_details": {"image_tokens": 100}
                },
                "output_tokens_details": {"image_tokens": 100}
            }),
            false,
        );
        assert_eq!(cached.input, Some(1000));
        assert_eq!(cached.image_input, Some(400));
        assert_eq!(cached.image_cache_read, Some(100));
        assert_eq!(cached.total(), Some(1300));
        let snapshot = quote("gpt-image-2.5-flare", OFF_PEAK)
            .calculate(&cached, None)
            .unwrap();
        assert_eq!(snapshot.cost, "0.009525");
        assert_eq!(
            snapshot.rates["cache_read_input_image_token_cost"],
            "0.000002"
        );
        let at = chrono::DateTime::parse_from_rfc3339(OFF_PEAK)
            .unwrap()
            .timestamp_millis();
        let mut record = super::super::model::Record {
            id: "fixture-image-cache".into(),
            source: "proxy".into(),
            client: "codex".into(),
            started_at: at,
            finished_at: Some(at),
            completed: true,
            ..Default::default()
        };
        record.attempts.push(super::super::model::Attempt {
            id: "fixture-image-cache-attempt".into(),
            tokens: cached.clone(),
            price: Some(snapshot),
            ..Default::default()
        });
        let dir = tempfile::tempdir().unwrap();
        let mut store = super::super::store::Store::open(dir.path()).unwrap();
        store.write_batch(&[record.clone()], None).unwrap();
        assert_eq!(store.detail(&record.id).unwrap().attempts[0].tokens, cached);
    }
}
