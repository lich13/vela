//! A fetched page is an operation of its own, and a DeepSeek Harness search
//! or fetch is charged by the request only where its response holds what was
//! asked for. Both read the same from a database an earlier version wrote.
//!
//! Every fixture is synthetic and lives in a private temporary directory.

use super::{model::*, pricing::Pricing, query, storage_v12, store::Store, Service};
use rusqlite::Connection;
use std::path::Path;

const AT: i64 = 1_793_900_000_000;

fn request(id: &str, client: &str, operation: Operation, billable: Option<bool>) -> Record {
    Record {
        id: safe_id(id),
        client: client.into(),
        source: "proxy".into(),
        started_at: AT,
        finished_at: Some(AT + 1000),
        completed: true,
        attempts: vec![Attempt {
            id: safe_id(&format!("{id}-attempt")),
            provider: Some("fixture-provider".into()),
            started_at: AT,
            duration_ms: 1000,
            status: Some(200),
            outcome: "success".into(),
            operation,
            billable,
            ..Default::default()
        }],
        ..Default::default()
    }
}
fn model_request(id: &str, operation: Operation) -> Record {
    let mut record = request(id, "dsh", operation, None);
    let attempt = &mut record.attempts[0];
    attempt.requested_model = Some("fixture-model".into());
    attempt.response_model = Some("fixture-model".into());
    attempt.pricing_model = Some("fixture-model".into());
    attempt.tokens = Tokens {
        input: Some(100),
        output: Some(20),
        ..Default::default()
    };
    record
}
fn version(dir: &Path) -> i64 {
    Connection::open(dir.join("usage.sqlite"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}
/// The ids of the requests a filter on `operation` lists, in order.
fn listed(store: &Store, operation: &str) -> Vec<String> {
    let mut ids: Vec<_> = store
        .logs(&Filter {
            operation: Some(operation.into()),
            ..Filter::default()
        })
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.id)
        .collect();
    ids.sort();
    ids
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
fn ids(names: &[&str]) -> Vec<String> {
    let mut ids: Vec<_> = names.iter().map(|name| safe_id(name)).collect();
    ids.sort();
    ids
}

#[test]
fn a_fetch_is_spelt_and_grouped_under_its_own_name() {
    assert_eq!(Operation::WebFetch.as_str(), "web_fetch");
    assert_eq!(
        serde_json::to_value(Operation::WebFetch).unwrap(),
        "web_fetch"
    );
    assert_eq!(
        serde_json::to_value(RoutingDecision::WebFetchTakeover).unwrap(),
        "web_fetch_takeover"
    );
    assert_eq!(
        serde_json::from_value::<RoutingDecision>("web_fetch_takeover".into()).unwrap(),
        RoutingDecision::WebFetchTakeover
    );
    let fetch = request("fetch", "dsh", Operation::WebFetch, Some(true));
    assert_eq!(fetch.attempts[0].grouping_model(), Some("web_fetch"));
    // The paths of the tools belong to one client, so a path alone names
    // neither of them.
    for path in ["/v1/tools/search", "/v1/tools/fetch"] {
        assert_eq!(Operation::for_path(path), Operation::Model);
    }
    // An attempt that never looked says nothing of it.
    let plain =
        serde_json::to_value(&model_request("plain", Operation::Model).attempts[0]).unwrap();
    assert!(plain.get("billable").is_none());
    assert_eq!(
        serde_json::to_value(&fetch.attempts[0]).unwrap()["billable"],
        true
    );
}

#[test]
fn a_dsh_search_or_fetch_is_charged_only_for_a_response_that_holds_something() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut settings = service.settings();
    settings.multiplier = "2".into();
    service.configure(settings).unwrap();

    for (operation, name, version) in [
        (Operation::WebSearch, "web_search", "web-search-v1"),
        (Operation::WebFetch, "web_fetch", "web-fetch-v1"),
    ] {
        for (billable, quantity, cost) in [(Some(true), 1, "0.0015"), (Some(false), 0, "0")] {
            let trace = service.begin_operation("dsh", None, operation, None);
            let mut attempt = trace.attempt("fixture-provider", false, "http");
            attempt.update(
                &Meter {
                    billable,
                    ..Meter::default()
                },
                Some(200),
                Some("success"),
            );
            // A later reading that did not look leaves what was seen.
            attempt.update(&Meter::default(), None, None);
            drop(attempt);
            let saved = trace.0.attempts.lock().last().cloned().unwrap();
            assert_eq!(saved.billable, billable);
            assert_eq!(saved.grouping_model(), Some(name));
            let price = saved.price.as_ref().unwrap();
            assert_eq!(
                (price.model.as_str(), price.version.as_str()),
                (name, version)
            );
            assert_eq!(price.cost, cost, "{name} {billable:?}");
            assert_eq!(
                price.rates.get("cost_per_request").map(String::as_str),
                Some("0.00075")
            );
            assert_eq!(price.rates.len(), 1);
            let basis = price.basis.as_ref().unwrap();
            assert_eq!(basis["operation"], name);
            assert_eq!(basis["quantity"], quantity);
            assert_eq!(basis["cost_per_request"], "0.00075");

            let row = Record {
                client: "dsh".into(),
                source: "proxy".into(),
                completed: true,
                attempts: vec![saved],
                ..Record::default()
            };
            let mut totals = Totals::default();
            totals.add_record(&row);
            // Served for nothing is priced: it is not a request without a price.
            assert_eq!((totals.requests, totals.unpriced), (1, 0));
            assert_eq!(decimal(&totals.cost), decimal(cost));
        }
        // A request that failed, was limited away or never answered has no price.
        for (status, outcome) in [
            (Some(429), "rejected"),
            (Some(500), "failure"),
            (Some(404), "rejected"),
            (Some(200), "cancelled"),
            (None, "failure"),
        ] {
            let trace = service.begin_operation("dsh", None, operation, None);
            let mut attempt = trace.attempt("fixture-provider", false, "http");
            attempt.update(&Meter::default(), status, Some(outcome));
            drop(attempt);
            let saved = trace.0.attempts.lock().last().cloned().unwrap();
            assert!(saved.price.is_none(), "{name} {status:?} {outcome}");
        }
    }
}

#[test]
fn a_codex_search_costs_what_it_did_whatever_its_response_holds() {
    let codex = |operation, billable| {
        request("codex", "codex", operation, billable).attempts[0].request_price("codex")
    };
    for billable in [None, Some(true), Some(false)] {
        let price = codex(Operation::WebSearch, billable).unwrap();
        // Nothing looks into a Codex search, so `billable` is `None` there;
        // the price of the request is the same cent either way it is read.
        assert_eq!(
            price.rates.get("cost_per_request").map(String::as_str),
            Some("0.01")
        );
        assert_eq!(
            (price.version.as_str(), price.model.as_str()),
            ("web-search-v1", "web_search")
        );
        if billable != Some(false) {
            assert_eq!(price.cost, "0.01");
            assert_eq!(
                price.basis,
                Some(serde_json::json!({
                    "operation": "web_search", "unit": "request", "quantity": 1,
                    "cost_per_request": "0.01"
                }))
            );
        }
    }
    // Only DeepSeek Harness has a fetch to charge for.
    assert!(codex(Operation::WebFetch, Some(true)).is_none());
    assert_eq!(Operation::WebFetch.request_rate("codex"), None);
    assert_eq!(Operation::WebFetch.request_rate("dsh"), Some("0.00075"));
    assert_eq!(Operation::WebSearch.request_rate("dsh"), Some("0.00075"));
    assert_eq!(Operation::WebSearch.request_rate("claude"), Some("0.01"));
    assert_eq!(Operation::Model.request_rate("dsh"), None);
}

#[test]
fn history_without_a_price_gets_the_one_a_live_request_gets() {
    let dir = tempfile::tempdir().unwrap();
    let pricing = Pricing::new(&dir.path().join("prices")).unwrap();
    let mut failed = request("fetch-failed", "dsh", Operation::WebFetch, None);
    failed.attempts[0].status = Some(502);
    failed.attempts[0].outcome = "failure".into();
    // A price a request already has is what it was charged: it stays.
    let mut priced = request("search-priced", "dsh", Operation::WebSearch, Some(true));
    priced.attempts[0].price = priced.attempts[0].request_price("codex");
    let rows = [
        request("search", "dsh", Operation::WebSearch, Some(true)),
        request("search-empty", "dsh", Operation::WebSearch, Some(false)),
        request("fetch", "dsh", Operation::WebFetch, Some(true)),
        request("fetch-empty", "dsh", Operation::WebFetch, Some(false)),
        request("codex-search", "codex", Operation::WebSearch, None),
        failed,
        priced,
    ];
    let expected = |row: &Record| {
        row.attempts[0]
            .price
            .clone()
            .or_else(|| row.attempts[0].request_price(&row.client))
            .map(|price| (price.cost, price.rates, price.version, price.model))
    };
    assert_eq!(expected(&rows[0]).unwrap().0, "0.00075");
    assert_eq!(expected(&rows[1]).unwrap().0, "0");
    assert_eq!(expected(&rows[2]).unwrap().0, "0.00075");
    assert_eq!(expected(&rows[3]).unwrap().0, "0");
    assert_eq!(expected(&rows[4]).unwrap().0, "0.01");
    assert!(expected(&rows[5]).is_none());
    assert_eq!(expected(&rows[6]).unwrap().0, "0.01");

    // Priced while its records are still kept one by one.
    let mut live = Store::open(&dir.path().join("live")).unwrap();
    live.write_batch(&rows, None).unwrap();
    live.backfill(&pricing).unwrap();
    for row in &rows {
        let saved = live.detail(&row.id).unwrap();
        assert_eq!(saved.attempts[0].billable, row.attempts[0].billable);
        assert_eq!(
            saved.attempts[0].price.clone().map(|price| (
                price.cost,
                price.rates,
                price.version,
                price.model
            )),
            expected(row),
            "{}",
            row.id
        );
    }
    let totals = live.dashboard(&Filter::default()).unwrap().totals;
    assert_eq!((totals.requests, totals.unpriced), (7, 1));
    assert_eq!(decimal(&totals.cost), decimal("0.0215"));

    // Priced after they went into a day's rollups: the sums are the same.
    let mut archived = Store::open(&dir.path().join("archived")).unwrap();
    archived.write_batch(&rows, None).unwrap();
    archived
        .archive_batch(&rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>())
        .unwrap();
    archived.backfill(&pricing).unwrap();
    let late = archived.dashboard(&Filter::default()).unwrap().totals;
    assert_eq!((late.requests, late.unpriced), (7, 1));
    assert_eq!(decimal(&late.cost), decimal("0.0215"));
}

#[test]
fn a_database_of_version_15_reads_as_it_did_and_keeps_fetches_apart() {
    let dir = tempfile::tempdir().unwrap();
    let old = [
        model_request("model", Operation::Model),
        model_request("compaction", Operation::Compaction),
        request("search", "dsh", Operation::WebSearch, None),
    ];
    let before = {
        let mut store = Store::open(dir.path()).unwrap();
        store.write_batch(&old, None).unwrap();
        let before: Vec<_> = old
            .iter()
            .map(|row| serde_json::to_value(store.detail(&row.id).unwrap()).unwrap())
            .collect();
        // What version 15 left behind: its view and its number.
        storage_v12::records_view_of_version_15(&store.connection);
        store
            .connection
            .pragma_update(None, "user_version", 15)
            .unwrap();
        before
    };
    assert_eq!(version(dir.path()), 15);

    let operations = |c: &Connection| -> Vec<(String, String)> {
        c.prepare("SELECT id,json_extract(body,'$.attempts[0].operation') FROM records ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    };
    let named = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        let mut named: Vec<_> = pairs
            .iter()
            .map(|(id, operation)| (safe_id(id), operation.to_string()))
            .collect();
        named.sort();
        named
    };
    // Opening it again takes it over, and so does every time after: once the
    // view is made anew nothing is left to do.
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(version(dir.path()), 17);
        for (row, before) in old.iter().zip(&before) {
            assert_eq!(
                &serde_json::to_value(store.detail(&row.id).unwrap()).unwrap(),
                before
            );
        }
        assert_eq!(
            operations(&store.connection),
            named(&[
                ("model", "model"),
                ("compaction", "compaction"),
                ("search", "web_search")
            ])
        );
    }

    let mut store = Store::open(dir.path()).unwrap();
    let mut fetch = request("fetch", "dsh", Operation::WebFetch, Some(true));
    fetch.attempts[0].routing_decision = Some(RoutingDecision::WebFetchTakeover);
    fetch.attempts[0].price = fetch.attempts[0].request_price("dsh");
    let mut search = request("search-new", "dsh", Operation::WebSearch, Some(false));
    search.attempts[0].routing_decision = Some(RoutingDecision::WebSearchTakeover);
    search.attempts[0].price = search.attempts[0].request_price("dsh");
    store.write_batch(&[fetch, search], None).unwrap();
    assert_eq!(
        operations(&store.connection),
        named(&[
            ("model", "model"),
            ("compaction", "compaction"),
            ("search", "web_search"),
            ("fetch", "web_fetch"),
            ("search-new", "web_search"),
        ])
    );

    let everything: Vec<String> = ids(&["model", "compaction", "search", "fetch", "search-new"]);
    for archived in [false, true] {
        if archived {
            store.archive_batch(&everything).unwrap();
        } else {
            // Kept one by one, each can be listed and read in full.
            assert_eq!(listed(&store, "web_fetch"), ids(&["fetch"]));
            assert_eq!(listed(&store, "web_search"), ids(&["search", "search-new"]));
            assert_eq!(listed(&store, "model"), ids(&["model"]));
            assert_eq!(listed(&store, "compaction"), ids(&["compaction"]));
            let saved = store.detail(&safe_id("fetch")).unwrap();
            let attempt = &saved.attempts[0];
            assert_eq!(attempt.operation, Operation::WebFetch);
            assert_eq!(
                attempt.routing_decision,
                Some(RoutingDecision::WebFetchTakeover)
            );
            assert_eq!(attempt.billable, Some(true));
            assert_eq!(attempt.price.as_ref().unwrap().cost, "0.00075");
            let saved = store.detail(&safe_id("search-new")).unwrap();
            assert_eq!(
                saved.attempts[0].routing_decision,
                Some(RoutingDecision::WebSearchTakeover)
            );
            assert_eq!(saved.attempts[0].price.as_ref().unwrap().cost, "0");
        }
        // A filter on searches does not take fetches in, nor the other way.
        assert_eq!(counted(&store, "web_fetch"), 1, "archived: {archived}");
        assert_eq!(counted(&store, "web_search"), 2, "archived: {archived}");
        assert_eq!(counted(&store, "model"), 1, "archived: {archived}");
        assert_eq!(counted(&store, "compaction"), 1, "archived: {archived}");

        // Ranked by model, each tool stands under its own name beside the
        // models; where only models are wanted neither is one.
        let mut groups: Vec<_> = store
            .dashboard(&Filter::default())
            .unwrap()
            .models
            .into_iter()
            .map(|group| (group.id, group.totals.requests))
            .collect();
        groups.sort();
        assert_eq!(
            groups,
            [
                ("fixture-model".to_string(), 2),
                ("web_fetch".to_string(), 1),
                ("web_search".to_string(), 2)
            ],
            "archived: {archived}"
        );
        assert_eq!(
            query::calculator_models(&store.connection, "dsh").unwrap(),
            ["fixture-model"],
            "archived: {archived}"
        );
    }
}
