#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent;
mod fs;
mod git;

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
    let id = store.no_project_id.ok_or("无项目目录不可用")?;
    let path = store.folders.get(id).ok_or("无项目目录不存在")?;
    std::fs::create_dir_all(path).map_err(|e| format!("无项目目录不可用：{e}"))?;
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
async fn pick_folder(state: State<'_, Shared>) -> Result<Option<Value>, String> {
    let Some(dir) = rfd::AsyncFileDialog::new().pick_folder().await else {
        return Ok(None);
    };
    let mut store = state.lock().unwrap();
    let path = dir.path().to_owned();
    let id = intern_folder(&mut store, path.clone());
    Ok(Some(json!({"id":id,"path":path})))
}

async fn fetch_and_store_list(
    state: &Shared,
    history_cache: &agent::HistoryCache,
    agent: &str,
    cwd: &std::path::Path,
) -> Result<Vec<Value>, String> {
    let mut items = agent::list(agent, cwd).await?;
    history_cache.store_list(agent, items.clone());
    let mut store = state.lock().unwrap();
    hydrate_summaries(&mut store, agent, &mut items);
    Ok(items)
}

#[tauri::command]
async fn list_sessions(
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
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
    let items = fetch_and_store_list(state.inner(), history_cache.inner(), &agent, &cwd).await?;
    Ok(json!(items))
}

#[tauri::command]
async fn search_sessions(
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
    query: String,
) -> Result<Value, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(json!([]));
    }
    let cwd = state.lock().unwrap().folders[0].clone();
    let mut agy_summaries = history_cache.cached_list("agy").unwrap_or_default();
    let codex_fut = async {
        if let Some(cached) = history_cache.get_codex_search(trimmed) {
            return Ok(cached);
        }
        let items = agent::search_codex(&cwd, trimmed).await?;
        history_cache.put_codex_search(trimmed, items.clone());
        Ok::<Vec<Value>, String>(items)
    };
    let agy_fut = async {
        if agy_summaries.is_empty() {
            let lock = history_cache.list_lock("agy");
            let _guard = lock.lock().await;
            if let Some(cached) = history_cache.cached_list("agy") {
                agy_summaries = cached;
            } else if let Ok(list) =
                fetch_and_store_list(state.inner(), history_cache.inner(), "agy", &cwd).await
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
            if let Ok(fetched) = agent::cache_agy_texts(&cwd, &to_fetch).await {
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
    let loaded = if let Some(cached) = history_cache.get_replay(&agent, &native_id, updated_at) {
        cached
    } else {
        let fresh = agent::load(&agent, &cwd, &native_id, app_data_dir.as_deref()).await?;
        history_cache.put_replay(&agent, &native_id, updated_at, fresh.clone());
        fresh
    };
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
    cache
        .get(&agent, &cwd, &cwd_key, model, force.unwrap_or(false))
        .await
}

#[tauri::command]
async fn send(
    state: State<'_, Shared>,
    history_cache: State<'_, agent::HistoryCache>,
    project: usize,
    agent: String,
    chat: String,
    text: String,
    choice: Value,
    events: Channel<Value>,
) -> Result<(), String> {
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
    let result = agent::run(
        &agent,
        &cwd,
        &mut id,
        app_data_dir.as_deref(),
        (&text, &choice),
        rx,
        arx,
        |event| events.send(event).map_err(|e| e.to_string()),
    )
    .await;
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
    events
        .send(serde_json::json!({"finished":true,"error":result.err()}))
        .map_err(|e| e.to_string())
}

fn main() {
    let mut folder = std::env::current_dir().expect("工作目录不可用");
    if folder.ends_with("src-tauri") && folder.join("tauri.conf.json").exists() {
        folder.pop();
    }
    tauri::Builder::default()
        .setup(|app| {
            let cache_dir = app.path().app_cache_dir().ok();
            let model_cache = cache_dir
                .clone()
                .map(agent::ModelCache::with_dir)
                .unwrap_or_default();
            let history_cache = cache_dir
                .map(agent::HistoryCache::with_dir)
                .unwrap_or_default();
            app.manage(model_cache.clone());
            app.manage(history_cache.clone());
            // 启动时后台预热双端模型与会话列表，配合 inflight 去重避免与首屏请求重复拉起 CLI。
            let initial_cwd = app.state::<Shared>().lock().unwrap().folders[0].clone();
            let initial_key = normalize_path(&initial_cwd);
            let app_handle = app.handle().clone();
            for agent_name in ["agy", "codex"] {
                let cache = model_cache.clone();
                let cwd = initial_cwd.clone();
                let key = initial_key.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = cache.get(agent_name, &cwd, &key, None, true).await;
                });

                let hcache = history_cache.clone();
                let handle = app_handle.clone();
                let list_cwd = initial_cwd.clone();
                tauri::async_runtime::spawn(async move {
                    let lock = hcache.list_lock(agent_name);
                    let _guard = lock.lock().await;
                    let state = handle.state::<Shared>();
                    if let Ok(items) =
                        fetch_and_store_list(state.inner(), &hcache, agent_name, &list_cwd).await
                    {
                        let _ = handle.emit(
                            "sessions-updated",
                            json!({"agent": agent_name, "items": items}),
                        );
                    }
                });
            }
            let config = &app.config().app.windows[0];
            let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), config)?;
            #[cfg(target_os = "windows")]
            let builder = builder.decorations(false).shadow(true);
            #[cfg(target_os = "macos")]
            let builder = builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
            builder.build()?;
            Ok(())
        })
        .manage(Mutex::new(Store {
            folders: vec![folder],
            ..Store::default()
        }))
        .invoke_handler(tauri::generate_handler![
            initial_folder,
            fs::fs,
            git::git,
            theme,
            models,
            list_sessions,
            search_sessions,
            load_session,
            pick_folder,
            send,
            stop,
            respond_permission
        ])
        .run(tauri::generate_context!())
        .expect("Creel 启动失败");
}
