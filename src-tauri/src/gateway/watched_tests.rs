//! Nothing here has a window, nor a runtime that would poll for one: the
//! looks are what the background asks of each gateway by itself.
use super::{quota::QuotaView, *};
use crate::{
    events,
    gateway::{
        account::tests::save_vault,
        test_support::{
            form,
            loopback::{fixture, json_response, server, start, update},
            notices, told,
        },
    },
    notice::{Notice, State},
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn running(urls: Vec<String>) -> (tempfile::TempDir, Gateway) {
    let (dir, gateway) = fixture(urls).await;
    gateway.set_diagnostics(events::Service::new(&dir.path().join("events")));
    start(&gateway, &dir).await;
    (dir, gateway)
}

#[tokio::test]
async fn a_client_taken_elsewhere_is_told_of_on_the_second_look_and_its_file_is_only_read() {
    let (dir, gateway) = running(vec!["https://one.example.invalid/v1".into()]).await;
    let path = dir.path().join("config.toml");
    let ours = std::fs::read_to_string(&path).unwrap();
    let mut before = Taken::default();
    gateway.watch_client(&mut before);
    // What the gateway does not hold is the user's to change.
    std::fs::write(&path, format!("model = 'fixture-other'\n{ours}")).unwrap();
    gateway.watch_client(&mut before);
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), []);

    // One look alone may have met a file on its way from one to the next.
    std::fs::write(&path, "not toml = = at all").unwrap();
    gateway.watch_client(&mut before);
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), []);
    let theirs = ours.replace("http://127.0.0.1:", "https://elsewhere.example.invalid:");
    assert_ne!(ours, theirs);
    std::fs::write(&path, &theirs).unwrap();
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), []);
    gateway.watch_client(&mut before);
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), [(Reason::ConfigTaken, State::Raised)]);
    assert_eq!(notices(&gateway)[0].count, 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);

    std::fs::write(&path, &ours).unwrap();
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), [(Reason::ConfigTaken, State::Cleared)]);
    gateway.stop().await.unwrap();
    // A gateway that is off holds nothing anyone could take.
    std::fs::write(&path, &theirs).unwrap();
    gateway.watch_client(&mut before);
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), [(Reason::ConfigTaken, State::Cleared)]);
}

#[tokio::test]
async fn a_codex_given_another_provider_is_taken() {
    let (dir, gateway) = running(vec!["https://one.example.invalid/v1".into()]).await;
    std::fs::write(
        dir.path().join("config.toml"),
        "model_provider = 'other'\n[model_providers.other]\nbase_url = 'https://other.example.invalid/v1'\n",
    )
    .unwrap();
    let mut before = Taken::default();
    gateway.watch_client(&mut before);
    gateway.watch_client(&mut before);
    assert_eq!(told(&gateway), [(Reason::ConfigTaken, State::Raised)]);
}

#[tokio::test]
async fn a_login_that_ended_is_told_of_only_while_requests_go_to_it() {
    let (dir, gateway) = fixture(vec!["https://one.example.invalid/v1".into()]).await;
    gateway.set_diagnostics(events::Service::new(&dir.path().join("events")));
    let later = storage::now_secs() + 3600;
    save_vault(dir.path(), &[("first", "alpha", later)]);
    update(
        &gateway,
        &dir,
        form(json!({"kind": "chatgpt_account", "account": "first", "name": "ChatGPT"})),
    );
    start(&gateway, &dir).await;
    let look = || gateway.watch_client(&mut Taken::default());
    look();
    assert_eq!(told(&gateway), []);
    save_vault(dir.path(), &[("first", "alpha", 1)]);
    look();
    look();
    let sent: Vec<Notice> = notices(&gateway);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].reason, Reason::LoginExpired);
    assert_eq!(sent[0].count, 1);
    assert_eq!(sent[0].provider.as_ref().unwrap().name, "ChatGPT");
    save_vault(dir.path(), &[("first", "alpha", later)]);
    look();
    assert_eq!(told(&gateway), [(Reason::LoginExpired, State::Cleared)]);

    // Taken out of the queue it answers nobody, and how it stands is no news.
    save_vault(dir.path(), &[("first", "alpha", 1)]);
    let id = gateway.view().providers[1].id.clone();
    let queued = |queued| {
        serde_json::from_value(json!({"op": "queueProvider", "id": id, "queued": queued})).unwrap()
    };
    update(&gateway, &dir, queued(false));
    look();
    assert_eq!(told(&gateway), [(Reason::LoginExpired, State::Cleared)]);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn quotas_are_read_for_the_providers_requests_go_to_and_not_twice() {
    let asked = Arc::new(AtomicUsize::new(0));
    let seen = asked.clone();
    let upstream = server(move |request| {
        if request.uri().path().ends_with("/v1/usage") {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        async {
            json_response(
                hyper::StatusCode::OK,
                r#"{"isValid":true,"mode":"balance","balance":3.25}"#,
                None,
            )
        }
    })
    .await;
    let (dir, gateway) = running(vec![format!("http://127.0.0.1:{}/v1", upstream.port)]).await;
    let count = || asked.load(Ordering::SeqCst);

    gateway.0.quota.set_interval(0);
    gateway.read_quotas().await;
    assert_eq!(count(), 0);
    gateway.0.quota.set_interval(60);
    let id = gateway.view().providers[0].id.clone();
    let base = format!("http://127.0.0.1:{}/v1", upstream.port);
    let turned_off = |off| form(json!({"id": id, "baseUrl": base, "token": "", "quotaOff": off}));
    update(&gateway, &dir, turned_off(true));
    gateway.read_quotas().await;
    assert_eq!((count(), told(&gateway)), (0, vec![]));

    update(&gateway, &dir, turned_off(false));
    gateway.read_quotas().await;
    assert_eq!(told(&gateway), [(Reason::QuotaReading, State::Raised)]);
    assert_eq!(notices(&gateway)[0].usd, Some(3.25));
    let first = count();
    assert!(first > 0);
    // Read just now, by whoever it was: the upstream is not asked again.
    gateway.read_quotas().await;
    assert_eq!(count(), first);
    gateway.stop().await.unwrap();
    gateway.read_quotas().await;
    assert_eq!(count(), first);
    upstream.stop().await;
}

fn plan(used: Option<f64>, total: Option<f64>, remaining: Option<f64>, unit: &str) -> quota::Plan {
    quota::Plan {
        name: "fixture".into(),
        remaining,
        used,
        total,
        unit: unit.into(),
        ..Default::default()
    }
}
fn read(plans: Vec<quota::Plan>) -> Option<Reading> {
    QuotaView {
        state: "ok".into(),
        plans,
        ..QuotaView::empty("fixture", "fixture")
    }
    .reading()
}

#[test]
fn a_reading_compares_a_share_of_one_period_and_dollars_alone() {
    let share = |used, total| plan(Some(used), Some(total), Some(total - used), "USD");
    let balance = |left, unit| plan(None, None, Some(left), unit);
    // The period nearest its end decides, by its own used and total.
    let reading = read(vec![share(10., 100.), share(45., 50.)]).unwrap();
    assert_eq!(reading.percent, Some(10.));
    assert_eq!((reading.usd, reading.exhausted), (None, false));
    let reading = read(vec![balance(3.5, "USD")]).unwrap();
    assert_eq!((reading.percent, reading.usd), (None, Some(3.5)));
    assert!(read(vec![balance(0., "USD")]).unwrap().exhausted);
    assert!(read(vec![share(50., 50.)]).unwrap().exhausted);
    // Another currency beside it, or alone, is compared to nothing.
    assert_eq!(read(vec![balance(3.5, "CNY")]), None);
    assert_eq!(read(vec![balance(3.5, "USD"), balance(9., "CNY")]), None);
    assert_eq!(read(vec![]), None);
    // Neither is a plan without an end, nor a total nobody told the use of.
    let mut unlimited = share(50., 50.);
    unlimited.unlimited = true;
    assert_eq!(read(vec![unlimited]), None);
    assert_eq!(read(vec![plan(None, Some(50.), Some(1.), "USD")]), None);
    // What failed or is old says nothing.
    for (state, stale) in [("error", false), ("ok", true)] {
        let view = QuotaView {
            state: state.into(),
            stale,
            plans: vec![share(50., 50.)],
            ..QuotaView::empty("fixture", "fixture")
        };
        assert_eq!(view.reading(), None);
    }
}
