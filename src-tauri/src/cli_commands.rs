use crate::{agent, clear_agent_caches, config, Shared};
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
    if !matches!(agent.as_str(), "codex" | "agy") {
        return Err("Unknown agent".into());
    }
    let default_title = if agent == "codex" {
        "Select Codex executable"
    } else {
        "Select Antigravity (agy) executable"
    };
    let dialog_title = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_title);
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
    if !matches!(agent.as_str(), "codex" | "agy") {
        return Err("未知助手".into());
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
    event_name: &'static str,
) -> Result<Value, String> {
    let handle = app.clone();
    let started = tasks.start(agent, kind, local_config.clone(), move |payload| {
        let _ = handle.emit(event_name, payload);
    })?;
    Ok(json!({ "started": started }))
}

fn cancel_cli_task(
    tasks: &agent::env::CliTaskRegistry,
    agent: &str,
    kind: agent::env::CliTaskKind,
) -> Result<(), String> {
    if !matches!(agent, "codex" | "agy") {
        return Err("未知助手".into());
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
        agent::env::CliTaskKind::Update,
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
