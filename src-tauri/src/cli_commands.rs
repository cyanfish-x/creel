use crate::{adapters, agent, clear_agent_caches, config, Shared};
use serde_json::{json, Value};
use tauri::{Emitter, State};

#[tauri::command]
pub async fn check_cli_env(
    local_config: State<'_, config::LocalConfigStore>,
    agent: Option<String>,
) -> Result<Vec<agent::env::CliEnvStatus>, String> {
    agent::env::probe_agents(local_config.inner(), agent.as_deref()).await
}

#[tauri::command]
pub async fn check_cli_updates(
    local_config: State<'_, config::LocalConfigStore>,
    force: Option<bool>,
) -> Result<std::collections::HashMap<String, agent::env::CliLatestVersion>, String> {
    let proxy = config::resolve_effective_proxy(&local_config.proxy_config());
    Ok(agent::env::check_latest_versions(force.unwrap_or(false), proxy.as_deref()).await)
}

#[tauri::command]
pub async fn pick_cli_executable(
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    model_cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    agent: String,
    title: Option<String>,
    filter_name: Option<String>,
) -> Result<Option<agent::env::CliEnvStatus>, String> {
    let Some(adapter) = adapters::registry().get(&agent) else {
        return Err("Unknown agent".into());
    };
    let default_title = format!("Select {} executable", adapter.descriptor().name);
    let dialog_title = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&default_title);
    let dialog = rfd::AsyncFileDialog::new().set_title(dialog_title);
    #[cfg(windows)]
    let dialog = {
        let label = filter_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Executable files");
        dialog.add_filter(label, &["exe", "cmd"])
    };
    #[cfg(not(windows))]
    let _ = &filter_name;
    let Some(file) = dialog.pick_file().await else {
        return Ok(None);
    };
    let resolved = agent::resolve_manual_selection(&agent, file.path())?;
    let path_str = resolved.display().to_string();
    local_config.set_cli_path(&agent, Some(path_str.clone()))?;
    clear_agent_caches(
        state.inner(),
        model_cache.inner(),
        history_cache.inner(),
        usage_cache.inner(),
        &agent,
    );
    let proxy = config::resolve_effective_proxy(&local_config.proxy_config());
    let status = agent::env::probe_agent(&agent, Some(&path_str), proxy.as_deref()).await;
    Ok(Some(status))
}

#[tauri::command]
pub async fn clear_cli_executable(
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    model_cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    agent: String,
) -> Result<agent::env::CliEnvStatus, String> {
    if !adapters::registry().contains(&agent) {
        return Err("Unknown agent".into());
    }
    local_config.set_cli_path(&agent, None)?;
    clear_agent_caches(
        state.inner(),
        model_cache.inner(),
        history_cache.inner(),
        usage_cache.inner(),
        &agent,
    );
    let proxy = config::resolve_effective_proxy(&local_config.proxy_config());
    Ok(agent::env::probe_agent(&agent, None, proxy.as_deref()).await)
}

fn start_cli_task(
    app: &tauri::AppHandle,
    local_config: &config::LocalConfigStore,
    tasks: &agent::env::CliTaskRegistry,
    agent: &str,
    kind: agent::env::CliTaskKind,
    target: Option<(String, String)>,
    event_name: &'static str,
) -> Result<Value, String> {
    let handle = app.clone();
    let started = tasks.start(agent, kind, local_config.clone(), target, move |payload| {
        let _ = handle.emit(event_name, payload);
    })?;
    Ok(json!({ "started": started }))
}

fn cancel_cli_task(
    tasks: &agent::env::CliTaskRegistry,
    agent: &str,
    kind: agent::env::CliTaskKind,
) -> Result<(), String> {
    if !adapters::registry().contains(agent) {
        return Err("Unknown agent".into());
    }
    tasks.cancel(agent, Some(kind));
    Ok(())
}

#[tauri::command]
pub fn start_cli_login(
    app: tauri::AppHandle,
    local_config: State<'_, config::LocalConfigStore>,
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<Value, String> {
    start_cli_task(
        &app,
        local_config.inner(),
        tasks.inner(),
        &agent,
        agent::env::CliTaskKind::Login,
        None,
        "cli-login-state",
    )
}

#[tauri::command]
pub fn cancel_cli_login(
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<(), String> {
    cancel_cli_task(tasks.inner(), &agent, agent::env::CliTaskKind::Login)
}

#[tauri::command]
pub fn start_cli_update(
    state: State<'_, Shared>,
    path: Option<String>,
    version: Option<String>,
    app: tauri::AppHandle,
    local_config: State<'_, config::LocalConfigStore>,
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<Value, String> {
    // 与 send 在同一把锁下检查并登记，避免两者同时启动。
    let store = state.lock().unwrap();
    if store.sessions.iter().any(|((_, id, _), session)| id == &agent && session.busy) {
        return Err("agent_busy".into());
    }
    start_cli_task(
        &app,
        local_config.inner(),
        tasks.inner(),
        &agent,
        agent::env::CliTaskKind::Update,
        path.zip(version),
        "cli-update-state",
    )
}

#[tauri::command]
pub fn cancel_cli_update(
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<(), String> {
    cancel_cli_task(tasks.inner(), &agent, agent::env::CliTaskKind::Update)
}

#[tauri::command]
pub fn start_cli_install(
    app: tauri::AppHandle,
    local_config: State<'_, config::LocalConfigStore>,
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<Value, String> {
    start_cli_task(
        &app,
        local_config.inner(),
        tasks.inner(),
        &agent,
        agent::env::CliTaskKind::Install,
        None,
        "cli-install-state",
    )
}

#[tauri::command]
pub fn cancel_cli_install(
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<(), String> {
    cancel_cli_task(tasks.inner(), &agent, agent::env::CliTaskKind::Install)
}

fn proxy_config_payload(cfg: &config::ProxyConfig) -> Value {
    let system_proxy = config::read_windows_system_proxy();
    let effective = config::resolve_effective_proxy_with_system(cfg, system_proxy.as_deref());
    json!({
        "mode": cfg.mode,
        "url": cfg.url,
        "effectiveProxy": effective,
        "systemProxy": system_proxy,
    })
}

#[tauri::command]
pub fn get_proxy_config(local_config: State<'_, config::LocalConfigStore>) -> Value {
    let cfg = local_config.proxy_config();
    proxy_config_payload(&cfg)
}

#[tauri::command]
pub fn set_proxy_config(
    local_config: State<'_, config::LocalConfigStore>,
    mode: config::ProxyMode,
    url: Option<String>,
) -> Result<Value, String> {
    let saved = local_config.set_proxy_config(mode, url)?;
    config::set_runtime_proxy_config(saved.clone());
    Ok(proxy_config_payload(&saved))
}

#[tauri::command]
pub fn list_custom_agents(
    local_config: State<'_, config::LocalConfigStore>,
) -> Vec<config::CustomAgentConfig> {
    local_config.custom_agents()
}

#[tauri::command]
pub async fn pick_custom_agent_executable(
    title: Option<String>,
    filter_name: Option<String>,
) -> Result<Option<String>, String> {
    let dialog_title = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Select ACP agent executable");
    let dialog = rfd::AsyncFileDialog::new().set_title(dialog_title);
    #[cfg(windows)]
    let dialog = {
        let label = filter_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Executable files");
        dialog.add_filter(label, &["exe", "cmd", "bat", "mjs", "js", "py"])
    };
    #[cfg(not(windows))]
    let _ = &filter_name;
    let Some(file) = dialog.pick_file().await else {
        return Ok(None);
    };
    Ok(Some(file.path().display().to_string()))
}

#[tauri::command]
pub async fn save_custom_agent(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    model_cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    agent: config::CustomAgentConfig,
) -> Result<Vec<adapters::AgentDescriptor>, String> {
    let agent_id = agent.id.trim().to_ascii_lowercase();
    let updated = local_config.upsert_custom_agent(agent)?;
    adapters::registry().sync_custom_agents(&updated);
    clear_agent_caches(
        state.inner(),
        model_cache.inner(),
        history_cache.inner(),
        usage_cache.inner(),
        &agent_id,
    );
    let descriptors = adapters::registry().descriptors();
    let _ = app.emit("agents-updated", &descriptors);
    Ok(descriptors)
}

#[tauri::command]
pub async fn delete_custom_agent(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    model_cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    id: String,
) -> Result<Vec<adapters::AgentDescriptor>, String> {
    if adapters::registry().is_builtin_id(&id) {
        return Err("Cannot delete a built-in agent".into());
    }
    let updated = local_config.remove_custom_agent(&id)?;
    adapters::registry().sync_custom_agents(&updated);
    clear_agent_caches(
        state.inner(),
        model_cache.inner(),
        history_cache.inner(),
        usage_cache.inner(),
        &id,
    );
    let descriptors = adapters::registry().descriptors();
    let _ = app.emit("agents-updated", &descriptors);
    Ok(descriptors)
}
