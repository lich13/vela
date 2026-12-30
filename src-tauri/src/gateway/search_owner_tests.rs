//! Search ownership regressions.
//!
//! The fixture starts an ordinary provider and a provider that only accepts
//! new threads or compaction handoffs.  Search requests still carry a reliable
//! thread id, but must use the existing owner reservation without consuming
//! the compaction boundary or changing ownership. With a provider set to take
//! web searches, a search is that queue's first, and the ordinary queue's
//! once none of it served the search.
use super::*;
use crate::gateway::test_support::form;
use crate::usage::{
    model::{Filter, Operation, Record},
    Service,
};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::{Request, Response, StatusCode};
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use parking_lot::Mutex;
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, Semaphore};

const SEARCH_REQUEST: &[u8] = br#"{"model":"fixture-search-model","query":"fixture search"}"#;
const SEARCH_RESPONSE: &[u8] = br#"{"model":"fixture-search-model","results":[]}"#;
// A search's answer, however few its results: one without them is a provider
// that took the search and did not run it.
const ORDINARY_RESPONSE: &[u8] = br#"{"provider":"ordinary","results":[]}"#;
const METADATA_SEARCH_REQUEST: &[u8] = br#"{"id":"fixture-session-body-id","model":"gpt-5-codex","input":[{"role":"user","content":"fixture metadata search"}],"commands":[{"type":"web_search","query":"fixture"}]}"#;
const BODY_ID_SEARCH_REQUEST: &[u8] = br#"{"id":"fixture-v02513-metadata-thread","model":"gpt-5-codex","input":[{"role":"user","content":"fixture body id only"}],"commands":[{"type":"web_search","query":"fixture"}]}"#;
const METADATA_THREAD: &str = "fixture-v02513-metadata-thread";
const METADATA_HEADER: &str =
    r#"{"thread_id":"fixture-v02513-metadata-thread","turn_id":"fixture-turn","source":"codex"}"#;
const INVALID_METADATA: &str = "{\"thread_id\":\"fixture-invalid\"";

async fn search_request(
    gateway: &Gateway,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Response<super::super::replay::WireBody> {
    let client: Client<_, super::super::replay::WireBody> = Client::builder(TokioExecutor::new())
        .build(super::super::connector::Connector::new(
            Duration::from_secs(3),
            0,
        ));
    let (token, port) = {
        let state = gateway.0.inner.lock();
        (state.store.local_token.clone(), state.store.settings.port)
    };
    let mut request = Request::builder()
        .method("POST")
        .uri(format!("http://127.0.0.1:{port}{path}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    for (key, value) in headers {
        request = request.header(*key, *value);
    }
    let request = request
        .body(super::super::replay::full(body.to_vec()))
        .unwrap();
    super::super::test_support::english(client.request(request).await.unwrap()).await
}

async fn response_bytes(response: Response<super::super::replay::WireBody>) -> Bytes {
    tokio::time::timeout(Duration::from_secs(5), response.into_body().collect())
        .await
        .expect("fixture search response timed out")
        .unwrap()
        .to_bytes()
}

async fn assert_ordinary_search(gateway: &Gateway, headers: &[(&str, &str)], body: &[u8]) {
    let response = search_request(gateway, "/v1/alpha/search", headers, body).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_bytes(response).await, ORDINARY_RESPONSE);
}

fn metadata_headers(values: &[&str]) -> hyper::HeaderMap {
    let mut headers = hyper::HeaderMap::new();
    for value in values {
        headers.append(
            "x-codex-turn-metadata",
            hyper::header::HeaderValue::from_str(value).unwrap(),
        );
    }
    headers
}

fn usage_rows(usage: &Service) -> Vec<Record> {
    usage
        .query(|store| Ok(store.logs(&Filter::default())?.rows))
        .unwrap()
}

async fn wait_for_usage(usage: &Service, count: usize) -> Vec<Record> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let rows = usage_rows(usage);
            if rows.len() >= count {
                return rows;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "expected {count} usage rows, got {:?}",
            usage_rows(usage)
                .iter()
                .map(|r| (
                    r.attempts.len(),
                    r.final_attempt().map(|a| (&a.operation, &a.response_id))
                ))
                .collect::<Vec<_>>()
        )
    })
}

fn update_max(max: &AtomicUsize, current: usize) {
    let mut previous = max.load(Ordering::Acquire);
    while current > previous {
        match max.compare_exchange(previous, current, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => break,
            Err(next) => previous = next,
        }
    }
}

/// The models the owner serves: the conversation's, and those Codex's
/// searches name, which a list of models holds a search to as well.
const OWNER_MODELS: [&str; 3] = ["fixture-model", "fixture-search-model", "gpt-5-codex"];

fn configure_search_owner(gateway: &Gateway, dir: &tempfile::TempDir, owner: &str) {
    super::update(
        gateway,
        dir,
        Edit::PolicyProvider {
            id: owner.into(),
            allowed_models: Some(OWNER_MODELS.map(String::from).to_vec()),
            handoff_after_compaction: Some(true),
            take_new_threads: Some(true),
        },
    );
    super::update(
        gateway,
        dir,
        Edit::ConcurrencyProvider {
            id: owner.into(),
            max_concurrency: 1,
        },
    );
}

async fn seed_owner(
    dir: &tempfile::TempDir,
    gateway: &Gateway,
    thread: &str,
    owner: &str,
) -> (Service, String) {
    let usage = Service::new(dir.path());
    gateway.set_usage(usage.clone());
    super::start(gateway, dir).await;

    let seed = super::thread_request(gateway, "/v1/responses", thread, super::initial_body()).await;
    assert_eq!(seed.status(), StatusCode::OK);
    assert_eq!(
        super::response_bytes(seed).await,
        super::seed_response().as_bytes()
    );

    let thread_hash = crate::storage::digest(thread.as_bytes());
    assert_eq!(gateway.0.compaction.owner(&thread_hash), Some(owner.into()));
    assert!(gateway.0.compaction.boundary_matches(
        &thread_hash,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));
    (usage, thread_hash)
}

#[tokio::test]
async fn search_paths_follow_handoff_owner_and_charge_once() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let owner_bodies = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let owner_hit_count = owner_hits.clone();
    let owner_seen = owner_bodies.clone();
    let owner_port = super::serve(move |request| {
        let owner_hit_count = owner_hit_count.clone();
        let owner_seen = owner_seen.clone();
        async move {
            let path = request.uri().path().to_owned();
            let body = request.into_body().collect().await.unwrap().to_bytes();
            owner_hit_count.fetch_add(1, Ordering::SeqCst);
            owner_seen.lock().push(body.to_vec());
            if path.ends_with("/alpha/search") {
                super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let ordinary_hits = Arc::new(AtomicUsize::new(0));
    let ordinary_hit_count = ordinary_hits.clone();
    let ordinary_port = super::serve(move |request| {
        let ordinary_hit_count = ordinary_hit_count.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            ordinary_hit_count.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(ORDINARY_RESPONSE), None)
        }
    })
    .await;

    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{ordinary_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let owner = ids[1].clone();
    configure_search_owner(&gateway, &dir, &owner);
    assert!(gateway
        .view()
        .providers
        .iter()
        .find(|provider| provider.id == owner)
        .is_some_and(|provider| {
            provider.handoff_after_compaction && provider.take_new_threads
        }));
    let thread = "fixture-v02513-search-owner";
    let (usage, thread_hash) = seed_owner(&dir, &gateway, thread, &owner).await;

    for (index, path) in ["/v1/alpha/search", "/alpha/search"]
        .into_iter()
        .enumerate()
    {
        let response =
            search_request(&gateway, path, &[("thread-id", thread)], SEARCH_REQUEST).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response_bytes(response).await, SEARCH_RESPONSE, "{path}");
        assert_eq!(
            gateway.0.compaction.owner(&thread_hash),
            Some(owner.clone()),
            "{path}"
        );
        assert!(
            gateway.0.compaction.boundary_matches(
                &thread_hash,
                Some(&crate::storage::digest(super::WINDOW.as_bytes()))
            ),
            "{path}"
        );

        let rows = wait_for_usage(&usage, index + 2).await;
        let searches = rows
            .iter()
            .filter(|row| {
                row.final_attempt().is_some_and(|attempt| {
                    attempt.operation == Operation::WebSearch
                        && attempt.provider.as_deref() == Some(owner.as_str())
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(searches.len(), index + 1, "{path}");
        let search = searches.last().unwrap();
        let attempt = search.final_attempt().unwrap();
        assert_eq!(attempt.status, Some(200), "{path}");
        assert_eq!(
            attempt.price.as_ref().map(|price| price.model.as_str()),
            Some("web_search")
        );
        assert_eq!(search.cost().unwrap().to_string(), "0.01", "{path}");
    }

    assert_eq!(ordinary_hits.load(Ordering::SeqCst), 0);
    assert_eq!(owner_hits.load(Ordering::SeqCst), 3);
    assert_eq!(
        *owner_bodies.lock(),
        vec![
            super::initial_body(),
            SEARCH_REQUEST.to_vec(),
            SEARCH_REQUEST.to_vec(),
        ]
    );
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn search_owner_requests_never_exceed_max_concurrency() {
    let events = Arc::new(Mutex::new(Vec::<(&'static str, Vec<u8>)>::new()));
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel::<&'static str>();
    let release = Arc::new(Semaphore::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let owner_events = events.clone();
    let owner_entered = entered_tx.clone();
    let owner_release = release.clone();
    let owner_active = active.clone();
    let owner_max = max_active.clone();
    let owner_port = super::serve(move |request| {
        let owner_events = owner_events.clone();
        let owner_entered = owner_entered.clone();
        let owner_release = owner_release.clone();
        let owner_active = owner_active.clone();
        let owner_max = owner_max.clone();
        async move {
            let path = request.uri().path().to_owned();
            let body = request.into_body().collect().await.unwrap().to_bytes();
            if path.ends_with("/alpha/search") {
                let current = owner_active.fetch_add(1, Ordering::AcqRel) + 1;
                update_max(&owner_max, current);
                owner_events.lock().push(("owner", body.to_vec()));
                owner_entered.send("owner").unwrap();
                owner_release.acquire().await.unwrap().forget();
                owner_active.fetch_sub(1, Ordering::AcqRel);
                super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let ordinary_hits = Arc::new(AtomicUsize::new(0));
    let ordinary_events = events.clone();
    let ordinary_entered = entered_tx.clone();
    let ordinary_hit_count = ordinary_hits.clone();
    let ordinary_port = super::serve(move |request| {
        let ordinary_events = ordinary_events.clone();
        let ordinary_entered = ordinary_entered.clone();
        let ordinary_hit_count = ordinary_hit_count.clone();
        async move {
            let body = request.into_body().collect().await.unwrap().to_bytes();
            ordinary_hit_count.fetch_add(1, Ordering::SeqCst);
            ordinary_events.lock().push(("ordinary", body.to_vec()));
            ordinary_entered.send("ordinary").unwrap();
            super::json_response(StatusCode::OK, Bytes::from_static(ORDINARY_RESPONSE), None)
        }
    })
    .await;

    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{ordinary_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let ordinary = ids[0].clone();
    let owner = ids[1].clone();
    configure_search_owner(&gateway, &dir, &owner);
    let thread = "fixture-v02513-search-concurrency";
    let _ = seed_owner(&dir, &gateway, thread, &owner).await;

    let first_gateway = gateway.clone();
    let second_gateway = gateway.clone();
    let first = tokio::spawn(async move {
        search_request(
            &first_gateway,
            "/v1/alpha/search",
            &[("thread-id", thread)],
            SEARCH_REQUEST,
        )
        .await
    });
    let second = tokio::spawn(async move {
        search_request(
            &second_gateway,
            "/alpha/search",
            &[("thread-id", thread)],
            SEARCH_REQUEST,
        )
        .await
    });

    let first_route = tokio::time::timeout(Duration::from_secs(5), entered_rx.recv())
        .await
        .expect("first concurrent search did not reach a fixture")
        .expect("fixture event channel closed");
    assert_eq!(first_route, "owner");
    tokio::time::timeout(Duration::from_secs(5), async {
        while gateway.view().waiting_requests != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("second search must queue behind the active owner request");
    assert_eq!(active.load(Ordering::Acquire), 1);
    release.add_permits(1);
    let second_route = tokio::time::timeout(Duration::from_secs(5), entered_rx.recv())
        .await
        .expect("second concurrent search did not reach a fixture")
        .expect("fixture event channel closed");
    assert_eq!(second_route, "owner");
    release.add_permits(1);

    let first_response = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("first concurrent search timed out")
        .unwrap();
    let second_response = tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .expect("second concurrent search timed out")
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);
    assert_eq!(second_response.status(), StatusCode::OK);
    assert_eq!(events.lock().len(), 2);
    assert_eq!(ordinary, ids[0]);
    assert_eq!(ordinary_hits.load(Ordering::SeqCst), 0);
    assert!(max_active.load(Ordering::Acquire) <= 1);
    assert!(events
        .lock()
        .iter()
        .all(|(provider, body)| *provider == "owner" && body.as_slice() == SEARCH_REQUEST));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn search_without_thread_or_with_conflicting_thread_does_not_borrow_reserved_owner() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let owner_hit_count = owner_hits.clone();
    let owner_port = super::serve(move |request| {
        let owner_hit_count = owner_hit_count.clone();
        async move {
            let path = request.uri().path().to_owned();
            let _ = request.into_body().collect().await.unwrap();
            owner_hit_count.fetch_add(1, Ordering::SeqCst);
            if path.ends_with("/alpha/search") {
                super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let ordinary_hits = Arc::new(AtomicUsize::new(0));
    let ordinary_hit_count = ordinary_hits.clone();
    let ordinary_port = super::serve(move |request| {
        let ordinary_hit_count = ordinary_hit_count.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            ordinary_hit_count.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(ORDINARY_RESPONSE), None)
        }
    })
    .await;

    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{ordinary_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let ordinary = ids[0].clone();
    let owner = ids[1].clone();
    configure_search_owner(&gateway, &dir, &owner);
    let thread = "fixture-v02513-search-negative";
    let (usage, thread_hash) = seed_owner(&dir, &gateway, thread, &owner).await;

    let no_thread = search_request(&gateway, "/v1/alpha/search", &[], SEARCH_REQUEST).await;
    assert_eq!(no_thread.status(), StatusCode::OK);
    assert_eq!(response_bytes(no_thread).await, ORDINARY_RESPONSE);

    let conflicting = search_request(
        &gateway,
        "/alpha/search",
        &[
            ("thread-id", thread),
            ("thread-id", "fixture-conflicting-thread"),
        ],
        SEARCH_REQUEST,
    )
    .await;
    assert_eq!(conflicting.status(), StatusCode::OK);
    assert_eq!(response_bytes(conflicting).await, ORDINARY_RESPONSE);

    assert_eq!(owner_hits.load(Ordering::SeqCst), 1);
    assert_eq!(ordinary_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        gateway.0.compaction.owner(&thread_hash),
        Some(owner.clone())
    );
    assert!(gateway.0.compaction.boundary_matches(
        &thread_hash,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));

    let rows = wait_for_usage(&usage, 3).await;
    let searches = rows
        .iter()
        .filter(|row| {
            row.final_attempt().is_some_and(|attempt| {
                attempt.operation == Operation::WebSearch
                    && attempt.provider.as_deref() == Some(ordinary.as_str())
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(searches.len(), 2);
    for search in searches {
        assert_eq!(search.cost().unwrap().to_string(), "0.01");
    }
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn search_failure_falls_back_without_moving_owner_or_retaining_fallback() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let seen = owner_hits.clone();
    let owner_port = super::serve(move |request| {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            let search = request.uri().path().ends_with("/alpha/search");
            let _ = request.into_body().collect().await.unwrap();
            if search {
                super::json_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    json!({"error":{"reason":"DAILY_LIMIT_EXCEEDED"}}).to_string(),
                    None,
                )
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let fallback_hits = Arc::new(AtomicUsize::new(0));
    let seen = fallback_hits.clone();
    let fallback_port = super::serve(move |request| {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                request.into_body().collect().await.unwrap().to_bytes(),
                SEARCH_REQUEST
            );
            super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
        }
    })
    .await;
    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{fallback_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    configure_search_owner(&gateway, &dir, &ids[1]);
    let thread = "fixture-v02513-search-fallback";
    let (usage, digest) = seed_owner(&dir, &gateway, thread, &ids[1]).await;
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        search_request(
            &gateway,
            "/v1/alpha/search",
            &[("thread-id", thread)],
            SEARCH_REQUEST,
        ),
    )
    .await
    .expect("explicit quota rejection must not enter capacity waiting");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);
    let rows = wait_for_usage(&usage, 2).await;
    let record = rows
        .iter()
        .find(|r| {
            r.final_attempt()
                .is_some_and(|a| a.operation == Operation::WebSearch)
        })
        .unwrap();
    assert_eq!(record.attempts.len(), 2);
    assert_eq!(
        record.attempts[0].provider.as_deref(),
        Some(ids[1].as_str())
    );
    assert_eq!(
        record.attempts[1].provider.as_deref(),
        Some(ids[0].as_str())
    );
    assert_eq!(owner_hits.load(Ordering::SeqCst), 2);
    assert_eq!(fallback_hits.load(Ordering::SeqCst), 1);
    assert_eq!(gateway.0.compaction.owner(&digest), Some(ids[1].clone()));
    assert!(gateway.0.compaction.boundary_matches(
        &digest,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn metadata_only_search_follows_owner_and_preserves_wire_metadata() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let owner_bodies = Arc::new(Mutex::new(Vec::<(Vec<u8>, Vec<Vec<u8>>)>::new()));
    let owner_hit_count = owner_hits.clone();
    let owner_seen = owner_bodies.clone();
    let owner_port = super::serve(move |request| {
        let owner_hit_count = owner_hit_count.clone();
        let owner_seen = owner_seen.clone();
        async move {
            let path = request.uri().path().to_owned();
            let metadata = request
                .headers()
                .get_all("x-codex-turn-metadata")
                .iter()
                .map(|value| value.as_bytes().to_vec())
                .collect::<Vec<_>>();
            let body = request.into_body().collect().await.unwrap().to_bytes();
            owner_hit_count.fetch_add(1, Ordering::SeqCst);
            owner_seen.lock().push((body.to_vec(), metadata));
            if path.ends_with("/alpha/search") {
                super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let ordinary_hits = Arc::new(AtomicUsize::new(0));
    let ordinary_hit_count = ordinary_hits.clone();
    let ordinary_port = super::serve(move |request| {
        let ordinary_hit_count = ordinary_hit_count.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            ordinary_hit_count.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(ORDINARY_RESPONSE), None)
        }
    })
    .await;

    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{ordinary_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let owner = ids[1].clone();
    configure_search_owner(&gateway, &dir, &owner);
    let (usage, thread_hash) = seed_owner(&dir, &gateway, METADATA_THREAD, &owner).await;

    let response = search_request(
        &gateway,
        "/v1/alpha/search",
        &[("x-codex-turn-metadata", METADATA_HEADER)],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);

    assert_eq!(
        gateway.0.compaction.owner(&thread_hash),
        Some(owner.clone())
    );
    assert!(gateway.0.compaction.boundary_matches(
        &thread_hash,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));

    assert_eq!(ordinary_hits.load(Ordering::SeqCst), 0);
    assert_eq!(owner_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        *owner_bodies.lock(),
        vec![
            (super::initial_body(), Vec::new()),
            (
                METADATA_SEARCH_REQUEST.to_vec(),
                vec![METADATA_HEADER.as_bytes().to_vec()]
            ),
        ]
    );

    let rows = wait_for_usage(&usage, 2).await;
    let searches = rows
        .iter()
        .filter(|row| {
            row.final_attempt().is_some_and(|attempt| {
                attempt.operation == Operation::WebSearch
                    && attempt.provider.as_deref() == Some(owner.as_str())
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(searches.len(), 1);
    let search = searches[0];
    let attempt = search.final_attempt().unwrap();
    assert_eq!(attempt.status, Some(200));
    assert_eq!(
        attempt.price.as_ref().map(|price| price.model.as_str()),
        Some("web_search")
    );
    assert_eq!(search.cost().unwrap().to_string(), "0.01");
    assert_eq!(
        attempt
            .routing_evidence
            .as_ref()
            .and_then(|evidence| evidence.identity),
        Some(crate::usage::model::ThreadIdentity::Reliable)
    );
    gateway.stop().await.unwrap();
}

#[test]
fn search_metadata_identity_rejects_unsafe_shapes() {
    use crate::usage::model::ThreadIdentity;

    let mut cases = vec![
        (
            "reliable-header-conflict",
            metadata_headers(&[r#"{"thread_id":"fixture-other-thread"}"#]),
        ),
        (
            "duplicate-json-thread-id",
            metadata_headers(&[r#"{"thread_id":"fixture-a","thread_id":"fixture-b"}"#]),
        ),
        (
            "contradictory-metadata-headers",
            metadata_headers(&[
                r#"{"thread_id":"fixture-a"}"#,
                r#"{"thread_id":"fixture-b"}"#,
            ]),
        ),
        (
            "non-string-thread-id",
            metadata_headers(&[r#"{"thread_id":42}"#]),
        ),
        (
            "empty-thread-id",
            metadata_headers(&[r#"{"thread_id":""}"#]),
        ),
        (
            "control-character-thread-id",
            metadata_headers(&[r#"{"thread_id":"fixture-\u0001"}"#]),
        ),
        ("invalid-json", metadata_headers(&[INVALID_METADATA])),
    ];
    cases[0].1.insert(
        "thread-id",
        hyper::header::HeaderValue::from_static(METADATA_THREAD),
    );
    let oversized_thread = "x".repeat(64 * 1024);
    let oversized_metadata = format!(r#"{{"thread_id":"{oversized_thread}"}}"#);
    cases.push((
        "oversized-metadata-header",
        metadata_headers(&[oversized_metadata.as_str()]),
    ));
    let oversized_thread_id = "x".repeat(257);
    let oversized_thread_id_metadata = format!(r#"{{"thread_id":"{oversized_thread_id}"}}"#);
    cases.push((
        "oversized-thread-id",
        metadata_headers(&[oversized_thread_id_metadata.as_str()]),
    ));

    for (name, headers) in cases {
        assert_eq!(
            crate::gateway::compaction::search_identity(&headers),
            (None, ThreadIdentity::Conflict),
            "metadata case {name} must not produce a reliable identity"
        );
    }

    let mut metadata_with_legacy = metadata_headers(&[METADATA_HEADER]);
    metadata_with_legacy.insert(
        "session_id",
        hyper::header::HeaderValue::from_static("fixture-legacy-session"),
    );
    assert_eq!(
        crate::gateway::compaction::search_identity(&metadata_with_legacy),
        (
            Some(crate::storage::digest(METADATA_THREAD.as_bytes())),
            ThreadIdentity::Reliable
        )
    );

    let mut modern_session = hyper::HeaderMap::new();
    modern_session.insert(
        "session-id",
        hyper::header::HeaderValue::from_static("fixture-modern-session"),
    );
    assert_eq!(
        crate::gateway::compaction::search_identity(&modern_session),
        (None, ThreadIdentity::Missing)
    );

    let mut legacy_session = hyper::HeaderMap::new();
    legacy_session.insert(
        "session_id",
        hyper::header::HeaderValue::from_static("fixture-legacy-session"),
    );
    assert_eq!(
        crate::gateway::compaction::search_identity(&legacy_session),
        (
            Some(crate::storage::digest(b"fixture-legacy-session")),
            ThreadIdentity::LegacySession
        )
    );
}

#[tokio::test]
async fn invalid_search_metadata_and_body_id_never_borrow_owner() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let owner_hit_count = owner_hits.clone();
    let owner_port = super::serve(move |request| {
        let owner_hit_count = owner_hit_count.clone();
        async move {
            let path = request.uri().path().to_owned();
            let _ = request.into_body().collect().await.unwrap();
            owner_hit_count.fetch_add(1, Ordering::SeqCst);
            if path.ends_with("/alpha/search") {
                super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
            } else {
                super::json_response(StatusCode::OK, super::seed_response(), None)
            }
        }
    })
    .await;
    let ordinary_hits = Arc::new(AtomicUsize::new(0));
    let ordinary_hit_count = ordinary_hits.clone();
    let ordinary_port = super::serve(move |request| {
        let ordinary_hit_count = ordinary_hit_count.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            ordinary_hit_count.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(ORDINARY_RESPONSE), None)
        }
    })
    .await;

    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{ordinary_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let owner = ids[1].clone();
    configure_search_owner(&gateway, &dir, &owner);
    let (_usage, thread_hash) = seed_owner(&dir, &gateway, METADATA_THREAD, &owner).await;

    assert_ordinary_search(
        &gateway,
        &[
            ("thread-id", METADATA_THREAD),
            (
                "x-codex-turn-metadata",
                r#"{"thread_id":"fixture-other-thread"}"#,
            ),
        ],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(
        &gateway,
        &[(
            "x-codex-turn-metadata",
            r#"{"thread_id":"fixture-a","thread_id":"fixture-b"}"#,
        )],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(
        &gateway,
        &[
            ("x-codex-turn-metadata", r#"{"thread_id":"fixture-a"}"#),
            ("x-codex-turn-metadata", r#"{"thread_id":"fixture-b"}"#),
        ],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(
        &gateway,
        &[("x-codex-turn-metadata", r#"{"thread_id":42}"#)],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(
        &gateway,
        &[("x-codex-turn-metadata", r#"{"thread_id":""}"#)],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(
        &gateway,
        &[("x-codex-turn-metadata", INVALID_METADATA)],
        METADATA_SEARCH_REQUEST,
    )
    .await;
    assert_ordinary_search(&gateway, &[], BODY_ID_SEARCH_REQUEST).await;

    assert_eq!(owner_hits.load(Ordering::SeqCst), 1);
    assert_eq!(ordinary_hits.load(Ordering::SeqCst), 7);
    assert_eq!(gateway.0.compaction.owner(&thread_hash), Some(owner));
    assert!(gateway.0.compaction.boundary_matches(
        &thread_hash,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn search_lease_is_readonly_and_rejects_changed_owner_before_send() {
    let (_dir, gateway) = super::probing_fixture(vec![
        "https://owner.example.invalid/v1".into(),
        "https://receiver.example.invalid/v1".into(),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    let thread = crate::storage::digest(b"fixture-search-stale-lease");
    let boundary = crate::storage::digest(b"fixture-search-boundary");
    assert!(gateway
        .0
        .compaction
        .prepare_search(thread.clone())
        .unwrap()
        .is_none());
    let seed = gateway
        .0
        .compaction
        .prepare(thread.clone(), None, true, &ids)
        .unwrap();
    seed.complete(&ids[0], Some(&boundary));
    drop(seed);
    let search = gateway
        .0
        .compaction
        .prepare_search(thread.clone())
        .unwrap()
        .unwrap();
    assert!(search.request_only());
    assert!(!search.handoff);
    search.output_started(&ids[0]);
    search.complete(
        &ids[1],
        Some(&crate::storage::digest(b"untrusted-search-boundary")),
    );
    assert_eq!(gateway.0.compaction.owner(&thread), Some(ids[0].clone()));
    assert!(gateway
        .0
        .compaction
        .boundary_matches(&thread, Some(&boundary)));
    let transfer = gateway
        .0
        .compaction
        .prepare(
            thread.clone(),
            Some(&boundary),
            true,
            &[ids[1].clone(), ids[0].clone()],
        )
        .unwrap();
    assert!(transfer.handoff);
    transfer.complete(&ids[1], None);
    let error = search
        .admit_request(
            &gateway,
            &gateway.route(&ids[0]).unwrap().provider,
            &super::super::routing::Requirement::Resource,
            false,
        )
        .unwrap_err();
    assert_eq!(error.code, crate::errors::code::CONVERSATION_OWNERSHIP);
    drop(search);
    assert_eq!(gateway.0.compaction.owner(&thread), Some(ids[1].clone()));
}

#[tokio::test]
async fn a_search_taken_over_leaves_the_conversation_and_its_owner_alone() {
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let seen = owner_hits.clone();
    let owner_port = super::serve(move |request| {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            assert!(
                !request.uri().path().ends_with("/alpha/search"),
                "the owner takes no searches"
            );
            let _ = request.into_body().collect().await.unwrap();
            super::json_response(StatusCode::OK, super::seed_response(), None)
        }
    })
    .await;
    let taker_hits = Arc::new(AtomicUsize::new(0));
    let seen = taker_hits.clone();
    let taker_port = super::serve(move |request| {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                request.into_body().collect().await.unwrap().to_bytes(),
                SEARCH_REQUEST
            );
            super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
        }
    })
    .await;
    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{owner_port}/v1"),
        format!("http://127.0.0.1:{taker_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    super::update(&gateway, &dir, searching(&gateway, &ids[1], false));
    configure_search_owner(&gateway, &dir, &ids[0]);
    let thread = "fixture-v02513-search-fallback";
    let (usage, digest) = seed_owner(&dir, &gateway, thread, &ids[0]).await;
    for _ in 0..2 {
        let response = search_request(
            &gateway,
            "/v1/alpha/search",
            &[("thread-id", thread)],
            SEARCH_REQUEST,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);
    }
    let rows = wait_for_usage(&usage, 3).await;
    let searches: Vec<_> = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .filter(|attempt| attempt.operation == Operation::WebSearch)
        .collect();
    assert_eq!(searches.len(), 2);
    for attempt in searches {
        assert_eq!(attempt.provider.as_deref(), Some(ids[1].as_str()));
        assert_eq!(
            attempt.routing_decision,
            Some(crate::usage::model::RoutingDecision::WebSearchTakeover)
        );
    }
    assert_eq!(owner_hits.load(Ordering::SeqCst), 1);
    assert_eq!(taker_hits.load(Ordering::SeqCst), 2);
    assert_eq!(gateway.0.compaction.owner(&digest), Some(ids[0].clone()));
    assert!(gateway.0.compaction.boundary_matches(
        &digest,
        Some(&crate::storage::digest(super::WINDOW.as_bytes()))
    ));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn search_safety_rejection_is_not_sent_to_another_provider() {
    let owner = super::serve(|request| async move {
        if !request.uri().path().ends_with("/alpha/search") {
            return super::json_response(StatusCode::OK, super::seed_response(), None);
        }
        super::json_response(
            StatusCode::FORBIDDEN,
            json!({"error":{"code":"content_policy_violation"}}).to_string(),
            None,
        )
    })
    .await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let other = super::serve(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        async { super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None) }
    })
    .await;
    // No provider takes searches: the search is the ordinary queue's.
    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{owner}/v1"),
        format!("http://127.0.0.1:{other}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    configure_search_owner(&gateway, &dir, &ids[0]);
    let thread = "fixture-search-safety";
    seed_owner(&dir, &gateway, thread, &ids[0]).await;
    let response = search_request(
        &gateway,
        "/v1/alpha/search",
        &[("thread-id", thread)],
        SEARCH_REQUEST,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_visits_its_takers_in_list_order_and_the_ordinary_queue_after_them() {
    for all_fail in [false, true] {
        let hits = Arc::new(Mutex::new(vec![0usize; 3]));
        let mut bases = vec![];
        for index in 0..3 {
            let hits = hits.clone();
            let port = super::serve(move |request| {
                let hits = hits.clone();
                async move {
                    hits.lock()[index] += 1;
                    let search = request.uri().path().ends_with("/alpha/search");
                    let _ = request.into_body().collect().await.unwrap();
                    assert!(
                        index != 0 || !search || all_fail,
                        "the ordinary queue received a search a taker served"
                    );
                    if !search || index == 0 || (index == 2 && !all_fail) {
                        super::json_response(
                            StatusCode::OK,
                            Bytes::from_static(SEARCH_RESPONSE),
                            None,
                        )
                    } else {
                        super::json_response(StatusCode::BAD_GATEWAY, "{}", None)
                    }
                }
            })
            .await;
            bases.push(format!("http://127.0.0.1:{port}/v1"));
        }
        let (dir, gateway) = super::probing_fixture(bases).await;
        let ids = super::provider_ids(&gateway);
        for id in &ids[1..] {
            super::update(&gateway, &dir, searching(&gateway, id, false));
        }
        let mut settings = gateway.0.inner.lock().store.settings.clone();
        settings.max_retries = 0;
        super::update(&gateway, &dir, Edit::Settings { settings });
        super::start(&gateway, &dir).await;
        // A search every taker failed is the ordinary queue's, whose first
        // provider serves it.
        let response = search_request(&gateway, "/alpha/search", &[], SEARCH_REQUEST).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);
        let ordinary = usize::from(all_fail);
        assert_eq!(*hits.lock(), [ordinary, 1, 1]);
        // A provider that takes searches is still one of the ordinary queue:
        // with the first provider out of it, the conversation is theirs.
        super::update(
            &gateway,
            &dir,
            Edit::QueueProvider {
                id: ids[0].clone(),
                queued: false,
            },
        );
        let response = search_request(
            &gateway,
            "/v1/responses",
            &[],
            br#"{"model":"fixture-model","input":"fixture"}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let _ = response_bytes(response).await;
        assert_eq!(*hits.lock(), [ordinary, 2, 1]);
        gateway.stop().await.unwrap();
    }
}

#[tokio::test]
async fn an_endless_search_taker_retries_a_rate_limit_where_it_was() {
    let hits = Arc::new(Mutex::new(vec![0usize; 3]));
    let mut bases = vec![];
    for index in 0..3 {
        let hits = hits.clone();
        let port = super::serve(move |request| {
            let hits = hits.clone();
            async move {
                let n = {
                    let mut hits = hits.lock();
                    hits[index] += 1;
                    hits[index]
                };
                let _ = request.into_body().collect().await.unwrap();
                if index == 1 && n == 1 {
                    super::json_response(
                        StatusCode::TOO_MANY_REQUESTS,
                        json!({"error":{"type":"rate_limit_error","message":"rate limit"}})
                            .to_string(),
                        None,
                    )
                } else {
                    super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
                }
            }
        })
        .await;
        bases.push(format!("http://127.0.0.1:{port}/v1"));
    }
    let (dir, gateway) = super::probing_fixture(bases).await;
    let ids = super::provider_ids(&gateway);
    super::update(&gateway, &dir, searching(&gateway, &ids[1], true));
    super::update(&gateway, &dir, searching(&gateway, &ids[2], false));
    super::start(&gateway, &dir).await;
    let started = std::time::Instant::now();
    let response = search_request(&gateway, "/alpha/search", &[], SEARCH_REQUEST).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);
    // It waited its interval at the first taker: neither the next taker nor
    // the ordinary queue was asked.
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(*hits.lock(), [0, 2, 0]);
    gateway.stop().await.unwrap();
}

/// The edit that sets provider `id` to take web searches, in endless mode
/// with a second between retries when `endless`.
fn searching(gateway: &Gateway, id: &str, endless: bool) -> Edit {
    let provider = gateway
        .view()
        .providers
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    form(json!({
        "id": id,
        "baseUrl": provider.base_url,
        "token": "",
        "endlessMode": endless,
        "upstreamRetrySeconds": 1,
        "normalRetrySeconds": 1,
        "retryIntensity": 0,
        "limitRetrySeconds": 1,
        "limitRestSeconds": 0,
        "takeWebSearch": true,
    }))
}

#[tokio::test]
async fn unqueued_search_taker_never_intercepts_codex_search_or_blackholes_queue() {
    let main_hits = Arc::new(AtomicUsize::new(0));
    let seen_main = main_hits.clone();
    let main_port = super::serve(move |request| {
        let seen_main = seen_main.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            seen_main.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
        }
    })
    .await;
    let side_hits = Arc::new(AtomicUsize::new(0));
    let seen_side = side_hits.clone();
    let side_port = super::serve(move |request| {
        let seen_side = seen_side.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            seen_side.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
        }
    })
    .await;
    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{main_port}/v1"),
        format!("http://127.0.0.1:{side_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    super::update(&gateway, &dir, searching(&gateway, &ids[1], false));
    super::update(
        &gateway,
        &dir,
        Edit::QueueProvider {
            id: ids[1].clone(),
            queued: false,
        },
    );
    assert!(
        gateway.view().providers[1].take_web_search,
        "unqueueing keeps saved delegation flag for re-queue"
    );
    super::start(&gateway, &dir).await;

    let r1 = search_request(&gateway, "/v1/alpha/search", &[], SEARCH_REQUEST).await;
    assert_eq!(r1.status(), StatusCode::OK);
    let _ = response_bytes(r1).await;

    const RESPONSES_SEARCH: &[u8] = br#"{"model":"fixture-model","stream":false,"store":false,
      "tools":[{"type":"web_search"}],"input":"search fixture"}"#;
    let r2 = search_request(&gateway, "/v1/responses", &[], RESPONSES_SEARCH).await;
    assert_eq!(r2.status(), StatusCode::OK);
    let _ = response_bytes(r2).await;
    assert_eq!(main_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        side_hits.load(Ordering::SeqCst),
        0,
        "unqueued search taker must receive 0 requests"
    );

    // Re-queuing restores search takeover without re-saving the provider form.
    super::update(
        &gateway,
        &dir,
        Edit::QueueProvider {
            id: ids[1].clone(),
            queued: true,
        },
    );
    let r3 = search_request(&gateway, "/v1/alpha/search", &[], SEARCH_REQUEST).await;
    assert_eq!(r3.status(), StatusCode::OK);
    let _ = response_bytes(r3).await;
    assert_eq!(main_hits.load(Ordering::SeqCst), 2);
    assert_eq!(side_hits.load(Ordering::SeqCst), 1);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn standalone_search_after_former_thread_owner_unqueued_uses_new_thread_taker() {
    let new_thread_hits = Arc::new(AtomicUsize::new(0));
    let seen_new = new_thread_hits.clone();
    let new_port = super::serve(move |request| {
        let seen_new = seen_new.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            seen_new.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, Bytes::from_static(SEARCH_RESPONSE), None)
        }
    })
    .await;
    let owner_hits = Arc::new(AtomicUsize::new(0));
    let seen_owner = owner_hits.clone();
    let owner_port = super::serve(move |request| {
        let seen_owner = seen_owner.clone();
        async move {
            let _ = request.into_body().collect().await.unwrap();
            seen_owner.fetch_add(1, Ordering::SeqCst);
            super::json_response(StatusCode::OK, super::seed_response(), None)
        }
    })
    .await;
    let (dir, gateway) = super::probing_fixture(vec![
        format!("http://127.0.0.1:{new_port}/v1"),
        format!("http://127.0.0.1:{owner_port}/v1"),
    ])
    .await;
    let ids = super::provider_ids(&gateway);
    configure_search_owner(&gateway, &dir, &ids[1]);
    let thread = "fixture-unqueued-owner-search";
    let _ = seed_owner(&dir, &gateway, thread, &ids[1]).await;
    super::update(
        &gateway,
        &dir,
        Edit::TakeoverProvider {
            id: ids[0].clone(),
            handoff_after_compaction: None,
            take_new_threads: Some(true),
        },
    );
    super::update(
        &gateway,
        &dir,
        Edit::QueueProvider {
            id: ids[1].clone(),
            queued: false,
        },
    );

    let response = search_request(
        &gateway,
        "/v1/alpha/search",
        &[("thread-id", thread)],
        SEARCH_REQUEST,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_bytes(response).await, SEARCH_RESPONSE);
    assert_eq!(new_thread_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        owner_hits.load(Ordering::SeqCst),
        1,
        "unqueued former thread owner must not receive standalone search"
    );
    gateway.stop().await.unwrap();
}
