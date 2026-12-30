//! The two tools DSH asks a provider for at addresses of their own: a web
//! search and a fetched page. Upstreams are loopback fixtures.
use super::*;
use crate::usage::model::{Filter, Operation, Record, RoutingDecision};

const SEARCH: &str = "/v1/tools/search";
const FETCH: &str = "/v1/tools/fetch";
// Spaced as no serializer would: what reaches the provider is what was sent.
const SEARCH_BODY: &[u8] = br#"{ "query" : "fixture search",  "count":5, "need_content":false }"#;
const FETCH_BODY: &[u8] = br#"{ "url" : "https://example.invalid/page" }"#;
const FOUND: &[u8] = br#"{"results":[{"url":"https://example.invalid/","title":"fixture","snippet":"fixture","date":""}]}"#;
const PAGE: &[u8] = br#"{"content":"fixture page"}"#;
const RATE: &str = "0.00075";

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    provider: usize,
    path: String,
    authorization: Option<String>,
    body: Vec<u8>,
}
struct Upstreams {
    servers: Vec<crate::gateway::grok_protocol_tests::LoopbackServer>,
    seen: Arc<Mutex<Vec<Seen>>>,
}
impl Upstreams {
    /// `count` providers, each answering a request for `path` as `answer` says.
    async fn new<F>(count: usize, answer: F) -> Self
    where
        F: Fn(usize, &str) -> Response<replay::WireBody> + Clone + Send + Sync + 'static,
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut servers = vec![];
        for provider in 0..count {
            let seen = seen.clone();
            let answer = answer.clone();
            servers.push(
                server(move |request| {
                    let seen = seen.clone();
                    let answer = answer.clone();
                    async move {
                        let (parts, body) = request.into_parts();
                        let body = body.collect().await.unwrap().to_bytes();
                        let path = parts.uri.path().to_owned();
                        seen.lock().push(Seen {
                            provider,
                            path: path.clone(),
                            authorization: parts
                                .headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned),
                            body: body.to_vec(),
                        });
                        answer(provider, &path)
                    }
                })
                .await,
            );
        }
        Self { servers, seen }
    }
    fn bases(&self) -> Vec<String> {
        self.servers.iter().map(|s| s.url("/v1")).collect()
    }
    /// Who was asked for what, in order.
    fn asked(&self) -> Vec<(usize, String)> {
        self.seen
            .lock()
            .iter()
            .map(|seen| (seen.provider, seen.path.clone()))
            .collect()
    }
    fn count(&self, path: &str) -> usize {
        self.seen.lock().iter().filter(|s| s.path == path).count()
    }
}
fn reply(status: u16, body: impl Into<Vec<u8>>) -> Response<replay::WireBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(replay::full(body.into()))
        .unwrap()
}
/// What a provider in good order answers.
fn served(path: &str) -> Response<replay::WireBody> {
    match path {
        SEARCH => reply(200, FOUND),
        FETCH => reply(200, PAGE),
        _ => success(),
    }
}
fn asked(provider: usize, path: &str) -> (usize, String) {
    (provider, path.to_owned())
}

impl Fixture {
    async fn send(&self, method: reqwest::Method, path: &str, body: &[u8]) -> reqwest::Response {
        let token = self.gateway.0.inner.lock().store.local_token.clone();
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap()
            .request(
                method,
                format!(
                    "http://127.0.0.1:{}{path}",
                    self.gateway.listener_view().port
                ),
            )
            .bearer_auth(token)
            .header("content-type", "application/json")
            .header("user-agent", "fixture-tool-agent")
            .body(body.to_vec())
            .send()
            .await
            .unwrap();
        crate::gateway::test_support::in_english(response).await
    }
    async fn tool(&self, path: &str, body: &[u8]) -> reqwest::Response {
        self.send(reqwest::Method::POST, path, body).await
    }
    /// A tool call answered in full: its status and what came back.
    async fn called(&self, path: &str, body: &[u8]) -> (u16, bytes::Bytes) {
        let response = self.tool(path, body).await;
        (response.status().as_u16(), response.bytes().await.unwrap())
    }
    fn change(&self, edit: Edit) -> View {
        self.gateway
            .edit(edit, &self.gateway.view().revision, self.home.path())
            .unwrap()
    }
    /// The form of the provider at `index`, as its dialog sends it.
    fn form(&self, index: usize, fields: Value) -> Edit {
        let provider = &self.gateway.view().providers[index];
        let mut form = json!({
            "op": "saveDshProvider", "id": provider.id, "baseUrl": provider.base_url,
            "token": "", "protocol": "chat_completions"
        });
        for (key, value) in fields.as_object().unwrap() {
            form[key] = value.clone();
        }
        serde_json::from_value(form).unwrap()
    }
    /// Which of the two tools the provider at `index` takes; `None` leaves
    /// one as it is.
    fn takes(&self, index: usize, search: Option<bool>, fetch: Option<bool>) -> View {
        let mut fields = json!({});
        if let Some(search) = search {
            fields["takeWebSearch"] = search.into();
        }
        if let Some(fetch) = fetch {
            fields["takeWebFetch"] = fetch.into();
        }
        self.change(self.form(index, fields))
    }
    fn rows(&self) -> Vec<Record> {
        self.usage
            .query(|s| Ok(s.logs(&Filter::default())?.rows))
            .unwrap()
    }
    /// The requests recorded since `known` was last filled, oldest first,
    /// once there are `count` of them.
    async fn recorded(&self, known: &mut Vec<String>, count: usize) -> Vec<Record> {
        let fresh = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let mut rows: Vec<_> = self
                    .rows()
                    .into_iter()
                    .filter(|row| !known.contains(&row.id))
                    .collect();
                if rows.len() >= count && rows.iter().all(|row| row.final_attempt().is_some()) {
                    rows.sort_by_key(|row| row.started_at);
                    break rows;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the tool calls were not recorded");
        known.extend(fresh.iter().map(|row| row.id.clone()));
        fresh
    }
}
/// Calls made one after the other may be recorded in the same millisecond:
/// what tells them apart is what each asked for.
fn by_operation(mut records: Vec<Record>) -> Vec<Record> {
    records.sort_by_key(|record| record.final_attempt().unwrap().operation.as_str());
    records
}
fn takeover(record: &Record) -> Option<RoutingDecision> {
    record
        .final_attempt()
        .and_then(|attempt| attempt.routing_decision)
        .filter(|decision| {
            matches!(
                decision,
                RoutingDecision::WebSearchTakeover | RoutingDecision::WebFetchTakeover
            )
        })
}

#[tokio::test]
async fn a_tool_nobody_takes_is_an_ordinary_request_sent_on_as_it_came() {
    let upstreams = Upstreams::new(2, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    // Nothing is taken until a provider is told to.
    for provider in &fixture.gateway.view().providers {
        assert!(!provider.take_web_search && !provider.take_web_fetch);
    }
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    // The first of the queue answers both: at the provider's own address for
    // the tool, with the provider's key, and with the bytes the client sent.
    let key = Some("Bearer fixture-upstream".to_owned());
    assert_eq!(
        *upstreams.seen.lock(),
        [
            Seen {
                provider: 0,
                path: SEARCH.into(),
                authorization: key.clone(),
                body: SEARCH_BODY.to_vec()
            },
            Seen {
                provider: 0,
                path: FETCH.into(),
                authorization: key,
                body: FETCH_BODY.to_vec()
            },
        ]
    );
    let records = by_operation(fixture.recorded(&mut vec![], 2).await);
    for (record, operation) in records
        .iter()
        .zip([Operation::WebFetch, Operation::WebSearch])
    {
        let attempt = record.final_attempt().unwrap();
        assert_eq!(attempt.operation, operation);
        assert_eq!(attempt.status, Some(200));
        // Neither asks for a model, and none is given to it.
        assert_eq!(
            (&attempt.requested_model, &attempt.upstream_model),
            (&None, &None)
        );
        assert_eq!(takeover(record), None);
        let price = attempt.price.as_ref().unwrap();
        assert_eq!(price.cost, RATE);
        assert_eq!(price.rates["cost_per_request"], RATE);
        assert_eq!(price.model, operation.as_str());
        assert_eq!(attempt.grouping_model(), Some(operation.as_str()));
    }
    // Each is found under its own operation, and a search is no page.
    for (operation, count) in [("web_search", 1), ("web_fetch", 1), ("model", 0)] {
        let rows = fixture
            .usage
            .query(|s| {
                Ok(s.logs(&Filter {
                    operation: Some(operation.into()),
                    ..Default::default()
                })?
                .rows)
            })
            .unwrap();
        assert_eq!(rows.len(), count, "{operation}");
    }
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_tool_call_tells_nothing_of_the_client_that_made_it() {
    let upstreams = Upstreams::new(1, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    let agent = || {
        fixture
            .gateway
            .request_state()
            .effective_user_agent()
            .map(<[u8]>::to_vec)
    };
    let mut known = vec![];
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await.0, 200);
    assert_eq!(fixture.called(SEARCH, SEARCH_BODY).await.0, 200);
    fixture.recorded(&mut known, 2).await;
    assert_eq!(agent(), None);
    // A turn of the conversation is what says who the client is.
    let response = fixture
        .send(
            reqwest::Method::POST,
            "/v1/chat/completions",
            json!({"model": models::FLASH, "messages": [{"role": "user", "content": "fixture"}]})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap();
    fixture.recorded(&mut known, 1).await;
    assert_eq!(agent().as_deref(), Some(&b"fixture-tool-agent"[..]));
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_tool_some_provider_takes_stays_among_those_that_take_it() {
    // The first provider takes nothing, the second fails its searches, the
    // third serves them.
    let upstreams = Upstreams::new(3, |provider, path| match (provider, path) {
        (1, SEARCH) => reply(503, "unavailable"),
        _ => served(path),
    })
    .await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    fixture.takes(1, Some(true), None);
    let view = fixture.takes(2, Some(true), None);
    assert_eq!(
        view.providers
            .iter()
            .map(|p| (p.take_web_search, p.take_web_fetch))
            .collect::<Vec<_>>(),
        [(false, false), (true, false), (true, false)]
    );
    let mut known = vec![];
    // A search is its takers' first, in their order: the one that fails it
    // hands it to the next, and the head of the ordinary queue does not see
    // what a taker served.
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(upstreams.asked(), [asked(1, SEARCH), asked(2, SEARCH)]);
    let search = fixture.recorded(&mut known, 1).await;
    assert_eq!(
        takeover(&search[0]),
        Some(RoutingDecision::WebSearchTakeover)
    );
    assert_eq!(
        search[0].final_attempt().unwrap().operation,
        Operation::WebSearch
    );
    // Nobody takes pages, so a page is the ordinary queue's.
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked()[2..], [asked(0, FETCH)]);
    assert_eq!(takeover(&fixture.recorded(&mut known, 1).await[0]), None);
    // Once one does, pages are that provider's alone.
    fixture.takes(2, None, Some(true));
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked()[3..], [asked(2, FETCH)]);
    let page = fixture.recorded(&mut known, 1).await;
    assert_eq!(takeover(&page[0]), Some(RoutingDecision::WebFetchTakeover));
    assert_eq!(
        page[0].final_attempt().unwrap().operation,
        Operation::WebFetch
    );
    // Taken out of the queue, a provider takes nothing: with no taker left in
    // it, pages are ordinary requests again.
    let id = fixture.gateway.view().providers[2].id.clone();
    fixture.change(Edit::QueueProvider { id, queued: false });
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked()[4..], [asked(0, FETCH)]);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_tool_goes_only_to_a_provider_that_may_serve_it() {
    use crate::gateway::model::Ability;
    let upstreams = Upstreams::new(2, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    // The head of the queue is set never to serve searches; pages it serves.
    fixture.change(fixture.form(0, json!({"abilities": {"tool_search": "off"}})));
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked(), [asked(1, SEARCH), asked(0, FETCH)]);
    // Set to take searches over, it still takes none: they stay the ordinary
    // queue's, without it.
    fixture.takes(0, Some(true), None);
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(upstreams.asked()[2..], [asked(1, SEARCH)]);
    // Seen not to serve pages, it is passed over for them too.
    let provider = fixture.gateway.0.inner.lock().store.providers[0].clone();
    fixture.gateway.abilities().learn_unsupported(
        &provider,
        Ability::ToolFetch,
        std::time::SystemTime::now(),
    );
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked()[3..], [asked(1, FETCH)]);
    // Its conversations are its own as before.
    let response = fixture.request(models::FLASH, false).await;
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap();
    assert_eq!(
        upstreams.asked().last(),
        Some(&asked(0, "/v1/chat/completions"))
    );
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_tool_its_takers_all_fail_falls_to_the_ordinary_queue() {
    let upstreams = Upstreams::new(2, |provider, path| match (provider, path) {
        (1, FETCH) => reply(500, r#"{"error":{"message":"fixture failure"}}"#),
        _ => served(path),
    })
    .await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    // The one provider that takes pages takes nothing else.
    fixture.change(fixture.form(1, json!({"takeWebFetch": true, "specialOnly": true})));
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    // The taker had the page first, and the head of the ordinary queue once
    // it failed, as the client sent it.
    let seen = upstreams.asked();
    let (last, taken) = seen.split_last().unwrap();
    assert!(!taken.is_empty());
    assert!(taken.iter().all(|seen| seen == &asked(1, FETCH)));
    assert_eq!(last, &asked(0, FETCH));
    assert_eq!(upstreams.seen.lock().last().unwrap().body, FETCH_BODY);
    // Both are in the one record of the call, the last as an ordinary one.
    let record = &fixture.recorded(&mut vec![], 1).await[0];
    assert_eq!(
        record.attempts[0].routing_decision,
        Some(RoutingDecision::WebFetchTakeover)
    );
    assert_eq!(takeover(record), None);
    assert_eq!(record.final_attempt().unwrap().status, Some(200));
    // The taker has no conversation, with the ordinary queue's provider out
    // of the queue either.
    let response = fixture.request(models::FLASH, false).await;
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap();
    assert_eq!(
        upstreams.asked().last(),
        Some(&asked(0, "/v1/chat/completions"))
    );
    let id = fixture.gateway.view().providers[0].id.clone();
    fixture.change(Edit::QueueProvider { id, queued: false });
    let asked_before = upstreams.asked().len();
    let response = fixture.request(models::FLASH, false).await;
    assert_ne!(response.status(), 200);
    response.bytes().await.unwrap();
    assert_eq!(upstreams.asked().len(), asked_before);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn in_manual_mode_only_the_chosen_provider_counts() {
    let upstreams = Upstreams::new(2, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), true).await;
    let mut known = vec![];
    // What a provider that was not chosen takes changes nothing.
    fixture.takes(1, Some(true), Some(true));
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(upstreams.asked(), [asked(0, FETCH)]);
    assert_eq!(takeover(&fixture.recorded(&mut known, 1).await[0]), None);
    // The chosen one takes pages and no searches: both are still its own, the
    // page as one it took over.
    fixture.takes(0, None, Some(true));
    assert_eq!(fixture.called(FETCH, FETCH_BODY).await, (200, PAGE.into()));
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(upstreams.asked()[1..], [asked(0, FETCH), asked(0, SEARCH)]);
    let records = by_operation(fixture.recorded(&mut known, 2).await);
    assert_eq!(
        records.iter().map(takeover).collect::<Vec<_>>(),
        [Some(RoutingDecision::WebFetchTakeover), None]
    );
    // Choosing the other moves both to it.
    let id = fixture.gateway.view().providers[1].id.clone();
    fixture.change(Edit::Select { id });
    assert_eq!(
        fixture.called(SEARCH, SEARCH_BODY).await,
        (200, FOUND.into())
    );
    assert_eq!(upstreams.asked()[3..], [asked(1, SEARCH)]);
    assert_eq!(
        takeover(&fixture.recorded(&mut known, 1).await[0]),
        Some(RoutingDecision::WebSearchTakeover)
    );
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn what_a_tool_is_refused_for_cools_neither_the_conversation_nor_the_other_tool() {
    for (status, taken, failing, working) in [
        (429, false, SEARCH, FETCH),
        (429, true, FETCH, SEARCH),
        (500, false, FETCH, SEARCH),
        (500, true, SEARCH, FETCH),
    ] {
        let upstreams = Upstreams::new(1, move |_, path| {
            if path != failing {
                return served(path);
            }
            let mut response = Response::builder()
                .status(status)
                .header("content-type", "application/json");
            if status == 429 {
                response = response.header("retry-after", "60");
            }
            response
                .body(replay::full(
                    json!({"error":{"message":"fixture refusal"}}).to_string(),
                ))
                .unwrap()
        })
        .await;
        let case = format!("{status} taken={taken} {failing}");
        let fixture = Fixture::new(&upstreams.bases(), false).await;
        if taken {
            fixture.takes(0, Some(true), Some(true));
        }
        // The call is refused, or is still waiting for the tool to cool when
        // the client gives up: it is not answered with a result either way.
        let refused = || async {
            let call = fixture.send(reqwest::Method::POST, failing, b"{}");
            if let Ok(response) = tokio::time::timeout(Duration::from_secs(1), call).await {
                assert!(response.status().as_u16() >= 400, "{case}");
            }
        };
        refused().await;
        let failed = upstreams.count(failing);
        assert!(failed >= 1, "{case}");
        // The provider itself is as it was: a turn of the conversation and
        // the other tool reach it at once.
        let response = fixture.request(models::FLASH, false).await;
        assert_eq!(response.status(), 200, "{case}");
        response.bytes().await.unwrap();
        let (other, _) = fixture.called(working, b"{}").await;
        assert_eq!(other, 200, "{case}");
        assert_eq!(
            upstreams
                .asked()
                .into_iter()
                .filter(|(_, path)| path != failing)
                .collect::<Vec<_>>(),
            [asked(0, "/v1/chat/completions"), asked(0, working)],
            "{case}"
        );
        // What went wrong is kept against the tool, under its own name, and
        // nothing of it against the provider or the other tool.
        let view = fixture.gateway.view();
        let provider = &view.providers[0];
        assert!(
            provider.health.available && provider.health.failures == 0,
            "{case}"
        );
        let tool = |path: &str| {
            let name = if path == SEARCH {
                "web_search"
            } else {
                "web_fetch"
            };
            provider
                .model_health
                .iter()
                .find(|row| row.model == name)
                .map(|row| (row.health.available, row.health.failures))
        };
        let (available, failures) = tool(failing).expect(&case);
        assert!(!available || failures > 0, "{case}");
        assert!(
            tool(working).is_none_or(|(available, failures)| available && failures == 0),
            "{case}"
        );
        if status == 429 {
            // A tool that was limited has a cooldown of its own to wait out,
            // and the provider is not asked for it again meanwhile.
            assert!(!available, "{case}");
            refused().await;
            assert_eq!(upstreams.count(failing), failed, "{case}");
        }
        fixture.gateway.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_tool_is_charged_for_what_its_response_holds() {
    let answer: Arc<Mutex<(u16, Vec<u8>)>> = Arc::default();
    let next = answer.clone();
    let upstreams = Upstreams::new(1, move |_, _| {
        let (status, body) = next.lock().clone();
        if status == 204 {
            return Response::builder()
                .status(204)
                .body(replay::full(Vec::new()))
                .unwrap();
        }
        reply(status, body)
    })
    .await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    let mut known = vec![];
    let long = json!({"content": "fixture ".repeat(200_000)}).to_string();
    let filled = json!({"results": (0..80).map(|index| json!({
        "url": format!("https://example.invalid/{index}"), "title": "fixture", "snippet": "fixture"
    })).collect::<Vec<_>>()})
    .to_string();
    // What came back, and how many times it is charged: `None` leaves the
    // request without a price.
    let cases: [(&str, u16, &[u8], Option<u64>); 18] = [
        (SEARCH, 200, FOUND, Some(1)),
        (SEARCH, 200, filled.as_bytes(), Some(1)),
        (SEARCH, 200, br#"{"results":[]}"#, Some(0)),
        (SEARCH, 200, br#"{"results":null}"#, Some(0)),
        (SEARCH, 200, br#"{"code":0}"#, Some(0)),
        (SEARCH, 204, b"", Some(0)),
        // A search is charged for its results, whatever else it says.
        (
            SEARCH,
            200,
            br#"{"results":[],"content":"fixture"}"#,
            Some(0),
        ),
        (SEARCH, 200, br#"{"content":"fixture"}"#, Some(0)),
        (
            SEARCH,
            200,
            br#"{"results":[{"url":"https://example.invalid/"}],"content":""}"#,
            Some(1),
        ),
        (SEARCH, 400, br#"{"error":{"message":"fixture"}}"#, None),
        (FETCH, 200, PAGE, Some(1)),
        (FETCH, 200, long.as_bytes(), Some(1)),
        (FETCH, 200, br#"{"content":""}"#, Some(0)),
        (FETCH, 200, br#"{"title":"fixture"}"#, Some(0)),
        (FETCH, 204, b"", Some(0)),
        // A page is charged for its text, whatever else it says.
        (
            FETCH,
            200,
            br#"{"results":[],"content":"fixture"}"#,
            Some(1),
        ),
        (
            FETCH,
            200,
            br#"{"results":[{"url":"https://example.invalid/"}]}"#,
            Some(0),
        ),
        (FETCH, 404, br#"{"error":{"message":"fixture"}}"#, None),
    ];
    let mut charged = 0;
    for (path, status, body, quantity) in cases {
        let case = format!("{path} {status} {}", String::from_utf8_lossy(body).len());
        *answer.lock() = (status, body.to_vec());
        let (answered, returned) = fixture
            .called(
                path,
                if path == SEARCH {
                    SEARCH_BODY
                } else {
                    FETCH_BODY
                },
            )
            .await;
        // What the provider said is the client's to read, charged or not.
        assert_eq!((answered, &returned[..]), (status, body), "{case}");
        let record = fixture.recorded(&mut known, 1).await.remove(0);
        let attempt = record.final_attempt().unwrap();
        assert_eq!(
            attempt.operation,
            if path == SEARCH {
                Operation::WebSearch
            } else {
                Operation::WebFetch
            },
            "{case}"
        );
        let Some(quantity) = quantity else {
            assert!(attempt.price.is_none(), "{case}");
            continue;
        };
        charged += quantity;
        let price = attempt.price.as_ref().expect(&case);
        assert_eq!(price.cost, if quantity == 1 { RATE } else { "0" }, "{case}");
        // The rate is the tool's whatever the response held.
        assert_eq!(price.rates["cost_per_request"], RATE, "{case}");
        assert_eq!(
            price.basis.as_ref().unwrap()["quantity"],
            quantity,
            "{case}"
        );
        assert_eq!(attempt.billable, Some(quantity == 1), "{case}");
    }
    assert_eq!(charged, 6);
    // A page that is not there is the request's own failure: the provider is
    // asked for the next one all the same.
    assert_eq!(upstreams.seen.lock().len(), cases.len());
    assert!(fixture.gateway.view().providers[0].health.available);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn only_a_post_to_one_of_the_two_addresses_is_a_tool() {
    let upstreams = Upstreams::new(1, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    fixture.takes(0, Some(true), Some(true));
    for (method, path) in [
        (reqwest::Method::GET, SEARCH),
        (reqwest::Method::GET, FETCH),
        (reqwest::Method::PUT, FETCH),
        (reqwest::Method::DELETE, SEARCH),
        (reqwest::Method::POST, "/v1/tools"),
        (reqwest::Method::POST, "/v1/tools/search/"),
        (reqwest::Method::POST, "/v1/tools/fetch/more"),
        (reqwest::Method::POST, "/v1/tools/other"),
    ] {
        let response = fixture.send(method.clone(), path, b"{}").await;
        assert_eq!(response.status(), 503, "{method} {path}");
        assert!(
            response
                .text()
                .await
                .unwrap()
                .contains("No provider is available"),
            "{method} {path}"
        );
    }
    assert!(upstreams.seen.lock().is_empty());
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_dsh_provider_is_told_which_tools_to_take_and_keeps_what_it_was_told() {
    let upstreams = Upstreams::new(1, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    let shown = |view: &View, index: usize| {
        let provider = serde_json::to_value(&view.providers[index]).unwrap();
        (
            provider["takeWebSearch"].as_bool().unwrap(),
            provider["takeWebFetch"].as_bool().unwrap(),
        )
    };
    // A provider added to DSH takes neither until told to.
    assert_eq!(shown(&fixture.gateway.view(), 0), (false, false));
    let added = fixture.change(
        serde_json::from_value(json!({
            "op": "saveDshProvider", "name": "Added",
            "baseUrl": "https://added.example.invalid/v1", "token": "fixture-added",
            "protocol": "chat_completions"
        }))
        .unwrap(),
    );
    assert_eq!(shown(&added, 1), (false, false));
    assert!(fixture.gateway.0.inner.lock().store.delegates.is_empty());

    assert_eq!(
        shown(&fixture.takes(0, Some(true), Some(true)), 0),
        (true, true)
    );
    // A form without the two fields leaves them as saved, and one that
    // switches one off leaves the other.
    assert_eq!(shown(&fixture.takes(0, None, None), 0), (true, true));
    assert_eq!(
        shown(&fixture.takes(0, Some(false), None), 0),
        (false, true)
    );
    assert_eq!(
        shown(&fixture.takes(0, None, Some(false)), 0),
        (false, false)
    );
    assert!(fixture.gateway.0.inner.lock().store.delegates.is_empty());
    assert_eq!(shown(&fixture.takes(0, Some(true), None), 0), (true, false));
    fixture.takes(0, None, Some(true));
    {
        let state = fixture.gateway.0.inner.lock();
        let id = &state.store.providers[0].id;
        // Saved as the two switches and nothing else: DSH names no model for
        // a tool, so none is kept for one.
        assert_eq!(
            serde_json::to_value(&state.store.delegates[id]).unwrap(),
            json!({"webSearch": true, "webFetch": true})
        );
    }
    // A form that names a model or an effort for searches is not DSH's.
    for field in [
        "webSearchModel",
        "webSearchEffort",
        "takeCompaction",
        "takeAuxiliary",
    ] {
        let form = fixture.form(
            0,
            json!({field: if field.starts_with("take") { json!(true) } else { json!("fixture") }}),
        );
        fixture.change(form);
        let state = fixture.gateway.0.inner.lock();
        let id = &state.store.providers[0].id;
        assert_eq!(
            serde_json::to_value(&state.store.delegates[id]).unwrap(),
            json!({"webSearch": true, "webFetch": true}),
            "{field}"
        );
    }
    // A copy takes what its original takes.
    let id = fixture.gateway.view().providers[0].id.clone();
    let copied = fixture.change(Edit::DuplicateProvider { id });
    assert_eq!(shown(&copied, 0), (true, true));
    assert_eq!(shown(&copied, 1), (true, true));
    assert_eq!(shown(&copied, 2), (false, false));
    fixture.gateway.stop().await.unwrap();
}

/// What a plugin's config holds for `key` in the attached profile's patch.
fn setting(fixture: &Fixture, id: &str, key: &str) -> Option<String> {
    let raw = fs::read_to_string(fixture.home.path().join("profiles/default").join(PATCH)).unwrap();
    let (_, row) = find_row(&sequence(&raw).unwrap(), id).unwrap()?;
    string(row.get_mapping("config")?.get(key))
}
/// Whether the profile on disk sends each of the two tools to the gateway.
/// A tool's three settings are there together or not at all.
fn sent(fixture: &Fixture) -> (bool, bool) {
    let base = format!(
        "http://127.0.0.1:{}/v1/tools",
        fixture.gateway.listener_view().port
    );
    let tool = |address: &str, reference: &str, pick: &str, provider: &str| {
        let whole = [
            setting(fixture, web::WEB_API, address).as_deref() == Some(base.as_str()),
            setting(fixture, web::WEB_API, reference).as_deref() == Some(KEY),
            setting(fixture, web::WEB, pick).as_deref() == Some(provider),
        ];
        assert!(whole.iter().all(|held| *held == whole[0]), "{whole:?}");
        whole[0]
    };
    (
        tool(
            "searchBaseURL",
            "searchApiKeyEnv",
            "searchProvider",
            "deepseek-search-api",
        ),
        tool(
            "fetchBaseURL",
            "fetchApiKeyEnv",
            "fetchProvider",
            "deepseek-fetch-api",
        ),
    )
}

#[tokio::test]
async fn the_attached_profile_follows_which_tools_a_provider_takes() {
    use web::State::{Conflict, Idle, Managed};
    let upstreams = Upstreams::new(2, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    let home = fixture.home.path();
    let ids: Vec<_> = fixture
        .gateway
        .view()
        .providers
        .iter()
        .map(|p| p.id.clone())
        .collect();
    // What the client's page is told is what the profile on disk holds.
    let check = |view: View, search: bool, fetch: bool, step: &str| {
        let state = |on| if on { Managed } else { Idle };
        let tools = view.dsh_web_tools.expect(step);
        assert_eq!(
            (tools.search, tools.fetch),
            (state(search), state(fetch)),
            "{step}"
        );
        assert_eq!(
            serde_json::to_value(&tools.profiles).unwrap(),
            json!([{"profile": "default", "search": tools.search, "fetch": tools.fetch}]),
            "{step}"
        );
        assert_eq!(sent(&fixture), (search, fetch), "{step}");
    };
    check(fixture.gateway.view(), false, false, "attached");
    check(
        fixture.takes(1, Some(true), None),
        true,
        false,
        "switched on",
    );
    let queue = |queued| Edit::QueueProvider {
        id: ids[1].clone(),
        queued,
    };
    check(
        fixture.change(queue(false)),
        false,
        false,
        "out of the queue",
    );
    check(
        fixture.change(queue(true)),
        true,
        false,
        "back in the queue",
    );
    // In manual mode the first provider is the one chosen, and takes nothing.
    let mode = |mode: &str| Edit::Mode { mode: mode.into() };
    check(fixture.change(mode("manual")), false, false, "manual mode");
    let chosen = fixture.change(Edit::Select { id: ids[1].clone() });
    check(chosen, true, false, "the taker chosen");
    check(fixture.takes(1, None, Some(true)), true, true, "pages too");
    check(fixture.change(mode("auto")), true, true, "auto mode");
    check(
        fixture.takes(1, Some(false), None),
        false,
        true,
        "searches off",
    );
    let deleted = fixture.change(Edit::DeleteProvider { id: ids[1].clone() });
    check(deleted, false, false, "the last taker deleted");
    check(fixture.takes(0, Some(true), Some(true)), true, true, "both");
    assert_eq!(
        serde_json::to_value(fixture.gateway.view().dsh_web_tools).unwrap()["search"],
        "managed"
    );

    // What was written is where the gateway listens, with the key DSH was
    // given for it: a search sent there as DSH sends one is answered.
    let address = setting(&fixture, web::WEB_API, "searchBaseURL").unwrap();
    let env = fs::read_to_string(home.join(".env")).unwrap();
    let key = env
        .lines()
        .find_map(|line| line.strip_prefix("VELA_GATEWAY_KEY="))
        .unwrap();
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{address}/search"))
        .bearer_auth(key)
        .header("content-type", "application/json")
        .body(SEARCH_BODY)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.bytes().await.unwrap(), FOUND);
    assert_eq!(upstreams.asked(), [asked(0, SEARCH)]);
    // An edit that changes no taker leaves the profile as it is.
    let path = home.join("profiles/default").join(PATCH);
    let written = fs::read_to_string(&path).unwrap();
    fixture.change(Edit::RenameProvider {
        id: ids[0].clone(),
        name: "Renamed".into(),
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), written);

    // The user gives searches a key of their own. The next time the profile
    // is brought up to date nothing of the gateway's stays beside it.
    let (file, rows) = patch_file(&written).unwrap();
    find_row(&rows, web::WEB_API)
        .unwrap()
        .unwrap()
        .1
        .get_mapping("config")
        .unwrap()
        .set("searchApiKeyEnv", "FIXTURE_OWN_KEY");
    fs::write(&path, file.to_string()).unwrap();
    let tools = fixture.takes(0, None, Some(false)).dsh_web_tools.unwrap();
    assert_eq!((tools.search, tools.fetch), (Conflict, Idle));
    let own = || setting(&fixture, web::WEB_API, "searchApiKeyEnv");
    assert_eq!(own().as_deref(), Some("FIXTURE_OWN_KEY"));
    assert_eq!(setting(&fixture, web::WEB_API, "searchBaseURL"), None);
    assert_eq!(setting(&fixture, web::WEB, "searchProvider"), None);
    assert_eq!(sent(&fixture), (false, false));
    // With the switch off there is nothing left to disagree about.
    let tools = fixture.takes(0, Some(false), None).dsh_web_tools.unwrap();
    assert_eq!((tools.search, tools.fetch), (Idle, Idle));
    assert_eq!(own().as_deref(), Some("FIXTURE_OWN_KEY"));

    // Stopped, the profile holds nothing of the gateway's; started again it
    // is sent what the providers still take.
    check(
        fixture.takes(0, None, Some(true)),
        false,
        true,
        "pages again",
    );
    fixture.gateway.stop_for_exit().await.unwrap();
    assert!(fixture.gateway.view().dsh_web_tools.is_none());
    let stopped = fs::read_to_string(&path).unwrap();
    assert!(!stopped.contains("/v1/tools") && !stopped.contains(KEY));
    assert_eq!(own().as_deref(), Some("FIXTURE_OWN_KEY"));
    fixture.gateway.resume(home).await.unwrap();
    check(fixture.gateway.view(), false, true, "resumed");
    fixture.gateway.stop().await.unwrap();
    let stopped = fs::read_to_string(&path).unwrap();
    assert!(!stopped.contains("/v1/tools") && !stopped.contains(KEY));
    assert_eq!(own().as_deref(), Some("FIXTURE_OWN_KEY"));
    assert_eq!(setting(&fixture, web::WEB, "fetchProvider"), None);
}

#[tokio::test]
async fn a_route_taken_out_by_hand_takes_the_tools_with_it_when_stopped() {
    let upstreams = Upstreams::new(1, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    fixture.takes(0, Some(true), Some(true));
    assert_eq!(sent(&fixture), (true, true));
    // The user takes the gateway's route out of the profile, and nothing else.
    let path = fixture.home.path().join("profiles/default").join(PATCH);
    let (file, rows) = patch_file(&fs::read_to_string(&path).unwrap()).unwrap();
    find_row(&rows, PI)
        .unwrap()
        .unwrap()
        .1
        .get_mapping("config")
        .unwrap()
        .get_mapping("providers")
        .unwrap()
        .remove(ROUTE);
    fs::write(&path, file.to_string()).unwrap();
    // Stopped, the profile sends neither tool to the gateway that let go of
    // them, and the route stays out.
    fixture.gateway.stop().await.unwrap();
    assert!(fixture.gateway.view().dsh_web_tools.is_none());
    assert_eq!(sent(&fixture), (false, false));
    let stopped = fs::read_to_string(&path).unwrap();
    assert!(!stopped.contains("/v1/tools"), "{stopped}");
    assert!(owned_route(&sequence(&stopped).unwrap()).unwrap().is_none());
    assert_eq!(setting(&fixture, web::WEB, "fetchProvider"), None);
    let state = fixture.gateway.0.inner.lock();
    let snapshot = state.store.dsh.as_ref().unwrap();
    assert!(!snapshot.active);
    assert!(snapshot.entries().values().all(|p| p.web.untouched()));
}

/// What DSH writes where the user picks another provider for new sessions.
/// For the one it ships with, `None`, it takes the row out, and writes it
/// anew for the next one picked.
fn pick(fixture: &Fixture, provider: Option<&str>) {
    let path = fixture.home.path().join("profiles/default").join(PATCH);
    let raw = fs::read_to_string(&path).unwrap();
    let (file, rows) = patch_file(&raw).unwrap();
    let next = match (find_row(&rows, DEFAULT).unwrap(), provider) {
        (Some((_, row)), Some(provider)) => {
            row.get_mapping("config").unwrap().set("provider", provider);
            patch_text(&file, &rows).unwrap()
        }
        (Some((index, _)), None) => {
            rows.remove(index);
            patch_text(&file, &rows).unwrap()
        }
        (None, Some(provider)) => format!(
            "{raw}- id: agent-default-model\n  config:\n    provider: {provider}\n    model: {}\n",
            models::FLASH
        ),
        (None, None) => raw,
    };
    fs::write(&path, next).unwrap();
}

#[tokio::test]
async fn a_default_picked_in_dsh_takes_the_tools_from_a_running_gateway_and_gives_them_back() {
    use web::State::{Idle, Managed};
    let upstreams = Upstreams::new(1, |_, path| served(path)).await;
    let fixture = Fixture::new(&upstreams.bases(), false).await;
    let path = fixture.home.path().join("profiles/default").join(PATCH);
    let read = || fs::read_to_string(&path).unwrap();
    let default = || {
        let (_, row) = find_row(&sequence(&read()).unwrap(), DEFAULT).unwrap()?;
        string(row.get_mapping("config")?.get("provider"))
    };
    let states = || {
        let tools = fixture.gateway.view().dsh_web_tools.unwrap();
        (tools.search, tools.fetch)
    };
    // Pages are fetched over plain HTTP by the profile's own word.
    let own = format!("{}- id: web\n  config:\n    fetchProvider: http\n", read());
    fs::write(&path, own).unwrap();
    fixture.takes(0, Some(true), Some(true));
    assert_eq!(sent(&fixture), (true, true));
    assert_eq!(default().as_deref(), Some(ROUTE));

    // One round of the poll after another, as the runtime makes them. With
    // nothing changed a round writes nothing.
    let mut watch = Watch::default();
    let attached = read();
    fixture.gateway.follow_dsh(&mut watch);
    assert_eq!(read(), attached);

    for provider in [Some("inherited"), None] {
        // The user picks another provider in DSH, or the one it ships with.
        // The next round takes both tools back to where they were sent
        // before: nothing is restarted, and nothing saved here.
        pick(&fixture, provider);
        fixture.gateway.follow_dsh(&mut watch);
        assert_eq!(sent(&fixture), (false, false), "{provider:?}");
        assert_eq!(states(), (Idle, Idle));
        let picked = |key: &str| setting(&fixture, web::WEB, key);
        assert_eq!(picked("fetchProvider").as_deref(), Some("http"));
        assert_eq!(picked("searchProvider"), None);
        let left = read();
        assert!(!left.contains("/v1/tools") && !left.contains("api.deepseek.com"));
        // The default is the user's, and the route is there to pick again.
        assert_eq!(default().as_deref(), provider);
        assert!(owned_route(&sequence(&left).unwrap()).unwrap().is_some());
        assert!(fixture.gateway.view().running);
        // What the round wrote is no change for the next to follow.
        let revision = fixture.gateway.view().revision;
        fixture.gateway.follow_dsh(&mut watch);
        assert_eq!(read(), left);
        assert_eq!(fixture.gateway.view().revision, revision);

        // The route picked again, the tools go to the gateway again.
        pick(&fixture, Some(ROUTE));
        fixture.gateway.follow_dsh(&mut watch);
        assert_eq!(sent(&fixture), (true, true), "{provider:?}");
        assert_eq!(states(), (Managed, Managed));
        assert_eq!(default().as_deref(), Some(ROUTE));
        let back = read();
        fixture.gateway.follow_dsh(&mut watch);
        assert_eq!(read(), back);
    }

    // Left for good and stopped, the profile keeps the user's default and
    // nothing of the gateway's.
    pick(&fixture, Some("inherited"));
    fixture.gateway.follow_dsh(&mut watch);
    fixture.gateway.stop().await.unwrap();
    let stopped = read();
    assert_eq!(default().as_deref(), Some("inherited"));
    assert!(owned_route(&sequence(&stopped).unwrap()).unwrap().is_none());
    assert!(!stopped.contains("/v1/tools") && !stopped.contains(KEY));
    assert_eq!(
        setting(&fixture, web::WEB, "fetchProvider").as_deref(),
        Some("http")
    );
}
