//! What has no price, and history priced anew.
use super::{
    dedup,
    model::*,
    pi_links::Links,
    pricing::Config,
    reprice::{Preview, Scope},
    test_support::{attempt, record},
    Service,
};
use crate::storage::Result;
use serde_json::json;
use std::{sync::mpsc, time::Duration};

const DAY: i64 = 24 * 3_600_000;

fn tokens(input: u64, output: u64) -> Tokens {
    Tokens {
        input: Some(input),
        output: Some(output),
        ..Tokens::default()
    }
}
fn configure(service: &Service, change: impl FnOnce(&mut Config)) {
    let prices = service.prices().unwrap();
    let mut view = prices.view();
    change(&mut view.config);
    prices.configure(view.config, &view.revision).unwrap();
}
/// Has `model` cost `rate` for each token.
fn set(service: &Service, model: &str, rate: &str) {
    configure(service, |c| {
        c.fixed.insert(
            model.into(),
            json!({"input_cost_per_token":rate,"output_cost_per_token":rate}),
        );
    });
}
/// An attempt of `model` that took 100 tokens and cost `cost`.
fn asked(id: &str, source: &str, model: &str, at: i64, cost: Option<&str>) -> Attempt {
    Attempt {
        requested_model: Some(model.into()),
        response_model: Some(model.into()),
        pricing_model: Some(model.into()),
        price: cost.map(|cost| PriceSnapshot {
            model: model.into(),
            ..super::test_support::price("fixture-old", cost)
        }),
        ..attempt(id, source, at, tokens(60, 40))
    }
}
/// A subscription's request as older versions kept one: marked, at nothing.
fn free(mut a: Attempt) -> Attempt {
    a.subscription = true;
    a.price = a.price.map(|p| PriceSnapshot {
        source: "subscription".into(),
        cost: "0".into(),
        ..p
    });
    a
}
/// A service that keeps a request of each kind history is made of:
/// `one` of `fixture-one`; `moved`, which `fixture-two` failed with half of
/// it counted and `fixture-one` served; and `merged`, whose tokens the
/// client's session told as well.
fn history() -> (tempfile::TempDir, Service, i64) {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    set(&service, "fixture-one", "0.01");
    set(&service, "fixture-two", "0.02");
    let at = now() - DAY;
    let one = asked("one", "proxy", "fixture-one", at, Some("5"));
    let first = asked("first", "proxy", "fixture-two", at + 1000, Some("7"));
    let second = asked("second", "proxy", "fixture-one", at + 2000, Some("5"));
    let merged = asked("merged", "proxy", "fixture-one", at + 3000, Some("5"));
    let mut told = asked("merged", "codex", "fixture-one", at + 3000, Some("5"));
    told.id = "told-attempt".into();
    let rows = [
        record("one", "proxy", at, vec![one]),
        record("moved", "proxy", at + 1000, vec![first, second]),
        record("merged", "proxy", at + 3000, vec![merged]),
        record("told", "codex", at + 3000, vec![told]),
    ];
    service.query(|db| db.write_batch(&rows, None)).unwrap();
    (dir, service, at)
}
fn cost(service: &Service) -> String {
    let all = Filter::default();
    let totals = service.read(|db| db.dashboard(&all)).unwrap().totals;
    decimal(&totals.cost).unwrap().normalize().to_string()
}
/// Prices anew what `token` stands for and waits for the end of it.
fn reprice(service: &Service, token: &str) -> Result<()> {
    let (told, ended) = mpsc::channel();
    service.reprice(token, move |end| {
        if end {
            let _ = told.send(());
        }
    })?;
    ended.recv_timeout(Duration::from_secs(30)).unwrap();
    Ok(())
}
fn stale(result: Result<()>) {
    assert!(result.unwrap_err().message.contains("请重新试算"));
}
/// A model with its requests, and what they cost before and after.
type Shown<'a> = (&'a str, u64, &'a str, &'a str);
/// What is shown of a preview, with its models.
fn shown(p: &Preview) -> (u64, &str, &str, Vec<Shown<'_>>) {
    let models = p.models.iter();
    let models = models.map(|m| (&*m.model, m.requests, &*m.before, &*m.after));
    (p.requests, &p.before, &p.after, models.collect())
}

#[test]
fn history_costs_after_it_is_priced_anew_what_trying_it_said() {
    let (_dir, service, _) = history();
    assert_eq!(cost(&service), "22");
    let preview = service.preview_reprice(Scope::default()).unwrap();
    assert_eq!(
        shown(&preview),
        (
            3,
            "22",
            "5",
            vec![("fixture-one", 3, "15", "3"), ("fixture-two", 1, "7", "2")]
        )
    );
    // Trying wrote nothing.
    assert_eq!(cost(&service), "22");
    let before = service.read(|db| db.detail("merged")).unwrap();
    assert_eq!(before.merged_sources.len(), 2);
    reprice(&service, preview.token.as_deref().unwrap()).unwrap();
    assert_eq!(cost(&service), preview.after);
    let progress = service.prices().unwrap().view().reprice.unwrap();
    // The session's own record of `merged` is one of them.
    assert_eq!((progress.done, progress.total), (4, 4));
    assert!(progress.finished_at.is_some() && progress.error.is_none());

    // What is told apart and counted by is as it was, and so is it all once
    // the sources are set against each other again.
    let same = |r: &Record| (r.duplicate_of.clone(), r.deduplication.clone());
    for _ in 0..2 {
        let after = service.read(|db| db.detail("merged")).unwrap();
        assert_eq!(same(&after), same(&before));
        assert_eq!(after.attempts[0].tokens, before.attempts[0].tokens);
        for a in [&after.attempts[0], after.gateway_reported.as_ref().unwrap()] {
            assert_eq!(a.price.as_ref().unwrap().cost, "1");
        }
        service
            .query(|db| {
                dedup::reconcile(&db.connection, &Links::default(), &after)?;
                Ok(())
            })
            .unwrap();
        service.backfill_prices().unwrap();
        assert_eq!(cost(&service), "5");
    }
    let again = service.preview_reprice(Scope::default()).unwrap();
    assert_eq!(shown(&again), (0, "0", "0", vec![]));
}

#[test]
fn a_token_is_good_for_the_prices_and_the_history_it_was_given_for() {
    let (_dir, service, at) = history();
    let preview = |scope: Scope| service.preview_reprice(scope).unwrap().token.unwrap();
    stale(reprice(&service, "fixture-token"));
    let token = preview(Scope::default());
    set(&service, "fixture-one", "0.03");
    stale(reprice(&service, &token));
    let token = preview(Scope::default());
    let mut settings = service.settings();
    settings.pricing_model = "request".into();
    service.configure(settings).unwrap();
    stale(reprice(&service, &token));
    // Of two tried only the last is still on offer.
    let whole = preview(Scope::default());
    let part = preview(Scope {
        start: Some(at + 3000),
        ..Scope::default()
    });
    stale(reprice(&service, &whole));
    assert_eq!(cost(&service), "22");
    reprice(&service, &part).unwrap();
    assert_eq!(cost(&service), "20");
    // What was done is not done again.
    stale(reprice(&service, &part));
}

#[test]
fn settings_not_saved_are_tried_only() {
    let (dir, service, _) = history();
    let saved = std::fs::read(dir.path().join("usage/pricing.json")).unwrap();
    let mut config = service.prices().unwrap().view().config;
    config.fixed.insert(
        "fixture-one".into(),
        json!({"input_cost_per_token":"0.1","output_cost_per_token":"0.1"}),
    );
    config.excluded.insert("fixture-two".into());
    let earlier = service.preview_reprice(Scope::default()).unwrap();
    let tried = service
        .preview_reprice(Scope {
            config: Some(config),
            ..Scope::default()
        })
        .unwrap();
    assert!(tried.token.is_none());
    assert_eq!(
        shown(&tried).3,
        [("fixture-one", 3, "15", "30"), ("fixture-two", 1, "7", "0")]
    );
    stale(reprice(&service, earlier.token.as_deref().unwrap()));
    assert_eq!(cost(&service), "22");
    assert_eq!(
        std::fs::read(dir.path().join("usage/pricing.json")).unwrap(),
        saved
    );
}

#[test]
fn history_is_priced_anew_by_one_at_a_time() {
    let (_dir, service, at) = history();
    // One that costs more by the model asked for.
    let other = Attempt {
        requested_model: Some("fixture-two".into()),
        ..asked("other", "proxy", "fixture-one", at + 4000, Some("5"))
    };
    let other = record("other", "proxy", at + 4000, vec![other]);
    service.query(|db| db.write_batch(&[other], None)).unwrap();
    let token = service.preview_reprice(Scope::default()).unwrap().token;
    let token = token.unwrap();
    let (told, ended) = mpsc::channel();
    let report = move |end| {
        let _ = told.send(end);
    };
    {
        // It waits for the prices another gives just then.
        let _busy = service.0.backfill_lock.lock();
        service.reprice(&token, report.clone()).unwrap();
        let second = service.reprice(&token, report).unwrap_err();
        assert!(second.message.contains("正在重算"));
        let running = service.prices().unwrap().view().reprice.unwrap();
        assert!(running.finished_at.is_none());
        // What is set meanwhile is not what was tried.
        let mut settings = service.settings();
        settings.pricing_model = "request".into();
        service.configure(settings).unwrap();
    }
    while !ended.recv_timeout(Duration::from_secs(30)).unwrap() {}
    assert_eq!(cost(&service), "6");
}

#[test]
fn a_scope_leaves_the_rest_of_history_as_it_is() {
    let (_dir, service, at) = history();
    let mut other = record(
        "other",
        "proxy",
        at + 5000,
        vec![asked("other", "proxy", "fixture-one", at, None)],
    );
    other.client = "claude".into();
    let old = record(
        "old",
        "proxy",
        at - 200 * DAY,
        vec![asked(
            "old",
            "proxy",
            "fixture-one",
            at - 200 * DAY,
            Some("5"),
        )],
    );
    service
        .query(|db| {
            db.write_batch(&[other, old], None)?;
            db.archive_batch(&["old".into()])
        })
        .unwrap();
    let models = |names: &[&str]| Some(names.iter().map(|n| (*n).to_owned()).collect());
    for (scope, requests, archived) in [
        (Scope::default(), 4, 1),
        (
            Scope {
                start: Some(at),
                ..Scope::default()
            },
            4,
            0,
        ),
        (
            Scope {
                end: Some(at),
                ..Scope::default()
            },
            1,
            1,
        ),
        (
            Scope {
                client: Some("claude".into()),
                ..Scope::default()
            },
            1,
            0,
        ),
        (
            Scope {
                unpriced: true,
                ..Scope::default()
            },
            1,
            0,
        ),
        (
            Scope {
                models: models(&["fixture-two"]),
                ..Scope::default()
            },
            1,
            0,
        ),
        (
            Scope {
                models: models(&["fixture-one", "fixture-three"]),
                ..Scope::default()
            },
            4,
            1,
        ),
    ] {
        let asked = serde_json::to_string(&scope).unwrap();
        let preview = service.preview_reprice(scope).unwrap();
        assert_eq!((preview.requests, preview.archived), (requests, archived));
        assert!(preview.token.is_some(), "{asked}");
    }
}

#[test]
fn what_a_subscription_served_at_nothing_is_priced_once() {
    let (_dir, service, at) = history();
    let served = |id: &str, at: i64| {
        let a = free(asked(id, "proxy", "fixture-one", at, Some("0")));
        record(id, "proxy", at, vec![a])
    };
    let mut told = asked("sub", "codex", "fixture-one", at + 9000, Some("0"));
    told.id = "sub-told-attempt".into();
    // Nothing is what this one costs, and not what stands for it.
    let mut nothing = asked("nothing", "proxy", "fixture-gift", at + 9500, Some("0"));
    nothing.subscription = true;
    service
        .query(|db| {
            db.write_batch(
                &[
                    served("sub", at + 9000),
                    record("sub-told", "codex", at + 9000, vec![free(told)]),
                    record("nothing", "proxy", at + 9500, vec![nothing]),
                ],
                None,
            )
        })
        .unwrap();
    assert_eq!(cost(&service), "22");
    set(&service, "fixture-gift", "1");
    service.backfill_prices().unwrap();
    assert_eq!(cost(&service), "23");
    let sub = service.read(|db| db.detail("sub")).unwrap();
    assert_eq!(sub.merged_sources.len(), 2);
    for a in [&sub.attempts[0], sub.gateway_reported.as_ref().unwrap()] {
        assert!(a.subscription);
        let price = a.price.as_ref().unwrap();
        assert_eq!((&*price.source, &*price.cost), ("fixed", "1"));
    }
    // One an older version kept since, after going back to it and on again,
    // is for the user to have priced.
    let later = served("later", at + 10_000);
    service.query(|db| db.write_batch(&[later], None)).unwrap();
    service.backfill_prices().unwrap();
    assert_eq!(cost(&service), "23");
    let preview = service.preview_reprice(Scope::default()).unwrap();
    assert!(preview.models.iter().any(|m| m.model == "fixture-gift"));
}

#[test]
fn a_request_without_a_price_is_told_once_wherever_it_is_counted() {
    let (_dir, service, at) = history();
    let ask = |id: &str, model: &str, n: i64| {
        let at = at + 10_000 * n;
        record(id, "proxy", at, vec![asked(id, "proxy", model, at, None)])
    };
    // Twice without a price in one request, by two providers' models.
    let mut twice = ask("twice", "fixture-new", 1);
    twice
        .attempts
        .push(asked("again", "proxy", "fixture-newer", at + 10_500, None));
    // Nothing was counted of this one.
    let mut failed = ask("failed", "fixture-new", 2);
    failed.attempts[0].tokens = Tokens::default();
    failed.attempts[0].status = Some(502);
    failed.attempts[0].outcome = "failure".into();
    let mut nameless = ask("nameless", "fixture-new", 3);
    let a = &mut nameless.attempts[0];
    (a.requested_model, a.response_model, a.pricing_model) = (None, None, None);
    let mut other = ask("other", "fixture-new", 4);
    other.client = "claude".into();
    let mut prompt = ask("prompt", "fixture-new", 5);
    prompt.client = "grok".into();
    prompt.source = "grok".into();
    prompt.attempts[0].transport = "session_prompt".into();
    let out = ask("out", "fixture-out-high", 6);
    configure(&service, |c| {
        c.excluded.insert("fixture-out".into());
    });
    service
        .query(|db| db.write_batch(&[twice, failed, nameless, other, prompt, out], None))
        .unwrap();
    let all = Filter::default();
    let found = service.read(|db| db.unpriced(&all)).unwrap();
    let models: Vec<_> = found
        .models
        .iter()
        .map(|m| (&*m.model, m.requests))
        .collect();
    assert_eq!(found.requests, 2);
    assert_eq!(models, [("fixture-new", 2), ("fixture-newer", 1)]);
    assert_eq!(found.models[0].clients, ["claude", "codex"]);
    assert_eq!(found.models[0].last_at, at + 40_000);
    assert_eq!(found.models[0].tokens.total(), Some(200));
    let board = service.read(|db| db.dashboard(&all)).unwrap();
    assert_eq!(board.totals.unpriced, 2);
    let by_model: u64 = board.models.iter().map(|g| g.totals.unpriced).sum();
    assert_eq!(by_model, 3);
    // One that names no model wants no price, which none could be told for,
    // and counts all the same.
    let unknown = board.models.iter().find(|g| g.id == "unknown").unwrap();
    let t = &unknown.totals;
    assert_eq!(
        (t.requests, t.unpriced, t.tokens.total()),
        (1, 0, Some(100))
    );

    // Let in again it wants a price as well, and has one once there is one.
    configure(&service, |c| c.excluded.clear());
    assert_eq!(service.read(|db| db.unpriced(&all)).unwrap().requests, 3);
    set(&service, "fixture-out", "0.01");
    set(&service, "fixture-new", "0.01");
    service.backfill_prices().unwrap();
    let found = service.read(|db| db.unpriced(&all)).unwrap();
    let models: Vec<_> = found
        .models
        .iter()
        .map(|m| (&*m.model, m.requests))
        .collect();
    assert_eq!(models, [("fixture-newer", 1)]);

    // Nor is it priced anew, or told of as summed up without a price.
    service
        .query(|db| db.archive_batch(&["nameless".into(), "twice".into()]))
        .unwrap();
    set(&service, "fixture-newer", "0.01");
    let preview = service
        .preview_reprice(Scope {
            unpriced: true,
            ..Scope::default()
        })
        .unwrap();
    assert_eq!((preview.requests, preview.archived), (0, 1));
}
