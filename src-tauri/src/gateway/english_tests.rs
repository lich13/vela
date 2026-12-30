//! What the gateway tells an agent: English in every error it makes itself
//! and in every one it passes on, of the same class as what was said.
use super::{english::foreign, reply};
use crate::events::ErrorBasis;
use http_body_util::BodyExt;
use hyper::StatusCode;
use regex::Regex;
use serde_json::{json, Value};

/// Every sentence written with `english!` in the gateway's sources.
fn sentences() -> Vec<String> {
    fn read(dir: &std::path::Path, found: &mut Vec<String>) {
        let sentence = Regex::new(r#"english!\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs")
                && !path.to_string_lossy().ends_with("_tests.rs")
            {
                let source = std::fs::read_to_string(&path).unwrap();
                found.extend(
                    sentence
                        .captures_iter(&source)
                        .map(|found| found[1].to_owned()),
                );
            }
        }
    }
    let mut found = Vec::new();
    read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gateway"),
        &mut found,
    );
    assert!(found.len() > 40, "{}", found.len());
    found
}

/// pi stops, or compacts the conversation, by what a message says (pi-ai's
/// `utils/retry.js` and `utils/overflow.js`): no sentence of the gateway's
/// may read as either by chance.
#[test]
fn no_sentence_of_the_gateway_s_reads_to_pi_as_an_end_or_an_overflow() {
    let stops = Regex::new(
        r"(?i)GoUsageLimitError|FreeUsageLimitError|monthly usage limit reached|available balance|insufficient_quota|out of budget|quota exceeded|billing|reached (your monthly|today's)",
    )
    .unwrap();
    let overflows = Regex::new(
        r"(?i)prompt (is )?too long|request_too_large|exceeds the (context window|maximum)|context (window|length) exceeded|input token count|reduce the length|too many tokens|token limit exceeded|exceeds the limit",
    )
    .unwrap();
    for sentence in sentences() {
        assert!(!foreign(&sentence), "{sentence}");
        assert!(!stops.is_match(&sentence), "{sentence}");
        assert!(!overflows.is_match(&sentence), "{sentence}");
    }
}

#[tokio::test]
async fn an_error_of_the_gateway_s_is_told_by_its_code_and_never_in_its_own_words() {
    let codes = Regex::new(r#"= "([A-Z][A-Z0-9_]+)""#).unwrap();
    let codes: Vec<_> = codes
        .captures_iter(include_str!("../errors.rs"))
        .map(|found| found[1].to_owned())
        .collect();
    assert!(codes.len() > 100, "{}", codes.len());
    for code in codes {
        let e = crate::storage::AppError::new(&code, "供应商配置已变化，请重试");
        let response = reply::internal(StatusCode::SERVICE_UNAVAILABLE, &e);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], code);
        let message = body["error"]["message"].as_str().unwrap();
        assert!(
            message.is_ascii() && !message.is_empty(),
            "{code}: {message}"
        );
    }
}

/// A gateway behind another reads the first one's errors by their words too.
#[test]
fn the_gateway_s_own_words_are_of_the_class_their_error_is() {
    for (status, code, basis) in [
        (400, "MODEL_NOT_ALLOWED", Some(ErrorBasis::ModelUnavailable)),
        (
            400,
            "RESOURCE_UNAVAILABLE",
            Some(ErrorBasis::InvalidRequest),
        ),
        (503, "PROVIDER", None),
        (503, "CONVERSATION_OWNERSHIP", None),
        (503, "NO_ELIGIBLE_PROVIDER", None),
    ] {
        let words = reply::words(code);
        let body =
            json!({"error": {"type": "vela_gateway", "code": code, "message": words.as_str()}});
        let (details, _) = super::failure_policy::http_with_rules(
            status,
            &Default::default(),
            body.to_string().as_bytes(),
            &[],
        );
        assert_eq!(details.error_basis, basis, "{code}");
    }
}
