// 覆盖服务端工具费：四家的非流式与流式响应、倍率、xAI 上游报价、Gemini 两代、DeepSeek 不另计、订阅记 0、委派请求，以及实时结算、历史补价与去重重算一致。
//! What the tools a provider ran itself add to an attempt's price, read
//! from responses shaped as each provider documents them. Fixtures are
//! synthetic and hold no user data.
use super::*;
use crate::usage::{
    model::{Meter, Record, RoutingDecision, Settings, Tokens},
    pricing::{Config, Pricing},
    store::Store,
    Service,
};
use serde_json::{json, Value};

const INPUT: &str = "0.000001";
const OUTPUT: &str = "0.000002";

fn card() -> Value {
    json!({"input_cost_per_token": INPUT, "output_cost_per_token": OUTPUT})
}
fn quote(model: &str, multiplier: &str) -> Quote {
    Quote {
        model: model.into(),
        data: Some(card()),
        version: "fixture-v1".into(),
        source: "fixed".into(),
        multiplier: multiplier.into(),
    }
}
/// Reads `events` as the gateway's meter does, one envelope after another.
fn metered(events: &[Value]) -> Meter {
    let mut meter = Meter::default();
    for (i, event) in events.iter().enumerate() {
        meter.observe(event, i as u64 * 10);
    }
    meter
}
/// A finished attempt of a model's request with what `meter` read.
fn attempt(meter: &Meter, multiplier: &str) -> Attempt {
    let tool_use = meter.tool_use();
    Attempt {
        id: "fixture-attempt".into(),
        provider: Some("fixture-provider".into()),
        response_model: meter.model.clone(),
        pricing_model: meter.model.clone(),
        status: Some(200),
        outcome: "success".into(),
        cost_multiplier: multiplier.into(),
        tokens: meter.tokens.clone(),
        tool_use: (!tool_use.is_empty()).then_some(tool_use),
        ..Attempt::default()
    }
}
fn charged(a: &Attempt, client: &str) -> PriceSnapshot {
    let model = a.pricing_model.as_deref().unwrap_or_default();
    a.charge(Some(&quote(model, &a.cost_multiplier)), client)
        .expect("the fixture is priced")
}
fn fees(price: &PriceSnapshot) -> &Value {
    &price.basis.as_ref().expect("a basis")["tool_fees"]
}

#[test]
fn anthropic_charges_web_searches_on_top_of_tokens_and_counts_the_rest() {
    let body = json!({"id": "msg_fixture", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [{"type": "text", "text": "ok"}], "stop_reason": "end_turn", "usage": {"input_tokens": 1000, "output_tokens": 500, "server_tool_use": {"web_search_requests": 2, "web_fetch_requests": 1}}});
    let price = charged(&attempt(&metered(&[body]), "1"), "claude");
    // 1000 × 0.000001 + 500 × 0.000002, and two searches at a cent.
    assert_eq!(price.cost, "0.022");
    assert_eq!(price.rates["tool_web_search"], "0.01");
    assert_eq!(price.rates["tool_web_fetch"], "0");
    assert_eq!(price.rates["input_cost_per_token"], INPUT);
    assert_eq!(
        fees(&price),
        &json!({"vendor": "anthropic", "items": [{"tool": "web_search", "count": 2, "rate": "0.01"}, {"tool": "web_fetch", "count": 1, "rate": "0"}], "cost": "0.02"})
    );

    let stream = [
        json!({"type": "message_start", "message": {"id": "msg_fixture_stream", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [], "usage": {"input_tokens": 1000, "output_tokens": 1, "server_tool_use": {"web_search_requests": 0}}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "server_tool_use", "id": "srvtoolu_fixture", "name": "web_search", "input": {}}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"query\":\"fixture\"}"}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 500, "server_tool_use": {"web_search_requests": 3, "code_execution_requests": 1}}}),
        json!({"type": "message_stop"}),
    ];
    let price = charged(&attempt(&metered(&stream), "1"), "claude");
    assert_eq!(price.cost, "0.032");
    // Code execution is charged by the hour of its container, which the
    // response does not tell: it is counted and left unpriced.
    assert!(!price.rates.contains_key("tool_code_execution"));
    assert_eq!(
        fees(&price)["items"],
        json!([{"tool": "web_search", "count": 3, "rate": "0.01"}, {"tool": "code_execution", "count": 1, "rate": null}])
    );
}

#[test]
fn openai_charges_the_searches_it_counts_or_else_its_search_calls() {
    let body = json!({"id": "resp_fixture", "object": "response", "model": "gpt-fixture", "output": [{"type": "web_search_call", "id": "ws_1", "status": "completed", "action": {"type": "search", "query": "fixture"}}], "usage": {"input_tokens": 1000, "output_tokens": 500}, "tool_usage": {"web_search": {"num_requests": 3}}});
    let price = charged(&attempt(&metered(&[body]), "1"), "codex");
    assert_eq!(price.cost, "0.032");
    assert_eq!(fees(&price)["vendor"], "openai");

    let search = |id: &str, action: &str| json!({"type": "web_search_call", "id": id, "status": "completed", "action": {"type": action}});
    let stream = [
        json!({"type": "response.created", "response": {"id": "resp_stream", "object": "response", "model": "gpt-fixture"}}),
        json!({"type": "response.output_item.done", "item": search("ws_1", "search")}),
        json!({"type": "response.output_item.done", "item": search("ws_2", "open_page")}),
        json!({"type": "response.output_item.done", "item": search("ws_3", "search")}),
        json!({"type": "response.completed", "response": {"id": "resp_stream", "object": "response", "model": "gpt-fixture", "output": [search("ws_1", "search"), search("ws_2", "open_page"), search("ws_3", "search")], "usage": {"input_tokens": 1000, "output_tokens": 500}}}),
    ];
    let price = charged(&attempt(&metered(&stream), "1"), "codex");
    // Opening a page is no search.
    assert_eq!(price.cost, "0.022");
    assert_eq!(
        fees(&price)["items"],
        json!([{"tool": "web_search", "count": 2, "rate": "0.01"}])
    );
}

#[test]
fn xai_takes_the_cost_it_reports_as_the_whole_price() {
    let body = json!({"id": "resp_xai", "object": "response", "model": "grok-fixture", "usage": {"input_tokens": 1000, "output_tokens": 500, "num_server_side_tools_used": 3, "cost_in_usd_ticks": 158_300_000u64, "server_side_tool_usage_details": {"web_search_calls": 1, "x_search_calls": 2, "x_posts_fetched": 44, "x_users_fetched": 3}}});
    let price = charged(&attempt(&metered(&[body]), "2"), "grok");
    // 0.01583 dollars, times the multiplier, tokens and tools and all.
    assert_eq!(price.cost, "0.03166");
    assert_eq!(price.source, "upstream");
    assert_eq!(price.version, "upstream-cost-v1");
    assert!(price.rates.is_empty());
    assert_eq!(
        price.basis,
        Some(json!({"upstream_cost_usd": "0.01583", "reported_as": "cost_in_usd_ticks"}))
    );
}

#[test]
fn xai_without_a_reported_cost_charges_what_x_search_fetched_not_its_calls() {
    let stream = [
        json!({"type": "response.output_item.done", "item": {"type": "custom_tool_call", "call_id": "xs_1", "name": "x_keyword_search", "input": "{}"}}),
        json!({"type": "response.output_item.done", "item": {"type": "custom_tool_call", "call_id": "xs_2", "name": "x_user_search", "input": "{}"}}),
        json!({"type": "response.completed", "response": {"id": "resp_xai_stream", "object": "response", "model": "grok-fixture", "usage": {"input_tokens": 1000, "output_tokens": 500, "server_side_tool_usage_details": {"web_search_calls": 2, "x_search_calls": 2, "x_posts_fetched": 10, "x_users_fetched": 3, "code_interpreter_calls": 1}}}}),
    ];
    let a = attempt(&metered(&stream), "1");
    assert_eq!(a.tool_use.as_ref().unwrap().x_search, 2);
    let price = charged(&a, "grok");
    // Two searches and a run of code at half a cent, ten posts at half a
    // cent and three users at a cent; the two calls of X search are free.
    assert_eq!(price.cost, "0.097");
    assert_eq!(
        fees(&price),
        &json!({"vendor": "xai", "items": [
            {"tool": "web_search", "count": 2, "rate": "0.005"},
            {"tool": "x_search", "count": 2, "rate": "0"},
            {"tool": "x_posts", "count": 10, "rate": "0.005"},
            {"tool": "x_users", "count": 3, "rate": "0.01"},
            {"tool": "code_execution", "count": 1, "rate": "0.005"},
        ], "cost": "0.095"})
    );
}

#[test]
fn gemini_3_charges_each_query_and_its_tool_prompt_as_input() {
    let body = json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "ok"}]}, "finishReason": "STOP", "groundingMetadata": {"webSearchQueries": ["fixture a", "fixture b", "fixture a"]}}], "usageMetadata": {"promptTokenCount": 1000, "candidatesTokenCount": 500, "toolUsePromptTokenCount": 200, "totalTokenCount": 1700}, "modelVersion": "gemini-3-pro-fixture", "responseId": "gemini_fixture"});
    let a = attempt(&metered(&[body]), "1");
    // The prompt Gemini reports leaves out its tools' results.
    assert_eq!(a.tokens.input, Some(1000));
    let price = charged(&a, "antigravity");
    // (1000 + 200) × 0.000001 + 500 × 0.000002, and two queries.
    assert_eq!(price.cost, "0.0302");
    assert_eq!(
        fees(&price),
        &json!({"vendor": "gemini", "items": [{"tool": "grounding_queries", "count": 2, "rate": "0.014"}], "cost": "0.028", "tool_prompt_tokens": 200})
    );
}

#[test]
fn gemini_2_5_charges_a_grounded_request_once() {
    let stream = [
        json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "o"}]}}], "usageMetadata": {"promptTokenCount": 1000, "candidatesTokenCount": 1}, "modelVersion": "gemini-2.5-flash", "responseId": "gemini_legacy"}),
        json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "k"}]}, "finishReason": "STOP", "groundingMetadata": {"webSearchQueries": ["q1", "q2", "q3"]}}], "usageMetadata": {"promptTokenCount": 1000, "candidatesTokenCount": 500, "totalTokenCount": 1500}, "modelVersion": "gemini-2.5-flash", "responseId": "gemini_legacy"}),
    ];
    let price = charged(&attempt(&metered(&stream), "1"), "antigravity");
    assert_eq!(price.cost, "0.037");
    assert_eq!(
        fees(&price),
        &json!({"vendor": "gemini_legacy", "items": [{"tool": "grounding_queries", "count": 3, "rate": "0"}, {"tool": "grounded_request", "count": 1, "rate": "0.035"}], "cost": "0.035"})
    );
}

#[test]
fn deepseek_charges_nothing_for_the_tools_it_runs_within_a_conversation() {
    // Claude Code through DeepSeek's Anthropic endpoint.
    let body = json!({"id": "msg_deepseek", "type": "message", "role": "assistant", "model": "deepseek-v4-pro", "content": [{"type": "text", "text": "ok"}], "usage": {"input_tokens": 1000, "output_tokens": 500, "server_tool_use": {"web_search_requests": 2}}});
    let price = charged(&attempt(&metered(&[body]), "1"), "claude");
    assert_eq!(price.cost, "0.002");
    assert_eq!(price.rates["tool_web_search"], "0");
    assert_eq!(fees(&price)["vendor"], "deepseek");

    // DSH's own conversations, streamed.
    let stream = [
        json!({"id": "chatcmpl-fixture", "object": "chat.completion.chunk", "model": "deepseek-v4-flash", "choices": [{"index": 0, "delta": {"content": "ok"}}]}),
        json!({"id": "chatcmpl-fixture", "object": "chat.completion.chunk", "model": "deepseek-v4-flash", "choices": [], "usage": {"prompt_tokens": 1000, "completion_tokens": 500, "server_tool_use": {"web_search_requests": 1, "web_fetch_requests": 1}}}),
    ];
    let price = charged(&attempt(&metered(&stream), "1"), "dsh");
    assert_eq!(price.cost, "0.002");
    assert_eq!(fees(&price)["cost"], "0");
}

#[test]
fn the_cost_multiplier_scales_tools_as_it_does_tokens() {
    let body = json!({"id": "msg_fixture", "type": "message", "model": "claude-fixture", "usage": {"input_tokens": 1000, "output_tokens": 500, "server_tool_use": {"web_search_requests": 2}}});
    let price = charged(&attempt(&metered(&[body]), "2"), "claude");
    assert_eq!(price.multiplier, "2");
    assert_eq!(price.cost, "0.044");
    assert_eq!(fees(&price)["cost"], "0.04");
}

#[test]
fn a_subscription_costs_nothing_and_keeps_its_counts() {
    let body = json!({"id": "resp_sub", "object": "response", "model": "gpt-fixture", "usage": {"input_tokens": 1000, "output_tokens": 500}, "tool_usage": {"web_search": {"num_requests": 2}}});
    let mut a = attempt(&metered(&[body]), "3");
    a.subscription = true;
    let price = charged(&a, "codex");
    assert_eq!(
        price,
        PriceSnapshot {
            version: "subscription-v1".into(),
            source: "subscription".into(),
            model: "gpt-fixture".into(),
            multiplier: "3".into(),
            rates: Default::default(),
            cost: "0".into(),
            basis: Some(json!({"subscription": true})),
        }
    );
    assert_eq!(a.tool_use.as_ref().unwrap().web_search, 2);
    assert_eq!(a.tokens.output, Some(500));

    // A search of Codex's own on a subscription costs nothing either.
    let search = Attempt {
        operation: Operation::WebSearch,
        subscription: true,
        status: Some(200),
        outcome: "success".into(),
        ..Attempt::default()
    };
    let price = search.charge(None, "codex").unwrap();
    assert_eq!(
        (price.cost.as_str(), price.model.as_str()),
        ("0", "web_search")
    );
}

#[test]
fn a_search_handed_over_is_still_charged_its_tokens_and_then_its_tools() {
    let body = json!({"id": "msg_delegated", "type": "message", "model": "claude-fixture", "usage": {"input_tokens": 1000, "output_tokens": 500, "server_tool_use": {"web_search_requests": 1}}});
    let mut a = attempt(&metered(&[body]), "1");
    a.routing_decision = Some(RoutingDecision::WebSearchTakeover);
    let price = charged(&a, "claude");
    assert_eq!(price.cost, "0.012");
    assert_eq!(price.version, "fixture-v1");

    // Codex's own search and DSH's are still charged by the request, and
    // nothing their responses counted is added.
    let mut search = Attempt {
        operation: Operation::WebSearch,
        status: Some(200),
        outcome: "success".into(),
        tool_use: Some(ToolUse {
            web_search: 5,
            ..ToolUse::default()
        }),
        ..Attempt::default()
    };
    assert_eq!(search.charge(None, "codex").unwrap().cost, "0.01");
    assert_eq!(search.charge(None, "dsh").unwrap().cost, "0.00075");
    search.status = Some(500);
    search.outcome = "failure".into();
    assert_eq!(search.charge(None, "codex"), None);
}

#[test]
fn an_attempt_without_tool_use_is_priced_as_before() {
    let tokens = Tokens {
        input: Some(1000),
        output: Some(500),
        ..Tokens::default()
    };
    for client in ["claude", "codex", "grok", "antigravity", "dsh", "pi"] {
        let a = Attempt {
            pricing_model: Some("fixture-model".into()),
            tokens: tokens.clone(),
            ..Attempt::default()
        };
        let q = quote("fixture-model", "1");
        assert_eq!(a.charge(Some(&q), client), q.calculate(&tokens, None));
        assert!(a.charge(Some(&q), client).unwrap().basis.unwrap()["tool_fees"].is_null());
        assert_eq!(a.charge(None, client), None);
    }
    // Only a model's own response runs tools: a compaction's counts add
    // nothing.
    let compaction = Attempt {
        operation: Operation::Compaction,
        pricing_model: Some("fixture-model".into()),
        tokens: tokens.clone(),
        tool_use: Some(ToolUse {
            web_search: 1,
            tool_prompt_tokens: Some(100),
            ..ToolUse::default()
        }),
        ..Attempt::default()
    };
    let q = quote("fixture-model", "1");
    assert_eq!(
        compaction.charge(Some(&q), "codex"),
        q.calculate(&tokens, None)
    );
}

#[test]
fn an_attempt_whose_tokens_cannot_be_priced_has_no_price_whatever_its_tools() {
    let a = Attempt {
        pricing_model: Some("fixture-model".into()),
        tokens: Tokens {
            input: Some(10),
            output: None,
            ..Tokens::default()
        },
        tool_use: Some(ToolUse {
            web_search: 1,
            ..ToolUse::default()
        }),
        ..Attempt::default()
    };
    assert_eq!(a.charge(Some(&quote("fixture-model", "1")), "claude"), None);
}

#[test]
fn pi_is_charged_at_the_prices_of_whoever_ran_its_tools() {
    let with = |model: &str, t: ToolUse| {
        let a = Attempt {
            response_model: Some(model.into()),
            pricing_model: Some(model.into()),
            ..Attempt::default()
        };
        Vendor::of(&a, "pi", &t)
    };
    let search = ToolUse {
        web_search: 1,
        ..ToolUse::default()
    };
    assert_eq!(with("grok-fixture", search.clone()), Vendor::Xai);
    assert_eq!(with("claude-fixture", search.clone()), Vendor::Anthropic);
    assert_eq!(with("gpt-fixture", search.clone()), Vendor::OpenAi);
    assert_eq!(with("vendor/gemini-3-pro", search.clone()), Vendor::Gemini);
    assert_eq!(with("gemini-2.5-pro", search.clone()), Vendor::GeminiLegacy);
    assert_eq!(with("deepseek/deepseek-v4-pro", search), Vendor::DeepSeek);
    let posts = ToolUse {
        x_posts: 1,
        ..ToolUse::default()
    };
    assert_eq!(with("fixture-model", posts), Vendor::Xai);
    let grounded = ToolUse {
        grounding_queries: 1,
        ..ToolUse::default()
    };
    assert_eq!(with("fixture-model", grounded), Vendor::Gemini);
    // A Gemini model of no known generation is taken as a current one.
    assert_eq!(generation("gemini-flash-latest"), None);
    assert_eq!(generation("models/gemini-3.1-pro-preview"), Some(3));
    assert_eq!(generation("gemini-2.0-flash"), Some(2));
}

fn fixed(pricing: &Pricing) {
    let view = pricing.view();
    let mut config: Config = view.config;
    config.auto_update = false;
    config.fixed.insert("claude-fixture".into(), card());
    pricing.configure(config, &view.revision).unwrap();
}
/// A streamed Claude response that searched the web twice.
fn searched() -> Meter {
    metered(&[
        json!({"type": "message_start", "message": {"id": "msg_same", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [], "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 500, "server_tool_use": {"web_search_requests": 2}}}),
        json!({"type": "message_stop"}),
    ])
}

#[test]
fn live_pricing_a_late_price_and_a_merge_agree() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    fixed(service.prices().unwrap());
    let mut settings: Settings = service.settings();
    settings.multiplier = "2".into();
    service.configure(settings).unwrap();

    let trace = service.begin("claude", Some("claude-fixture"));
    let mut live = trace.attempt("fixture-provider", true, "http");
    live.update(&searched(), Some(200), Some("success"));
    let id = live.attempt.id.clone();
    drop(live);
    let saved = trace
        .0
        .attempts
        .lock()
        .iter()
        .find(|a| a.id == id)
        .cloned()
        .unwrap();
    let price = saved.price.clone().expect("priced as it ended");
    // (0.001 + 0.001 + 2 × 0.01) × 2
    assert_eq!(price.cost, "0.044");
    assert_eq!(fees(&price)["cost"], "0.04");

    // An attempt priced later is priced alike.
    assert_eq!(
        saved.calculate_price(service.prices().unwrap(), "claude"),
        Some(price.clone())
    );
    // So is one merged with a session's record, from the rates its own
    // snapshot kept.
    let kept = Quote {
        model: price.model.clone(),
        data: price.basis.clone(),
        version: price.version.clone(),
        source: price.source.clone(),
        multiplier: saved.cost_multiplier.clone(),
    };
    assert_eq!(saved.charge(Some(&kept), "claude"), Some(price));
}

/// A gateway record of a Claude Code request whose response searched the
/// web twice, written before its model had a price.
fn unpriced(id: &str, at: i64) -> Record {
    Record {
        id: id.into(),
        client: "claude".into(),
        source: "proxy".into(),
        started_at: at,
        finished_at: Some(at + 1000),
        completed: true,
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            provider: Some("fixture-provider".into()),
            response_id: Some(safe_id_of(id)),
            started_at: at,
            duration_ms: 1000,
            status: Some(200),
            outcome: "success".into(),
            transport: "http".into(),
            cost_multiplier: "2".into(),
            tokens: Tokens {
                input: Some(1000),
                output: Some(500),
                ..Tokens::default()
            },
            tool_use: Some(ToolUse {
                web_search: 2,
                ..ToolUse::default()
            }),
            ..Attempt::default()
        }],
        ..Record::default()
    }
}
fn safe_id_of(id: &str) -> String {
    crate::usage::model::safe_id(&format!("{id}-response"))
}

#[test]
fn a_late_price_from_the_store_adds_the_tools_as_live_pricing_does() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let pricing = Pricing::new(dir.path()).unwrap();
    let at = crate::usage::model::now() - 60_000;
    let mut record = unpriced("fixture-late", at);
    record.attempts[0].pricing_model = Some("claude-fixture".into());
    record.attempts[0].response_model = Some("claude-fixture".into());
    store.write_batch(&[record.clone()], None).unwrap();
    assert!(store.detail("fixture-late").unwrap().attempts[0]
        .price
        .is_none());
    fixed(&pricing);
    store.backfill(&pricing).unwrap();
    let late = store.detail("fixture-late").unwrap().attempts[0]
        .price
        .clone()
        .expect("priced late");
    let live = record.attempts[0]
        .charge(
            Some(&pricing.quote_at(Some("claude-fixture"), "2", at)),
            "claude",
        )
        .unwrap();
    assert_eq!(late, live);
    assert_eq!(late.cost, "0.044");
}

#[test]
fn a_merge_with_a_session_prices_the_tools_from_the_sessions_rates() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let pricing = Pricing::new(dir.path()).unwrap();
    fixed(&pricing);
    let at = crate::usage::model::now() - 60_000;
    let gateway = unpriced("fixture-merged", at);
    let tokens = gateway.attempts[0].tokens.clone();
    let session = Record {
        id: "fixture-session".into(),
        client: "claude".into(),
        source: "claude".into(),
        started_at: at,
        finished_at: Some(at + 1000),
        completed: true,
        attempts: vec![Attempt {
            id: "fixture-session-attempt".into(),
            response_id: gateway.attempts[0].response_id.clone(),
            response_model: Some("claude-fixture".into()),
            pricing_model: Some("claude-fixture".into()),
            started_at: at,
            outcome: "completed".into(),
            transport: "session".into(),
            tokens: tokens.clone(),
            price: pricing
                .quote_at(Some("claude-fixture"), "1", at)
                .calculate(&tokens, None),
            ..Attempt::default()
        }],
        ..Record::default()
    };
    store.write_batch(&[gateway, session], None).unwrap();
    let merged = store.detail("fixture-merged").unwrap();
    let a = &merged.attempts[0];
    assert_eq!(a.pricing_model.as_deref(), Some("claude-fixture"));
    let price = a.price.clone().expect("priced from the session's rates");
    // The session's rates, the gateway's multiplier, and the two searches.
    assert_eq!(price.cost, "0.044");
    assert_eq!(fees(&price)["cost"], "0.04");
    assert_eq!(
        Some(price),
        a.charge(
            Some(&pricing.quote_at(Some("claude-fixture"), "2", at)),
            "claude"
        )
    );
}
