use super::{types::TestError, Target};
use crate::events::ErrorBasis;
use serde_json::Value;
use std::{error::Error, sync::LazyLock};

pub(super) const ERROR_LIMIT: usize = 128 * 1024;
pub(super) const CLIENT_RESTRICTED: &str = "上游限制客户端身份";

fn cap_utf8(text: &mut String, limit: usize) -> bool {
    if text.len() <= limit {
        return false;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    true
}

pub(super) fn is_client_restricted(text: &str) -> bool {
    text.to_ascii_lowercase()
        .contains("this account only allows codex official clients")
}

/// What the gateway would tell an upstream's error as.
pub(super) fn basis(status: Option<u16>, text: &str) -> Option<ErrorBasis> {
    crate::gateway::external_details(status, "", text).0
}

/// What an upstream answered; only what it refused is told as an error of some
/// kind, not a reply that could not be read.
pub(super) fn body(status: Option<u16>, text: &str, mut truncated: bool) -> TestError {
    let mut body = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| text.to_owned());
    if cap_utf8(&mut body, ERROR_LIMIT) {
        truncated = true;
    }
    TestError {
        http_status: status,
        error_basis: status
            .filter(|status| *status >= 400)
            .and_then(|status| basis(Some(status), text)),
        message: if is_client_restricted(text) {
            status.map_or_else(
                || CLIENT_RESTRICTED.into(),
                |status| format!("{CLIENT_RESTRICTED}（HTTP {status}）"),
            )
        } else {
            status.map_or_else(
                || "上游返回测试错误".into(),
                |status| format!("上游返回 HTTP {status}"),
            )
        },
        body,
        truncated,
    }
}
pub(super) fn network(error: reqwest::Error) -> TestError {
    let error = error.without_url();
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    TestError {
        message,
        ..Default::default()
    }
}
pub(super) fn redact(mut detail: TestError, target: &Target) -> TestError {
    fn fields(value: &mut Value) {
        match value {
            Value::Object(object) => {
                for (key, value) in object {
                    if matches!(
                        key.to_ascii_lowercase().replace('-', "_").as_str(),
                        "authorization"
                            | "api_key"
                            | "apikey"
                            | "x_api_key"
                            | "token"
                            | "access_token"
                            | "refresh_token"
                            | "cookie"
                            | "set_cookie"
                            | "password"
                            | "secret"
                            | "x_codex_installation_id"
                    ) {
                        *value = Value::String("[已隐藏]".into());
                    } else {
                        fields(value);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(fields),
            _ => (),
        }
    }
    static BEARER: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)Bearer\s+[A-Za-z0-9._~+/-]+=*").unwrap());
    detail.message = BEARER
        .replace_all(&target.redact(&detail.message), "Bearer [已隐藏]")
        .into_owned();
    detail.body = target.redact(&detail.body);
    if let Ok(mut value) = serde_json::from_str::<Value>(&detail.body) {
        fields(&mut value);
        detail.body = serde_json::to_string_pretty(&value).unwrap_or(detail.body);
    }
    detail.body = BEARER
        .replace_all(&detail.body, "Bearer [已隐藏]")
        .into_owned();
    if cap_utf8(&mut detail.body, ERROR_LIMIT) {
        detail.truncated = true;
    }
    detail
}
pub(super) async fn response(mut response: reqwest::Response) -> TestError {
    let status = response.status().as_u16();
    let mut bytes = vec![];
    let mut truncated = false;
    let mut read_error = None;
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let room = ERROR_LIMIT - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
                if chunk.len() > room {
                    truncated = true;
                    break;
                }
            }
            Ok(None) => break,
            Err(error) => {
                read_error = Some(network(error).message);
                break;
            }
        }
    }
    let mut detail = body(Some(status), &String::from_utf8_lossy(&bytes), truncated);
    if let Some(error) = read_error {
        detail.message.push('；');
        detail
            .message
            .push_str(&format!("读取错误响应中断：{error}"));
        detail.truncated = true;
    }
    detail
}
