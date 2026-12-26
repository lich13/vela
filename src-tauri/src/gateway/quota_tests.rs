use super::*;
use crate::gateway::test_support::form;
use http_body_util::BodyExt;
use hyper::Response;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn quota_body() -> &'static str {
    r#"{"isValid":true,"quota":{"limit":10,"used":2,"remaining":8}}"#
}

#[tokio::test]
async fn quota_interval_defaults_to_sixty_seconds_and_can_be_changed_or_disabled() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let port = server(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        async { Response::new(full(quota_body())) }
    })
    .await;
    let (_t, g) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let id = g.view().providers[0].id.clone();
    let first = g.query_quota(&id, true).await.unwrap();
    let checked = first.checked_at.unwrap();
    assert!(first
        .next_refresh_at
        .is_some_and(|next| next >= checked + 60));
    assert!(first
        .next_refresh_at
        .is_some_and(|next| next <= checked + 61));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    g.set_quota_interval(0);
    let disabled = g.query_quota(&id, false).await.unwrap();
    assert_eq!(disabled.next_refresh_at, None);
    assert!(!disabled.stale);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    g.set_quota_interval(5);
    let changed = g.query_quota(&id, false).await.unwrap();
    assert!(changed
        .next_refresh_at
        .is_some_and(|next| next >= checked + 5));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let forced = g.query_quota(&id, true).await.unwrap();
    assert_eq!(forced.state, "ok");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn quota_force_queries_bypass_cache_while_nonforced_queries_use_it() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let port = server(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        async { Response::new(full(quota_body())) }
    })
    .await;
    let (_t, g) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let id = g.view().providers[0].id.clone();
    g.set_quota_interval(3600);
    g.query_quota(&id, false).await.unwrap();
    g.query_quota(&id, false).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    g.query_quota(&id, true).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn quota_retry_after_is_cached_and_concurrent_requests_share_one_flight() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let port = server(move |_| {
        let n = counted.fetch_add(1, Ordering::SeqCst);
        async move {
            if n == 0 {
                Response::builder()
                    .status(429)
                    .header("retry-after", "60")
                    .body(full("limited"))
                    .unwrap()
            } else {
                Response::new(full(quota_body()))
            }
        }
    })
    .await;
    let (_t, g) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let id = g.view().providers[0].id.clone();
    let (a, b) = tokio::join!(g.query_quota(&id, true), g.query_quota(&id, true));
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!(a.state, "error");
    assert_eq!(b.state, "error");
    assert!(a.retry_at.is_some());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let cached = g.query_quota(&id, true).await.unwrap();
    assert_eq!(cached.state, "error");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn quota_cache_is_invalidated_when_provider_version_changes() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let port = server(move |request| {
        let counted = counted.clone();
        async move {
            let _ = request.into_body().collect().await;
            counted.fetch_add(1, Ordering::SeqCst);
            Response::new(full(quota_body()))
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let id = g.view().providers[0].id.clone();
    g.query_quota(&id, true).await.unwrap();
    update(
        &g,
        &t,
        form(serde_json::json!({
            "id": id,
            "baseUrl": format!("http://127.0.0.1:{port}/v1"),
            "token": "changed-fixture-token",
        })),
    );
    g.query_quota(&id, false).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_site_read_as_new_api_is_asked_that_interface_first() {
    // Whether the site serves Sub2API by now, and every path asked of it.
    let sub2api = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let port = server({
        let (sub2api, asked) = (sub2api.clone(), asked.clone());
        move |request| {
            let path = request.uri().path().to_owned();
            asked.lock().push(path.clone());
            let sub2api = sub2api.load(Ordering::SeqCst);
            async move {
                match (path.as_str(), sub2api) {
                    ("/v1/usage", true) => Response::new(full(quota_body())),
                    ("/api/usage/token/", false) => Response::new(full(
                        r#"{"code":true,"data":{"object":"token_usage","total_available":8,"total_used":2,"total_granted":10}}"#,
                    )),
                    _ => Response::builder().status(404).body(full("{}")).unwrap(),
                }
            }
        }
    })
    .await;
    let (_t, g) = fixture(vec![format!("http://127.0.0.1:{port}/v1")]).await;
    let id = g.view().providers[0].id.clone();
    let taken = || std::mem::take(&mut *asked.lock());

    // Nothing is known of the site yet: both interfaces are tried in turn.
    let first = g.query_quota(&id, true).await.unwrap();
    assert_eq!(first.source.as_deref(), Some("newapi"));
    assert_eq!(taken(), ["/v1/usage", "/api/usage/token/", "/api/status"]);

    let again = g.query_quota(&id, true).await.unwrap();
    assert_eq!(again.state, "ok");
    assert_eq!(taken(), ["/api/usage/token/", "/api/status"]);

    // The site turns into a Sub2API one: its interface is found all the same.
    sub2api.store(true, Ordering::SeqCst);
    let moved = g.query_quota(&id, true).await.unwrap();
    assert_eq!(moved.source.as_deref(), Some("sub2api"));
    assert_eq!(taken(), ["/api/usage/token/", "/v1/usage"]);

    let settled = g.query_quota(&id, true).await.unwrap();
    assert_eq!(settled.state, "ok");
    assert_eq!(taken(), ["/v1/usage"]);
}

#[tokio::test]
async fn a_provider_whose_quota_is_off_is_asked_nothing_until_it_is_on_again() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let port = server(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        async { Response::new(full(quota_body())) }
    })
    .await;
    let url = format!("http://127.0.0.1:{port}/v1");
    let (t, g) = fixture(vec![url.clone()]).await;
    let asked = g.view().providers.remove(0);
    let id = asked.id.clone();
    assert!(!asked.quota_off);
    assert_eq!(g.query_quota(&id, true).await.unwrap().state, "ok");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let turn = |off: bool| {
        update(
            &g,
            &t,
            form(serde_json::json!({
                "id": id, "baseUrl": url, "token": "", "quotaOff": off,
            })),
        );
        g.view().providers.remove(0)
    };

    // Turned off, what was read of it is dropped under a version of its own,
    // which whoever shows the quota drops theirs by.
    let off = turn(true);
    assert!(off.quota_off && off.quota.is_none());
    assert_ne!(off.quota_version, asked.quota_version);
    // A quota shown, one asked for by hand and the probe that follows a usage
    // limit: none of them is sent.
    for force in [false, true] {
        let view = g.query_quota(&id, force).await.unwrap();
        assert_eq!(view.state, "unsupported");
        assert_eq!(view.version, off.quota_version);
        assert!(view.plans.is_empty());
    }
    assert_eq!(g.query_input(&id).err().unwrap().code, "QUOTA");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(g.view().providers[0].quota.is_none());
    // Its models are still asked for: the address and key are as they were.
    assert!(g.query_snapshot(&id, false).is_ok());

    // Turned on again it is asked as one never asked before.
    let on = turn(false);
    assert!(!on.quota_off);
    assert_eq!(on.quota_version, asked.quota_version);
    assert_eq!(g.query_quota(&id, false).await.unwrap().state, "ok");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert_eq!(g.query_input(&id).unwrap().version, on.quota_version);
}

/// Waits until `done`, and not for long.
async fn settled(done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), wait)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_quota_waiting_its_turn_as_its_provider_stops_being_asked_is_never_sent() {
    // Every answer is held until told, and each site asked is noted.
    let asked = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let (open, gate) = tokio::sync::watch::channel(false);
    let noted = asked.clone();
    let port = server(move |request| {
        noted.lock().push(request.uri().path().to_owned());
        let mut gate = gate.clone();
        async move {
            let _ = gate.wait_for(|open| *open).await;
            Response::new(full(quota_body()))
        }
    })
    .await;
    let urls: Vec<_> = (0..4)
        .map(|n| format!("http://127.0.0.1:{port}/site{n}/v1"))
        .collect();
    let (t, g) = fixture(urls.clone()).await;
    let ids: Vec<_> = g.view().providers.iter().map(|p| p.id.clone()).collect();
    assert_eq!(ids.len(), 4);
    let query = |id: &str| {
        let (g, id) = (g.clone(), id.to_owned());
        tokio::spawn(async move { g.query_quota(&id, true).await })
    };

    // Three are asked at once and hold every turn there is; the fourth waits
    // for one.
    let held: Vec<_> = ids[..3].iter().map(|id| query(id)).collect();
    settled(|| asked.lock().len() == 3).await;
    let last = query(&ids[3]);
    let waiting = || {
        g.view().providers[3]
            .quota
            .as_ref()
            .is_some_and(|quota| quota.state == "loading")
    };
    settled(waiting).await;
    // Its quota is turned off while it waits.
    update(
        &g,
        &t,
        form(serde_json::json!({
            "id": ids[3], "baseUrl": urls[3], "token": "", "quotaOff": true,
        })),
    );
    open.send(true).unwrap();
    for task in held {
        assert_eq!(task.await.unwrap().unwrap().state, "ok");
    }
    assert_eq!(last.await.unwrap().err().unwrap().code, "QUOTA");
    assert_eq!(asked.lock().len(), 3);
    assert!(asked.lock().iter().all(|path| !path.starts_with("/site3/")));
}
