// 覆盖四家响应里服务端工具用量的读取：流式分块、跨块边界与压缩响应。
//! Server-side tool use read from each provider's responses as the gateway
//! observes them. Fixtures follow the providers' documented shapes and
//! contain no user data.
use super::protocol::Observer;
use super::test_support::encoded;
use crate::usage::model::{Evidence, ToolUse};
use rust_decimal::Decimal;
use serde_json::{json, Value};

/// Observes `body` whole, split at every size from a byte to a large chunk,
/// and gzip-compressed, and requires each reading to count the same.
fn tool_use(body: &[u8], stream: bool) -> ToolUse {
    let mut seen: Option<ToolUse> = None;
    for (encoding, size) in [
        ("identity", 1),
        ("identity", 7),
        ("identity", 1 << 20),
        ("gzip", 5),
        ("gzip", 1 << 20),
    ] {
        let bytes = encoded(encoding, body);
        let mut observer = Observer::new(stream, encoding);
        for part in bytes.chunks(size) {
            observer.feed(part);
        }
        let observation = observer.snapshot(true);
        assert!(!observation.incomplete, "{encoding}/{size}");
        let mut meter = observation.meter.clone();
        meter.tools.partial |= observation.truncated;
        let counted = meter.tool_use();
        if let Some(seen) = &seen {
            assert_eq!(seen, &counted, "{encoding}/{size}");
        }
        seen = Some(counted);
    }
    seen.unwrap()
}

fn sse(events: &[Value]) -> Vec<u8> {
    let mut out = String::new();
    for event in events {
        if let Some(kind) = event["type"].as_str() {
            out.push_str(&format!("event: {kind}\n"));
        }
        out.push_str(&format!("data: {event}\n\n"));
    }
    out.into_bytes()
}

#[test]
fn anthropic_counts_server_tools_from_the_final_usage() {
    let stream = sse(&[
        json!({"type": "message_start", "message": {"id": "msg_fixture", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [], "usage": {"input_tokens": 10, "output_tokens": 1, "server_tool_use": {"web_search_requests": 0}}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "server_tool_use", "id": "srvtoolu_fixture", "name": "web_search", "input": {}}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"query\":\"fixture\"}"}}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "web_search_tool_result", "tool_use_id": "srvtoolu_fixture", "content": [{"type": "web_search_result", "url": "https://example.invalid/", "title": "Fixture", "encrypted_content": "Zml4dHVyZQ=="}]}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 20, "server_tool_use": {"web_search_requests": 2, "web_fetch_requests": 1}}}),
        json!({"type": "message_stop"}),
    ]);
    let counted = tool_use(&stream, true);
    assert_eq!(counted.web_search, 2);
    assert_eq!(counted.web_fetch, 1);
    assert!(counted.searched_web());
    assert_eq!(counted.evidence, Evidence::Complete);

    let whole = json!({"id": "msg_fixture", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [{"type": "text", "text": "fixture"}], "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 5, "server_tool_use": {"web_search_requests": 1, "web_fetch_requests": 0, "code_execution_requests": 3}}});
    let counted = tool_use(whole.to_string().as_bytes(), false);
    assert_eq!(
        (
            counted.web_search,
            counted.web_fetch,
            counted.code_execution
        ),
        (1, 0, 3)
    );
}

#[test]
fn openai_counts_charged_searches_or_else_its_search_calls() {
    let search = json!({"id": "ws_fixture_1", "type": "web_search_call", "status": "completed", "action": {"type": "search", "query": "fixture", "sources": [{"type": "url", "url": "https://example.invalid/"}]}});
    let open = json!({"id": "ws_fixture_2", "type": "web_search_call", "status": "completed", "action": {"type": "open_page", "url": "https://example.invalid/"}});
    let message = json!({"id": "msg_fixture", "type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "fixture"}]});
    let events = |tool_usage: Option<Value>| {
        let mut response = json!({"id": "resp_fixture", "object": "response", "status": "completed", "model": "gpt-fixture", "output": [search, open, message], "usage": {"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}});
        if let Some(tool_usage) = tool_usage {
            response["tool_usage"] = tool_usage;
        }
        sse(&[
            json!({"type": "response.created", "response": {"id": "resp_fixture", "object": "response", "status": "in_progress", "model": "gpt-fixture", "output": [], "tools": [{"type": "web_search"}], "tool_choice": "auto"}}),
            json!({"type": "response.output_item.added", "output_index": 0, "item": {"id": "ws_fixture_1", "type": "web_search_call", "status": "in_progress"}}),
            json!({"type": "response.web_search_call.completed", "output_index": 0, "item_id": "ws_fixture_1"}),
            json!({"type": "response.output_item.done", "output_index": 0, "item": search}),
            json!({"type": "response.output_item.done", "output_index": 1, "item": open}),
            json!({"type": "response.completed", "response": response}),
        ])
    };
    // The count OpenAI charges for comes first.
    let charged = tool_use(
        &events(Some(json!({"web_search": {"num_requests": 3}}))),
        true,
    );
    assert_eq!(charged.web_search, 3);
    // Without it, each search call is counted once however often it is
    // repeated, and opening a page is no search.
    let counted = tool_use(&events(None), true);
    assert_eq!(counted.web_search, 1);
    assert_eq!(counted.evidence, Evidence::Complete);

    // A long answer keeps its search calls past the items the projection
    // keeps of it.
    let mut output: Vec<Value> = (0..70)
        .map(|i| json!({"id": format!("msg_{i}"), "type": "message", "role": "assistant", "content": []}))
        .collect();
    output.push(search.clone());
    output.push(json!({"id": "ws_fixture_3", "type": "web_search_call", "status": "completed", "action": {"type": "search"}}));
    let long = json!({"id": "resp_fixture", "object": "response", "status": "completed", "model": "gpt-fixture", "output": output, "usage": {"input_tokens": 10, "output_tokens": 5}});
    let counted = tool_use(long.to_string().as_bytes(), false);
    assert_eq!(counted.web_search, 2);
    assert_eq!(counted.evidence, Evidence::Complete);
}

#[test]
fn xai_counts_each_tool_and_the_cost_it_reports() {
    let response = json!({
        "id": "resp_xai_fixture", "object": "response", "status": "completed", "model": "grok-fixture",
        "output": [
            {"type": "web_search_call", "id": "ws_xai_1", "status": "completed", "action": {"type": "search", "query": "fixture"}},
            {"type": "custom_tool_call", "id": "ctc_xai_1", "call_id": "xs_fixture_1", "name": "x_keyword_search", "input": "{}", "status": "completed"},
            {"type": "message", "id": "msg_xai", "role": "assistant", "content": [{"type": "output_text", "text": "fixture"}]}
        ],
        "usage": {
            "input_tokens": 100, "output_tokens": 20, "total_tokens": 120,
            "num_server_side_tools_used": 3, "num_sources_used": 0, "cost_in_usd_ticks": 158_300_000u64,
            "server_side_tool_usage_details": {"web_search_calls": 2, "x_search_calls": 1, "x_posts_fetched": 12, "x_users_fetched": 3, "code_interpreter_calls": 0}
        }
    });
    let counted = tool_use(response.to_string().as_bytes(), false);
    assert_eq!(
        counted,
        ToolUse {
            web_search: 2,
            x_search: 1,
            x_posts: 12,
            x_users: 3,
            server_tools: 3,
            upstream_cost_usd: Some(Decimal::new(1583, 5)),
            ..ToolUse::default()
        }
    );
    assert!(counted.searched_web() && counted.searched_x());

    // Streamed Chat Completions report the usage in the last chunk; a
    // streamed response without counts has its X searches counted by call.
    let chat = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"id": "chat_xai", "object": "chat.completion.chunk", "model": "grok-fixture", "choices": [{"index": 0, "delta": {"content": "fixture"}}]}),
        json!({"id": "chat_xai", "object": "chat.completion.chunk", "model": "grok-fixture", "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12, "cost_in_usd_ticks": 20_000_000u64, "server_side_tool_usage_details": {"web_search_calls": 1}}}),
    );
    let counted = tool_use(chat.as_bytes(), true);
    assert_eq!(counted.web_search, 1);
    assert_eq!(counted.upstream_cost_usd, Some(Decimal::new(2, 3)));

    let calls = sse(&[
        json!({"type": "response.output_item.done", "output_index": 0, "item": {"type": "x_search_call", "id": "xsc_fixture_1", "status": "completed"}}),
        json!({"type": "response.output_item.done", "output_index": 1, "item": {"type": "custom_tool_call", "id": "ctc_fixture_2", "call_id": "xs_fixture_2", "name": "x_semantic_search", "input": "{}"}}),
        json!({"type": "response.completed", "response": {"id": "resp_xai_stream", "object": "response", "status": "completed", "model": "grok-fixture", "output": [], "usage": {"input_tokens": 1, "output_tokens": 1}}}),
    ]);
    let counted = tool_use(&calls, true);
    assert_eq!(counted.x_search, 2);
    assert!(counted.searched_x());
}

#[test]
fn gemini_counts_distinct_grounding_queries_across_chunks() {
    let stream = format!(
        "data: {}\r\n\r\ndata: {}\r\n\r\n",
        json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "fixture"}]}, "groundingMetadata": {"webSearchQueries": ["fixture weather", "fixture news"]}}], "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 2, "totalTokenCount": 12}, "modelVersion": "gemini-fixture", "responseId": "gemini_fixture"}),
        json!({"candidates": [{"content": {"role": "model", "parts": [{"text": " more"}]}, "finishReason": "STOP", "groundingMetadata": {"webSearchQueries": ["fixture news", "fixture sports"], "groundingChunks": [{"web": {"uri": "https://example.invalid/", "title": "Fixture"}}], "searchEntryPoint": {"renderedContent": "<div>fixture</div>"}}}], "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 5, "toolUsePromptTokenCount": 42, "totalTokenCount": 57}, "modelVersion": "gemini-fixture", "responseId": "gemini_fixture"}),
    );
    let counted = tool_use(stream.as_bytes(), true);
    assert_eq!(counted.grounding_queries, 3);
    assert_eq!(counted.tool_prompt_tokens, Some(42));
    assert!(counted.searched_web());
    assert_eq!(counted.evidence, Evidence::Complete);

    // More queries than the projection keeps leave the count partial.
    let queries: Vec<String> = (0..70).map(|i| format!("fixture {i}")).collect();
    let whole = json!({"candidates": [{"content": {"role": "model", "parts": [{"text": "fixture"}]}, "finishReason": "STOP", "groundingMetadata": {"webSearchQueries": queries}}], "usageMetadata": {"promptTokenCount": 1, "candidatesTokenCount": 1}});
    let counted = tool_use(whole.to_string().as_bytes(), false);
    assert_eq!(counted.grounding_queries, 64);
    assert_eq!(counted.evidence, Evidence::Partial);
}

#[test]
fn deepseek_ocr_pages_and_asr_audio_are_read() {
    let ocr = json!({"id": "ocr-fixture", "object": "ocr.result", "created": 1, "purpose": "text_recognition", "page_count": 3, "pages": [{"index": 0, "text": "fixture", "finish_reason": "stop"}], "usage": {"prompt_tokens": 0}});
    assert_eq!(tool_use(ocr.to_string().as_bytes(), false).pages, Some(3));
    let asr = json!({"request_id": "asr-fixture", "text": "fixture", "duration_ms": 1500});
    assert_eq!(
        tool_use(asr.to_string().as_bytes(), false).audio_ms,
        Some(1500)
    );
}

#[test]
fn a_response_cut_short_counts_as_partial() {
    let cut = sse(&[
        json!({"type": "message_start", "message": {"id": "msg_cut", "type": "message", "role": "assistant", "model": "claude-fixture", "content": [], "usage": {"input_tokens": 10, "output_tokens": 1, "server_tool_use": {"web_search_requests": 1}}}}),
    ]);
    let mut observer = Observer::new(true, "identity");
    observer.feed(&cut);
    let mut meter = observer.snapshot(true).meter;
    assert_eq!(meter.tool_use().evidence, Evidence::Complete);
    meter.ended_early = true;
    let counted = meter.tool_use();
    assert_eq!(counted.web_search, 1);
    assert_eq!(counted.evidence, Evidence::Partial);
}
