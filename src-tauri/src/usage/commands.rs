use super::{model::*, pricing, reprice, store, State};
use crate::{
    runtime::{Event, Runtime},
    storage::Result,
};
pub fn get_usage_state(r: &Runtime) -> Result<State> {
    Ok(r.usage.state())
}
pub fn calculate_usage_cost(
    input: super::calculator::Input,
) -> Result<super::calculator::Calculation> {
    super::calculator::calculate(input)
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalculatorModel {
    pub model: String,
    pub rates: Option<[String; 5]>,
}
pub async fn get_usage_calculator_models(
    r: &Runtime,
    client: String,
) -> Result<Vec<CalculatorModel>> {
    let service = r.usage.clone();
    let prices = r.usage.prices()?.clone();
    tokio::task::spawn_blocking(move || {
        let models = service.read(|db| super::query::calculator_models(&db.connection, &client))?;
        Ok(models
            .into_iter()
            .map(|model| {
                let rates = prices.quote(Some(&model)).million_rates();
                CalculatorModel { model, rates }
            })
            .collect())
    })
    .await
    .map_err(|_| failure("用量模型查询中断"))?
}
#[derive(serde::Serialize)]
pub struct RequestedModel {
    pub model: String,
    pub count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<&'static str>,
}
/// The model IDs Claude clients asked the gateway for over the last 7 days.
pub async fn get_claude_requested_models(r: &Runtime) -> Result<Vec<RequestedModel>> {
    let service = r.usage.clone();
    tokio::task::spawn_blocking(move || {
        let since = now() - 7 * 86_400_000;
        let models = service
            .read(|db| super::storage_v12::requested_models(&db.connection, "claude", since, 50))?;
        Ok(models
            .into_iter()
            .map(|(model, count)| {
                let family = crate::gateway::model_family(&model);
                RequestedModel {
                    model,
                    count,
                    family,
                }
            })
            .collect())
    })
    .await
    .map_err(|_| failure("用量模型查询中断"))?
}
pub async fn get_usage_calculator_totals(r: &Runtime, filter: Filter) -> Result<Totals> {
    let service = r.usage.clone();
    tokio::task::spawn_blocking(move || {
        service.read(|db| super::query::calculator_totals(&db.connection, &filter))
    })
    .await
    .map_err(|_| failure("用量查询中断"))?
}
pub async fn get_usage_dashboard(r: &Runtime, filter: Filter) -> Result<store::Dashboard> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.dashboard(&filter)))
        .await
        .map_err(|_| failure("用量查询中断"))?
}
pub async fn get_usage_trend(
    r: &Runtime,
    filter: Filter,
    split: super::trend::Split,
) -> Result<super::trend::Trend> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.trend(&filter, split)))
        .await
        .map_err(|_| failure("用量查询中断"))?
}
/// The models used with nothing to price them by.
pub async fn get_unpriced_usage(r: &Runtime, filter: Filter) -> Result<reprice::Unpriced> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.unpriced(&filter)))
        .await
        .map_err(|_| failure("用量查询中断"))?
}
/// What pricing history anew would come to. Writes nothing.
pub async fn preview_reprice(r: &Runtime, scope: reprice::Scope) -> Result<reprice::Preview> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.preview_reprice(scope))
        .await
        .map_err(|_| failure("费用试算中断"))?
}
/// Prices anew what `preview_reprice` answered `token` for, unless the prices
/// or what they are looked up by changed since. It goes on by itself:
/// `get_pricing` tells how far it is.
pub fn reprice_usage(r: &Runtime, token: String) -> Result<pricing::View> {
    let sink = r.sink();
    r.usage.reprice(&token, move |ended| {
        sink.emit(Event::Pricing);
        if ended {
            sink.emit(Event::Usage);
        }
    })?;
    Ok(r.usage.prices()?.view())
}
/// How often each provider's attempts failed and how soon it answered, bucket
/// by bucket over the filter's time and client. The journal says what failed,
/// the usage records what succeeded and how soon, and the gateways which host
/// each provider is on: those on one host are also said as one.
pub async fn get_usage_curves(r: &Runtime, filter: Filter) -> Result<super::curves::Curves> {
    use crate::gateway::ClientId;
    let s = r.usage.clone();
    let journal = r.diagnostics.clone();
    // Every client's, whichever the filter names: a provider is known by its
    // id alone, and only those with something in the range are drawn.
    let gateways = [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Agy,
        ClientId::Grok,
        ClientId::Dsh,
        ClientId::Pi,
    ]
    .map(|client| r.gateway(client).clone());
    tokio::task::spawn_blocking(move || {
        let at = now();
        let seconds = |ms: i64| ms.max(0) as u64 / 1000;
        let (since, failures, error) = journal.upstream_failures(
            seconds(filter.start.unwrap_or(0)),
            seconds(filter.end.unwrap_or(at)),
        );
        let since = i64::try_from(since.saturating_mul(1000)).unwrap_or(i64::MAX);
        let hosts = gateways
            .iter()
            .flat_map(|gateway| gateway.provider_hosts())
            .collect();
        let mut curves = s.read(|db| db.curves(&filter, since, &failures, &hosts, at))?;
        curves.journal_error = error;
        Ok(curves)
    })
    .await
    .map_err(|_| failure("用量曲线查询中断"))?
}
/// How fast the clients are spending right now. It is asked every couple of
/// seconds while a dial is on screen, and reads the last few minutes only.
pub async fn get_usage_speed(r: &Runtime) -> Result<super::speed::Speed> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.speed())
        .await
        .map_err(|_| failure("用量速率查询中断"))?
}
/// The history and the account periods as they are saved. Asking for the
/// quota is `refresh_antigravity_usage_quota`, which the page sends afterwards.
pub async fn get_antigravity_usage_stats(
    r: &Runtime,
    filter: Filter,
) -> Result<super::antigravity::AntigravityUsageStats> {
    let s = r.usage.clone();
    let now_ms = now();
    tokio::task::spawn_blocking(move || s.read(|db| db.antigravity_stats(&filter, now_ms)))
        .await
        .map_err(|_| failure("Antigravity 统计查询中断"))?
}
/// What asking for the quota of the saved Antigravity accounts came to.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRefresh {
    /// The saved periods are no longer the ones the statistics were read with.
    pub changed: bool,
    /// Why the quota of the signed-in account could not be read, to show
    /// beside the saved periods. Another account keeps what was last read.
    pub error: Option<String>,
}
pub async fn refresh_antigravity_usage_quota(r: &Runtime) -> Result<QuotaRefresh> {
    Ok(match r.usage.refresh_antigravity_quota().await {
        Ok(round) => QuotaRefresh {
            changed: round.changed,
            error: round.current.and_then(|id| round.failed.get(&id).cloned()),
        },
        Err(error) => QuotaRefresh {
            changed: false,
            error: Some(error.message),
        },
    })
}
pub async fn get_claude_usage_stats(
    r: &Runtime,
    filter: Filter,
) -> Result<super::antigravity::AntigravityUsageStats> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.claude_stats(&filter, now())))
        .await
        .map_err(|_| failure("Claude 统计查询中断"))?
}
/// The quota the usage page shows: of the saved account `account`, which is
/// answered with what was kept of it, or of the signed-in one.
pub async fn get_claude_usage_quota(
    r: &Runtime,
    refresh: bool,
    account: Option<String>,
) -> Result<super::claude_quota::View> {
    Ok(r.usage
        .claude_quota(r.home(crate::gateway::ClientId::Claude)?, refresh, account)
        .await)
}
/// The signed-in account's quota for the tray menu, read anew from Claude:
/// where it cannot be, the periods last read stand in for it as they do on
/// the usage page.
pub(crate) async fn claude_quota_for_tray(r: &Runtime) -> Result<super::claude_quota::View> {
    let view = r
        .usage
        .claude_quota(r.home(crate::gateway::ClientId::Claude)?, true, None)
        .await;
    Ok(super::claude_local::for_tray(view))
}
pub async fn get_usage_logs(r: &Runtime, filter: Filter) -> Result<store::Page> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.logs(&filter)))
        .await
        .map_err(|_| failure("日志查询中断"))?
}
pub async fn get_usage_detail(r: &Runtime, id: String) -> Result<Record> {
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.read(|db| db.detail(&id)))
        .await
        .map_err(|_| failure("详情查询中断"))?
}
pub fn set_usage_settings(r: &Runtime, settings: Settings) -> Result<State> {
    r.usage.configure(settings)
}
pub async fn sync_usage(r: &Runtime, rebuild: Option<String>) -> Result<State> {
    if rebuild
        .as_deref()
        .is_some_and(|s| !matches!(s, "codex" | "claude" | "grok" | "antigravity" | "pi"))
    {
        return Err(failure("未知的会话来源"));
    }
    let roots = r.usage_roots();
    let s = r.usage.clone();
    tokio::task::spawn_blocking(move || s.sync_roots(roots, rebuild.as_deref()))
        .await
        .map_err(|_| failure("同步中断"))?
}
/// What `forget_unmodeled_usage` found and did.
#[derive(serde::Serialize)]
pub struct Forgotten {
    /// The records under the key of a request that named no model and used
    /// no tokens.
    pub matched: u64,
    /// How many of them were removed: none where they were only counted.
    pub removed: u64,
}
/// Maintenance, which no page asks for: counts what the gateway kept under
/// the handed-out key `entry_key` of requests that tell nothing of what they
/// asked for (`store::Store::forget_unmodeled`), and removes it where
/// `dry_run` is given as `false`. Left out, it only counts.
pub fn forget_unmodeled_usage(
    r: &Runtime,
    entry_key: String,
    dry_run: Option<bool>,
) -> Result<Forgotten> {
    if entry_key.trim().is_empty() {
        return Err(failure("未指定访问 Key"));
    }
    let dry_run = dry_run.unwrap_or(true);
    let matched = r
        .usage
        .query(|store| store.forget_unmodeled(&entry_key, dry_run))?;
    let removed = if dry_run { 0 } else { matched };
    if removed > 0 {
        r.emit(Event::Usage);
    }
    Ok(Forgotten { matched, removed })
}
pub fn get_pricing(r: &Runtime) -> Result<pricing::View> {
    Ok(r.usage.prices()?.view())
}
pub async fn search_pricing(
    r: &Runtime,
    query: String,
    offset: usize,
    limit: usize,
    used: Option<bool>,
) -> Result<pricing::SearchPage> {
    if query.len() > 256 || limit == 0 || limit > 100 || offset > 100_000 {
        return Err(failure("定价查询参数无效"));
    }
    let prices = r.usage.prices()?.frozen();
    let service = r.usage.clone();
    tokio::task::spawn_blocking(move || {
        let used = used
            .unwrap_or(false)
            .then(|| service.read(|db| super::query::used_models(&db.connection)))
            .transpose()?;
        Ok(prices.search(&query, used.as_ref(), offset, limit))
    })
    .await
    .map_err(|_| failure("定价查询中断"))?
}
pub fn get_models_dev(r: &Runtime) -> Result<crate::models_dev::View> {
    Ok(r.usage.prices()?.models_dev.view())
}
/// The same as `update_pricing`, for a page that shows models.dev alone, whose
/// view says whether that could be read.
pub async fn update_models_dev(r: &Runtime) -> Result<crate::models_dev::View> {
    let _ = update_pricing(r).await;
    Ok(r.usage.prices()?.models_dev.view())
}
pub fn compare_model_prices(
    r: &Runtime,
    model: String,
    context: u64,
) -> Result<pricing::PriceComparison> {
    if model_id(Some(&model)).is_none() || context > 1_000_000_000_000 {
        return Err(failure("价格核对参数无效"));
    }
    Ok(r.usage.prices()?.compare(&model, context))
}
pub async fn configure_pricing(
    r: &Runtime,
    config: pricing::Config,
    expected_revision: String,
) -> Result<pricing::View> {
    let result = r.usage.prices()?.configure(config, &expected_revision)?;
    let service = r.usage.clone();
    tokio::task::spawn_blocking(move || service.backfill_prices())
        .await
        .map_err(|_| failure("价格补算中断"))??;
    r.emit(Event::Usage);
    r.emit(Event::Pricing);
    Ok(result)
}
pub async fn update_pricing(r: &Runtime) -> Result<pricing::View> {
    let result = r.usage.update_prices().await;
    r.emit(Event::Pricing);
    result
}
pub async fn reload_pricing(r: &Runtime) -> Result<pricing::View> {
    let result = r.usage.prices()?.reload()?;
    let service = r.usage.clone();
    tokio::task::spawn_blocking(move || service.backfill_prices())
        .await
        .map_err(|_| failure("价格补算中断"))??;
    r.emit(Event::Usage);
    r.emit(Event::Pricing);
    Ok(result)
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use std::sync::Arc;
    type R<'a> = tauri::State<'a, Arc<Runtime>>;

    #[tauri::command]
    pub fn open_pricing_directory(r: R<'_>) -> Result<()> {
        let p = r
            .usage
            .prices()?
            .path()
            .parent()
            .ok_or_else(|| failure("定价目录无效"))?;
        open::that(p).map_err(|_| failure("无法打开定价目录"))
    }

    fn format_bill_file_name(host: Option<&str>, platform: &str) -> String {
        let cleaned = host
            .map(str::trim)
            .map(|h| h.strip_suffix(".local").unwrap_or(h))
            .map(|h| {
                h.chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                            c
                        } else {
                            '-'
                        }
                    })
                    .collect::<String>()
                    .trim_matches(['-', '.'])
                    .to_string()
            })
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "localhost".into());
        format!("{cleaned}+{platform}.csv")
    }

    fn default_bill_file_name() -> String {
        format_bill_file_name(
            sysinfo::System::host_name().as_deref(),
            std::env::consts::OS,
        )
    }

    #[tauri::command]
    pub async fn export_usage_bill(
        r: R<'_>,
        app: tauri::AppHandle,
        request: crate::usage::billing::Request,
    ) -> Result<Option<crate::usage::billing::Exported>> {
        use tauri_plugin_dialog::DialogExt;
        request.validate()?;
        let service = r.usage.clone();
        let default_name = default_bill_file_name();
        tauri::async_runtime::spawn_blocking(move || {
            let Some(file) = app
                .dialog()
                .file()
                .set_title(if request.clean {
                    crate::i18n::tr!("导出账单并清理明细")
                } else {
                    crate::i18n::tr!("导出账单")
                })
                .set_file_name(&default_name)
                .add_filter("CSV", &["csv"])
                .blocking_save_file()
            else {
                return Ok(None);
            };
            let path = file
                .into_path()
                .map_err(|_| failure("请选择本地账单保存路径"))?;
            service.export_bill(&request, &path).map(Some)
        })
        .await
        .map_err(|_| failure("账单导出中断，明细清理结果请检查用量页"))?
    }

    #[cfg(test)]
    mod tests {
        use super::format_bill_file_name;

        #[test]
        fn formats_default_bill_file_name_with_hostname_and_platform() {
            assert_eq!(
                format_bill_file_name(Some("MacBook-Pro.local"), "macos"),
                "MacBook-Pro+macos.csv"
            );
            assert_eq!(
                format_bill_file_name(Some("  my host/1  "), "windows"),
                "my-host-1+windows.csv"
            );
            assert_eq!(format_bill_file_name(None, "linux"), "localhost+linux.csv");
        }
    }
}
#[cfg(feature = "desktop")]
pub use desktop::*;
