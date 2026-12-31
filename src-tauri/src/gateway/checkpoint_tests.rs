use super::*;
use crate::gateway::test_support::form;

/// A Codex gateway that runs in automatic mode over two queued providers.
async fn running(dir: &std::path::Path) -> (Gateway, PathBuf) {
    let home = dir.join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(
        ClientId::Codex.config(&home),
        "# keep\nmodel_provider='custom'\n[model_providers.custom]\nbase_url='https://a.example.invalid/v1'\nexperimental_bearer_token='fixture-a'\n",
    )
    .unwrap();
    std::fs::write(home.join("auth.json"), "unchanged-auth").unwrap();
    let gateway = Gateway::new(dir.join("data")).unwrap();
    let edit = |edit| {
        gateway.edit(edit, &gateway.view().revision, &home).unwrap();
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    edit(Edit::Settings {
        settings: Settings {
            port,
            network_probe: false,
            ..Default::default()
        },
    });
    for name in ["a", "b"] {
        edit(form(serde_json::json!({
            "baseUrl": format!("https://{name}.example.invalid/v1"),
            "token": format!("fixture-{name}"),
        })));
    }
    edit(Edit::Mode {
        mode: "auto".into(),
    });
    gateway
        .start(&gateway.view().revision, &home)
        .await
        .unwrap();
    (gateway, home)
}

#[tokio::test]
async fn a_checkpoint_that_cannot_be_written_is_not_tried_again_by_every_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (gateway, home) = running(dir.path()).await;
    let (first, second) = {
        let view = gateway.view();
        (view.providers[0].id.clone(), view.providers[1].id.clone())
    };
    let answered = || gateway.route(&second).unwrap().provider;
    let target = |provider: &Provider| {
        takeover::Pair::new(&provider.base_url, &provider.token).fingerprint()
    };
    let checkpoint = || {
        let state = gateway.0.inner.lock();
        state.store.resume.as_ref().unwrap().pair_hash.clone()
    };
    let before = checkpoint();
    assert_ne!(before, target(&answered()));

    // Another program has written the store, so the checkpoint is refused.
    let store = gateway.0.data.join("gateway.json");
    let saved = std::fs::read(&store).unwrap();
    std::fs::write(&store, [saved.as_slice(), b"\n"].concat()).unwrap();
    gateway.persist_success(&answered(), true).await;
    assert_eq!(
        gateway.0.inner.lock().error.take().as_deref(),
        Some("网关存储已被外部修改")
    );

    // The next answer of that provider finds nothing changed and tries nothing.
    gateway.persist_success(&answered(), true).await;
    {
        let state = gateway.0.inner.lock();
        assert_eq!(state.error, None);
        assert_ne!(state.last_successful.as_deref(), Some(second.as_str()));
    }
    assert_eq!(checkpoint(), before);

    // Once the settings change it is tried again, and written.
    std::fs::write(&store, &saved).unwrap();
    gateway
        .edit(
            Edit::RpmProvider {
                id: first,
                max_rpm: 7,
            },
            &gateway.view().revision,
            &home,
        )
        .unwrap();
    gateway.persist_success(&answered(), true).await;
    {
        let state = gateway.0.inner.lock();
        assert_eq!(state.error, None);
        assert_eq!(state.last_successful.as_deref(), Some(second.as_str()));
    }
    assert_eq!(checkpoint(), target(&answered()));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_checkpoint_refused_once_is_written_a_while_later_with_nothing_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (gateway, home) = running(dir.path()).await;
    let second = gateway.view().providers[1].id.clone();
    let answered = || gateway.route(&second).unwrap().provider;
    let recorded = || gateway.0.inner.lock().last_successful.clone();

    // A passing failure: for a moment the store was not what was saved.
    let store = gateway.0.data.join("gateway.json");
    let saved = std::fs::read(&store).unwrap();
    std::fs::write(&store, [saved.as_slice(), b"\n"].concat()).unwrap();
    gateway.persist_success(&answered(), true).await;
    assert!(gateway.0.inner.lock().error.take().is_some());
    std::fs::write(&store, &saved).unwrap();

    // The provider goes on answering and nothing is edited.
    gateway.persist_success(&answered(), true).await;
    assert_ne!(recorded().as_deref(), Some(second.as_str()));
    for again in gateway.0.inner.lock().failed_checkpoints.values_mut() {
        *again = Instant::now();
    }
    gateway.persist_success(&answered(), true).await;
    assert_eq!(gateway.0.inner.lock().error, None);
    assert_eq!(recorded().as_deref(), Some(second.as_str()));

    // Stopping hands the client the provider that answered last.
    gateway.stop().await.unwrap();
    let config = std::fs::read_to_string(ClientId::Codex.config(&home)).unwrap();
    assert!(config.contains("https://b.example.invalid/v1"), "{config}");
    assert!(config.contains("fixture-b"), "{config}");
}

#[tokio::test]
async fn a_degraded_provider_taken_out_of_the_queue_is_not_handed_back_on_stopping() {
    let dir = tempfile::tempdir().unwrap();
    let (gateway, home) = running(dir.path()).await;
    let first = gateway.route(&gateway.view().providers[0].id).unwrap();
    gateway.persist_success(&first.provider, true).await;
    let recorded = || gateway.0.inner.lock().last_successful.clone();
    assert_eq!(recorded().as_deref(), Some(first.provider.id.as_str()));

    // A finding about another version of the provider changes nothing.
    let refused = gateway.dequeue_degraded(&first.provider.id, "another-version");
    assert_eq!(refused.unwrap_err().code, code::CONFLICT);
    assert!(gateway.view().providers[0].queued);
    assert_eq!(recorded().as_deref(), Some(first.provider.id.as_str()));

    gateway
        .dequeue_degraded(&first.provider.id, &first.provider.version)
        .unwrap();
    assert!(!gateway.view().providers[0].queued);
    assert_eq!(recorded(), None);
    assert!(gateway.view().running);

    // The provider left in the queue is the one the client goes on with.
    gateway.stop().await.unwrap();
    let config = std::fs::read_to_string(ClientId::Codex.config(&home)).unwrap();
    assert!(config.contains("https://b.example.invalid/v1"), "{config}");
    assert!(config.contains("fixture-b"), "{config}");
}

#[tokio::test]
async fn the_provider_chosen_by_hand_is_handed_back_whatever_the_queue_lost() {
    let dir = tempfile::tempdir().unwrap();
    let (gateway, home) = running(dir.path()).await;
    let chosen = gateway.route(&gateway.view().providers[0].id).unwrap();
    let edit = |edit| {
        gateway.edit(edit, &gateway.view().revision, &home).unwrap();
    };
    edit(Edit::Select {
        id: chosen.provider.id.clone(),
    });
    assert_eq!(gateway.view().mode, "manual");
    gateway
        .dequeue_degraded(&chosen.provider.id, &chosen.provider.version)
        .unwrap();
    let view = gateway.view();
    assert!(!view.providers[0].queued);
    assert_eq!(view.selected.as_deref(), Some(chosen.provider.id.as_str()));
    gateway.stop().await.unwrap();
    let config = std::fs::read_to_string(ClientId::Codex.config(&home)).unwrap();
    assert!(config.contains("https://a.example.invalid/v1"), "{config}");
    assert!(config.contains("fixture-a"), "{config}");
}
