//! Shared native protocol/authentication without request body conversion.
use crate::{
    errors::code,
    storage::{AppError, Result},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
fn error(message: &str) -> AppError {
    AppError::new(code::PROVIDER, message)
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    #[default]
    Responses,
    ChatCompletions,
    Messages,
    GeminiNative,
}
impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletions => "chat_completions",
            Self::Messages => "messages",
            Self::GeminiNative => "gemini_native",
        }
    }
    pub fn accepts(self, path: &str) -> bool {
        if self == Self::GeminiNative {
            return super::gemini::accepts(path);
        }
        let path = path.strip_prefix("/v1").unwrap_or(path);
        (match self {
            Self::Responses => path == "/responses" || path.starts_with("/responses/"),
            Self::ChatCompletions => path == "/chat/completions",
            Self::Messages => path == "/messages" || path == "/messages/count_tokens",
            Self::GeminiNative => false,
        }) || path == "/models"
            || path.starts_with("/models/")
    }
    /// Whether a request of pi's at `path` is this protocol's. pi speaks to
    /// one gateway in all four, and some paths would be more than one's: a
    /// call of a Gemini model is Gemini's wherever its version puts it, the
    /// models under `/v1` are the other three's, and those under Gemini's
    /// other versions are Gemini's. So are a call to embed with, and Gemini's
    /// files, uploads and cached contents under its other versions.
    pub fn accepts_pi(self, path: &str) -> bool {
        let gemini = super::gemini::called(path).is_some()
            || (super::gemini::accepts(path) && path != "/v1" && !path.starts_with("/v1/"));
        if gemini {
            self == Self::GeminiNative
        } else {
            self != Self::GeminiNative && self.accepts(path)
        }
    }
}

/// How a Messages provider is sent its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessagesAuth {
    /// `x-api-key`, Anthropic's own.
    ApiKey,
    /// `Authorization: Bearer`, which some relays take alone.
    Bearer,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Connection {
    pub protocol: Protocol,
    pub headers: BTreeMap<String, String>,
    pub query: BTreeMap<String, String>,
    /// Messages only: how the key goes upstream; `None` is the protocol's
    /// way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages_auth: Option<MessagesAuth>,
}
impl Connection {
    pub fn authenticate(&self, headers: &mut hyper::HeaderMap, token: &str) -> Result<()> {
        headers.remove("authorization");
        headers.remove("x-api-key");
        headers.remove("x-goog-api-key");
        let (name, token) = if self.protocol == Protocol::GeminiNative {
            ("x-goog-api-key", token.to_owned())
        } else if self.protocol == Protocol::Messages {
            if !headers.contains_key("anthropic-version") {
                headers.insert(
                    "anthropic-version",
                    hyper::header::HeaderValue::from_static("2023-06-01"),
                );
            }
            if self.messages_auth == Some(MessagesAuth::Bearer) {
                ("authorization", format!("Bearer {token}"))
            } else {
                ("x-api-key", token.to_owned())
            }
        } else {
            ("authorization", format!("Bearer {token}"))
        };
        headers.insert(
            hyper::header::HeaderName::from_static(name),
            hyper::header::HeaderValue::from_str(&token).map_err(|_| error("API Key 格式无效"))?,
        );
        for (name, value) in &self.headers {
            headers.insert(
                hyper::header::HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| error("供应商请求头无效"))?,
                hyper::header::HeaderValue::from_str(value)
                    .map_err(|_| error("供应商请求头无效"))?,
            );
        }
        Ok(())
    }
    pub fn query_uri(&self, uri: hyper::Uri) -> Result<hyper::Uri> {
        if self.query.is_empty() {
            return Ok(uri);
        }
        let mut url = url::Url::parse(&uri.to_string()).map_err(|_| error("供应商接口地址无效"))?;
        let pairs: Vec<_> = url
            .query_pairs()
            .filter(|(k, _)| !self.query.contains_key(k.as_ref()))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        url.query_pairs_mut()
            .clear()
            .extend_pairs(pairs)
            .extend_pairs(&self.query);
        url.as_str()
            .parse()
            .map_err(|_| error("供应商接口地址无效"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_of_pi_s_is_one_protocol_s_and_gemini_calls_are_gemini_s_alone() {
        use Protocol::*;
        for (path, takers) in [
            ("/v1/responses", &[Responses][..]),
            ("/v1/chat/completions", &[ChatCompletions]),
            ("/v1/messages", &[Messages]),
            ("/v1/messages/count_tokens", &[Messages]),
            ("/v1beta/models/m:streamGenerateContent", &[GeminiNative]),
            ("/v1beta/models/m:countTokens", &[GeminiNative]),
            // Asked under `/v1`, a model's call is still Gemini's.
            ("/v1/models/m:streamGenerateContent", &[GeminiNative]),
            ("/v1/models/m:generateContent", &[GeminiNative]),
            ("/v1beta/models", &[GeminiNative]),
            ("/v1beta/models/m", &[GeminiNative]),
            ("/v1/models", &[Responses, ChatCompletions, Messages]),
            ("/v1/models/m", &[Responses, ChatCompletions, Messages]),
            ("/v1/embeddings", &[]),
            ("/v1beta/models/m:embedContent", &[GeminiNative]),
            ("/v1/models/m:batchEmbedContents", &[GeminiNative]),
            ("/v1beta/files/abc", &[GeminiNative]),
            ("/v1beta/cachedContents", &[GeminiNative]),
            ("/upload/v1beta/files", &[GeminiNative]),
            // OpenAI's files are no protocol's of pi's.
            ("/v1/files", &[]),
        ] {
            let taken: Vec<_> = [Responses, ChatCompletions, Messages, GeminiNative]
                .into_iter()
                .filter(|protocol| protocol.accepts_pi(path))
                .collect();
            assert_eq!(taken, takers, "{path}");
        }
        // Grok's stays as it was: every protocol of its own takes `/v1/models/*`.
        assert!(Responses.accepts("/v1/models/m:streamGenerateContent"));
        assert!(GeminiNative.accepts("/v1/models"));
    }

    #[test]
    fn a_messages_provider_is_sent_its_key_the_way_it_keeps() {
        let sent = |messages_auth| {
            let mut headers = hyper::HeaderMap::new();
            headers.insert("authorization", "Bearer local".parse().unwrap());
            headers.insert("x-api-key", "local".parse().unwrap());
            Connection {
                protocol: Protocol::Messages,
                messages_auth,
                ..Default::default()
            }
            .authenticate(&mut headers, "fixture-key")
            .unwrap();
            headers
        };
        for auth in [None, Some(MessagesAuth::ApiKey)] {
            let headers = sent(auth);
            assert_eq!(headers["x-api-key"], "fixture-key");
            assert!(!headers.contains_key("authorization"));
            assert_eq!(headers["anthropic-version"], "2023-06-01");
        }
        let headers = sent(Some(MessagesAuth::Bearer));
        assert_eq!(headers["authorization"], "Bearer fixture-key");
        assert!(!headers.contains_key("x-api-key"));
        assert_eq!(headers["anthropic-version"], "2023-06-01");
    }
}
