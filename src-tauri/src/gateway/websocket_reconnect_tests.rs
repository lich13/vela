// 覆盖原生 WebSocket 重连和输出后的重放保护。
use super::*;
use crate::gateway::failure_policy;
use crate::gateway::test_support::until;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::Semaphore;

struct NativeState {
    connections: AtomicUsize,
    requests: parking_lot::Mutex<Vec<Vec<u8>>>,
    request_seen: Semaphore,
}

async fn native_server<F, Fut>(handler: F) -> (u16, Arc<NativeState>)
where
    F: Fn(usize, yawc::HttpWebSocket, Arc<NativeState>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let state = Arc::new(NativeState {
        connections: AtomicUsize::new(0),
        requests: parking_lot::Mutex::new(Vec::new()),
        request_seen: Semaphore::new(0),
    });
    let shared_state = state.clone();
    let handler = Arc::new(handler);
    let port = server(move |mut request| {
        let state = shared_state.clone();
        let handler = handler.clone();
        async move {
            let (response, upgrade) = yawc::WebSocket::upgrade_with_options(
                &mut request,
                yawc::Options::default().with_balanced_compression(),
            )
            .unwrap();
            let connection = state.connections.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(async move {
                if let Ok(socket) = upgrade.await {
                    handler(connection, socket, state).await;
                }
            });
            response.map(|_| replay::empty())
        }
    })
    .await;
    (port, state)
}

async fn native_next<S>(phase: &'static str, ws: &mut S) -> Option<yawc::Frame>
where
    S: futures_util::Stream<Item = yawc::Frame> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .unwrap_or_else(|_| panic!("{phase}: native WebSocket fixture timed out"))
}

async fn wait_for_websocket_retry(gateway: &Gateway, phase: &'static str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !gateway.0.admission.websocket_retries().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{phase}: native WebSocket retry was not registered"));
}

fn record_native_request(state: &NativeState, frame: &yawc::Frame) {
    if !frame.opcode().is_control() {
        state.requests.lock().push(frame.payload().to_vec());
        state.request_seen.add_permits(1);
    }
}

fn native_retry_settings(g: &Gateway, t: &tempfile::TempDir, max_retries: usize, max_rpm: u32) {
    update(
        g,
        t,
        Edit::Mode {
            mode: "auto".into(),
        },
    );
    let mut settings = g.view().settings;
    settings.max_retries = max_retries;
    settings.websocket_retry_seconds = 1;
    settings.capacity_retry_seconds = 1;
    settings.rate_limit_seconds = 1;
    settings.first_byte_seconds = 3;
    settings.idle_seconds = 3;
    update(g, t, Edit::Settings { settings });
    update(
        g,
        t,
        Edit::RpmProvider {
            id: g.view().providers[0].id.clone(),
            max_rpm,
        },
    );
}

async fn wait_native_request(state: &NativeState) {
    tokio::time::timeout(Duration::from_secs(3), state.request_seen.acquire())
        .await
        .expect("upstream did not receive response.create")
        .unwrap()
        .forget();
}

const NATIVE_CREATE: &str = r#"{"type":"response.create","model":"fixture-model","input":"fixture","future":{"keep":true}}"#;
const NATIVE_CREATED: &str = r#"{"type":"response.created","response":{"id":"fixture-native-response","model":"fixture-model"}}"#;
const NATIVE_COMPLETED: &str = r#"{"type":"response.completed","response":{"id":"fixture-native-response","model":"fixture-model","status":"completed"}}"#;

#[test]
fn websocket_retry_interval_defaults_to_three_hundred_seconds_and_accepts_one() {
    assert_eq!(Settings::default().websocket_retry_seconds, 300);
    let settings = Settings {
        websocket_retry_seconds: 1,
        ..Settings::default()
    };
    assert!(settings.validate().is_ok());
}

#[tokio::test]
async fn native_websocket_reconnects_and_replays_only_before_first_response_frame() {
    let (port, state) = native_server(|connection, mut ws, state| async move {
        if let Some(frame) =
            native_next("reconnect fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            if connection == 1 {
                let _ = ws
                    .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                    .await;
            } else {
                ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
                    .await
                    .unwrap();
                ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
                    .await
                    .unwrap();
                while let Some(frame) = ws.next().await {
                    if frame.opcode() == yawc::OpCode::Close {
                        break;
                    }
                }
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    // 本组使用短截止验证重连；600 RPM 仍逐次计数且不掩盖重放。
    native_retry_settings(&g, &t, 1, 600);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();

    let created = native_next("reconnect client waiting for response.created", &mut client)
        .await
        .unwrap();
    assert!(created.as_str().contains("response.created"));
    let completed = native_next(
        "reconnect client waiting for response.completed",
        &mut client,
    )
    .await
    .unwrap();
    assert!(completed.as_str().contains("response.completed"));
    assert_eq!(state.connections.load(Ordering::SeqCst), 2);
    assert_eq!(
        state.requests.lock().as_slice(),
        &[NATIVE_CREATE.as_bytes(), NATIVE_CREATE.as_bytes()]
    );
    assert_eq!(g.view().providers[0].rpm_used, 2);

    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn native_websocket_exhausts_retry_budget_without_switching_provider() {
    let (port, state) = native_server(|_connection, mut ws, state| async move {
        if let Some(frame) = native_next("retry fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
        }
    })
    .await;
    let (backup, backup_state) = native_server(|_connection, mut ws, state| async move {
        if let Some(frame) =
            native_next("backup fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
                .await;
        }
    })
    .await;
    let (t, g) = fixture(vec![
        format!("http://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{backup}"),
    ])
    .await;
    native_retry_settings(&g, &t, 1, 600);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();

    let closed = native_next("retry-budget client waiting for close", &mut client)
        .await
        .unwrap();
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(closed.close_code().map(u16::from), Some(1013));
    tokio::time::timeout(Duration::from_secs(3), async {
        while g.view().providers[0].active_requests != 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("exhausted native retries did not release the provider slot");
    assert_eq!(state.connections.load(Ordering::SeqCst), 2);
    assert_eq!(
        state.requests.lock().as_slice(),
        &[NATIVE_CREATE.as_bytes(), NATIVE_CREATE.as_bytes()]
    );
    assert_eq!(g.view().providers[0].rpm_used, 2);
    assert_eq!(backup_state.connections.load(Ordering::SeqCst), 0);
    assert!(backup_state.requests.lock().is_empty());
    assert_eq!(g.view().providers[1].rpm_used, 0);
    assert_eq!(g.view().providers[1].active_requests, 0);

    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn native_websocket_does_not_replay_after_effective_output() {
    let (port, state) = native_server(|_connection, mut ws, state| async move {
        if let Some(frame) = native_next(
            "single-response fixture waiting for response.create",
            &mut ws,
        )
        .await
        {
            record_native_request(&state, &frame);
            ws.send(yawc::Frame::text(r#"{"type":"response.output_text.delta","response_id":"fixture-native-response","delta":"fixture"}"#.to_owned()))
                .await
                .unwrap();
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 2);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();

    let created = native_next(
        "single-response client waiting for response.output_text.delta",
        &mut client,
    )
    .await
    .unwrap();
    assert!(created.as_str().contains("response.output_text.delta"));
    let closed = native_next("single-response client waiting for close", &mut client)
        .await
        .unwrap();
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(state.requests.lock().len(), 1);
    assert_eq!(g.view().providers[0].rpm_used, 1);

    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn native_websocket_cancel_and_gateway_stop_interrupt_retry_wait() {
    for stop_gateway in [false, true] {
        let (port, state) = native_server(|connection, mut ws, state| async move {
            if let Some(frame) =
                native_next("cancel/stop fixture waiting for response.create", &mut ws).await
            {
                record_native_request(&state, &frame);
                if connection == 1 {
                    let _ = ws
                        .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                        .await;
                } else {
                    ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
                        .await
                        .unwrap();
                    ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
                        .await
                        .unwrap();
                    while let Some(frame) = ws.next().await {
                        if frame.opcode() == yawc::OpCode::Close {
                            break;
                        }
                    }
                }
            }
        })
        .await;
        let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
        native_retry_settings(&g, &t, 1, 600);
        start(&g, &t).await;
        let mut client = concurrency::responses_client(&g).await;
        client
            .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
            .await
            .unwrap();
        wait_native_request(&state).await;
        wait_for_websocket_retry(&g, "cancel/stop before interrupting retry wait").await;

        if stop_gateway {
            g.stop().await.unwrap();
            let closed = tokio::time::timeout(Duration::from_millis(500), client.next())
                .await
                .expect("gateway stop did not interrupt websocket retry wait")
                .unwrap();
            assert_eq!(closed.opcode(), yawc::OpCode::Close);
            assert_eq!(closed.close_code().map(u16::from), Some(1012));
        } else {
            client
                .send(yawc::Frame::text(
                    r#"{"type":"response.cancel"}"#.to_owned(),
                ))
                .await
                .unwrap();
            let cancelled = tokio::time::timeout(Duration::from_millis(500), client.next())
                .await
                .expect("response.cancel did not interrupt websocket retry wait")
                .unwrap();
            assert!(cancelled.as_str().contains("response.cancelled"));
            assert_eq!(state.connections.load(Ordering::SeqCst), 1);
            assert_eq!(g.view().providers[0].rpm_used, 1);

            client
                .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
                .await
                .unwrap();
            assert!(
                native_next("cancel flow waiting for response.created", &mut client)
                    .await
                    .unwrap()
                    .as_str()
                    .contains("response.created")
            );
            assert!(
                native_next("cancel flow waiting for response.completed", &mut client)
                    .await
                    .unwrap()
                    .as_str()
                    .contains("response.completed")
            );
            assert_eq!(state.connections.load(Ordering::SeqCst), 2);
            assert_eq!(g.view().providers[0].rpm_used, 2);
            client
                .send(yawc::Frame::close(1000.into(), "fixture done"))
                .await
                .unwrap();
            g.stop().await.unwrap();
        }
        drop(client);
        assert_eq!(
            state.connections.load(Ordering::SeqCst),
            if stop_gateway { 1 } else { 2 }
        );
    }
}

#[tokio::test]
async fn native_websocket_reconnects_on_the_next_turn_after_idle_upstream_close() {
    let (port, state) = native_server(|connection, mut ws, state| async move {
        if let Some(frame) =
            native_next("idle-close fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
                .await
                .unwrap();
            ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
                .await
                .unwrap();
            if connection == 1 {
                let _ = ws
                    .send(yawc::Frame::close(1000.into(), "idle fixture close"))
                    .await;
            } else {
                while let Some(frame) = ws.next().await {
                    if frame.opcode() == yawc::OpCode::Close {
                        break;
                    }
                }
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    assert!(native_next(
        "idle-close client waiting for first response.created",
        &mut client
    )
    .await
    .unwrap()
    .as_str()
    .contains("response.created"));
    assert!(native_next(
        "idle-close client waiting for first response.completed",
        &mut client
    )
    .await
    .unwrap()
    .as_str()
    .contains("response.completed"));

    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    assert!(native_next(
        "idle-close client waiting for second response.created",
        &mut client
    )
    .await
    .unwrap()
    .as_str()
    .contains("response.created"));
    assert!(native_next(
        "idle-close client waiting for second response.completed",
        &mut client
    )
    .await
    .unwrap()
    .as_str()
    .contains("response.completed"));
    assert_eq!(state.connections.load(Ordering::SeqCst), 2);
    assert_eq!(state.requests.lock().len(), 2);
    assert_eq!(g.view().providers[0].rpm_used, 2);

    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

/// A provider that drops every turn before it answers.
async fn dropping() -> (u16, Arc<NativeState>) {
    native_server(|_connection, mut ws, state| async move {
        if let Some(frame) =
            native_next("dropping fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
        }
    })
    .await
}

/// A provider that answers every turn in full.
async fn answering() -> (u16, Arc<NativeState>) {
    native_server(|_connection, mut ws, state| async move {
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
            if frame.opcode().is_control() {
                continue;
            }
            record_native_request(&state, &frame);
            for event in [NATIVE_CREATED, NATIVE_COMPLETED] {
                if ws.send(yawc::Frame::text(event.to_owned())).await.is_err() {
                    return;
                }
            }
        }
    })
    .await
}

/// Sends the turn and leaves the client waiting for its answer.
async fn turn(client: &mut yawc::TcpWebSocket) {
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
}

/// The turn's whole answer reached the client.
async fn answered(client: &mut yawc::TcpWebSocket) {
    for event in ["response.created", "response.completed"] {
        let frame = native_next("client waiting for the turn's answer", client)
            .await
            .unwrap();
        assert!(frame.as_str().contains(event), "{}", frame.as_str());
    }
}

/// Takes the fixture's first provider out of the queue, after `backup` has
/// entered it when there is one.
fn dequeue(g: &Gateway, t: &tempfile::TempDir, backup: Option<u16>) {
    let id = g.view().providers[0].id.clone();
    if let Some(port) = backup {
        update(
            g,
            t,
            form(json!({
                "baseUrl": format!("http://127.0.0.1:{port}"),
                "token": "upstream-fixture-token",
            })),
        );
    }
    update(g, t, Edit::QueueProvider { id, queued: false });
}

#[tokio::test]
async fn a_turn_waiting_to_reconnect_leaves_a_provider_taken_out_of_the_queue() {
    // Taken out during the wait between the connections, and during the wait
    // for the minute's next send that follows it.
    for max_rpm in [600, 1] {
        let (port, state) = dropping().await;
        let (backup, backup_state) = answering().await;
        let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
        native_retry_settings(&g, &t, 1, max_rpm);
        start(&g, &t).await;
        let mut client = concurrency::responses_client(&g).await;
        turn(&mut client).await;
        wait_native_request(&state).await;
        wait_for_websocket_retry(&g, "the turn did not wait to reconnect").await;
        if max_rpm == 1 {
            until(|| {
                g.0.admission.websocket_retries().is_empty() && g.view().waiting_requests == 1
            })
            .await;
        }
        // The provider that gets the turn enters the queue only now.
        dequeue(&g, &t, Some(backup));
        answered(&mut client).await;
        assert_eq!(state.connections.load(Ordering::SeqCst), 1, "{max_rpm}");
        assert_eq!(
            state.requests.lock().as_slice(),
            &[NATIVE_CREATE.as_bytes()],
            "{max_rpm}"
        );
        assert_eq!(
            backup_state.requests.lock().as_slice(),
            &[NATIVE_CREATE.as_bytes()],
            "{max_rpm}"
        );
        client
            .send(yawc::Frame::close(1000.into(), "fixture done"))
            .await
            .unwrap();
        drop(client);
        g.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_turn_waiting_to_reconnect_ends_when_its_provider_leaves_the_queue_empty() {
    let (port, state) = dropping().await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    turn(&mut client).await;
    wait_native_request(&state).await;
    wait_for_websocket_retry(&g, "the turn did not wait to reconnect").await;
    dequeue(&g, &t, None);
    let closed = native_next("client waiting for close", &mut client)
        .await
        .unwrap();
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(closed.close_code().map(u16::from), Some(1013));
    assert_eq!(
        closed.close_reason().unwrap(),
        Some("all eligible providers failed")
    );
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(state.requests.lock().len(), 1);
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_turn_following_a_response_closes_with_conflict_when_its_provider_leaves_the_queue() {
    let (port, state) = native_server(|connection, mut ws, state| async move {
        if let Some(frame) =
            native_next("cursor fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            if connection == 1 {
                let _ = ws
                    .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                    .await;
                return;
            }
            for event in [NATIVE_CREATED, NATIVE_COMPLETED] {
                ws.send(yawc::Frame::text(event.to_owned())).await.unwrap();
            }
            while let Some(frame) = ws.next().await {
                if frame.opcode() == yawc::OpCode::Close {
                    break;
                }
            }
        }
    })
    .await;
    let (backup, backup_state) = answering().await;
    let (t, g) = fixture(vec![
        format!("http://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{backup}"),
    ])
    .await;
    native_retry_settings(&g, &t, 1, 600);
    start(&g, &t).await;
    // The response the turn continues was the first provider's.
    g.remember("resp_fixture_previous", &g.view().providers[0].id);
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(
            r#"{"type":"response.create","model":"fixture-model","previous_response_id":"resp_fixture_previous","input":"fixture"}"#
                .to_owned(),
        ))
        .await
        .unwrap();
    wait_native_request(&state).await;
    wait_for_websocket_retry(&g, "the turn did not wait to reconnect").await;
    dequeue(&g, &t, None);
    let closed = tokio::time::timeout(Duration::from_secs(5), client.next())
        .await
        .expect("cursor turn must close after owner leaves queue")
        .expect("close frame");
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(closed.close_code().map(u16::from), Some(1008));
    assert_eq!(closed.close_reason().unwrap(), Some(code::CONFLICT));
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(state.requests.lock().len(), 1);
    assert!(backup_state.requests.lock().is_empty());
    drop(client);

    // Starting a new WS cursor turn while the owner is out of the queue fails
    // immediately with 1008 CONFLICT and 0 new upstream connections.
    let mut client2 = concurrency::responses_client(&g).await;
    client2
        .send(yawc::Frame::text(
            r#"{"type":"response.create","model":"fixture-model","previous_response_id":"resp_fixture_previous","input":"fixture-2"}"#
                .to_owned(),
        ))
        .await
        .unwrap();
    let closed2 = tokio::time::timeout(Duration::from_secs(5), client2.next())
        .await
        .expect("entry cursor turn must close immediately")
        .expect("close frame");
    assert_eq!(closed2.opcode(), yawc::OpCode::Close);
    assert_eq!(closed2.close_code().map(u16::from), Some(1008));
    assert_eq!(closed2.close_reason().unwrap(), Some(code::CONFLICT));
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    assert!(backup_state.requests.lock().is_empty());
    drop(client2);

    // Manual mode mid-reconnect selection switch moves a reselectable turn to
    // the newly selected provider with 0 reconnects to the deselected provider.
    let first_id = g.view().providers[0].id.clone();
    let second_id = g.view().providers[1].id.clone();
    g.edit(
        Edit::Mode {
            mode: "manual".into(),
        },
        &g.view().revision,
        t.path(),
    )
    .unwrap();
    g.edit(Edit::Select { id: first_id }, &g.view().revision, t.path())
        .unwrap();
    let (drop_port, drop_state) = native_server(|_, mut ws, state| async move {
        if let Some(frame) =
            native_next("manual fixture waiting for response.create", &mut ws).await
        {
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
        }
    })
    .await;
    let first_view = g.view().providers[0].clone();
    g.edit(
        super::super::test_support::form(serde_json::json!({
            "id": first_view.id,
            "baseUrl": format!("http://127.0.0.1:{drop_port}"),
            "token": "sk-fixture",
        })),
        &g.view().revision,
        t.path(),
    )
    .unwrap();
    let mut manual_client = concurrency::responses_client(&g).await;
    manual_client
        .send(yawc::Frame::text(
            r#"{"type":"response.create","model":"fixture-model","input":"manual-switch"}"#
                .to_owned(),
        ))
        .await
        .unwrap();
    wait_native_request(&drop_state).await;
    wait_for_websocket_retry(&g, "manual turn did not wait to reconnect").await;
    g.edit(Edit::Select { id: second_id }, &g.view().revision, t.path())
        .unwrap();
    answered(&mut manual_client).await;
    assert_eq!(
        drop_state.connections.load(Ordering::SeqCst),
        1,
        "deselected manual provider must receive 0 reconnect attempts"
    );
    assert_eq!(backup_state.requests.lock().len(), 1);
    manual_client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(manual_client);
    g.stop().await.unwrap();
}

/// A client connection in the name of `thread`, or of none.
async fn connected(g: &Gateway, thread: Option<&str>) -> yawc::TcpWebSocket {
    match thread {
        Some(thread) => crate::gateway::test_support::loopback::ws_client(g, thread).await,
        None => concurrency::responses_client(g).await,
    }
}

#[tokio::test]
async fn a_new_turn_is_not_sent_over_a_connection_whose_provider_left_the_queue() {
    // On a connection of no thread, and on one of a thread the provider owns.
    const THREAD: &str = "fixture-ws-thread";
    for thread in [None, Some(THREAD)] {
        let (port, state) = answering().await;
        let (backup, backup_state) = answering().await;
        let (t, g) = fixture(vec![
            format!("http://127.0.0.1:{port}"),
            format!("http://127.0.0.1:{backup}"),
        ])
        .await;
        native_retry_settings(&g, &t, 1, 600);
        start(&g, &t).await;
        let mut client = connected(&g, thread).await;
        turn(&mut client).await;
        answered(&mut client).await;
        dequeue(&g, &t, None);
        // The connection is closed for the client to open another, which
        // the queue routes as it is now.
        turn(&mut client).await;
        let closed = native_next("client waiting for close", &mut client)
            .await
            .unwrap();
        assert_eq!(closed.opcode(), yawc::OpCode::Close, "{thread:?}");
        assert_eq!(closed.close_code().map(u16::from), Some(1013));
        assert!(backup_state.requests.lock().is_empty(), "{thread:?}");
        drop(client);
        let mut client = connected(&g, thread).await;
        turn(&mut client).await;
        answered(&mut client).await;
        assert_eq!(state.requests.lock().len(), 1, "{thread:?}");
        assert_eq!(backup_state.requests.lock().len(), 1, "{thread:?}");
        if thread.is_some() {
            // The thread is the second provider's from here on.
            let session = crate::gateway::test_support::digest(THREAD);
            let second = g.view().providers[1].id.clone();
            until(|| g.0.compaction.owner(&session).as_deref() == Some(second.as_str())).await;
        }
        client
            .send(yawc::Frame::close(1000.into(), "fixture done"))
            .await
            .unwrap();
        drop(client);
        g.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_first_turn_waiting_for_a_slot_leaves_a_provider_taken_out_of_the_queue() {
    let (port, state) = answering().await;
    let (backup, backup_state) = answering().await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    let id = g.view().providers[0].id.clone();
    update(
        &g,
        &t,
        Edit::ConcurrencyProvider {
            id: id.clone(),
            max_concurrency: 1,
        },
    );
    start(&g, &t).await;
    // The provider's one slot is taken before the turn comes for it.
    let slot =
        g.0.admission
            .acquire(
                &[g.route(&id).unwrap()],
                false,
                100,
                &mut crate::gateway::admission::Budget::new(1),
            )
            .await
            .unwrap();
    let mut client = concurrency::responses_client(&g).await;
    turn(&mut client).await;
    until(|| g.view().waiting_requests == 1).await;
    // The provider that gets the turn enters the queue only now.
    dequeue(&g, &t, Some(backup));
    answered(&mut client).await;
    assert_eq!(state.connections.load(Ordering::SeqCst), 0);
    assert_eq!(
        backup_state.requests.lock().as_slice(),
        &[NATIVE_CREATE.as_bytes()]
    );
    drop(slot);
    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_later_turn_cancelled_while_it_waits_for_a_slot_has_its_routing_recorded_then() {
    let (port, state) = answering().await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    let id = g.view().providers[0].id.clone();
    update(
        &g,
        &t,
        Edit::ConcurrencyProvider {
            id: id.clone(),
            max_concurrency: 1,
        },
    );
    let (_usage, events) = crate::gateway::test_support::downstream::attach_observers(&t, &g);
    start(&g, &t).await;
    let routed = || {
        events
            .query(crate::events::Filter {
                reason: Some(crate::events::Reason::ThreadRouting),
                ..Default::default()
            })
            .items
    };
    let mut client = concurrency::responses_client(&g).await;
    turn(&mut client).await;
    answered(&mut client).await;
    // The provider's one slot is taken before the connection's next turn
    // comes for it.
    let slot =
        g.0.admission
            .acquire(
                &[g.route(&id).unwrap()],
                false,
                100,
                &mut crate::gateway::admission::Budget::new(1),
            )
            .await
            .unwrap();
    turn(&mut client).await;
    until(|| g.view().waiting_requests == 1).await;
    client
        .send(yawc::Frame::text(
            r#"{"type":"response.cancel"}"#.to_owned(),
        ))
        .await
        .unwrap();
    let cancelled = native_next("client waiting for the cancellation", &mut client)
        .await
        .unwrap();
    assert!(cancelled.as_str().contains("response.cancelled"));
    // The turn is over, and what became of it is said now, as of a turn
    // cancelled while it waited to reconnect: not when the connection's next
    // turn comes, or its end.
    until(|| !routed().is_empty()).await;
    let rows = routed();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].record.details.routing.as_ref().unwrap().outcome,
        crate::events::RoutingOutcome::Failed
    );
    assert_eq!(state.requests.lock().len(), 1);
    // The connection takes the turn that follows.
    drop(slot);
    turn(&mut client).await;
    answered(&mut client).await;
    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_turn_leaving_the_queue_goes_back_to_a_provider_that_failed_it_in_passing() {
    // The first provider fails the turn once with a service error and
    // answers from then on.
    let (port, state) = native_server(|connection, mut ws, state| async move {
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
            if frame.opcode().is_control() {
                continue;
            }
            record_native_request(&state, &frame);
            if connection == 1 {
                let _ = ws
                    .send(yawc::Frame::text(
                        json!({"type": "response.failed", "response": {
                            "id": "fixture-native-response", "status": "failed",
                            "error": {"code": "server_error", "message": "fixture failure"},
                        }})
                        .to_string(),
                    ))
                    .await;
                continue;
            }
            for event in [NATIVE_CREATED, NATIVE_COMPLETED] {
                if ws.send(yawc::Frame::text(event.to_owned())).await.is_err() {
                    return;
                }
            }
        }
    })
    .await;
    // The second provider drops the turn once it is told to.
    let drop_now = Arc::new(tokio::sync::Notify::new());
    let told = drop_now.clone();
    let (other, other_state) = native_server(move |_connection, mut ws, state| {
        let told = told.clone();
        async move {
            if let Some(frame) = native_next("fixture waiting for response.create", &mut ws).await {
                record_native_request(&state, &frame);
                told.notified().await;
                let _ = ws
                    .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                    .await;
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![
        format!("http://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{other}"),
    ])
    .await;
    native_retry_settings(&g, &t, 4, 600);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    turn(&mut client).await;
    wait_native_request(&state).await;
    // The second provider leaves the queue with the turn, then drops it.
    wait_native_request(&other_state).await;
    let id = g.view().providers[1].id.clone();
    update(&g, &t, Edit::QueueProvider { id, queued: false });
    drop_now.notify_one();
    answered(&mut client).await;
    assert_eq!(state.requests.lock().len(), 2);
    assert_eq!(other_state.requests.lock().len(), 1);
    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_bare_429_refusing_a_turn_on_its_way_to_another_provider_rests_it_as_a_rate_limit() {
    // The first provider fails every turn with a service error.
    let (port, state) = native_server(|_connection, mut ws, state| async move {
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
            if frame.opcode().is_control() {
                continue;
            }
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::text(
                    json!({"type": "response.failed", "response": {
                        "id": "fixture-native-response", "status": "failed",
                        "error": {"code": "server_error", "message": "fixture failure"},
                    }})
                    .to_string(),
                ))
                .await;
        }
    })
    .await;
    // The second refuses the connection with a 429 whose body says nothing
    // that can be read, so the status is all there is to go by.
    let refused = server(|_| async {
        Response::builder()
            .status(429)
            .body(full(vec![0xff, 0xfe]))
            .unwrap()
    })
    .await;
    let (third, third_state) = answering().await;
    let (t, g) = fixture(vec![
        format!("http://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{refused}"),
        format!("http://127.0.0.1:{third}"),
    ])
    .await;
    native_retry_settings(&g, &t, 4, 600);
    let mut settings = g.view().settings;
    settings.rate_limit_seconds = 60;
    update(&g, &t, Edit::Settings { settings });
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    turn(&mut client).await;
    answered(&mut client).await;
    assert_eq!(state.requests.lock().len(), 1);
    assert_eq!(third_state.requests.lock().len(), 1);
    // As a 429 is settled wherever else a connection is refused with one:
    // the provider rests, and no fault is counted towards opening its
    // circuit.
    let view = g.view();
    let health = &view.providers[1]
        .model_health
        .iter()
        .find(|m| m.model == "fixture-model")
        .expect("the model's health at the provider that refused")
        .health;
    assert_eq!(health.failures, 0);
    assert_eq!(health.cooldown_reason.as_deref(), Some("rate_limit"));
    client
        .send(yawc::Frame::close(1000.into(), "fixture done"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

fn auto_retry(g: &Gateway, t: &tempfile::TempDir) {
    update(
        g,
        t,
        Edit::Mode {
            mode: "auto".into(),
        },
    );
    let mut settings = g.view().settings;
    settings.max_retries = 1;
    settings.connect_seconds = 1;
    settings.first_byte_seconds = 2;
    update(g, t, Edit::Settings { settings });
}

fn json_error(status: u16, value: Value) -> Response<WireBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(full(serde_json::to_vec(&value).unwrap()))
        .unwrap()
}

#[test]
fn model_error_classification_handles_http_envelopes_and_excludes_auth_or_capacity() {
    let errors = [
        json!({"error": {"code": "model_not_found", "message": "missing"}}),
        json!({"response": {"error": {"code": "unsupported_model"}}}),
        json!({"data": {"error": {"code": "invalid_model"}}}),
        json!({"code": "model_not_found", "message": "model exact-model does not exist"}),
    ];
    for status in [400, 403, 404, 503] {
        for body in &errors {
            let bytes = serde_json::to_vec(body).unwrap();
            assert!(
                failure_policy::model_http(status, &bytes),
                "status={status} body={body}"
            );
        }
    }

    assert!(failure_policy::model_error(&json!({
        "data": {"error": {"message": "no available channel for model exact-model"}}
    })));
    assert!(failure_policy::model_http(
        503,
        "中文模型无可用渠道".as_bytes()
    ));
    assert!(!failure_policy::model_http(
        200,
        &serde_json::to_vec(&errors[0]).unwrap()
    ));
    assert!(failure_policy::model_http(
        429,
        &serde_json::to_vec(&errors[0]).unwrap()
    ));
    assert!(!failure_policy::model_http(
        503,
        br#"{"error":{"code":"overloaded_error","message":"model unavailable"}}"#,
    ));
    assert!(!failure_policy::model_http(
        503,
        br#"{"error":{"message":"model is at capacity"}}"#,
    ));
    assert!(!failure_policy::model_http(
        403,
        br#"{"error":{"code":"invalid_api_key","message":"authentication failed for model exact-model"}}"#,
    ));
}

#[tokio::test]
async fn repeated_p1_model_errors_fail_over_to_p2_without_breaker_failures() {
    let p1_hits = Arc::new(AtomicUsize::new(0));
    let p1_count = p1_hits.clone();
    let p1 = server(move |_| {
        p1_count.fetch_add(1, Ordering::SeqCst);
        async {
            json_error(
                404,
                json!({"error": {"code": "model_not_found", "message": "missing exact-model"}}),
            )
        }
    })
    .await;
    let p2_hits = Arc::new(AtomicUsize::new(0));
    let p2_count = p2_hits.clone();
    let p2 = server(move |_| {
        p2_count.fetch_add(1, Ordering::SeqCst);
        async { Response::new(full("backup-ok")) }
    })
    .await;
    let (t, g) = fixture(vec![
        format!("http://127.0.0.1:{p1}/v1"),
        format!("http://127.0.0.1:{p2}/v1"),
    ])
    .await;
    auto_retry(&g, &t);
    start(&g, &t).await;

    for _ in 0..3 {
        let response = request(
            &g,
            "/v1/responses",
            br#"{"model":"exact-model","input":"fixture"}"#.to_vec(),
            vec![("content-type", "application/json")],
        )
        .await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "backup-ok"
        );
    }

    assert_eq!(p1_hits.load(Ordering::SeqCst), 3);
    assert_eq!(p2_hits.load(Ordering::SeqCst), 3);
    let p1_health = &g.view().providers[0].health;
    assert_eq!(p1_health.failures, 0);
    assert_eq!(p1_health.cooldown_reason, None);
    assert_eq!(p1_health.state, circuit::CircuitState::Closed);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn http_200_application_failures_end_explicitly_without_polluting_provider_health() {
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let payload = json!({
        "type": "response.failed",
        "response": {
            "id": "fixture-response",
            "model": "fixture-model",
            "status": "failed",
            "error": {"code": "fixture_application_error", "message": "fixture application failure"}
        }
    });
    let body = serde_json::to_vec(&payload).unwrap();
    let upstream_body = body.clone();
    let upstream = server(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        let body = upstream_body.clone();
        async move {
            Response::builder()
                .header("content-type", "application/json")
                .body(full(body))
                .unwrap()
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{upstream}/v1")]).await;
    let mut settings = g.view().settings;
    settings.max_retries = 0;
    update(&g, &t, Edit::Settings { settings });
    start(&g, &t).await;

    for _ in 0..3 {
        let response = request(
            &g,
            "/v1/responses",
            br#"{"model":"fixture-model"}"#.to_vec(),
            vec![("content-type", "application/json")],
        )
        .await;
        assert_eq!(response.status(), 502);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains(code::UPSTREAM_REJECTED));
    }

    assert_eq!(hits.load(Ordering::SeqCst), 3);
    let health = &g.view().providers[0].health;
    assert_eq!(health.failures, 0);
    assert_eq!(health.state, circuit::CircuitState::Closed);
    g.stop().await.unwrap();
}

#[test]
fn sse_response_model_is_observed_from_first_and_final_events() {
    let mut protocol = protocol::Protocol::new(true);
    protocol.response(200, true, "identity");
    protocol.feed(
        b"data: {\"type\":\"response.created\",\"response\":{\"model\":\"fixture-first-model\"}}\n\n",
    );
    assert_eq!(
        protocol.observation.meter.model.as_deref(),
        Some("fixture-first-model")
    );

    protocol.feed(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"fixture\"}\n\n");
    assert_eq!(
        protocol.observation.meter.model.as_deref(),
        Some("fixture-first-model")
    );

    protocol.feed(
        b"data: {\"type\":\"response.completed\",\"response\":{\"model\":\"fixture-final-model\",\"usage\":{\"input_tokens\":2,\"output_tokens\":1}}}\n\n",
    );
    assert_eq!(
        protocol.observation.meter.model.as_deref(),
        Some("fixture-final-model")
    );
    assert_eq!(protocol.observation.meter.tokens.input, Some(2));
}

#[tokio::test]
async fn shared_wait_budget_ends_native_reconnect_backoff() {
    let (port, state) = native_server(|_, mut ws, state| async move {
        if let Some(frame) = native_next("budget fixture create", &mut ws).await {
            record_native_request(&state, &frame);
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 3, 600);
    let mut settings = g.view().settings;
    settings.retry_budget_seconds = 1;
    settings.websocket_retry_seconds = 60;
    update(&g, &t, Edit::Settings { settings });
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    let closed = native_next("budget client close", &mut client).await;
    assert!(closed.is_none_or(|f| f.opcode() == yawc::OpCode::Close));
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn native_websocket_second_turn_has_a_fresh_wait_budget() {
    let (port, state) = native_server(|_, mut ws, state| async move {
        for _ in 0..2 {
            let frame = native_next("independent budget create", &mut ws)
                .await
                .unwrap();
            record_native_request(&state, &frame);
            ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(600)).await;
            ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
                .await
                .unwrap();
        }
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 0, 600);
    let mut settings = g.view().settings;
    settings.retry_budget_seconds = 1;
    update(&g, &t, Edit::Settings { settings });
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    for _ in 0..2 {
        client
            .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
            .await
            .unwrap();
        for event in ["response.created", "response.completed"] {
            assert!(native_next("independent budget response", &mut client)
                .await
                .unwrap()
                .as_str()
                .contains(event));
        }
    }
    assert_eq!(state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(state.requests.lock().len(), 2);
    client
        .send(yawc::Frame::close(1000.into(), "fixture complete"))
        .await
        .unwrap();
    drop(client);
    g.stop().await.unwrap();
}

/// Sets the fixture's one provider to answer whole.
fn answer_whole(g: &Gateway, t: &tempfile::TempDir) {
    let provider = g.view().providers[0].clone();
    update(
        g,
        t,
        crate::gateway::test_support::form(json!({
            "id": provider.id,
            "baseUrl": provider.base_url,
            "token": "",
            "bufferCompleteResponse": true,
        })),
    );
    assert!(g.view().providers[0].buffer_complete_response);
}
fn native_delta(text: &str) -> yawc::Frame {
    yawc::Frame::text(json!({"type": "response.output_text.delta", "delta": text}).to_string())
}

#[tokio::test]
async fn a_turn_held_whole_is_sent_again_after_a_cut_and_handed_on_once() {
    let (port, state) = native_server(|connection, mut ws, state| async move {
        let Some(frame) = native_next("held fixture waiting for response.create", &mut ws).await
        else {
            return;
        };
        record_native_request(&state, &frame);
        ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
            .await
            .unwrap();
        if connection == 1 {
            // Output had begun: without the hold this turn is not sent again.
            ws.send(native_delta("discard-partial")).await.unwrap();
            let _ = ws
                .send(yawc::Frame::close(1011.into(), "fixture disconnect"))
                .await;
            return;
        }
        ws.send(native_delta("complete")).await.unwrap();
        ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
            .await
            .unwrap();
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    answer_whole(&g, &t);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    let mut seen = Vec::new();
    while !seen
        .last()
        .is_some_and(|text: &String| text.contains("response.completed"))
    {
        let frame = native_next("held client waiting for the turn", &mut client)
            .await
            .unwrap();
        seen.push(frame.as_str().to_owned());
    }
    assert!(seen.iter().all(|text| !text.contains("discard-partial")));
    assert_eq!(
        seen.iter()
            .filter(|text| text.contains("response.created"))
            .count(),
        1
    );
    assert!(seen.iter().any(|text| text.contains("\"complete\"")));
    assert_eq!(state.connections.load(Ordering::SeqCst), 2);
    assert_eq!(
        state.requests.lock().as_slice(),
        &[NATIVE_CREATE.as_bytes(), NATIVE_CREATE.as_bytes()]
    );
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_long_turn_held_whole_keeps_the_client_waiting_and_arrives_in_order() {
    // Past what is held in memory, so that most of the turn goes to the spool.
    const FRAMES: usize = 48;
    let (port, _state) = native_server(|_connection, mut ws, state| async move {
        let Some(frame) = native_next("long fixture waiting for response.create", &mut ws).await
        else {
            return;
        };
        record_native_request(&state, &frame);
        ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
            .await
            .unwrap();
        for index in 0..FRAMES {
            let text = format!("{index:04}-{}", "x".repeat(64 * 1024));
            ws.send(native_delta(&text)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(5500)).await;
        ws.send(yawc::Frame::text(NATIVE_COMPLETED.to_owned()))
            .await
            .unwrap();
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 1, 600);
    let mut settings = g.view().settings;
    settings.idle_seconds = 10;
    update(&g, &t, Edit::Settings { settings });
    answer_whole(&g, &t);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    let next = |client| async move {
        let mut client: yawc::TcpWebSocket = client;
        let frame = tokio::time::timeout(Duration::from_secs(8), client.next())
            .await
            .expect("the client was left without a frame")
            .unwrap();
        (client, frame.as_str().to_owned())
    };
    // Nothing of the turn before its end; an event Codex passes over instead.
    let (client, first) = next(client).await;
    assert_eq!(first, r#"{"type":"response.in_progress"}"#);
    assert!(std::fs::read_dir(g.0.spool.path())
        .unwrap()
        .next()
        .is_some());
    let (mut client, mut text) = next(client).await;
    while text == r#"{"type":"response.in_progress"}"# {
        (client, text) = next(client).await;
    }
    assert!(text.contains("response.created"));
    for index in 0..FRAMES {
        (client, text) = next(client).await;
        let value: Value = serde_json::from_str(&text).unwrap();
        assert!(value["delta"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{index:04}-")));
    }
    (client, text) = next(client).await;
    assert!(text.contains("response.completed"));
    assert!(std::fs::read_dir(g.0.spool.path())
        .unwrap()
        .next()
        .is_none());
    drop(client);
    g.stop().await.unwrap();
}

#[tokio::test]
async fn a_turn_held_whole_that_fails_hands_on_its_failure_alone() {
    let (port, _state) = native_server(|_connection, mut ws, state| async move {
        let Some(frame) = native_next("failing fixture waiting for response.create", &mut ws).await
        else {
            return;
        };
        record_native_request(&state, &frame);
        ws.send(yawc::Frame::text(NATIVE_CREATED.to_owned()))
            .await
            .unwrap();
        ws.send(native_delta("discard-partial")).await.unwrap();
        ws.send(yawc::Frame::text(
            json!({"type": "response.failed", "response": {
                "id": "fixture-native-response", "status": "failed",
                "error": {"code": "invalid_prompt", "message": "fixture failure"},
            }})
            .to_string(),
        ))
        .await
        .unwrap();
        while let Some(frame) = ws.next().await {
            if frame.opcode() == yawc::OpCode::Close {
                break;
            }
        }
    })
    .await;
    let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
    native_retry_settings(&g, &t, 0, 600);
    answer_whole(&g, &t);
    start(&g, &t).await;
    let mut client = concurrency::responses_client(&g).await;
    client
        .send(yawc::Frame::text(NATIVE_CREATE.to_owned()))
        .await
        .unwrap();
    let frame = native_next("held client waiting for the failure", &mut client)
        .await
        .unwrap();
    assert!(
        frame.as_str().contains("response.failed"),
        "{}",
        frame.as_str()
    );
    assert!(frame.as_str().contains("fixture failure"));
    drop(client);
    g.stop().await.unwrap();
}

/// A turn that must have the web searched by its provider.
const SEARCHING: &str = r#"{"type":"response.create","model":"fixture-model","input":"fixture","tools":[{"type":"web_search"}],"tool_choice":"required"}"#;
/// The same, following the response the fixture providers answer with.
const SEARCHING_ON: &str = r#"{"type":"response.create","model":"fixture-model","previous_response_id":"fixture-native-response","input":"fixture","tools":[{"type":"web_search"}],"tool_choice":"required"}"#;

/// The fixture's provider at `index` no longer searches: set not to, or
/// seen not to, as `learned` says. Either leaves its version as it was.
fn without_search(g: &Gateway, t: &tempfile::TempDir, index: usize, learned: bool) {
    use crate::gateway::model::Ability;
    let provider = g.view().providers[index].clone();
    let route = g.route(&provider.id).unwrap();
    if learned {
        g.abilities().learn_unsupported(
            &route.provider,
            Ability::HostedSearch,
            std::time::SystemTime::now(),
        );
    } else {
        update(
            g,
            t,
            form(json!({
                "id": provider.id,
                "baseUrl": provider.base_url,
                "token": "",
                "abilities": {"hosted_search": "off"},
            })),
        );
    }
    let now = g.route(&provider.id).unwrap();
    assert_eq!(now.provider.version, route.provider.version);
    assert!(!g.admits(
        &now,
        crate::gateway::ability::Needs::of(&[Ability::HostedSearch])
    ));
}

/// Takes the one slot of the provider `id` before a turn comes for it.
async fn take_the_slot(g: &Gateway, id: &str) -> crate::gateway::admission::Admission {
    g.0.admission
        .acquire(
            &[g.route(id).unwrap()],
            false,
            100,
            &mut crate::gateway::admission::Budget::new(5),
        )
        .await
        .unwrap()
}

/// The client is closed as having no provider to take the turn.
async fn closed_unserved(client: &mut yawc::TcpWebSocket, phase: &str) {
    let closed = native_next("client waiting for close", client)
        .await
        .unwrap();
    assert_eq!(
        closed.opcode(),
        yawc::OpCode::Close,
        "{phase}: {}",
        closed.as_str()
    );
    assert_eq!(closed.close_code().map(u16::from), Some(1013), "{phase}");
    assert_eq!(
        closed.close_reason().unwrap(),
        Some("no available provider"),
        "{phase}"
    );
}

#[tokio::test]
async fn a_first_turn_waiting_for_a_slot_is_admitted_only_where_what_it_needs_still_is() {
    // Set not to search, or seen not to, while the turn waits.
    for learned in [false, true] {
        let (port, state) = answering().await;
        let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
        native_retry_settings(&g, &t, 1, 600);
        let id = g.view().providers[0].id.clone();
        update(
            &g,
            &t,
            Edit::ConcurrencyProvider {
                id: id.clone(),
                max_concurrency: 1,
            },
        );
        start(&g, &t).await;
        let slot = take_the_slot(&g, &id).await;
        let mut client = concurrency::responses_client(&g).await;
        client
            .send(yawc::Frame::text(SEARCHING.to_owned()))
            .await
            .unwrap();
        until(|| g.view().waiting_requests == 1).await;
        without_search(&g, &t, 0, learned);
        drop(slot);
        closed_unserved(&mut client, if learned { "learned" } else { "off" }).await;
        assert_eq!(state.connections.load(Ordering::SeqCst), 0, "{learned}");
        drop(client);
        g.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_turn_waiting_to_reconnect_is_admitted_only_where_what_it_needs_still_is() {
    for learned in [false, true] {
        let (port, state) = dropping().await;
        let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
        native_retry_settings(&g, &t, 1, 600);
        start(&g, &t).await;
        let mut client = concurrency::responses_client(&g).await;
        client
            .send(yawc::Frame::text(SEARCHING.to_owned()))
            .await
            .unwrap();
        wait_native_request(&state).await;
        wait_for_websocket_retry(&g, "the turn did not wait to reconnect").await;
        without_search(&g, &t, 0, learned);
        closed_unserved(&mut client, if learned { "learned" } else { "off" }).await;
        assert_eq!(state.connections.load(Ordering::SeqCst), 1, "{learned}");
        assert_eq!(state.requests.lock().len(), 1, "{learned}");
        drop(client);
        g.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_turn_following_a_response_waiting_for_a_slot_stays_held_to_what_it_needs() {
    for learned in [false, true] {
        let (port, state) = answering().await;
        let (t, g) = fixture(vec![format!("http://127.0.0.1:{port}")]).await;
        native_retry_settings(&g, &t, 1, 600);
        let id = g.view().providers[0].id.clone();
        update(
            &g,
            &t,
            Edit::ConcurrencyProvider {
                id: id.clone(),
                max_concurrency: 1,
            },
        );
        start(&g, &t).await;
        let mut client = concurrency::responses_client(&g).await;
        turn(&mut client).await;
        answered(&mut client).await;
        // The provider's one slot is taken before the next turn comes for it.
        let slot = take_the_slot(&g, &id).await;
        client
            .send(yawc::Frame::text(SEARCHING_ON.to_owned()))
            .await
            .unwrap();
        until(|| g.view().waiting_requests == 1).await;
        without_search(&g, &t, 0, learned);
        drop(slot);
        closed_unserved(&mut client, if learned { "learned" } else { "off" }).await;
        assert_eq!(
            state.requests.lock().as_slice(),
            &[NATIVE_CREATE.as_bytes()],
            "{learned}"
        );
        drop(client);
        g.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_turn_following_a_response_is_not_sent_where_what_it_needs_is_not() {
    // On a connection of no thread, and on one of a thread the provider owns.
    const THREAD: &str = "fixture-ws-search-thread";
    for thread in [None, Some(THREAD)] {
        let (port, state) = answering().await;
        let (backup, backup_state) = answering().await;
        let (t, g) = fixture(vec![
            format!("http://127.0.0.1:{port}"),
            format!("http://127.0.0.1:{backup}"),
        ])
        .await;
        native_retry_settings(&g, &t, 1, 600);
        start(&g, &t).await;
        let first = g.view().providers[0].id.clone();
        let mut client = connected(&g, thread).await;
        // An ordinary first turn, then one that must search, following it,
        // after its provider was set not to search.
        turn(&mut client).await;
        answered(&mut client).await;
        without_search(&g, &t, 0, false);
        client
            .send(yawc::Frame::text(SEARCHING_ON.to_owned()))
            .await
            .unwrap();
        closed_unserved(&mut client, &format!("{thread:?}")).await;
        drop(client);
        // Nor is it sent there, or anywhere else, on a connection of its own.
        let mut client = connected(&g, thread).await;
        client
            .send(yawc::Frame::text(SEARCHING_ON.to_owned()))
            .await
            .unwrap();
        closed_unserved(&mut client, &format!("{thread:?}, reconnected")).await;
        drop(client);
        assert_eq!(
            state.requests.lock().as_slice(),
            &[NATIVE_CREATE.as_bytes()],
            "{thread:?}"
        );
        assert!(backup_state.requests.lock().is_empty(), "{thread:?}");
        // The response, and the thread, stay the first provider's.
        assert_eq!(
            g.remembered_affinity("fixture-native-response")
                .map(|(owner, _, _)| owner),
            Some(first.clone()),
            "{thread:?}"
        );
        if thread.is_some() {
            let session = crate::gateway::test_support::digest(THREAD);
            assert_eq!(
                g.0.compaction.owner(&session).as_deref(),
                Some(first.as_str())
            );
        }
        g.stop().await.unwrap();
    }
}
