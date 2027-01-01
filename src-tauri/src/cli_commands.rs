use crate::{adapters, agent, clear_agent_caches, config, runtime, Shared};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{Emitter, State};

pub(crate) fn resolve_dialog_directory(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    #[cfg(windows)]
    let normalized = trimmed
        .strip_prefix(r"\\?\")
        .filter(|rest| !rest.starts_with(r"UNC\"))
        .unwrap_or(trimmed);
    #[cfg(not(windows))]
    let normalized = trimmed;

    let path = Path::new(normalized);
    if !path.is_absolute() {
        return None;
    }
    let mut cur = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    while let Some(dir) = cur {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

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
    agents: Vec<String>,
    force: Option<bool>,
) -> Result<std::collections::HashMap<String, agent::env::CliLatestVersion>, String> {
    let proxy = config::resolve_effective_proxy(&local_config.proxy_config());
    Ok(agent::env::check_latest_versions(
        &agents, force.unwrap_or(false), proxy.as_deref(),
    ).await)
}

#[tauri::command]
pub async fn pick_cli_executable(
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    model_cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    agent: String,
    title: Option<String>,
    filter_name: Option<String>,
    current_path: Option<String>,
    desktop_prompt: Option<String>,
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
    let initial_dir = current_path
        .as_deref()
        .and_then(resolve_dialog_directory)
        .or_else(|| {
            local_config
                .cli_path(&agent)
                .as_deref()
                .and_then(resolve_dialog_directory)
        });
    let dialog = match initial_dir {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    };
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
    let mut path_str = resolved.display().to_string();
    if agent == "codex" && std::env::var_os("LOCALAPPDATA").is_some_and(|root|
        agent::codex_runtime::is_desktop_path(std::path::Path::new(&root), &resolved))
    {
        match rfd::AsyncMessageDialog::new()
            .set_title(dialog_title)
            .set_description(desktop_prompt.as_deref().unwrap_or("Follow Codex Desktop updates?"))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show().await
        {
            rfd::MessageDialogResult::Yes => {}
            rfd::MessageDialogResult::No => path_str.insert_str(0, agent::codex_runtime::FIXED),
            _ => return Ok(None),
        }
    }
    local_config.set_cli_path(&agent, Some(path_str.clone()))?;
    clear_agent_caches(
        state.inner(),
        model_cache.inner(),
        history_cache.inner(),
        usage_cache.inner(),
        runtime_mgr.inner(),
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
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
        runtime_mgr.inner(),
        &agent,
    );
    let proxy = config::resolve_effective_proxy(&local_config.proxy_config());
    Ok(agent::env::probe_agent(&agent, None, proxy.as_deref()).await)
}

fn start_cli_task(
    app: &tauri::AppHandle,
    local_config: &config::LocalConfigStore,
    tasks: &agent::env::CliTaskRegistry,
    runtime_mgr: &runtime::RuntimeManager,
    agent: &str,
    kind: agent::env::CliTaskKind,
    target: Option<(String, Option<String>)>,
    event_name: &'static str,
) -> Result<Value, String> {
    let handle = app.clone();
    let started = tasks.start_with_runtime(
        agent,
        kind,
        local_config.clone(),
        Some(runtime_mgr.clone()),
        target,
        move |payload| {
            let _ = handle.emit_to("main", event_name, payload);
        },
    )?;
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    agent: String,
) -> Result<Value, String> {
    start_cli_task(
        &app,
        local_config.inner(),
        tasks.inner(),
        runtime_mgr.inner(),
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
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
        runtime_mgr.inner(),
        &agent,
        agent::env::CliTaskKind::Update,
        Some((path.ok_or("Missing CLI path")?, version)),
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    agent: String,
) -> Result<Value, String> {
    start_cli_task(
        &app,
        local_config.inner(),
        tasks.inner(),
        runtime_mgr.inner(),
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    mode: config::ProxyMode,
    url: Option<String>,
) -> Result<Value, String> {
    let saved = local_config.set_proxy_config(mode, url)?;
    config::set_runtime_proxy_config(saved.clone());
    agent::acp_pool::clear_all();
    runtime::ShutdownHandle::spawn_all(
        runtime_mgr.invalidate_all(),
        runtime::manager::DEFAULT_SHUTDOWN_GRACE,
    );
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
    current_path: Option<String>,
) -> Result<Option<String>, String> {
    let dialog_title = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Select ACP agent executable");
    let dialog = rfd::AsyncFileDialog::new().set_title(dialog_title);
    let dialog = match current_path.as_deref().and_then(resolve_dialog_directory) {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    };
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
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
        runtime_mgr.inner(),
        &agent_id,
    );
    let descriptors = adapters::registry().descriptors();
    let _ = app.emit_to("main", "agents-updated", &descriptors);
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
    runtime_mgr: State<'_, runtime::RuntimeManager>,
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
        runtime_mgr.inner(),
        &id,
    );
    let descriptors = adapters::registry().descriptors();
    let _ = app.emit_to("main", "agents-updated", &descriptors);
    Ok(descriptors)
}

#[cfg(test)]
mod tests {
    use super::resolve_dialog_directory;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn resolve_dialog_directory_handles_files_dirs_ancestors_and_relative_inputs() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("creel_dialog_dir_{stamp}"));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("agy.exe");
        fs::write(&exe, b"").unwrap();

        // 已有文件 -> 返回所在目录
        assert_eq!(
            resolve_dialog_directory(&exe.to_string_lossy()),
            Some(bin.clone())
        );
        // 带引号的路径 -> 正常去掉引号并定位父目录
        assert_eq!(
            resolve_dialog_directory(&format!("  \"{}\"  ", exe.display())),
            Some(bin.clone())
        );
        // 已有目录 -> 返回目录本身
        assert_eq!(
            resolve_dialog_directory(&bin.to_string_lossy()),
            Some(bin.clone())
        );
        // 失效深层路径 -> 向上回退到首个存在的祖先目录
        let missing = bin.join("gone").join("nested").join("agy.exe");
        assert_eq!(
            resolve_dialog_directory(&missing.to_string_lossy()),
            Some(bin.clone())
        );
        // 相对路径、裸命令名与空串 -> 返回 None
        assert_eq!(resolve_dialog_directory(""), None);
        assert_eq!(resolve_dialog_directory("   "), None);
        assert_eq!(resolve_dialog_directory("npx"), None);
        assert_eq!(resolve_dialog_directory("./agy.exe"), None);

        #[cfg(windows)]
        {
            let verbatim = format!(r"\\?\{}", exe.display());
            assert_eq!(resolve_dialog_directory(&verbatim), Some(bin.clone()));
        }

        let _ = fs::remove_dir_all(&root);
    }
}
