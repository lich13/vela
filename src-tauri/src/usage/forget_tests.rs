//! The maintenance command that forgets what the gateway kept of requests
//! telling nothing of what they asked for, asked through the table a server
//! answers it from. Every key, id and record here is a fixture.
use super::{
    model::{now, Attempt, Filter, Operation, Record},
    test_support,
};
use crate::{
    errors::code,
    rpc::call,
    runtime::{Runtime, Silent},
};
use serde_json::json;
use std::sync::Arc;

const KEY: &str = "fixture-key-polled";
const OTHER: &str = "fixture-key-other";

/// A gateway record under `key` as a question of a balance was kept: one
/// attempt over HTTP, answered 200, that names and counts nothing.
fn kept(id: &str, key: Option<&str>, change: impl FnOnce(&mut Attempt)) -> Record {
    let mut record = test_support::request(id, "codex", Operation::Model, now() - 60_000);
    record.id = id.into();
    record.entry_key = key.map(str::to_owned);
    record.attempts[0].transport = "http".into();
    change(&mut record.attempts[0]);
    record
}

fn present(rt: &Runtime, record: &Record) -> bool {
    rt.usage.read(|store| store.detail(&record.id)).is_ok()
}

fn requests(rt: &Runtime) -> u64 {
    rt.usage
        .read(|store| store.dashboard(&Filter::default()))
        .unwrap()
        .totals
        .requests
}

#[tokio::test]
async fn only_what_tells_nothing_under_the_named_key_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::at(
        Arc::new(Silent),
        dir.path().to_path_buf(),
        dir.path().join(".codex"),
    )
    .unwrap();
    let polled = ["fixture-polled-1", "fixture-polled-2", "fixture-polled-3"]
        .map(|id| kept(id, Some(KEY), |_| ()));
    let mut retried = kept("fixture-retried", Some(KEY), |_| ());
    retried.attempts.push(Attempt {
        id: "fixture-retried-second".into(),
        ..retried.attempts[0].clone()
    });
    let others = [
        // The same under another key, and under the client's own.
        kept("fixture-other-key", Some(OTHER), |_| ()),
        kept("fixture-own-key", None, |_| ()),
        // Under the key, and telling something of what was asked for.
        kept("fixture-modeled", Some(KEY), |a| {
            a.requested_model = Some("fixture-model".into());
            a.response_model = Some("fixture-model".into());
            a.pricing_model = Some("fixture-model".into());
        }),
        kept("fixture-failed", Some(KEY), |a| {
            a.status = Some(502);
            a.outcome = "failure".into();
        }),
        kept("fixture-streamed", Some(KEY), |a| a.stream = true),
        kept("fixture-counted", Some(KEY), |a| {
            a.tokens.input = Some(0);
            a.tokens.output = Some(0);
        }),
        kept("fixture-answered", Some(KEY), |a| {
            a.response_id = Some("fixture-response".into())
        }),
        // A name to show a model by, or a count before it was split, tells
        // of one as well, were it a count of nothing.
        kept("fixture-named", Some(KEY), |a| {
            a.model_display_name = Some("Fixture Model".into())
        }),
        kept("fixture-counted-raw", Some(KEY), |a| {
            a.raw_input_tokens = Some(0)
        }),
        kept("fixture-counted-inclusive", Some(KEY), |a| {
            a.inclusive_input_tokens = Some(0)
        }),
        kept("fixture-tunnelled", Some(KEY), |a| {
            a.transport = "websocket".into()
        }),
        kept("fixture-searched", Some(KEY), |a| {
            a.operation = Operation::WebSearch
        }),
        retried,
    ];
    let all: Vec<Record> = polled.iter().chain(&others).cloned().collect();
    rt.usage
        .query(|store| store.write_batch(&all, None))
        .unwrap();
    assert!(all.iter().all(|record| present(&rt, record)));
    assert_eq!(requests(&rt), all.len() as u64);

    // No key named, nothing done.
    for (args, expected) in [
        (json!({"dryRun": false}), (code::JSON, "缺少参数 entryKey")),
        (
            json!({"entryKey": " ", "dryRun": false}),
            (code::USAGE, "未指定访问 Key"),
        ),
    ] {
        let refused = call(&rt, "forget_unmodeled_usage", args).await.unwrap_err();
        assert_eq!((refused.code.as_str(), refused.message.as_str()), expected);
    }
    // Unless it is told to remove, it only counts.
    for args in [
        json!({"entryKey": KEY}),
        json!({"entryKey": KEY, "dryRun": true}),
    ] {
        let counted = call(&rt, "forget_unmodeled_usage", args).await.unwrap();
        assert_eq!(counted, json!({"matched": 3, "removed": 0}));
    }
    assert!(all.iter().all(|record| present(&rt, record)));
    assert_eq!(requests(&rt), all.len() as u64);

    let forgotten = call(
        &rt,
        "forget_unmodeled_usage",
        json!({"entryKey": KEY, "dryRun": false}),
    )
    .await
    .unwrap();
    assert_eq!(forgotten, json!({"matched": 3, "removed": 3}));
    assert!(!polled.iter().any(|record| present(&rt, record)));
    for record in &others {
        assert!(present(&rt, record), "{}", record.id);
    }
    // The totals are read again without them.
    assert_eq!(requests(&rt), others.len() as u64);
    let again = call(
        &rt,
        "forget_unmodeled_usage",
        json!({"entryKey": KEY, "dryRun": false}),
    )
    .await
    .unwrap();
    assert_eq!(again, json!({"matched": 0, "removed": 0}));
}
