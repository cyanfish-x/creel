#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent;
mod git;

use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf, sync::Mutex};
use tauri::{ipc::Channel, State};
use tokio::sync::oneshot;

#[derive(Default)]
struct Session {
    busy: bool,
    native: Option<String>,
    stop: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct Store {
    folders: Vec<PathBuf>,
    sessions: HashMap<(usize, String, String), Session>,
}

type Shared = Mutex<Store>;

#[tauri::command]
fn initial_folder(state: State<Shared>) -> String {
    state.lock().unwrap().folders[0].display().to_string()
}

#[tauri::command]
async fn pick_folder(state: State<'_, Shared>) -> Result<Option<Value>, String> {
    let Some(dir) = rfd::AsyncFileDialog::new().pick_folder().await else {
        return Ok(None);
    };
    let mut store = state.lock().unwrap();
    let id = store.folders.len();
    store.folders.push(dir.path().to_owned());
    Ok(Some(json!({"id":id,"path":dir.path()})))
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
    project: usize,
    agent: String,
    model: Option<String>,
) -> Result<Value, String> {
    let cwd = state
        .lock()
        .unwrap()
        .folders
        .get(project)
        .ok_or("项目不存在")?
        .clone();
    agent::catalog(&agent, &cwd, model).await
}

#[tauri::command]
async fn send(
    state: State<'_, Shared>,
    project: usize,
    agent: String,
    chat: String,
    text: String,
    choice: Value,
    events: Channel<Value>,
) -> Result<(), String> {
    let key = (project, agent.clone(), chat);
    let (tx, rx) = oneshot::channel();
    let (cwd, mut id) = {
        let mut store = state.lock().unwrap();
        let cwd = store.folders.get(project).ok_or("项目不存在")?.clone();
        let session = store.sessions.entry(key.clone()).or_default();
        if session.busy {
            return Err("正在生成".into());
        }
        session.busy = true;
        session.stop = Some(tx);
        (cwd, session.native.clone())
    };
    let result = agent::run(&agent, &cwd, &mut id, (&text, &choice), rx, |event| {
        events.send(event).map_err(|e| e.to_string())
    })
    .await;
    let mut store = state.lock().unwrap();
    let session = store.sessions.get_mut(&key).unwrap();
    session.native = id;
    session.busy = false;
    session.stop = None;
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
        .manage(Mutex::new(Store {
            folders: vec![folder],
            ..Store::default()
        }))
        .invoke_handler(tauri::generate_handler![
            initial_folder,
            git::git,
            theme,
            models,
            pick_folder,
            send,
            stop
        ])
        .run(tauri::generate_context!())
        .expect("Creel 启动失败");
}
