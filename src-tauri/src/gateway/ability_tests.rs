//! What a provider is taken to serve of the special endpoints and hosted
//! tools, how that is kept with it, and how it is learned and forgotten.
use super::ability::{self, Availability, Learned, Needs, LEARNED_FOR};
use super::model::{Ability, AbilityMode, Store};
use super::test_support::{form, policy_provider, provider_at};
use super::*;
use serde_json::json;
use std::time::{Duration, SystemTime};

const NOW: SystemTime = SystemTime::UNIX_EPOCH;
fn at(seconds: u64) -> SystemTime {
    NOW + Duration::from_secs(seconds)
}
fn set(modes: &[(Ability, AbilityMode)]) -> std::collections::BTreeMap<Ability, AbilityMode> {
    modes.iter().copied().collect()
}

#[test]
fn an_official_host_serves_every_ability_and_any_other_may() {
    let learned = Learned::default();
    for base in [
        "https://api.openai.com/v1",
        "https://chatgpt.com/backend-api/codex",
        "https://api.x.ai/v1",
        "https://API.anthropic.com",
        "https://generativelanguage.googleapis.com/v1beta",
    ] {
        let provider = provider_at(base);
        assert!(ability::official(&provider), "{base}");
        for ability in Ability::ALL {
            assert_eq!(
                learned.able(&provider, ability, NOW),
                Availability::Supported,
                "{base}"
            );
        }
        // The search its model runs is its own, whichever client asks.
        for client in [ClientId::Codex, ClientId::Claude, ClientId::Dsh] {
            assert!(ability::own_search(client, &provider), "{base}");
        }
    }
    for base in [
        "https://relay.example.invalid/v1",
        "https://api.openai.com.example.invalid/v1",
        "http://127.0.0.1:9/v1",
    ] {
        let provider = provider_at(base);
        assert!(!ability::official(&provider), "{base}");
        assert_eq!(
            learned.able(&provider, Ability::HostedSearch, NOW),
            Availability::Unknown
        );
        // Not known to serve it is no reason to pass it over.
        assert!(learned.admits(&provider, Needs::of(&Ability::ALL), NOW));
        assert!(!ability::own_search(ClientId::Dsh, &provider), "{base}");
    }
}

#[test]
fn deepseeks_host_serves_what_deepseek_has_and_nothing_else() {
    const HAS: [Ability; 8] = [
        Ability::AlphaSearch,
        Ability::HostedSearch,
        Ability::ToolSearch,
        Ability::ToolFetch,
        Ability::ToolOcr,
        Ability::ToolAsr,
        Ability::ToolTts,
        Ability::Files,
    ];
    let learned = Learned::default();
    for base in [
        "https://api.deepseek.com",
        "https://api.deepseek.com/v1",
        "https://API.deepseek.com/anthropic/v1",
    ] {
        let mut provider = provider_at(base);
        assert!(ability::official(&provider), "{base}");
        for ability in Ability::ALL {
            let has = HAS.contains(&ability);
            assert_eq!(
                learned.able(&provider, ability, NOW),
                if has {
                    Availability::Supported
                } else {
                    Availability::Unsupported(None)
                },
                "{base} {ability:?}"
            );
            let needs = Needs::of(&[ability]);
            assert_eq!(learned.admits(&provider, needs, NOW), has);
            assert_eq!(ability::configured_admits(&provider, needs), has);
        }
        assert!(learned.admits(&provider, Needs::of(&HAS), NOW));
        // What it is set to holds over what the host is known for.
        provider.abilities = set(&[
            (Ability::XSearch, AbilityMode::On),
            (Ability::Images, AbilityMode::On),
            (Ability::HostedSearch, AbilityMode::Off),
        ]);
        assert_eq!(
            learned.able(&provider, Ability::XSearch, NOW),
            Availability::Supported
        );
        assert!(ability::configured_admits(
            &provider,
            Needs::of(&[Ability::XSearch, Ability::Images, Ability::AlphaSearch])
        ));
        assert_eq!(
            learned.able(&provider, Ability::HostedSearch, NOW),
            Availability::Unsupported(None)
        );
        assert_eq!(
            learned.able(&provider, Ability::Embeddings, NOW),
            Availability::Unsupported(None)
        );
        // A search it runs for DeepSeek Harness is its own; one it runs for
        // another client stands in for that client's, and must show it ran.
        assert!(ability::own_search(ClientId::Dsh, &provider), "{base}");
        for client in [
            ClientId::Codex,
            ClientId::Claude,
            ClientId::Grok,
            ClientId::Pi,
        ] {
            assert!(!ability::own_search(client, &provider), "{base} {client:?}");
        }
    }
    // What it was seen not to serve is learned as anywhere.
    let provider = provider_at("https://api.deepseek.com/v1");
    let until = learned
        .learn_unsupported(&provider, Ability::AlphaSearch, at(10))
        .unwrap();
    assert_eq!(
        learned.able(&provider, Ability::AlphaSearch, at(11)),
        Availability::Unsupported(Some(until))
    );
}

#[test]
fn on_and_off_hold_whatever_the_host_and_whatever_was_learned() {
    let learned = Learned::default();
    let mut provider = provider_at("https://api.openai.com/v1");
    provider.abilities = set(&[
        (Ability::Images, AbilityMode::Off),
        (Ability::AlphaSearch, AbilityMode::On),
    ]);
    assert_eq!(
        learned.able(&provider, Ability::Images, NOW),
        Availability::Unsupported(None)
    );
    assert!(!learned.admits(&provider, Needs::of(&[Ability::Images]), NOW));
    assert!(!ability::configured_admits(
        &provider,
        Needs::of(&[Ability::Images, Ability::AlphaSearch])
    ));
    // Neither learns: what was set stays.
    assert_eq!(
        learned.learn_unsupported(&provider, Ability::AlphaSearch, NOW),
        None
    );
    assert_eq!(
        learned.learn_unsupported(&provider, Ability::Images, NOW),
        None
    );
    assert_eq!(
        learned.able(&provider, Ability::AlphaSearch, NOW),
        Availability::Supported
    );
    // A request that needs nothing goes anywhere.
    assert!(learned.admits(&provider, Needs::NONE, NOW));
    assert!(ability::configured_admits(&provider, Needs::NONE));
}

#[test]
fn what_auto_learned_lasts_a_day_for_that_version_until_it_is_cleared() {
    let learned = Learned::default();
    let provider = policy_provider("relay", false, false);
    let other = policy_provider("other", false, false);
    let until = learned
        .learn_unsupported(&provider, Ability::ToolFetch, at(10))
        .unwrap();
    assert_eq!(until, at(10) + LEARNED_FOR);
    assert_eq!(LEARNED_FOR, Duration::from_secs(86_400));
    assert_eq!(
        learned.able(&provider, Ability::ToolFetch, at(11)),
        Availability::Unsupported(Some(until))
    );
    assert!(!learned.admits(&provider, Needs::of(&[Ability::ToolFetch]), at(11)));
    // The other abilities, and the other providers, are as they were.
    assert_eq!(
        learned.able(&provider, Ability::ToolSearch, at(11)),
        Availability::Unknown
    );
    assert_eq!(
        learned.able(&other, Ability::ToolFetch, at(11)),
        Availability::Unknown
    );
    // What is learned does not rewrite what the settings alone say.
    assert!(ability::configured_admits(
        &provider,
        Needs::of(&[Ability::ToolFetch])
    ));
    // Once the day is over it is tried again.
    assert_eq!(
        learned.able(&provider, Ability::ToolFetch, until),
        Availability::Unknown
    );
    // Another version of the provider is another provider.
    let edited = Provider {
        version: "relay-edited".into(),
        ..provider.clone()
    };
    assert_eq!(
        learned.able(&edited, Ability::ToolFetch, at(11)),
        Availability::Unknown
    );
    // An official host learns as well.
    let official = provider_at("https://api.x.ai/v1");
    learned.learn_unsupported(&official, Ability::XSearch, at(11));
    assert!(!learned.able(&official, Ability::XSearch, at(12)).eligible());
    learned.learn_unsupported(&other, Ability::ToolFetch, at(11));
    learned.clear(&provider.id);
    assert_eq!(learned.until(&provider, Ability::ToolFetch, at(12)), None);
    assert!(learned.until(&other, Ability::ToolFetch, at(12)).is_some());
}

#[test]
fn needs_are_a_set_of_abilities() {
    assert!(Needs::NONE.is_empty());
    assert_eq!(Needs::default(), Needs::NONE);
    let needs = Needs::of(&[Ability::Files, Ability::ToolOcr, Ability::Files]);
    assert!(needs.contains(Ability::Files) && needs.contains(Ability::ToolOcr));
    assert!(!needs.contains(Ability::Images));
    assert_eq!(
        needs.iter().collect::<Vec<_>>(),
        [Ability::ToolOcr, Ability::Files]
    );
    assert_eq!(Needs::NONE.with(Ability::CachedContents).iter().count(), 1);
    assert_eq!(
        Needs::of(&Ability::ALL).iter().collect::<Vec<_>>(),
        Ability::ALL
    );
    assert_eq!(
        Needs::of_tool(Some(model::Delegated::WebSearch)),
        Needs::of(&[Ability::ToolSearch])
    );
    assert_eq!(
        Needs::of_tool(Some(model::Delegated::WebFetch)),
        Needs::of(&[Ability::ToolFetch])
    );
    for tool in [
        None,
        Some(model::Delegated::Compaction),
        Some(model::Delegated::Auxiliary),
    ] {
        assert_eq!(Needs::of_tool(tool), Needs::NONE);
    }
}

#[test]
fn a_store_keeps_the_modes_set_and_reads_one_from_before_or_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.json");
    let mut store = Store::default();
    store.edit(form(json!({"name": "fixture"})), false).unwrap();
    store
        .persist(&path, &crate::storage::revision(None))
        .unwrap();
    // A provider set to nothing but `Auto` writes nothing of it, as before.
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(raw["providers"][0].get("abilities").is_none());
    let (loaded, _) = Store::load(&path).unwrap();
    assert!(loaded.providers[0].abilities.is_empty());

    // One that a later version wrote: what this one does not know is left out.
    let mut raw = raw;
    raw["providers"][0]["abilities"] = json!({
        "images": "off", "x_search": "on", "future_ability": "on", "files": "sometimes"
    });
    std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    let (loaded, _) = Store::load(&path).unwrap();
    assert_eq!(
        loaded.providers[0].abilities,
        set(&[
            (Ability::Images, AbilityMode::Off),
            (Ability::XSearch, AbilityMode::On)
        ])
    );
    assert_eq!(
        serde_json::to_value(&loaded.providers[0].abilities).unwrap(),
        json!({"x_search": "on", "images": "off"})
    );
}

#[test]
fn every_form_carries_the_modes_and_a_copy_keeps_them() {
    let mut store = Store::default();
    store
        .edit(
            form(json!({"abilities": {"alpha_search": "on", "images": "off", "files": "auto"}})),
            false,
        )
        .unwrap();
    let id = store.providers[0].id.clone();
    let version = store.providers[0].version.clone();
    let wanted = set(&[
        (Ability::AlphaSearch, AbilityMode::On),
        (Ability::Images, AbilityMode::Off),
    ]);
    // `Auto` is what is not named.
    assert_eq!(store.providers[0].abilities, wanted);
    // A form that says nothing of them keeps them.
    store
        .edit(form(json!({"id": id, "name": "renamed"})), false)
        .unwrap();
    assert_eq!(store.providers[0].abilities, wanted);
    store
        .edit(Edit::DuplicateProvider { id: id.clone() }, false)
        .unwrap();
    assert_eq!(store.providers[1].abilities, wanted);
    // Setting them leaves the provider's version, and so its conversations,
    // as they were.
    store
        .edit(
            form(json!({"id": id, "abilities": {"images": "on"}})),
            false,
        )
        .unwrap();
    assert_eq!(
        store.providers[0].abilities,
        set(&[(Ability::Images, AbilityMode::On)])
    );
    assert_eq!(store.providers[0].version, version);
    store
        .edit(form(json!({"id": id, "abilities": {}})), false)
        .unwrap();
    assert!(store.providers[0].abilities.is_empty());

    // The forms of Grok Build, DSH and pi carry them the same way.
    for (op, protocol) in [
        ("saveGrokProvider", "responses"),
        ("saveDshProvider", "chat_completions"),
        ("savePiProvider", "messages"),
    ] {
        let mut store = Store::default();
        let edit: Edit = serde_json::from_value(json!({
            "op": op, "id": null, "baseUrl": "https://relay.example.invalid/v1",
            "token": "fixture", "protocol": protocol,
            "abilities": {"tool_ocr": "off", "x_search": "on"}
        }))
        .unwrap();
        store.edit(edit, false).unwrap();
        assert_eq!(
            store.providers[0].abilities,
            set(&[
                (Ability::XSearch, AbilityMode::On),
                (Ability::ToolOcr, AbilityMode::Off)
            ]),
            "{op}"
        );
    }
}

#[test]
fn dsh_writes_a_tool_only_for_a_taker_not_set_never_to_serve_it() {
    let mut store = Store::default();
    let save = |abilities: Option<serde_json::Value>| -> Edit {
        let mut edit = json!({
            "op": "saveDshProvider", "id": null, "baseUrl": "https://relay.example.invalid/v1",
            "token": "fixture", "protocol": "chat_completions",
            "takeWebSearch": true, "takeWebFetch": true
        });
        if let Some(abilities) = abilities {
            edit["abilities"] = abilities;
        }
        serde_json::from_value(edit).unwrap()
    };
    store.edit(save(None), false).unwrap();
    let wanted = dsh::web::wanted(&store);
    assert!(wanted.search && wanted.fetch);
    let id = store.providers[0].id.clone();
    let edit = json!({
        "op": "saveDshProvider", "id": id, "baseUrl": "https://relay.example.invalid/v1",
        "token": "", "protocol": "chat_completions",
        "abilities": {"tool_search": "off"}
    });
    store
        .edit(serde_json::from_value(edit).unwrap(), false)
        .unwrap();
    let wanted = dsh::web::wanted(&store);
    assert!(!wanted.search && wanted.fetch);
}

#[tokio::test]
async fn a_providers_view_shows_each_mode_and_what_was_learned() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = Gateway::new(dir.path().to_path_buf()).unwrap();
    gateway
        .edit(
            form(json!({"baseUrl": "https://relay.example.invalid/v1",
                "abilities": {"images": "off"}})),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let provider = gateway.0.inner.lock().store.providers[0].clone();
    let now = SystemTime::now();
    let until = gateway
        .abilities()
        .learn_unsupported(&provider, Ability::HostedSearch, now)
        .unwrap();
    let view = gateway.view();
    let abilities = &view.providers[0].abilities;
    assert_eq!(abilities.len(), Ability::ALL.len());
    let shown = serde_json::to_value(abilities).unwrap();
    assert_eq!(
        shown["hosted_search"],
        json!({
            "mode": "auto",
            "learnedUnsupportedUntil": until
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
        })
    );
    assert_eq!(
        shown["images"],
        json!({"mode": "off", "learnedUnsupportedUntil": null})
    );
    assert_eq!(
        shown["files"],
        json!({"mode": "auto", "learnedUnsupportedUntil": null})
    );
    // An edit of the provider's abilities forgets what it learned.
    gateway
        .edit(
            form(
                json!({"id": provider.id, "baseUrl": "https://relay.example.invalid/v1",
                "token": "", "abilities": {"images": "on"}}),
            ),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let view = gateway.view();
    let shown = serde_json::to_value(&view.providers[0].abilities).unwrap();
    assert_eq!(
        shown["hosted_search"]["learnedUnsupportedUntil"],
        json!(null)
    );
    assert_eq!(shown["images"]["mode"], "on");
}
