#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod adapters;
mod agent;
mod attachments;
mod cli_commands;
mod config;
mod fs;
mod git;
mod notify;
mod runtime;
mod runtime_contract;
mod terminal;
mod tray;
mod window_layout;
mod token_stats;

use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
};
use tauri::{ipc::Channel, Emitter, Manager, State};
use tokio::sync::{mpsc, oneshot};

#[derive(Default)]
struct Session {
    busy: bool,
    native: Option<String>,
    stop: Option<oneshot::Sender<()>>,
    steer: Option<mpsc::Sender<agent::Steer>>,
    approval: Option<mpsc::Sender<(String, String)>>,
}

#[derive(Default)]
struct Store {
    folders: Vec<PathBuf>,
    no_project_id: Option<usize>,
    sessions: HashMap<(usize, String, String), Session>,
    session_dirs: HashMap<(String, String), String>,
}

fn ensure_no_project_dir(store: &Store, project: usize, path: &std::path::Path) -> Result<(), String> {
    if store.no_project_id == Some(project) {
        std::fs::create_dir_all(path).map_err(|e| format!("无项目目录不可用：{e}"))?;
    }
    Ok(())
}

fn is_temp_sandbox_path(path: &std::path::Path, temp_dir: &std::path::Path) -> bool {
    let norm = normalize_path(path);
    let temp_norm = normalize_path(temp_dir);
    if !temp_norm.is_empty() {
        let sep = if cfg!(windows) { '\\' } else { '/' };
        if norm == temp_norm
            || norm
                .strip_prefix(&temp_norm)
                .is_some_and(|rest| rest.starts_with(sep))
        {
            return true;
        }
    }
    adapters::registry().is_temp_sandbox_cwd(path)
}

fn is_deleted_temp_cwd(path: &std::path::Path, temp_dir: &std::path::Path) -> bool {
    is_temp_sandbox_path(path, temp_dir) && !path.is_dir()
}

fn hydrate_summaries_with_temp(
    store: &mut Store,
    agent: &str,
    items: &mut Vec<Value>,
    temp_dir: &std::path::Path,
) {
    let no_project_norm = store
        .no_project_id
        .and_then(|id| store.folders.get(id))
        .map(|p| normalize_path(p));
    items.retain_mut(|item| {
        let Some(raw_cwd) = item["cwd"].as_str() else {
            return true;
        };
        let path = PathBuf::from(raw_cwd);
        let is_creel_no_proj = no_project_norm
            .as_deref()
            .is_some_and(|np| normalize_path(&path) == np);
        let is_standalone = is_creel_no_proj || adapters::registry().is_standalone_cwd(&path);
        if !is_standalone && is_deleted_temp_cwd(&path, temp_dir) {
            return false;
        }
        let project_id = intern_folder(store, path);
        item["project"] = json!(project_id);
        if is_standalone {
            item["isNoProject"] = json!(true);
        }
        true
    });
    record_session_dirs(store, agent, items);
}

fn hydrate_summaries(store: &mut Store, agent: &str, items: &mut Vec<Value>) {
    let temp_dir = std::env::temp_dir();
    hydrate_summaries_with_temp(store, agent, items, &temp_dir);
}

fn record_session_dirs(store: &mut Store, agent: &str, items: &[Value]) {
    let Some(adapter) = adapters::registry().get(agent) else {
        return;
    };
    if !adapter.descriptor().capabilities.supports_profiles {
        return;
    }
    for item in items {
        let Some(id) = item["nativeId"].as_str() else {
            continue;
        };
        let dir = item["appDataDir"]
            .as_str()
            .or_else(|| adapter.resolve_app_data_dir(item["source"].as_str()));
        if let Some(dir) = dir {
            store
                .session_dirs
                .insert((agent.to_owned(), id.to_owned()), dir.to_owned());
        }
    }
}

#[tauri::command]
fn list_agents() -> Vec<adapters::AgentDescriptor> {
    adapters::registry().descriptors()
}

pub(crate) type Shared = Mutex<Store>;

#[tauri::command]
fn initial_folder(state: State<Shared>) -> String {
    state.lock().unwrap().folders[0].display().to_string()
}

#[tauri::command]
fn no_project_folder(state: State<Shared>) -> Result<Value, String> {
    let store = state.lock().unwrap();
    let id = store.no_project_id.ok_or("No-project directory unavailable")?;
    let path = store.folders.get(id).ok_or("No-project directory does not exist")?;
    std::fs::create_dir_all(path).map_err(|e| format!("No-project directory unavailable: {e}"))?;
    Ok(json!({ "id": id, "path": path, "isNoProject": true }))
}

fn normalize_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    #[cfg(windows)]
    {
        trimmed.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_owned()
    }
}

fn intern_folder(store: &mut Store, path: PathBuf) -> usize {
    let key = normalize_path(&path);
    if let Some(idx) = store.folders.iter().position(|p| normalize_path(p) == key) {
        return idx;
    }
    let id = store.folders.len();
    store.folders.push(path);
    id
}

#[tauri::command]
async fn pick_folder(
    state: State<'_, Shared>,
    title: Option<String>,
) -> Result<Option<Value>, String> {
    let dialog = rfd::AsyncFileDialog::new();
    let dialog = match title.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(t) => dialog.set_title(t),
        None => dialog.set_title("Select project folder"),
    };
    let Some(dir) = dialog.pick_folder().await else {
        return Ok(None);
    };
    let mut store = state.lock().unwrap();
    let path = dir.path().to_owned();
    let id = intern_folder(&mut store, path.clone());
    Ok(Some(json!({"id":id,"path":path})))
}

#[tauri::command]
fn restore_folders(state: State<Shared>, paths: Vec<String>) -> Vec<Value> {
    let mut store = state.lock().unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in paths.into_iter().take(50) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if !path.is_dir() {
            continue;
        }
        let id = intern_folder(&mut store, path.clone());
        if seen.insert(id) {
            let stored = store.folders[id].clone();
            out.push(json!({"id": id, "path": stored}));
        }
    }
    out
}

pub(crate) async fn fetch_and_store_list(
    state: &Shared,
    history_cache: &agent::HistoryCache,
    local_config: &config::LocalConfigStore,
    agent: &str,
    cwd: &std::path::Path,
) -> Result<Vec<Value>, String> {
    let adapter = adapters::registry()
        .get(agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let generation = history_cache.list_generation(agent);
    let manual_path = local_config.cli_path(agent);
    let mut items = adapter.list_sessions(cwd, manual_path.as_deref()).await?;
    if !history_cache.store_if_current(agent, generation, items.clone()) {
        return Err("会话列表已失效".into());
    }
    let mut store = state.lock().unwrap();
    hydrate_summaries(&mut store, agent, &mut items);
    Ok(items)
}

pub(crate) fn clear_agent_caches(
    state: &Shared,
    model_cache: &agent::ModelCache,
    history_cache: &agent::HistoryCache,
    usage_cache: &agent::UsageCache,
    runtime: &runtime::RuntimeManager,
    agent: &str,
) {
    model_cache.clear_agent(agent);
    history_cache.clear_agent(agent);
    usage_cache.clear_agent(agent);
    if agent == "agy" {
        agent::acp_pool::clear_all();
    }
    runtime::ShutdownHandle::spawn_all(
        runtime.invalidate_agent(agent),
        runtime::manager::DEFAULT_SHUTDOWN_GRACE,
    );
    state
        .lock()
        .unwrap()
        .session_dirs
        .retain(|(a, _), _| a != agent);
}

struct UsageRefreshGuard {
    cache: agent::UsageCache,
    agent: String,
}

impl Drop for UsageRefreshGuard {
    fn drop(&mut self) {
        self.cache.end_refresh(&self.agent);
    }
}

fn spawn_usage_refresh(
    handle: tauri::AppHandle,
    usage_cache: agent::UsageCache,
    local_config: config::LocalConfigStore,
    agent: String,
    cwd: PathBuf,
) {
    if !usage_cache.begin_refresh(&agent) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _refresh = UsageRefreshGuard {
            cache: usage_cache.clone(),
            agent: agent.clone(),
        };
        let lock = usage_cache.lock(&agent);
        let _guard = lock.lock().await;
        let manual_path = local_config.cli_path(&agent);
        if let Some(adapter) = adapters::registry().get(&agent) {
            if let Ok(snap) = adapter.fetch_usage(&cwd, manual_path.as_deref()).await {
                usage_cache.store(&agent, snap.clone());
                let _ = handle.emit_to(
                    "main",
                    "usage-updated",
                    json!({"agent": agent, "snapshot": snap}),
                );
            }
        }
    });
}

#[tauri::command]
async fn get_token_stats(
    app: tauri::AppHandle,
    token_stats: State<'_, token_stats::TokenStatsStore>,
    history_cache: State<'_, agent::HistoryCache>,
    period: Option<String>,
    source_filter: Option<String>,
    utc_offset_mins: Option<i32>,
    refresh: Option<bool>,
) -> Result<Value, String> {
    let period = period.unwrap_or_else(|| "30d".into());
    let source_filter = source_filter.unwrap_or_else(|| "all".into());
    let utc_offset_mins = utc_offset_mins.unwrap_or(0);
    let should_scan = refresh.unwrap_or(false) || token_stats.is_stale();
    if should_scan {
        let handle = app.clone();
        token_stats.trigger_background_scan(move |scanning, progress, has_new| {
            let _ = handle.emit_to(
                "main",
                "token-stats-updated",
                json!({
                    "scanning": scanning,
                    "hasNew": has_new,
                    "progress": {
                        "scanned": progress.scanned,
                        "total": progress.total,
                    }
                }),
            );
        });
    }
    let store = token_stats.inner().clone();
    let mut batches = Vec::new();
    for adapter in adapters::registry().all() {
        if source_filter != "all" && source_filter != adapter.descriptor().default_source {
            continue;
        }
        if refresh.unwrap_or(false) {
            adapter.refresh_index(&app, true);
        }
        batches.extend(adapter.token_batches(history_cache.inner()));
    }
    let agy_cwds = collect_stats_cwds(history_cache.inner());
    tokio::task::spawn_blocking(move || {
        store.query(&period, &source_filter, utc_offset_mins, &agy_cwds, token_stats::now_ms(), &batches)
    })
    .await
    .map_err(|e| format!("聚合 Token 统计失败：{e}"))
}

fn collect_stats_cwds(history_cache: &agent::HistoryCache) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for desc in adapters::registry().descriptors() {
        if !desc.capabilities.needs_history_cwd_for_stats {
            continue;
        }
        if let Some(items) = history_cache.cached_list(&desc.id) {
            for item in items {
                if let (Some(id), Some(cwd)) = (item["nativeId"].as_str(), item["cwd"].as_str()) {
                    let id = id.trim();
                    let cwd = cwd.trim();
                    if !id.is_empty() && !cwd.is_empty() {
                        map.insert(id.to_owned(), cwd.to_owned());
                    }
                }
            }
        }
    }
    map
}

#[tauri::command]
async fn get_usage(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    usage_cache: State<'_, agent::UsageCache>,
    local_config: State<'_, config::LocalConfigStore>,
    agent: String,
    force: Option<bool>,
) -> Result<Value, String> {
    // ZCode Desktop 可在进程外切换账号，不能复用按助手保存的快照。
    if agent == "zcode-desktop" {
        let cwd = state.lock().unwrap().folders[0].clone();
        let adapter = adapters::registry().get(&agent).ok_or("Unknown agent")?;
        return adapter.fetch_usage(&cwd, None).await;
    }
    let force = force.unwrap_or(false);
    let cwd = state.lock().unwrap().folders[0].clone();
    if !force {
        if let Some((cached, fresh)) = usage_cache.cached_any(&agent) {
            if !fresh {
                spawn_usage_refresh(
                    app,
                    usage_cache.inner().clone(),
                    local_config.inner().clone(),
                    agent,
                    cwd,
                );
            }
            return Ok(cached);
        }
    }
    // 已有 in-flight 刷新时直接等待并复用结果，避免手动刷新或轮次结束触发重复子进程。
    let is_owner = usage_cache.begin_refresh(&agent);
    let _refresh = is_owner.then(|| UsageRefreshGuard {
        cache: usage_cache.inner().clone(),
        agent: agent.clone(),
    });
    let lock = usage_cache.lock(&agent);
    let _guard = lock.lock().await;
    if !is_owner {
        if let Some((cached, _)) = usage_cache.cached_any(&agent) {
            return Ok(cached);
        }
    } else if !force {
        if let Some(cached) = usage_cache.cached(&agent) {
            return Ok(cached);
        }
    }
    let adapter = adapters::registry()
        .get(&agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let manual_path = local_config.cli_path(&agent);
    let snap = adapter.fetch_usage(&cwd, manual_path.as_deref()).await?;
    usage_cache.store(&agent, snap.clone());
    Ok(snap)
}

#[tauri::command]
async fn list_sessions(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
    local_config: State<'_, config::LocalConfigStore>,
    agent: String,
    force: Option<bool>,
) -> Result<Value, String> {
    let force = force.unwrap_or(false);
    if !force {
        if let Some(mut cached) = history_cache.cached_list(&agent) {
            let mut store = state.lock().unwrap();
            hydrate_summaries(&mut store, &agent, &mut cached);
            return Ok(json!(cached));
        }
    }
    // 后台验证只展示隔离缓存，不从用户 CLI 补拉会话。
    if verify_root().is_some() {
        return Ok(json!([]));
    }
    let lock = history_cache.list_lock(&agent);
    let _guard = lock.lock().await;
    if !force {
        if let Some(mut cached) = history_cache.cached_list(&agent) {
            let mut store = state.lock().unwrap();
            hydrate_summaries(&mut store, &agent, &mut cached);
            return Ok(json!(cached));
        }
    }
    let cwd = state.lock().unwrap().folders[0].clone();
    let items = fetch_and_store_list(
        state.inner(),
        history_cache.inner(),
        local_config.inner(),
        &agent,
        &cwd,
    )
    .await?;
    if let Some(adapter) = adapters::registry().get(&agent) {
        adapter.refresh_index(&app, false);
    }
    Ok(json!(items))
}

#[tauri::command]
async fn search_sessions(
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
    local_config: State<'_, config::LocalConfigStore>,
    query: String,
) -> Result<Value, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(json!([]));
    }
    let cwd = state.lock().unwrap().folders[0].clone();
    let all_adapters = adapters::registry().all();
    let mut pending: Vec<adapters::BoxFuture<'_, (String, Result<Vec<Value>, String>)>> = all_adapters
        .iter()
        .map(|adapter| {
            let state_ref = state.inner();
            let history_ref = history_cache.inner();
            let config_ref = local_config.inner();
            let cwd_ref = cwd.as_path();
            Box::pin(async move {
                let id = adapter.id().to_owned();
                let res = adapter
                    .search_with_cache(adapters::SearchContext {
                        state: state_ref,
                        history_cache: history_ref,
                        local_config: config_ref,
                        cwd: cwd_ref,
                        query: trimmed,
                    })
                    .await;
                (id, res)
            }) as adapters::BoxFuture<'_, _>
        })
        .collect();
    let mut results = Vec::new();
    while !pending.is_empty() {
        let mut ready = Vec::new();
        let mut still = Vec::new();
        std::future::poll_fn(|cx| {
            let mut progressed = false;
            for mut fut in pending.drain(..) {
                match fut.as_mut().poll(cx) {
                    std::task::Poll::Ready(val) => {
                        ready.push(val);
                        progressed = true;
                    }
                    std::task::Poll::Pending => still.push(fut),
                }
            }
            if progressed {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
        pending = still;
        for (agent_id, res) in ready {
            if let Ok(mut hits) = res {
                if !hits.is_empty() {
                    let mut store = state.lock().unwrap();
                    hydrate_summaries(&mut store, &agent_id, &mut hits);
                    results.extend(hits);
                }
            }
        }
    }
    results.sort_by(|a, b| {
        b["updatedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["updatedAt"].as_i64().unwrap_or(0))
    });
    Ok(json!(results))
}

fn is_session_busy_for_load(
    store: &Store,
    project: usize,
    agent: &str,
    chat: Option<&str>,
    native_id: &str,
) -> bool {
    if let Some(chat_id) = chat {
        if store
            .sessions
            .get(&(project, agent.to_owned(), chat_id.to_owned()))
            .is_some_and(|s| s.busy)
        {
            return true;
        }
    }
    store
        .sessions
        .iter()
        .any(|((_, a, _), s)| s.busy && a == agent && s.native.as_deref() == Some(native_id))
}

fn stop_session(
    sessions: &mut HashMap<(usize, String, String), Session>,
    key: &(usize, String, String),
) -> &'static str {
    let Some(session) = sessions.get_mut(key) else {
        return "idle";
    };
    if let Some(stop) = session.stop.take() {
        if stop.send(()).is_ok() {
            return "sent";
        }
    }
    if session.busy {
        "already_stopping"
    } else {
        "idle"
    }
}

#[tauri::command]
async fn fork_session(
    state: State<'_, Shared>,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    chat: Option<String>,
    native_id: String,
    source: Option<String>,
    keep: usize, total: usize,
) -> Result<String, String> {
    let adapter = adapters::registry()
        .get(&agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let (cwd, app_data_dir) = {
        let store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        if is_session_busy_for_load(&store, project, &agent, chat.as_deref(), &native_id)
            || runtime_mgr.is_session_or_native_busy(&agent, chat.as_deref(), &native_id)
        {
            return Err("[CREEL_ERR:SESSION_BUSY] Session is currently running.".into());
        }
        let dir = store
            .session_dirs
            .get(&(agent.clone(), native_id.clone()))
            .cloned()
            .or_else(|| adapter.resolve_app_data_dir(source.as_deref()).map(str::to_owned));
        (cwd, dir)
    };
    let path = local_config.cli_path(&agent);
    let id = agent::history::fork_session(&agent, &cwd, &native_id, keep, total,
        app_data_dir.as_deref(), path.as_deref()).await?;
    if let Some(dir) = app_data_dir {
        state.lock().unwrap().session_dirs.insert((agent.clone(), id.clone()), dir);
    }
    if let Err(err) = attachment_store.fork_turns(&agent, &native_id, &id, keep) {
        eprintln!("Fork attachment index: {err}");
    }
    Ok(id)
}

#[tauri::command]
async fn load_session(
    state: State<'_, Shared>,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    chat: Option<String>,
    native_id: String,
    source: Option<String>,
) -> Result<Value, String> {
    let adapter = adapters::registry()
        .get(&agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let (cwd, app_data_dir) = {
        let store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        if is_session_busy_for_load(&store, project, &agent, chat.as_deref(), &native_id)
            || runtime_mgr.is_session_or_native_busy(&agent, chat.as_deref(), &native_id)
        {
            return Err("[CREEL_ERR:SESSION_BUSY] Session is currently running.".into());
        }
        let dir = store
            .session_dirs
            .get(&(agent.clone(), native_id.clone()))
            .cloned()
            .or_else(|| adapter.resolve_app_data_dir(source.as_deref()).map(str::to_owned));
        (cwd, dir)
    };
    let updated_at = history_cache
        .summary_updated_at(&agent, &native_id)
        .unwrap_or(0);
    let mut loaded = if let Some(cached) = history_cache.get_replay(&agent, &native_id, updated_at) {
        cached
    } else {
        let manual_path = local_config.cli_path(&agent);
        let fresh = adapter
            .load_session(&cwd, &native_id, app_data_dir.as_deref(), manual_path.as_deref())
            .await?;
        history_cache.put_replay(&agent, &native_id, updated_at, fresh.clone());
        fresh
    };
    // 实时回填附件元数据，不把文件路径存在性缓存进 HistoryCache。
    attachment_store.hydrate_loaded_turns(&agent, &native_id, &mut loaded);
    if let Some(ctx) = usage_cache.get_context(&agent, &native_id) {
        if let Some(obj) = loaded.as_object_mut() {
            obj.insert("contextUsage".to_owned(), ctx);
        }
    }
    if let Some(chat_id) = chat {
        let mut store = state.lock().unwrap();
        let session = store.sessions.entry((project, agent, chat_id)).or_default();
        if !session.busy && session.native.is_none() {
            session.native = Some(native_id);
        }
    }
    Ok(loaded)
}

#[tauri::command]
async fn steer(
    state: State<'_, Shared>,
    project: usize,
    agent: String,
    chat: String,
    turn_id: String,
    text: String,
) -> Result<(), String> {
    let sender = state.lock().unwrap().sessions.get(&(project, agent, chat))
        .and_then(|s| s.steer.clone()).ok_or("No active turn")?;
    let (ack, result) = oneshot::channel();
    sender.try_send(agent::Steer { turn_id, text, ack }).map_err(|_| "Steer unavailable")?;
    result.await.map_err(|_| "Turn ended before acknowledgement")?
}

#[tauri::command]
fn stop(state: State<Shared>, project: usize, agent: String, chat: String) -> &'static str {
    let mut store = state.lock().unwrap();
    stop_session(&mut store.sessions, &(project, agent, chat))
}

#[tauri::command]
fn respond_permission(
    state: State<Shared>,
    project: usize,
    agent: String,
    chat: String,
    approval_id: String,
    option_id: String,
) -> Result<(), String> {
    let tx = state
        .lock()
        .unwrap()
        .sessions
        .get(&(project, agent, chat))
        .and_then(|s| s.approval.clone());
    if let Some(tx) = tx {
        let _ = tx.try_send((approval_id, option_id));
    }
    Ok(())
}

#[tauri::command]
fn runtime_snapshots(
    hub: State<'_, runtime::SessionEventHub>,
) -> Vec<runtime::SessionRecoverySnapshot> {
    hub.all_snapshots()
}

#[tauri::command]
fn runtime_session_snapshot(
    hub: State<'_, runtime::SessionEventHub>,
    session_id: String,
) -> Option<runtime::SessionRecoverySnapshot> {
    hub.snapshot_session(&session_id)
}

#[tauri::command]
async fn runtime_respond_permission(
    hub: State<'_, runtime::SessionEventHub>,
    session_id: String,
    generation: String,
    approval_id: String,
    option_id: String,
) -> Result<(), String> {
    hub.respond_permission(&session_id, &generation, &approval_id, &option_id)
        .await
}

#[tauri::command]
async fn runtime_send(
    app: tauri::AppHandle,
    tasks: State<'_, agent::env::CliTaskRegistry>,
    state: State<'_, Shared>,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    hub: State<'_, runtime::SessionEventHub>,
    subagent_hub: State<'_, runtime::SubAgentHub>,
    zcode_rt: State<'_, agent::zcode::managed::ZCodeManagedRuntime>,
    codex_rt: State<'_, agent::codex_runtime::managed::CodexManagedRuntime>,
    cache: State<'_, agent::ModelCache>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    chat: String,
    request_id: String,
    text: String,
    mut choice: Value,
    image_ids: Option<Vec<String>>,
    turn_index: Option<usize>,
    source: Option<String>,
) -> Result<Value, String> {
    let resolved_images = match image_ids {
        Some(ref ids) if !ids.is_empty() => attachment_store.resolve_for_send(ids)?,
        _ => Vec::new(),
    };
    let prepared_images: Vec<agent::PreparedImage> = resolved_images
        .iter()
        .map(|r| agent::PreparedImage {
            path: r.meta.path.clone(),
            mime: r.meta.mime.clone(),
            base64: None,
        })
        .collect();
    let image_metas: Vec<attachments::AttachmentMeta> =
        resolved_images.into_iter().map(|r| r.meta).collect();
    if text.trim().is_empty() && prepared_images.is_empty() {
        return Err("消息不能为空".into());
    }
    let adapter = adapters::registry()
        .get(&agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let caps = adapter.descriptor().capabilities;
    let key = (project, agent.clone(), chat.clone());
    let (cwd, is_no_project, existing_native) = {
        let mut store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        if tasks.updating(&agent) {
            return Err("CLI update in progress".into());
        }
        let is_no_project = store.no_project_id == Some(project);
        let session = store.sessions.entry(key.clone()).or_default();
        let native = session.native.clone();
        (cwd, is_no_project, native)
    };
    if let Some(ref nid) = existing_native {
        if subagent_hub.is_known_child(&agent, nid) {
            return Err("[CREEL_ERR:SUBAGENT_READ_ONLY] Subagent sessions are read-only".into());
        }
    }
    let workspace_key = normalize_path(&cwd);
    if let Some(obj) = choice.as_object_mut() {
        if let Some(raw_skills) = obj.remove("skills") {
            if caps.structured_skill_input {
                let allowed = cache.filter_allowed_skills(&agent, &workspace_key, &raw_skills);
                if !allowed.is_empty() {
                    obj.insert("skills".to_owned(), Value::Array(allowed));
                }
            }
        }
    }
    let manual_path = local_config.cli_path(&agent);
    let project_name = (!is_no_project)
        .then(|| notify::project_name_from_path(&cwd))
        .flatten();
    let send_res = match agent.as_str() {
        "zcode-desktop" => {
            let sink = agent::zcode::managed::TauriZCodeSink::new(app.clone());
            zcode_rt
                .send(
                    runtime_mgr.inner(),
                    hub.inner(),
                    sink,
                    agent::zcode::managed::ManagedSendParams {
                        session_id: &chat,
                        project,
                        cwd: &cwd,
                        workspace_key: &workspace_key,
                        is_no_project,
                        existing_native: existing_native.as_deref(),
                        manual_path: manual_path.as_deref(),
                        source: source.as_deref(),
                        request_id: &request_id,
                        text: &text,
                        choice: &choice,
                        images: &prepared_images,
                    },
                )
                .await
                .map(|res| (res.binding, res.native_id, res.delivered, res.control))
        }
        "codex" => {
            let sink = agent::codex_runtime::managed::TauriCodexSink::new(app.clone());
            codex_rt
                .send(
                    runtime_mgr.inner(),
                    hub.inner(),
                    sink,
                    agent::codex_runtime::managed::ManagedSendParams {
                        session_id: &chat,
                        project,
                        cwd: &cwd,
                        workspace_key: &workspace_key,
                        is_no_project,
                        existing_native: existing_native.as_deref(),
                        manual_path: manual_path.as_deref(),
                        source: source.as_deref(),
                        request_id: &request_id,
                        text: &text,
                        choice: &choice,
                        images: &prepared_images,
                    },
                )
                .await
                .map(|res| (res.binding, res.native_id, res.delivered, res.control))
        }
        _ => return Err(format!("Managed runtime is not enabled for agent: {agent}")),
    };
    let (binding, native_id, delivered, control) = match send_res {
        Ok(ok) => ok,
        Err(err) => {
            notify::dispatch(
                &app,
                notify::TaskNotice {
                    session_id: chat.clone(),
                    agent: agent.clone(),
                    kind: notify::TaskNoticeKind::TurnFailed,
                    project_name,
                    detail: Some(err.clone()),
                },
            );
            return Err(err);
        }
    };
    if delivered {
        {
            let mut store = state.lock().unwrap();
            let session = store.sessions.entry(key).or_default();
            session.native = Some(native_id.clone());
        }
        if !image_metas.is_empty() {
            if let Some(idx) = turn_index {
                if let Err(e) =
                    attachment_store.record_turn(&agent, &native_id, idx, &image_metas)
                {
                    eprintln!("记录附件历史索引失败: {e}");
                }
            }
        }
    }
    Ok(json!({
        "binding": binding,
        "nativeId": native_id,
        "requestId": request_id,
        "delivered": delivered,
        "control": control,
    }))
}

#[tauri::command]
async fn runtime_stop(
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    zcode_rt: State<'_, agent::zcode::managed::ZCodeManagedRuntime>,
    codex_rt: State<'_, agent::codex_runtime::managed::CodexManagedRuntime>,
    agent: String,
    session_id: String,
    generation: String,
) -> Result<&'static str, String> {
    match agent.as_str() {
        "zcode-desktop" => {
            zcode_rt
                .stop(runtime_mgr.inner(), &session_id, &generation)
                .await
        }
        "codex" => {
            codex_rt
                .stop(runtime_mgr.inner(), &session_id, &generation)
                .await
        }
        _ => Ok("idle"),
    }
}

#[tauri::command]
async fn runtime_steer(
    app: tauri::AppHandle,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    hub: State<'_, runtime::SessionEventHub>,
    codex_rt: State<'_, agent::codex_runtime::managed::CodexManagedRuntime>,
    agent: String,
    session_id: String,
    generation: String,
    turn_id: String,
    text: String,
) -> Result<(), String> {
    match agent.as_str() {
        "codex" => {
            let sink = agent::codex_runtime::managed::TauriCodexSink::new(app);
            codex_rt
                .steer(
                    runtime_mgr.inner(),
                    hub.inner(),
                    sink,
                    &session_id,
                    &generation,
                    &turn_id,
                    &text,
                )
                .await
        }
        _ => Err("Current assistant does not support managed steer".into()),
    }
}

#[tauri::command]
async fn subagent_open(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    local_config: State<'_, config::LocalConfigStore>,
    runtime_mgr: State<'_, runtime::RuntimeManager>,
    subagent_hub: State<'_, runtime::SubAgentHub>,
    zcode_rt: State<'_, agent::zcode::managed::ZCodeManagedRuntime>,
    project: usize,
    agent: String,
    child_id: String,
    parent_chat_id: Option<String>,
    parent_native_id: Option<String>,
    source: Option<String>,
    initial_prompt: Option<String>,
) -> Result<runtime::SubAgentOpenResult, String> {
    let trimmed_id = child_id.trim();
    if trimmed_id.is_empty() {
        return Err("Missing sub-agent session ID".into());
    }
    let cwd = {
        let store = state.lock().unwrap();
        let dir = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &dir)?;
        dir
    };
    let manual_path = local_config.cli_path(&agent);

    match agent.as_str() {
        "codex" => {
            if let Some(mut opened) = subagent_hub.subscribe_projected("codex", trimmed_id) {
                if let Some(prompt) = initial_prompt
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(first) = opened.turns.first_mut() {
                        if first["question"]
                            .as_str()
                            .is_none_or(|q| q.trim().is_empty())
                        {
                            first["question"] = json!(prompt);
                        }
                    }
                }
                return Ok(opened);
            }
            let loaded =
                agent::history::load_codex_subagent(&cwd, trimmed_id, manual_path.as_deref())
                    .await?;
            let turns = loaded["turns"].as_array().cloned().unwrap_or_default();
            let live = loaded["live"].as_bool().unwrap_or(false);
            let status = loaded["status"]
                .as_str()
                .unwrap_or("completed")
                .to_owned();
            let model = loaded["model"].as_str().map(str::to_owned);
            let effort = loaded["effort"].as_str().map(str::to_owned);
            let subscription_id = subagent_hub.register_subscription("codex", trimmed_id, None);
            Ok(runtime::SubAgentOpenResult {
                subscription_id,
                live,
                status,
                model,
                effort,
                turns,
                seq: 0,
                notice: None,
            })
        }
        "zcode-desktop" => {
            if let Some(opened) = zcode_rt
                .subscribe_subagent(
                    runtime_mgr.inner(),
                    parent_chat_id.as_deref(),
                    parent_native_id.as_deref(),
                    trimmed_id,
                )
                .await?
            {
                return Ok(opened);
            }
            let loaded =
                agent::zcode::load_subagent(&cwd, trimmed_id, manual_path.as_deref()).await?;
            let turns = loaded["turns"].as_array().cloned().unwrap_or_default();
            let last_outcome = turns
                .last()
                .and_then(|t| t["outcome"].as_str())
                .unwrap_or("completed");
            let status = match last_outcome {
                "failed" => "failed",
                "stopped" => "stopped",
                _ => "completed",
            };
            let subscription_id =
                subagent_hub.register_subscription("zcode-desktop", trimmed_id, None);
            Ok(runtime::SubAgentOpenResult {
                subscription_id,
                live: false,
                status: status.to_owned(),
                model: None,
                effort: None,
                turns,
                seq: 0,
                notice: None,
            })
        }
        "agy" => {
            let parent_busy = {
                let store = state.lock().unwrap();
                parent_chat_id.as_deref().is_some_and(|cid| {
                    store
                        .sessions
                        .get(&(project, "agy".to_owned(), cid.to_owned()))
                        .is_some_and(|s| s.busy)
                })
            };
            let transcript_path =
                agent::agy_subagents::find_child_transcript_path(trimmed_id, source.as_deref());
            if let Some(path) = transcript_path {
                let p_for_read = path.clone();
                let view = tokio::task::spawn_blocking(move || {
                    agent::agy_subagents::load_child_transcript_file(&p_for_read, parent_busy)
                })
                .await
                .map_err(|e| e.to_string())??;
                let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
                let subscription_id = subagent_hub.register_subscription(
                    "agy",
                    trimmed_id,
                    Some(Box::new(move || {
                        let _ = cancel_tx.send(());
                    })),
                );
                if view.live || parent_busy {
                    let hub_clone = subagent_hub.inner().clone();
                    let sink = runtime::TauriSubAgentSink::new(app.clone());
                    let app_for_state = app.clone();
                    let sub_id_clone = subscription_id.clone();
                    let parent_chat_clone = parent_chat_id.clone();
                    let initial_meta = std::fs::metadata(&path)
                        .ok()
                        .map(|m| (m.len(), m.modified().ok()));
                    tauri::async_runtime::spawn(async move {
                        let mut last_meta = initial_meta;
                        let mut ticker =
                            tokio::time::interval(std::time::Duration::from_millis(700));
                        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                        // 跳过立即触发的首次 tick
                        ticker.tick().await;
                        loop {
                            tokio::select! {
                                _ = &mut cancel_rx => break,
                                _ = ticker.tick() => {
                                    if !hub_clone.is_subscription_active(&sub_id_clone) {
                                        break;
                                    }
                                    let p_busy = {
                                        let shared = app_for_state.state::<Shared>();
                                        let store = shared.lock().unwrap();
                                        parent_chat_clone.as_deref().is_some_and(|cid| {
                                            store
                                                .sessions
                                                .get(&(project, "agy".to_owned(), cid.to_owned()))
                                                .is_some_and(|s| s.busy)
                                        })
                                    };
                                    let cur_meta = std::fs::metadata(&path)
                                        .ok()
                                        .map(|m| (m.len(), m.modified().ok()));
                                    let meta_changed = cur_meta != last_meta;
                                    if !meta_changed && p_busy {
                                        continue;
                                    }
                                    last_meta = cur_meta;
                                    let p_clone = path.clone();
                                    let Ok(Ok(next_view)) = tokio::task::spawn_blocking(move || {
                                        agent::agy_subagents::load_child_transcript_file(&p_clone, p_busy)
                                    })
                                    .await
                                    else {
                                        if !p_busy {
                                            break;
                                        }
                                        continue;
                                    };
                                    if let Some(env) = hub_clone.emit_for_subscription(
                                        &sub_id_clone,
                                        runtime::SubAgentEventKind::Snapshot,
                                        json!({
                                            "turns": next_view.turns,
                                            "live": next_view.live,
                                            "status": next_view.status,
                                            "model": next_view.model,
                                        }),
                                    ) {
                                        use runtime::SubAgentSink;
                                        sink.emit_subagent(&env);
                                    }
                                    if !next_view.live && !p_busy {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }
                return Ok(runtime::SubAgentOpenResult {
                    subscription_id,
                    live: view.live,
                    status: view.status,
                    model: view.model,
                    effort: None,
                    turns: view.turns,
                    seq: 0,
                    notice: None,
                });
            }
            if parent_busy {
                return Err("子 Agent 日志尚未落盘，请稍候重试".into());
            }
            let adapter = adapters::registry()
                .get("agy")
                .ok_or_else(|| "Unknown agent".to_owned())?;
            let app_data_dir = adapter
                .resolve_app_data_dir(source.as_deref())
                .map(str::to_owned);
            let loaded = adapter
                .load_session(&cwd, trimmed_id, app_data_dir.as_deref(), manual_path.as_deref())
                .await?;
            let turns = loaded["turns"].as_array().cloned().unwrap_or_default();
            let subscription_id = subagent_hub.register_subscription("agy", trimmed_id, None);
            Ok(runtime::SubAgentOpenResult {
                subscription_id,
                live: false,
                status: "completed".into(),
                model: loaded["model"].as_str().map(str::to_owned),
                effort: loaded["effort"].as_str().map(str::to_owned),
                turns,
                seq: 0,
                notice: None,
            })
        }
        _ => Err(format!(
            "Sub-agent inspection is not supported yet for assistant: {agent}"
        )),
    }
}

#[tauri::command]
fn subagent_close(subagent_hub: State<'_, runtime::SubAgentHub>, subscription_id: String) {
    subagent_hub.close(&subscription_id);
}

#[cfg(target_os = "windows")]
fn is_windows_11_or_later() -> bool {
    #[repr(C)]
    struct OsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    status == 0 && info.dw_build_number >= 22000
}

#[tauri::command]
fn window_uses_css_border() -> bool {
    #[cfg(target_os = "windows")]
    {
        !is_windows_11_or_later()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[tauri::command]
fn theme(window: tauri::WebviewWindow, dark: bool, background: [u8; 3]) -> Result<(), String> {
    let [r, g, b] = background;
    if let Some(layout) = window.try_state::<window_layout::Layout>() {
        layout.set_background(background);
    }
    let color = tauri::window::Color(r, g, b, 255);
    let background_result = window.set_background_color(Some(color));
    window
        .set_theme(Some(if dark {
            tauri::Theme::Dark
        } else {
            tauri::Theme::Light
        }))
        .and(background_result)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn models(
    state: State<'_, Shared>,
    cache: State<'_, agent::ModelCache>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    model: Option<String>,
    force: Option<bool>,
) -> Result<Value, String> {
    let cwd = {
        let store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        cwd
    };
    let cwd_key = normalize_path(&cwd);
    let manual_path = local_config.cli_path(&agent);
    cache
        .get(
            &agent,
            &cwd,
            &cwd_key,
            model,
            force.unwrap_or(false),
            manual_path.as_deref(),
        )
        .await
}

fn decode_header_name(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

struct DefaultAttachmentsDir(Option<PathBuf>);

#[tauri::command]
async fn save_attachment(
    request: tauri::ipc::Request<'_>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
) -> Result<attachments::AttachmentMeta, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("图片上传格式错误，请使用二进制流".into());
    };
    let name = decode_header_name(
        request
            .headers()
            .get("x-file-name")
            .and_then(|v| v.to_str().ok()),
    );
    let owned = bytes.clone();
    let store = attachment_store.inner().clone();
    let policy = local_config.attachments_config();
    tokio::task::spawn_blocking(move || store.save_bytes_with_policy(&owned, name, Some(&policy)))
        .await
        .map_err(|e| format!("保存图片任务异常：{e}"))?
}

#[tauri::command]
fn delete_attachment(
    attachment_store: State<'_, attachments::AttachmentStore>,
    id: String,
) -> Result<bool, String> {
    attachment_store.delete_unreferenced(&id)
}

#[tauri::command]
async fn copy_attachment_image(
    attachment_store: State<'_, attachments::AttachmentStore>,
    id: String,
) -> Result<(), String> {
    let store = attachment_store.inner().clone();
    tokio::task::spawn_blocking(move || {
        let resolved = store.resolve_by_id(&id)?;
        let bytes = std::fs::read(&resolved.canonical_path)
            .map_err(|e| format!("Failed to read image: {e}"))?;
        let (width, height, rgba) = attachments::decode_attachment_rgba(&bytes)?;
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|e| format!("Failed to open clipboard: {e}"))?;
        clipboard
            .set_image(arboard::ImageData {
                width,
                height,
                bytes: std::borrow::Cow::Owned(rgba),
            })
            .map_err(|e| format!("Failed to copy image to clipboard: {e}"))
    })
    .await
    .map_err(|e| format!("Copy image task failed: {e}"))?
}

#[tauri::command]
async fn resolve_attachment_path(
    attachment_store: State<'_, attachments::AttachmentStore>,
    id: String,
) -> Result<String, String> {
    let store = attachment_store.inner().clone();
    tokio::task::spawn_blocking(move || store.resolve_by_id(&id).map(|r| r.meta.path))
        .await
        .map_err(|e| format!("Resolve attachment task failed: {e}"))?
}

#[tauri::command]
async fn save_attachment_copy(
    attachment_store: State<'_, attachments::AttachmentStore>,
    id: String,
    suggested_name: Option<String>,
) -> Result<bool, String> {
    let store = attachment_store.inner().clone();
    let resolved = tokio::task::spawn_blocking(move || store.resolve_by_id(&id))
        .await
        .map_err(|e| format!("Resolve attachment task failed: {e}"))??;
    let file_name = attachments::sanitize_export_filename(
        &resolved.meta.id,
        &resolved.meta.mime,
        suggested_name.as_deref(),
    );
    let ext = attachments::ext_for_mime(&resolved.meta.mime);
    let Some(picked) = rfd::AsyncFileDialog::new()
        .set_file_name(&file_name)
        .add_filter(ext.to_ascii_uppercase(), &[ext])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let src = resolved.canonical_path;
    let dest = picked.path().to_path_buf();
    tokio::task::spawn_blocking(move || {
        std::fs::copy(&src, &dest).map_err(|e| format!("Failed to save image copy: {e}"))?;
        Ok::<bool, String>(true)
    })
    .await
    .map_err(|e| format!("Save image task failed: {e}"))?
}

#[tauri::command]
async fn get_storage_stats(
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
) -> Result<attachments::StorageStats, String> {
    let def = default_dir
        .0
        .clone()
        .ok_or_else(|| "应用数据目录不可用".to_owned())?;
    let policy = local_config.attachments_config();
    let store = attachment_store.inner().clone();
    tokio::task::spawn_blocking(move || store.stats(&def, &policy))
        .await
        .map_err(|e| format!("读取存储统计失败：{e}"))?
}

#[tauri::command]
async fn update_storage_policy(
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
    max_total_bytes: Option<u64>,
    max_age_days: Option<u32>,
) -> Result<attachments::StorageStats, String> {
    let def = default_dir
        .0
        .clone()
        .ok_or_else(|| "应用数据目录不可用".to_owned())?;
    local_config.set_attachments_policy(max_total_bytes, max_age_days)?;
    let policy = local_config.attachments_config();
    let store = attachment_store.inner().clone();
    tokio::task::spawn_blocking(move || {
        if policy.max_total_bytes.is_some() || policy.max_age_days.is_some() {
            let _ = store.cleanup("expired", &def, &policy);
        }
        store.stats(&def, &policy)
    })
    .await
    .map_err(|e| format!("更新清理策略失败：{e}"))?
}

#[tauri::command]
async fn pick_attachments_dir(
    app: tauri::AppHandle,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
    title: Option<String>,
) -> Result<Option<attachments::StorageStats>, String> {
    let def = default_dir
        .0
        .clone()
        .ok_or_else(|| "Application data directory unavailable".to_owned())?;
    let dialog_title = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Select image attachment storage folder");
    let dialog = rfd::AsyncFileDialog::new().set_title(dialog_title);
    let initial_dir = attachment_store
        .current_dir()
        .or_else(|| Some(def.clone()))
        .and_then(|p| cli_commands::resolve_dialog_directory(&p.to_string_lossy()));
    let dialog = match initial_dir {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    };
    let Some(picked) = dialog.pick_folder().await else {
        return Ok(None);
    };
    let target_dir = attachments::resolve_target_attachments_dir(picked.path())?;
    let store = attachment_store.inner().clone();
    let cfg = local_config.inner().clone();
    let policy = cfg.attachments_config();
    let stats = tokio::task::spawn_blocking(move || {
        store.migrate_to(&target_dir, &def, &policy, |dir_opt| {
            cfg.set_attachments_dir(dir_opt)
        })
    })
    .await
    .map_err(|e| format!("迁移附件目录任务异常：{e}"))??;

    if let Err(e) = app
        .asset_protocol_scope()
        .allow_directory(PathBuf::from(&stats.dir), true)
    {
        eprintln!("放行自定义附件目录 asset protocol 失败: {e}");
    }
    Ok(Some(stats))
}

#[tauri::command]
async fn reset_attachments_dir(
    app: tauri::AppHandle,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
) -> Result<attachments::StorageStats, String> {
    let def = default_dir
        .0
        .clone()
        .ok_or_else(|| "应用数据目录不可用".to_owned())?;
    let store = attachment_store.inner().clone();
    let cfg = local_config.inner().clone();
    let policy = cfg.attachments_config();
    let stats = tokio::task::spawn_blocking(move || {
        store.migrate_to(&def, &def, &policy, |_| cfg.set_attachments_dir(None))
    })
    .await
    .map_err(|e| format!("恢复默认附件目录任务异常：{e}"))??;

    let _ = app
        .asset_protocol_scope()
        .allow_directory(PathBuf::from(&stats.dir), true);
    Ok(stats)
}

#[tauri::command]
async fn cleanup_attachments(
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
    mode: String,
) -> Result<attachments::CleanupResult, String> {
    let def = default_dir
        .0
        .clone()
        .ok_or_else(|| "应用数据目录不可用".to_owned())?;
    let policy = local_config.attachments_config();
    let store = attachment_store.inner().clone();
    tokio::task::spawn_blocking(move || store.cleanup(&mode, &def, &policy))
        .await
        .map_err(|e| format!("清理附件任务异常：{e}"))?
}

#[tauri::command]
fn open_attachments_dir(
    attachment_store: State<'_, attachments::AttachmentStore>,
    default_dir: State<'_, DefaultAttachmentsDir>,
) -> Result<(), String> {
    let target = attachment_store
        .current_dir()
        .or_else(|| default_dir.0.clone())
        .ok_or_else(|| "附件目录不可用".to_owned())?;
    if !target.exists() {
        std::fs::create_dir_all(&target).map_err(|e| format!("创建附件目录失败：{e}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer")
            .arg(&target)
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn send(
    app: tauri::AppHandle,
    tasks: State<'_, agent::env::CliTaskRegistry>,
    state: State<'_, Shared>,
    subagent_hub: State<'_, runtime::SubAgentHub>,
    cache: State<'_, agent::ModelCache>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    chat: String,
    text: String,
    mut choice: Value,
    image_ids: Option<Vec<String>>,
    turn_index: Option<usize>,
    source: Option<String>,
    events: Channel<Value>,
) -> Result<(), String> {
    let resolved_images = match image_ids {
        Some(ref ids) if !ids.is_empty() => attachment_store.resolve_for_send(ids)?,
        _ => Vec::new(),
    };
    let prepared_images: Vec<agent::PreparedImage> = resolved_images
        .iter()
        .map(|r| agent::PreparedImage {
            path: r.meta.path.clone(),
            mime: r.meta.mime.clone(),
            base64: None,
        })
        .collect();
    let image_metas: Vec<attachments::AttachmentMeta> =
        resolved_images.into_iter().map(|r| r.meta).collect();
    if text.trim().is_empty() && prepared_images.is_empty() {
        return Err("消息不能为空".into());
    }
    let adapter = adapters::registry()
        .get(&agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let caps = adapter.descriptor().capabilities;
    let chat_id = chat.clone();
    let key = (project, agent.clone(), chat);
    let (tx, rx) = oneshot::channel();
    let (stx, srx) = mpsc::channel(1);
    let (atx, arx) = mpsc::channel(32);
    let (cwd, is_no_project, existing_native, app_data_dir) = {
        let mut store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        let is_no_project = store.no_project_id == Some(project);
        ensure_no_project_dir(&store, project, &cwd)?;
        if tasks.updating(&agent) {
            return Err("CLI update in progress".into());
        }
        let session = store.sessions.entry(key.clone()).or_default();
        if let Some(ref nid) = session.native {
            if subagent_hub.is_known_child(&agent, nid) {
                return Err("[CREEL_ERR:SUBAGENT_READ_ONLY] Subagent sessions are read-only".into());
            }
        }
        if session.busy {
            return Err("正在生成".into());
        }
        session.busy = true;
        session.stop = Some(tx);
        session.steer = caps.steer.then_some(stx);
        session.approval = Some(atx);
        let native = session.native.clone();
        let dir = if caps.supports_profiles {
            native
                .as_deref()
                .and_then(|nid| store.session_dirs.get(&(agent.clone(), nid.to_owned())).cloned())
                .or_else(|| adapter.resolve_app_data_dir(source.as_deref()).map(str::to_owned))
        } else {
            None
        };
        (cwd, is_no_project, native, dir)
    };
    let project_name = (!is_no_project)
        .then(|| notify::project_name_from_path(&cwd))
        .flatten();
    tray::refresh(&app);
    // 对照当前 (agent, cwd) 已发现的 Skill 白名单校验前端传来的 path，防止任意路径注入。
    if let Some(obj) = choice.as_object_mut() {
        if let Some(raw_skills) = obj.remove("skills") {
            if caps.structured_skill_input {
                let cwd_key = normalize_path(&cwd);
                let allowed = cache.filter_allowed_skills(&agent, &cwd_key, &raw_skills);
                if !allowed.is_empty() {
                    obj.insert("skills".to_owned(), Value::Array(allowed));
                }
            }
        }
    }
    let latest_ctx = Mutex::new(None::<Value>);
    let committed_native = Mutex::new(None::<String>);
    let manual_path = local_config.cli_path(&agent);
    let result = agent::run(
        &agent,
        &cwd,
        existing_native.as_deref(),
        app_data_dir.as_deref(),
        manual_path.as_deref(),
        (&text, &choice),
        &prepared_images,
        rx,
        arx,
        srx,
        |native_id| {
            // 单点提交：仅在 prompt 真正送出/被受理后绑定后端会话、来源目录与前端 nativeId。
            {
                *committed_native.lock().unwrap() = Some(native_id.to_owned());
                let mut store = state.lock().unwrap();
                if let Some(session) = store.sessions.get_mut(&key) {
                    session.native = Some(native_id.to_owned());
                }
                if caps.supports_profiles {
                    if let Some(resolved_dir) = app_data_dir
                        .as_deref()
                        .or_else(|| adapter.default_app_data_dir())
                    {
                        store
                            .session_dirs
                            .entry((agent.clone(), native_id.to_owned()))
                            .or_insert_with(|| resolved_dir.to_owned());
                    }
                }
            }
            let _ = events.send(json!({ "nativeId": native_id }));
            if !image_metas.is_empty() {
                if let Some(idx) = turn_index {
                    if let Err(e) = attachment_store.record_turn(&agent, native_id, idx, &image_metas)
                    {
                        eprintln!("记录附件历史索引失败: {e}");
                    }
                }
            }
        },
        |event| {
            if let Some(cu) = event.get("contextUsage") {
                *latest_ctx.lock().unwrap() = Some(cu.clone());
            }
            if let Some(rl) = event.get("rateLimits") {
                usage_cache.store(&agent, rl.clone());
            }
            if let Some(approval) = event.get("approval") {
                notify::dispatch(
                    &app,
                    notify::TaskNotice {
                        session_id: chat_id.clone(),
                        agent: agent.clone(),
                        kind: notify::TaskNoticeKind::ApprovalRequested,
                        project_name: project_name.clone(),
                        detail: notify::extract_approval_detail(approval),
                    },
                );
            }
            events.send(event).map_err(|e| e.to_string())
        },
    )
    .await;
    let committed_id = committed_native.into_inner().unwrap();
    let delivered = committed_id.is_some();
    let effective_id = committed_id.as_deref().or(existing_native.as_deref());
    if let (Some(nid), Some(cu)) = (effective_id, latest_ctx.into_inner().unwrap()) {
        usage_cache.store_context(&agent, nid, cu);
    }
    let mut store = state.lock().unwrap();
    if let Some(nid) = committed_id.as_deref() {
        history_cache.invalidate_session(&agent, nid);
        adapter.refresh_index(&app, true);
    }
    let session = store.sessions.get_mut(&key).unwrap();
    session.busy = false;
    session.stop = None;
    session.steer = None;
    session.approval = None;
    drop(store);
    tray::refresh(&app);
    // 终态与增量走同一有序通道，避免大输出晚于命令返回；delivered 透出是否已送达 CLI。
    let finish_event = match result {
        Ok(agent::RunOutcome::Completed) => {
            notify::dispatch(
                &app,
                notify::TaskNotice {
                    session_id: chat_id,
                    agent,
                    kind: notify::TaskNoticeKind::TurnCompleted,
                    project_name,
                    detail: None,
                },
            );
            serde_json::json!({"finished": true, "delivered": delivered})
        }
        Ok(agent::RunOutcome::Stopped) => {
            serde_json::json!({"finished": true, "stopped": true, "delivered": delivered})
        }
        Err(err) => {
            notify::dispatch(
                &app,
                notify::TaskNotice {
                    session_id: chat_id,
                    agent,
                    kind: notify::TaskNoticeKind::TurnFailed,
                    project_name,
                    detail: Some(err.clone()),
                },
            );
            serde_json::json!({"finished": true, "error": err, "delivered": delivered})
        }
    };
    events.send(finish_event).map_err(|e| e.to_string())
}

fn verify_root() -> Option<PathBuf> {
    if cfg!(all(windows, debug_assertions)) {
        std::env::var_os("CREEL_VERIFY_ROOT").map(PathBuf::from).filter(|p| p.is_absolute())
    } else {
        None
    }
}

#[cfg(all(windows, debug_assertions, feature = "browser-probe"))]
mod browser_probe;
#[cfg(windows)]
mod browser;

fn main_commands(
    commands: impl Fn(tauri::ipc::Invoke) -> bool,
) -> impl Fn(tauri::ipc::Invoke) -> bool {
    move |invoke| {
        if invoke.message.webview_ref().label() != "main" {
            invoke.resolver.reject("Creel commands require the main webview");
            return true;
        }
        #[cfg(all(windows, debug_assertions, feature = "browser-probe"))]
        if invoke.message.command() == "browser_probe" && verify_root().is_some() {
            let probe: fn(tauri::ipc::Invoke) -> bool =
                tauri::generate_handler![browser_probe::browser_probe];
            return probe(invoke);
        }
        #[cfg(windows)]
        if invoke.message.command() == "browser" {
            let handler: fn(tauri::ipc::Invoke) -> bool = tauri::generate_handler![browser::browser];
            return handler(invoke);
        }
        commands(invoke)
    }
}

fn main() {
    let mut folder = std::env::current_dir().expect("工作目录不可用");
    if folder.ends_with("src-tauri") && folder.join("tauri.conf.json").exists() {
        folder.pop();
    }
    let mut context = tauri::generate_context!();
    if cfg!(debug_assertions) {
        context.config_mut().identifier.push_str(".debug");
    }
    let verify = verify_root();
    if verify.is_some() {
        let port = std::env::var("CREEL_VERIFY_PORT")
            .ok().and_then(|s| s.parse::<u16>().ok())
            .expect("验证实例缺少有效的前端端口");
        context.config_mut().build.dev_url = Some(format!("http://127.0.0.1:{port}").parse().unwrap());
        // 单实例插件按 identifier 区分进程，避免唤醒正在工作的开发实例。
        context.config_mut().identifier.push_str(&format!(".verify{}", std::process::id()));
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| tray::restore(app)))
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let cache_dir = verify.as_ref().map(|p| p.join("cache")).or_else(|| app.path().app_cache_dir().ok());
            let app_data_root = verify.clone().or_else(|| app.path().app_data_dir().ok());
            let no_project_dir = app_data_root.as_ref().map(|d| d.join("no-project"));
            if let Some(dir) = no_project_dir {
                match std::fs::create_dir_all(&dir) {
                    Ok(()) => {
                        let state = app.state::<Shared>();
                        let mut store = state.lock().unwrap();
                        let id = intern_folder(&mut store, dir);
                        store.no_project_id = Some(id);
                    }
                    Err(e) => {
                        eprintln!("初始化无项目目录失败: {e}");
                    }
                }
            }
            let local_config = app_data_root
                .as_ref()
                .map(|root| config::LocalConfigStore::with_dir(root.clone()))
                .unwrap_or_else(config::LocalConfigStore::in_memory);
            config::set_runtime_proxy_config(local_config.proxy_config());
            adapters::registry().sync_custom_agents(&local_config.custom_agents());
            let cli_tasks = agent::env::CliTaskRegistry::default();
            let default_attachments_dir = app_data_root.as_ref().map(|root| root.join("attachments"));
            // 验证目录位于系统临时目录，不在默认的 $APPDATA/attachments 范围内。
            if let Some(root) = &verify {
                app.asset_protocol_scope().allow_directory(root.join("attachments"), true)?;
            }
            let attachments_cfg = local_config.attachments_config();
            let attachment_store = match default_attachments_dir.clone() {
                Some(def) => {
                    if let Some(custom) = attachments_cfg
                        .dir
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let custom_path = PathBuf::from(custom);
                        if let Err(e) = app
                            .asset_protocol_scope()
                            .allow_directory(&custom_path, true)
                        {
                            eprintln!("启动放行自定义附件目录 asset protocol 失败: {e}");
                        }
                        attachments::AttachmentStore::with_dir(custom_path)
                    } else {
                        attachments::AttachmentStore::with_dir(def)
                    }
                }
                None => attachments::AttachmentStore::unavailable("应用数据目录不可用"),
            };
            let model_cache = cache_dir
                .clone()
                .map(agent::ModelCache::with_dir)
                .unwrap_or_default();
            let history_cache = cache_dir
                .clone()
                .map(agent::HistoryCache::with_dir)
                .unwrap_or_default();
            let usage_cache = cache_dir
                .clone()
                .map(agent::UsageCache::with_dir)
                .unwrap_or_default();
            let token_stats_store = token_stats::TokenStatsStore::with_cache_dir(cache_dir);
            app.manage(DefaultAttachmentsDir(default_attachments_dir.clone()));
            app.manage(local_config.clone());
            app.manage(cli_tasks);
            let subagent_hub = runtime::SubAgentHub::default();
            app.manage(runtime::RuntimeManager::default());
            app.manage(runtime::SessionEventHub::default());
            app.manage(subagent_hub.clone());
            app.manage(agent::zcode::managed::ZCodeManagedRuntime::with_subagent_hub(
                subagent_hub.clone(),
            ));
            app.manage(agent::codex_runtime::managed::CodexManagedRuntime::with_subagent_hub(
                subagent_hub,
            ));
            app.manage(terminal::TerminalManager::default());
            app.manage(attachment_store.clone());
            app.manage(model_cache.clone());
            app.manage(history_cache.clone());
            app.manage(usage_cache.clone());
            app.manage(token_stats_store);
            if let Some(def_dir) = default_attachments_dir {
                let cleanup_store = attachment_store;
                let cleanup_policy = attachments_cfg;
                tauri::async_runtime::spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = cleanup_store.cleanup("expired", &def_dir, &cleanup_policy);
                    })
                    .await;
                });
            }
            // 启动时后台预热双端模型与会话列表，配合 inflight 去重避免与首屏请求重复拉起 CLI。
            let initial_cwd = app.state::<Shared>().lock().unwrap().folders[0].clone();
            let initial_key = normalize_path(&initial_cwd);
            let app_handle = app.handle().clone();
            for agent_name in adapters::registry().ids().into_iter().filter(|_| verify.is_none()) {
                let supports_quota = adapters::registry()
                    .get(&agent_name)
                    .is_some_and(|a| a.descriptor().capabilities.quota_usage);
                let cache = model_cache.clone();
                let cfg = local_config.clone();
                let cwd = initial_cwd.clone();
                let key = initial_key.clone();
                let model_agent = agent_name.clone();
                tauri::async_runtime::spawn(async move {
                    let manual_path = cfg.cli_path(&model_agent);
                    let _ = cache
                        .get(&model_agent, &cwd, &key, None, true, manual_path.as_deref())
                        .await;
                });

                let hcache = history_cache.clone();
                let lcfg = local_config.clone();
                let handle = app_handle.clone();
                let list_cwd = initial_cwd.clone();
                let list_agent = agent_name.clone();
                tauri::async_runtime::spawn(async move {
                    let lock = hcache.list_lock(&list_agent);
                    let _guard = lock.lock().await;
                    let state = handle.state::<Shared>();
                    if let Ok(items) =
                        fetch_and_store_list(state.inner(), &hcache, &lcfg, &list_agent, &list_cwd)
                            .await
                    {
                        if let Some(adapter) = adapters::registry().get(&list_agent) {
                            adapter.refresh_index(&handle, false);
                        }
                        let _ = handle.emit_to(
                            "main",
                            "sessions-updated",
                            json!({"agent": list_agent, "items": items}),
                        );
                    }
                });

                if supports_quota && agent_name != "zcode-desktop" {
                    spawn_usage_refresh(
                        app_handle.clone(),
                        usage_cache.clone(),
                        local_config.clone(),
                        agent_name,
                        initial_cwd.clone(),
                    );
                }
            }
            let mut config = app.config().app.windows[0].clone();
            window_layout::prepare(app, app_data_root, &mut config)?;
            // 后台验证由 Win32 负责显示窗口，最大化也走同一条显示路径。
            #[cfg(all(windows, debug_assertions))]
            let background = verify.is_some() && std::env::var("CREEL_VERIFY_FOREGROUND").as_deref() != Ok("1");
            #[cfg(all(windows, debug_assertions))]
            let verify_maximized = background && std::mem::take(&mut config.maximized);
            #[cfg(windows)]
            let trusted = app.config().build.dev_url.clone().filter(|_| tauri::is_dev())
                .unwrap_or_else(|| "http://tauri.localhost/".parse().unwrap());
            let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?;
            #[cfg(windows)]
            let builder = builder
                .on_navigation(move |url| url.origin() == trusted.origin() && url.path() == trusted.path())
                .on_page_load(|_, payload| {
                    if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                        browser::shutdown();
                    }
                });
            #[cfg(target_os = "windows")]
            let builder = builder
                .decorations(false)
                // Windows 10 下 tao 无法设顶部非客户区 inset，开启 shadow 会产生三边深灰框、顶边缺失。
                .shadow(is_windows_11_or_later());
            #[cfg(target_os = "macos")]
            let builder = builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
            #[cfg(all(windows, debug_assertions))]
            if background {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, HWND_BOTTOM,
                    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
                    WS_MAXIMIZE,
                };
                let window = builder
                    .visible(false)
                    .focused(false)
                    .focusable(false)
                    .skip_taskbar(true)
                    .build()?;
                window_layout::apply_initial_position(&window);
                // 首次显示就放到底层，避免先激活再恢复焦点。保持可见以便 WebView2 渲染。
                let hwnd = window.hwnd()?.0;
                let (x, y, w, h, flags) = if verify_maximized {
                    // 避免 ShowWindow(SW_MAXIMIZE) 激活窗口抢焦点：
                    // 直接叠加 WS_MAXIMIZE 并按目标工作区尺寸在 HWND_BOTTOM 无激活显示。
                    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
                    unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_MAXIMIZE as isize) };
                    if let Some((ax, ay, aw, ah)) = window
                        .try_state::<window_layout::Layout>()
                        .and_then(|l| l.work_area)
                    {
                        (ax, ay, aw, ah, SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW)
                    } else {
                        (0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_SHOWWINDOW)
                    }
                } else {
                    (0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW)
                };
                if unsafe { SetWindowPos(hwnd, HWND_BOTTOM, x, y, w, h, flags) } == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                window_layout::track(&window);
                return Ok(());
            }
            let window = builder.build()?;
            window_layout::apply_initial_position(&window);
            window_layout::track(&window);
            tray::install(app.handle(), &window)?;
            Ok(())
        })
        .manage(notify::NotificationGate::default())
        .manage(Mutex::new(Store {
            folders: vec![folder],
            ..Store::default()
        }))
        .invoke_handler(main_commands(tauri::generate_handler![
            tray::tray_preferences,
            tray::window_foreground,
            initial_folder,
            no_project_folder,
            list_agents,
            cli_commands::check_cli_env,
            cli_commands::check_cli_updates,
            cli_commands::pick_cli_executable,
            cli_commands::clear_cli_executable,
            cli_commands::start_cli_login,
            cli_commands::cancel_cli_login,
            cli_commands::start_cli_update,
            cli_commands::cancel_cli_update,
            cli_commands::start_cli_install,
            cli_commands::cancel_cli_install,
            cli_commands::get_proxy_config,
            cli_commands::set_proxy_config,
            cli_commands::list_custom_agents,
            cli_commands::pick_custom_agent_executable,
            cli_commands::save_custom_agent,
            cli_commands::delete_custom_agent,
            fs::fs,
            git::git,
            git::watcher::git_watch,
            git::watcher::git_unwatch,
            window_uses_css_border,
            theme,
            models,
            get_usage,
            get_token_stats,
            list_sessions,
            search_sessions,
            fork_session,
            load_session,
            pick_folder,
            restore_folders,
            save_attachment,
            delete_attachment,
            copy_attachment_image,
            resolve_attachment_path,
            save_attachment_copy,
            get_storage_stats,
            update_storage_policy,
            pick_attachments_dir,
            reset_attachments_dir,
            cleanup_attachments,
            open_attachments_dir,
            send,
            stop,
            steer,
            respond_permission,
            runtime_snapshots,
            runtime_session_snapshot,
            runtime_respond_permission,
            runtime_send,
            runtime_stop,
            runtime_steer,
            subagent_open,
            subagent_close,
            terminal::terminal_spawn,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_close
        ]))
        .build(context)
        .expect("Creel 启动失败")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(layout) = app_handle.try_state::<window_layout::Layout>() { layout.save(); }
                #[cfg(windows)]
                browser::shutdown();
                agent::acp_pool::clear_all();
                if let Some(runtime) = app_handle.try_state::<runtime::RuntimeManager>() {
                    runtime.kill_all_now();
                }
                if let Some(sub_hub) = app_handle.try_state::<runtime::SubAgentHub>() {
                    sub_hub.close_all();
                }
                app_handle.state::<agent::env::CliTaskRegistry>().cancel_all();
                app_handle.state::<terminal::TerminalManager>().close_all();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_codex_desktop_standalone_and_filters_deleted_temp_cwds() {
        assert!(adapters::registry().is_standalone_cwd(std::path::Path::new(
            r"C:\Users\Spring\Documents\Codex\2026-12-25\new-chat"
        )));
        assert!(adapters::registry().is_standalone_cwd(std::path::Path::new(
            r"C:\Users\Spring\Documents\Codex\2026-12-24\new-chat-2"
        )));
        assert!(adapters::registry().is_standalone_cwd(std::path::Path::new(
            r"D:\OneDrive\Documents\Codex\2026-12-24\c-users-spring-downloads-006a3268-cr3"
        )));
        assert!(!adapters::registry().is_standalone_cwd(std::path::Path::new(
            r"D:\dev_work\creel"
        )));
        assert!(!adapters::registry().is_standalone_cwd(std::path::Path::new(
            r"C:\Users\Spring\Documents\Codex\not-a-date\new-chat"
        )));

        let temp_root = std::env::temp_dir().join(format!("creel-hydrate-test-{}", std::process::id()));
        let live_temp = temp_root.join("live-dir");
        let dead_temp = temp_root.join("dead-probe-dir");
        std::fs::create_dir_all(&live_temp).unwrap();
        let _ = std::fs::remove_dir_all(&dead_temp);

        let mut store = Store::default();
        let creel_no_proj = temp_root.join("creel-no-project");
        let no_proj_id = intern_folder(&mut store, creel_no_proj.clone());
        store.no_project_id = Some(no_proj_id);

        let mut items = vec![
            json!({
                "agent": "codex",
                "nativeId": "t-standalone",
                "cwd": r"C:\Users\Spring\Documents\Codex\2026-12-25\new-chat",
                "title": "hello"
            }),
            json!({
                "agent": "codex",
                "nativeId": "t-dead-temp",
                "cwd": dead_temp.display().to_string(),
                "title": "deleted probe"
            }),
            json!({
                "agent": "codex",
                "nativeId": "t-live-temp",
                "cwd": live_temp.display().to_string(),
                "title": "live probe"
            }),
            json!({
                "agent": "agy",
                "nativeId": "a-dead-scratch",
                "cwd": r"C:\Users\Spring\.gemini\antigravity\brain\00000000-0000-0000-0000-000000000000\scratch\probe",
                "title": "scratch"
            }),
            json!({
                "agent": "codex",
                "nativeId": "t-creel-noproj",
                "cwd": creel_no_proj.display().to_string(),
                "title": "creel standalone"
            }),
        ];

        hydrate_summaries_with_temp(&mut store, "codex", &mut items, &temp_root);
        let ids: Vec<&str> = items
            .iter()
            .filter_map(|v| v["nativeId"].as_str())
            .collect();
        assert_eq!(ids, vec!["t-standalone", "t-live-temp", "t-creel-noproj"]);
        assert_eq!(items[0]["isNoProject"], json!(true));
        assert!(items[1].get("isNoProject").is_none());
        assert_eq!(items[2]["isNoProject"], json!(true));

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn load_session_rejects_busy_chat_or_native_id() {
        let mut store = Store::default();
        let key_local = (0usize, "agy".to_owned(), "chat-local".to_owned());
        store.sessions.insert(
            key_local,
            Session {
                busy: true,
                native: None,
                ..Session::default()
            },
        );
        let key_resumed = (0usize, "agy".to_owned(), "chat-resumed".to_owned());
        store.sessions.insert(
            key_resumed,
            Session {
                busy: true,
                native: Some("native-busy".to_owned()),
                ..Session::default()
            },
        );

        assert!(is_session_busy_for_load(&store, 0, "agy", Some("chat-local"), "n1"));
        assert!(is_session_busy_for_load(&store, 0, "agy", Some("other"), "native-busy"));
        assert!(!is_session_busy_for_load(&store, 0, "agy", Some("other"), "native-idle"));
        assert!(!is_session_busy_for_load(&store, 0, "codex", Some("other"), "native-busy"));
    }

    #[test]
    fn stop_session_reports_sent_already_stopping_and_idle() {
        let mut sessions = HashMap::new();
        let key = (0usize, "agy".to_owned(), "c1".to_owned());
        assert_eq!(stop_session(&mut sessions, &key), "idle");

        let (tx, rx) = oneshot::channel();
        sessions.insert(
            key.clone(),
            Session {
                busy: true,
                stop: Some(tx),
                ..Session::default()
            },
        );
        assert_eq!(stop_session(&mut sessions, &key), "sent");
        assert!(rx.blocking_recv().is_ok());
        assert_eq!(stop_session(&mut sessions, &key), "already_stopping");

        sessions.get_mut(&key).unwrap().busy = false;
        assert_eq!(stop_session(&mut sessions, &key), "idle");
    }
}
