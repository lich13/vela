//! What the panel says, in the language shown. A gateway words itself in
//! Simplified Chinese, a server's as this machine's, and what an action came to
//! is kept as it was told: it is put into the language as the last thing before
//! it is drawn.

use super::*;
use crate::i18n::{locale, said, Locale};

/// The units Vela itself gives an amount that came with none.
const UNITS: [&str; 2] = ["额度单位", "自定义单位"];
/// What stands for a provider and a model that a wait does not have.
const NOBODY: [&str; 2] = ["等待供应商", "未指定模型"];

fn put(text: &mut String) {
    *text = said(text).into_owned();
}
/// Each clause of a line for itself: some are a model's name or a number.
fn put_line(text: &mut String) {
    let told: Vec<_> = text.split(CLAUSES).map(said).collect();
    *text = told.join(CLAUSES);
}
/// An amount with its unit, or what is said in place of one.
fn put_amount(text: &mut String) {
    for unit in UNITS {
        *text = text.replace(unit, &said(unit));
    }
    put(text);
}
fn put_plans(unit: &mut Option<String>, plans: &mut [QuotaPlanRowModel]) {
    unit.iter_mut().for_each(put);
    for plan in plans {
        put(&mut plan.name);
        plan.reset_text.iter_mut().for_each(put);
        for amount in [
            &mut plan.remaining_text,
            &mut plan.used_text,
            &mut plan.total_text,
        ] {
            put_amount(amount);
        }
    }
}
fn put_quota(quota: &mut QuotaCardModel) {
    let detail = &mut quota.detail;
    let amounts = [
        &mut quota.compact_value,
        &mut quota.headline,
        &mut detail.headline,
    ];
    amounts.into_iter().for_each(put_amount);
    put(&mut quota.refresh_title);
    let texts = [
        &mut quota.subscription_label,
        &mut detail.key_only_banner,
        &mut detail.updated_title,
        &mut detail.key_warning,
        &mut detail.expiry_text,
    ];
    texts.into_iter().flatten().for_each(put);
    detail.error_text.iter_mut().for_each(put_line);
    for subscription in &mut detail.subscriptions {
        put(&mut subscription.title);
        let texts = [
            &mut subscription.status_badge,
            &mut subscription.expires_text,
        ];
        texts.into_iter().flatten().for_each(put);
        put_plans(&mut subscription.unit_badge, &mut subscription.plans);
    }
    put_plans(&mut detail.standalone_unit, &mut detail.standalone_plans);
    for row in &mut detail.usage_rows {
        put(&mut row.label);
    }
}
fn put_provider(provider: &mut ProviderCardModel) {
    let texts = [
        &mut provider.select_label,
        &mut provider.queue_label,
        &mut provider.concurrency_label,
    ];
    texts.into_iter().for_each(put);
    provider.handoff_status.iter_mut().for_each(put);
    provider.runtime_alert.iter_mut().for_each(put_line);
    put_quota(&mut provider.quota);
}
fn put_wait(wait: &mut LongWaitModel) {
    for name in [&mut wait.provider_name, &mut wait.model] {
        if NOBODY.contains(&name.as_str()) {
            put(name);
        }
    }
    put(&mut wait.phase_text);
    put_line(&mut wait.timing_text);
    let texts = [&mut wait.received_text, &mut wait.rate_text];
    texts.into_iter().flatten().for_each(put);
}

/// Puts what was told of the instance shown, and what the panel has to say
/// for a while, into the language shown. The names users give stay.
pub(super) fn put_model(model: &mut QuickPanelViewModel) {
    if locale() == Locale::Hans {
        return;
    }
    put(&mut model.freeze.label);
    put(&mut model.freeze.button_label);
    for stage in &mut model.freeze.stages {
        put(&mut stage.name);
    }
    if let Some(gateway) = &mut model.gateway {
        let texts = [
            &mut gateway.status_label,
            &mut gateway.mode_label,
            &mut gateway.power_label,
        ];
        texts.into_iter().for_each(put);
        let texts = [&mut gateway.waiting_badge, &mut gateway.power_blocked];
        texts.into_iter().flatten().for_each(put);
        gateway.long_waits.iter_mut().for_each(put_wait);
        gateway.providers.iter_mut().for_each(put_provider);
    }
    if let Some(absent) = &mut model.absent {
        put(&mut absent.title);
        absent.detail.iter_mut().for_each(put);
    }
    let texts = [
        &mut model.error_banner,
        &mut model.notice_banner,
        &mut model.standing_error,
        &mut model.limit_error,
        &mut model.controls.power_error,
        &mut model.controls.clamshell_read_error,
    ];
    texts.into_iter().flatten().for_each(put);
}
