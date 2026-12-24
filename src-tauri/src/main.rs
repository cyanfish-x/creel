#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent;
mod attachments;
mod config;
mod fs;
mod git;
mod token_stats;

use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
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
    approval: Option<mpsc::Sender<(String, String)>>,
}

#[derive(Default)]
struct Store {
    folders: Vec<PathBuf>,
    no_project_id: Option<usize>,
    sessions: HashMap<(usize, String, String), Session>,
    agy_sources: HashMap<String, String>,
}

fn ensure_no_project_dir(store: &Store, project: usize, path: &std::path::Path) -> Result<(), String> {
    if store.no_project_id == Some(project) {
        std::fs::create_dir_all(path).map_err(|e| format!("无项目目录不可用：{e}"))?;
    }
    Ok(())
}

fn hydrate_summaries(store: &mut Store, agent: &str, items: &mut [Value]) {
    for item in items.iter_mut() {
        if let Some(raw_cwd) = item["cwd"].as_str() {
            let project_id = intern_folder(store, PathBuf::from(raw_cwd));
            item["project"] = json!(project_id);
            if store.no_project_id == Some(project_id) {
                item["isNoProject"] = json!(true);
            }
        }
    }
    if agent == "agy" {
        record_agy_sources(store, items);
    }
}

fn record_agy_sources(store: &mut Store, items: &[Value]) {
    for item in items {
        if let (Some(id), Some(dir)) = (item["nativeId"].as_str(), item["appDataDir"].as_str()) {
            store.agy_sources.insert(id.to_owned(), dir.to_owned());
        }
    }
}

type Shared = Mutex<Store>;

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

async fn fetch_and_store_list(
    state: &Shared,
    history_cache: &agent::HistoryCache,
    local_config: &config::LocalConfigStore,
    agent: &str,
    cwd: &std::path::Path,
) -> Result<Vec<Value>, String> {
    let manual_path = local_config.cli_path(agent);
    let mut items = agent::list(agent, cwd, manual_path.as_deref()).await?;
    history_cache.store_list(agent, items.clone());
    let mut store = state.lock().unwrap();
    hydrate_summaries(&mut store, agent, &mut items);
    Ok(items)
}

fn clear_agent_caches(
    state: &Shared,
    model_cache: &agent::ModelCache,
    history_cache: &agent::HistoryCache,
    usage_cache: &agent::UsageCache,
    agent: &str,
) {
    model_cache.clear_agent(agent);
    history_cache.clear_agent(agent);
    usage_cache.clear_agent(agent);
    if agent == "agy" {
        state.lock().unwrap().agy_sources.clear();
    }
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
        if let Ok(snap) = agent::usage::fetch(&agent, &cwd, manual_path.as_deref()).await {
            usage_cache.store(&agent, snap.clone());
            let _ = handle.emit(
                "usage-updated",
                json!({"agent": agent, "snapshot": snap}),
            );
        }
    });
}

#[tauri::command]
async fn check_cli_env(
    local_config: State<'_, config::LocalConfigStore>,
    agent: Option<String>,
) -> Result<Vec<agent::env::CliEnvStatus>, String> {
    agent::env::probe_agents(local_config.inner(), agent.as_deref()).await
}

#[tauri::command]
async fn pick_cli_executable(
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
async fn clear_cli_executable(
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
fn start_cli_login(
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
fn cancel_cli_login(
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<(), String> {
    cancel_cli_task(tasks.inner(), &agent, agent::env::CliTaskKind::Login)
}

#[tauri::command]
fn start_cli_update(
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
fn cancel_cli_update(
    tasks: State<'_, agent::env::CliTaskRegistry>,
    agent: String,
) -> Result<(), String> {
    cancel_cli_task(tasks.inner(), &agent, agent::env::CliTaskKind::Update)
}

#[tauri::command]
fn start_cli_install(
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
fn cancel_cli_install(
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
fn get_proxy_config(local_config: State<'_, config::LocalConfigStore>) -> Value {
    let cfg = local_config.proxy_config();
    proxy_config_payload(&cfg)
}

#[tauri::command]
fn set_proxy_config(
    local_config: State<'_, config::LocalConfigStore>,
    mode: config::ProxyMode,
    url: Option<String>,
) -> Result<Value, String> {
    let saved = local_config.set_proxy_config(mode, url)?;
    config::set_runtime_proxy_config(saved.clone());
    Ok(proxy_config_payload(&saved))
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
            let _ = handle.emit(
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
    let agy_cwds = collect_agy_cwds(history_cache.inner());
    tokio::task::spawn_blocking(move || {
        store.query(&period, &source_filter, utc_offset_mins, &agy_cwds)
    })
    .await
    .map_err(|e| format!("聚合 Token 统计失败：{e}"))
}

fn collect_agy_cwds(history_cache: &agent::HistoryCache) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(items) = history_cache.cached_list("agy") {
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
    let manual_path = local_config.cli_path(&agent);
    let snap = agent::usage::fetch(&agent, &cwd, manual_path.as_deref()).await?;
    usage_cache.store(&agent, snap.clone());
    Ok(snap)
}

#[tauri::command]
async fn list_sessions(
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
    let mut agy_summaries = history_cache.cached_list("agy").unwrap_or_default();
    let codex_manual = local_config.cli_path("codex");
    let agy_manual = local_config.cli_path("agy");
    let codex_fut = async {
        if let Some(cached) = history_cache.get_codex_search(trimmed) {
            return Ok(cached);
        }
        let items = agent::search_codex(&cwd, trimmed, codex_manual.as_deref()).await?;
        history_cache.put_codex_search(trimmed, items.clone());
        Ok::<Vec<Value>, String>(items)
    };
    let agy_fut = async {
        if agy_summaries.is_empty() {
            let lock = history_cache.list_lock("agy");
            let _guard = lock.lock().await;
            if let Some(cached) = history_cache.cached_list("agy") {
                agy_summaries = cached;
            } else if let Ok(list) = fetch_and_store_list(
                state.inner(),
                history_cache.inner(),
                local_config.inner(),
                "agy",
                &cwd,
            )
            .await
            {
                agy_summaries = list;
            }
        }
        let sources_snapshot = state.lock().unwrap().agy_sources.clone();
        let stale = history_cache.stale_agy_sessions(&agy_summaries, |s| {
            s["appDataDir"].as_str().map(str::to_owned).or_else(|| {
                s["nativeId"]
                    .as_str()
                    .and_then(|id| sources_snapshot.get(id).cloned())
            })
        });
        if !stale.is_empty() {
            let updated_map: HashMap<String, i64> =
                stale.iter().map(|(id, _, _, ts)| (id.clone(), *ts)).collect();
            let to_fetch: Vec<(String, String, Option<String>)> = stale
                .into_iter()
                .map(|(id, scwd, src, _)| (id, scwd, src))
                .collect();
            if let Ok(fetched) = agent::cache_agy_texts(&cwd, &to_fetch, agy_manual.as_deref()).await {
                let valid_ids: HashSet<String> = agy_summaries
                    .iter()
                    .filter_map(|s| s["nativeId"].as_str().map(str::to_owned))
                    .collect();
                history_cache.store_agy_texts(fetched, &updated_map, &valid_ids);
            }
        }
        let text_map = history_cache.agy_text_map();
        agent::search_agy_cache(&agy_summaries, &text_map, trimmed)
    };
    let (codex_res, agy_hits) = tokio::join!(codex_fut, agy_fut);
    let mut results = agy_hits;
    if let Ok(mut codex_hits) = codex_res {
        let mut store = state.lock().unwrap();
        for item in &mut codex_hits {
            if let Some(raw_cwd) = item["cwd"].as_str() {
                let pid = intern_folder(&mut store, PathBuf::from(raw_cwd));
                item["project"] = json!(pid);
            }
        }
        results.extend(codex_hits);
    }
    results.sort_by(|a, b| {
        b["updatedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["updatedAt"].as_i64().unwrap_or(0))
    });
    Ok(json!(results))
}

#[tauri::command]
async fn load_session(
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
    usage_cache: State<'_, agent::UsageCache>,
    attachment_store: State<'_, attachments::AttachmentStore>,
    local_config: State<'_, config::LocalConfigStore>,
    project: usize,
    agent: String,
    chat: Option<String>,
    native_id: String,
) -> Result<Value, String> {
    let (cwd, app_data_dir) = {
        let store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        let dir = (agent == "agy")
            .then(|| store.agy_sources.get(&native_id).cloned())
            .flatten();
        (cwd, dir)
    };
    let updated_at = history_cache
        .summary_updated_at(&agent, &native_id)
        .unwrap_or(0);
    let mut loaded = if let Some(cached) = history_cache.get_replay(&agent, &native_id, updated_at) {
        cached
    } else {
        let manual_path = local_config.cli_path(&agent);
        let fresh = agent::load(
            &agent,
            &cwd,
            &native_id,
            app_data_dir.as_deref(),
            manual_path.as_deref(),
        )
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
fn stop(state: State<Shared>, project: usize, agent: String, chat: String) {
    if let Some(session) = state
        .lock()
        .unwrap()
        .sessions
        .get_mut(&(project, agent, chat))
    {
        if let Some(stop) = session.stop.take() {
            let _ = stop.send(());
        }
    }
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
fn theme(window: tauri::Window, dark: bool) -> Result<(), String> {
    window
        .set_theme(Some(if dark {
            tauri::Theme::Dark
        } else {
            tauri::Theme::Light
        }))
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
    let Some(picked) = rfd::AsyncFileDialog::new()
        .set_title(dialog_title)
        .pick_folder()
        .await
    else {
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
    state: State<'_, Shared>,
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
    let key = (project, agent.clone(), chat);
    let (tx, rx) = oneshot::channel();
    let (atx, arx) = mpsc::channel(32);
    let (cwd, mut id, app_data_dir) = {
        let mut store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        ensure_no_project_dir(&store, project, &cwd)?;
        let session = store.sessions.entry(key.clone()).or_default();
        if session.busy {
            return Err("正在生成".into());
        }
        session.busy = true;
        session.stop = Some(tx);
        session.approval = Some(atx);
        let native = session.native.clone();
        let dir = if agent == "agy" {
            native
                .as_deref()
                .and_then(|nid| store.agy_sources.get(nid).cloned())
        } else {
            None
        };
        (cwd, native, dir)
    };
    // 对照当前 (agent, cwd) 已发现的 Skill 白名单校验前端传来的 path，防止任意路径注入。
    if let Some(obj) = choice.as_object_mut() {
        if let Some(raw_skills) = obj.remove("skills") {
            if agent == "codex" {
                let cwd_key = normalize_path(&cwd);
                let allowed = cache.filter_allowed_skills(&agent, &cwd_key, &raw_skills);
                if !allowed.is_empty() {
                    obj.insert("skills".to_owned(), Value::Array(allowed));
                }
            }
        }
    }
    let latest_ctx = Mutex::new(None::<Value>);
    let manual_path = local_config.cli_path(&agent);
    let result = agent::run(
        &agent,
        &cwd,
        &mut id,
        app_data_dir.as_deref(),
        manual_path.as_deref(),
        (&text, &choice),
        &prepared_images,
        rx,
        arx,
        |native_id| {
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
            events.send(event).map_err(|e| e.to_string())
        },
    )
    .await;
    if let (Some(nid), Some(cu)) = (id.as_deref(), latest_ctx.into_inner().unwrap()) {
        usage_cache.store_context(&agent, nid, cu);
    }
    let mut store = state.lock().unwrap();
    if let Some(nid) = id.as_deref() {
        history_cache.invalidate_session(&agent, nid);
        if agent == "agy" {
            store
                .agy_sources
                .entry(nid.to_owned())
                .or_insert_with(|| agent::AGY_CLI_DIR.to_owned());
        }
    }
    let session = store.sessions.get_mut(&key).unwrap();
    session.native = id;
    session.busy = false;
    session.stop = None;
    session.approval = None;
    drop(store);
    // 终态与增量走同一有序通道，避免大输出晚于命令返回。
    let finish_event = match result {
        Ok(agent::RunOutcome::Completed) => serde_json::json!({"finished": true}),
        Ok(agent::RunOutcome::Stopped) => serde_json::json!({"finished": true, "stopped": true}),
        Err(err) => serde_json::json!({"finished": true, "error": err}),
    };
    events.send(finish_event).map_err(|e| e.to_string())
}

fn main() {
    let mut folder = std::env::current_dir().expect("工作目录不可用");
    if folder.ends_with("src-tauri") && folder.join("tauri.conf.json").exists() {
        folder.pop();
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let cache_dir = app.path().app_cache_dir().ok();
            let app_data_root = app.path().app_data_dir().ok();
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
            let cli_tasks = agent::env::CliTaskRegistry::default();
            let default_attachments_dir = app_data_root.as_ref().map(|root| root.join("attachments"));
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
            for agent_name in ["agy", "codex"] {
                let cache = model_cache.clone();
                let cfg = local_config.clone();
                let cwd = initial_cwd.clone();
                let key = initial_key.clone();
                tauri::async_runtime::spawn(async move {
                    let manual_path = cfg.cli_path(agent_name);
                    let _ = cache
                        .get(agent_name, &cwd, &key, None, true, manual_path.as_deref())
                        .await;
                });

                let hcache = history_cache.clone();
                let lcfg = local_config.clone();
                let handle = app_handle.clone();
                let list_cwd = initial_cwd.clone();
                tauri::async_runtime::spawn(async move {
                    let lock = hcache.list_lock(agent_name);
                    let _guard = lock.lock().await;
                    let state = handle.state::<Shared>();
                    if let Ok(items) =
                        fetch_and_store_list(state.inner(), &hcache, &lcfg, agent_name, &list_cwd)
                            .await
                    {
                        let _ = handle.emit(
                            "sessions-updated",
                            json!({"agent": agent_name, "items": items}),
                        );
                    }
                });

                spawn_usage_refresh(
                    app_handle.clone(),
                    usage_cache.clone(),
                    local_config.clone(),
                    agent_name.to_owned(),
                    initial_cwd.clone(),
                );
            }
            let config = &app.config().app.windows[0];
            let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), config)?;
            #[cfg(target_os = "windows")]
            let builder = builder.decorations(false).shadow(true);
            #[cfg(target_os = "macos")]
            let builder = builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
            let window = builder.build()?;
            let win_handle = app.handle().clone();
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed) {
                    win_handle.state::<agent::env::CliTaskRegistry>().cancel_all();
                }
            });
            Ok(())
        })
        .manage(Mutex::new(Store {
            folders: vec![folder],
            ..Store::default()
        }))
        .invoke_handler(tauri::generate_handler![
            initial_folder,
            no_project_folder,
            check_cli_env,
            pick_cli_executable,
            clear_cli_executable,
            start_cli_login,
            cancel_cli_login,
            start_cli_update,
            cancel_cli_update,
            start_cli_install,
            cancel_cli_install,
            get_proxy_config,
            set_proxy_config,
            fs::fs,
            git::git,
            theme,
            models,
            get_usage,
            get_token_stats,
            list_sessions,
            search_sessions,
            load_session,
            pick_folder,
            restore_folders,
            save_attachment,
            delete_attachment,
            get_storage_stats,
            update_storage_policy,
            pick_attachments_dir,
            reset_attachments_dir,
            cleanup_attachments,
            open_attachments_dir,
            send,
            stop,
            respond_permission
        ])
        .build(tauri::generate_context!())
        .expect("Creel 启动失败")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit) {
                app_handle.state::<agent::env::CliTaskRegistry>().cancel_all();
            }
        });
}
