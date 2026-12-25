//! The nodes the gateway writes into pi's `models.json`: pi's own, with every
//! model of the providers requests may go to, each sent by the protocol of
//! the first of them that has it, at the address pi's SDK for that protocol
//! expects; and one for each other platform's gateway pi is linked to, with
//! that gateway's models in the protocol its client speaks.
use super::super::{
    client::pi_address, deepseek, dsh, model::Store, provider_protocol::Protocol, ClientId, Gateway,
};
use crate::storage::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What pi calls each protocol.
pub(crate) fn api(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Responses => "openai-responses",
        Protocol::ChatCompletions => "openai-completions",
        Protocol::Messages => "anthropic-messages",
        Protocol::GeminiNative => "google-generative-ai",
    }
}
pub(crate) fn protocol(api: &str) -> Option<Protocol> {
    [
        Protocol::Responses,
        Protocol::ChatCompletions,
        Protocol::Messages,
        Protocol::GeminiNative,
    ]
    .into_iter()
    .find(|protocol| self::api(*protocol) == api)
}

/// pi reads `$NAME`, `${NAME}`, `$$` and `$!` in a key as a template and a
/// key that starts with `!` as a command: the token is written so that pi
/// reads it back as it is.
pub(crate) fn escape(token: &str) -> String {
    let escaped = token.replace('$', "$$");
    if escaped.starts_with('!') {
        format!("${escaped}")
    } else {
        escaped
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Compat {
    pub send_session_affinity_headers: bool,
    /// DSH's, as its own route has them: DeepSeek's Chat Completions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_reasoning_content_on_assistant_messages: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_store: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_developer_role: Option<bool>,
}
impl Compat {
    /// What the nodes of every gateway ask: pi names its session in a
    /// header, which keeps a conversation on its provider.
    fn of(client: ClientId) -> Self {
        let base = Self {
            send_session_affinity_headers: true,
            ..Self::default()
        };
        if client != ClientId::Dsh {
            return base;
        }
        Self {
            max_tokens_field: Some("max_tokens".into()),
            requires_reasoning_content_on_assistant_messages: Some(true),
            thinking_format: Some("deepseek".into()),
            supports_store: Some(false),
            supports_developer_role: Some(false),
            ..base
        }
    }
}

/// What a million tokens cost, in dollars, as pi counts them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Cost {
    pub input: Value,
    pub output: Value,
    pub cache_read: Value,
    pub cache_write: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Model {
    pub id: String,
    pub api: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    pub input: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    /// What the model asks of pi beside its node's: DeepSeek's own Chat
    /// Completions, where that is what answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<Compat>,
}

/// A node of `providers`, in the order its members are written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Node {
    pub name: String,
    pub base_url: String,
    pub api: String,
    pub api_key: String,
    pub compat: Compat,
    pub models: Vec<Model>,
}
impl Node {
    /// pi's own node, `vela`.
    pub(crate) fn new(port: u16, token: &str, models: Vec<Model>) -> Self {
        Self {
            name: "Vela".into(),
            base_url: pi_address(port, Protocol::ChatCompletions),
            api: api(Protocol::ChatCompletions).into(),
            api_key: escape(token),
            compat: Compat::of(ClientId::Pi),
            models,
        }
    }
    /// The node of a link to `client`'s gateway, which pi reaches with `token`.
    pub(crate) fn link(client: ClientId, port: u16, token: &str, models: Vec<Model>) -> Self {
        let protocol = client.default_protocol();
        Self {
            name: format!("Vela ({})", client.name()),
            base_url: pi_address(port, protocol),
            api: api(protocol).into(),
            api_key: escape(token),
            compat: Compat::of(client),
            models,
        }
    }
    /// The node as `models.json` holds it once read.
    pub(crate) fn value(&self) -> Value {
        serde_json::to_value(self).expect("a node serializes")
    }
}

/// Each model's cost, where models.dev gives all four that pi counts.
fn cost(price: &Value) -> Option<Cost> {
    let cost = &price["models_dev_cost"];
    let field = |name: &str| Some(cost.get(name).filter(|v| v.is_number())?.clone());
    Some(Cost {
        input: field("input")?,
        output: field("output")?,
        cache_read: field("cache_read")?,
        cache_write: field("cache_write")?,
    })
}

impl Gateway {
    /// The models the gateway's node is to hold: those of the providers
    /// requests may go to, with what models.dev and the user tell of each. A
    /// model only typed in goes by the first of those providers that allows
    /// it, and is left out where none does. Grok's and pi's own are each sent
    /// by its provider's protocol, and one that goes to DeepSeek's own API in
    /// Chat Completions is spoken to as DSH's are; every other client's
    /// gateway is spoken to in its client's, whatever its providers speak;
    /// DSH's holds DeepSeek's two official models alone.
    pub(crate) fn pi_models(&self, port: u16) -> Result<Vec<Model>> {
        let client = self.0.client;
        let models = self.union_models(None, Store::in_use);
        let usage = self.0.usage.lock().clone();
        let prices = usage.as_ref().and_then(|u| u.prices().ok());
        let (choices, _) = self.0.model_list.snapshot();
        let s = self.request_state();
        if client == ClientId::Dsh {
            return Ok(dsh_models(&s.store, port, prices));
        }
        let protocol_of = |id: &str| match client {
            ClientId::Grok | ClientId::Pi => s
                .store
                .grok_connections
                .get(id)
                .map_or_else(|| client.default_protocol(), |c| c.protocol),
            _ => client.default_protocol(),
        };
        let candidates = s.store.in_use();
        let mut out = Vec::new();
        for model in models {
            let provider = match model.providers.first() {
                Some(provider) => provider.id.as_str(),
                None => match candidates.iter().find(|p| {
                    p.allowed_models
                        .as_ref()
                        .is_none_or(|allowed| allowed.contains(&model.id))
                }) {
                    Some(provider) => provider.id.as_str(),
                    None => continue,
                },
            };
            let protocol = protocol_of(provider);
            // DeepSeek's own Chat Completions is spoken as DSH speaks it:
            // its thinking and what it asks of a conversation are its own.
            let compat = (protocol == Protocol::ChatCompletions
                && s.store
                    .providers
                    .iter()
                    .any(|p| p.id == provider && deepseek::official(&p.base_url)))
            .then(|| Compat::of(ClientId::Dsh));
            let source = model.source.as_deref();
            let meta = prices
                .as_ref()
                .and_then(|p| p.models_dev.metadata_from(&model.id, source));
            let meta = choices.describe(&model.id, meta).unwrap_or_default();
            let mut input: Vec<String> = vec!["text".into()];
            if meta.input.iter().flatten().any(|kind| kind == "image") {
                input.push("image".into());
            }
            out.push(Model {
                cost: prices
                    .as_ref()
                    .and_then(|p| p.models_dev.price_from(&model.id, source))
                    .and_then(|(price, _)| cost(&price)),
                api: api(protocol).into(),
                base_url: pi_address(port, protocol),
                context_window: meta.context,
                max_tokens: meta.output,
                reasoning: meta.reasoning,
                input,
                compat,
                id: model.id,
            });
        }
        Ok(out)
    }
}

/// DSH's node: the two official models its client lists, as its own route
/// describes them.
fn dsh_models(
    store: &Store,
    port: u16,
    prices: Option<&crate::usage::pricing::Pricing>,
) -> Vec<Model> {
    let protocol = ClientId::Dsh.default_protocol();
    dsh::models::for_store(store)
        .into_iter()
        .filter(|model| {
            [dsh::models::FLASH, dsh::models::PRO]
                .into_iter()
                .any(|id| model["id"] == id)
        })
        .filter_map(|model| {
            let id = model["id"].as_str()?.to_owned();
            let input = model["input"]
                .as_array()
                .map(|kinds| {
                    kinds
                        .iter()
                        .filter_map(|kind| kind.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_else(|| vec!["text".into()]);
            Some(Model {
                cost: prices
                    .and_then(|p| p.models_dev.price_from(&id, None))
                    .and_then(|(price, _)| cost(&price)),
                api: api(protocol).into(),
                base_url: pi_address(port, protocol),
                context_window: model["contextWindow"].as_u64(),
                max_tokens: model["maxTokens"].as_u64(),
                reasoning: model.get("reasoningEfforts").map(|_| true),
                input,
                compat: None,
                id,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// pi's own reading of a key with no variable in it.
    fn resolved(config: &str) -> Option<String> {
        if config.starts_with('!') {
            return None;
        }
        let mut out = String::new();
        let mut rest = config;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            match after.chars().next() {
                Some(next @ ('$' | '!')) => {
                    out.push(next);
                    rest = &after[1..];
                }
                Some(next) if next == '{' || next == '_' || next.is_ascii_alphabetic() => {
                    // A variable, or `${…}` that is not one: neither is ever written.
                    if next == '{' && !after.contains('}') {
                        out.push('$');
                        rest = after;
                        continue;
                    }
                    return None;
                }
                _ => {
                    out.push('$');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        Some(out)
    }

    #[test]
    fn a_key_reads_back_as_it_is_under_pi_s_templates() {
        for token in [
            "gs_fixture",
            "$HOME",
            "${HOME}",
            "a$$b",
            "!echo",
            "!$",
            "$!",
            "$",
            "trail$",
            "{$x}",
        ] {
            let written = escape(token);
            assert_eq!(resolved(&written).as_deref(), Some(token), "{written}");
        }
        assert_eq!(escape("!a$b"), "$!a$$b");
    }

    #[test]
    fn the_node_names_each_model_s_own_protocol_and_address() {
        let port = 18_000;
        let model = |id: &str, protocol| Model {
            id: id.into(),
            api: api(protocol).into(),
            base_url: pi_address(port, protocol),
            context_window: None,
            max_tokens: None,
            reasoning: None,
            input: vec!["text".into()],
            cost: None,
            compat: None,
        };
        let node = Node::new(
            port,
            "gs_$fixture",
            vec![
                model("m-resp", Protocol::Responses),
                model("m-chat", Protocol::ChatCompletions),
                model("m-msg", Protocol::Messages),
                model("m-gem", Protocol::GeminiNative),
            ],
        );
        assert_eq!(
            node.value(),
            json!({
                "name": "Vela",
                "baseUrl": "http://127.0.0.1:18000/v1",
                "api": "openai-completions",
                "apiKey": "gs_$$fixture",
                "compat": {"sendSessionAffinityHeaders": true},
                "models": [
                    {"id": "m-resp", "api": "openai-responses", "baseUrl": "http://127.0.0.1:18000/v1", "input": ["text"]},
                    {"id": "m-chat", "api": "openai-completions", "baseUrl": "http://127.0.0.1:18000/v1", "input": ["text"]},
                    {"id": "m-msg", "api": "anthropic-messages", "baseUrl": "http://127.0.0.1:18000", "input": ["text"]},
                    {"id": "m-gem", "api": "google-generative-ai", "baseUrl": "http://127.0.0.1:18000/v1beta", "input": ["text"]},
                ],
            })
        );
        // Written in the order pi's documentation lists them.
        let text = serde_json::to_string(&node).unwrap();
        assert!(text.starts_with(r#"{"name":"Vela","baseUrl":"#), "{text}");
        for protocol in [
            Protocol::Responses,
            Protocol::ChatCompletions,
            Protocol::Messages,
            Protocol::GeminiNative,
        ] {
            assert_eq!(super::protocol(api(protocol)), Some(protocol));
        }
        assert_eq!(super::protocol("bedrock-converse-stream"), None);
    }

    #[test]
    fn a_cost_is_written_only_with_all_four_prices() {
        let price = |cost: Value| json!({"models_dev_cost": cost});
        assert_eq!(
            cost(&price(
                json!({"input": 1.25, "output": 10, "cache_read": 0.125, "cache_write": 1.5, "reasoning": 10})
            )),
            Some(Cost {
                input: json!(1.25),
                output: json!(10),
                cache_read: json!(0.125),
                cache_write: json!(1.5),
            })
        );
        assert_eq!(
            cost(&price(json!({"input": 1, "output": 2, "cache_read": 0.5}))),
            None
        );
        assert_eq!(
            cost(&price(
                json!({"input": 1, "output": 2, "cache_read": 0.5, "cache_write": "1"})
            )),
            None
        );
    }
}
