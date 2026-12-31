// 覆盖电源助手修复、取消与状态冲突。
//! Isolated helper transactions; no native power command or authorization UI runs.
use super::{
    follow,
    tests::{fixture, MockHelper, RepairGate},
    Service, State, Step,
};
use crate::gateway::{freeze::Gate, ClientId};
use parking_lot::Mutex;
use std::{
    sync::{atomic::Ordering, mpsc, Arc},
    time::Duration,
};

fn state(helper: &str, enabled: bool, minutes: u16, revision: &str) -> State {
    State {
        helper: helper.into(),
        supported: true,
        enabled,
        battery_sleep: minutes,
        revision: revision.into(),
    }
}

#[test]
fn missing_and_needs_repair_authorize_once_then_apply_the_original_intent() {
    for helper_status in ["notInstalled", "needsRepair"] {
        for (enabled, minutes) in [(false, 7), (true, 0), (true, 9)] {
            let original = state(helper_status, enabled, minutes, "fixture-before");
            let prepared = state("ready", enabled, minutes, "fixture-prepared");
            let actual = state(
                "ready",
                !enabled,
                if enabled { minutes } else { 0 },
                "fixture-after",
            );
            let (service, helper) = fixture(original.clone());
            helper.repair_to(prepared.clone());
            helper.reply(actual.clone(), None);

            assert_eq!(service.set(!enabled, &original.revision).unwrap(), actual);
            assert_eq!(helper.repair_count(), 1);
            assert_eq!(*helper.calls.lock(), [!enabled]);
        }
    }
}

#[test]
fn cancelled_authorization_and_failed_repair_preserve_power() {
    for helper_status in ["notInstalled", "needsRepair"] {
        for code in ["POWER_AUTH", "POWER_HELPER"] {
            let original = state(helper_status, false, 7, "fixture-before");
            let (service, helper) = fixture(original.clone());
            *helper.repair_error.lock() = Some(code);
            assert_eq!(
                service.set(true, &original.revision).unwrap_err().code,
                code
            );
            assert_eq!(service.state().unwrap(), original);
            assert_eq!(helper.repair_count(), 1);
            assert!(helper.calls.lock().is_empty());
        }
    }
}

#[test]
fn repair_returning_an_unavailable_helper_never_applies_or_prompts_twice() {
    let original = state("notInstalled", false, 7, "fixture-before");
    let (service, helper) = fixture(original.clone());
    helper.repair_to(state("needsRepair", false, 7, "fixture-repair-failed"));
    assert_eq!(
        service.set(true, &original.revision).unwrap_err().code,
        "POWER_HELPER"
    );
    assert_eq!(helper.repair_count(), 1);
    assert!(helper.calls.lock().is_empty());
}

#[test]
fn external_power_changes_during_repair_stop_before_apply() {
    for changed in ["enabled", "minutes", "supported"] {
        let original = state("needsRepair", false, 7, "fixture-before");
        let mut prepared = state("ready", false, 7, "fixture-external");
        match changed {
            "enabled" => prepared.enabled = true,
            "minutes" => prepared.battery_sleep = 19,
            _ => prepared.supported = false,
        }
        let (service, helper) = fixture(original.clone());
        helper.repair_to(prepared.clone());
        assert_eq!(
            service.set(true, &original.revision).unwrap_err().code,
            "CONFLICT",
            "{changed}"
        );
        assert_eq!(service.state().unwrap(), prepared);
        assert_eq!(helper.repair_count(), 1);
        assert!(helper.calls.lock().is_empty());
    }
}

#[test]
fn duplicate_click_during_authorization_is_busy_without_another_repair() {
    let original = state("notInstalled", false, 7, "fixture-before");
    let prepared = state("ready", false, 7, "fixture-prepared");
    let actual = state("ready", true, 0, "fixture-after");
    let (service, helper) = fixture(original.clone());
    helper.repair_to(prepared);
    helper.reply(actual.clone(), None);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *helper.repair_gate.lock() = Some(RepairGate {
        entered: entered_tx,
        release: Mutex::new(release_rx),
    });
    let service = Arc::new(service);
    let worker_service = service.clone();
    let revision = original.revision.clone();
    let worker = std::thread::spawn(move || worker_service.set(true, &revision));
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let duplicate = service.set(true, &original.revision);
    release_tx.send(()).unwrap();
    let result = worker.join().unwrap();
    assert_eq!(duplicate.unwrap_err().code, "BUSY");
    assert_eq!(result.unwrap(), actual);
    assert_eq!(helper.repair_count(), 1);
    assert_eq!(helper.calls.lock().len(), 1);
}

#[test]
fn ready_helper_is_reused_without_authorization() {
    let original = state("ready", false, 7, "fixture-before");
    let actual = state("ready", true, 0, "fixture-after");
    let (service, helper) = fixture(original.clone());
    helper.reply(actual.clone(), None);
    assert_eq!(service.set(true, &original.revision).unwrap(), actual);
    assert_eq!(helper.repair_count(), 0);
    assert_eq!(helper.reads.load(Ordering::SeqCst), 1);
    assert_eq!(*helper.calls.lock(), [true]);
}

#[test]
fn apply_errors_are_returned_without_retry_or_rollback() {
    for code in [
        "POWER",
        "POWER_AUTH",
        "POWER_HELPER",
        "CONFLICT",
        "FIXTURE_UNKNOWN",
    ] {
        let original = state("ready", false, 7, "fixture-before");
        let external = state("ready", false, 19, "fixture-external");
        let (service, helper) = fixture(original.clone());
        helper.reply(external.clone(), Some(code));
        assert_eq!(
            service.set(true, &original.revision).unwrap_err().code,
            code
        );
        assert_eq!(service.state().unwrap(), external);
        assert_eq!(helper.repair_count(), 0);
        assert_eq!(*helper.calls.lock(), [true]);
    }
}

#[test]
fn disable_if_enabled_turns_off_active_clamshell_and_repairs_when_needed() {
    let enabled = state("ready", true, 0, "fixture-enabled");
    let disabled = state("ready", false, 5, "fixture-disabled");
    let (service, helper) = fixture(enabled.clone());
    helper.reply(disabled.clone(), None);

    assert_eq!(service.disable_if_enabled(|| true).unwrap(), Some(disabled));
    assert_eq!(*helper.calls.lock(), [false]);
    assert_eq!(helper.repair_count(), 0);

    assert_eq!(service.disable_if_enabled(|| true).unwrap(), None);

    for not_ready in ["notInstalled", "needsRepair"] {
        let unready = state(not_ready, true, 0, "fixture-unready");
        let (service, helper) = fixture(unready);
        helper.repair_to(state("ready", true, 0, "fixture-repaired"));
        helper.reply(state("ready", false, 5, "fixture-disabled"), None);
        assert!(
            !service
                .disable_if_enabled(|| true)
                .unwrap()
                .unwrap()
                .enabled
        );
        assert_eq!(helper.repair_count(), 1);
        assert_eq!(helper.calls.lock().len(), 1);
    }
}

/// The steps a freeze asks for, each to be answered with whether it is settled.
type Asked = tokio::sync::mpsc::UnboundedReceiver<(Step, tokio::sync::oneshot::Sender<bool>)>;
fn followed(gate: &Gate) -> Asked {
    let (asks, asked) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(follow(gate.clone(), move |step| {
        let (settle, settled) = tokio::sync::oneshot::channel();
        asks.send((step, settle)).unwrap();
        async { settled.await.unwrap() }
    }));
    asked
}
async fn nothing_is_asked(asked: &mut Asked) {
    let soon = Duration::from_secs(1);
    assert!(tokio::time::timeout(soon, asked.recv()).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn the_setting_is_closed_once_a_freeze_has_drained_and_put_back_when_it_ends() {
    let gate = Gate::default();
    let mut asked = followed(&gate);
    let sent = gate.request(ClientId::Codex);
    assert!(sent.dispatch());
    gate.set(true).unwrap();
    nothing_is_asked(&mut asked).await;
    sent.finish();
    let (step, settle) = asked.recv().await.unwrap();
    assert!(matches!(step, Step::Close { waited, .. } if waited == Duration::from_secs(1)));
    settle.send(true).unwrap();
    // What comes in and waits is no freeze of its own.
    gate.request(ClientId::Codex).waiting();
    nothing_is_asked(&mut asked).await;
    gate.set(false).unwrap();
    let (step, settle) = asked.recv().await.unwrap();
    assert_eq!(step, Step::Restore);
    settle.send(true).unwrap();
    nothing_is_asked(&mut asked).await;
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_overtaken_is_asked_for_again_when_it_is_due() {
    let gate = Gate::default();
    let mut asked = followed(&gate);
    gate.set(true).unwrap();
    let (first, settle) = asked.recv().await.unwrap();
    // A request comes in before the setting was turned off.
    let late = gate.request(ClientId::Codex);
    assert!(!first.holds(&gate));
    settle.send(false).unwrap();
    nothing_is_asked(&mut asked).await;
    late.waiting();
    let (again, settle) = asked.recv().await.unwrap();
    assert!(again.holds(&gate) && first.holds(&gate));

    // Thawed and frozen again meanwhile: that is another freeze, of its own
    // length, which the one before has no say in.
    tokio::time::advance(Duration::from_secs(60)).await;
    gate.set(false).unwrap();
    gate.set(true).unwrap();
    assert!(!again.holds(&gate));
    settle.send(true).unwrap();
    let (step, settle) = asked.recv().await.unwrap();
    assert!(matches!(step, Step::Close { waited, .. } if waited.is_zero()));
    settle.send(true).unwrap();

    // Frozen again before the setting was put back, which is still owed.
    gate.set(false).unwrap();
    let (step, settle) = asked.recv().await.unwrap();
    gate.set(true).unwrap();
    assert!(step == Step::Restore && !step.holds(&gate));
    let _late = gate.request(ClientId::Codex);
    settle.send(false).unwrap();
    nothing_is_asked(&mut asked).await;
    gate.set(false).unwrap();
    assert_eq!(asked.recv().await.unwrap().0, Step::Restore);
}

fn closed_by_a_freeze() -> (Service, Arc<MockHelper>, State, State) {
    let enabled = state("ready", true, 0, "fixture-enabled");
    let disabled = state("ready", false, 5, "fixture-disabled");
    let (service, helper) = fixture(enabled.clone());
    helper.reply(disabled.clone(), None);
    assert!(service.disable_if_enabled(|| true).unwrap().is_some());
    (service, helper, enabled, disabled)
}

#[test]
fn a_thaw_puts_back_what_the_freeze_turned_off_and_only_once() {
    let (service, helper, enabled, _) = closed_by_a_freeze();
    // Frozen again while the setting was read: it is still owed.
    let reads = helper.reads.load(Ordering::SeqCst);
    let frozen_again = || {
        assert_eq!(helper.reads.load(Ordering::SeqCst), reads + 1);
        false
    };
    assert_eq!(service.restore(frozen_again).unwrap(), None);
    assert_eq!(service.disable_if_enabled(|| true).unwrap(), None);
    helper.reply(enabled.clone(), None);
    assert_eq!(service.restore(|| true).unwrap(), Some(enabled));
    assert_eq!(service.restore(|| true).unwrap(), None);
    assert_eq!(*helper.calls.lock(), [false, true]);
    assert_eq!(helper.repair_count(), 0);
}

#[test]
fn a_thaw_leaves_alone_what_the_freeze_did_not_turn_off() {
    // It was off by itself.
    let (service, helper) = fixture(state("ready", false, 5, "fixture-disabled"));
    assert_eq!(service.disable_if_enabled(|| true).unwrap(), None);
    assert_eq!(service.restore(|| true).unwrap(), None);
    assert!(helper.calls.lock().is_empty());

    // The user turned it on and off again, which is the same revision.
    let (service, helper, enabled, disabled) = closed_by_a_freeze();
    helper.reply(enabled.clone(), None);
    service.set(true, &disabled.revision).unwrap();
    helper.reply(disabled.clone(), None);
    service.set(false, &enabled.revision).unwrap();
    assert_eq!(service.state().unwrap(), disabled);
    assert_eq!(service.restore(|| true).unwrap(), None);
    assert_eq!(*helper.calls.lock(), [false, true, false]);

    // Another program changed it.
    let (service, helper, ..) = closed_by_a_freeze();
    let elsewhere = state("ready", false, 17, "fixture-external");
    helper.repair_to(elsewhere.clone());
    service.install().unwrap();
    assert_eq!(service.restore(|| true).unwrap(), None);
    assert_eq!(service.state().unwrap(), elsewhere);
    assert_eq!(*helper.calls.lock(), [false]);
}

#[test]
fn a_thaw_asks_for_no_authorization() {
    let (service, helper, _, disabled) = closed_by_a_freeze();
    helper.lose();
    let error = service.restore(|| true).unwrap_err();
    assert_eq!(error.code, "POWER_HELPER");
    assert_eq!(service.state().unwrap().revision, disabled.revision);
    assert_eq!(helper.repair_count(), 0);
    assert_eq!(*helper.calls.lock(), [false]);
}

/// The thaw comes while the setting is being turned off: whichever of the two
/// is done first, the setting is on in the end.
#[test]
fn a_thaw_during_the_close_still_puts_the_setting_back() {
    let initial = state("notInstalled", true, 0, "fixture-initial");
    let (service, helper) = fixture(initial);
    helper.repair_to(state("ready", true, 0, "fixture-repaired"));
    helper.reply(state("ready", false, 5, "fixture-disabled"), None);
    helper.reply(state("ready", true, 0, "fixture-enabled"), None);
    let (entered, reached) = mpsc::channel();
    let (release, released) = mpsc::channel();
    *helper.repair_gate.lock() = Some(RepairGate {
        entered,
        release: Mutex::new(released),
    });
    let service = Arc::new(service);
    let closing = {
        let service = service.clone();
        std::thread::spawn(move || service.disable_if_enabled(|| true).unwrap())
    };
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let restoring = {
        let service = service.clone();
        std::thread::spawn(move || service.restore(|| true).unwrap())
    };
    release.send(()).unwrap();
    assert!(!closing.join().unwrap().unwrap().enabled);
    assert!(restoring.join().unwrap().unwrap().enabled);
    assert_eq!(*helper.calls.lock(), [false, true]);

    // The other way round there is nothing to close by then.
    let (service, helper) = fixture(state("ready", true, 0, "fixture-enabled"));
    assert_eq!(service.restore(|| true).unwrap(), None);
    assert_eq!(service.disable_if_enabled(|| false).unwrap(), None);
    assert!(helper.calls.lock().is_empty());
}

#[test]
fn automatic_close_keeps_cancelled_and_failed_authorization_available_for_manual_retry() {
    for code in ["POWER_AUTH", "POWER_HELPER"] {
        let initial = state("notInstalled", true, 0, "fixture-initial");
        let (service, helper) = fixture(initial.clone());
        *helper.repair_error.lock() = Some(code);
        assert_eq!(service.disable_if_enabled(|| true).unwrap_err().code, code);
        assert_eq!(service.state().unwrap(), initial);
        assert_eq!(helper.repair_count(), 1);
        assert!(helper.calls.lock().is_empty());
        *helper.repair_error.lock() = None;
        helper.repair_to(state("ready", true, 0, "fixture-repaired"));
        helper.reply(state("ready", false, 5, "fixture-disabled"), None);
        assert!(!service.set(false, &initial.revision).unwrap().enabled);
        assert_eq!(helper.repair_count(), 2);
    }
}

#[test]
fn thawing_during_authorization_prevents_automatic_close() {
    let initial = state("notInstalled", true, 0, "fixture-initial");
    let (service, helper) = fixture(initial);
    let prepared = state("ready", true, 0, "fixture-repaired");
    helper.repair_to(prepared.clone());
    assert!(service
        .disable_if_enabled(|| helper.repair_count() == 0)
        .unwrap()
        .is_none());
    assert_eq!(service.state().unwrap(), prepared);
    assert_eq!(helper.repair_count(), 1);
    assert!(helper.calls.lock().is_empty());
}

#[test]
fn authenticated_helper_state_is_validated() {
    let value = serde_json::json!({"supported":true,"enabled":true,"batterySleep":17});
    let state = super::helper_state(&value).unwrap();
    assert_eq!(state, State::new(true, true, 17));
    assert_eq!(state.helper, "ready");
    for (key, invalid) in [
        ("supported", serde_json::Value::Null),
        ("enabled", serde_json::json!("false")),
        ("batterySleep", serde_json::json!(1441)),
    ] {
        let mut bad = value.clone();
        bad[key] = invalid;
        assert!(super::helper_state(&bad).is_err());
    }
}
