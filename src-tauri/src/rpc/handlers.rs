//! The shared commands that belong to no single service: accounts,
//! preferences, the clients' configuration files, the gateways and the journal.
use crate::{
    configuration,
    core::{exchange, Preferences, ViewState},
    errors::code,
    events, exchange_template, gateway,
    gateway::ClientId,
    models_dev, official,
    runtime::Runtime,
    storage::{self, AppError, Result},
    usage,
};
use std::{path::Path, sync::Arc};

pub(crate) fn get_state(r: &Runtime) -> Result<ViewState> {
    r.state()
}
pub(crate) async fn switch_account(
    r: &Runtime,
    id: String,
    expected_revision: String,
) -> Result<ViewState> {
    let _connection_guard = r.official_tx.lock().await;
    let mut core = r.core.lock();
    let official_view = core.official_view();
    if official::blocks_gateway(&r.data) && official_view.account_id.as_deref() != Some(id.as_str())
    {
        return Err(AppError::new(
            code::OFFICIAL_MODE,
            "请先关闭官方账号连接，再切换其他账号",
        ));
    }
    let result = core.switch_account(&id, &expected_revision);
    drop(core);
    match result {
        Ok(s) => {
            r.publish(s.clone());
            Ok(s)
        }
        Err(e) => {
            let _ = r.refresh();
            Err(e)
        }
    }
}
pub(crate) async fn use_official_account(
    r: &Runtime,
    account_id: String,
    expected_auth_revision: String,
    expected_config_revision: String,
) -> Result<ViewState> {
    let switch = |auth_revision: &str| {
        r.core
            .lock()
            .switch_account(&account_id, auth_revision)
            .map(|_| ())
    };
    use_official_account_by(
        r,
        &account_id,
        &expected_auth_revision,
        &expected_config_revision,
        switch,
    )
    .await
}
/// `switch` writes the account's login over the auth.json at the revision it
/// is given.
pub(super) async fn use_official_account_by(
    r: &Runtime,
    account_id: &str,
    expected_auth_revision: &str,
    expected_config_revision: &str,
    switch: impl FnOnce(&str) -> Result<()>,
) -> Result<ViewState> {
    let _official_guard = r.official_tx.lock().await;
    r.refuse_if_leaving()?;
    let state = r.state()?;
    let account = state
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .ok_or_else(|| AppError::new(code::ACCOUNT, "账号不存在"))?;
    if account.kind != "chatgpt" {
        return Err(AppError::new(
            code::OFFICIAL_MODE,
            "只有 ChatGPT 账号可以使用官方连接",
        ));
    }
    if state.official_mode.enabled {
        if state.official_mode.account_id.as_deref() == Some(account_id) {
            return Ok(state);
        }
        return Err(AppError::new(
            code::OFFICIAL_MODE,
            "已有官方账号连接，请先关闭",
        ));
    }
    if r.gateway.try_view()?.recovery_pending && !r.gateway.try_view()?.running {
        return Err(AppError::new(
            code::RECOVERY,
            "Codex 的客户端配置尚未恢复，请先在网关页点“恢复配置”",
        ));
    }
    let home = r.home(ClientId::Codex)?;
    // What would refuse the switch is told while the gateway still runs.
    let config_revision = r.gateway.read_config(&home)?.revision;
    if config_revision != expected_config_revision && !expected_config_revision.is_empty() {
        return Err(AppError::new(
            code::CONFLICT,
            "Codex 配置已变化，请刷新后重试",
        ));
    }
    r.core
        .lock()
        .check_switch(account_id, expected_auth_revision)?;
    official::check(&r.data, &home, &config_revision)?;
    if !r.gateway.try_view()?.running {
        official::enable_with_switch(&r.data, &home, account_id, &config_revision, || {
            switch(expected_auth_revision)
        })?;
    } else {
        let kept_key = gateway::manages_auth(&r.data, &home);
        let before = storage::read_user_optional(&home.join("auth.json"))?;
        r.gateway.stop_checked(None).await?;
        // The stop put back the key the gateway kept in auth.json. Any other
        // change was not its doing, and is not written over.
        let left = CodexFiles::read(&home)?;
        if left.auth != before
            && !(kept_key && apart_from_key(&left.auth) == apart_from_key(&before))
        {
            let _ = r.refresh();
            return Err(AppError::new(
                code::CONFLICT,
                "停用网关期间账号文件已被其他程序修改，未切换账号，网关保持停用",
            ));
        }
        let enabled = official::enable_with_switch(
            &r.data,
            &home,
            account_id,
            &storage::revision(left.config.as_deref()),
            || switch(&storage::revision(left.auth.as_deref())),
        );
        if let Err(error) = enabled {
            let error = resume_after_failed_switch(r, &home, &left, error).await;
            let _ = r.refresh();
            return Err(error);
        }
    }
    let next = r.refresh()?;
    r.notice("官方账号已启用，请重新打开 Codex");
    Ok(next)
}
/// The two files of Codex's that using the official account writes.
#[derive(PartialEq)]
struct CodexFiles {
    config: Option<Vec<u8>>,
    auth: Option<Vec<u8>>,
}
impl CodexFiles {
    fn read(home: &Path) -> Result<Self> {
        Ok(Self {
            config: storage::read_user_optional(&home.join("config.toml"))?,
            auth: storage::read_user_optional(&home.join("auth.json"))?,
        })
    }
}
/// What an auth.json holds besides the API key and the mode that goes with
/// one, which are all a gateway changes in it.
fn apart_from_key(auth: &Option<Vec<u8>>) -> Option<serde_json::Value> {
    let mut value: serde_json::Value = serde_json::from_slice(auth.as_deref()?).ok()?;
    let fields = value.as_object_mut()?;
    fields.remove("auth_mode");
    fields.remove("OPENAI_API_KEY");
    Some(value)
}
/// Has the gateway that was stopped for the switch take Codex over again,
/// now that the switch failed with `error`; what became of it is told with
/// the failure. It does only where Codex's files are as the stop left them:
/// over a switch left half done it would take over neither connection.
async fn resume_after_failed_switch(
    r: &Runtime,
    home: &Path,
    left: &CodexFiles,
    error: AppError,
) -> AppError {
    let restored = !official::blocks_gateway(&r.data)
        && CodexFiles::read(home).is_ok_and(|files| files == *left);
    let outcome = if !restored {
        "登录或配置未能完全还原，网关保持停用，请检查后再启用".to_owned()
    } else {
        // `start_gateway_for` would wait for the lock the caller holds.
        match r
            .gateway
            .start_checked(&r.gateway.revision(), home, None)
            .await
        {
            Ok(_) => "网关已恢复运行".to_owned(),
            Err(e) => format!("网关未能恢复运行：{}", e.message),
        }
    };
    AppError::new(&error.code, &format!("{}；{outcome}", error.message))
}
pub(crate) async fn disable_official_account(r: &Runtime) -> Result<ViewState> {
    let _official_guard = r.official_tx.lock().await;
    let home = r.home(ClientId::Codex)?;
    official::disable(&r.data, &home)?;
    let next = r.refresh()?;
    r.notice("官方连接已关闭，配置已恢复");
    Ok(next)
}
pub(crate) fn import_current(r: &Runtime) -> Result<ViewState> {
    let mut c = r.core.lock();
    let path = c.home().join("auth.json");
    c.import_file(&path, None)?;
    drop(c);
    r.refresh()
}
pub(crate) fn rename_account(r: &Runtime, id: String, name: String) -> Result<ViewState> {
    r.core.lock().rename(&id, &name)?;
    r.refresh()
}
pub(crate) fn delete_account(r: &Runtime, id: String) -> Result<ViewState> {
    if r.sign_ins().codex_account.as_deref() == Some(id.as_str()) {
        return Err(AppError::new(
            code::LOGIN_BUSY,
            "该账号正在刷新登录，请先取消或等待完成",
        ));
    }
    r.core.lock().delete(&id)?;
    r.refresh()
}
/// Lists the accounts of the documents a desktop app read from the files of
/// an import and keeps them for the commit. The documents hold logins; the
/// list holds none.
pub(crate) fn preview_account_documents(
    r: &Runtime,
    documents: Vec<serde_json::Value>,
) -> Result<exchange::Preview> {
    r.core.lock().exchange_preview_docs(documents)
}
pub(crate) async fn commit_account_import(
    r: &Runtime,
    token: String,
    selected: Vec<exchange::Selection>,
    expected_revision: String,
) -> Result<ViewState> {
    let _guard = r.official_tx.lock().await;
    r.core
        .lock()
        .exchange_commit(&token, &selected, &expected_revision)?;
    r.refresh()
}
pub(crate) fn cancel_account_exchange(r: &Runtime, token: String) -> Result<()> {
    r.core.lock().exchange_cancel(&token);
    Ok(())
}
pub(crate) fn preview_account_export(r: &Runtime) -> Result<exchange::ExportPreview> {
    let mut core = r.core.lock();
    core.exchange_prune();
    Ok(core.exchange_export_preview())
}
/// Whether the accounts `ids` name can be exported for Sub2API without a
/// template being chosen first.
pub(crate) fn account_template_ready(r: &Runtime, ids: Vec<String>) -> Result<bool> {
    Ok(r.core.lock().exchange_template_ready(&ids))
}
/// Takes the OAuth template out of the document a desktop app read from a
/// Sub2API file, which holds that file's logins.
pub(crate) fn prepare_account_template_document(
    r: &Runtime,
    document: serde_json::Value,
) -> Result<exchange_template::Prepared> {
    r.core.lock().exchange_prepare_template_doc(document)
}
pub(crate) fn select_account_template(r: &Runtime, token: String, id: usize) -> Result<()> {
    r.core.lock().exchange_select_template(&token, id)
}
/// The chosen accounts as documents with their logins, for a desktop app to
/// write into the files of an export.
pub(crate) fn export_account_documents(
    r: &Runtime,
    ids: Vec<String>,
    expected_revision: String,
    format: String,
) -> Result<Vec<serde_json::Value>> {
    r.core
        .lock()
        .exchange_export_documents(&ids, &expected_revision, &format)
}
pub(crate) fn read_config(r: &Runtime, client_id: ClientId) -> Result<configuration::Document> {
    gateway::Gateway::client_file(client_id)?;
    r.gateway(client_id).read_config(&r.home(client_id)?)
}
pub(crate) fn read_previous_config(r: &Runtime, client_id: ClientId) -> Result<String> {
    gateway::Gateway::client_file(client_id)?;
    r.gateway(client_id).previous_config()
}
pub(crate) fn validate_config(client_id: ClientId, text: String) -> Result<()> {
    gateway::Gateway::client_file(client_id)?;
    configuration::validate(client_id, &text)
}
pub(crate) async fn save_config(
    r: &Runtime,
    text: String,
    expected_revision: String,
    client_id: ClientId,
) -> Result<configuration::Document> {
    gateway::Gateway::client_file(client_id)?;
    let _official_guard = r.official_tx.lock().await;
    let home = r.home(client_id)?;
    if client_id == ClientId::Codex {
        official::guard_save(&r.data, &home, &text)?;
    }
    let doc = r
        .gateway(client_id)
        .save_config(&home, &text, &expected_revision)
        .map_err(|e| r.config_failure(client_id, e))?;
    r.publish_config(client_id, &doc.revision, doc.guarded);
    r.refresh()?;
    Ok(doc)
}
pub(crate) fn set_quota_refresh(
    r: &Runtime,
    seconds: u64,
    expected_seconds: u64,
) -> Result<ViewState> {
    let state = r.core.lock().set_quota_refresh(seconds, expected_seconds)?;
    r.set_quota_interval(seconds);
    r.publish(state.clone());
    Ok(state)
}
pub(crate) async fn set_preferences(
    r: &Runtime,
    mut preferences: Preferences,
) -> Result<ViewState> {
    let _official_guard = r.official_tx.lock().await;
    if r.sign_ins().codex {
        return Err(AppError::new(code::LOGIN_BUSY, "请先完成或取消登录"));
    }
    if (r.gateway.guarded_home() || official::blocks_gateway(&r.data))
        && r.core.lock().preferences().codex_home != preferences.codex_home
    {
        return Err(AppError::new(
            code::GATEWAY_ACTIVE,
            "更换 Codex 目录前请先停用网关并恢复配置",
        ));
    }
    if r.claude.guarded_home() && r.core.lock().preferences().claude_home != preferences.claude_home
    {
        return Err(AppError::new(
            code::GATEWAY,
            "更换 Claude Code 目录前请先停用网关并恢复配置",
        ));
    }
    if r.dsh.guarded_home() && r.core.lock().preferences().dsh_home != preferences.dsh_home {
        return Err(AppError::new(
            code::GATEWAY,
            "更换 DSH 目录前请先停用网关并恢复配置",
        ));
    }
    if r.grok.guarded_home() && r.core.lock().preferences().grok_home != preferences.grok_home {
        return Err(AppError::new(
            code::GATEWAY,
            "更换 Grok Build 目录前请先停用网关并恢复配置",
        ));
    }
    if r.pi.guarded_home() && r.core.lock().preferences().pi_home != preferences.pi_home {
        return Err(AppError::new(
            code::GATEWAY,
            "更换 pi 目录前请先停用网关并恢复配置",
        ));
    }
    let s = {
        let mut core = r.core.lock();
        preferences.quota_refresh_seconds = core.preferences().quota_refresh_seconds;
        core.set_preferences(preferences)?
    };
    r.set_quota_interval(s.preferences.quota_refresh_seconds);
    r.gateway.observe_home(&r.home(ClientId::Codex)?);
    r.claude.observe_home(&r.home(ClientId::Claude)?);
    r.grok.observe_home(&r.home(ClientId::Grok)?);
    r.dsh.observe_home(&r.home(ClientId::Dsh)?);
    r.pi.observe_home(&r.home(ClientId::Pi)?);
    r.publish(s.clone());
    Ok(s)
}

pub(crate) fn get_gateway_freeze(r: &Runtime) -> Result<gateway::freeze::View> {
    Ok(r.gateway.freeze_gate().view())
}
pub(crate) fn set_gateway_frozen(
    r: &Runtime,
    frozen: bool,
    client_id: Option<ClientId>,
) -> Result<gateway::freeze::View> {
    let gate = r.gateway.freeze_gate();
    match client_id {
        Some(client) => gate.set_selected(Some(client), frozen),
        None => gate.set(frozen),
    }
}
pub(crate) fn set_gateway_freeze_resume(
    r: &Runtime,
    client_id: ClientId,
    resume_at: Option<i64>,
) -> Result<gateway::freeze::View> {
    r.gateway
        .freeze_gate()
        .schedule(client_id, resume_at, usage::model::now())
}
pub(crate) fn get_gateway(r: &Runtime, client_id: ClientId) -> Result<gateway::View> {
    if let Ok(home) = r.home(client_id) {
        r.gateway(client_id).observe_home(&home);
    }
    r.gateway(client_id).try_view()
}
pub(crate) fn get_gateway_directory(
    r: &Runtime,
) -> Result<std::collections::HashMap<ClientId, gateway::DirectoryClientView>> {
    Ok([
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Agy,
        ClientId::Grok,
        ClientId::Dsh,
        ClientId::Pi,
    ]
    .into_iter()
    .map(|client| (client, r.gateway(client).directory_view()))
    .collect())
}
pub(crate) fn quick_snapshot(
    r: &Runtime,
    client_id: ClientId,
    cancelling: Option<Vec<String>>,
) -> Result<crate::quick_model::Snapshot> {
    let cancelling = cancelling.unwrap_or_default().into_iter().collect();
    Ok(crate::quick_model::snapshot(r, client_id, &cancelling))
}
pub(crate) fn cancel_gateway_wait(
    r: &Runtime,
    client_id: ClientId,
    request_id: String,
) -> Result<&'static str> {
    Ok(r.gateway(client_id).interrupt_wait(&request_id))
}
pub(crate) fn get_gateway_models(
    r: &Runtime,
    client_id: ClientId,
) -> Result<gateway::model_list::View> {
    r.gateway(client_id).gateway_models()
}
pub(crate) async fn refresh_gateway_models(
    r: &Runtime,
    client_id: ClientId,
    provider_ids: Option<Vec<String>>,
) -> Result<gateway::model_list::View> {
    r.gateway(client_id)
        .refresh_gateway_models(provider_ids)
        .await
}
/// Downloads OpenAI's Codex catalog now instead of at the day's turn.
pub(crate) async fn update_codex_catalog(r: &Runtime) -> Result<gateway::View> {
    r.gateway.refresh_official_catalog(true).await?;
    r.gateway.try_view()
}
pub(crate) fn search_models_dev(
    r: &Runtime,
    query: String,
    limit: Option<usize>,
) -> Result<models_dev::Search> {
    Ok(r.usage
        .prices()?
        .models_dev
        .search(&query, limit.unwrap_or(50)))
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn edit_model_list(
    r: &Runtime,
    client_id: ClientId,
    op: gateway::model_list::Operation,
    id: String,
    source: Option<String>,
    context: Option<u64>,
    efforts: Option<Vec<String>>,
    output: Option<u64>,
    images: Option<bool>,
) -> Result<gateway::model_list::View> {
    r.gateway(client_id).edit_model_list(
        op,
        &id,
        source.as_deref(),
        gateway::model_list::Custom {
            context,
            efforts,
            output,
            images,
        },
    )
}
/// DeepSeek's own key as DSH is set up with it now, told by its last
/// characters alone.
pub(crate) fn get_dsh_deepseek_key(r: &Runtime) -> Result<gateway::dsh::official::KeyView> {
    Ok(gateway::dsh::official::key_view(&r.home(ClientId::Dsh)?))
}
pub(crate) async fn dsh_official_models(
    r: &Runtime,
    refresh: bool,
) -> Result<gateway::dsh::official::CatalogView> {
    r.dsh
        .dsh_official_models(&r.home(ClientId::Dsh)?, refresh)
        .await
}
pub(crate) fn preview_dsh_profile(
    r: &Runtime,
    profile: Option<String>,
) -> Result<gateway::dsh::Preview> {
    r.dsh
        .preview_dsh(&r.home(ClientId::Dsh)?, profile.as_deref())
}
pub(crate) async fn attach_dsh_profiles(
    r: &Runtime,
    options: gateway::dsh::Options,
    all: bool,
    expected_revision: String,
    preview_revision: String,
    keep_chosen: Option<bool>,
    add_official_key: Option<bool>,
) -> Result<gateway::dsh::Batch> {
    r.dsh
        .attach_dsh_profiles(
            &r.home(ClientId::Dsh)?,
            options,
            all,
            &expected_revision,
            Some(&preview_revision),
            keep_chosen.unwrap_or(false),
            add_official_key.unwrap_or(false),
        )
        .await
        .map_err(|e| r.config_failure(ClientId::Dsh, e))
}
pub(crate) fn read_dsh_file(
    r: &Runtime,
    profile: Option<String>,
    key: gateway::dsh::editor::FileKey,
) -> Result<gateway::dsh::editor::FileView> {
    r.dsh
        .read_dsh_file(&r.home(ClientId::Dsh)?, profile.as_deref(), key)
}
pub(crate) fn read_previous_dsh_file(
    r: &Runtime,
    profile: Option<String>,
    key: gateway::dsh::editor::FileKey,
) -> Result<String> {
    r.dsh
        .previous_dsh_file(&r.home(ClientId::Dsh)?, profile.as_deref(), key)
}
pub(crate) async fn save_dsh_file(
    r: &Runtime,
    profile: Option<String>,
    key: gateway::dsh::editor::FileKey,
    text: String,
    expected_revision: String,
) -> Result<gateway::dsh::editor::FileView> {
    r.dsh
        .save_dsh_file(
            &r.home(ClientId::Dsh)?,
            profile.as_deref(),
            key,
            Some(&text),
            &expected_revision,
        )
        .await
        .map_err(|e| r.config_failure(ClientId::Dsh, e))
}
pub(crate) async fn restore_dsh_file(
    r: &Runtime,
    profile: Option<String>,
    key: gateway::dsh::editor::FileKey,
    expected_revision: String,
) -> Result<gateway::dsh::editor::FileView> {
    r.dsh
        .save_dsh_file(
            &r.home(ClientId::Dsh)?,
            profile.as_deref(),
            key,
            None,
            &expected_revision,
        )
        .await
        .map_err(|e| r.config_failure(ClientId::Dsh, e))
}
pub(crate) fn preview_grok_import(
    r: &Runtime,
    selected: Option<String>,
) -> Result<gateway::GrokImportPreview> {
    r.grok
        .preview_grok_import(&r.home(ClientId::Grok)?, selected.as_deref())
}
pub(crate) fn cancel_grok_import(r: &Runtime, token: Option<String>) -> Result<()> {
    r.grok.cancel_grok_import(token.as_deref());
    Ok(())
}
pub(crate) async fn commit_grok_import(
    r: &Runtime,
    token: String,
    expected_revision: String,
) -> Result<gateway::View> {
    let _guard = r.official_tx.lock().await;
    let view = r
        .grok
        .commit_grok_import(&r.home(ClientId::Grok)?, &token, &expected_revision)?;
    let result = r.grok.start(&view.revision, &r.home(ClientId::Grok)?).await;
    let _ = r.refresh();
    result
}
/// What pi's gateway could take in from pi's own `models.json` and from CC
/// Switch, in the home of the user Vela runs as.
pub(crate) fn preview_pi_import(r: &Runtime) -> Result<gateway::pi::PiImportPreview> {
    r.pi.preview_pi_import(&r.home(ClientId::Pi)?, &r.user_home)
}
/// Takes in the chosen items of a preview, with the keys typed for those that
/// need one.
pub(crate) async fn commit_pi_import(
    r: &Runtime,
    token: String,
    selected: Vec<String>,
    keys: Option<std::collections::BTreeMap<String, String>>,
    expected_revision: String,
) -> Result<gateway::pi::PiImportResult> {
    let _guard = r.official_tx.lock().await;
    let result =
        r.pi.commit_pi_import(
            &r.home(ClientId::Pi)?,
            &token,
            &selected,
            &keys.unwrap_or_default(),
            &expected_revision,
        )
        .map_err(|e| r.config_failure(ClientId::Pi, e));
    let _ = r.refresh();
    result
}
pub(crate) fn cancel_pi_import(r: &Runtime, token: String) -> Result<()> {
    r.pi.cancel_pi_import(&token);
    Ok(())
}
pub(crate) async fn probe_provider_endpoints(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
) -> Result<gateway::View> {
    r.gateway(client_id)
        .probe_endpoints(&provider_id, true)
        .await
}
pub(crate) async fn update_gateway(
    r: &Runtime,
    client_id: ClientId,
    edit: gateway::Edit,
    expected_revision: String,
    expected_config_revision: Option<String>,
) -> Result<gateway::View> {
    let _official_guard = r.official_tx.lock().await;
    let home = r.home(client_id)?;
    let selected = matches!(&edit, gateway::Edit::Select { .. });
    let edit = r.gateway(client_id).with_new_provider_defaults(edit);
    let result = r
        .gateway(client_id)
        .edit_checked(
            edit,
            &expected_revision,
            &home,
            expected_config_revision.as_deref(),
        )
        .map_err(|e| r.config_failure(client_id, e))?;
    let _ = r.refresh();
    if selected {
        if result.running || result.pi_only {
            r.notice("已切换供应商，新请求立即生效");
        } else if result.official_login == Some(true) {
            // Left signed in to Anthropic, Claude Code's settings name no
            // provider: the choice is only kept for the gateway.
            r.notice("已选择供应商，启用网关后生效");
        } else {
            r.notice(&format!("文件已切换，请重新打开 {}", client_id.name()));
        }
    }
    Ok(result)
}
/// Links pi to another platform's gateway, or takes the link back.
pub(crate) async fn set_pi_link(
    r: &Runtime,
    client_id: ClientId,
    enabled: bool,
    expected_revision: String,
) -> Result<gateway::View> {
    let _official_guard = r.official_tx.lock().await;
    if enabled {
        r.refuse_if_leaving()?;
    }
    let result =
        r.pi.set_pi_link(client_id, enabled, &expected_revision)
            .await
            .map_err(|e| r.config_failure(ClientId::Pi, e));
    let _ = r.refresh();
    result
}
/// Runs a platform's gateway for pi alone, taking nothing of the client
/// over, or stops it running so; answers that platform's gateway.
pub(crate) async fn set_gateway_pi_only(
    r: &Runtime,
    client_id: ClientId,
    enabled: bool,
    expected_revision: String,
) -> Result<gateway::View> {
    let _official_guard = r.official_tx.lock().await;
    if enabled {
        r.refuse_if_leaving()?;
    }
    let home = r.home(client_id)?;
    let result = r
        .gateway(client_id)
        .set_pi_only(enabled, &expected_revision, &home)
        .await
        .map_err(|e| r.config_failure(client_id, e));
    r.poll_wake.notify_one();
    let _ = r.refresh();
    result
}
/// A provider of this instance, with its tokens, for another to add.
pub(crate) fn export_provider_copy(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
) -> Result<gateway::ProviderCopy> {
    r.gateway(client_id).provider_copy(&provider_id)
}
/// One of the keys this instance handed out, for the clipboard of the
/// machine its owner is at.
pub(crate) fn export_gateway_key(
    r: &Runtime,
    client_id: ClientId,
    key_id: String,
) -> Result<String> {
    r.gateway(client_id).entry_key_token(&key_id)
}
/// Adds what another instance exported as the last provider here.
pub(crate) async fn import_provider_copy(
    r: &Runtime,
    client_id: ClientId,
    copy: gateway::ProviderCopy,
) -> Result<()> {
    let _official_guard = r.official_tx.lock().await;
    let home = r.home(client_id)?;
    let gateway = r.gateway(client_id);
    let revision = gateway.revision();
    let copy = Box::new(copy);
    gateway
        .edit_checked(gateway::Edit::ImportCopy { copy }, &revision, &home, None)
        .map_err(|e| r.config_failure(client_id, e))?;
    let _ = r.refresh();
    Ok(())
}
/// How adding DeepSeek's key went for one client: `added`, `exists` where
/// it has a provider of that key already, or `failed` with why.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeepSeekKeyResult {
    client_id: ClientId,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}
/// Adds DeepSeek's own key to the gateway of each of `clients`, as a provider
/// that takes over what DeepSeek serves of that client's special requests, and
/// with `ordinary` its ordinary requests too. The key is `key`, or with
/// `follow_dsh` the one DSH holds at the time. Answers how it went for each:
/// `added`, `exists` or `failed`. A key or a name that cannot be kept fails
/// the call; one client's failure leaves the others' providers as they were
/// added.
pub(crate) async fn add_deepseek_key(
    r: &Runtime,
    clients: Vec<ClientId>,
    key: Option<String>,
    name: Option<String>,
    follow_dsh: Option<bool>,
    ordinary: Option<bool>,
) -> Result<Vec<DeepSeekKeyResult>> {
    let follow = follow_dsh.unwrap_or(false);
    let (key, name) = gateway::Gateway::deepseek_entry(key.as_deref(), follow, name.as_deref())?;
    if follow {
        let view = get_dsh_deepseek_key(r)?;
        if let Some(message) = view.message {
            return Err(AppError::new(code::TOKEN, &message));
        }
        r.dsh.observe_home(&r.home(ClientId::Dsh)?);
    }
    let ordinary = ordinary.unwrap_or(false);
    let _official_guard = r.official_tx.lock().await;
    let results = clients
        .into_iter()
        .map(|client_id| {
            let added = r
                .home(client_id)
                .and_then(|home| {
                    r.gateway(client_id)
                        .add_deepseek(&key, &name, ordinary, &home)
                })
                .map_err(|e| r.config_failure(client_id, e));
            let (status, message) = match added {
                Ok(true) => ("added", None),
                Ok(false) => ("exists", None),
                Err(e) => ("failed", Some(e.message)),
            };
            DeepSeekKeyResult {
                client_id,
                status,
                message,
            }
        })
        .collect();
    let _ = r.refresh();
    Ok(results)
}
pub(crate) async fn start_gateway(
    r: &Runtime,
    client_id: ClientId,
    expected_revision: String,
    expected_config_revision: Option<String>,
) -> Result<gateway::View> {
    let result = start_gateway_for(
        r,
        client_id,
        &expected_revision,
        expected_config_revision.as_deref(),
    )
    .await?;
    r.notice(&format!("网关已启用，请重新打开 {}", client_id.name()));
    Ok(result)
}
/// Starts one client's gateway and publishes the new state. The command and
/// the native panel share it; each words its own notice.
pub(crate) async fn start_gateway_for(
    r: &Runtime,
    client_id: ClientId,
    expected_revision: &str,
    expected_config_revision: Option<&str>,
) -> Result<gateway::View> {
    let _official_guard = r.official_tx.lock().await;
    r.refuse_if_leaving()?;
    if client_id == ClientId::Codex && official::blocks_gateway(&r.data) {
        return Err(AppError::new(
            code::OFFICIAL_MODE,
            "请先关闭官方账号连接，再启动 Codex 网关",
        ));
    }
    let home = r.home(client_id)?;
    let result = r
        .gateway(client_id)
        .start_checked(expected_revision, &home, expected_config_revision)
        .await
        .inspect_err(|e| r.not_started(client_id, e, false))
        .map_err(|e| r.config_failure(client_id, e))?;
    r.poll_wake.notify_one();
    let _ = r.refresh();
    Ok(result)
}
pub(crate) async fn stop_gateway_for(
    r: &Runtime,
    client_id: ClientId,
    expected_config_revision: Option<&str>,
) -> Result<gateway::View> {
    let _official_guard = r.official_tx.lock().await;
    let result = r
        .gateway(client_id)
        .stop_checked(expected_config_revision)
        .await
        .map_err(|e| r.config_failure(client_id, e))?;
    r.poll_wake.notify_one();
    let _ = r.refresh();
    Ok(result)
}
pub(crate) async fn stop_gateway(
    r: &Runtime,
    client_id: ClientId,
    expected_config_revision: Option<String>,
) -> Result<gateway::View> {
    let result = stop_gateway_for(r, client_id, expected_config_revision.as_deref()).await?;
    if client_id == ClientId::Agy {
        r.notice("已停用，新运行的 agy 恢复直连");
    } else if client_id == ClientId::Pi {
        r.notice("网关已停用");
    } else if result.official_login == Some(true) {
        // No provider was written: the address and key were taken out.
        r.notice(&format!("已改回官方登录，请重新打开 {}", client_id.name()));
    } else {
        r.notice(&format!(
            "已写入当前供应商，请重新打开 {}",
            client_id.name()
        ));
    }
    Ok(result)
}
pub(crate) async fn query_provider_quota(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
    force: bool,
) -> Result<gateway::QuotaView> {
    r.gateway(client_id).query_quota(&provider_id, force).await
}
pub(crate) async fn list_provider_models(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
    force: bool,
) -> Result<gateway::catalog::View> {
    r.gateway(client_id).list_models(&provider_id, force).await
}
/// The upstream error statuses met by the providers that share a host with
/// the given provider, or with the address of one that is not saved yet.
pub(crate) fn get_provider_seen_statuses(
    r: &Runtime,
    client_id: ClientId,
    provider_id: Option<String>,
    base_url: Option<String>,
) -> Result<Vec<events::SeenStatus>> {
    let providers = r
        .gateway(client_id)
        .same_host_providers(provider_id.as_deref(), base_url.as_deref());
    Ok(r.diagnostics.seen_statuses(client_id, &providers))
}

pub(crate) async fn get_app_events(
    r: &Arc<Runtime>,
    filter: events::Filter,
) -> Result<events::Page> {
    use events::{ExternalClient, JournalClient, Origin};
    let r = r.clone();
    tokio::task::spawn_blocking(move || {
        // Each external source is read only when the page shows it.
        let wanted = |origin, client| {
            filter.origin.is_none_or(|o| o == origin)
                && filter
                    .client_id
                    .is_none_or(|c| c == JournalClient::External(client))
        };
        if wanted(Origin::Antigravity, ExternalClient::Antigravity) {
            r.diagnostics.sync_antigravity_logs_throttled(&r.user_home);
        }
        if wanted(Origin::ClaudeCode, ExternalClient::ClaudeCode) {
            if let Ok(home) = r.home(ClientId::Claude) {
                r.diagnostics.sync_claude_logs_throttled(&home);
            }
        }
        if wanted(Origin::Pi, ExternalClient::Pi) {
            if let Ok(home) = r.home(ClientId::Pi) {
                r.diagnostics.sync_pi_logs_throttled(&home);
            }
        }
        r.diagnostics.query(filter)
    })
    .await
    .map_err(|_| AppError::new(code::LOG_READ, "日志读取失败"))
}
pub(crate) fn get_app_event(r: &Runtime, id: String) -> Result<Option<events::ClassifiedRecord>> {
    Ok(r.diagnostics.detail(&id))
}
pub(crate) async fn get_app_event_raw(
    r: &Runtime,
    id: String,
) -> Result<Option<crate::event_raw::View>> {
    let service = r.diagnostics.clone();
    tokio::task::spawn_blocking(move || service.raw(&id))
        .await
        .map_err(|_| AppError::new(code::LOG_READ, "错误原文读取失败"))?
}
pub(crate) async fn clear_app_events(r: &Runtime) -> Result<()> {
    r.diagnostics
        .clear(events::ClearSources {
            home: Some(r.user_home.clone()),
            claude_home: r.home(ClientId::Claude).ok(),
            pi_home: r.home(ClientId::Pi).ok(),
        })
        .await
}
pub(crate) fn provider_test_state(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
) -> Result<crate::provider_testing::types::State> {
    r.provider_tests.state(client_id, &provider_id)
}
pub(crate) async fn provider_test_start(
    r: &Runtime,
    request: crate::provider_testing::types::Request,
) -> Result<crate::provider_testing::types::Job> {
    let service = r.provider_tests.clone();
    tokio::task::spawn_blocking(move || service.start(request))
        .await
        .map_err(|_| crate::provider_testing::failure("测试资源加载失败"))?
}
pub(crate) fn provider_test_save_prompt(r: &Runtime, prompt: String) -> Result<()> {
    r.provider_tests.set_prompt(prompt)
}
pub(crate) fn provider_test_set_platform(
    r: &Runtime,
    client_id: ClientId,
    platform: crate::provider_testing::types::PlatformSettings,
) -> Result<()> {
    r.provider_tests.set_platform(client_id, platform)
}
pub(crate) fn provider_test_query(
    r: &Runtime,
    id: String,
) -> Result<crate::provider_testing::types::Detail> {
    r.provider_tests.detail(&id)
}
pub(crate) fn provider_test_cancel(r: &Runtime, id: String) -> Result<()> {
    r.provider_tests.cancel(&id)
}
pub(crate) fn provider_test_retry(
    r: &Runtime,
    id: String,
) -> Result<crate::provider_testing::types::Job> {
    r.provider_tests.retry(&id)
}
pub(crate) fn provider_test_set_detection(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
    detection: crate::provider_testing::types::Detection,
    expected_revision: String,
) -> Result<()> {
    r.provider_tests
        .set_detection(client_id, &provider_id, detection, &expected_revision)
}
pub(crate) fn provider_test_clear_mark(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
    expected_revision: String,
) -> Result<()> {
    r.provider_tests
        .clear_mark(client_id, &provider_id, &expected_revision)
}
pub(crate) async fn provider_test_models(
    r: &Runtime,
    client_id: ClientId,
    provider_id: String,
    expected_revision: String,
    endpoint: Option<String>,
    refresh: Option<bool>,
) -> Result<crate::provider_testing::types::Models> {
    r.provider_tests
        .models(
            client_id,
            &provider_id,
            &expected_revision,
            endpoint.as_deref(),
            refresh.unwrap_or(false),
        )
        .await
}
/// Updates the LM Detector bank. A desktop from before ModelTrace was removed
/// also names an `engine`, which the table reads past.
pub(crate) async fn provider_test_update_bank(r: &Runtime) -> Result<serde_json::Value> {
    r.provider_tests.update_lm_bank().await
}
pub(crate) fn provider_test_restore_bank(r: &Runtime) -> Result<serde_json::Value> {
    r.provider_tests.restore_lm_bank()
}
