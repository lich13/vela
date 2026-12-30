//! Requests a provider takes over from the rest of the queue, end to end
//! through loopback upstreams.
use super::super::model::DelegateEdit;
use super::*;
use crate::gateway::test_support::form;
use crate::usage::model::RoutingDecision;

const ASKED: &[u8] = br#" { "model" : "claude-fixture", "stream": false,
  "max_tokens": 32, "messages":[{"role":"user","content":"fixture"}], "unknown":9007199254740993 } "#;
const TURN: &[u8] = br#" { "model" : "gpt-request-fixture", "stream": false,
  "input":[{"role":"user","content":"fixture"}], "unknown":9007199254740993 } "#;
const AUXILIARY: (&str, &str) = ("x-claude-code-request-class", "auxiliary");

pub(super) type Seen = Arc<Mutex<Vec<Bytes>>>;

/// An upstream that keeps the bodies it is sent and answers the nth request
/// with `answer(n)`.
pub(super) async fn upstream(
    answer: impl Fn(usize) -> Response<WireBody> + Send + Sync + 'static,
) -> (LoopbackServer, Seen) {
    let seen = Seen::default();
    let bodies = seen.clone();
    let answer = Arc::new(answer);
    let upstream = server(move |request, _| {
        let (bodies, answer) = (bodies.clone(), answer.clone());
        async move {
            let body = request.into_body().collect().await.unwrap().to_bytes();
            let count = {
                let mut bodies = bodies.lock();
                bodies.push(body);
                bodies.len()
            };
            answer(count)
        }
    })
    .await;
    (upstream, seen)
}
pub(super) fn answered(status: u16, body: String) -> Response<WireBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(full(body))
        .unwrap()
}
/// A complete message. Each has its own id, so each is its own usage record.
pub(super) fn message(id: &str) -> String {
    json!({
        "id": id, "type": "message", "model": "claude-fixture", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": "complete"}],
        "usage": {"input_tokens": 5, "output_tokens": 3}
    })
    .to_string()
}
fn completed_response(id: &str) -> String {
    json!({
        "id": id, "object": "response", "model": "gpt-response-fixture", "status": "completed",
        "usage": {"input_tokens": 5, "output_tokens": 3}
    })
    .to_string()
}
/// A complete message of a search that ran, as a search must show.
fn searched_message(id: &str) -> String {
    json!({
        "id": id, "type": "message", "model": "claude-fixture", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": "complete"}],
        "usage": {"input_tokens": 5, "output_tokens": 3,
            "server_tool_use": {"web_search_requests": 1}}
    })
    .to_string()
}
/// A complete response of a search that ran.
fn searched_response(id: &str) -> String {
    json!({
        "id": id, "object": "response", "model": "gpt-response-fixture", "status": "completed",
        "output": [{"type": "web_search_call", "id": format!("ws_{id}"), "status": "completed",
            "action": {"type": "search", "query": "fixture"}}],
        "usage": {"input_tokens": 5, "output_tokens": 3}
    })
    .to_string()
}
pub(super) async fn send(
    gateway: &Gateway,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, Bytes) {
    let client: HttpClient =
        Client::builder(TokioExecutor::new()).build(Connector::new(Duration::from_secs(2), 0));
    let token = gateway.0.inner.lock().store.local_token.clone();
    let mut request = Request::builder()
        .method("POST")
        .uri(format!(
            "http://127.0.0.1:{}{path}",
            gateway.view().settings.port
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = tokio::time::timeout(
        WAIT,
        client.request(request.body(full(body.to_vec())).unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    let response = crate::gateway::test_support::english(response).await;
    (response.status().as_u16(), response_bytes(response).await)
}
/// What the fixture's provider at `index` takes over. `Some("")` takes a kind
/// on the model the client asked for.
fn takes(f: &Fixture, index: usize, compaction: Option<&str>, auxiliary: Option<&str>) {
    f.edit(taking(f, index, compaction, auxiliary));
}
fn taking(f: &Fixture, index: usize, compaction: Option<&str>, auxiliary: Option<&str>) -> Edit {
    saving(
        f,
        index,
        DelegateEdit {
            take_compaction: Some(compaction.is_some()),
            compaction_model: Some(compaction.unwrap_or_default().to_owned()),
            take_auxiliary: Some(auxiliary.is_some()),
            auxiliary_model: Some(auxiliary.unwrap_or_default().to_owned()),
            ..Default::default()
        },
    )
}
/// The reasoning effort that provider runs each kind on. An empty one leaves
/// the client's as it is.
fn efforts(f: &Fixture, index: usize, compaction: &str, auxiliary: &str) {
    f.edit(saving(
        f,
        index,
        DelegateEdit {
            compaction_effort: Some(compaction.to_owned()),
            auxiliary_effort: Some(auxiliary.to_owned()),
            ..Default::default()
        },
    ));
}
/// The model and reasoning effort that provider runs the web searches it
/// takes on, empty for the client's own. `None` takes no searches.
fn searches(f: &Fixture, index: usize, on: Option<(&str, &str)>) {
    let (model, effort) = on.unwrap_or_default();
    f.edit(saving(
        f,
        index,
        DelegateEdit {
            take_web_search: Some(on.is_some()),
            web_search_model: Some(model.to_owned()),
            web_search_effort: Some(effort.to_owned()),
            ..Default::default()
        },
    ));
}
fn saving(f: &Fixture, index: usize, delegate: DelegateEdit) -> Edit {
    let provider = &f.gateway.view().providers[index];
    Edit::SaveProvider {
        delegate,
        id: Some(provider.id.clone()),
        base_url: provider.base_url.clone(),
        token: String::new(),
        name: None,
        quota_access_token: None,
        end_on_message_stop: None,
        filter_count_tokens: None,
        buffer_complete_response: None,
        endless_mode: None,
        upstream_retry_seconds: None,
        normal_retry_seconds: None,
        risk_codes: None,
        retry_intensity: None,
        limit_retry_seconds: None,
        limit_rest_seconds: None,
        kind: None,
        account: None,
        quota_off: None,
    }
}
/// Two providers in automatic mode: the queue's own, and one beside it.
async fn pair(
    client: ClientId,
    main: &LoopbackServer,
    side: &LoopbackServer,
) -> (Fixture, Vec<String>) {
    listed(client, &[main, side]).await
}
/// Providers in automatic mode, in list order.
async fn listed(client: ClientId, upstreams: &[&LoopbackServer]) -> (Fixture, Vec<String>) {
    let base = if client == ClientId::Codex { "/v1" } else { "" };
    let urls: Vec<_> = upstreams
        .iter()
        .map(|upstream| upstream.url(base))
        .collect();
    let f = Fixture::new(client, &urls).await;
    f.edit(Edit::Mode {
        mode: "auto".into(),
    });
    let ids = f
        .gateway
        .view()
        .providers
        .iter()
        .map(|p| p.id.clone())
        .collect();
    (f, ids)
}
/// Takes the only slot of the provider `id`, for as long as the result lives:
/// as a request it took over does, so that one that takes nothing else may
/// be filled as well.
async fn occupy(f: &Fixture, id: &str) -> super::super::admission::Admission {
    let mut budget = super::super::admission::Budget::new(1);
    budget.set_taken(true);
    f.gateway
        .0
        .admission
        .acquire(&[f.gateway.route(id).unwrap()], 100, &mut budget)
        .await
        .unwrap()
}
/// `body` with its model replaced.
fn on_model(body: &[u8], model: &str) -> serde_json::Value {
    let mut value: serde_json::Value = serde_json::from_slice(body).unwrap();
    value["model"] = model.into();
    value
}
fn parsed(body: &Bytes) -> serde_json::Value {
    serde_json::from_slice(body).unwrap()
}
/// The reasoning effort recorded for the request each response answered,
/// empty where none was.
fn sent_efforts<const N: usize>(rows: &[Record], responses: [&str; N]) -> [String; N] {
    responses.map(|response| {
        rows.iter()
            .filter_map(|row| row.final_attempt())
            .find(|attempt| attempt.response_id == Some(safe_id(response)))
            .and_then(|attempt| attempt.reasoning_effort.clone())
            .unwrap_or_default()
    })
}

#[tokio::test]
async fn an_auxiliary_request_goes_to_its_taker_on_the_takers_model() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let (f, ids) = pair(ClientId::Claude, &main, &side).await;
    takes(&f, 1, None, Some(" aux-model "));
    let view = serde_json::to_value(&f.gateway.view().providers[1]).unwrap();
    assert_eq!(
        (
            &view["takeAuxiliary"],
            &view["auxiliaryModel"],
            &view["takeCompaction"]
        ),
        (&json!(true), &json!("aux-model"), &json!(false))
    );
    f.start().await;

    // The conversation itself, and its agents, stay in the queue.
    for class in [None, Some("main"), Some("subagent")] {
        let headers: Vec<_> = class
            .map(|class| ("x-claude-code-request-class", class))
            .into_iter()
            .collect();
        let (status, _) = send(&f.gateway, "/v1/messages", &headers, ASKED).await;
        assert_eq!(status, 200, "{class:?}");
    }
    assert!(main_seen.lock().iter().all(|body| body.as_ref() == ASKED));
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (3, 0));
    settled(|| f.gateway.view().last_successful.as_deref() == Some(ids[0].as_str())).await;

    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_side_1").as_bytes())
    );
    assert_eq!(main_seen.lock().len(), 3);
    // Whatever model the client asked for, the taker runs its own.
    assert_eq!(parsed(&side_seen.lock()[0]), on_model(ASKED, "aux-model"));

    let rows = recorded(&f.usage, 4).await;
    let taken: Vec<_> = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .filter(|attempt| attempt.provider.as_deref() == Some(ids[1].as_str()))
        .collect();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].requested_model.as_deref(), Some("claude-fixture"));
    assert_eq!(taken[0].upstream_model.as_deref(), Some("aux-model"));
    assert_eq!(
        taken[0].routing_decision,
        Some(RoutingDecision::AuxiliaryTakeover)
    );
    assert_eq!(taken[0].routing_outcome, None);
    // Serving one request does not make the taker the provider the client
    // is left with when the gateway stops.
    super::super::test_support::settled(&f.gateway).await;
    assert_eq!(
        f.gateway.view().last_successful.as_deref(),
        Some(ids[0].as_str())
    );
    f.stop().await;
}

#[tokio::test]
async fn a_taker_without_a_model_runs_what_the_client_asked_for() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let (f, ids) = pair(ClientId::Claude, &main, &side).await;
    takes(&f, 1, Some(""), None);
    f.start().await;

    // Claude Code marks its compactions; other errands are not this taker's.
    let (status, _) = send(
        &f.gateway,
        "/v1/messages",
        &[("x-claude-code-compaction", "1")],
        ASKED,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(side_seen.lock()[0].as_ref(), ASKED);
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (1, 1));

    let rows = recorded(&f.usage, 2).await;
    let taken = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .find(|attempt| attempt.provider.as_deref() == Some(ids[1].as_str()))
        .unwrap();
    assert_eq!(taken.upstream_model, None);
    assert_eq!(taken.operation, Operation::Compaction);
    assert_eq!(
        taken.routing_decision,
        Some(RoutingDecision::CompactionTakeover)
    );
    f.stop().await;
}

/// The usage records once `done` holds of them. An attempt is written when
/// it ends, and the last of a request may follow the client's answer.
async fn recorded_once(usage: &Service, done: impl Fn(&[Record]) -> bool) -> Vec<Record> {
    tokio::time::timeout(WAIT, async {
        loop {
            let rows = records(usage);
            if done(&rows) {
                return rows;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture usage record was not written")
}
/// Whether the last attempt of each of the `count` records was `provider`'s.
fn ended_at(rows: &[Record], count: usize, provider: &str) -> bool {
    rows.len() == count
        && rows.iter().all(|row| {
            row.attempts
                .last()
                .is_some_and(|attempt| attempt.provider.as_deref() == Some(provider))
        })
}
/// Who was asked for the request, in order, and as what.
fn chain(row: &Record) -> Vec<(String, Option<RoutingDecision>)> {
    row.attempts
        .iter()
        .map(|attempt| (attempt.provider.clone().unwrap(), attempt.routing_decision))
        .collect()
}
/// The fixture's provider at `index` takes no ordinary request from here.
fn special(f: &Fixture, index: usize) {
    f.edit(saving(
        f,
        index,
        DelegateEdit {
            special_only: Some(true),
            take_auxiliary: Some(true),
            ..Default::default()
        },
    ));
}
const FAILURE: &str =
    r#"{"type":"error","error":{"type":"api_error","message":"fixture failure"}}"#;

#[tokio::test]
async fn a_request_its_taker_does_not_serve_falls_to_the_ordinary_queue_as_the_client_sent_it() {
    // A failing service, a refused request, a refused key, and no service at all.
    for failure in [Some(500), Some(400), Some(401), None] {
        let (main, main_seen) =
            upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
        let (side, side_seen) = upstream(move |_| {
            answered(
                failure.unwrap_or(500),
                r#"{"type":"error","error":{"type":"api_error","message":"fixture failure"}}"#
                    .into(),
            )
        })
        .await;
        let (f, ids) = pair(ClientId::Claude, &main, &side).await;
        if failure.is_none() {
            let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let provider = &f.gateway.view().providers[1];
            f.edit(form(serde_json::json!({
                "id": provider.id,
                "baseUrl": format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port()),
                "token": FIXTURE_KEY,
            })));
        }
        takes(&f, 1, None, Some("aux-model"));
        efforts(&f, 1, "", "low");
        f.start().await;

        // The ordinary queue has the request after the taker, as the client
        // sent it: on the client's model, and at no effort of the taker's.
        let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
        assert_eq!(
            (status, body.as_ref()),
            (200, message("msg_main_1").as_bytes()),
            "{failure:?}"
        );
        assert_eq!(
            main_seen.lock().as_slice(),
            [Bytes::from_static(ASKED)],
            "{failure:?}"
        );
        assert_eq!(
            side_seen.lock().is_empty(),
            failure.is_none(),
            "{failure:?}"
        );

        // What the taker made of it stays in the request's record, ahead of
        // the attempt of the ordinary queue, which is recorded as one.
        let rows = recorded_once(&f.usage, |rows| ended_at(rows, 1, &ids[0])).await;
        let (served, taken) = rows[0].attempts.split_last().unwrap();
        assert!(!taken.is_empty(), "{failure:?}");
        for attempt in taken {
            assert_eq!(attempt.provider.as_deref(), Some(ids[1].as_str()));
            assert_eq!(attempt.status, failure);
            assert_eq!(attempt.upstream_model.as_deref(), Some("aux-model"));
            assert_eq!(
                attempt.routing_decision,
                Some(RoutingDecision::AuxiliaryTakeover)
            );
        }
        assert_eq!(
            (
                served.status,
                &served.upstream_model,
                &served.reasoning_effort
            ),
            (Some(200), &None, &None),
            "{failure:?}"
        );
        assert_ne!(
            served.routing_decision,
            Some(RoutingDecision::AuxiliaryTakeover)
        );
        f.stop().await;
    }
}

#[tokio::test]
async fn the_takers_of_a_kind_are_asked_in_list_order_and_the_ordinary_queue_after_them() {
    let failing = || answered(500, FAILURE.into());
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (first, first_seen) = upstream(move |_| failing()).await;
    // The second taker serves its first request only.
    let (second, second_seen) = upstream(move |n| match n {
        1 => answered(200, message("msg_second_1")),
        _ => failing(),
    })
    .await;
    let (f, ids) = listed(ClientId::Claude, &[&main, &first, &second]).await;
    takes(&f, 1, None, Some("first-model"));
    takes(&f, 2, None, Some("second-model"));
    efforts(&f, 2, "", "low");
    f.start().await;

    // The first taker fails the request, the second has it next, each on its
    // own model and effort; the ordinary queue is not asked.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_second_1").as_bytes())
    );
    assert_eq!(
        parsed(&first_seen.lock()[0]),
        on_model(ASKED, "first-model")
    );
    let mut sent = on_model(ASKED, "second-model");
    sent["output_config"] = json!({"effort": "low"});
    assert_eq!(parsed(&second_seen.lock()[0]), sent);
    assert!(main_seen.lock().is_empty());

    // With every taker failing it, the request is the ordinary queue's, as
    // the client sent it.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(ASKED)]);
    assert_eq!((first_seen.lock().len(), second_seen.lock().len()), (2, 2));

    let rows = recorded_once(&f.usage, |rows| {
        rows.len() == 2 && rows.iter().map(|row| row.attempts.len()).sum::<usize>() == 5
    })
    .await;
    let taken = Some(RoutingDecision::AuxiliaryTakeover);
    let served = rows
        .iter()
        .find(|row| row.attempts.len() == 2)
        .expect("the request the second taker served");
    assert_eq!(
        chain(served),
        [(ids[1].clone(), taken), (ids[2].clone(), taken)]
    );
    let fallen = chain(
        rows.iter()
            .find(|row| row.attempts.len() == 3)
            .expect("the request every taker failed"),
    );
    assert_eq!(
        fallen[..2],
        [(ids[1].clone(), taken), (ids[2].clone(), taken)]
    );
    assert_eq!(fallen[2].0, ids[0]);
    assert_ne!(fallen[2].1, taken);
    f.stop().await;
}

#[tokio::test]
async fn a_provider_that_takes_nothing_else_is_asked_before_the_ordinary_queues_takers() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (only, only_seen) = upstream(|n| match n {
        1 => answered(200, message("msg_only_1")),
        _ => answered(500, FAILURE.into()),
    })
    .await;
    let (f, ids) = pair(ClientId::Claude, &main, &only).await;
    // Both take errands: the first in the list, and the one that takes no
    // ordinary request.
    takes(&f, 0, None, Some("main-model"));
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    f.start().await;

    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_only_1").as_bytes())
    );
    assert_eq!(parsed(&only_seen.lock()[0]), on_model(ASKED, "only-model"));
    assert!(main_seen.lock().is_empty());
    // Once it fails the request, the taker of the ordinary queue has it.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(parsed(&main_seen.lock()[0]), on_model(ASKED, "main-model"));
    // The conversation is never its own, however the ordinary queue fares.
    for _ in 0..2 {
        let (status, _) = send(&f.gateway, "/v1/messages", &[], ASKED).await;
        assert_eq!(status, 200);
    }
    assert_eq!((main_seen.lock().len(), only_seen.lock().len()), (3, 2));
    f.edit(Edit::QueueProvider {
        id: ids[0].clone(),
        queued: false,
    });
    let (status, _) = send(&f.gateway, "/v1/messages", &[], ASKED).await;
    assert_eq!(status, 503);
    assert_eq!((main_seen.lock().len(), only_seen.lock().len()), (3, 2));
    f.stop().await;
}

#[tokio::test]
async fn a_kind_its_takers_cannot_serve_is_the_ordinary_queues() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let (f, ids) = pair(ClientId::Claude, &main, &side).await;
    takes(&f, 1, None, Some(""));
    special(&f, 1);
    // The only taker of errands does not serve the model the client asks for:
    // it is as though none took them.
    f.edit(Edit::ModelsProvider {
        id: ids[1].clone(),
        allowed_models: Some(vec!["other-model".into()]),
    });
    f.start().await;
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (1, 0));
    assert_eq!(main_seen.lock()[0].as_ref(), ASKED);
    let rows = recorded(&f.usage, 1).await;
    assert_eq!(rows[0].attempts.len(), 1);
    assert_ne!(
        rows[0].attempts[0].routing_decision,
        Some(RoutingDecision::AuxiliaryTakeover)
    );
    f.stop().await;
}

#[tokio::test]
async fn a_model_a_taker_lacks_sends_the_request_to_the_next_taker_or_the_ordinary_queue() {
    let missing = || {
        answered(
            404,
            r#"{"type":"error","error":{"type":"model_not_found","message":"The model claude-fixture does not exist"}}"#.into(),
        )
    };
    // With the first taker in endless mode or not, and a next taker or none.
    for (endless, next) in [(false, true), (true, true), (true, false)] {
        let (main, main_seen) =
            upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
        let (first, first_seen) = upstream(move |_| missing()).await;
        let (second, second_seen) =
            upstream(|n| answered(200, message(&format!("msg_second_{n}")))).await;
        let (f, _) = listed(ClientId::Claude, &[&main, &first, &second]).await;
        takes(&f, 1, None, Some(""));
        if next {
            takes(&f, 2, None, Some(""));
        }
        let mut edit = saving(&f, 1, Default::default());
        if let Edit::SaveProvider {
            endless_mode,
            normal_retry_seconds,
            upstream_retry_seconds,
            ..
        } = &mut edit
        {
            *endless_mode = Some(endless);
            *normal_retry_seconds = Some(60);
            *upstream_retry_seconds = Some(60);
        }
        f.edit(edit);
        f.start().await;
        let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
        let served = if next { "msg_second_1" } else { "msg_main_1" };
        assert_eq!(
            (status, body.as_ref()),
            (200, message(served).as_bytes()),
            "{endless} {next}"
        );
        assert_eq!(
            (
                main_seen.lock().len(),
                first_seen.lock().len(),
                second_seen.lock().len()
            ),
            (usize::from(!next), 1, usize::from(next)),
            "{endless} {next}"
        );
        f.stop().await;
    }
}

#[tokio::test]
async fn an_endless_taker_retries_a_rate_limit_where_it_was() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (first, first_seen) = upstream(|n| match n {
        1 => answered(
            429,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"rate limit"}}"#.into(),
        ),
        _ => answered(200, message(&format!("msg_first_{n}"))),
    })
    .await;
    let (second, second_seen) =
        upstream(|n| answered(200, message(&format!("msg_second_{n}")))).await;
    let (f, _) = listed(ClientId::Claude, &[&main, &first, &second]).await;
    for index in [1, 2] {
        takes(&f, index, None, Some(""));
    }
    let mut edit = saving(&f, 1, Default::default());
    if let Edit::SaveProvider {
        endless_mode,
        limit_retry_seconds,
        limit_rest_seconds,
        retry_intensity,
        ..
    } = &mut edit
    {
        *endless_mode = Some(true);
        *limit_retry_seconds = Some(1);
        *limit_rest_seconds = Some(0);
        *retry_intensity = Some(0);
    }
    f.edit(edit);
    f.start().await;
    let started = std::time::Instant::now();
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_first_2").as_bytes())
    );
    // It waited its interval there: neither the next taker nor the ordinary
    // queue was asked.
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(
        (
            main_seen.lock().len(),
            first_seen.lock().len(),
            second_seen.lock().len()
        ),
        (0, 2, 0)
    );
    f.stop().await;
}

#[tokio::test]
async fn a_request_no_taker_has_room_for_waits_in_line_only_where_the_ordinary_queue_has_none() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (first, first_seen) = upstream(|n| answered(200, message(&format!("msg_first_{n}")))).await;
    let (second, second_seen) =
        upstream(|n| answered(200, message(&format!("msg_second_{n}")))).await;
    let (f, ids) = listed(ClientId::Claude, &[&main, &first, &second]).await;
    for index in [1, 2] {
        takes(&f, index, None, Some("aux-model"));
        special(&f, index);
    }
    for id in &ids {
        f.edit(Edit::ConcurrencyProvider {
            id: id.clone(),
            max_concurrency: 1,
        });
    }
    let mut settings = f.gateway.view().settings.clone();
    settings.queue_seconds = 1;
    settings.retry_budget_seconds = 4;
    f.edit(Edit::Settings { settings });
    f.start().await;
    let seen = || {
        (
            main_seen.lock().len(),
            first_seen.lock().len(),
            second_seen.lock().len(),
        )
    };

    // A taker with no room is passed over for the next one that has some.
    let first_held = occupy(&f, &ids[1]).await;
    let started = std::time::Instant::now();
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert!(started.elapsed() < Duration::from_millis(900));
    assert_eq!(seen(), (0, 0, 1));

    // With none of them free the request is the ordinary queue's at once,
    // which has room, as the client sent it.
    let second_held = occupy(&f, &ids[2]).await;
    let started = std::time::Instant::now();
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    assert!(started.elapsed() < Duration::from_millis(900));
    assert_eq!(seen(), (1, 0, 1));
    assert_eq!(main_seen.lock()[0].as_ref(), ASKED);

    // With no room there either, the request waits in line for the first
    // taker.
    let main_held = occupy(&f, &ids[0]).await;
    let gateway = f.gateway.clone();
    let waiting =
        tokio::spawn(async move { send(&gateway, "/v1/messages", &[AUXILIARY], ASKED).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    assert_eq!(seen(), (1, 0, 1));
    drop(first_held);
    let (status, body) = waiting.await.unwrap();
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_first_1").as_bytes())
    );
    assert_eq!(seen(), (1, 1, 1));

    // A wait that outlasts the queue's patience ends in the ordinary queue,
    // which answers as a full queue does once it has waited its own.
    let first_held = occupy(&f, &ids[1]).await;
    let started = std::time::Instant::now();
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 429);
    assert!(started.elapsed() >= Duration::from_millis(1800));
    assert_eq!(seen(), (1, 1, 1));
    drop((main_held, first_held, second_held));
    f.stop().await;
}

#[tokio::test]
async fn a_taker_sets_the_reasoning_effort_it_names_in_place_of_the_clients() {
    const THOUGHT: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "thinking":{"type":"adaptive"},"output_config":{"effort":"xhigh","format":{"type":"json_schema","schema":{"type":"object"}}},
      "messages":[{"role":"user","content":"fixture"}]}"#;
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let (f, _) = pair(ClientId::Claude, &main, &side).await;
    takes(&f, 1, Some(""), Some("aux-model"));
    efforts(&f, 1, " max ", "low");
    let view = serde_json::to_value(&f.gateway.view().providers[1]).unwrap();
    assert_eq!(
        (&view["compactionEffort"], &view["auxiliaryEffort"]),
        (&json!("max"), &json!("low"))
    );
    f.start().await;

    // The conversation's effort is replaced and the settings beside it kept.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], THOUGHT).await;
    assert_eq!(status, 200);
    let mut sent = on_model(THOUGHT, "aux-model");
    sent["output_config"]["effort"] = json!("low");
    assert_eq!(parsed(&side_seen.lock()[0]), sent);
    // A request that names none is given the taker's.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    let mut sent = on_model(ASKED, "aux-model");
    sent["output_config"] = json!({"effort": "low"});
    assert_eq!(parsed(&side_seen.lock()[1]), sent);
    // Each kind has its own, and the effort is set without a model as well.
    let compaction = [("x-claude-code-compaction", "1")];
    let (status, _) = send(&f.gateway, "/v1/messages", &compaction, THOUGHT).await;
    assert_eq!(status, 200);
    let mut sent = parsed(&Bytes::from_static(THOUGHT));
    sent["output_config"]["effort"] = json!("max");
    assert_eq!(parsed(&side_seen.lock()[2]), sent);
    // The conversation itself is sent as the client wrote it.
    let (status, _) = send(&f.gateway, "/v1/messages", &[], THOUGHT).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(THOUGHT)]);
    // Each is recorded at the effort it was sent at.
    assert_eq!(
        sent_efforts(
            &recorded(&f.usage, 4).await,
            ["msg_side_1", "msg_side_2", "msg_side_3", "msg_main_1"]
        ),
        ["low", "low", "max", "xhigh"]
    );
    f.stop().await;
}

#[tokio::test]
async fn a_codex_taker_sets_the_effort_among_the_reasoning_settings() {
    const REASONED: &[u8] = br#"{"model":"gpt-request-fixture","stream":false,
      "reasoning":{"effort":"xhigh","summary":"auto"},"input":[{"role":"user","content":"fixture"}]}"#;
    const UNREASONED: &[u8] = br#"{"model":"gpt-request-fixture","stream":false,"reasoning":null,
      "input":[{"role":"user","content":"fixture"}]}"#;
    const COMPACT: &[u8] = br#"{"model":"gpt-request-fixture","reasoning":{"effort":"xhigh"},
      "input":[{"role":"user","content":"fixture"},{"type":"compaction_trigger"}]}"#;
    let (main, main_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
    let (side, side_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_side_{n}")))).await;
    let (f, _) = pair(ClientId::Codex, &main, &side).await;
    takes(&f, 1, Some("compact-model"), Some(""));
    efforts(&f, 1, "low", "minimal");
    f.start().await;

    let guardian = [("x-openai-subagent", "guardian")];
    let (status, _) = send(&f.gateway, "/v1/responses", &guardian, REASONED).await;
    assert_eq!(status, 200);
    let mut sent = parsed(&Bytes::from_static(REASONED));
    sent["reasoning"]["effort"] = json!("minimal");
    assert_eq!(parsed(&side_seen.lock()[0]), sent);
    // Codex sends null for a model it takes not to reason.
    let (status, _) = send(&f.gateway, "/v1/responses", &guardian, UNREASONED).await;
    assert_eq!(status, 200);
    let mut sent = parsed(&Bytes::from_static(UNREASONED));
    sent["reasoning"] = json!({"effort": "minimal"});
    assert_eq!(parsed(&side_seen.lock()[1]), sent);
    let (status, _) = send(&f.gateway, "/v1/responses", &[], COMPACT).await;
    assert_eq!(status, 200);
    let mut sent = on_model(COMPACT, "compact-model");
    sent["reasoning"]["effort"] = json!("low");
    assert_eq!(parsed(&side_seen.lock()[2]), sent);
    // The turns of the conversation keep the effort they were sent at.
    let (status, _) = send(&f.gateway, "/v1/responses", &[], REASONED).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(REASONED)]);
    assert_eq!(
        sent_efforts(
            &recorded(&f.usage, 4).await,
            ["resp_side_1", "resp_side_2", "resp_side_3", "resp_main_1"]
        ),
        ["minimal", "minimal", "low", "xhigh"]
    );
    f.stop().await;
}

#[tokio::test]
async fn in_manual_mode_only_the_selected_provider_takes_requests_over() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let (f, ids) = pair(ClientId::Claude, &main, &side).await;
    f.edit(Edit::Mode {
        mode: "manual".into(),
    });
    f.edit(Edit::Select { id: ids[0].clone() });
    takes(&f, 1, None, Some("other-model"));
    f.start().await;

    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock()[0].as_ref(), ASKED);

    // The selected provider's own setting still chooses the model.
    takes(&f, 0, None, Some("own-model"));
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(parsed(&main_seen.lock()[1]), on_model(ASKED, "own-model"));
    let (status, _) = send(&f.gateway, "/v1/messages", &[], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock()[2].as_ref(), ASKED);
    assert!(side_seen.lock().is_empty());
    f.stop().await;
}

#[tokio::test]
async fn a_codex_compaction_is_taken_over_and_the_thread_stays_with_its_owner() {
    const COMPACT: &[u8] = br#"{"model":"gpt-request-fixture","input":[{"role":"user","content":"fixture"},{"type":"compaction_trigger"}]}"#;
    const COMPACTED: &[u8] = br#"{"model":"gpt-request-fixture","stream":false,"input":[{"type":"compaction","encrypted_content":"fixture-window"},{"role":"user","content":"fixture"}]}"#;
    let (main, main_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| {
        answered(
            200,
            json!({
                "id": format!("resp_side_{n}"), "object": "response", "status": "completed",
                "output": [{"type": "compaction", "encrypted_content": "fixture-window"}],
                "usage": {"input_tokens": 3, "output_tokens": 1}
            })
            .to_string(),
        )
    })
    .await;
    let (f, ids) = pair(ClientId::Codex, &main, &side).await;
    takes(&f, 1, Some("compact-model"), None);
    f.start().await;
    let thread = [("session_id", "fixture-thread")];
    let key = super::super::test_support::digest("fixture-thread");
    let ledger = f.gateway.0.compaction.clone();

    // The thread settles on the first provider in the queue.
    let (status, _) = send(&f.gateway, "/v1/responses", &thread, TURN).await;
    assert_eq!(status, 200);
    settled(|| ledger.owner(&key).as_deref() == Some(ids[0].as_str())).await;

    // Its compaction is the taker's, on the taker's model.
    let (status, body) = send(&f.gateway, "/v1/responses", &thread, COMPACT).await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains("fixture-window"));
    assert_eq!(
        parsed(&side_seen.lock()[0]),
        on_model(COMPACT, "compact-model")
    );
    assert_eq!(main_seen.lock().len(), 1);
    // What the taker wrote is on record; the thread has not moved.
    let window = super::super::test_support::digest("fixture-window");
    settled(|| ledger.boundary_matches(&key, Some(&window))).await;
    assert_eq!(ledger.owner(&key).as_deref(), Some(ids[0].as_str()));

    let (status, _) = send(&f.gateway, "/v1/responses", &thread, COMPACTED).await;
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (2, 1));
    assert_eq!(main_seen.lock()[1].as_ref(), COMPACTED);
    assert_eq!(ledger.owner(&key).as_deref(), Some(ids[0].as_str()));

    let rows = recorded(&f.usage, 3).await;
    let taken = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .find(|attempt| attempt.provider.as_deref() == Some(ids[1].as_str()))
        .unwrap();
    assert_eq!(taken.operation, Operation::Compaction);
    assert_eq!(taken.upstream_model.as_deref(), Some("compact-model"));
    assert_eq!(
        taken.routing_decision,
        Some(RoutingDecision::CompactionTakeover)
    );
    f.stop().await;
}

#[tokio::test]
async fn codex_errands_are_auxiliary_and_its_agents_are_not() {
    let (main, main_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
    let (side, side_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_side_{n}")))).await;
    let (f, _) = pair(ClientId::Codex, &main, &side).await;
    takes(&f, 1, None, Some("aux-model"));
    f.start().await;

    for (n, headers) in [
        [("x-openai-subagent", "guardian")],
        [(
            "x-codex-turn-metadata",
            r#"{"thread_source":"thread_title","request_kind":"turn"}"#,
        )],
    ]
    .iter()
    .enumerate()
    {
        let (status, _) = send(&f.gateway, "/v1/responses", headers, TURN).await;
        assert_eq!(status, 200, "{headers:?}");
        assert_eq!(parsed(&side_seen.lock()[n]), on_model(TURN, "aux-model"));
    }
    for headers in [
        &[("x-openai-subagent", "collab_spawn")][..],
        &[(
            "x-codex-turn-metadata",
            r#"{"thread_source":"user","request_kind":"turn"}"#,
        )],
        &[],
    ] {
        let (status, _) = send(&f.gateway, "/v1/responses", headers, TURN).await;
        assert_eq!(status, 200, "{headers:?}");
    }
    assert!(main_seen.lock().iter().all(|body| body.as_ref() == TURN));
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (3, 2));
    f.stop().await;
}

#[tokio::test]
async fn a_claude_search_goes_to_the_provider_that_takes_searches() {
    // What Claude Code's search tool sends: the one tool is the provider's
    // own, and the request is classed as an errand.
    const SEARCH: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":8}],
      "tool_choice":{"type":"tool","name":"web_search"},
      "messages":[{"role":"user","content":"fixture"}]}"#;
    // The conversation declares the tools the client runs, its search among them.
    const CONVERSATION: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "tools":[{"name":"WebSearch","description":"fixture","input_schema":{"type":"object"}}],
      "messages":[{"role":"user","content":"fixture"}]}"#;
    let failing = || answered(500, FAILURE.into());
    // Its second request is a search.
    let (main, main_seen) = upstream(|n| {
        let id = format!("msg_main_{n}");
        answered(
            200,
            if n == 2 {
                searched_message(&id)
            } else {
                message(&id)
            },
        )
    })
    .await;
    // Its first request is the search.
    let (errand, errand_seen) = upstream(|n| {
        let id = format!("msg_errand_{n}");
        answered(
            200,
            if n == 1 {
                searched_message(&id)
            } else {
                message(&id)
            },
        )
    })
    .await;
    // The provider that searches serves its first two requests only.
    let (search, search_seen) = upstream(move |n| match n {
        1 | 2 => answered(200, searched_message(&format!("msg_search_{n}"))),
        _ => failing(),
    })
    .await;
    let (f, ids) = listed(ClientId::Claude, &[&main, &errand, &search]).await;
    takes(&f, 1, None, Some("aux-model"));
    f.start().await;
    let seen = || {
        (
            main_seen.lock().len(),
            errand_seen.lock().len(),
            search_seen.lock().len(),
        )
    };

    // With no provider set to take searches, a search is the errand it is
    // sent as.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], SEARCH).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (0, 1, 0));
    assert_eq!(
        parsed(&errand_seen.lock()[0]),
        on_model(SEARCH, "aux-model")
    );

    searches(&f, 2, Some((" search-model ", " low ")));
    let view = serde_json::to_value(&f.gateway.view().providers[2]).unwrap();
    assert_eq!(
        (
            &view["takeWebSearch"],
            &view["webSearchModel"],
            &view["webSearchEffort"],
            &view["takeAuxiliary"]
        ),
        (
            &json!(true),
            &json!("search-model"),
            &json!("low"),
            &json!(false)
        )
    );

    // With one, a search is that provider's before it is an errand, on the
    // model and effort the provider names.
    for (n, headers) in [&[AUXILIARY][..], &[]].into_iter().enumerate() {
        let (status, body) = send(&f.gateway, "/v1/messages", headers, SEARCH).await;
        assert_eq!(
            (status, body.as_ref()),
            (
                200,
                searched_message(&format!("msg_search_{}", n + 1)).as_bytes()
            )
        );
        let mut sent = on_model(SEARCH, "search-model");
        sent["output_config"] = json!({"effort": "low"});
        assert_eq!(parsed(&search_seen.lock()[n]), sent);
    }
    assert_eq!(seen(), (0, 1, 2));
    // Other errands and the conversation are whose they were.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 200);
    let (status, _) = send(&f.gateway, "/v1/messages", &[], CONVERSATION).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (1, 2, 2));
    assert_eq!(main_seen.lock()[0].as_ref(), CONVERSATION);

    // A search its provider does not serve is the ordinary queue's, as the
    // client sent it: it does not go on to the providers that take errands
    // as one of theirs.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], SEARCH).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, searched_message("msg_main_2").as_bytes())
    );
    assert_eq!(seen(), (2, 2, 3));
    assert_eq!(main_seen.lock()[1].as_ref(), SEARCH);

    let rows = recorded_once(&f.usage, |rows| {
        rows.len() == 6 && rows.iter().map(|row| row.attempts.len()).sum::<usize>() == 7
    })
    .await;
    let fallen = chain(rows.iter().find(|row| row.attempts.len() == 2).unwrap());
    assert_eq!(
        fallen[0],
        (ids[2].clone(), Some(RoutingDecision::WebSearchTakeover))
    );
    assert_eq!(fallen[1].0, ids[0]);
    assert_ne!(fallen[1].1, Some(RoutingDecision::WebSearchTakeover));
    let taken: Vec<_> = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .filter(|attempt| attempt.provider.as_deref() == Some(ids[2].as_str()))
        .collect();
    assert_eq!(taken.len(), 3);
    for attempt in taken {
        assert_eq!(attempt.requested_model.as_deref(), Some("claude-fixture"));
        assert_eq!(attempt.upstream_model.as_deref(), Some("search-model"));
        assert_eq!(
            attempt.routing_decision,
            Some(RoutingDecision::WebSearchTakeover)
        );
    }
    assert!(rows
        .iter()
        .flat_map(|row| &row.attempts)
        .all(|attempt| attempt.routing_decision.is_some()
            || attempt.provider.as_deref() != Some(ids[2].as_str())));
    f.stop().await;
}

#[tokio::test]
async fn a_grok_search_goes_to_the_provider_that_takes_searches() {
    // What Grok Build's search tool sends: a response of its own, whose only
    // tool is the provider's search.
    const SEARCH: &[u8] = br#"{"model":"grok-fixture","input":"fixture","max_output_tokens":64,
      "store":false,"tools":[{"type":"web_search","filters":{"allowed_domains":["example.invalid"]}}]}"#;
    // A turn of a conversation that leaves its searches to the provider.
    const CONVERSATION: &[u8] = br#"{"model":"grok-fixture","stream":false,
      "input":[{"role":"user","content":"fixture"}],
      "tools":[{"type":"web_search"},{"type":"x_search"},
        {"type":"function","name":"fixture","parameters":{"type":"object"}}]}"#;
    // The first request of the main provider is the search.
    let (main, main_seen) = upstream(|n| {
        let id = format!("resp_main_{n}");
        answered(
            200,
            if n == 1 {
                searched_response(&id)
            } else {
                completed_response(&id)
            },
        )
    })
    .await;
    let (side, side_seen) =
        upstream(|n| answered(200, searched_response(&format!("resp_side_{n}")))).await;
    let (f, ids) = pair(ClientId::Grok, &main, &side).await;
    f.start().await;

    // Nothing is taken over until a provider is set to.
    let (status, _) = send(&f.gateway, "/v1/responses", &[], SEARCH).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(SEARCH)]);

    searches(&f, 1, Some(("search-model", "low")));
    let (status, body) = send(&f.gateway, "/v1/responses", &[], SEARCH).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, searched_response("resp_side_1").as_bytes())
    );
    let mut sent = on_model(SEARCH, "search-model");
    sent["reasoning"] = json!({"effort": "low"});
    assert_eq!(parsed(&side_seen.lock()[0]), sent);
    // The conversation is the queue's, whatever it has the provider search.
    let (status, _) = send(&f.gateway, "/v1/responses", &[], CONVERSATION).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock()[1].as_ref(), CONVERSATION);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (2, 1));

    let rows = recorded(&f.usage, 3).await;
    let taken = rows
        .iter()
        .flat_map(|row| &row.attempts)
        .find(|attempt| attempt.provider.as_deref() == Some(ids[1].as_str()))
        .unwrap();
    assert_eq!(taken.upstream_model.as_deref(), Some("search-model"));
    assert_eq!(
        taken.routing_decision,
        Some(RoutingDecision::WebSearchTakeover)
    );
    f.stop().await;
}

#[tokio::test]
async fn a_provider_takes_over_only_the_kinds_its_client_hands_over() {
    let f = Fixture::new(ClientId::Grok, &["http://127.0.0.1:9/v1".to_owned()]).await;
    let revision = f.gateway.view().revision;
    for (compaction, auxiliary) in [(Some(""), None), (None, Some("small-fixture"))] {
        let refused = f
            .gateway
            .edit(taking(&f, 0, compaction, auxiliary), &revision, &f.home);
        assert!(refused.is_err());
    }
    // A form that switches nothing on is an ordinary save.
    takes(&f, 0, None, None);
    // Grok Build's own form carries the same settings, and of them a Grok
    // provider takes web searches only.
    let form = |field: &str| -> Edit {
        let provider = &f.gateway.view().providers[0];
        serde_json::from_value(json!({
            "op": "saveGrokProvider", "id": provider.id, "baseUrl": provider.base_url,
            "token": "", "protocol": "responses", field: true, "webSearchModel": "search-fixture"
        }))
        .unwrap()
    };
    let revision = f.gateway.view().revision;
    for field in ["takeCompaction", "takeAuxiliary"] {
        assert!(f.gateway.edit(form(field), &revision, &f.home).is_err());
    }
    // A fetched page is DSH's alone to hand over.
    let refused = f.gateway.edit(form("takeWebFetch"), &revision, &f.home);
    assert_eq!(
        refused.err().map(|e| e.message),
        Some("网页抓取请求接管仅适用于 DSH".into())
    );
    f.edit(form("takeWebSearch"));
    let view = serde_json::to_value(&f.gateway.view().providers[0]).unwrap();
    assert_eq!(
        (
            &view["takeWebSearch"],
            &view["webSearchModel"],
            &view["takeWebFetch"]
        ),
        (&json!(true), &json!("search-fixture"), &json!(false))
    );

    // Codex hands over all three.
    let f = Fixture::new(ClientId::Codex, &["http://127.0.0.1:9/v1".to_owned()]).await;
    searches(&f, 0, Some(("search-fixture", "low")));
    takes(&f, 0, Some(""), Some(""));
    let view = serde_json::to_value(&f.gateway.view().providers[0]).unwrap();
    assert_eq!(
        (
            &view["takeWebSearch"],
            &view["webSearchModel"],
            &view["takeCompaction"],
            &view["takeAuxiliary"]
        ),
        (
            &json!(true),
            &json!("search-fixture"),
            &json!(true),
            &json!(true)
        )
    );
    assert!(view.get("searchOnly").is_none());
    // Neither hands a fetched page over, while both hand over their searches.
    for client in [ClientId::Codex, ClientId::Claude] {
        let f = Fixture::new(client, &["http://127.0.0.1:9/v1".to_owned()]).await;
        let revision = f.gateway.view().revision;
        let taking = |delegate| f.gateway.edit(saving(&f, 0, delegate), &revision, &f.home);
        let refused = taking(DelegateEdit {
            take_web_fetch: Some(true),
            ..Default::default()
        });
        assert_eq!(
            refused.err().map(|e| e.message),
            Some("网页抓取请求接管仅适用于 DSH".into()),
            "{client:?}"
        );
        let searching = taking(DelegateEdit {
            take_web_search: Some(true),
            ..Default::default()
        });
        assert!(searching.is_ok(), "{client:?}");
        // Switching it off is no request to take anything.
        f.edit(saving(
            &f,
            0,
            DelegateEdit {
                take_web_fetch: Some(false),
                ..Default::default()
            },
        ));
    }
}

#[tokio::test]
async fn claude_auxiliary_with_web_search_reaches_queued_search_taker_outside_thread_owner() {
    const THREAD_BODY: &[u8] = br#"{"model":"claude-fixture","max_tokens":16,
      "metadata":{"user_id":"user_1_account_1_session_aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"},
      "messages":[{"role":"user","content":"seed"}]}"#;
    const AUX_SEARCH_BODY: &[u8] = br#"{"model":"claude-fixture","max_tokens":16,
      "metadata":{"user_id":"user_1_account_1_session_aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"},
      "tools":[{"type":"web_search_20250305","name":"web_search"}],
      "messages":[{"role":"user","content":"find docs"}]}"#;
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    // An answer that shows no search is one the ordinary queue is asked for.
    let (side, side_seen) =
        upstream(|n| answered(200, searched_message(&format!("msg_side_{n}")))).await;
    let (f, _ids) = pair(ClientId::Claude, &main, &side).await;
    searches(&f, 1, Some(("search-model", "")));
    f.start().await;

    let (status, _) = send(&f.gateway, "/v1/messages", &[], THREAD_BODY).await;
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (1, 0));

    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], AUX_SEARCH_BODY).await;
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (1, 1));
    assert_eq!(
        parsed(&side_seen.lock()[0]),
        on_model(AUX_SEARCH_BODY, "search-model")
    );
    f.stop().await;
}

#[tokio::test]
async fn editable_digest_advances_revision_on_model_map_and_delegates() {
    let f = Fixture::new(ClientId::Claude, &["http://127.0.0.1:9/v1".to_owned()]).await;
    let id = f.gateway.view().providers[0].id.clone();
    let r0 = f.gateway.view().revision;
    f.edit(Edit::ModelMapProvider {
        id: id.clone(),
        mapping: [("claude-sonnet-4-5".to_owned(), "claude-mapped".to_owned())]
            .into_iter()
            .collect(),
    });
    let r1 = f.gateway.view().revision;
    assert_ne!(r0, r1, "model_maps edit must advance gateway view revision");
    searches(&f, 0, Some(("search-fixture", "low")));
    let r2 = f.gateway.view().revision;
    assert_ne!(r1, r2, "delegates edit must advance gateway view revision");
}

/// An upstream that keeps what it is sent, tells `arrived` of each request
/// and answers it with a failure once `proceed` is told.
async fn held(
    arrived: &Arc<tokio::sync::Notify>,
    proceed: &Arc<tokio::sync::Notify>,
) -> (LoopbackServer, Seen) {
    let seen = Seen::default();
    let (bodies, arrived, proceed) = (seen.clone(), arrived.clone(), proceed.clone());
    let upstream = server(move |request, _| {
        let (bodies, arrived, proceed) = (bodies.clone(), arrived.clone(), proceed.clone());
        async move {
            let body = request.into_body().collect().await.unwrap().to_bytes();
            bodies.lock().push(body);
            arrived.notify_one();
            proceed.notified().await;
            answered(500, FAILURE.into())
        }
    })
    .await;
    (upstream, seen)
}

#[tokio::test]
async fn in_manual_mode_a_request_its_taker_failed_goes_on_to_the_provider_chosen_since() {
    for manual_resend in [false, true] {
        let arrived = Arc::new(tokio::sync::Notify::new());
        let proceed = Arc::new(tokio::sync::Notify::new());
        let (side_a, seen_a) = held(&arrived, &proceed).await;
        let (side_b, seen_b) = upstream(|n| answered(200, message(&format!("msg_b_{n}")))).await;
        let (f, ids) = pair(ClientId::Claude, &side_a, &side_b).await;
        f.edit(Edit::Select { id: ids[0].clone() });
        takes(&f, 0, None, Some("aux-model-a"));
        takes(&f, 1, None, Some("aux-model-b"));
        f.start().await;

        let gw = f.gateway.clone();
        let call =
            tokio::spawn(async move { send(&gw, "/v1/messages", &[AUXILIARY], ASKED).await });
        tokio::time::timeout(Duration::from_secs(5), arrived.notified())
            .await
            .unwrap();

        // The other provider is chosen once the first has the request. What
        // holds a request sent once where it is, is the ordinary queue's
        // rule: the one chosen now takes the errand over next.
        f.edit(Edit::Select { id: ids[1].clone() });
        if manual_resend {
            let req_id = f.gateway.view().pending_requests[0].request_id.clone();
            assert_eq!(f.gateway.interrupt_wait(&req_id), "resent");
        } else {
            proceed.notify_waiters();
        }

        let (status, body) = call.await.unwrap();
        assert_eq!(
            (status, body.as_ref()),
            (200, message("msg_b_1").as_bytes()),
            "manual_resend={manual_resend}"
        );
        assert_eq!(seen_a.lock().len(), 1, "manual_resend={manual_resend}");
        assert_eq!(
            parsed(&seen_b.lock()[0]),
            on_model(ASKED, "aux-model-b"),
            "manual_resend={manual_resend}"
        );
        proceed.notify_waiters();
        f.stop().await;
    }
}

#[tokio::test]
async fn in_manual_mode_a_provider_that_takes_nothing_else_takes_over_and_the_chosen_one_has_what_it_fails(
) {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    // It serves its first request only.
    let (only, only_seen) = upstream(|n| match n {
        1 => answered(200, message("msg_only_1")),
        _ => answered(500, FAILURE.into()),
    })
    .await;
    let (other, other_seen) = upstream(|n| answered(200, message(&format!("msg_other_{n}")))).await;
    let (f, ids) = listed(ClientId::Claude, &[&main, &only, &other]).await;
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    // A provider neither chosen nor set to take nothing else takes nothing.
    takes(&f, 2, None, Some("other-model"));
    f.edit(Edit::Select { id: ids[0].clone() });
    f.start().await;
    let seen = || {
        (
            main_seen.lock().len(),
            only_seen.lock().len(),
            other_seen.lock().len(),
        )
    };

    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_only_1").as_bytes())
    );
    assert_eq!(parsed(&only_seen.lock()[0]), on_model(ASKED, "only-model"));
    assert_eq!(seen(), (0, 1, 0));
    // What it fails is the chosen provider's, as the client sent it.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(ASKED)]);
    assert_eq!(seen(), (1, 2, 0));
    // The conversation is the chosen provider's alone.
    let (status, _) = send(&f.gateway, "/v1/messages", &[], ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (2, 2, 0));
    f.stop().await;
}

#[tokio::test]
async fn in_manual_mode_a_request_back_in_the_ordinary_queue_stays_where_it_was_sent() {
    let arrived = Arc::new(tokio::sync::Notify::new());
    let proceed = Arc::new(tokio::sync::Notify::new());
    let (main, main_seen) = held(&arrived, &proceed).await;
    let (only, only_seen) = upstream(|_| answered(500, FAILURE.into())).await;
    let (other, other_seen) = upstream(|n| answered(200, message(&format!("msg_other_{n}")))).await;
    let (f, ids) = listed(ClientId::Claude, &[&main, &only, &other]).await;
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    f.edit(Edit::Select { id: ids[0].clone() });
    f.start().await;

    // The taker fails the errand, and the chosen provider has it next.
    let gateway = f.gateway.clone();
    let call =
        tokio::spawn(async move { send(&gateway, "/v1/messages", &[AUXILIARY], ASKED).await });
    tokio::time::timeout(WAIT, arrived.notified())
        .await
        .unwrap();
    assert_eq!(only_seen.lock().len(), 1);
    // Another is chosen while it is there: what the taker made of the
    // request did not hold it, and what the ordinary queue sent does.
    f.edit(Edit::Select { id: ids[2].clone() });
    proceed.notify_waiters();
    let (status, body) = call.await.unwrap();
    assert_eq!(status, 500);
    assert!(String::from_utf8_lossy(&body).contains("fixture failure"));
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(ASKED)]);
    assert!(other_seen.lock().is_empty());
    f.stop().await;
}

#[tokio::test]
async fn with_the_ordinary_queue_failing_it_too_the_client_has_the_last_failure() {
    let (main, main_seen) = upstream(|_| {
        answered(
            500,
            r#"{"type":"error","error":{"type":"api_error","message":"ordinary failure"}}"#.into(),
        )
    })
    .await;
    let (only, only_seen) = upstream(|_| answered(500, FAILURE.into())).await;
    let (f, ids) = pair(ClientId::Claude, &main, &only).await;
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    f.start().await;

    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(status, 500);
    assert!(String::from_utf8_lossy(&body).contains("ordinary failure"));
    assert!(!main_seen.lock().is_empty());
    // The taker is not asked again as one of the ordinary queue, which it is
    // not.
    assert_eq!(only_seen.lock().len(), 1);
    let rows = recorded_once(&f.usage, |rows| ended_at(rows, 1, &ids[0])).await;
    assert_eq!(
        chain(&rows[0])[0],
        (ids[1].clone(), Some(RoutingDecision::AuxiliaryTakeover))
    );
    f.stop().await;
}

#[tokio::test]
async fn a_request_waiting_on_a_taker_taken_out_of_the_queue_falls_to_the_ordinary_queue() {
    for (endless, a_status, a_body) in [
        (
            false,
            500,
            r#"{"type":"error","error":{"type":"api_error","message":"taker a failed"}}"#,
        ),
        (
            true,
            404,
            r#"{"type":"error","error":{"type":"model_not_found","message":"The model aux-a does not exist"}}"#,
        ),
    ] {
        let (ordinary, ordinary_seen) =
            upstream(|n| answered(200, message(&format!("msg_ord_{n}")))).await;
        let (taker_a, taker_a_seen) = upstream(move |_| answered(a_status, a_body.into())).await;
        let (taker_b, taker_b_seen) =
            upstream(|n| answered(200, message(&format!("msg_b_{n}")))).await;

        let (f, ids) = listed(ClientId::Claude, &[&ordinary, &taker_a, &taker_b]).await;
        takes(&f, 1, None, Some("aux-a"));
        takes(&f, 2, None, Some("aux-b"));
        for index in [1, 2] {
            special(&f, index);
        }
        if endless {
            let mut edit = saving(&f, 1, Default::default());
            if let Edit::SaveProvider { endless_mode, .. } = &mut edit {
                *endless_mode = Some(true);
            }
            f.edit(edit);
        }
        for index in [0, 2] {
            f.edit(Edit::ConcurrencyProvider {
                id: ids[index].clone(),
                max_concurrency: 1,
            });
        }
        f.start().await;

        // With no room at the second taker nor in the ordinary queue, the
        // request the first taker failed waits in line for the second.
        let held_b = occupy(&f, &ids[2]).await;
        let held_ordinary = occupy(&f, &ids[0]).await;
        let gw_req = f.gateway.clone();
        let delegated =
            tokio::spawn(async move { send(&gw_req, "/v1/messages", &[AUXILIARY], ASKED).await });
        settled(|| !taker_a_seen.lock().is_empty() && f.gateway.view().waiting_requests > 0).await;

        // Both takers leave the queue while it waits: the request is the
        // ordinary queue's, whatever the first taker made of it.
        f.edit(Edit::QueueProvider {
            id: ids[1].clone(),
            queued: false,
        });
        f.edit(Edit::QueueProvider {
            id: ids[2].clone(),
            queued: false,
        });
        drop(held_ordinary);

        let (status, body) = tokio::time::timeout(Duration::from_secs(5), delegated)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (status, body.as_ref()),
            (200, message("msg_ord_1").as_bytes()),
            "endless={endless}"
        );
        assert_eq!(taker_a_seen.lock().len(), 1, "endless={endless}");
        assert_eq!(taker_b_seen.lock().len(), 0, "endless={endless}");
        assert_eq!(
            ordinary_seen.lock().as_slice(),
            [Bytes::from_static(ASKED)],
            "endless={endless}"
        );

        drop(held_b);
        f.stop().await;
    }
}

#[tokio::test]
async fn a_provider_that_takes_nothing_else_retries_where_it_was_whatever_the_mode_becomes() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (only, only_seen) = upstream(|n| match n {
        1 => answered(
            429,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"rate limit"}}"#.into(),
        ),
        _ => answered(200, message(&format!("msg_only_{n}"))),
    })
    .await;
    let (f, ids) = pair(ClientId::Claude, &main, &only).await;
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    let mut edit = saving(&f, 1, Default::default());
    if let Edit::SaveProvider {
        endless_mode,
        limit_retry_seconds,
        limit_rest_seconds,
        retry_intensity,
        ..
    } = &mut edit
    {
        *endless_mode = Some(true);
        *limit_retry_seconds = Some(1);
        *limit_rest_seconds = Some(0);
        *retry_intensity = Some(0);
    }
    f.edit(edit);
    f.start().await;

    let gateway = f.gateway.clone();
    let call =
        tokio::spawn(async move { send(&gateway, "/v1/messages", &[AUXILIARY], ASKED).await });
    settled(|| only_seen.lock().len() == 1).await;
    // A provider is chosen by hand while the request waits its interval at
    // the taker, which is one in either mode.
    f.edit(Edit::Select { id: ids[0].clone() });
    let (status, body) = call.await.unwrap();
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_only_2").as_bytes())
    );
    // So it is for a request that comes with one chosen.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_only_3").as_bytes())
    );
    assert_eq!((main_seen.lock().len(), only_seen.lock().len()), (0, 3));
    f.stop().await;
}

#[tokio::test]
async fn a_codex_command_review_is_left_to_the_others_by_a_taker_set_to_leave_it() {
    let (main, main_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
    let (side, side_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_side_{n}")))).await;
    let (next, next_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_next_{n}")))).await;
    let (f, _) = listed(ClientId::Codex, &[&main, &side, &next]).await;
    takes(&f, 1, None, Some("aux-model"));
    special(&f, 1);
    f.edit(saving(
        &f,
        1,
        DelegateEdit {
            auxiliary_skips_review: Some(true),
            ..Default::default()
        },
    ));
    let view = serde_json::to_value(&f.gateway.view().providers[1]).unwrap();
    assert_eq!(view["auxiliarySkipsReview"], json!(true));
    f.start().await;
    let seen = || {
        (
            main_seen.lock().len(),
            side_seen.lock().len(),
            next_seen.lock().len(),
        )
    };
    // The review of a command, as the agent that runs it and as the thread
    // it runs in say so.
    let reviews = [
        [("x-openai-subagent", "guardian")],
        [(
            "x-codex-turn-metadata",
            r#"{"thread_source":"guardian_review","request_kind":"turn"}"#,
        )],
    ];
    let title = [(
        "x-codex-turn-metadata",
        r#"{"thread_source":"thread_title","request_kind":"turn"}"#,
    )];

    // With no other taker of errands, a review is the ordinary queue's as
    // it came.
    for headers in &reviews {
        let (status, _) = send(&f.gateway, "/v1/responses", headers, TURN).await;
        assert_eq!(status, 200, "{headers:?}");
    }
    assert_eq!(seen(), (2, 0, 0));
    assert!(main_seen.lock().iter().all(|body| body.as_ref() == TURN));
    // The taker's other errands are its own.
    let (status, _) = send(&f.gateway, "/v1/responses", &title, TURN).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (2, 1, 0));
    assert_eq!(parsed(&side_seen.lock()[0]), on_model(TURN, "aux-model"));

    // A taker that leaves none has the reviews, and the other errands after
    // the one that takes nothing else.
    takes(&f, 2, None, Some("next-model"));
    for (n, headers) in reviews.iter().enumerate() {
        let (status, _) = send(&f.gateway, "/v1/responses", headers, TURN).await;
        assert_eq!(status, 200, "{headers:?}");
        assert_eq!(parsed(&next_seen.lock()[n]), on_model(TURN, "next-model"));
    }
    let (status, _) = send(&f.gateway, "/v1/responses", &title, TURN).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (2, 2, 2));
    f.stop().await;
}

/// An upstream that counts the turns it is sent, over HTTP or a socket, and
/// completes each.
async fn conversing() -> (LoopbackServer, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let upstream = server(move |mut request, tasks| {
        let seen = seen.clone();
        async move {
            if !request.headers().contains_key("upgrade") {
                let _ = request.into_body().collect().await;
                let turn = seen.fetch_add(1, Ordering::SeqCst) + 1;
                return answered(200, completed_response(&format!("resp_{turn}")));
            }
            let (response, upgrade) = yawc::WebSocket::upgrade(&mut request).unwrap();
            tasks.spawn(async move {
                let mut socket = upgrade.await.unwrap();
                while let Some(frame) = socket.next().await {
                    if frame.opcode() == yawc::OpCode::Close {
                        break;
                    }
                    if frame.opcode() == yawc::OpCode::Ping {
                        socket
                            .send(yawc::Frame::pong(frame.payload().to_vec()))
                            .await
                            .unwrap();
                        continue;
                    }
                    if frame.opcode().is_control() {
                        continue;
                    }
                    let turn = seen.fetch_add(1, Ordering::SeqCst) + 1;
                    socket
                        .send(yawc::Frame::text(completed(turn as u64)))
                        .await
                        .unwrap();
                }
            });
            response.map(|_| replay::empty())
        }
    })
    .await;
    (upstream, hits)
}

#[tokio::test]
async fn a_provider_that_takes_nothing_else_has_no_turn_thread_or_socket_of_the_conversation() {
    let (only, only_hits) = conversing().await;
    let (main, main_hits) = conversing().await;
    // It heads the list, and is set to take new threads besides.
    let (f, ids) = pair(ClientId::Codex, &only, &main).await;
    takes(&f, 0, Some(""), Some(""));
    special(&f, 0);
    f.edit(Edit::TakeoverProvider {
        id: ids[0].clone(),
        handoff_after_compaction: Some(true),
        take_new_threads: Some(true),
    });
    f.start().await;
    let hits = || {
        (
            only_hits.load(Ordering::SeqCst),
            main_hits.load(Ordering::SeqCst),
        )
    };

    // A turn that names no thread, and the first of a thread.
    let (status, _) = send(&f.gateway, "/v1/responses", &[], TURN).await;
    assert_eq!(status, 200);
    let thread = [("session_id", "fixture-thread")];
    let (status, _) = send(&f.gateway, "/v1/responses", &thread, TURN).await;
    assert_eq!(status, 200);
    assert_eq!(hits(), (0, 2));
    let key = super::super::test_support::digest("fixture-thread");
    let ledger = f.gateway.0.compaction.clone();
    settled(|| ledger.owner(&key).as_deref() == Some(ids[1].as_str())).await;
    // A turn sent over a socket.
    let mut socket = websocket(&f.gateway).await;
    socket
        .send(yawc::Frame::text(
            r#"{"type":"response.create","model":"gpt-ws-fixture","input":"fixture"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(
        next_text_frame(&mut socket).await.payload().as_ref(),
        completed(3).as_bytes()
    );
    assert_eq!(hits(), (0, 3));
    // With the ordinary queue empty the conversation has no provider.
    f.edit(Edit::QueueProvider {
        id: ids[1].clone(),
        queued: false,
    });
    let (status, _) = send(&f.gateway, "/v1/responses", &[], TURN).await;
    assert_eq!(status, 503);
    assert_eq!(hits(), (0, 3));
    f.stop().await;
}

#[tokio::test]
async fn a_request_whose_taker_is_cooling_is_the_ordinary_queues_at_once() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (only, only_seen) = upstream(|_| {
        Response::builder()
            .status(429)
            .header("content-type", "application/json")
            .header("retry-after", "30")
            .body(full(
                r#"{"type":"error","error":{"type":"rate_limit_error","message":"rate limit"}}"#,
            ))
            .unwrap()
    })
    .await;
    let (f, ids) = pair(ClientId::Claude, &main, &only).await;
    takes(&f, 1, None, Some("only-model"));
    special(&f, 1);
    f.start().await;

    // The taker is rate limited, and the request the ordinary queue's.
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    assert_eq!((main_seen.lock().len(), only_seen.lock().len()), (1, 1));
    // While it cools the next one does not wait for it, nor is it asked.
    let started = std::time::Instant::now();
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_2").as_bytes())
    );
    assert!(started.elapsed() < Duration::from_millis(900));
    assert_eq!((main_seen.lock().len(), only_seen.lock().len()), (2, 1));
    let rows = recorded_once(&f.usage, |rows| {
        ended_at(rows, 2, &ids[0]) && rows.iter().map(|row| row.attempts.len()).sum::<usize>() == 3
    })
    .await;
    assert!(rows.iter().any(|row| row.attempts.len() == 1));
    f.stop().await;
}

#[tokio::test]
async fn a_request_its_taker_fails_in_passing_is_not_kept_there_for_the_time_the_taker_names() {
    // Codex goes back to the provider a conversation is at once that fails
    // in passing, after the time the provider names. A taker is none: with
    // the request's whole budget shorter than that time, the ordinary queue
    // still has the request at once. Windows takes about two seconds to
    // refuse a connection to a closed loopback port, most of that budget:
    // a taker with no service at all is left to the others there.
    let failures = [Some(503), Some(429), None];
    for failure in failures
        .into_iter()
        .filter(|failure| failure.is_some() || !cfg!(windows))
    {
        let (main, main_seen) =
            upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
        let (side, side_seen) = upstream(move |_| {
            Response::builder()
                .status(failure.unwrap_or(503))
                .header("content-type", "application/json")
                .header("retry-after", "30")
                .body(full(
                    r#"{"error":{"type":"server_error","message":"fixture failure"}}"#,
                ))
                .unwrap()
        })
        .await;
        let (f, ids) = pair(ClientId::Codex, &main, &side).await;
        if failure.is_none() {
            let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            f.edit(form(serde_json::json!({
                "id": ids[1],
                "baseUrl": format!("http://127.0.0.1:{}/v1", closed.local_addr().unwrap().port()),
                "token": FIXTURE_KEY,
            })));
        }
        takes(&f, 1, None, Some("aux-model"));
        special(&f, 1);
        let mut settings = f.gateway.view().settings.clone();
        settings.retry_budget_seconds = 3;
        f.edit(Edit::Settings { settings });
        f.start().await;

        let started = std::time::Instant::now();
        let (status, body) = send(
            &f.gateway,
            "/v1/responses",
            &[("x-openai-subagent", "guardian")],
            TURN,
        )
        .await;
        assert_eq!(
            (status, body.as_ref()),
            (200, completed_response("resp_main_1").as_bytes()),
            "{failure:?}"
        );
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "{failure:?}"
        );
        assert_eq!(
            (main_seen.lock().len(), side_seen.lock().len()),
            (1, usize::from(failure.is_some())),
            "{failure:?}"
        );
        assert_eq!(main_seen.lock()[0].as_ref(), TURN, "{failure:?}");
        let rows = recorded_once(&f.usage, |rows| ended_at(rows, 1, &ids[0])).await;
        assert_eq!(rows[0].attempts.len(), 2, "{failure:?}");
        f.stop().await;
    }
}

#[tokio::test]
async fn a_stream_its_taker_opens_with_a_failure_is_not_kept_there_either() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    // The service fails once the stream has opened, and names a time long
    // after the request's whole budget.
    let (side, side_seen) = upstream(|_| {
        Response::builder()
            .header("content-type", "text/event-stream")
            .header("retry-after", "30")
            .body(full(concat!(
                "event: error\n",
                r#"data: {"type":"error","error":{"type":"api_error","message":"fixture stream failure"}}"#,
                "\n\n"
            )))
            .unwrap()
    })
    .await;
    let (f, ids) = pair(ClientId::Claude, &main, &side).await;
    takes(&f, 1, None, Some("aux-model"));
    special(&f, 1);
    let mut settings = f.gateway.view().settings.clone();
    settings.retry_budget_seconds = 3;
    f.edit(Edit::Settings { settings });
    f.start().await;

    let started = std::time::Instant::now();
    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], ASKED).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    assert!(started.elapsed() < Duration::from_millis(900));
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (1, 1));
    let rows = recorded_once(&f.usage, |rows| ended_at(rows, 1, &ids[0])).await;
    assert_eq!(rows[0].attempts.len(), 2);
    f.stop().await;
}

#[tokio::test]
async fn a_request_the_ordinary_queue_would_not_take_waits_for_its_busy_taker() {
    const SEARCH: &[u8] = br#"{"model":"gpt-request-fixture","query":"fixture"}"#;
    let found = |_| {
        answered(
            200,
            r#"{"model":"gpt-request-fixture","results":[]}"#.into(),
        )
    };
    let (main, main_seen) = upstream(found).await;
    let (side, side_seen) = upstream(found).await;
    let (f, ids) = pair(ClientId::Codex, &main, &side).await;
    searches(&f, 1, Some(("", "")));
    special(&f, 1);
    // The ordinary queue's only provider has room, and takes none but new
    // threads: a search that names no thread is none of its requests.
    f.edit(Edit::TakeoverProvider {
        id: ids[0].clone(),
        handoff_after_compaction: None,
        take_new_threads: Some(true),
    });
    f.edit(Edit::ConcurrencyProvider {
        id: ids[1].clone(),
        max_concurrency: 1,
    });
    f.start().await;

    // Room in the ordinary queue is none for this search: it waits in line
    // for its taker.
    let held = occupy(&f, &ids[1]).await;
    let gateway = f.gateway.clone();
    let waiting =
        tokio::spawn(async move { send(&gateway, "/v1/alpha/search", &[], SEARCH).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    drop(held);
    let (status, _) = waiting.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (0, 1));
    // Without the taker it has no provider.
    f.edit(Edit::QueueProvider {
        id: ids[1].clone(),
        queued: false,
    });
    let (status, _) = send(&f.gateway, "/v1/alpha/search", &[], SEARCH).await;
    assert_eq!(status, 503);
    assert_eq!((main_seen.lock().len(), side_seen.lock().len()), (0, 1));
    f.stop().await;
}

#[tokio::test]
async fn a_claude_compaction_is_asked_of_the_takers_of_nothing_else_before_the_conversations_own() {
    const SESSION: (&str, &str) = ("x-claude-code-session-id", "fixture-session");
    const COMPACTION: (&str, &str) = ("x-claude-code-compaction", "manual");
    let failing = || answered(500, FAILURE.into());
    let (other, other_seen) = upstream(|n| answered(200, message(&format!("msg_other_{n}")))).await;
    // The conversation's provider fails the third request it is sent, and the
    // one that takes nothing else every request after its first.
    let (owner, owner_seen) = upstream(move |n| match n {
        3 => failing(),
        _ => answered(200, message(&format!("msg_owner_{n}"))),
    })
    .await;
    let (only, only_seen) = upstream(move |n| match n {
        1 => answered(200, message("msg_only_1")),
        _ => failing(),
    })
    .await;
    let (f, ids) = listed(ClientId::Claude, &[&other, &owner, &only]).await;
    for index in 0..3 {
        takes(&f, index, Some(""), None);
    }
    special(&f, 2);
    // New conversations are the second provider's, and stay with it.
    f.edit(Edit::TakeoverProvider {
        id: ids[1].clone(),
        handoff_after_compaction: None,
        take_new_threads: Some(true),
    });
    f.start().await;
    let seen = || {
        (
            other_seen.lock().len(),
            owner_seen.lock().len(),
            only_seen.lock().len(),
        )
    };
    let (status, _) = send(&f.gateway, "/v1/messages", &[SESSION], ASKED).await;
    assert_eq!(status, 200);
    let key = super::super::test_support::digest("fixture-session");
    let ledger = f.gateway.0.compaction.clone();
    settled(|| ledger.owner(&key).as_deref() == Some(ids[1].as_str())).await;
    assert_eq!(seen(), (0, 1, 0));

    // The provider that takes nothing else has the compaction first; the
    // conversation's own comes before the rest of the ordinary queue only.
    let compaction = [SESSION, COMPACTION];
    for asked in [(0, 1, 1), (0, 2, 2), (1, 3, 3)] {
        let (status, _) = send(&f.gateway, "/v1/messages", &compaction, ASKED).await;
        assert_eq!(status, 200, "{asked:?}");
        assert_eq!(seen(), asked);
    }
    let rows = recorded_once(&f.usage, |rows| {
        rows.len() == 4 && rows.iter().map(|row| row.attempts.len()).sum::<usize>() == 7
    })
    .await;
    let taken = Some(RoutingDecision::CompactionTakeover);
    let longest = rows.iter().max_by_key(|row| row.attempts.len()).unwrap();
    assert_eq!(
        chain(longest),
        [
            (ids[2].clone(), taken),
            (ids[1].clone(), taken),
            (ids[0].clone(), taken)
        ]
    );
    assert_eq!(ledger.owner(&key).as_deref(), Some(ids[1].as_str()));

    // With no provider that takes nothing else the conversation's own is
    // first, ahead of the one before it in the list, as it was.
    f.edit(Edit::QueueProvider {
        id: ids[2].clone(),
        queued: false,
    });
    let (status, _) = send(&f.gateway, "/v1/messages", &compaction, ASKED).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (1, 4, 3));
    f.stop().await;
}

#[tokio::test]
async fn a_codex_compaction_is_asked_of_the_threads_own_provider_before_any_other() {
    const COMPACT: &[u8] = br#"{"model":"gpt-request-fixture","input":[{"role":"user","content":"fixture"},{"type":"compaction_trigger"}]}"#;
    let (owner, owner_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_owner_{n}")))).await;
    let (only, only_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_only_{n}")))).await;
    let (f, ids) = pair(ClientId::Codex, &owner, &only).await;
    for index in 0..2 {
        takes(&f, index, Some(""), None);
    }
    special(&f, 1);
    f.start().await;
    let seen = || (owner_seen.lock().len(), only_seen.lock().len());

    let thread = [("session_id", "fixture-thread")];
    let (status, _) = send(&f.gateway, "/v1/responses", &thread, TURN).await;
    assert_eq!(status, 200);
    let key = super::super::test_support::digest("fixture-thread");
    let ledger = f.gateway.0.compaction.clone();
    settled(|| ledger.owner(&key).as_deref() == Some(ids[0].as_str())).await;
    // What a compaction writes is read back where the thread is: its own
    // provider has it ahead of the one that takes nothing else.
    let (status, _) = send(&f.gateway, "/v1/responses", &thread, COMPACT).await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (2, 0));
    // The compaction of a thread that is nobody's goes by the list.
    let (status, _) = send(
        &f.gateway,
        "/v1/responses",
        &[("session_id", "fixture-other-thread")],
        COMPACT,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(seen(), (2, 1));
    f.stop().await;
}

#[tokio::test]
async fn a_request_in_line_for_a_provider_since_set_to_take_nothing_else_leaves_the_line_at_once() {
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (other, other_seen) = upstream(|n| answered(200, message(&format!("msg_other_{n}")))).await;
    let (f, ids) = pair(ClientId::Claude, &main, &other).await;
    f.edit(Edit::Mode {
        mode: "manual".into(),
    });
    f.edit(Edit::Select { id: ids[0].clone() });
    f.edit(Edit::ConcurrencyProvider {
        id: ids[0].clone(),
        max_concurrency: 1,
    });
    f.start().await;

    // The chosen provider is full, and the request waits in line for it.
    let held = occupy(&f, &ids[0]).await;
    let gateway = f.gateway.clone();
    let waiting = tokio::spawn(async move { send(&gateway, "/v1/messages", &[], ASKED).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    // Set to take nothing else, it is chosen no more: the request is the
    // other's without waiting for the room it was in line for.
    special(&f, 0);
    assert_eq!(f.gateway.view().selected.as_deref(), Some(ids[1].as_str()));
    let (status, body) = tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .expect("the request stayed in line")
        .unwrap();
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_other_1").as_bytes())
    );
    assert_eq!((main_seen.lock().len(), other_seen.lock().len()), (0, 1));
    drop(held);
    f.stop().await;
}

#[tokio::test]
async fn a_turn_in_line_for_the_provider_its_response_is_at_is_refused_once_that_takes_nothing_else(
) {
    const NEXT: &[u8] = br#"{"model":"gpt-request-fixture","stream":false,
      "previous_response_id":"resp_main_1","input":[{"role":"user","content":"fixture"}]}"#;
    let (main, main_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_main_{n}")))).await;
    let (other, other_seen) =
        upstream(|n| answered(200, completed_response(&format!("resp_other_{n}")))).await;
    let (f, ids) = pair(ClientId::Codex, &main, &other).await;
    f.edit(Edit::ConcurrencyProvider {
        id: ids[0].clone(),
        max_concurrency: 1,
    });
    f.start().await;
    let (status, _) = send(&f.gateway, "/v1/responses", &[], TURN).await;
    assert_eq!(status, 200);

    // The turn that follows the response waits for the provider it is at.
    let held = occupy(&f, &ids[0]).await;
    let gateway = f.gateway.clone();
    let waiting = tokio::spawn(async move { send(&gateway, "/v1/responses", &[], NEXT).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    // It goes nowhere else: with that provider out of the ordinary queue the
    // client is told so at once.
    special(&f, 0);
    let (status, body) = tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .expect("the turn stayed in line")
        .unwrap();
    assert_eq!(status, 409, "{}", String::from_utf8_lossy(&body));
    assert_eq!((main_seen.lock().len(), other_seen.lock().len()), (1, 0));
    drop(held);
    f.stop().await;
}
