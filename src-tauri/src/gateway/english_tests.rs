//! What the gateway tells an agent: English in every error it makes itself
//! and in every one it passes on, of the same class as what was said.
use super::{
    connector::BoxError,
    english::{self, foreign, sentence, Audience, Body, Filter},
    failure_policy,
    held_stream::Call,
    replay, reply,
    test_support::encoded,
    ClientId, Gateway,
};
use crate::events::{Details, ErrorBasis};
use bytes::Bytes;
use http_body_util::{BodyExt, StreamBody};
use hyper::{body::Frame, HeaderMap, Response, StatusCode};
use regex::Regex;
use serde_json::{json, Value};
use std::{io::Write, time::Duration};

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

/// The class an answer is of to whoever reads it.
fn class(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> Option<ErrorBasis> {
    let (details, _) = failure_policy::http_with_rules(status.as_u16(), headers, body, &[]);
    details.error_basis
}

#[tokio::test]
async fn each_class_is_told_in_words_that_are_read_as_it_wherever_they_are_said() {
    use ErrorBasis::*;
    for basis in [
        QuotaExhausted,
        Rpm,
        Rps,
        Tpm,
        InputTokens,
        OutputTokens,
        Concurrency,
        Acceleration,
        SpendingRate,
        UnknownRateLimit,
        Billing,
        Authentication,
        Permission,
        RequestTooLarge,
        InvalidRequest,
        SafetyRejection,
        ModelUnavailable,
        ServiceError,
        Capacity,
        UsageLimit,
    ] {
        assert!(sentence(Some(basis)).is_ascii());
        let details = Details {
            error_basis: Some(basis),
            message: Some("供应商返回了错误".into()),
            ..Default::default()
        };
        for call in [Call::Messages, Call::Responses, Call::Chat, Call::Gemini] {
            // Said again by its class alone, and under that class's status.
            for message in [None, Some(sentence(Some(basis)).to_owned())] {
                let details = Details {
                    message,
                    ..details.clone()
                };
                let response =
                    reply::refused(call, None, &details, false, None, Default::default());
                let (parts, body) = response.into_parts();
                let body = body.collect().await.unwrap().to_bytes();
                assert_eq!(
                    class(parts.status, &parts.headers, &body),
                    Some(basis),
                    "{call:?} {} {}",
                    parts.status,
                    String::from_utf8_lossy(&body)
                );
            }
        }
    }
}

/// `response` as `client` is told it.
async fn told(
    client: ClientId,
    path: &str,
    response: Response<Vec<u8>>,
) -> (StatusCode, HeaderMap, Bytes) {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::new(dir.path().to_path_buf()).unwrap();
    let response = english::told(&gateway, client, path, response.map(replay::full)).await;
    let (parts, body) = response.into_parts();
    let body = body.collect().await.unwrap().to_bytes();
    (parts.status, parts.headers, body)
}
/// The text with every character past ASCII as JSON escapes it.
fn escaped(text: &str) -> String {
    let unit = |unit: u16| {
        char::from_u32(unit.into())
            .filter(char::is_ascii)
            .map_or_else(|| format!("\\u{unit:04x}"), String::from)
    };
    text.encode_utf16().map(unit).collect()
}

const ENCODINGS: [&str; 5] = ["identity", "gzip", "br", "zstd", "deflate"];

#[tokio::test]
async fn an_error_in_chinese_is_told_in_english_whatever_its_shape_encoding_and_client() {
    use ErrorBasis::*;
    let nested = r#"{"error":{"message":"用户额度不足，剩余额度：＄0.00","type":"new_api_error","param":"","code":"insufficient_user_quota","detail":{"说明":"请充值"}}}"#;
    let quoted = r#"{"error":{"message":"{\"error\":{\"message\":\"无效的令牌\",\"type\":\"authentication_error\"}}","type":"upstream_error","code":401}}"#;
    let page = "<html><head><title>网关错误</title></head><body>服务暂时不可用</body></html>";
    let shapes = [
        (403, nested.to_owned()),
        (403, escaped(nested)),
        (401, quoted.to_owned()),
        (401, escaped(quoted)),
        (429, r#"{"error":"请求过于频繁，请稍后再试"}"#.to_owned()),
        (
            429,
            r#"{"code":429,"msg":"每分钟请求数超过限制","data":null}"#.to_owned(),
        ),
        (
            400,
            r#"{"errors":[{"message":"参数错误","field":"模型"}]}"#.to_owned(),
        ),
        (503, "当前分组上游负载已饱和，请稍后再试".to_owned()),
        (502, page.to_owned()),
    ];
    for (status, body) in shapes {
        for encoding in ENCODINGS {
            for (client, path) in [
                (ClientId::Codex, "/v1/responses"),
                (ClientId::Claude, "/v1/messages"),
                (ClientId::Agy, "/v1beta/models/fixture:generateContent"),
                (ClientId::Grok, "/v1/chat/completions"),
                (ClientId::Dsh, "/v1/chat/completions"),
                (ClientId::Pi, "/v1/messages"),
            ] {
                let response = Response::builder()
                    .status(status)
                    .header("content-type", "application/json; charset=utf-8")
                    .header("content-encoding", encoding)
                    .header("retry-after", "7")
                    .header("x-request-id", "fixture-request")
                    .header("x-reason", "余额不足".as_bytes())
                    .body(encoded(encoding, body.as_bytes()))
                    .unwrap();
                let was = class(response.status(), response.headers(), body.as_bytes());
                let (told_status, headers, told) = told(client, path, response).await;
                let said = std::str::from_utf8(&told).unwrap();
                assert!(!foreign(said) && !said.is_empty(), "{encoding}: {said}");
                assert_eq!(told_status.as_u16(), status, "{said}");
                assert_eq!(class(told_status, &headers, &told), was, "{body}: {said}");
                assert!(!headers.contains_key("content-encoding"));
                assert!(!headers.contains_key("x-reason"));
                assert_eq!(headers["retry-after"], "7");
                assert_eq!(headers["x-request-id"], "fixture-request");
                let (Ok(was), Ok(told)) = (
                    serde_json::from_str::<Value>(&body),
                    serde_json::from_str::<Value>(said),
                ) else {
                    assert_eq!(headers["content-type"], "text/plain; charset=utf-8");
                    continue;
                };
                // What is no text to read is what it was.
                for at in [
                    "/error/type",
                    "/error/code",
                    "/error/param",
                    "/code",
                    "/data",
                ] {
                    assert_eq!(told.pointer(at), was.pointer(at), "{said}");
                }
            }
        }
    }
    let response = Response::builder().status(403).body(nested.into()).unwrap();
    let (.., said) = told(ClientId::Claude, "/v1/messages", response).await;
    let said: Value = serde_json::from_slice(&said).unwrap();
    assert_eq!(said["error"]["message"], sentence(Some(Billing)));
}

#[tokio::test]
async fn an_error_in_the_latin_script_goes_as_it_came() {
    for body in [
        r#" { "error" : {"message":"Rate limit reached — it’s “over” \u2026 · café 🚫","number":9007199254740993} } "#,
        "upstream connect error or disconnect/reset before headers",
        "<html><body>502 Bad Gateway</body></html>",
        "",
    ] {
        for encoding in ENCODINGS {
            let raw = encoded(encoding, body.as_bytes());
            let response = Response::builder()
                .status(429)
                .header("content-type", "application/json")
                .header("content-encoding", encoding)
                .header("content-length", raw.len())
                .header("x-note", "café".as_bytes())
                .body(raw.clone())
                .unwrap();
            let had = response.headers().clone();
            let (status, headers, told) = told(ClientId::Claude, "/v1/messages", response).await;
            assert_eq!((status.as_u16(), headers), (429, had));
            assert_eq!(told, raw);
        }
    }
    // Nothing is told of a body that cannot be read but what it is.
    let response = Response::builder()
        .status(429)
        .header("content-encoding", "gzip")
        .body(b"not gzip".to_vec())
        .unwrap();
    let (status, headers, told) = told(ClientId::Claude, "/v1/messages", response).await;
    assert_eq!(status, 429);
    assert!(!headers.contains_key("content-encoding"));
    assert_eq!(told, sentence(Some(ErrorBasis::UnknownRateLimit)));
}

/// A long error goes as it came too, once it was looked through to its end:
/// what is compressed small may be long, and say the most of it last.
#[tokio::test]
async fn a_long_error_is_looked_through_to_its_end() {
    let words = "fixture words ".repeat((9 << 20) / 14);
    for encoding in ENCODINGS {
        for end in ["", "余额不足", r"\u4f59\u989d\u4e0d\u8db3"] {
            let body = format!(r#"{{"error":{{"message":"{words}{end}","code":"fixture"}}}}"#);
            let raw = encoded(encoding, body.as_bytes());
            let response = Response::builder()
                .status(429)
                .header("content-type", "application/json")
                .header("content-encoding", encoding)
                .header("retry-after", "7")
                .body(raw.clone())
                .unwrap();
            let had = response.headers().clone();
            let (status, headers, said) = told(ClientId::Codex, "/v1/responses", response).await;
            assert_eq!(status, 429);
            assert_eq!(headers["retry-after"], "7");
            if end.is_empty() {
                assert_eq!(headers, had);
                assert!(said == raw, "{encoding}: {} bytes", said.len());
            } else {
                assert!(
                    said == sentence(Some(ErrorBasis::UnknownRateLimit)),
                    "{encoding}: {} bytes",
                    said.len()
                );
            }
        }
    }
}

/// An overflow is told as each client's own service says one: at that the
/// client compacts the conversation, and not at another status or code.
#[tokio::test]
async fn a_conversation_too_long_is_told_in_the_words_each_client_compacts_at() {
    let said = |message: &str, code: &str| json!({"error": {"message": message, "type": "upstream_error", "code": code}});
    let long = [
        (413, said("上下文长度超限，请缩短输入", "bad_response")),
        (400, said("输入过长", "context_length_exceeded")),
        (
            502,
            said("maximum context length is 200000 tokens（请求被拒绝）", ""),
        ),
    ];
    for (status_was, body) in &long {
        for (client, path, at, words) in [
            (
                ClientId::Codex,
                "/v1/responses",
                "/error/code",
                "context_length_exceeded",
            ),
            (
                ClientId::Claude,
                "/v1/messages",
                "/error/message",
                "prompt is too long",
            ),
            (
                ClientId::Grok,
                "/v1/chat/completions",
                "/error/message",
                "maximum context length",
            ),
            (
                ClientId::Dsh,
                "/v1/chat/completions",
                "/error/message",
                "reduce the length of the messages",
            ),
            (
                ClientId::Agy,
                "/v1beta/models/fixture:generateContent",
                "/error/message",
                "input token count exceeds the maximum",
            ),
            (
                ClientId::Pi,
                "/v1/messages",
                "/error/message",
                "prompt is too long",
            ),
        ] {
            let response = Response::builder()
                .status(*status_was)
                .header("retry-after", "30")
                .body(body.to_string().into())
                .unwrap();
            let (status, headers, told) = told(client, path, response).await;
            let told: Value = serde_json::from_slice(&told).unwrap();
            assert_eq!(status, 400, "{told}");
            // The wait was another status's.
            assert_eq!(headers.contains_key("retry-after"), *status_was == 400);
            let found = told.pointer(at).unwrap().as_str().unwrap();
            assert!(found.contains(words), "{told}");
            if client == ClientId::Claude {
                assert!(found.starts_with(words), "{told}");
                assert_eq!(told["error"]["type"], "invalid_request_error");
            }
            assert!(!foreign(&told.to_string()), "{told}");
        }
    }
    // Said in English it is changed only for a client that would miss it.
    let english = said(
        "This model's maximum context length is 200000 tokens.",
        "context_length_exceeded",
    );
    for (client, path, status, kept) in [
        (ClientId::Codex, "/v1/responses", 400, true),
        (ClientId::Codex, "/v1/responses", 413, false),
        (ClientId::Claude, "/v1/messages", 413, true),
        (ClientId::Claude, "/v1/messages", 500, false),
        (ClientId::Grok, "/v1/chat/completions", 413, true),
    ] {
        let response = Response::builder()
            .status(status)
            .body(english.to_string().into())
            .unwrap();
        let (told_status, _, told) = told(client, path, response).await;
        if kept {
            assert_eq!(told_status, status);
            assert_eq!(told, english.to_string());
        } else {
            assert_eq!(told_status, 400);
            let told: Value = serde_json::from_slice(&told).unwrap();
            assert_eq!(told["error"]["message"], english["error"]["message"]);
        }
    }
    // A body or an answer too long is no conversation to compact.
    for body in [
        said("请求体过大", "request_too_large"),
        said("max_tokens 超出模型输出上限", "invalid_request"),
        said("单个文件超过大小限制", ""),
    ] {
        for (client, path) in [
            (ClientId::Codex, "/v1/responses"),
            (ClientId::Claude, "/v1/messages"),
        ] {
            let response = Response::builder()
                .status(413)
                .body(body.to_string().into())
                .unwrap();
            let (status, _, told) = told(client, path, response).await;
            let told = String::from_utf8(told.to_vec()).unwrap();
            assert_eq!(status, 413, "{told}");
            assert!(
                !told.contains("context") && !told.contains("too long"),
                "{told}"
            );
        }
    }
}

/// The stream `body` as `client` is told it where it comes `size` bytes at a
/// time.
fn streamed(client: ClientId, path: &str, encoding: &str, body: &[u8], size: usize) -> String {
    let audience = Audience::new(client, path, Vec::new().into());
    let mut filter = Filter::new(audience, encoding, Body::Events).unwrap();
    let mut told = Vec::new();
    for piece in body.chunks(size) {
        told.extend(filter.feed(Bytes::copy_from_slice(piece)).unwrap());
    }
    told.extend(filter.rest());
    String::from_utf8(told).unwrap()
}

#[test]
fn an_error_within_a_stream_is_told_in_english_and_the_rest_goes_as_it_came() {
    let anthropic = concat!(
        ": 说明\n\n",
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"fixture\"}}\n\n",
        "event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"\\\"error\\\": 余额不足\"}}\r\n\r\n",
    );
    let error = "event: error\nid: 9\ndata: {\"type\":\"error\",\ndata:  \"error\":{\"type\":\"overloaded_error\",\"message\":\"服务器繁忙，请稍后重试\"}}\n\n";
    let responses = concat!(
        "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call_output\",\"output\":\"错误：failed\",\"status\":\"failed\"}}\n\n",
        "data: {\"type\":\"response.failed\",\"response\":{\"id\":\"fixture\",\"status\":\"failed\",\"error\":{\"code\":\"server_error\",\"message\":\"上游服务异常\"},\"instructions\":\"说中文\",\"usage\":null}}\n\n",
    );
    let chat = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"你好 error\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"\\u4f59\\u989d\\u4e0d\\u8db3\",\"type\":\"billing\",\"code\":\"x\"}}\n\n",
        "data: [DONE]\n\n",
    );
    for encoding in ENCODINGS {
        for size in [1, 3, 64, 1 << 20] {
            let told = |client, path, body: &str| {
                streamed(
                    client,
                    path,
                    encoding,
                    &encoded(encoding, body.as_bytes()),
                    size,
                )
            };
            let said = told(
                ClientId::Claude,
                "/v1/messages",
                &format!("{anthropic}{error}{anthropic}"),
            );
            let rest = said.strip_prefix(anthropic).unwrap();
            let rest = rest.strip_suffix(anthropic).unwrap();
            assert_eq!(
                rest,
                "event: error\nid: 9\ndata: {\"error\":{\"message\":\"The provider is overloaded.\",\"type\":\"overloaded_error\"},\"type\":\"error\"}\n\n"
            );
            let said = told(ClientId::Codex, "/v1/responses", responses);
            let (kept, failed) = said.split_once("\n\n").unwrap();
            assert!(responses.starts_with(kept));
            let failed: Value =
                serde_json::from_str(failed.trim_end().strip_prefix("data: ").unwrap()).unwrap();
            assert_eq!(failed["response"]["error"]["code"], "server_error");
            assert!(!foreign(&failed["response"]["error"].to_string()));
            assert_eq!(failed["response"]["instructions"], "说中文");
            let said = told(ClientId::Grok, "/v1/chat/completions", chat);
            assert!(said.contains(sentence(Some(ErrorBasis::Billing))), "{said}");
            assert!(said
                .starts_with("data: {\"choices\":[{\"delta\":{\"content\":\"你好 error\"}}]}\n\n"));
            assert!(said.ends_with("}}\n\ndata: [DONE]\n\n"), "{said}");
            // A stream with no error in it but in what the model wrote.
            assert_eq!(told(ClientId::Claude, "/v1/messages", anthropic), anthropic);
        }
    }
}

/// The class the gateway's own reading of a stream has its error of.
fn heard(stream: &str) -> Option<ErrorBasis> {
    let mut protocol = super::protocol::Protocol::new(true);
    protocol.response(200, true, "identity");
    protocol.feed(stream.as_bytes());
    protocol.finish(Some(200), crate::errors::code::OK);
    protocol.observation.error.error_basis
}
/// An event may say by its name alone that what it holds is an error, which
/// is how the gateway reads it itself.
#[test]
fn an_error_that_only_its_event_names_is_told_in_english() {
    let billing = sentence(Some(ErrorBasis::Billing));
    let fault = sentence(Some(ErrorBasis::ServiceError));
    let busy = sentence(Some(ErrorBasis::Capacity));
    let message = |words: &str| json!({ "message": words }).to_string();
    let within = |words: &str| {
        json!({"response": {"id": "fixture", "instructions": "说中文", "message": words}})
            .to_string()
    };
    // A type of its own that says nothing of an error.
    let typed = |words: &str| json!({"type": "fixture", "message": words}).to_string();
    for (name, said, told) in [
        ("error", message("余额不足"), message(billing)),
        (" error ", message("余额不足"), message(billing)),
        ("response.failed", message("余额不足"), message(billing)),
        ("response.failed", within("余额不足"), within(billing)),
        ("overloaded_error", message("出错了"), message(busy)),
        ("error", typed("余额不足"), typed(billing)),
        ("error", "出错了".into(), fault.into()),
        ("response.failed", "余额不足".into(), billing.into()),
        ("error", "\"余额不足\"".into(), format!("\"{billing}\"")),
    ] {
        let event = |data: &str| format!("event: {name}\nid: 9\ndata: {data}\n\n");
        let (was, expected) = (event(&said), event(&told));
        for size in [1, 7, 1 << 20] {
            let said = streamed(ClientId::Codex, "/v1/responses", "", was.as_bytes(), size);
            assert_eq!(said, expected);
        }
        assert_eq!(heard(&was), heard(&expected), "{was}");
    }
    let long = "event: error\ndata: {\"message\":\"上下文长度超限\"}\n\n";
    let said = streamed(ClientId::Claude, "/v1/messages", "", long.as_bytes(), 16);
    assert!(said.contains("prompt is too long"), "{said}");
    for event in [
        "event: message\ndata: {\"message\":\"你好\"}\n\n",
        "event: response.output_text.delta\ndata: {\"delta\":\"event: error 余额不足\"}\n\n",
        "event: response.completed\ndata: 你好\n\n",
        "event: error\ndata: {\"message\":\"insufficient balance\"}\n\n",
        "event: error\ndata: insufficient balance:\ndata: prompt is too long\n\n",
    ] {
        let said = streamed(ClientId::Codex, "/v1/responses", "", event.as_bytes(), 16);
        assert_eq!(said, event);
    }
}

/// Whatever an error calls what it says, but for what it may repeat of the
/// request and the answer.
#[test]
fn an_error_says_nothing_in_another_script_under_any_name() {
    let billing = sentence(Some(ErrorBasis::Billing));
    let error = |words: &str| {
        json!({
            "type": "error", "error_msg": words, "tip": {"zh": [words]}, "a/b~c": words,
            "model": "中文模型", "message": words
        })
    };
    let failed = |words: &str| {
        json!({
            "type": "response.failed", "message": words,
            "response": {"status": "failed", "instructions": "说中文", "user": "用户", "message": words}
        })
    };
    let partial = |words: &str| json!({"success": false, "output": "你好", "message": words});
    for (said, told) in [
        (error("余额不足"), error(billing)),
        (failed("余额不足"), failed(billing)),
        (partial("余额不足"), partial(billing)),
    ] {
        let event = |data: &Value| format!("data: {data}\n\n");
        let was = event(&said);
        let said = streamed(ClientId::Codex, "/v1/responses", "", was.as_bytes(), 16);
        assert_eq!(said, event(&told));
    }
}

#[test]
fn what_a_stream_ends_in_is_told_or_left_out_where_it_was_cut() {
    let told = |body: &str, size| {
        streamed(
            ClientId::Claude,
            "/v1/messages",
            "identity",
            body.as_bytes(),
            size,
        )
    };
    for size in [1, 7, 1 << 20] {
        // No blank line, and no event at all but an error put in its place.
        for body in [
            "event: error\ndata: {\"error\":{\"message\":\"余额不足\"}}",
            "data: {\"type\":\"ping\"}\n\n{\"error\":{\"message\":\"余额不足\"}}",
            "event: error\ndata: 余额不足\n\n",
        ] {
            let said = told(body, size);
            assert!(said.contains(sentence(Some(ErrorBasis::Billing))), "{said}");
            assert!(!foreign(&said), "{said}");
        }
        // Cut off, an error is left out, and an answer goes as it came.
        assert_eq!(told("data: {\"error\":{\"message\":\"无效", size), "");
        let cut = "data: {\"delta\":{\"text\":\"未完";
        assert_eq!(told(cut, size), cut);
    }
}

/// An event is let go as soon as it is whole, and none waits for the next.
#[test]
fn an_event_is_let_go_once_it_is_whole() {
    let audience = Audience::new(ClientId::Codex, "/v1/responses", Vec::new().into());
    let mut filter = Filter::new(audience, "", Body::Events).unwrap();
    let mut feed = |bytes: &'static str| filter.feed(Bytes::from_static(bytes.as_bytes())).unwrap();
    assert_eq!(feed("data: {\"a\":1}\n"), "");
    assert_eq!(feed("\ndata: {\"b\""), "data: {\"a\":1}\n\n");
    assert_eq!(feed(":2}\n\n"), "data: {\"b\":2}\n\n");
    assert_eq!(feed(": keepalive\n"), ": keepalive\n");
    assert_eq!(feed("\n"), "\n");
}

/// Within a stream only the error can say what the client compacts at.
#[test]
fn a_conversation_too_long_is_told_within_a_stream_too() {
    let data = |error: Value| format!("data: {}\n\n", json!({"type": "error", "error": error}));
    let long = json!({"message": "上下文长度超限", "type": "upstream_error", "code": ""});
    for (client, path, at, words) in [
        (
            ClientId::Codex,
            "/v1/responses",
            "/error/code",
            "context_length_exceeded",
        ),
        (
            ClientId::Claude,
            "/v1/messages",
            "/error/message",
            "prompt is too long",
        ),
        (
            ClientId::Grok,
            "/v1/chat/completions",
            "/error/message",
            "maximum context length",
        ),
        (
            ClientId::Agy,
            "/v1beta/models/fixture:streamGenerateContent",
            "/error/message",
            "input token count exceeds the maximum",
        ),
    ] {
        let said = streamed(client, path, "", data(long.clone()).as_bytes(), 16);
        let said: Value = serde_json::from_str(said.strip_prefix("data: ").unwrap()).unwrap();
        assert!(
            said.pointer(at).unwrap().as_str().unwrap().contains(words),
            "{said}"
        );
        assert!(!foreign(&said.to_string()));
    }
    // Codex knows it in English by its code alone.
    let english = json!({"message": "prompt is too long: 9 tokens > 8 maximum", "type": "invalid_request_error"});
    let said = streamed(
        ClientId::Codex,
        "/v1/responses",
        "",
        data(english.clone()).as_bytes(),
        16,
    );
    assert!(
        said.contains(r#""code":"context_length_exceeded""#),
        "{said}"
    );
    assert!(said.contains("9 tokens > 8 maximum"), "{said}");
    let said = streamed(
        ClientId::Claude,
        "/v1/messages",
        "",
        data(english.clone()).as_bytes(),
        16,
    );
    assert_eq!(said, data(english));
}

#[test]
fn a_socket_is_told_its_errors_in_english_and_nothing_else_is_touched() {
    let audience = Audience::new(ClientId::Codex, "/v1/responses", Vec::new().into());
    let told = |frame: &str| {
        audience
            .message(frame.as_bytes())
            .map(|told| String::from_utf8(told).unwrap())
    };
    let said: Value = serde_json::from_str(
        &told(r#"{"type":"error","status":429,"error":{"type":"usage_limit_reached","message":"已达到使用上限","resets_at":1893456000},"headers":{"x-fixture":"1"}}"#).unwrap(),
    )
    .unwrap();
    assert_eq!(said["status"], 429);
    assert_eq!(said["error"]["type"], "usage_limit_reached");
    assert_eq!(said["error"]["resets_at"], 1893456000);
    assert_eq!(said["headers"]["x-fixture"], "1");
    assert!(!foreign(&said.to_string()), "{said}");
    // What refused the handshake is quoted as it answered.
    for refusal in ["服务不可用", r#"{"message":"无效的令牌"}"#] {
        let said = told(refusal).unwrap();
        assert!(!foreign(&said) && !said.is_empty(), "{said}");
    }
    for frame in [
        r#"{"type":"response.output_text.delta","delta":"错误 \"error\""}"#,
        r#"{"type":"response.completed","response":{"error":null,"output":[{"text":"你好"}]}}"#,
        r#"{"type":"error","error":{"type":"server_error","message":"overloaded"}}"#,
    ] {
        assert_eq!(told(frame), None);
    }
    assert_eq!(audience.reason("limit reached"), None);
    for reason in ["余额不足", "账号已被禁用，请联系管理员", "未知"] {
        let said = audience.reason(reason).unwrap();
        assert!(!foreign(&said) && said.len() <= 123, "{said}");
    }
}

/// An upstream that says its errors in Chinese: at once where it is asked
/// `refuse`, and else once the model has begun to write.
pub(super) async fn chinese_upstream() -> u16 {
    super::test_support::loopback::serve(|request| async move {
        let path = request.uri().path().to_owned();
        let asked = request.into_body().collect().await.unwrap().to_bytes();
        if String::from_utf8_lossy(&asked).contains("refuse") {
            let error = json!({"code": "bad_request", "type": "invalid_request_error", "message": "请求参数错误：缺少必填字段"});
            let body = json!({ "error": error }).to_string();
            return Response::builder()
                .status(400)
                .header("content-type", "application/json")
                .header("content-encoding", "gzip")
                .body(replay::full(encoded("gzip", body.as_bytes())))
                .unwrap();
        }
        let events = if path.ends_with("/responses") {
            [
                json!({"type": "response.created", "response": {"id": "fixture"}}),
                json!({"type": "response.output_text.delta", "delta": "你好"}),
                json!({"type": "response.failed", "response": {"id": "fixture", "status": "failed", "error": {"code": "server_error", "message": "上游服务异常"}}}),
            ]
        } else if path.ends_with("/messages") {
            [
                json!({"type": "message_start", "message": {"id": "fixture", "usage": {"input_tokens": 1, "output_tokens": 1}}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "你好"}}),
                json!({"type": "error", "error": {"type": "api_error", "message": "上游服务异常"}}),
            ]
        } else if path.contains(':') {
            let part = |text: &str| json!({"candidates": [{"content": {"parts": [{"text": text}]}}]});
            [
                part("fixture"),
                part("你好"),
                json!({"error": {"code": 500, "status": "INTERNAL", "message": "上游服务异常"}}),
            ]
        } else {
            let delta = |text: &str| json!({"id": "fixture", "choices": [{"index": 0, "delta": {"content": text}}]});
            [
                delta("fixture"),
                delta("你好"),
                json!({"error": {"type": "server_error", "message": "上游服务异常"}}),
            ]
        };
        // Compressed as one stream and sent an event at a time.
        let mut encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut pieces = Vec::new();
        for event in &events {
            if let Some(name) = event["type"].as_str() {
                writeln!(encoder, "event: {name}").unwrap();
            }
            write!(encoder, "data: {event}\n\n").unwrap();
            encoder.flush().unwrap();
            pieces.push(std::mem::take(encoder.get_mut()));
        }
        pieces.push(encoder.finish().unwrap());
        let body = async_stream::stream! {
            for piece in pieces {
                yield Ok::<_, BoxError>(Frame::data(Bytes::from(piece)));
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        Response::builder()
            .header("content-type", "text/event-stream")
            .header("content-encoding", "gzip")
            .body(StreamBody::new(body).boxed_unsync())
            .unwrap()
    })
    .await
}
/// Asks at `path` for both kinds of error of `chinese_upstream`: each is told
/// in English, what the model wrote stays, and the log has the words as they
/// came.
pub(super) async fn is_told_in_english(gateway: &Gateway, path: &str, ask: impl Fn(&str) -> Value) {
    let events = tempfile::tempdir().unwrap();
    let events = crate::events::Service::new(events.path());
    gateway.set_diagnostics(events.clone());
    let send = |prompt: &str| {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .post(format!(
                "http://127.0.0.1:{}{path}",
                gateway.view().listener.port
            ))
            .bearer_auth(gateway.0.inner.lock().store.local_token.clone())
            .json(&ask(prompt))
            .send()
    };
    let refused = send("refuse").await.unwrap();
    assert_eq!(refused.status(), 400);
    assert!(!refused.headers().contains_key("content-encoding"));
    let refused: Value = serde_json::from_str(&refused.text().await.unwrap()).unwrap();
    assert_eq!(refused["error"]["code"], "bad_request");
    assert_eq!(
        refused["error"]["message"],
        sentence(Some(ErrorBasis::InvalidRequest))
    );
    let broken = send("break").await.unwrap();
    assert_eq!(broken.status(), 200);
    assert!(!broken.headers().contains_key("content-encoding"));
    let broken = broken.text().await.unwrap();
    assert!(broken.contains("你好"), "{broken}");
    let (_, error) = broken.rsplit_once("data: ").unwrap();
    assert!(!foreign(error) && error.contains("error"), "{broken}");
    super::test_support::until(|| {
        let kept: Vec<_> = events
            .query(Default::default())
            .items
            .into_iter()
            .filter_map(|record| record.details.message.clone())
            .collect();
        ["请求参数错误", "上游服务异常"]
            .iter()
            .all(|words| kept.iter().any(|kept| kept.contains(words)))
    })
    .await;
}

/// Whatever ends a turn on a socket, it is said in English: `next_frame`
/// fails for a frame or a reason that is not.
#[tokio::test]
async fn an_upstream_s_chinese_errors_reach_codex_in_english_on_its_socket() {
    use super::test_support::loopback;
    use futures_util::{SinkExt, StreamExt};
    let delta = json!({"type": "response.output_text.delta", "delta": "你好"}).to_string();
    let failed = json!({"type": "response.failed", "response": {"id": "fixture-response", "status": "failed", "error": {"code": "server_error", "message": "上游服务异常"}}});
    let refused = json!({"type": "error", "status": 400, "error": {"code": "bad_request", "type": "invalid_request_error", "message": "请求参数错误"}});
    let close = |reason: &str| yawc::Frame::close(1008.into(), reason);
    for (frames, code) in [
        (
            vec![
                yawc::Frame::text(loopback::CREATED),
                yawc::Frame::text(delta.clone()),
                yawc::Frame::text(failed.to_string()),
            ],
            Some("server_error"),
        ),
        (
            vec![yawc::Frame::text(refused.to_string())],
            Some("bad_request"),
        ),
        (
            vec![
                yawc::Frame::text(loopback::CREATED),
                yawc::Frame::text(delta.clone()),
                close("账号已被禁用，请联系管理员"),
            ],
            None,
        ),
        (vec![close("余额不足")], None),
        // No socket at all: the handshake is refused.
        (Vec::new(), None),
    ] {
        let refuses = frames.is_empty();
        let frames = std::sync::Arc::new(frames);
        let upstream = loopback::server(move |mut request| {
            let frames = frames.clone();
            async move {
                if refuses || request.headers().get("upgrade").is_none() {
                    let _ = request.into_body().collect().await;
                    let body = r#"{"error":{"message":"该令牌无权访问此模型","code":"","type":"new_api_error"}}"#;
                    return loopback::json_response(StatusCode::FORBIDDEN, body, None);
                }
                let (response, upgrade) = yawc::WebSocket::upgrade_with_options(
                    &mut request,
                    yawc::Options::default().with_balanced_compression(),
                )
                .unwrap();
                tokio::spawn(async move {
                    let mut socket = upgrade.await.unwrap();
                    while let Some(frame) = socket.next().await {
                        if frame.opcode() == yawc::OpCode::Text {
                            for frame in frames.iter() {
                                let _ = socket.send(frame.clone()).await;
                            }
                        }
                    }
                });
                response.map(|_| replay::empty())
            }
        })
        .await;
        let (dir, gateway) =
            loopback::fixture(vec![format!("http://127.0.0.1:{}/v1", upstream.port)]).await;
        let mut settings = gateway.view().settings;
        settings.max_retries = 0;
        loopback::update(&gateway, &dir, super::Edit::Settings { settings });
        loopback::start(&gateway, &dir).await;
        let mut client = loopback::ws_client(&gateway, "fixture-chinese").await;
        client
            .send(yawc::Frame::text(loopback::CREATE))
            .await
            .unwrap();
        loop {
            let frame = loopback::next_frame(&mut client).await;
            if frame.opcode() == yawc::OpCode::Close {
                assert_eq!(code, None, "{:?}", frame.close_reason());
                break;
            }
            let Ok(event) = serde_json::from_slice::<Value>(frame.payload()) else {
                continue;
            };
            let error = event
                .pointer("/response/error")
                .or(event.get("error"))
                .filter(|error| !error.is_null());
            if let Some(error) = error {
                assert!(!error["message"].as_str().unwrap().is_empty());
                if let Some(code) = code {
                    assert_eq!(error["code"], code);
                }
                break;
            }
            if event["type"] == "response.output_text.delta" {
                assert_eq!(event["delta"], "你好");
            }
        }
        drop(client);
        gateway.stop().await.unwrap();
        upstream.stop().await;
    }
}

/// When a limit is over is not when to ask again: Codex tells its user the
/// one, and a refusal inside an answer sent as a success says both.
#[tokio::test]
async fn a_limit_inside_a_success_is_told_with_the_time_the_provider_resets_it() {
    use super::test_support::{form, loopback};
    let resets = crate::storage::now_secs() + 60;
    for (named, again, told) in [
        (json!({"resets_at": resets}), "300", Some(resets)),
        (json!({"retry_after": u64::MAX}), "300", None),
    ] {
        let mut error = json!({"type": "usage_limit_reached", "message": "已达到使用上限"});
        error
            .as_object_mut()
            .unwrap()
            .extend(named.as_object().unwrap().clone());
        let upstream = loopback::serve(move |_| {
            let body = json!({ "error": error }).to_string();
            async move {
                Response::builder()
                    .header("content-type", "application/json")
                    .header("retry-after", again)
                    .body(replay::full(body))
                    .unwrap()
            }
        })
        .await;
        let (dir, gateway) =
            loopback::fixture(vec![format!("http://127.0.0.1:{upstream}/v1")]).await;
        // Asked for whole answers, the gateway does not wait the limit out.
        let provider = gateway.view().providers[0].clone();
        let whole = json!({"id": provider.id, "baseUrl": provider.base_url, "token": "", "bufferCompleteResponse": true});
        loopback::update(&gateway, &dir, form(whole));
        let mut settings = gateway.view().settings;
        settings.max_retries = 0;
        loopback::update(&gateway, &dir, super::Edit::Settings { settings });
        loopback::start(&gateway, &dir).await;
        let request = json!({"model": "fixture-model", "input": "fixture"});
        let response = loopback::request(&gateway, "fixture-limit", request.to_string()).await;
        assert_eq!(response.status(), 429);
        let wait = response.headers()["retry-after"].clone();
        let said = loopback::response_value(response).await;
        assert_eq!(said["error"]["type"], "usage_limit_reached", "{said}");
        assert_eq!(said["error"]["resets_at"].as_u64(), told, "{said}");
        assert_eq!(wait == "300", told.is_some(), "{wait:?}");
        gateway.stop().await.unwrap();
    }
}

/// A part of a second is told as a whole one: a client is not to ask again
/// before the provider would have it.
#[test]
fn a_wait_is_told_in_whole_seconds_that_do_not_fall_short_of_it() {
    let details = Details {
        error_basis: Some(ErrorBasis::Rpm),
        ..Default::default()
    };
    for (wait, told) in [(1250, "2"), (2000, "2"), (0, "1")] {
        let again = reply::Again {
            wait: Some(Duration::from_millis(wait)),
            ..Default::default()
        };
        let response = reply::refused(Call::Responses, None, &details, false, None, again);
        assert_eq!(response.headers()["retry-after"], told);
    }
}

#[test]
fn a_model_is_listed_by_its_id_where_it_is_named_in_chinese() {
    let mut listed = json!({
        "data": [
            {"id": "fixture-a", "name": "通用模型", "description": "支持图片", "owned_by": "中转站"},
            {"id": "fixture-b", "display_name": "Fixture B", "description": "It’s fast"},
        ],
        "models": [
            {"name": "models/fixture-c", "displayName": "向量模型", "description": "文本向量"},
        ],
    });
    english::models(&mut listed);
    assert_eq!(
        listed,
        json!({
            "data": [
                {"id": "fixture-a", "name": "fixture-a", "description": "fixture-a", "owned_by": "中转站"},
                {"id": "fixture-b", "display_name": "Fixture B", "description": "It’s fast"},
            ],
            "models": [
                {"name": "models/fixture-c", "displayName": "fixture-c", "description": "fixture-c"},
            ],
        })
    );
}

/// An id is what the model is asked for by, in whatever script: it stays, and
/// a name in another script gives way to it even so.
#[test]
fn a_model_whose_id_is_chinese_keeps_it_and_is_shown_by_it() {
    let mut listed = json!({
        "data": [
            {"id": "中文模型", "display_name": "中文模型", "details": {"name": "通用系列"}},
            {"id": "fixture-a", "details": {"name": "通用系列"}},
        ],
        "models": [
            {"slug": "中文模型", "display_name": "通用模型", "description": "支持图片"},
            {"name": "models/中文模型", "displayName": "通用模型"},
        ],
    });
    english::models(&mut listed);
    assert_eq!(
        listed,
        json!({
            "data": [
                {"id": "中文模型", "display_name": "中文模型", "details": {"name": "中文模型"}},
                {"id": "fixture-a", "details": {"name": "fixture-a"}},
            ],
            "models": [
                {"slug": "中文模型", "display_name": "中文模型", "description": "中文模型"},
                {"name": "models/中文模型", "displayName": "中文模型"},
            ],
        })
    );
}

/// With no list of its own the gateway passes a provider's on.
#[tokio::test]
async fn a_provider_s_own_list_of_models_is_passed_on_with_ids_for_chinese_names() {
    use super::test_support::loopback;
    const ENGLISH: &str = r#" {"data":[ {"id":"fixture-a","name":"Fixture A"} ]} "#;
    let upstream = loopback::serve(|request| async move {
        let body = if request.uri().query() == Some("chinese") {
            r#"{"data":[{"id":"fixture-a","name":"通用模型"}]}"#
        } else {
            ENGLISH
        };
        Response::builder()
            .header("content-type", "application/json")
            .header("content-encoding", "gzip")
            .body(replay::full(encoded("gzip", body.as_bytes())))
            .unwrap()
    })
    .await;
    let (dir, gateway) = loopback::fixture(vec![format!("http://127.0.0.1:{upstream}/v1")]).await;
    loopback::start(&gateway, &dir).await;
    let token = gateway.0.inner.lock().store.local_token.clone();
    let list = async |query: &str| {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .get(format!(
                "http://127.0.0.1:{}/v1/models?{query}",
                gateway.view().listener.port
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    };
    assert_eq!(
        list("chinese").await,
        r#"{"data":[{"id":"fixture-a","name":"fixture-a"}]}"#
    );
    assert_eq!(list("english").await, ENGLISH);
    gateway.stop().await.unwrap();
}
