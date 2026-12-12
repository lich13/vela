//! Version 17 of the usage database knows every operation the gateway tells
//! apart, and keeps what a response counted of its provider's own tools and
//! whether its account was a subscription. A database of version 16 is taken
//! over without a row written.
//!
//! Every fixture is synthetic and lives in a private temporary directory.

use super::{model::*, query, storage_v12, store::Store, Service};
use rusqlite::Connection;
use rust_decimal::Decimal;
use std::path::Path;

const AT: i64 = 1_793_900_000_000;

fn request(id: &str, operation: Operation, response: Option<&str>) -> Record {
    let model = (!operation.tool()).then(|| "fixture-model".to_string());
    Record {
        id: safe_id(id),
        client: "codex".into(),
        source: "proxy".into(),
        started_at: AT,
        finished_at: Some(AT + 1000),
        completed: true,
        attempts: vec![Attempt {
            id: safe_id(&format!("{id}-attempt")),
            provider: Some("fixture-provider".into()),
            requested_model: model.clone(),
            response_model: model.clone(),
            pricing_model: model,
            response_id: response.map(safe_id),
            started_at: AT,
            duration_ms: 1000,
            status: Some(200),
            outcome: "success".into(),
            operation,
            tokens: if operation.tool() {
                Tokens::default()
            } else {
                Tokens {
                    input: Some(100),
                    output: Some(20),
                    ..Default::default()
                }
            },
            ..Default::default()
        }],
        ..Default::default()
    }
}
fn version(dir: &Path) -> i64 {
    Connection::open(dir.join("usage.sqlite"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}
fn counted(store: &Store, operation: &str) -> u64 {
    store
        .dashboard(&Filter {
            operation: Some(operation.into()),
            ..Filter::default()
        })
        .unwrap()
        .totals
        .requests
}
fn listed(store: &Store, operation: &str) -> Vec<String> {
    store
        .logs(&Filter {
            operation: Some(operation.into()),
            ..Filter::default()
        })
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.id)
        .collect()
}
/// How the `records` view names the operation of each request.
fn named(c: &Connection) -> Vec<(String, String)> {
    c.prepare("SELECT id,json_extract(body,'$.attempts[0].operation') FROM records ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}
fn expected(rows: &[Record]) -> Vec<(String, String)> {
    let mut named: Vec<_> = rows
        .iter()
        .map(|row| (row.id.clone(), row.attempts[0].operation.as_str().into()))
        .collect();
    named.sort();
    named
}
/// A request of every operation, the model's with what its response counted
/// of its provider's tools and its account a subscription.
fn every_operation() -> Vec<Record> {
    Operation::ALL
        .iter()
        .map(|operation| {
            let mut row = request(operation.as_str(), *operation, None);
            if *operation == Operation::Model {
                let attempt = &mut row.attempts[0];
                attempt.tool_use = Some(ToolUse {
                    web_search: 2,
                    x_posts: 4,
                    upstream_cost_usd: Some(Decimal::new(1583, 5)),
                    evidence: Evidence::Partial,
                    ..ToolUse::default()
                });
                attempt.subscription = true;
            }
            row
        })
        .collect()
}

#[test]
fn every_operation_has_a_code_and_a_name_of_its_own() {
    let codes: Vec<i64> = Operation::ALL.iter().map(|op| op.code()).collect();
    assert_eq!(codes, (0..10).collect::<Vec<_>>());
    for operation in Operation::ALL {
        assert_eq!(Operation::from_code(operation.code()), Some(operation));
        assert_eq!(
            serde_json::to_value(operation).unwrap(),
            operation.as_str(),
            "the name kept is the one written"
        );
        // Nothing prices the operations to come by the request yet.
        if operation.code() > 3 {
            assert_eq!(operation.request_rate("dsh"), None);
            assert_eq!(operation.request_rate("codex"), None);
        }
    }
    assert_eq!(Operation::from_code(10), None);
    let tools: Vec<_> = Operation::ALL.into_iter().filter(|op| op.tool()).collect();
    assert_eq!(
        tools,
        [
            Operation::WebSearch,
            Operation::WebFetch,
            Operation::Ocr,
            Operation::Asr,
            Operation::Tts,
            Operation::DocumentParse
        ]
    );
    // A tool stands under its own name; an image or an embedding under its
    // model.
    let ocr = request("ocr", Operation::Ocr, None);
    assert_eq!(ocr.attempts[0].grouping_model(), Some("ocr"));
    let image = request("image", Operation::ImageGeneration, None);
    assert_eq!(image.attempts[0].grouping_model(), Some("fixture-model"));
}

#[test]
fn a_new_database_names_every_operation_and_keeps_tool_use_live_and_archived() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    assert_eq!(version(dir.path()), 17);
    let rows = every_operation();
    store.write_batch(&rows, None).unwrap();
    assert_eq!(named(&store.connection), expected(&rows));

    let saved = store.detail(&safe_id("model")).unwrap();
    assert_eq!(saved.attempts[0].tool_use, rows[0].attempts[0].tool_use);
    assert!(saved.attempts[0].subscription);
    let plain = store.detail(&safe_id("ocr")).unwrap();
    assert_eq!(plain.attempts[0].operation, Operation::Ocr);
    assert_eq!(plain.attempts[0].tool_use, None);
    assert!(!plain.attempts[0].subscription);

    let everything: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    for archived in [false, true] {
        if archived {
            // Into the day's rollups, and receipts that name the operation.
            store.archive_batch(&everything).unwrap();
            let receipts: Vec<(String, String)> = store
                .connection
                .prepare("SELECT usage_text(id),operation FROM receipts ORDER BY 1")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert_eq!(receipts, expected(&rows));
        } else {
            for operation in Operation::ALL {
                assert_eq!(
                    listed(&store, operation.as_str()),
                    [safe_id(operation.as_str())]
                );
            }
        }
        for operation in Operation::ALL {
            assert_eq!(
                counted(&store, operation.as_str()),
                1,
                "{} archived: {archived}",
                operation.as_str()
            );
        }
        // Where only models are wanted, no tool is one.
        assert_eq!(
            query::calculator_models(&store.connection, "codex").unwrap(),
            ["fixture-model"],
            "archived: {archived}"
        );
    }
}

#[test]
fn a_database_of_version_16_is_taken_over_and_names_the_new_operations() {
    let dir = tempfile::tempdir().unwrap();
    let rows = every_operation();
    let before = {
        let mut store = Store::open(dir.path()).unwrap();
        store.write_batch(&rows, None).unwrap();
        let before: Vec<_> = rows
            .iter()
            .map(|row| serde_json::to_value(store.detail(&row.id).unwrap()).unwrap())
            .collect();
        // What version 16 left behind: its view and its number.
        storage_v12::records_view_of_version_16(&store.connection);
        store
            .connection
            .pragma_update(None, "user_version", 16)
            .unwrap();
        // Its view read an operation it did not know as a model request.
        let old = named(&store.connection);
        assert!(old.contains(&(safe_id("ocr"), "model".into())));
        before
    };
    assert_eq!(version(dir.path()), 16);
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(version(dir.path()), 17);
        assert_eq!(named(&store.connection), expected(&rows));
        for (row, before) in rows.iter().zip(&before) {
            assert_eq!(
                &serde_json::to_value(store.detail(&row.id).unwrap()).unwrap(),
                before
            );
        }
        assert_eq!(counted(&store, "document_parse"), 1);
    }
}

#[test]
fn requests_of_one_operation_are_one_only_with_their_own_kind() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let archived = request("ocr-archived", Operation::Ocr, Some("resp-ocr"));
    store
        .write_batch(std::slice::from_ref(&archived), None)
        .unwrap();
    store
        .archive_batch(std::slice::from_ref(&archived.id))
        .unwrap();
    let mut later = request("ocr-later", Operation::Ocr, Some("resp-ocr"));
    later.started_at += 1000;
    let mut other = request("model-later", Operation::Model, Some("resp-ocr"));
    other.started_at += 2000;
    let first = request("asr-first", Operation::Asr, Some("resp-asr"));
    let mut again = request("asr-again", Operation::Asr, Some("resp-asr"));
    again.started_at += 1000;
    store
        .write_batch(&[later, other, first, again], None)
        .unwrap();
    let merged = |id: &str| store.detail(&safe_id(id)).unwrap().duplicate_of;
    // The archived OCR request is the later one of the same answer...
    assert_eq!(merged("ocr-later"), Some(safe_id("ocr-archived")));
    // ...but not a model request that names the same answer.
    assert_eq!(merged("model-later"), None);
    // Two records of one transcription count once.
    assert_eq!(counted(&store, "asr"), 1);
    assert_eq!(counted(&store, "ocr"), 1);
    assert_eq!(counted(&store, "model"), 1);
}

#[test]
fn an_attempt_keeps_what_its_response_counted_and_retries_add_up() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let trace = service.begin_operation("claude", Some("fixture-model"), Operation::Model, None);
    let mut meter = Meter::default();
    meter.observe(
        &serde_json::json!({"type": "message_delta", "usage": {"output_tokens": 5, "server_tool_use": {"web_search_requests": 2}}}),
        0,
    );
    let mut attempt = trace.attempt("fixture-provider", true, "http");
    attempt.subscription(true);
    attempt.update(&meter, Some(200), Some("success"));
    drop(attempt);
    let mut plain = trace.attempt("fixture-provider", true, "http");
    plain.update(&Meter::default(), Some(200), Some("success"));
    drop(plain);
    let saved = trace.0.attempts.lock().clone();
    assert_eq!(saved[0].tool_use.as_ref().map(|t| t.web_search), Some(2));
    assert!(saved[0].subscription);
    // A response that counted nothing keeps nothing.
    assert_eq!(saved[1].tool_use, None);
    assert!(!saved[1].subscription);

    // Summarized together, the counts add up and a subscription stays one
    // only where both were.
    let mut first = saved[0].clone();
    let mut second = saved[0].clone();
    second.tool_use.as_mut().unwrap().evidence = Evidence::Partial;
    assert!(first.same_dimensions(&second));
    assert!(!first.same_dimensions(&saved[1]));
    first.compact(second);
    let summed = first.tool_use.clone().unwrap();
    assert_eq!(summed.web_search, 4);
    assert_eq!(summed.evidence, Evidence::Partial);
    first.compact(saved[1].clone());
    assert!(!first.subscription);
}
