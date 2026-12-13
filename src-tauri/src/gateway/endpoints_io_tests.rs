use super::super::{model::Edit, replay, Gateway};
use super::{digest, now, pin_key, Pin, Service};
use crate::errors::code;
use crate::gateway::test_support::form;
use crate::gateway::test_support::provider_at;
use hyper::{body::Incoming, Request, Response, StatusCode};
use hyper_util::{
    client::legacy::Client,
    rt::{TokioExecutor, TokioIo},
};
use std::{
    collections::{BTreeMap, HashMap},
    convert::Infallible,
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

fn pin_snapshot(
    entries: &HashMap<crate::storage::DigestBytes, Pin>,
) -> BTreeMap<crate::storage::DigestBytes, (crate::storage::DigestBytes, u64)> {
    entries
        .iter()
        .map(|(key, pin)| (*key, (pin.endpoint, pin.updated)))
        .collect()
}

fn write_entries(path: &Path, entries: &HashMap<crate::storage::DigestBytes, Pin>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(entries).unwrap()).unwrap();
}

fn read_snapshot(
    path: &Path,
) -> BTreeMap<crate::storage::DigestBytes, (crate::storage::DigestBytes, u64)> {
    let entries: HashMap<crate::storage::DigestBytes, Pin> =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    pin_snapshot(&entries)
}

#[test]
fn failed_pin_write_for_another_thread_does_not_block_existing_selection() {
    let primary = "https://primary.example.invalid/v1";
    let provider = provider_at(primary);
    let urls = vec![primary.to_owned()];
    let existing_thread = "fixture-existing-thread";
    let failing_thread = "fixture-failing-thread";
    let existing_key = pin_key(&provider, "thread", existing_thread);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("state/endpoint-owners.json");
    let entries = HashMap::from([(
        existing_key,
        Pin {
            endpoint: digest(primary),
            updated: now(),
        },
    )]);
    write_entries(&path, &entries);
    let service = Service::new(path.clone());

    assert_eq!(
        service
            .select(&provider, &urls, Some(existing_thread), None, false)
            .unwrap(),
        primary
    );

    // An obstruction at the persistence target keeps every later write failing.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let first_error = service
        .select(&provider, &urls, Some(failing_thread), None, false)
        .unwrap_err();
    assert_eq!(first_error.code, code::ENDPOINT_AFFINITY);

    let selected = service
        .select(&provider, &urls, Some(existing_thread), None, false)
        .expect("another thread's failed pin write must not block an existing pin");
    assert_eq!(selected, primary);
    // A failed refresh preserves the known endpoint and waits before retrying.
    let key = pin_key(&provider, "thread", existing_thread);
    service.pins.lock().get_mut(&key).unwrap().updated = now().saturating_sub(60_001);
    let before_refresh = now();
    assert_eq!(
        service
            .select(&provider, &urls, Some(existing_thread), None, false)
            .unwrap(),
        primary
    );
    let attempted = service.pins.lock()[&key].updated;
    assert!(attempted >= before_refresh);
    assert_eq!(
        service
            .select(&provider, &urls, Some(existing_thread), None, false)
            .unwrap(),
        primary
    );
    assert_eq!(service.pins.lock()[&key].updated, attempted);
    assert!(path.is_dir());
}

#[test]
fn successful_initial_pin_matches_the_persisted_entries() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("endpoint-owners.json");
    fs::write(&path, b"{corrupt").unwrap();
    let service = Service::new(path.clone());
    assert!(service.pins.lock().is_empty());
    // What could not be read is kept beside the file the first pin replaces.
    let kept = temp.path().join(format!(
        "endpoint-owners.json.corrupt-{}",
        crate::storage::digest(b"{corrupt")
    ));
    assert_eq!(fs::read(kept).unwrap(), b"{corrupt");
    let provider = provider_at("https://primary.example.invalid/v1");
    let thread = "fixture-thread";

    let selected = service
        .select(
            &provider,
            std::slice::from_ref(&provider.base_url),
            Some(thread),
            None,
            false,
        )
        .unwrap();

    assert_eq!(selected, provider.base_url);
    let entries = pin_snapshot(&service.pins.lock());
    let key = pin_key(&provider, "thread", thread);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[&key].0, digest(&provider.base_url));
    assert_eq!(read_snapshot(&path), entries);
}

#[test]
fn a_pin_used_again_within_the_hour_of_a_write_is_refreshed_without_one() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("endpoint-owners.json");
    let service = Service::new(path.clone());
    let provider = provider_at("https://primary.example.invalid/v1");
    let urls = vec![provider.base_url.clone()];
    let thread = "fixture-thread";
    let key = pin_key(&provider, "thread", thread);
    service
        .select(&provider, &urls, Some(thread), None, false)
        .unwrap();
    let written = fs::read(&path).unwrap();
    let unused_for_a_minute = || {
        service.pins.lock().get_mut(&key).unwrap().updated = now().saturating_sub(60_001);
    };

    // The file was written over a minute ago, and less than an hour.
    *service.last_refresh_flush.lock() = Some(
        std::time::Instant::now()
            .checked_sub(Duration::from_secs(61))
            .expect("the machine has been up for a minute"),
    );
    unused_for_a_minute();
    let before = now();
    assert_eq!(
        service
            .select_fast(&provider, &urls, Some(thread), None)
            .expect("the refresh stays in memory")
            .unwrap(),
        provider.base_url
    );
    assert!(service.pins.lock()[&key].updated >= before);
    assert_eq!(fs::read(&path).unwrap(), written);

    // With no write to count the hour from, the refresh is written.
    *service.last_refresh_flush.lock() = None;
    unused_for_a_minute();
    assert!(service
        .select_fast(&provider, &urls, Some(thread), None)
        .is_none());
    service
        .select(&provider, &urls, Some(thread), None, false)
        .unwrap();
    assert!(service.pins.lock()[&key].updated >= before);
    assert_eq!(read_snapshot(&path), pin_snapshot(&service.pins.lock()));
}

#[test]
fn first_pins_made_at_once_are_all_saved_and_one_to_a_thread() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("endpoint-owners.json");
    let service = Service::new(path.clone());
    let provider = provider_at("https://primary.example.invalid/v1");
    let urls = vec![
        provider.base_url.clone(),
        "https://second.example.invalid/v1".to_owned(),
    ];
    let workers = 16;
    let start = std::sync::Barrier::new(workers);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let (service, provider, urls, start) = (&service, &provider, &urls, &start);
            scope.spawn(move || {
                // Half of them open one thread together, the rest one each.
                let thread = if worker % 2 == 0 {
                    "fixture-shared".to_owned()
                } else {
                    format!("fixture-own-{worker}")
                };
                start.wait();
                // As a route is chosen: the writer only where the pins have no answer.
                let selected = service
                    .select_fast(provider, urls, Some(&thread), None)
                    .unwrap_or_else(|| service.select(provider, urls, Some(&thread), None, false))
                    .unwrap();
                assert_eq!(selected, provider.base_url);
            });
        }
    });
    let entries = pin_snapshot(&service.pins.lock());
    assert_eq!(entries.len(), workers / 2 + 1);
    assert!(entries.contains_key(&pin_key(&provider, "thread", "fixture-shared")));
    // No write replaced a later one: the file holds every pin that was handed out.
    assert_eq!(read_snapshot(&path), entries);
    assert_eq!(pin_snapshot(&Service::new(path).pins.lock()), entries);
}

#[test]
fn a_first_pin_that_cannot_be_saved_is_not_handed_out_and_takes_nothing_with_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("state/endpoint-owners.json");
    let service = Service::new(path.clone());
    let provider = provider_at("https://primary.example.invalid/v1");
    let urls = vec![provider.base_url.clone()];
    let lapsed = pin_key(&provider, "thread", "fixture-lapsed-thread");
    // Saving a first pin also drops the pins past their week.
    service.pins.lock().insert(
        lapsed,
        Pin {
            endpoint: digest(&provider.base_url),
            updated: now().saturating_sub(super::PIN_RETENTION_MS + 1),
        },
    );
    let before = pin_snapshot(&service.pins.lock());
    fs::create_dir_all(&path).unwrap();
    let thread = "fixture-new-thread";

    let error = service
        .select(&provider, &urls, Some(thread), None, false)
        .unwrap_err();

    assert_eq!(error.code, code::ENDPOINT_AFFINITY);
    assert_eq!(pin_snapshot(&service.pins.lock()), before);
    assert!(service
        .select_fast(&provider, &urls, Some(thread), None)
        .is_none());

    // Once the file can be written the same request is pinned and saved.
    fs::remove_dir(&path).unwrap();
    assert_eq!(
        service
            .select(&provider, &urls, Some(thread), None, false)
            .unwrap(),
        provider.base_url
    );
    let entries = pin_snapshot(&service.pins.lock());
    assert_eq!(entries.len(), 1);
    assert!(entries.contains_key(&pin_key(&provider, "thread", thread)));
    assert_eq!(read_snapshot(&path), entries);
    assert_eq!(
        service
            .select_fast(&provider, &urls, Some(thread), None)
            .unwrap()
            .unwrap(),
        provider.base_url
    );
}

#[test]
fn a_write_under_way_keeps_its_pin_back_and_the_other_threads_served() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("endpoint-owners.json");
    let provider = provider_at("https://primary.example.invalid/v1");
    let urls = vec![provider.base_url.clone()];
    let known = "fixture-known-thread";
    write_entries(
        &path,
        &HashMap::from([(
            pin_key(&provider, "thread", known),
            Pin {
                endpoint: digest(&provider.base_url),
                updated: now(),
            },
        )]),
    );
    let service = Service::new(path.clone());
    let opened = "fixture-opened-thread";
    // As long as another write holds the file.
    let writing = service.writing.lock();
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| service.select(&provider, &urls, Some(opened), None, false));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!pending.is_finished());
        assert!(service
            .select_fast(&provider, &urls, Some(opened), None)
            .is_none());
        assert_eq!(service.pins.lock().len(), 1);
        assert_eq!(
            service
                .select_fast(&provider, &urls, Some(known), None)
                .unwrap()
                .unwrap(),
            provider.base_url
        );
        drop(writing);
        assert_eq!(pending.join().unwrap().unwrap(), provider.base_url);
    });
    assert_eq!(read_snapshot(&path), pin_snapshot(&service.pins.lock()));
    assert_eq!(service.pins.lock().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_waiting_for_the_pins_leaves_the_gateway_state_free() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::new(dir.path().to_path_buf()).unwrap();
    gateway
        .edit(
            form(serde_json::json!({
                "baseUrl": "https://primary.example.invalid/v1",
                "token": "fixture-token",
            })),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let id = gateway.view().providers[0].id.clone();
    let route = gateway.route(&id).unwrap();
    let pins = gateway.0.endpoints.pins.lock();
    let waiting = tokio::spawn({
        let gateway = gateway.clone();
        async move {
            gateway
                .endpoint_route(route, Some("fixture-thread"), None, false)
                .await
                .map(|route| route.provider.base_url)
        }
    });
    // Long enough for the route to come to the pins, which are held here.
    std::thread::sleep(Duration::from_millis(200));
    let state = gateway.0.inner.try_lock_for(Duration::from_secs(2));
    assert!(
        state.is_some(),
        "a route waiting for the pins must not hold the gateway's state"
    );
    drop(state);
    drop(pins);
    assert_eq!(
        waiting.await.unwrap().unwrap(),
        "https://primary.example.invalid/v1"
    );
}

async fn counter_upstream(hits: Arc<AtomicUsize>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let hits = hits.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |_request: Request<Incoming>| {
                    let hits = hits.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, Infallible>(
                            Response::builder()
                                .status(StatusCode::NO_CONTENT)
                                .body(replay::empty())
                                .unwrap(),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    port
}

#[tokio::test]
async fn first_affinity_persist_failure_returns_before_sending_to_upstream() {
    let hits = Arc::new(AtomicUsize::new(0));
    let upstream_port = counter_upstream(hits.clone()).await;
    let temp = tempfile::tempdir().unwrap();
    let base_url = format!("http://127.0.0.1:{upstream_port}/v1");
    let config = format!(
        "# fixture\nmodel_provider='custom'\n[model_providers.custom]\nbase_url = {}\nexperimental_bearer_token = \"fixture-token\"\nwire_api='responses'\nsupports_websockets=false\n",
        serde_json::to_string(&base_url).unwrap()
    );
    fs::write(temp.path().join("config.toml"), config).unwrap();
    let gateway = Gateway::new(temp.path().to_path_buf()).unwrap();

    let port_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway_port = port_listener.local_addr().unwrap().port();
    drop(port_listener);
    let mut settings = gateway.view().settings;
    settings.port = gateway_port;
    gateway
        .edit(
            Edit::Settings { settings },
            &gateway.view().revision,
            temp.path(),
        )
        .unwrap();
    gateway
        .edit(
            form(serde_json::json!({
                "name": "fixture",
                "baseUrl": base_url,
                "token": "fixture-token",
            })),
            &gateway.view().revision,
            temp.path(),
        )
        .unwrap();
    fs::write(temp.path().join("auth.json"), "fixture-auth").unwrap();
    gateway
        .start(&gateway.view().revision, temp.path())
        .await
        .unwrap();

    // The service was initialized while this path was absent. A directory at
    // the exact persistence target makes the first atomic replacement fail.
    fs::create_dir(temp.path().join("endpoint-owners.json")).unwrap();
    let (gateway_port, token) = {
        let inner = gateway.0.inner.lock();
        (inner.store.settings.port, inner.store.local_token.clone())
    };
    let client: super::super::HttpClient = Client::builder(TokioExecutor::new()).build(
        super::super::connector::Connector::new(Duration::from_secs(2), 0),
    );
    let request = Request::builder()
        .method("POST")
        .uri(format!("http://127.0.0.1:{gateway_port}/v1/responses"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("thread-id", "fixture-thread")
        .body(replay::full(
            br#"{"model":"gpt-fixture","input":"fixture"}"#.as_slice(),
        ))
        .unwrap();
    let response = client.request(request).await;
    let status = match response {
        Ok(response) => response.status(),
        Err(error) => {
            let _ = gateway.stop().await;
            panic!("loopback gateway request failed: {error}");
        }
    };
    let upstream_hits = hits.load(Ordering::SeqCst);
    let owner_count = gateway.0.endpoints.pins.lock().len();
    gateway.stop().await.unwrap();

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream_hits, 0);
    assert_eq!(owner_count, 0);
}

#[tokio::test]
async fn frozen_queued_probes_preserve_complete_samples_and_manual_probes_still_run() {
    use super::super::ClientId;
    use super::{Batch, Measurement};
    use std::time::Instant;
    let hits = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let port = super::super::tests::server({
        let hits = hits.clone();
        let entered = entered.clone();
        let release = release.clone();
        move |_| {
            let hits = hits.clone();
            let entered = entered.clone();
            let release = release.clone();
            async move {
                if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                    entered.notify_one();
                    release.acquire().await.unwrap().forget();
                }
                Response::builder()
                    .status(204)
                    .body(replay::empty())
                    .unwrap()
            }
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::new(dir.path().to_path_buf()).unwrap();
    let primary = format!("http://127.0.0.1:{port}/v1");
    gateway
        .edit(
            form(serde_json::json!({"baseUrl": primary, "token": "fixture-token"})),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let id = gateway.view().providers[0].id.clone();
    let urls = vec![primary, format!("http://127.0.0.1:{port}/secondary/v1")];
    gateway
        .edit(
            Edit::EndpointsProvider {
                id: id.clone(),
                base_urls: urls.clone(),
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let provider = gateway.0.inner.lock().store.providers[0].clone();
    let checked = Instant::now() - Duration::from_secs(600);
    gateway.0.endpoints.samples.lock().insert(
        id.clone(),
        Batch {
            config: Service::config(&provider, &urls),
            checked,
            rows: urls
                .iter()
                .map(|url| Measurement {
                    base_url: url.clone(),
                    latency_ms: Some(123),
                    status: Some(200),
                    error: None,
                    checked_at: 1,
                })
                .collect(),
        },
    );
    let permits = gateway.0.endpoints.permits.acquire_many(3).await.unwrap();
    let pending = tokio::spawn({
        let g = gateway.clone();
        let id = id.clone();
        async move { g.probe_endpoints(&id, false).await }
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    gateway
        .freeze_gate()
        .set_selected(Some(ClientId::Codex), true)
        .unwrap();
    release.add_permits(1);
    drop(permits);
    pending.await.unwrap().unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    {
        let samples = gateway.0.endpoints.samples.lock();
        let batch = &samples[&id];
        assert_eq!(batch.checked, checked);
        assert_eq!(batch.rows.len(), 2);
        assert!(batch.rows.iter().all(|r| r.checked_at == 1));
    }
    gateway
        .freeze_gate()
        .set_selected(Some(ClientId::Codex), false)
        .unwrap();
    gateway.probe_endpoints(&id, false).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 6);
    gateway
        .freeze_gate()
        .set_selected(Some(ClientId::Codex), true)
        .unwrap();
    gateway.probe_endpoints(&id, true).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 10);
}

/// Leaves beside `path` a file it cannot be read from, at a place where
/// its copy cannot be made: a directory stands where the copy would go.
fn unreadable_and_unkept(path: &Path) -> std::path::PathBuf {
    fs::write(path, b"{corrupt").unwrap();
    let kept = path.with_file_name(format!(
        "endpoint-owners.json.corrupt-{}",
        crate::storage::digest(b"{corrupt")
    ));
    fs::create_dir(&kept).unwrap();
    kept
}

#[test]
fn a_file_that_can_be_neither_read_nor_kept_is_not_replaced_until_it_is_kept() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("endpoint-owners.json");
    let kept = unreadable_and_unkept(&path);
    let service = Service::new(path.clone());
    assert!(service.error().is_some());
    let provider = provider_at("https://primary.example.invalid/v1");
    let urls = vec![provider.base_url.clone()];
    let thread = "fixture-thread";

    let error = service
        .select(&provider, &urls, Some(thread), None, false)
        .unwrap_err();
    assert_eq!(error.code, code::ENDPOINT_AFFINITY);
    assert_eq!(fs::read(&path).unwrap(), b"{corrupt");
    assert!(service.pins.lock().is_empty());

    // Once the copy can be made, it is, and the first pin is saved.
    fs::remove_dir(&kept).unwrap();
    assert_eq!(
        service
            .select(&provider, &urls, Some(thread), None, false)
            .unwrap(),
        provider.base_url
    );
    assert_eq!(fs::read(&kept).unwrap(), b"{corrupt");
    assert_eq!(read_snapshot(&path), pin_snapshot(&service.pins.lock()));
    assert_eq!(service.error(), None);
}

#[tokio::test]
async fn the_gateway_page_tells_of_endpoint_owners_that_cannot_be_kept() {
    let dir = tempfile::tempdir().unwrap();
    unreadable_and_unkept(&dir.path().join("endpoint-owners.json"));
    let gateway = Gateway::new(dir.path().to_path_buf()).unwrap();
    assert_eq!(
        gateway.view().error.as_deref(),
        Some("端点归属记录无法读取或备份，已保留原文件，新线程暂不发送请求")
    );
}
