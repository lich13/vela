//! A provider of pi's in Gemini's protocol is tested for its connection
//! alone, as Antigravity's are: no fingerprint bank holds a Gemini model.
use super::tests::{fixture, ua};
use super::*;

fn save(service: &Service, home: &std::path::Path, protocol: &str) -> String {
    let gateway = service.gateway(ClientId::Pi).unwrap();
    let edit = json!({
        "op": "savePiProvider",
        "baseUrl": "http://127.0.0.1:9/v1beta",
        "token": "fixture-test-token",
        "name": format!("Fixture {protocol}"),
        "protocol": protocol,
    });
    gateway
        .edit(
            serde_json::from_value(edit).unwrap(),
            &gateway.view().revision,
            home,
        )
        .unwrap();
    gateway.view().providers.last().unwrap().id.clone()
}

fn asked(service: &Service, id: &str, kind: Kind) -> Request {
    Request {
        client_id: ClientId::Pi,
        provider_id: id.into(),
        expected_revision: service.gateway(ClientId::Pi).unwrap().view().revision,
        model: "fixture-model".into(),
        endpoint: None,
        kind,
        concurrency: 1,
        prompt: None,
        tokenizer: false,
    }
}

#[tokio::test]
async fn pi_s_gemini_providers_are_tested_for_their_connection_alone() {
    let (dir, service) = fixture();
    let gemini = save(&service, dir.path(), "gemini_native");
    let responses = save(&service, dir.path(), "responses");
    ua(&service, ClientId::Pi);
    let gateway = service.gateway(ClientId::Pi).unwrap();
    assert!(gateway.pi_gemini_provider(&gemini));
    assert!(!gateway.pi_gemini_provider(&responses));

    let refused = service.start(asked(&service, &gemini, Kind::Fingerprint));
    assert_eq!(refused.err().unwrap().message, PI_GEMINI);
    let detection = Detection {
        enabled: true,
        model: "fixture-model".into(),
        ..Default::default()
    };
    let revision = service.state(ClientId::Pi, &gemini).unwrap().revision;
    let refused = service.set_detection(ClientId::Pi, &gemini, detection.clone(), &revision);
    assert_eq!(refused.err().unwrap().message, PI_GEMINI);

    // Its connection is tested as any other's.
    assert!(service
        .start(asked(&service, &gemini, Kind::Connection))
        .is_ok());
    // Another protocol's provider is not turned away for being pi's.
    let other = service.start(asked(&service, &responses, Kind::Fingerprint));
    assert_ne!(other.err().map(|e| e.message).as_deref(), Some(PI_GEMINI));
    let revision = service.state(ClientId::Pi, &responses).unwrap().revision;
    let other = service.set_detection(ClientId::Pi, &responses, detection, &revision);
    assert_ne!(other.err().map(|e| e.message).as_deref(), Some(PI_GEMINI));
}
