//! Requests for a special endpoint or hosted tool, end to end over loopback
//! upstreams: a provider that answers it has no such thing is passed over
//! and remembered, one that finds fault with the request answers the client
//! alone, and with no provider left the client is told so in its protocol.
use crate::gateway::{
    circuit::CircuitState,
    model::{Ability, AbilityMode, Edit},
    replay::{self, WireBody},
    test_support::{
        form,
        loopback::{fixture, json_response, provider_ids, serve, start, update},
    },
    Gateway,
};
use http_body_util::BodyExt;
use hyper::{header, Response, StatusCode};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

const SEARCH: &str = "/v1/alpha/search";
const SEARCH_REQUEST: &str = r#"{"model":"fixture-search-model","query":"fixture"}"#;
const SEARCH_RESPONSE: &str = r#"{"model":"fixture-search-model","results":[]}"#;
const NOT_FOUND: &str = "404 page not found";
const UNSUPPORTED: &str = "No provider in the queue serves this endpoint.";

/// An upstream that counts what it is sent and answers each with `answer`.
async fn upstream(
    answer: impl Fn() -> Response<WireBody> + Send + Sync + 'static,
) -> (u16, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let answer = Arc::new(answer);
    let port = serve({
        let hits = hits.clone();
        move |request| {
            let hits = hits.clone();
            let answer = answer.clone();
            async move {
                let _ = request.into_body().collect().await;
                hits.fetch_add(1, Ordering::SeqCst);
                answer()
            }
        }
    })
    .await;
    (port, hits)
}
fn text(status: u16, body: &'static str) -> Response<WireBody> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(replay::full(body))
        .unwrap()
}
fn found() -> Response<WireBody> {
    json_response(StatusCode::OK, SEARCH_RESPONSE, None)
}

async fn post(gateway: &Gateway, path: &str, body: &str) -> (u16, Value) {
    let token = gateway.0.inner.lock().store.local_token.clone();
    let port = gateway.view().listener.port;
    let response = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
        .post(format!("http://127.0.0.1:{port}{path}"))
        .bearer_auth(token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.to_owned())
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.bytes().await.unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value)
}

/// Until when the provider `id` is taken not to serve `ability`.
fn learned(gateway: &Gateway, id: &str, ability: Ability) -> Option<u64> {
    gateway
        .view()
        .providers
        .into_iter()
        .find(|p| p.id == id)
        .and_then(|p| p.abilities.get(&ability).copied())
        .and_then(|view| view.learned_unsupported_until)
}

/// Saves the provider `id` again with `fields` over its form.
fn set(gateway: &Gateway, dir: &tempfile::TempDir, id: &str, fields: Value) {
    let provider = gateway
        .view()
        .providers
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    let mut edit = json!({"id": id, "baseUrl": provider.base_url, "token": ""});
    edit.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    update(gateway, dir, form(edit));
}

async fn two(
    first: impl Fn() -> Response<WireBody> + Send + Sync + 'static,
    second: impl Fn() -> Response<WireBody> + Send + Sync + 'static,
) -> (
    tempfile::TempDir,
    Gateway,
    Vec<String>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
) {
    let (one, one_hits) = upstream(first).await;
    let (two, two_hits) = upstream(second).await;
    let (dir, gateway) = fixture(vec![
        format!("http://127.0.0.1:{one}/v1"),
        format!("http://127.0.0.1:{two}/v1"),
    ])
    .await;
    let ids = provider_ids(&gateway);
    (dir, gateway, ids, one_hits, two_hits)
}

#[tokio::test]
async fn a_provider_without_the_endpoint_is_passed_over_and_remembered() {
    let (dir, gateway, ids, one, two) = two(|| text(404, NOT_FOUND), found).await;
    start(&gateway, &dir).await;
    let (status, body) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
    assert_eq!((status, body["results"].clone()), (200, json!([])));
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    let until = learned(&gateway, &ids[0], Ability::AlphaSearch).expect("learned");
    let day = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 24 * 60 * 60 * 1000;
    assert!(until <= day && until + 60_000 > day, "{until} {day}");
    assert_eq!(learned(&gateway, &ids[1], Ability::AlphaSearch), None);
    // Nothing of it is held against the provider's health.
    let first = &gateway.view().providers[0];
    assert_eq!(first.health.state, CircuitState::Closed);
    assert_eq!(first.health.failures, 0);
    assert!(first.model_health.is_empty());
    // The next search goes where it is served at once.
    let (status, _) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
    assert_eq!(status, 200);
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 2)
    );
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_provider_set_on_is_passed_over_for_the_request_alone() {
    let (dir, gateway, ids, one, two) = two(|| text(404, NOT_FOUND), found).await;
    set(
        &gateway,
        &dir,
        &ids[0],
        json!({"abilities": {"alpha_search": "on"}}),
    );
    start(&gateway, &dir).await;
    for round in 1..=2 {
        let (status, _) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
        assert_eq!(status, 200);
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (round, round)
        );
    }
    let view = gateway.view().providers[0].abilities[&Ability::AlphaSearch];
    assert_eq!(view.mode, AbilityMode::On);
    assert_eq!(view.learned_unsupported_until, None);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn endless_mode_does_not_wait_out_an_endpoint_its_provider_lacks() {
    let (dir, gateway, ids, one, two) = two(|| text(501, "Not Implemented"), found).await;
    set(
        &gateway,
        &dir,
        &ids[0],
        json!({
            "endlessMode": true, "upstreamRetrySeconds": 1, "normalRetrySeconds": 1,
            "retryIntensity": 0, "limitRetrySeconds": 1, "limitRestSeconds": 0
        }),
    );
    start(&gateway, &dir).await;
    let (status, _) = tokio::time::timeout(
        Duration::from_secs(10),
        post(&gateway, SEARCH, SEARCH_REQUEST),
    )
    .await
    .expect("endless mode kept the search");
    assert_eq!(status, 200);
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    assert!(learned(&gateway, &ids[0], Ability::AlphaSearch).is_some());
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn with_no_provider_left_the_client_is_told_none_serves_it() {
    let sub2api = || {
        json_response(
            StatusCode::NOT_FOUND,
            r#"{"error":{"type":"invalid_request_error","message":"Codex alpha search is only available for OpenAI and Composite groups"}}"#,
            None,
        )
    };
    let (dir, gateway, _, one, two) = two(|| text(405, "Method Not Allowed"), sub2api).await;
    start(&gateway, &dir).await;
    for _ in 0..2 {
        let (status, body) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
        assert_eq!(status, 503);
        assert_eq!(
            body,
            json!({"error": {"type": "vela_gateway", "code": "NO_PROVIDER", "message": UNSUPPORTED}})
        );
    }
    // The second was told without asking either again.
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn what_says_nothing_of_the_endpoint_teaches_nothing() {
    // A 404 the gateway could not read through, and a conversation's 404:
    // the client has them as before, and no provider is taken to lack
    // anything.
    let unreadable = || {
        Response::builder()
            .status(404)
            .header(header::CONTENT_ENCODING, "br")
            .body(replay::full(&b"\xff\xfe fixture"[..]))
            .unwrap()
    };
    let (dir, gateway, ids, one, two) = two(unreadable, found).await;
    start(&gateway, &dir).await;
    let (status, _) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
    assert_eq!(status, 404);
    assert_eq!(learned(&gateway, &ids[0], Ability::AlphaSearch), None);
    assert_eq!(two.load(Ordering::SeqCst), 0);
    let (status, _) = post(
        &gateway,
        "/v1/responses",
        r#"{"model":"fixture-model","input":"fixture"}"#,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (2, 0)
    );
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_taker_without_the_endpoint_hands_the_search_on() {
    let (dir, gateway, ids, one, two) = two(|| text(404, NOT_FOUND), found).await;
    for id in &ids {
        set(&gateway, &dir, id, json!({"takeWebSearch": true}));
    }
    start(&gateway, &dir).await;
    let (status, _) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
    assert_eq!(status, 200);
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    assert!(learned(&gateway, &ids[0], Ability::AlphaSearch).is_some());
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_fault_in_the_request_is_the_first_takers_answer_alone() {
    for (status, body) in [
        (
            400,
            r#"{"error":{"type":"invalid_request_error","message":"fixture bad query"}}"#,
        ),
        (
            404,
            r#"{"error":{"type":"invalid_request_error","message":"Failed to fetch the page content","code":"invalid_request_error"}}"#,
        ),
        (
            413,
            r#"{"error":{"type":"invalid_request_error","message":"fixture too large"}}"#,
        ),
        (
            422,
            r#"{"error":{"type":"invalid_request_error","message":"fixture unprocessable"}}"#,
        ),
    ] {
        let (dir, gateway, ids, one, two) = two(
            move || json_response(StatusCode::from_u16(status).unwrap(), body, None),
            found,
        )
        .await;
        for id in &ids {
            set(&gateway, &dir, id, json!({"takeWebSearch": true}));
        }
        start(&gateway, &dir).await;
        let (answered, sent) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
        assert_eq!(answered, status);
        assert_eq!(sent, serde_json::from_str::<Value>(body).unwrap());
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (1, 0),
            "{status}"
        );
        assert_eq!(learned(&gateway, &ids[0], Ability::AlphaSearch), None);
        gateway.stop().await.unwrap();
    }
}

#[test]
fn a_missing_endpoint_teaches_only_what_the_request_asked_for_itself() {
    use super::lacking;
    use crate::gateway::ability::Needs;
    for asked in [
        Needs::of(&[Ability::HostedSearch]),
        Needs::of(&[Ability::XSearch]),
        Needs::of(&[Ability::CachedContents]),
        Needs::NONE,
    ] {
        assert_eq!(lacking(asked), asked);
    }
    // Which of two searches is missing the answer does not say: X's, which
    // fewer providers have.
    assert_eq!(
        lacking(Needs::of(&[Ability::HostedSearch, Ability::XSearch])),
        Needs::of(&[Ability::XSearch])
    );
}

#[tokio::test]
async fn a_fault_in_the_request_is_answered_at_once_in_endless_mode_too() {
    const BAD: &str = r#"{"error":{"type":"invalid_request_error","message":"fixture bad query"}}"#;
    const FAILED_FETCH: &str = r#"{"error":{"type":"invalid_request_error","message":"Failed to fetch the page content","code":"invalid_request_error"}}"#;
    // The first taker of a queue that took the search over, and a provider
    // whose risk-control codes list the status, both in endless mode.
    for (status, body, takers, codes) in [
        (400, BAD, true, json!(null)),
        (404, FAILED_FETCH, true, json!(null)),
        (400, BAD, false, json!([400])),
    ] {
        let (dir, gateway, ids, one, two) = two(
            move || json_response(StatusCode::from_u16(status).unwrap(), body, None),
            found,
        )
        .await;
        if takers {
            set(&gateway, &dir, &ids[1], json!({"takeWebSearch": true}));
        }
        set(
            &gateway,
            &dir,
            &ids[0],
            json!({
                "takeWebSearch": takers, "riskCodes": codes,
                "endlessMode": true, "upstreamRetrySeconds": 1, "normalRetrySeconds": 1,
                "retryIntensity": 0, "limitRetrySeconds": 1, "limitRestSeconds": 0
            }),
        );
        start(&gateway, &dir).await;
        let (answered, sent) = tokio::time::timeout(
            Duration::from_secs(5),
            post(&gateway, SEARCH, SEARCH_REQUEST),
        )
        .await
        .expect("the fault was retried");
        assert_eq!(answered, status);
        assert_eq!(sent, serde_json::from_str::<Value>(body).unwrap());
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (1, 0),
            "{status} {takers}"
        );
        assert_eq!(learned(&gateway, &ids[0], Ability::AlphaSearch), None);
        gateway.stop().await.unwrap();
    }
}

#[tokio::test]
async fn pi_is_told_none_serves_it_in_the_protocol_it_asked_in() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("pi-home");
    let root = Gateway::new(temp.path().join("data")).unwrap();
    let pi = root.pi_companion(temp.path().join("data/pi")).unwrap();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    root.set_listener_port(port, &root.listener_view().revision)
        .unwrap();
    let edit = |edit: Edit| pi.edit(edit, &pi.view().revision, &home).unwrap();
    edit(Edit::Mode {
        mode: "auto".into(),
    });
    let (upstream, hits) = upstream(|| text(404, NOT_FOUND)).await;
    for (protocol, base) in [("messages", "/v1"), ("gemini_native", "")] {
        edit(
            serde_json::from_value(json!({
                "op": "savePiProvider",
                "baseUrl": format!("http://127.0.0.1:{upstream}{base}"),
                "token": "fixture-key",
                "name": protocol,
                "protocol": protocol,
            }))
            .unwrap(),
        );
    }
    pi.start(&pi.view().revision, &home).await.unwrap();
    let messages = json!({
        "model": "fixture-model", "max_tokens": 32,
        "tools": [{"type": "web_search_20250305", "name": "web_search"}],
        "messages": [{"role": "user", "content": "fixture"}]
    });
    let (status, body) = post(&pi, "/v1/messages", &messages.to_string()).await;
    assert_eq!(status, 503);
    assert_eq!(
        body,
        json!({"type": "error", "error": {"type": "api_error", "message": UNSUPPORTED}})
    );
    let gemini = json!({
        "contents": [{"role": "user", "parts": [{"text": "fixture"}]}],
        "tools": [{"google_search": {}}]
    });
    let (status, body) = post(
        &pi,
        "/v1beta/models/fixture-model:generateContent",
        &gemini.to_string(),
    )
    .await;
    assert_eq!(status, 503);
    assert_eq!(
        body,
        json!({"error": {"code": 503, "message": UNSUPPORTED, "status": "UNAVAILABLE"}})
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    // A conversation of pi's that may search keeps its answer.
    let chat = json!({
        "model": "fixture-model", "max_tokens": 32,
        "tools": [{"type": "web_search_20250305", "name": "web_search"},
                  {"name": "fixture", "input_schema": {"type": "object"}}],
        "messages": [{"role": "user", "content": "fixture"}]
    });
    let (status, body) = post(&pi, "/v1/messages", &chat.to_string()).await;
    assert_eq!((status, body), (404, Value::String(NOT_FOUND.into())));
    pi.stop().await.unwrap();
}

const FORCED: &str = r#"{"model":"fixture-model","input":"fixture","tools":[{"type":"web_search"}],"tool_choice":"required"}"#;

fn answer(items: Value) -> Response<WireBody> {
    json_response(
        StatusCode::OK,
        json!({"id": "resp_fixture", "object": "response", "status": "completed",
            "model": "fixture-model", "output": items,
            "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}})
        .to_string(),
        None,
    )
}
fn message() -> Value {
    json!({"type": "message", "id": "msg_1", "role": "assistant",
        "content": [{"type": "output_text", "text": "fixture"}]})
}
fn searched() -> Response<WireBody> {
    answer(json!([
        {"type": "web_search_call", "id": "ws_1", "status": "completed",
         "action": {"type": "search", "query": "fixture"}},
        message()
    ]))
}
fn unsearched() -> Response<WireBody> {
    answer(json!([message()]))
}

/// The events of searches a provider did not run, by provider and action.
fn skipped(events: &crate::events::Service) -> Vec<(String, crate::events::Action)> {
    events
        .query(crate::events::Filter::default())
        .items
        .into_iter()
        .filter(|item| {
            item.record.details.error_basis == Some(crate::events::ErrorBasis::SearchSkipped)
        })
        .map(|item| {
            (
                item.record.provider_id.clone().unwrap_or_default(),
                item.record.action,
            )
        })
        .collect()
}

#[tokio::test]
async fn a_search_its_provider_did_not_run_goes_on_before_the_client_has_it() {
    let (dir, gateway, ids, one, two) = two(unsearched, searched).await;
    let (_, events) = crate::gateway::test_support::downstream::attach_observers(&dir, &gateway);
    start(&gateway, &dir).await;
    let (status, body) = post(&gateway, "/v1/responses", FORCED).await;
    assert_eq!(status, 200);
    assert_eq!(body["output"][0]["type"], "web_search_call");
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    assert!(learned(&gateway, &ids[0], Ability::HostedSearch).is_some());
    assert_eq!(learned(&gateway, &ids[1], Ability::HostedSearch), None);
    crate::gateway::test_support::until(|| {
        skipped(&events) == [(ids[0].clone(), crate::events::Action::TryingNext)]
    })
    .await;
    let first = &gateway.view().providers[0];
    assert_eq!(first.health.failures, 0);
    // The next goes to the provider that searches; a conversation that may
    // search goes where it would.
    let (status, _) = post(&gateway, "/v1/responses", FORCED).await;
    assert_eq!(status, 200);
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 2)
    );
    let optional = r#"{"model":"fixture-model","input":"fixture","tools":[{"type":"web_search"},{"type":"function","name":"fixture"}]}"#;
    let (status, _) = post(&gateway, "/v1/responses", optional).await;
    assert_eq!(status, 200);
    assert_eq!(one.load(Ordering::SeqCst), 2);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn with_no_provider_that_searches_the_client_has_the_answer_it_got() {
    let (dir, gateway, ids, one, two) = two(unsearched, unsearched).await;
    start(&gateway, &dir).await;
    let (status, body) = post(&gateway, "/v1/responses", FORCED).await;
    assert_eq!(status, 200);
    assert_eq!(body["output"][0]["type"], "message");
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    for id in &ids {
        assert!(learned(&gateway, id, Ability::HostedSearch).is_some());
    }
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn an_unsearched_answer_the_client_gets_after_all_is_followed_where_it_came_from() {
    // The ordinary queue's first provider, which fails, and two that take
    // searches over: the first of them answers without searching, the other
    // fails.
    let (first, first_hits) = upstream(|| json_response(StatusCode::BAD_GATEWAY, "{}", None)).await;
    let (taker, taker_hits) = upstream(unsearched).await;
    let (failing, failing_hits) =
        upstream(|| json_response(StatusCode::BAD_GATEWAY, "{}", None)).await;
    let (dir, gateway) = fixture(vec![
        format!("http://127.0.0.1:{first}/v1"),
        format!("http://127.0.0.1:{taker}/v1"),
        format!("http://127.0.0.1:{failing}/v1"),
    ])
    .await;
    let ids = provider_ids(&gateway);
    for id in &ids[1..] {
        set(&gateway, &dir, id, json!({"takeWebSearch": true}));
    }
    start(&gateway, &dir).await;
    let (status, body) = post(&gateway, "/v1/responses", FORCED).await;
    assert_eq!(status, 200);
    assert_eq!(body["output"][0]["type"], "message");
    // The ordinary queue was asked after the two, and not the provider seen
    // not to search a second time.
    let asked = first_hits.load(Ordering::SeqCst);
    assert!(asked >= 1);
    assert_eq!(taker_hits.load(Ordering::SeqCst), 1);
    assert!(failing_hits.load(Ordering::SeqCst) >= 1);
    // The next turn follows the answer to the provider that gave it, not to
    // the head of the ordinary queue.
    let next = json!({"model": "fixture-model", "input": "fixture",
                      "previous_response_id": body["id"]});
    let (status, _) = post(&gateway, "/v1/responses", &next.to_string()).await;
    assert_eq!(status, 200);
    assert_eq!(first_hits.load(Ordering::SeqCst), asked);
    assert_eq!(taker_hits.load(Ordering::SeqCst), 2);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_its_only_taker_does_not_serve_is_the_ordinary_queues() {
    // A taker without the search endpoint, and one that answers a forced
    // search without searching: neither takes an ordinary request.
    type Answer = fn() -> Response<WireBody>;
    for (path, request, served, taker, ability) in [
        (
            SEARCH,
            SEARCH_REQUEST,
            found as Answer,
            (|| text(404, NOT_FOUND)) as Answer,
            Ability::AlphaSearch,
        ),
        (
            "/v1/responses",
            FORCED,
            searched as Answer,
            unsearched as Answer,
            Ability::HostedSearch,
        ),
    ] {
        let (dir, gateway, ids, one, two) = two(served, taker).await;
        set(
            &gateway,
            &dir,
            &ids[1],
            json!({"takeWebSearch": true, "specialOnly": true}),
        );
        start(&gateway, &dir).await;
        let (status, body) = post(&gateway, path, request).await;
        assert_eq!(status, 200, "{path}");
        if path == SEARCH {
            assert_eq!(body["results"], json!([]));
        } else {
            assert_eq!(body["output"][0]["type"], "web_search_call");
        }
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (1, 1),
            "{path}"
        );
        // Seen not to serve it, the taker is as though none took searches.
        assert!(learned(&gateway, &ids[1], ability).is_some(), "{path}");
        let (status, _) = post(&gateway, path, request).await;
        assert_eq!(status, 200, "{path}");
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (2, 1),
            "{path}"
        );
        gateway.stop().await.unwrap();
    }
}

/// What a provider that only takes requests over completes shows that its key
/// is good again, though stopping does not go by it.
#[tokio::test]
async fn a_taker_that_answers_again_is_told_to_be_well() {
    let good = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let now = good.clone();
    let taker = move || match now.load(Ordering::SeqCst) {
        true => found(),
        false => text(401, r#"{"error":{"message":"invalid api key"}}"#),
    };
    let (dir, gateway, ids, _, taken) = two(found, taker).await;
    let taking = |token: &str| json!({"takeWebSearch": true, "specialOnly": true, "token": token});
    set(&gateway, &dir, &ids[1], taking(""));
    let (_, events) = crate::gateway::test_support::downstream::attach_observers(&dir, &gateway);
    start(&gateway, &dir).await;
    let key = || {
        let told = crate::gateway::test_support::told(&gateway).into_iter();
        let rejected = |(reason, _): &_| *reason == crate::notice::Reason::KeyRejected;
        told.filter(rejected).map(|(_, state)| state).next()
    };
    let settle = || {
        let later = std::time::Instant::now() + Duration::from_secs(60);
        events.notices().settle_at(later, &[]);
    };
    assert_eq!(post(&gateway, SEARCH, SEARCH_REQUEST).await.0, 200);
    settle();
    assert_eq!(key(), Some(crate::notice::State::Raised));

    good.store(true, Ordering::SeqCst);
    set(&gateway, &dir, &ids[1], taking("fixture-new-token"));
    assert_eq!(post(&gateway, SEARCH, SEARCH_REQUEST).await.0, 200);
    assert_eq!(taken.load(Ordering::SeqCst), 2);
    crate::gateway::test_support::until(|| {
        settle();
        key() == Some(crate::notice::State::Cleared)
    })
    .await;
    let last = gateway.0.inner.lock().last_successful.clone();
    assert_eq!(last.as_ref(), Some(&ids[0]));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn web_and_x_searches_are_told_apart() {
    let x_searched = || {
        answer(json!([
            {"type": "x_search_call", "id": "xs_1", "status": "completed"},
            message()
        ]))
    };
    let (dir, gateway, ids, one, two) = two(searched, x_searched).await;
    start(&gateway, &dir).await;
    let x = r#"{"model":"fixture-model","input":"fixture","tools":[{"type":"x_search"}],"tool_choice":"required"}"#;
    let (status, body) = post(&gateway, "/v1/responses", x).await;
    assert_eq!(status, 200);
    assert_eq!(body["output"][0]["type"], "x_search_call");
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    assert!(learned(&gateway, &ids[0], Ability::XSearch).is_some());
    assert_eq!(learned(&gateway, &ids[0], Ability::HostedSearch), None);
    gateway.stop().await.unwrap();
}

/// pi-web-access's xAI search: both searches, left to the model.
const LEFT_TO_THE_MODEL: &str = r#"{"model":"fixture-model","input":"fixture","tools":[{"type":"web_search"},{"type":"x_search"}]}"#;

/// The messages of the events of searches a provider did not run.
fn skipped_messages(events: &crate::events::Service) -> Vec<Option<String>> {
    events
        .query(crate::events::Filter::default())
        .items
        .into_iter()
        .filter(|item| {
            item.record.details.error_basis == Some(crate::events::ErrorBasis::SearchSkipped)
        })
        .map(|item| item.record.details.message.clone())
        .collect()
}

#[tokio::test]
async fn a_search_left_to_the_model_is_not_held_against_its_only_provider() {
    let (port, hits) = upstream(unsearched).await;
    let (dir, gateway) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let ids = provider_ids(&gateway);
    let (_, events) = crate::gateway::test_support::downstream::attach_observers(&dir, &gateway);
    start(&gateway, &dir).await;
    for n in 1..=2 {
        let (status, body) = post(&gateway, "/v1/responses", LEFT_TO_THE_MODEL).await;
        assert_eq!(
            (status, &body["output"][0]["type"]),
            (200, &json!("message"))
        );
        assert_eq!(hits.load(Ordering::SeqCst), n);
    }
    for ability in [Ability::HostedSearch, Ability::XSearch] {
        assert_eq!(learned(&gateway, &ids[0], ability), None);
    }
    // Events alike within a while are one, counted.
    let told = (ids[0].clone(), crate::events::Action::Returned);
    crate::gateway::test_support::until(|| {
        let skipped = skipped(&events);
        !skipped.is_empty() && skipped.iter().all(|event| *event == told)
    })
    .await;
    assert!(skipped_messages(&events)
        .iter()
        .all(|message| message.as_deref() == Some(super::UNFORCED)));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_left_to_the_model_goes_on_and_teaches_nothing() {
    let (dir, gateway, ids, one, two) = two(unsearched, searched).await;
    let (_, events) = crate::gateway::test_support::downstream::attach_observers(&dir, &gateway);
    start(&gateway, &dir).await;
    for n in 1..=2 {
        let (status, body) = post(&gateway, "/v1/responses", LEFT_TO_THE_MODEL).await;
        assert_eq!(
            (status, &body["output"][0]["type"]),
            (200, &json!("web_search_call"))
        );
        // The first is asked each time, as nothing was learned of it.
        assert_eq!(
            (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
            (n, n)
        );
    }
    for ability in [Ability::HostedSearch, Ability::XSearch] {
        assert_eq!(learned(&gateway, &ids[0], ability), None);
    }
    let told = (ids[0].clone(), crate::events::Action::TryingNext);
    crate::gateway::test_support::until(|| {
        let skipped = skipped(&events);
        !skipped.is_empty() && skipped.iter().all(|event| *event == told)
    })
    .await;
    assert!(skipped_messages(&events)
        .iter()
        .all(|message| message.as_deref() == Some(super::UNFORCED)));
    assert_eq!(gateway.view().providers[0].health.failures, 0);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn codex_search_with_an_empty_answer_was_served() {
    let ordinary = || json_response(StatusCode::OK, r#"{"provider":"ordinary"}"#, None);
    let (dir, gateway, ids, one, two) = two(ordinary, found).await;
    start(&gateway, &dir).await;
    let (status, body) = post(&gateway, SEARCH, SEARCH_REQUEST).await;
    assert_eq!((status, body["results"].clone()), (200, json!([])));
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 1)
    );
    assert!(learned(&gateway, &ids[0], Ability::AlphaSearch).is_some());
    assert_eq!(learned(&gateway, &ids[1], Ability::AlphaSearch), None);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_the_client_already_has_is_only_learned_from() {
    use http_body_util::StreamBody;
    use hyper::body::Frame;
    const HEAD: &str = "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}\n\nevent: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"fixture\"}\n\n";
    const TAIL: &str = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",\"status\":\"completed\",\"model\":\"fixture-model\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"fixture\"}]}],\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2}}}\n\n";
    let streamed = || {
        let frames = async_stream::stream! {
            yield Ok::<_, crate::gateway::connector::BoxError>(Frame::data(bytes::Bytes::from_static(HEAD.as_bytes())));
            tokio::time::sleep(Duration::from_millis(200)).await;
            yield Ok(Frame::data(bytes::Bytes::from_static(TAIL.as_bytes())));
        };
        Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(StreamBody::new(frames).boxed_unsync())
            .unwrap()
    };
    let (dir, gateway, ids, one, two) = two(streamed, searched).await;
    let (_, events) = crate::gateway::test_support::downstream::attach_observers(&dir, &gateway);
    start(&gateway, &dir).await;
    let forced = r#"{"model":"fixture-model","input":"fixture","stream":true,"tools":[{"type":"web_search"}],"tool_choice":"required"}"#;
    let (status, body) = post(&gateway, "/v1/responses", forced).await;
    assert_eq!(status, 200);
    assert!(body
        .as_str()
        .is_some_and(|text| text.contains("response.completed")));
    assert_eq!(
        (one.load(Ordering::SeqCst), two.load(Ordering::SeqCst)),
        (1, 0)
    );
    crate::gateway::test_support::until(|| {
        learned(&gateway, &ids[0], Ability::HostedSearch).is_some()
            && skipped(&events) == [(ids[0].clone(), crate::events::Action::Returned)]
    })
    .await;
    gateway.stop().await.unwrap();
}
