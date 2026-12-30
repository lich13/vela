//! Error responses of the relays, the platforms behind them and the proxies in
//! front of them, each read off the wire and handled as ruled.
use super::{
    failure_policy as policy,
    protocol::{Protocol, Terminal},
};
use crate::events::{Details, ErrorBasis, HealthScope};
use http_body_util::BodyExt;
use serde::Deserialize;
use std::collections::BTreeMap;

/// One response a line: sub2api, new-api, the platforms' own, then proxies.
const CORPUS: &str = include_str!("fixtures/upstream_errors.jsonl");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    id: String,
    status: u16,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    body: String,
    /// The response is an event stream.
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    basis: Option<ErrorBasis>,
    handling: Handling,
    /// Why the handling above is not the one wanted: a gap, not a ruling.
    #[serde(default)]
    gap: Option<String>,
}

/// What the gateway does about a response.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Handling {
    /// The provider is at fault until someone acts: long cooldown.
    Hard,
    /// A rate limit or a lack of capacity: wait it out.
    Limit,
    /// This model is refused here; the provider's others are not affected.
    Model,
    /// The request itself is refused: answered to the client, not retried.
    Client,
    /// A fault of the service: retried and counted towards the circuit.
    Fault,
    /// Served to the client as a success.
    Ok,
}

fn read(sample: &Sample) -> (Details, Option<Terminal>) {
    let mut headers = hyper::HeaderMap::new();
    for (name, value) in &sample.headers {
        headers.insert(
            hyper::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            value.parse().unwrap(),
        );
    }
    let mut protocol = Protocol::new(sample.stream);
    protocol.response(sample.status, sample.stream, "identity");
    protocol.response_headers(&headers);
    protocol.feed(sample.body.as_bytes());
    if sample.status < 400 {
        protocol.finish(Some(sample.status), crate::errors::code::OK);
        return (protocol.observation.error.clone(), protocol.terminal());
    }
    protocol.finish(Some(sample.status), crate::errors::code::HTTP);
    // A rejection is settled on what the protocol captured, as in forwarding.
    let details = if protocol.observation.error.raw.is_some() {
        protocol.observation.error.clone()
    } else {
        policy::test_support::http(sample.status, &headers, sample.body.as_bytes()).0
    };
    (details, None)
}

fn handling(status: u16, details: &Details, terminal: Option<Terminal>) -> Handling {
    let decision = policy::decision(Some(status), details);
    if details.error_basis == Some(ErrorBasis::ModelUnavailable)
        || (decision.hard && details.health_scope == Some(HealthScope::Model))
    {
        Handling::Model
    } else if decision.hard {
        Handling::Hard
    } else if decision.temporary {
        Handling::Limit
    } else if decision.retryable {
        Handling::Fault
    } else if details.error_basis.is_none()
        && matches!(terminal, Some(Terminal::Success | Terminal::Limited))
    {
        Handling::Ok
    } else {
        Handling::Client
    }
}

#[test]
fn every_upstream_error_is_read_and_handled_as_ruled() {
    let mut ids = std::collections::HashSet::new();
    let mut wrong = vec![];
    for line in CORPUS.lines() {
        let sample: Sample = serde_json::from_str(line).unwrap();
        assert!(ids.insert(sample.id.clone()), "{} twice", sample.id);
        assert!(sample.gap.as_deref() != Some(""), "{}", sample.id);
        let (details, terminal) = read(&sample);
        let got = (
            details.error_basis,
            handling(sample.status, &details, terminal),
        );
        if got != (sample.basis, sample.handling) {
            wrong.push(format!("{}\t{:?}\t{:?}", sample.id, got.0, got.1));
        }
    }
    assert!(ids.len() > 700, "{}", ids.len());
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What a client is told of a sample: the answer as it leaves the gateway.
async fn told(
    gateway: &super::Gateway,
    client: super::ClientId,
    path: &str,
    sample: &Sample,
) -> Sample {
    use super::english::{self, Audience, Body, Filter};
    let mut response = hyper::Response::builder().status(sample.status);
    for (name, value) in &sample.headers {
        response = response.header(name, value);
    }
    let response = response
        .body(super::replay::full(sample.body.clone()))
        .unwrap();
    let response = english::told(gateway, client, path, response).await;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
        .collect();
    let mut body = response.into_body().collect().await.unwrap().to_bytes();
    if status < 400 {
        let kind = if sample.stream {
            Body::Events
        } else {
            Body::Failure
        };
        let audience = Audience::new(client, path, Vec::new().into());
        let mut filter = Filter::new(audience, "", kind).unwrap();
        body = [filter.feed(body).unwrap(), filter.rest()].concat().into();
    }
    Sample {
        id: sample.id.clone(),
        status,
        headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
        stream: sample.stream,
        basis: sample.basis,
        handling: sample.handling,
        gap: None,
    }
}

/// A gateway that is another's provider reads its errors as the first one
/// read them itself, whatever script they were in.
#[tokio::test]
async fn every_upstream_error_is_told_in_english_and_read_again_as_what_it_was() {
    use super::ClientId;
    let dir = tempfile::tempdir().unwrap();
    let gateway = super::Gateway::new(dir.path().to_path_buf()).unwrap();
    let (mut wrong, mut worded) = (vec![], 0);
    for line in CORPUS.lines() {
        let sample: Sample = serde_json::from_str(line).unwrap();
        for (client, path) in [
            (ClientId::Claude, "/v1/messages"),
            (ClientId::Codex, "/v1/responses"),
            (ClientId::Grok, "/v1/chat/completions"),
            (ClientId::Agy, "/v1beta/models/fixture:generateContent"),
        ] {
            let said = told(&gateway, client, path, &sample).await;
            let same = (said.status, &said.body) == (sample.status, &sample.body);
            worded += usize::from(!same);
            // What the model wrote goes as it came, whatever its script.
            if sample.handling != Handling::Ok && super::english::foreign(&said.body) {
                wrong.push(format!("{}\t{}", sample.id, said.body));
            }
            let (details, terminal) = read(&said);
            let got = (
                details.error_basis,
                handling(said.status, &details, terminal),
            );
            if !same && got != (sample.basis, sample.handling) {
                wrong.push(format!(
                    "{}\t{client:?}\t{:?}, not {:?}\t{:?}, not {:?}\t{}\n\t{}",
                    sample.id, got.0, sample.basis, got.1, sample.handling, sample.body, said.body
                ));
            }
        }
    }
    assert!(worded > 200, "{worded}");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
