//! The models earlier versions kept no name of, told once there is a list.
use super::{
    antigravity::Learned,
    model::*,
    pricing::Pricing,
    store::Store,
    test_support::{fixture, price},
};
use serde_json::{json, Map};

/// The app's list, of ids and the labels it shows them under.
fn list(models: &[(&str, &str)]) -> Learned {
    let models: Map<_, _> = models
        .iter()
        .map(|(id, shown)| {
            let entry = json!({"model": "MODEL_PLACEHOLDER_M900", "display_name": shown});
            ((*id).to_owned(), entry)
        })
        .collect();
    serde_json::from_value(json!({"fetched_at": 1, "models": models})).unwrap()
}
fn neon_and_flash() -> Learned {
    list(&[
        ("fixture-neon-high", "Fixture Neon (High)"),
        ("fixture-neon-tiered-low", "Fixture Neon (Low)"),
        ("fixture-neon", "Fixture Neon"),
        ("fixture-flash-lite", "Fixture Flash"),
        ("fixture-flash-thinking", "Fixture Flash"),
    ])
}
/// Every model of the fixtures costs 0.01 for each token.
fn priced(pricing: &Pricing) {
    let mut view = pricing.view();
    for model in ["fixture-neon", "fixture-argon", "fixture-flash-lite"] {
        view.config.fixed.insert(
            model.into(),
            json!({"input_cost_per_token": "0.01", "output_cost_per_token": "0.01"}),
        );
    }
    pricing.configure(view.config, &view.revision).unwrap();
}
/// A request of `session` as the history file told it, of 100 tokens: with
/// the label it was made under and the model it named, where there are any.
fn kept(id: &str, session: &str, shown: Option<&str>, model: Option<&str>) -> Record {
    let at = now() - 2 * 24 * 60 * 60 * 1000;
    Record {
        id: id.into(),
        client: "antigravity".into(),
        source: "antigravity".into(),
        session_id: Some(safe_id(session)),
        started_at: at,
        finished_at: Some(at),
        attempts: vec![Attempt {
            id: format!("{id}:final"),
            response_model: model.map(str::to_owned),
            pricing_model: model.map(str::to_owned),
            model_display_name: shown.map(str::to_owned),
            started_at: at,
            outcome: "unknown".into(),
            transport: "history_file".into(),
            tokens: Tokens {
                input: Some(60),
                output: Some(40),
                cache_read: Some(0),
                ..Tokens::default()
            },
            ..Attempt::default()
        }],
        ..Record::default()
    }
}
/// What a request's attempts are named, filed under and cost.
fn told(store: &Store, id: &str) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    let r = store.detail(id).unwrap();
    let told = |a: Attempt| (a.response_model, a.pricing_model, a.price.map(|p| p.cost));
    r.attempts.into_iter().map(told).collect()
}
fn named(model: &str, cost: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let text = |s: &str| Some(s.to_owned());
    (text(model), text(model), cost.and_then(text))
}
fn totals(store: &Store) -> Totals {
    store.dashboard(&Filter::default()).unwrap().totals
}
fn repair(store: &mut Store, learned: &Learned, pricing: &Pricing) -> bool {
    store
        .repair_antigravity_models(learned, pricing, "response")
        .unwrap()
}

#[test]
fn a_label_or_a_session_that_stands_for_one_model_names_what_was_kept_without() {
    let (_dir, mut store, pricing) = fixture();
    priced(&pricing);
    let argon = Some("fixture-argon");
    // Tried three times, the last with its label, and nothing counted.
    let mut retried = kept("retried", "labelled", Some("Fixture Neon"), None);
    retried.attempts[0].tokens = Tokens::default();
    retried.attempts[0].outcome = "failed".into();
    for id in ["retried:1", "retried:0"] {
        let mut a = retried.attempts[0].clone();
        a.id = id.into();
        a.model_display_name = None;
        retried.attempts.insert(0, a);
    }
    // What has a price keeps it, whatever its label stands for.
    let mut paid = kept("paid", "paid", Some("Fixture Neon"), None);
    paid.attempts[0].price = Some(price("fixture-old", "5"));
    let rows = [
        kept("tiers", "tiers", Some("Fixture Neon"), None),
        kept("twofold", "twofold", Some("Fixture Flash"), None),
        kept("unlisted", "unlisted", Some("Fixture Carbon"), None),
        kept("known", "single", None, argon),
        kept("single", "single", None, None),
        retried,
        kept("labelled", "labelled", None, None),
        kept("one", "several", None, argon),
        kept("other", "several", Some("Fixture Neon"), None),
        kept("several", "several", None, None),
        // Another request of the session is of who knows which model.
        kept("sure", "vague", None, argon),
        kept("unsure", "vague", Some("Fixture Flash"), None),
        kept("vague", "vague", None, None),
        kept("alone", "alone", None, None),
        paid,
    ];
    store.write_batch(&rows, None).unwrap();
    let before = totals(&store);
    assert_eq!(before.cost, "5");
    let left = ["twofold", "unlisted", "several", "unsure", "vague", "alone"];
    let untouched = |store: &Store| {
        left.iter()
            .chain(&["known", "one", "sure", "paid"])
            .map(|id| serde_json::to_value(store.detail(id).unwrap()).unwrap())
            .collect::<Vec<_>>()
    };
    let as_kept = untouched(&store);

    assert!(repair(&mut store, &neon_and_flash(), &pricing));
    let neon = named("fixture-neon", Some("1"));
    for (id, model) in [
        ("tiers", &neon),
        ("other", &neon),
        // The one other request of its session is known by its label.
        ("labelled", &neon),
        ("single", &named("fixture-argon", Some("1"))),
    ] {
        assert_eq!(told(&store, id), std::slice::from_ref(model), "{id}");
    }
    assert_eq!(
        told(&store, "retried"),
        vec![named("fixture-neon", None); 3]
    );
    for id in left {
        assert_eq!(told(&store, id), [(None, None, None)], "{id}");
    }
    assert_eq!(untouched(&store), as_kept);
    // Nothing is counted that was not, and only what was named is charged.
    let after = totals(&store);
    assert_eq!(
        (after.requests, after.attempts, &after.tokens),
        (before.requests, before.attempts, &before.tokens)
    );
    assert_eq!(after.cost, "9");

    // Once: what is kept without a model from now on is left as it is.
    let all =
        |store: &Store| serde_json::to_value(store.logs(&Filter::default()).unwrap()).unwrap();
    let mended = all(&store);
    assert!(!repair(&mut store, &neon_and_flash(), &pricing));
    assert_eq!(all(&store), mended);
    let later = kept("later", "single", None, None);
    store.write_batch(&[later], None).unwrap();
    assert!(!repair(&mut store, &neon_and_flash(), &pricing));
    assert_eq!(told(&store, "later"), [(None, None, None)]);

    // Read again, a request still tells no model, and keeps the one it has.
    let again = kept("single", "single", None, None);
    store.write_batch(&[again], None).unwrap();
    assert_eq!(told(&store, "single"), [named("fixture-argon", Some("1"))]);
}

#[test]
fn a_request_of_late_is_not_named_by_the_others_of_its_session() {
    let (_dir, mut store, pricing) = fixture();
    let known = kept("known", "single", None, Some("fixture-argon"));
    // What it ran on, its conversation's database may have yet to tell.
    let mut late = kept("late", "single", None, None);
    late.started_at = now() - 60_000;
    late.finished_at = Some(late.started_at);
    late.attempts[0].started_at = late.started_at;
    store.write_batch(&[known, late], None).unwrap();
    assert!(!repair(&mut store, &neon_and_flash(), &pricing));
    assert_eq!(told(&store, "late"), [(None, None, None)]);
}

#[test]
fn a_request_named_now_is_one_with_the_gateways_record_of_it() {
    let (_dir, mut store, pricing) = fixture();
    priced(&pricing);
    let session = kept("session", "session", Some("Fixture Neon"), None);
    let mut gateway = kept("gateway", "session", None, Some("fixture-neon"));
    gateway.source = "proxy".into();
    gateway.session_id = None;
    gateway.completed = true;
    let a = &mut gateway.attempts[0];
    a.provider = Some("fixture-provider".into());
    a.response_id = Some(safe_id("response"));
    a.status = Some(200);
    a.outcome = "success".into();
    a.transport = "http".into();
    a.price = Some(price("fixture-old", "7"));
    store.write_batch(&[gateway, session], None).unwrap();
    // With no model there was nothing to tell the two one by.
    let before = totals(&store);
    assert_eq!((before.requests, before.tokens.total()), (2, Some(200)));

    assert!(repair(&mut store, &neon_and_flash(), &pricing));
    let mended = store.detail("session").unwrap();
    assert_eq!(
        (mended.duplicate_of.as_deref(), &*mended.deduplication),
        (Some("gateway"), "strict_match")
    );
    let after = totals(&store);
    assert_eq!((after.requests, after.tokens.total()), (1, Some(100)));
    assert_eq!((&*after.cost, after.unpriced), ("7", 0));
}
