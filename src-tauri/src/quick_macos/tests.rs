use super::*;
use crate::{
    events::Reason,
    gateway::{
        circuit::{Cause, CircuitState, Health},
        freeze,
        model_health::ModelHealth,
        quota::{Plan, PlanKind, Subscription, Usage},
        wait_budget::PendingRequest,
        CapacityRetry, HandoffWaiting,
    },
};
use chrono::{Local, TimeZone};

fn sample_health() -> Health {
    Health {
        state: CircuitState::Closed,
        failures: 0,
        retry_in: 0,
        cooldown_reason: None,
        probe_in_flight: false,
        available: true,
        revision: 1,
        cause: None,
    }
}

fn empty_quota(id: &str, version: &str) -> QuotaView {
    QuotaView {
        provider_id: id.into(),
        version: version.into(),
        state: "idle".into(),
        source: None,
        checked_at: None,
        success_at: None,
        retry_at: None,
        next_refresh_at: None,
        stale: false,
        error: None,
        key_status: None,
        plans: Vec::new(),
        subscriptions: Vec::new(),
        expires_at: None,
        expires_at_unix: None,
        today: None,
        total_usage: None,
    }
}

fn sample_provider(id: &str, name: &str) -> ProviderView {
    let dir = tempfile::tempdir().unwrap();
    let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
    let home = dir.path().join("codex");
    std::fs::create_dir_all(&home).unwrap();
    gw.edit(
        gateway::Edit::SaveProvider {
            delegate: Default::default(),
            end_on_message_stop: None,
            filter_count_tokens: None,
            buffer_complete_response: None,
            endless_mode: None,
            upstream_retry_seconds: None,
            normal_retry_seconds: None,
            risk_codes: None,
            retry_intensity: None,
            limit_retry_seconds: None,
            limit_rest_seconds: None,
            id: None,
            base_url: "https://api.example.invalid/v1".into(),
            token: "sk-test-token".into(),
            quota_access_token: None,
            name: Some(name.into()),
            quota_off: None,
        },
        &gw.try_view().unwrap().revision,
        &home,
    )
    .unwrap();
    let mut p = gw.try_view().unwrap().providers.remove(0);
    p.id = id.into();
    p
}

#[test]
fn a_state_that_comes_back_while_another_is_drawn_is_drawn_again() {
    let model = |text: &str| CString::new(text).unwrap();
    let drawn = |frames: &mut Frames| frames.take().map(|m| m.to_str().unwrap().to_owned());
    let mut frames = Frames::default();
    assert!(frames.reset(Some(model("a"))).is_some());
    // Told again unchanged, it is not drawn again.
    assert!(!frames.offer(model("a")));
    // Changed and changed back before anything was drawn: neither is it.
    assert!(frames.offer(model("b")));
    assert!(!frames.offer(model("a")));
    assert_eq!(drawn(&mut frames), None);
    // Changed back while the change is being drawn, it follows.
    assert!(frames.offer(model("b")));
    assert_eq!(drawn(&mut frames).as_deref(), Some("b"));
    assert!(frames.offer(model("a")));
    assert_eq!(drawn(&mut frames).as_deref(), Some("a"));
    assert_eq!(drawn(&mut frames), None);

    // Closed with a change still to be drawn, the panel forgets it, and
    // opens with what it is opened with.
    assert!(frames.offer(model("b")));
    assert!(frames.reset(None).is_none());
    assert_eq!(drawn(&mut frames), None);
    assert!(frames.reset(Some(model("b"))).is_some());
    assert!(!frames.offer(model("b")));
    assert!(frames.offer(model("a")));
    assert_eq!(drawn(&mut frames).as_deref(), Some("a"));
}
#[test]
fn freeze_card_derives_tones_labels_and_nonzero_stages() {
    let mut v = freeze::View {
        total: freeze::Status {
            frozen: false,
            draining: 0,
            receiving: 0,
            waiting: 2,
            headers: 0,
            streaming: 1,
            finishing: 0,
            queued: 3,
        },
        partial: false,
        clients: vec![],
        round: 0,
        since: None,
    };
    let unfrozen = derive_freeze_card(Some(&v));
    assert_eq!(unfrozen.tone, "green");
    assert_eq!(unfrozen.label, "未冻结");
    assert_eq!(unfrozen.button_label, "全局冻结");
    assert_eq!(
        unfrozen
            .stages
            .iter()
            .map(|s| (s.name.as_str(), s.count))
            .collect::<Vec<_>>(),
        vec![("等待发送", 2), ("传输中", 1), ("暂存", 3)]
    );

    v.total.frozen = true;
    v.total.draining = 1;
    let draining = derive_freeze_card(Some(&v));
    assert_eq!(draining.tone, "yellow");
    assert_eq!(draining.label, "等待收尾");
    assert!(!draining.disabled);

    v.total.draining = 0;
    let ready = derive_freeze_card(Some(&v));
    assert_eq!(ready.tone, "ice");
    assert_eq!(ready.label, "可休眠");
    assert_eq!(ready.button_label, "解冻");
}

#[test]
fn provider_status_handoff_and_long_waits_match_frontend_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
    let mut view = gw.try_view().unwrap();
    let mut p = sample_provider("p1", "Primary");
    p.queued = true;
    p.health.cause = Some(Cause {
        event_id: "00000000-0000-4000-8000-000000000001".into(),
        code: "STREAM_TIMEOUT".into(),
        upstream_reason: None,
        error_basis: None,
        reason: Reason::UpstreamService,
        status: Some(502),
        ws_close_code: None,
    });
    view.providers = vec![p];
    view.transient_retries = vec![CapacityRetry {
        provider_id: "p1".into(),
        retry_in: 5,
        existing_owner: false,
    }];
    view.handoff_waiting = vec![HandoffWaiting {
        provider_id: "p1".into(),
        state: "awaiting_compaction".into(),
    }];
    view.pending_requests = vec![
        PendingRequest {
            request_id: "r-short".into(),
            provider_id: Some("p1".into()),
            model: Some("claude-sonnet-4-5".into()),
            started_at: 1_700_000_000,
            elapsed_seconds: 61,
            attempt_seconds: 15,
            remaining_seconds: None,
            phase: "buffering".into(),
            received_bytes: Some(735_846),
            bytes_per_second: Some(1_638),
            silent_seconds: Some(4),
        },
        PendingRequest {
            request_id: "r-frozen".into(),
            provider_id: Some("p1".into()),
            model: None,
            started_at: 1_700_000_000,
            elapsed_seconds: 59,
            attempt_seconds: 59,
            remaining_seconds: Some(120),
            phase: "frozen".into(),
            received_bytes: None,
            bytes_per_second: None,
            silent_seconds: None,
        },
        PendingRequest {
            request_id: "r-silent".into(),
            provider_id: Some("p1".into()),
            model: None,
            started_at: 1_700_000_000,
            elapsed_seconds: 90,
            attempt_seconds: 90,
            remaining_seconds: None,
            phase: "buffering".into(),
            received_bytes: Some(512),
            bytes_per_second: Some(0),
            silent_seconds: Some(45),
        },
        PendingRequest {
            request_id: "r-retry".into(),
            provider_id: Some("p1".into()),
            model: None,
            started_at: 1_700_000_000,
            elapsed_seconds: 93,
            attempt_seconds: 23,
            remaining_seconds: Some(27),
            phase: "retry".into(),
            received_bytes: None,
            bytes_per_second: None,
            silent_seconds: None,
        },
    ];

    let card = derive_gateway_card(&view, &HashMap::new(), 1_700_000_100, &HashSet::new());
    assert_eq!(
        card.providers[0].handoff_status.as_deref(),
        Some("待压缩后接管")
    );
    assert_eq!(
        card.providers[0].runtime_alert.as_deref(),
        Some("流超时 · 原线路重试5秒")
    );
    assert_eq!(
        card.providers[0].fault_event_id.as_deref(),
        Some("00000000-0000-4000-8000-000000000001")
    );
    assert_eq!(card.providers[0].priority.as_deref(), Some("P1"));

    // A wait is listed from 60s on: r-short at 61s with buffering ->
    // "缓冲响应"; r-frozen at 59s is not yet.
    // The text counts the attempt in progress and the whole request.
    let waits = &card.long_waits;
    assert_eq!(
        waits
            .iter()
            .map(|w| w.request_id.as_str())
            .collect::<Vec<_>>(),
        ["r-short", "r-silent", "r-retry"]
    );
    assert_eq!(waits[0].phase_text, "缓冲响应");
    assert_eq!(waits[0].timing_text, "本次 15 秒 · 总计 61 秒");
    assert_eq!(waits[2].timing_text, "本次 23 秒 · 总计 93 秒 · 剩余 27 秒");

    // A transfer adds what it has received and its rate, or its silence
    // from five seconds on; a request that is not receiving adds nothing.
    assert_eq!(waits[0].received_text.as_deref(), Some("已收 718.6 KB"));
    assert_eq!(waits[0].rate_text.as_deref(), Some("1.6 KB/s"));
    assert_eq!(waits[1].received_text.as_deref(), Some("已收 512 B"));
    assert_eq!(waits[1].rate_text.as_deref(), Some("静默 45 秒"));
    assert_eq!(waits[2].received_text, None);
    assert_eq!(waits[2].rate_text, None);
    assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");

    // Model-scoped open circuit surfaces stripped gpt-* model label.
    let mut p2 = sample_provider("p2", "Scoped");
    let mut mh = sample_health();
    mh.state = CircuitState::Open;
    mh.available = false;
    mh.retry_in = 12;
    p2.model_health = vec![ModelHealth {
        model: "gpt-5.4-codex".into(),
        health: mh,
    }];
    assert_eq!(provider_status(&p2), "codex · 熔断 · 等待12秒");
}

#[test]
fn quota_card_formats_abbreviations_filters_wallet_placeholders_and_dedups_sub2api() {
    assert!(is_wallet_placeholder_name(Some("钱包余额")));
    assert!(is_wallet_placeholder_name(Some("Wallet Balance")));
    assert!(!is_wallet_placeholder_name(Some("Pro Team")));

    let amount = |remaining: f64, unit: &str| {
        capsule_amount(&Plan {
            remaining: Some(remaining),
            unit: unit.into(),
            ..Plan::default()
        })
    };
    // Two decimals below one; cut off, never rounded up, and not by
    // float error either; no trailing space without a unit.
    assert_eq!(amount(0.917, "USD"), "0.91 USD");
    assert_eq!(amount(1.999, "USD"), "1 USD");
    assert_eq!(amount(0.29, "USD"), "0.29 USD");
    assert_eq!(amount(87_495.917, ""), "87,495");

    let plan = Plan {
        name: "Pro Team".into(),
        remaining: Some(87_495.917),
        used: Some(12_500.0),
        total: Some(100_000.0),
        unit: "USD".into(),
        unlimited: false,
        kind: Some(PlanKind::Subscription),
        reset_at: None,
    };
    let q = QuotaView {
        provider_id: "p1".into(),
        version: "v1".into(),
        state: "ok".into(),
        source: Some("sub2api".into()),
        checked_at: Some(1000),
        success_at: Some(1000),
        retry_at: Some(1050),
        next_refresh_at: Some(1060),
        stale: false,
        error: None,
        key_status: None,
        plans: vec![plan.clone()],
        subscriptions: vec![Subscription {
            name: Some("Pro Team".into()),
            status: Some("active".into()),
            expires_at: None,
            active: Some(true),
            plans: vec![plan],
        }],
        expires_at: None,
        expires_at_unix: None,
        today: Some(Usage {
            requests: Some(1200.0),
            tokens: Some(87_500.0),
            cost: Some(3.25),
        }),
        total_usage: None,
    };
    let card = derive_quota_card(Some(&q), 1020);
    assert_eq!(card.tone, "good");
    assert_eq!(card.subscription_label.as_deref(), Some("Pro Team"));
    assert_eq!(card.compact_value, "87,495 USD");
    assert_eq!(card.headline, "剩余 87,495.917 USD");
    assert!(
        card.refresh_disabled,
        "retryAt > now disables manual refresh"
    );
    assert!(
        card.detail.standalone_plans.is_empty(),
        "Sub2API repeated single-subscription summary must be deduplicated"
    );
    assert_eq!(card.detail.usage_rows.len(), 1);
    assert_eq!(card.detail.usage_rows[0].tokens, "87.5K");
    // Each interface a quota is read from is named as the window names it.
    assert_eq!(card.detail.source_label.as_deref(), Some("Sub2API"));
    for (source, label) in [("newapi", "New API"), ("deepseek", "DeepSeek")] {
        let mut read = q.clone();
        read.source = Some(source.into());
        let card = derive_quota_card(Some(&read), 1020);
        assert_eq!(card.detail.source_label.as_deref(), Some(label));
    }

    // Cycle reset and updated timestamps include seconds (with cross-year prefix when needed),
    // while subscription and key expiries stay date-only.
    let now_dt = chrono::Local
        .with_ymd_and_hms(2026, 11, 29, 14, 5, 9)
        .unwrap();
    let refresh_dt = chrono::Local
        .with_ymd_and_hms(2026, 11, 29, 14, 5, 7)
        .unwrap();
    let reset_same = chrono::Local
        .with_ymd_and_hms(2026, 11, 29, 19, 15, 37)
        .unwrap();
    let reset_next = chrono::Local
        .with_ymd_and_hms(2027, 1, 1, 8, 30, 5)
        .unwrap();
    let mut q2 = q.clone();
    q2.success_at = Some(refresh_dt.timestamp() as u64);
    q2.expires_at = Some(reset_next.to_rfc3339());
    q2.subscriptions[0].expires_at = Some(reset_next.to_rfc3339());
    q2.subscriptions[0].plans = vec![
        Plan {
            name: "5H".into(),
            remaining: Some(5.0),
            used: Some(5.0),
            total: Some(10.0),
            unit: "USD".into(),
            unlimited: false,
            kind: None,
            reset_at: Some(reset_same.to_rfc3339()),
        },
        Plan {
            name: "跨年".into(),
            remaining: Some(5.0),
            used: Some(5.0),
            total: Some(10.0),
            unit: "USD".into(),
            unlimited: false,
            kind: None,
            reset_at: Some(reset_next.to_rfc3339()),
        },
    ];
    let card2 = derive_quota_card(Some(&q2), now_dt.timestamp() as u64);
    assert_eq!(card2.detail.updated_time.as_deref(), Some("14:05:07"));
    assert_eq!(
        card2.detail.subscriptions[0].plans[0].reset_text.as_deref(),
        Some("重置 11/29 19:15:37")
    );
    assert_eq!(
        card2.detail.subscriptions[0].plans[1].reset_text.as_deref(),
        Some("重置 2027/01/01 08:30:05")
    );
    assert_eq!(
        card2.detail.subscriptions[0].expires_text.as_deref(),
        Some("到期 2027/01/01")
    );
    assert_eq!(
        card2.detail.expiry_text.as_deref(),
        Some("Key 到期 2027/01/01")
    );
}

#[test]
fn quota_tone_tiers_and_gateway_power_switch_follow_their_thresholds() {
    let quota = |remaining: f64, total: f64| QuotaView {
        provider_id: "p1".into(),
        version: "v1".into(),
        state: "ok".into(),
        source: None,
        checked_at: Some(1000),
        success_at: Some(1000),
        retry_at: None,
        next_refresh_at: None,
        stale: false,
        error: None,
        key_status: None,
        plans: vec![Plan {
            name: "Fixture".into(),
            remaining: Some(remaining),
            used: None,
            total: Some(total),
            unit: "USD".into(),
            unlimited: false,
            kind: None,
            reset_at: None,
        }],
        subscriptions: vec![],
        expires_at: None,
        expires_at_unix: None,
        today: None,
        total_usage: None,
    };
    for (remaining, tone) in [
        (60.0, "good"),
        (59.0, "normal"),
        (21.0, "normal"),
        (20.0, "warn"),
        (11.0, "warn"),
        (10.0, "critical"),
        (0.0, "critical"),
    ] {
        assert_eq!(
            quota_tone(Some(&quota(remaining, 100.0)), 1000),
            tone,
            "{remaining}"
        );
    }
    // An expired subscription is critical whatever is left.
    let mut expired = quota(90.0, 100.0);
    expired.expires_at_unix = Some(1000);
    assert_eq!(quota_tone(Some(&expired), 999), "good");
    assert_eq!(quota_tone(Some(&expired), 1000), "critical");
    let mut failed = quota(90.0, 100.0);
    failed.state = "error".into();
    assert_eq!(quota_tone(Some(&failed), 1000), "good");
    failed.plans.clear();
    assert_eq!(quota_tone(Some(&failed), 1000), "critical");
    assert_eq!(quota_tone(None, 1000), "neutral");

    // A gateway with no provider still has its switch labelled either way.
    let dir = tempfile::tempdir().unwrap();
    let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
    let mut view = gw.try_view().unwrap();
    let card =
        |view: &gateway::View| derive_gateway_card(view, &HashMap::new(), 1000, &HashSet::new());
    view.running = false;
    view.recovery_pending = false;
    view.providers.clear();
    assert_eq!(card(&view).power_label, "启用网关");
    view.running = true;
    let running = card(&view);
    assert_eq!(
        (running.status_label.as_str(), running.power_label.as_str()),
        ("运行中", "停用网关")
    );
    // Run for pi alone, the gateway has taken nothing over: turning it on
    // takes the client over.
    view.running = false;
    view.pi_only = true;
    let pi_only = card(&view);
    assert!(!pi_only.running);
    assert_eq!(
        (pi_only.status_label.as_str(), pi_only.power_label.as_str()),
        ("仅为 pi 运行", "启用网关")
    );
}

#[test]
fn a_platform_says_how_it_stands_and_what_it_needs_before_it_can_run() {
    let mut view = view_of(vec![sample_provider("p1", "甲")]);
    let card =
        |view: &gateway::View| derive_gateway_card(view, &HashMap::new(), 1000, &HashSet::new());
    let attach_first = |view: &gateway::View| {
        let none = HashSet::new();
        let freeze = freeze::Gate::default().view();
        Snapshot::of(Ok(view), &freeze, &HashMap::new(), &none).attach_first
    };
    view.recovery_pending = false;
    view.mode = "auto".into();
    for (client, name) in [
        (ClientId::Codex, None),
        (ClientId::Grok, Some("Grok")),
        (ClientId::Dsh, Some("DSH")),
    ] {
        view.client_id = client;
        view.running = false;
        assert_eq!(platform_state(&view), "stopped");
        assert_eq!(card(&view).unattached.as_deref(), name);
        assert_eq!(attach_first(&view).as_deref(), name);
        // Run for pi alone it lists its providers, and is still to be taken
        // in before it can be turned on.
        view.pi_only = true;
        assert_eq!(card(&view).unattached, None);
        assert_eq!(attach_first(&view).as_deref(), name);
        view.pi_only = false;
        // One that already runs, or is halfway there, needs something else.
        view.running = true;
        assert_eq!(platform_state(&view), "running");
        assert_eq!(card(&view).unattached, None);
        assert_eq!(attach_first(&view), None);
        view.running = false;
        view.recovery_pending = true;
        assert_eq!(platform_state(&view), "attention");
        assert_eq!(card(&view).unattached, None);
        assert_eq!(attach_first(&view), None);
        view.recovery_pending = false;
    }
    view.pi_only = true;
    assert_eq!(platform_state(&view), "piOnly");
    view.resume_error = Some("fixture failure".into());
    assert_eq!(platform_state(&view), "attention");

    // The one that answered last is marked while it has its turn.
    let last = |view: &gateway::View| card(view).providers[0].last_successful;
    assert!(!last(&view));
    view.last_successful = Some("p1".into());
    assert!(last(&view));
    view.mode = "manual".into();
    assert!(!last(&view));
    view.mode = "auto".into();
    view.providers[0].special_only = true;
    assert!(!last(&view));
    view.providers[0].special_only = false;
    view.providers[0].queued = false;
    assert!(!last(&view));
    view.providers[0].queued = true;

    // One that runs with nobody to send to is to be seen to as well.
    view.resume_error = None;
    view.providers[0].health.available = false;
    assert_eq!(platform_state(&view), "attention");
    view.providers.push(sample_provider("p2", "乙"));
    view.providers[1].queued = false;
    assert_eq!(platform_state(&view), "attention");
    view.providers[1].queued = true;
    view.providers[1].max_concurrency = 1;
    view.providers[1].active_requests = 1;
    view.providers[1].rpm_limited = true;
    assert_eq!(platform_state(&view), "piOnly");
    view.providers[1].special_only = true;
    assert_eq!(platform_state(&view), "attention");
    view.mode = "manual".into();
    view.selected = Some("p2".into());
    assert_eq!(platform_state(&view), "attention");
    view.providers[1].special_only = false;
    assert_eq!(platform_state(&view), "piOnly");
    view.selected = None;
    assert_eq!(platform_state(&view), "attention");
    // One that waits without end is asked again through its rest, unless it
    // turned the request away for good.
    view.selected = Some("p1".into());
    assert_eq!(platform_state(&view), "attention");
    view.providers[0].endless_mode = true;
    view.providers[0].health.cooldown_reason = Some("circuit_open".into());
    assert_eq!(platform_state(&view), "piOnly");
    view.providers[0].health.cooldown_reason = Some("hard_rejection".into());
    assert_eq!(platform_state(&view), "attention");
    view.providers[0].endless_mode = false;
    view.providers[0].health = sample_health();
    // The key it follows may not be there.
    let key = |available| gateway::followed_key::KeyStatus {
        label: String::new(),
        available,
        message: None,
    };
    view.providers[0].account = Some(key(true));
    assert_eq!(platform_state(&view), "piOnly");
    view.providers[0].account = Some(key(false));
    assert_eq!(platform_state(&view), "attention");
    view.providers[0].account = None;
    view.pi_only = false;
    assert_eq!(platform_state(&view), "stopped");
    // A freeze is told of before what runs, and after what is wrong.
    assert_eq!(held_state("running", false), "running");
    assert_eq!(held_state("running", true), "frozen");
    assert_eq!(held_state("attention", true), "attention");
    view.providers.truncate(1);
    view.providers[0].health.available = true;

    // A reset is offered for what it clears, not for a queue that is full.
    let reset = |view: &gateway::View| card(view).providers[0].can_reset;
    assert_eq!(reset(&view), Some(false));
    view.providers[0].health.available = false;
    assert_eq!(reset(&view), Some(true));
}

/// The Swift panel decodes exactly what Rust serializes: every model
/// struct has the same property names on both sides.
#[test]
fn swift_models_declare_the_same_properties_as_the_rust_view_model() {
    fn fields(source: &str, open: &str, keyword: &[&str]) -> Vec<String> {
        let start = source
            .find(open)
            .unwrap_or_else(|| panic!("missing {open}"));
        let body = &source[start..];
        let body = &body[..body.find("\n}").expect("struct end")];
        body.lines()
            .skip(1)
            .filter_map(|line| {
                let line = line.strip_prefix("    ")?;
                let rest = keyword.iter().find_map(|k| line.strip_prefix(k))?;
                let (name, kind) = rest.split_once(':')?;
                // A Swift computed property opens a block; it is not decoded.
                (!kind.contains('{') && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
                    .then(|| name.to_owned())
            })
            .collect()
    }
    let camel = |name: &str| {
        let mut out = String::new();
        let mut upper = false;
        for c in name.chars() {
            if c == '_' {
                upper = true;
            } else if std::mem::take(&mut upper) {
                out.extend(c.to_uppercase());
            } else {
                out.push(c);
            }
        }
        out
    };
    // The cards are in the model, what the panel adds around them is here.
    let rust = concat!(
        include_str!("../quick_model.rs"),
        include_str!("../quick_macos.rs")
    );
    let swift = include_str!("../../native/quick_panel.swift");
    let names = [
        "FreezeStageModel",
        "FreezeCardModel",
        "ClientTabModel",
        "AbsentModel",
        "InstanceTabModel",
        "LongWaitModel",
        "QuotaPlanRowModel",
        "QuotaSubscriptionDetailModel",
        "QuotaUsageRowModel",
        "QuotaDetailModel",
        "QuotaCardModel",
        "ProviderCardModel",
        "GatewayCardModel",
        "ControlsCardModel",
        "SpeedDialModel",
        "SpeedMarkModel",
        "SpeedCardModel",
        "QuickPanelViewModel",
    ];
    for name in names {
        let mut ours: Vec<_> = fields(rust, &format!("pub struct {name} {{"), &["pub "])
            .iter()
            .map(|f| camel(f))
            .collect();
        let mut theirs = fields(swift, &format!("struct {name}: "), &["let ", "var "]);
        assert!(!ours.is_empty(), "{name}");
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs, "{name}");
    }
    // Every Codable model in the Swift file is covered above.
    let declared = swift
        .lines()
        .filter(|l| l.starts_with("struct ") && l.contains("Codable"))
        .count();
    assert_eq!(declared, names.len());
}

#[test]
fn the_instances_are_there_with_a_server_and_what_is_absent_says_why() {
    let state = |active: &str, status, error: Option<&str>| InstanceState {
        revision: "r".into(),
        active: active.into(),
        machines: vec![instances::Machine {
            id: "m1".into(),
            name: "fixture".into(),
            kind: Default::default(),
            ssh_host: "example.invalid".into(),
            fallback_host: None,
            use_sudo: true,
        }],
        connection: instances::Connection {
            status,
            version: None,
            error: error.map(str::to_owned),
            unsupported: Vec::new(),
        },
    };
    assert_eq!(instance_tabs(None), []);
    let alone = InstanceState {
        machines: Vec::new(),
        ..state(instances::LOCAL, instances::Status::Local, None)
    };
    assert_eq!(instance_tabs(Some(&alone)), []);

    let offline = state("m1", instances::Status::Offline, Some("fixture failure"));
    let shown: Vec<_> = instance_tabs(Some(&offline))
        .into_iter()
        .map(|tab| (tab.id, tab.label, tab.selected))
        .collect();
    assert_eq!(
        shown,
        [
            (instances::LOCAL.into(), "本机".into(), false),
            ("m1".into(), "fixture".into(), true)
        ]
    );
    let absent = |state, error: Option<&str>| {
        let absent = absence(state, error.map(str::to_owned));
        (absent.title, absent.detail, absent.busy, absent.retry)
    };
    // What was said of a server before it went away gives way to why it did.
    assert_eq!(
        absent(Some(&offline), Some("读取失败")),
        ("离线".into(), Some("fixture failure".into()), false, true)
    );

    let connecting = state("m1", instances::Status::Connecting, None);
    assert_eq!(
        absent(Some(&connecting), None),
        ("连接中…".into(), None, true, false)
    );
    let connected = state("m1", instances::Status::Connected, None);
    for here in [None, Some(&alone), Some(&connected)] {
        assert_eq!(
            absent(here, None),
            ("正在读取供应商…".into(), None, true, false)
        );
        assert_eq!(
            absent(here, Some("读取失败")),
            (
                "无法读取供应商".into(),
                Some("读取失败".into()),
                false,
                true
            )
        );
    }

    // This machine is always there, and a server once it is connected.
    assert!(reached(None));
    assert!(reached(Some(&alone)));
    assert!(reached(Some(&connected)));
    assert!(!reached(Some(&connecting)));
}

#[test]
fn every_platform_has_a_tab_unless_the_instance_shown_hides_it() {
    use ClientId::{Agy, Claude, Codex, Dsh, Grok, Pi};
    let mut prefs = quick::Preferences {
        selected_client: Some(Pi),
        ..Default::default()
    };
    let there = InstanceState {
        revision: "r".into(),
        active: "m1".into(),
        machines: Vec::new(),
        connection: instances::Connection {
            status: instances::Status::Connecting,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    };
    let every = [Codex, Claude, Agy, Grok, Dsh, Pi];
    assert_eq!(shown_clients(&prefs, None), every);
    assert_eq!(shown_clients(&prefs, Some(&there)), every);
    assert_eq!(
        every.map(quick_client_label),
        ["Codex", "Claude", "agy", "Grok", "DSH", "pi"]
    );
    // pi chosen here falls to a platform the server shows, and stays the
    // choice for an instance that shows it.
    let hidden = &mut prefs.hidden_clients_by_instance;
    hidden.insert("m1".into(), vec![Codex, Claude, Pi]);
    assert_eq!(shown_clients(&prefs, Some(&there)), [Agy, Grok, Dsh]);
    assert_eq!(
        shown_client(&prefs, &shown_clients(&prefs, Some(&there))),
        Some(Agy)
    );
    assert_eq!(shown_client(&prefs, &shown_clients(&prefs, None)), Some(Pi));
    assert_eq!(shown_client(&prefs, &[]), None);
}

#[test]
fn pi_has_a_dial_of_its_own_where_it_is_shown() {
    let mut speed = Speed::idle(0);
    speed.total = Rate {
        cost_per_hour: "3.5".into(),
        level: 0.4,
        unpriced: false,
    };
    speed
        .clients
        .iter_mut()
        .find(|named| named.id == "pi")
        .unwrap()
        .rate = Rate {
        cost_per_hour: "3.5".into(),
        level: 0.4,
        unpriced: false,
    };
    let prefs = quick::Preferences::default();
    let card = derive_speed_card(&speed, &shown_clients(&prefs, None));
    let pi = card.clients.last().unwrap();
    assert_eq!(
        (pi.id.as_str(), pi.label.as_str(), pi.reading.as_str()),
        ("pi", "pi", "$3.50")
    );
    assert_eq!((pi.exact.as_str(), pi.level), ("$3.5/h", 0.4));
    assert!(card.clients[..5].iter().all(|dial| dial.level == 0.0));

    let prefs = quick::Preferences {
        hidden_clients: vec![ClientId::Pi],
        ..Default::default()
    };
    let card = derive_speed_card(&speed, &shown_clients(&prefs, None));
    assert_eq!(card.clients.len(), 5);
    assert!(card.clients.iter().all(|dial| dial.id != "pi"));
    // What pi spends is still part of the total.
    assert_eq!(card.total.exact, "$3.5/h");
}

#[test]
fn turning_pis_gateway_on_or_choosing_its_provider_asks_for_no_reopening() {
    assert_eq!(
        power_notice(ClientId::Pi, true),
        "已接入，在 pi 的 /model 选择 vela 模型"
    );
    assert_eq!(power_notice(ClientId::Pi, false), "已停用");
    assert_eq!(
        power_notice(ClientId::Agy, false),
        "已停用，新运行的 agy 恢复直连"
    );
    assert_eq!(
        power_notice(ClientId::Claude, true),
        "配置已切换，请重新打开 Claude Code"
    );
    assert_eq!(
        select_notice(ClientId::Pi, false, false),
        "已选择供应商，启用网关后生效"
    );
    assert_eq!(
        select_notice(ClientId::Pi, true, false),
        "供应商已切换，新请求已生效"
    );
    assert_eq!(
        select_notice(ClientId::Dsh, false, false),
        "已选择供应商，可在接入面板启用路由"
    );
    assert_eq!(
        select_notice(ClientId::Codex, false, false),
        "配置已切换，请重新打开 Codex"
    );
    // A provider goes into Claude Code's settings as it is chosen, unless
    // Claude Code is left signed in to Anthropic.
    assert_eq!(
        select_notice(ClientId::Claude, false, false),
        "配置已切换，请重新打开 Claude Code"
    );
    assert_eq!(
        select_notice(ClientId::Claude, false, true),
        "已选择供应商，启用网关后生效"
    );
    assert_eq!(
        select_notice(ClientId::Claude, true, true),
        "供应商已切换，新请求已生效"
    );
}

#[test]
fn every_platform_of_the_panel_has_a_colour_of_its_own_in_swift() {
    let swift = include_str!("../../native/quick_panel.swift");
    // Codex has the one that is there without a name.
    for client in ALL_CLIENTS.iter().filter(|id| **id != ClientId::Codex) {
        let id = serde_json::to_value(client).unwrap();
        let case = format!("case {id}: return pick(");
        assert_eq!(swift.matches(&case).count(), 1, "{case}");
    }
}

#[test]
fn the_speed_card_reads_every_shown_client_and_all_of_them_together() {
    let rate = |per_hour: &str, level: f64, unpriced: bool| Rate {
        cost_per_hour: per_hour.into(),
        level,
        unpriced,
    };
    let mut speed = Speed::idle(0);
    speed.total = rate("123.4567", 0.93, false);
    for (id, read) in [
        ("codex", rate("0.4249", 0.15, false)),
        ("claude", rate("12.3449", 0.59, false)),
        ("antigravity", rate("110.5", 0.91, false)),
        ("grok", rate("0", 0.0, true)),
    ] {
        speed
            .clients
            .iter_mut()
            .find(|named| named.id == id)
            .unwrap()
            .rate = read;
    }
    // DSH is hidden: it has no dial, and is still part of the total.
    let card = derive_speed_card(
        &speed,
        &[
            ClientId::Codex,
            ClientId::Claude,
            ClientId::Agy,
            ClientId::Grok,
        ],
    );
    let dial = |id: &str, label: &str, reading: &str, unit: &str, exact: &str, level: f64| {
        SpeedDialModel {
            id: id.into(),
            label: label.into(),
            reading: reading.into(),
            unit: unit.into(),
            exact: exact.into(),
            level,
        }
    };
    assert_eq!(
        card.total,
        dial("", "总速率", "$123", "/h", "$123.4567/h", 0.93)
    );
    assert_eq!(
        card.clients,
        [
            dial("codex", "Codex", "$0.42", "/h", "$0.4249/h", 0.15),
            dial("claude", "Claude", "$12.3", "/h", "$12.3449/h", 0.59),
            dial("agy", "agy", "$111", "/h", "$110.5/h", 0.91),
            dial("grok", "Grok", "未定价", "", "未定价", 0.0),
        ]
    );
    assert_eq!(
        card.marks
            .iter()
            .map(|mark| (mark.label.as_str(), mark.level))
            .collect::<Vec<_>>(),
        speed
            .dial
            .iter()
            .map(|mark| (mark.label.as_str(), mark.level))
            .collect::<Vec<_>>()
    );
    assert_eq!(card.marks.len(), 4);
    assert!(!card.idle);
    // What has no price is spent all the same.
    speed.total = rate("0", 0.0, true);
    assert!(!derive_speed_card(&speed, &ALL_CLIENTS).idle);

    assert!(card.read);

    // Before anything was read every dial rests.
    let resting = derive_speed_card(&Speed::idle(0), &ALL_CLIENTS);
    assert!(resting.idle);
    assert_eq!(
        resting.total,
        dial("", "总速率", "$0.00", "/h", "$0/h", 0.0)
    );
    assert_eq!(
        resting
            .clients
            .iter()
            .map(|dial| (dial.label.as_str(), dial.reading.as_str(), dial.level))
            .collect::<Vec<_>>(),
        [
            ("Codex", "$0.00", 0.0),
            ("Claude", "$0.00", 0.0),
            ("agy", "$0.00", 0.0),
            ("Grok", "$0.00", 0.0),
            ("DSH", "$0.00", 0.0),
            ("pi", "$0.00", 0.0),
        ]
    );
}

#[test]
fn a_servers_cards_are_shown_with_what_only_this_panel_knows() {
    let mut cards: Snapshot = serde_json::from_value(server_answer()).unwrap();
    lay_over(&mut cards, &HashSet::from(["b".to_owned()]));
    let waits = &cards.gateway.as_ref().unwrap().long_waits;
    // The start is told in this machine's time, not the server's.
    let here = Local.timestamp_opt(0, 0).single().expect("epoch");
    assert_eq!(
        waits[0].started_at_text,
        here.format("%H:%M:%S").to_string()
    );
    assert_eq!((waits[0].cancelling, waits[1].cancelling), (false, true));
    assert_eq!(cards.resume_error.as_deref(), Some("上次未恢复"));
    // It does not say how its other platforms stand, nor whether a reset
    // would do anything: without an alert there is nothing to reset.
    assert_eq!(cards.platform(ClientId::Codex), None);
    // That it froze them all it says, of which it tells its platforms later.
    cards.platforms = vec![PlatformModel {
        id: "claude".into(),
        state: "attention".into(),
    }];
    cards.freeze.frozen = true;
    let stands = |id| cards.platform(id);
    assert_eq!(stands(ClientId::Codex).as_deref(), Some("frozen"));
    assert_eq!(stands(ClientId::Claude).as_deref(), Some("attention"));
    assert_eq!(
        cards.gateway.as_ref().unwrap().providers[0].can_reset,
        Some(false)
    );
    assert!(!cards.gateway.as_ref().unwrap().providers[0].last_successful);

    let mut agy = server_answer();
    agy["gateway"]["clientId"] = json!("agy");
    agy["gateway"]["providers"][0]["runtimeAlert"] = json!("冷却 3 秒");
    let mut agy: Snapshot = serde_json::from_value(agy).unwrap();
    lay_over(&mut agy, &HashSet::new());
    let agy = agy.gateway.unwrap();
    assert_eq!(agy.providers[0].can_reset, Some(true));
    assert!(agy.power_blocked.is_some());

    // The oldest server the panel shows and one of a later version: what
    // it adds is not this panel's to read.
    let mut later = server_answer();
    later["gateway"]["added"] = json!(1);
    assert!(serde_json::from_value::<Snapshot>(later).is_ok());
    let unread = json!({
        "freeze": server_answer()["freeze"],
        "gateway": null,
        "error": "读取失败",
        "configRevision": null,
        "recoveryPending": false,
    });
    let unread: Snapshot = serde_json::from_value(unread).unwrap();
    assert!(unread.gateway.is_none() && unread.resume_error.is_none());
}

#[test]
fn a_servers_freeze_is_told_as_the_servers() {
    let told = |frozen: bool, draining: usize| {
        let gate = freeze::Gate::default();
        gate.set(frozen).unwrap();
        let mut view = gate.view();
        view.total.draining = draining;
        let mut card = derive_freeze_card(Some(&view));
        // So an earlier version has it.
        card.disabled = draining > 0;
        let card = server_freeze(Some(&card), "example");
        (card.tone, card.label, card.button_label, card.disabled)
    };
    let said = |tone: &str, label: &str, button: &str, disabled| {
        (tone.into(), label.into(), button.into(), disabled)
    };
    assert_eq!(
        told(false, 0),
        said("green", "未冻结", "冻结 example", false)
    );
    assert_eq!(told(true, 0), said("ice", "已冻结", "解冻 example", false));
    assert_eq!(
        told(true, 1),
        said("yellow", "等待收尾", "解冻 example", false)
    );
    let unread = server_freeze(None, "example");
    assert_eq!(unread.button_label, "冻结 example");
    assert!(unread.disabled);
}

#[test]
fn a_long_wait_is_told_by_when_it_ends() {
    let noon = Local.with_ymd_and_hms(2026, 12, 31, 12, 0, 0).unwrap();
    let noon = noon.timestamp();
    let told = |line: &str, now: i64| by_the_clock(line, now, &mut None);
    for (line, said) in [
        (
            "熔断 · 额度已耗尽 · 等待121秒",
            "熔断 · 额度已耗尽 · 等待至 12:02",
        ),
        ("限流 429 · 等待120秒", "限流 429 · 等待120秒"),
        (
            "临时限流 · 原供应商等待3600秒 · 正在核验额度",
            "临时限流 · 原供应商等待至 13:00 · 正在核验额度",
        ),
        (
            "单供应商保护 · 冷却43200秒",
            "单供应商保护 · 冷却至 01/01 00:00",
        ),
        ("WS 断开 · 重连500秒", "WS 断开 · 将于 12:08 重连"),
        (
            "上游波动 · 原线路重试600秒",
            "上游波动 · 原线路将于 12:10 重试",
        ),
        (
            "熔断 · 首字超时 · 待请求探测",
            "熔断 · 首字超时 · 待请求探测",
        ),
    ] {
        assert_eq!(told(line, noon), said);
    }
    // Read a moment later it still ends when it did, unless it was put off.
    let mut last = None;
    assert_eq!(
        by_the_clock("等待180秒", noon - 1, &mut last),
        "等待至 12:02"
    );
    assert_eq!(by_the_clock("等待180秒", noon, &mut last), "等待至 12:02");
    assert_eq!(
        by_the_clock("等待180秒", noon + 60, &mut last),
        "等待至 12:04"
    );

    let mut answer = server_answer();
    answer["gateway"]["providers"][0]["runtimeAlert"] = json!("熔断 · 等待7200秒");
    let mut cards: Snapshot = serde_json::from_value(answer).unwrap();
    let mut ends = HashMap::new();
    tell_ends(cards.gateway.as_mut(), &mut ends);
    let gateway = cards.gateway.unwrap();
    let alert = gateway.providers[0].runtime_alert.as_deref().unwrap();
    assert!(alert.starts_with("熔断 · 等待至 "), "{alert}");
    assert!(ends.contains_key("p1"));
}

/// What a server of v0.65.0 answers.
fn server_answer() -> Value {
    let mut answer: Value = serde_json::from_str(
        r#"{
            "freeze": {
                "tone": "green", "label": "未冻结", "buttonLabel": "全局冻结",
                "frozen": false, "disabled": false, "error": null,
                "stages": [{ "name": "接收中", "count": 1 }]
            },
            "gateway": {
                "clientId": "codex", "revision": "r1", "running": true,
                "statusLabel": "运行中", "mode": "auto", "modeLabel": "自动",
                "powerLabel": "停用网关", "waitingBadge": null, "longWaits": [],
                "providers": [{
                    "id": "p1", "name": "甲", "priority": "P1", "specialOnly": false,
                    "selected": false, "selectLabel": "选择", "handoffStatus": null,
                    "runtimeAlert": null, "faultEventId": null, "faultProviderId": null,
                    "showCodexPolicies": true, "showNewThreads": true,
                    "handoffAfterCompaction": false, "takeNewThreads": false,
                    "concurrencyLabel": "并发 0/∞", "maxConcurrency": 0,
                    "rpmLabel": "RPM 0/∞", "maxRpm": 0, "queued": true,
                    "queueLabel": "已入队", "canMoveUp": false, "canMoveDown": false,
                    "quotaOff": false,
                    "quota": {
                        "tone": "neutral", "subscriptionLabel": null, "compactValue": "—",
                        "headline": "未查询", "refreshDisabled": false, "loading": false,
                        "hasError": false, "refreshTitle": "刷新额度",
                        "detail": {
                            "keyOnlyBanner": null, "headline": "未查询",
                            "sourceLabel": null, "updatedTime": null, "updatedTitle": null,
                            "keyWarning": null, "errorText": null, "subscriptions": [],
                            "standaloneUnit": null, "standalonePlans": [],
                            "expiryText": null, "usageRows": []
                        }
                    }
                }]
            },
            "error": null, "resumeError": "上次未恢复",
            "configRevision": "c1", "recoveryPending": false
        }"#,
    )
    .unwrap();
    answer["gateway"]["longWaits"] = ["a", "b"]
        .map(|id| {
            json!({
                "requestId": id, "startedAt": 0, "providerName": "甲", "model": "m",
                "startedAtText": "server", "phaseText": "等待首字节",
                "timingText": "本次 70 秒 · 总计 70 秒", "cancelling": false,
                "receivedText": null, "rateText": null,
            })
        })
        .to_vec()
        .into();
    answer
}

#[test]
fn a_limit_is_a_whole_number_up_to_100000() {
    assert_eq!(validate_limit_input("0").unwrap(), 0);
    assert_eq!(validate_limit_input("100000").unwrap(), 100_000);
    assert!(validate_limit_input("100001").is_err());
    assert!(validate_limit_input("-1").is_err());
    assert!(validate_limit_input("12.5").is_err());
}

fn view_of(providers: Vec<ProviderView>) -> gateway::View {
    let dir = tempfile::tempdir().unwrap();
    let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
    let mut view = gw.try_view().unwrap();
    view.providers = providers;
    view
}

#[test]
fn a_quota_is_asked_for_when_the_gateways_service_says_and_nothing_holds_it_back() {
    let provider = |id: &str, next_refresh_at: Option<u64>| {
        let mut p = sample_provider(id, id);
        p.quota_version = "v1".into();
        p.quota = next_refresh_at.map(|at| QuotaView {
            next_refresh_at: Some(at),
            ..empty_quota(id, "v1")
        });
        p
    };
    let key = |id: &str, version: &str| (ClientId::Codex, id.to_owned(), version.to_owned());
    // One whose quota is off has none to ask for, whatever was read of it
    // before.
    let mut off = provider("off", Some(1_050));
    off.quota_off = true;
    let mut view = view_of(vec![
        provider("new", None),
        provider("due", Some(1_100)),
        provider("later", Some(1_200)),
        off,
    ]);
    let mut held = HashMap::new();
    assert_eq!(
        due_quotas(&view, &held, 1_100),
        (vec![key("new", "v1"), key("due", "v1")], Some(1_200))
    );
    // One being asked for is not asked for again, one just refused waits,
    // and what the provider is asked with now is held back by neither.
    held.insert(key("new", "v1"), u64::MAX);
    held.insert(key("due", "v1"), 1_105);
    assert_eq!(due_quotas(&view, &held, 1_100), (Vec::new(), Some(1_105)));
    view.providers[0].quota_version = "v2".into();
    assert_eq!(due_quotas(&view, &held, 1_100).0, [key("new", "v2")]);
    assert_eq!(due_quotas(&view_of(Vec::new()), &held, 1_100).1, None);
}

#[test]
fn a_quota_that_cannot_be_asked_for_says_why_beside_what_was_last_read() {
    let mut p = sample_provider("p1", "Primary");
    p.quota_version = "v1".into();
    p.quota = Some(QuotaView {
        state: "ok".into(),
        checked_at: Some(950),
        success_at: Some(950),
        ..empty_quota("p1", "v1")
    });
    let refusal = |version: &str| QuotaRefusal {
        version: version.into(),
        message: "尚未设置 Key".into(),
        at: 1_000,
    };
    let shown = refused_quota(&p, &refusal("v1")).unwrap();
    assert_eq!((shown.state.as_str(), shown.stale), ("error", true));
    assert_eq!(shown.error.as_deref(), Some("尚未设置 Key"));
    assert_eq!(shown.success_at, Some(950));
    // Asked for since, or asked with something else now, it is no longer so.
    assert!(refused_quota(&p, &refusal("v0")).is_none());
    p.quota.as_mut().unwrap().checked_at = Some(1_001);
    assert!(refused_quota(&p, &refusal("v1")).is_none());
    p.quota = None;
    let shown = refused_quota(&p, &refusal("v1")).unwrap();
    assert!(!shown.stale);

    let refused = HashMap::from([("p1".to_owned(), shown)]);
    let card = derive_gateway_card(&view_of(vec![p]), &refused, 1_000, &HashSet::new());
    assert!(card.providers[0].quota.has_error);
}

#[test]
fn the_panel_is_drawn_again_only_when_something_on_it_moves() {
    let waiting = |elapsed: u64, phase: &str| PendingRequest {
        request_id: "r".into(),
        provider_id: None,
        model: None,
        started_at: 0,
        elapsed_seconds: elapsed,
        attempt_seconds: elapsed,
        remaining_seconds: None,
        phase: phase.into(),
        received_bytes: None,
        bytes_per_second: None,
        silent_seconds: None,
    };
    let seconds = |view: &gateway::View| next_tick(view, 1_000).map(|d| d.as_secs());
    let mut view = view_of(vec![sample_provider("p1", "Primary")]);
    assert_eq!(seconds(&view), None);
    // A wait is shown from its sixtieth second and counts from then on;
    // one put away does not.
    view.pending_requests = vec![waiting(12, "headers"), waiting(300, "frozen")];
    assert_eq!(seconds(&view), Some(48));
    view.pending_requests[0].elapsed_seconds = 60;
    assert_eq!(seconds(&view), Some(1));
    view.pending_requests.clear();
    // A refused quota may be asked for again from its time on.
    view.providers[0].quota = Some(QuotaView {
        retry_at: Some(1_015),
        ..empty_quota("p1", "v1")
    });
    assert_eq!(seconds(&view), Some(15));
    view.providers[0].rpm_limited = true;
    assert_eq!(seconds(&view), Some(1));
    view.providers[0].rpm_limited = false;
    view.providers[0].quota.as_mut().unwrap().retry_at = Some(900);
    assert_eq!(seconds(&view), None);
    view.transient_retries = vec![CapacityRetry {
        provider_id: "p1".into(),
        retry_in: 5,
        existing_owner: false,
    }];
    assert_eq!(seconds(&view), Some(1));
}

#[test]
fn a_row_tells_a_quota_turned_off_and_a_provider_that_takes_only_what_it_takes_over() {
    let dir = tempfile::tempdir().unwrap();
    let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
    let mut view = gw.try_view().unwrap();
    let provider = |id: &str, queued: bool, special_only: bool| {
        let mut p = sample_provider(id, id);
        p.queued = queued;
        p.special_only = special_only;
        p
    };
    view.providers = vec![
        provider("first", true, false),
        provider("taker", true, true),
        provider("idle", false, true),
        provider("second", true, false),
    ];
    view.providers[3].quota_off = true;
    let card = derive_gateway_card(&view, &HashMap::new(), 1_000, &HashSet::new());
    let rows: Vec<_> = card
        .providers
        .iter()
        .map(|p| {
            (
                p.id.as_str(),
                p.priority.as_deref(),
                p.special_only,
                p.quota_off,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("first", Some("P1"), false, false),
            // Queued for what it takes over alone, it has no place among
            // the priorities, which go on past it.
            ("taker", None, true, false),
            // Out of the queue it takes nothing, and still cannot be the
            // provider chosen: it is marked all the same.
            ("idle", None, true, false),
            ("second", Some("P2"), false, true),
        ]
    );
    // The row's main action reads as the web panel's does.
    let labels = |card: &GatewayCardModel| -> Vec<_> {
        let rows = card.providers.iter();
        rows.map(|p| (p.queue_label.clone(), p.select_label.clone()))
            .collect()
    };
    let row = |queue: &str, select: &str| (queue.to_owned(), select.to_owned());
    assert_eq!(
        labels(&card),
        [
            row("已入队", "选择"),
            row("已入队", "选择"),
            row("未入队", "选择"),
            row("已入队", "选择"),
        ]
    );
    view.mode = "manual".into();
    view.selected = Some("second".into());
    let manual = derive_gateway_card(&view, &HashMap::new(), 1_000, &HashSet::new());
    assert_eq!(labels(&manual)[3], row("已入队", "已选择"));
    // One that takes no ordinary request is handed no thread, so it has
    // neither of the switches that hand one over.
    let policies: Vec<_> = card
        .providers
        .iter()
        .map(|p| p.show_codex_policies && p.show_new_threads)
        .collect();
    assert_eq!(policies, [true, false, false, true]);
}

fn shown(text: &str) -> Option<String> {
    Some(text.to_owned())
}
const SHORT: Duration = Duration::from_millis(1);

#[test]
fn a_resume_notice_is_shown_in_its_own_tab_once_and_for_a_while() {
    let start = Instant::now();
    let notice = "DSH 受管路由已被移除，已保留当前文件";
    let dsh = (None::<String>, ClientId::Dsh);
    let codex = (None::<String>, ClientId::Codex);
    let mut messages = Messages::default();
    // One drawing of a tab whose gateway has `notice` to say, or nothing.
    let mut draw = |tab: &Tab, notice: Option<&str>, at: Instant| {
        messages.stand(Speaker::Resume(tab.clone()), notice);
        messages.banner(Some(tab.clone()), at)
    };

    // The tab of a client that came back has nothing to say.
    assert_eq!(draw(&codex, None, start), (None, false));
    // DSH's tab says what stopped DSH, from when it is first shown.
    let put_up = start + Duration::from_secs(60);
    assert_eq!(draw(&dsh, Some(notice), put_up), (shown(notice), true));
    // Another client's tab never says it, whichever is shown when.
    assert_eq!(draw(&codex, None, put_up), (None, false));
    // It is still up just before its time, without being scheduled again,
    // and gone once the time is up, with nothing for the user to do.
    let over = put_up + ERROR_TTL;
    assert_eq!(
        draw(&dsh, Some(notice), over - SHORT),
        (shown(notice), false)
    );
    assert_eq!(draw(&dsh, Some(notice), over), (None, false));
    let later = put_up + Duration::from_secs(3600);
    assert_eq!(draw(&dsh, Some(notice), later), (None, false));
    // The same client on a server is another tab, with a time of its own.
    let there = (Some("srv-a".to_owned()), ClientId::Dsh);
    assert_eq!(draw(&there, Some(notice), later), (shown(notice), true));
    // Started or stopped since, the client says nothing; what next stops
    // it is told anew, though it reads the same.
    assert_eq!(draw(&dsh, None, later), (None, false));
    assert_eq!(draw(&dsh, Some(notice), later), (shown(notice), true));
}

#[test]
fn a_resume_notice_waits_for_the_banner_and_then_has_all_of_its_time() {
    let start = Instant::now();
    let notice = "DSH 受管路由已被移除，已保留当前文件";
    let draw = |messages: &mut Messages, startup: Option<&str>, at: Instant| {
        let tab = (None::<String>, ClientId::Dsh);
        messages.stand(Speaker::Startup, startup);
        messages.stand(Speaker::Resume(tab.clone()), Some(notice));
        messages.banner(Some(tab), at)
    };

    // Both are there as the panel opens. What Vela found wrong as it
    // started is put up; DSH's notice waits, and its time does not run.
    let startup = "远程控制未能开启";
    let mut messages = Messages::default();
    let m = &mut messages;
    assert_eq!(draw(m, Some(startup), start), (shown(startup), true));
    let freed = start + ERROR_TTL;
    assert_eq!(
        draw(m, Some(startup), freed - SHORT),
        (shown(startup), false)
    );
    // That one gone after its time, the banner is the notice's, for the
    // whole of its own. Neither is said again.
    assert_eq!(draw(m, Some(startup), freed), (shown(notice), true));
    let over = freed + ERROR_TTL;
    assert_eq!(draw(m, Some(startup), over - SHORT), (shown(notice), false));
    assert_eq!(draw(m, Some(startup), over), (None, false));

    // A failure that comes up while the notice is shown cuts that showing
    // short: it is none, and the notice has its time over again.
    let mut messages = Messages::default();
    let m = &mut messages;
    assert_eq!(draw(m, None, start), (shown(notice), true));
    let failed_at = start + Duration::from_secs(2);
    let freed = failed_at + ERROR_TTL;
    m.say(Speaker::Action, "切换失败".into(), freed);
    assert_eq!(draw(m, None, failed_at), (shown("切换失败"), false));
    assert_eq!(draw(m, None, freed), (shown(notice), true));
    let over = freed + ERROR_TTL;
    assert_eq!(draw(m, None, over - SHORT), (shown(notice), false));
    assert_eq!(draw(m, None, over), (None, false));
    // One that comes up once the notice has had its time brings nothing
    // back.
    m.say(Speaker::Action, "切换失败".into(), over + ERROR_TTL);
    assert_eq!(draw(m, None, over).0, shown("切换失败"));
    assert_eq!(draw(m, None, over + ERROR_TTL), (None, false));
}

#[test]
fn a_banner_put_away_does_not_come_back_and_the_next_has_its_turn() {
    let now = Instant::now();
    let tab = Some((None::<String>, ClientId::Codex));
    let mut messages = Messages::default();
    messages.stand(
        Speaker::Resume(tab.clone().unwrap()),
        shown("上次未恢复").as_deref(),
    );
    messages.say(Speaker::Action, "切换失败".into(), now + ERROR_TTL);
    assert_eq!(messages.banner(tab.clone(), now).0, shown("切换失败"));
    messages.dismiss_banner(now);
    assert_eq!(messages.banner(tab.clone(), now).0, shown("上次未恢复"));
    messages.dismiss_banner(now);
    assert_eq!(messages.banner(tab, now), (None, false));
}

#[test]
fn what_was_found_wrong_at_the_start_is_said_once_and_gives_way_to_an_action() {
    let start = Instant::now();
    let draw = |messages: &mut Messages, startup: Option<&str>, at: Instant| {
        messages.stand(Speaker::Startup, startup);
        messages.banner(None, at).0
    };
    let link = Some("无法关联 vela:// 链接");
    let control = Some("远程控制未能开启");
    let mut messages = Messages::default();
    let m = &mut messages;
    assert_eq!(draw(m, None, start), None);
    assert_eq!(draw(m, link, start).as_deref(), link);
    // Another takes its place and has a time of its own; once collected
    // by the main window it goes at once.
    let later = start + Duration::from_secs(5);
    assert_eq!(draw(m, control, later).as_deref(), control);
    assert_eq!(draw(m, control, start + ERROR_TTL).as_deref(), control);
    assert_eq!(draw(m, None, later), None);

    // An action takes it away for good, and its failure goes before it.
    assert_eq!(draw(m, link, start).as_deref(), link);
    m.clear_banner(start);
    assert_eq!(draw(m, link, start), None);
    m.say(Speaker::Action, "切换失败".into(), start + ERROR_TTL);
    assert_eq!(draw(m, control, start), shown("切换失败"));
    assert_eq!(draw(m, control, start + ERROR_TTL).as_deref(), control);
}

#[test]
fn a_message_goes_after_its_own_time_and_a_newer_one_stays_for_its_own() {
    let start = Instant::now();
    let mut m = Messages::default();
    for speaker in [Speaker::Action, Speaker::Limit, Speaker::Notice] {
        m.say(speaker.clone(), "first".into(), start + ERROR_TTL);
        let second = start + Duration::from_secs(2) + ERROR_TTL;
        m.say(speaker.clone(), "second".into(), second);
        assert_eq!(m.said(&speaker, second - SHORT), shown("second"));
        assert_eq!(m.said(&speaker, second), None);
        m.hush(&speaker);
        assert_eq!(m.said(&speaker, start), None);
    }
}

#[test]
fn speed_dial_formats_post_rounding_thresholds_and_clamps_invalid_rates() {
    let rate = |cost: &str| Rate {
        cost_per_hour: cost.into(),
        level: 0.5,
        unpriced: false,
    };
    let nine = speed_dial("codex", "Codex", &rate("9.996"));
    assert_eq!(format!("{}{}", nine.reading, nine.unit), "$10.0/h");

    let hundred = speed_dial("codex", "Codex", &rate("99.96"));
    assert_eq!(format!("{}{}", hundred.reading, hundred.unit), "$100/h");

    let nan = speed_dial("codex", "Codex", &rate("NaN"));
    assert_eq!(format!("{}{}", nan.reading, nan.unit), "$0.00/h");

    let neg = speed_dial("codex", "Codex", &rate("-1"));
    assert_eq!(format!("{}{}", neg.reading, neg.unit), "$0.00/h");
}

#[test]
fn same_id_host_change_clears_remote_snapshot_and_speed() {
    let machine = |ssh_host: &str| instances::Machine {
        id: "srv-a".into(),
        name: "Prod".into(),
        kind: instances::Kind::Linux,
        ssh_host: ssh_host.into(),
        fallback_host: None,
        use_sudo: true,
    };
    let state_a = InstanceState {
        active: "srv-a".into(),
        machines: vec![machine("host-old")],
        connection: instances::Connection {
            status: instances::Status::Connected,
            version: Some("0.53.0".into()),
            unsupported: vec![],
            error: None,
        },
        revision: "rev-1".into(),
    };
    let mut st = EphemeralState::default();
    apply_instances_transition(&mut st, &state_a);
    let place = Place::Server {
        id: "srv-a".into(),
        channel: 1,
    };
    st.server = Some(Answer {
        place: place.clone(),
        client: ClientId::Codex,
        snapshot: serde_json::from_value(server_answer()).unwrap(),
    });
    st.speed = Some(SpeedRead {
        place,
        at: Instant::now(),
        speed: Speed::idle(0),
    });
    let until = Instant::now() + ERROR_TTL;
    st.messages.say(Speaker::Limit, "old error".into(), until);

    // Same ID, edited host -> must immediately clear cached remote snapshot and speed.
    let state_b = InstanceState {
        active: "srv-a".into(),
        machines: vec![machine("host-new")],
        connection: instances::Connection {
            status: instances::Status::Offline,
            version: None,
            unsupported: vec![],
            error: Some("连接设置已修改，请重新连接".into()),
        },
        revision: "rev-2".into(),
    };
    apply_instances_transition(&mut st, &state_b);
    assert!(st.server.is_none());
    assert!(st.speed.is_none());
    assert!(st.messages.said(&Speaker::Limit, Instant::now()).is_none());
}

#[test]
fn what_a_server_told_goes_with_its_connection_and_comes_back_only_when_it_is_asked_anew() {
    let there = |status| InstanceState {
        active: "srv-a".into(),
        machines: vec![instances::Machine {
            id: "srv-a".into(),
            name: "Prod".into(),
            kind: instances::Kind::Linux,
            ssh_host: "example.invalid".into(),
            fallback_host: None,
            use_sudo: true,
        }],
        connection: instances::Connection {
            status,
            version: Some("0.67.0".into()),
            unsupported: vec![],
            error: None,
        },
        revision: "rev-1".into(),
    };
    // The channel stays the same through a loss.
    let answer = || Answer {
        place: Place::Server {
            id: "srv-a".into(),
            channel: 1,
        },
        client: ClientId::Codex,
        snapshot: serde_json::from_value(server_answer()).unwrap(),
    };
    let mut st = EphemeralState::default();
    apply_instances_transition(&mut st, &there(instances::Status::Connected));
    st.keep_answer(answer());
    // Told again and still there, it keeps what it answered.
    apply_instances_transition(&mut st, &there(instances::Status::Connected));
    assert!(st.server.is_some());

    apply_instances_transition(&mut st, &there(instances::Status::Connecting));
    assert!(st.server.is_none());
    // An answer that came just before the loss is not kept after it, and why
    // the next could not be had is not said of the connection that follows.
    st.keep_answer(answer());
    assert!(st.server.is_none());
    st.server_error = Some("连接已断开".into());
    apply_instances_transition(&mut st, &there(instances::Status::Offline));
    assert!(st.server.is_none());

    apply_instances_transition(&mut st, &there(instances::Status::Connected));
    assert!(st.server.is_none() && st.server_error.is_none());
    st.keep_answer(answer());
    assert!(st.server.is_some());
}

#[test]
fn what_is_told_in_chinese_is_put_into_the_language_shown() {
    let mut answer = server_answer();
    let provider = &mut answer["gateway"]["providers"][0];
    provider["name"] = json!("等待供应商");
    provider["runtimeAlert"] = json!("gpt-5 · 熔断 · 等待12秒");
    provider["quota"]["compactValue"] = json!("8 额度单位");
    provider["quota"]["headline"] = json!("剩余 8 额度单位");
    provider["quota"]["detail"]["errorText"] = json!("额度查询失败 · 2026-12-30 08:00:00 后重试");
    answer["gateway"]["longWaits"][0]["model"] = json!("未指定模型");
    let cards: Snapshot = serde_json::from_value(answer).unwrap();
    let model = || QuickPanelViewModel {
        language: locale().code(),
        appearance_mode: "system".into(),
        pinned: false,
        busy: false,
        switching: false,
        freeze: cards.freeze.clone(),
        clients: Vec::new(),
        selected_client: Some(ClientId::Codex),
        error_banner: cards.resume_error.clone(),
        notice_banner: Some("已退出 1 个进程；部分终端未能安全恢复，请重新打开对应终端".into()),
        standing_error: None,
        gateway: cards.gateway.clone(),
        absent: Some(absence(None, None)),
        controls: ControlsCardModel {
            power_error: None,
            show_clamshell: true,
            clamshell_enabled: false,
            clamshell_disabled: false,
            clamshell_read_error: None,
            quit_busy: None,
        },
        limit_error: Some("请输入 0–100000 的整数".into()),
        limit_close_seq: 0,
        order_back_seq: 0,
        instances: Vec::new(),
        remote: true,
        speed: None,
    };
    let mut told = model();
    language::put_model(&mut told);
    assert_eq!(told, model(), "Simplified Chinese is shown as it is told");

    let words = [
        ("未冻结", "Not frozen"),
        ("全局冻结", "Freeze all"),
        ("接收中", "Receiving"),
        ("上次未恢复", "Not resumed"),
        ("已退出 {0} 个进程", "Quit {0} {0|process|processes}"),
        (
            "部分终端未能安全恢复，请重新打开对应终端",
            "Some terminals were not restored; open them again",
        ),
        ("{0}；{1}", "{0}. {1}"),
        ("运行中", "Running"),
        ("等待供应商", "Waiting for a provider"),
        ("未指定模型", "No model named"),
        ("熔断", "Circuit open"),
        ("等待{0}秒", "waiting {0}s"),
        ("额度单位", "units"),
        ("剩余 {0}", "Remaining {0}"),
        ("额度查询失败", "The quota could not be read"),
        ("{0} 后重试", "retrying after {0}"),
        ("本次 {0} 秒", "this try {0}s"),
        ("总计 {0} 秒", "{0}s in all"),
        ("并发 {0}", "Concurrency {0}"),
        ("正在读取供应商…", "Reading the providers…"),
        (
            "请输入 0–100000 的整数",
            "Enter a whole number from 0 to 100000",
        ),
    ];
    let mut told = crate::i18n::in_english(&words, || {
        let mut told = model();
        language::put_model(&mut told);
        told
    });
    assert_eq!(told.language, "en");
    assert_eq!(told.freeze.label, "Not frozen");
    assert_eq!(told.freeze.stages[0].name, "Receiving");
    assert_eq!(told.error_banner.as_deref(), Some("Not resumed"));
    assert_eq!(
        told.notice_banner.as_deref(),
        Some("Quit 1 process. Some terminals were not restored; open them again")
    );
    assert_eq!(
        told.limit_error.as_deref(),
        Some("Enter a whole number from 0 to 100000")
    );
    assert_eq!(told.absent.unwrap().title, "Reading the providers…");
    let gateway = told.gateway.as_mut().unwrap();
    assert_eq!(gateway.status_label, "Running");
    assert_eq!(gateway.long_waits[0].model, "No model named");
    assert_eq!(
        gateway.long_waits[0].timing_text,
        "this try 70s · 70s in all"
    );
    let provider = &gateway.providers[0];
    assert_eq!(provider.name, "等待供应商", "a name stays");
    assert_eq!(provider.concurrency_label, "Concurrency 0/∞");
    assert_eq!(
        provider.runtime_alert.as_deref(),
        Some("gpt-5 · Circuit open · waiting 12s")
    );
    assert_eq!(provider.quota.compact_value, "8 units");
    assert_eq!(provider.quota.headline, "Remaining 8 units");
    assert_eq!(
        provider.quota.detail.error_text.as_deref(),
        Some("The quota could not be read · retrying after 2026-12-30 08:00:00")
    );
}

#[test]
fn swift_is_told_the_words_for_a_key_and_its_values() {
    let told = |key: &str, values: &str| {
        let (key, values) = (CString::new(key).unwrap(), CString::new(values).unwrap());
        let told = swift_words(key.as_ptr(), values.as_ptr());
        // SAFETY: the answer is good until the next on this thread.
        (!told.is_null()).then(|| unsafe { CStr::from_ptr(told) }.to_str().unwrap().to_owned())
    };
    let words = [("其余 {0} 个请求", "{0} more {0|request|requests}")];
    let more = |values: &str| crate::i18n::in_english(&words, || told("其余 {0} 个请求", values));
    assert_eq!(more(r#"["1"]"#).as_deref(), Some("1 more request"));
    assert_eq!(more(r#"["3"]"#).as_deref(), Some("3 more requests"));
    let unknown = crate::i18n::in_english(&words, || told("收起", "[]"));
    assert_eq!(unknown, None);
    assert_eq!(told("其余 {0} 个请求", r#"["1"]"#), None);
}

/// What Swift writes in Chinese is a key, and is looked up where it is shown.
#[test]
fn every_chinese_text_in_swift_is_put_into_the_language_shown() {
    let sources = [
        include_str!("../../native/quick_panel.swift"),
        include_str!("../../native/tray_menu.swift"),
        include_str!("../../native/words.swift"),
    ];
    let chinese = |c: char| ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ff00}'..).contains(&c);
    for line in sources.iter().flat_map(|source| source.lines()) {
        let code = line.split("//").next().unwrap_or_default();
        let mut parts = code.split('"');
        let mut before = parts.next().unwrap_or_default();
        while let Some(text) = parts.next() {
            assert!(!text.contains(chinese) || before.ends_with("t("), "{line}");
            before = parts.next().unwrap_or_default();
        }
    }
}
