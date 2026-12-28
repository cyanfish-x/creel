use super::{
    activity::{parse_activity as activity, subagent_stream_event},
    approval::{self, deny},
    is_windows_script_ext, spawn_with_proxy, usage, write, CliSource, PreparedImage, ResolveError,
    ResolvedCli, Result, RunOutcome, Steer,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env as std_env,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    sync::{mpsc, oneshot},
    time::timeout,
};

#[cfg(any(windows, test))]
const CODEX_NPM_VENDOR_PARTS: &[&str] = &[
    "node_modules",
    "@openai",
    "codex",
    "node_modules",
    "@openai",
    "codex-win32-x64",
    "vendor",
    "x86_64-pc-windows-msvc",
    "bin",
    "codex.exe",
];

#[cfg(any(windows, test))]
pub(super) fn codex_npm_vendor_path(base: &Path) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in CODEX_NPM_VENDOR_PARTS {
        path.push(part);
    }
    path
}

#[cfg(any(windows, test))]
fn codex_desktop_executable(local_app_data: &Path) -> Option<PathBuf> {
    let bin_root = local_app_data.join("OpenAI").join("Codex").join("bin");
    let entries = std::fs::read_dir(&bin_root).ok()?;
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let candidate = entry
            .path()
            .join(format!("codex{}", std_env::consts::EXE_SUFFIX));
        if candidate.is_file() {
            let mtime = std::fs::metadata(&candidate)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            candidates.push((mtime, candidate));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, path)| path)
}

/// 校验用户手动选择的 Codex 可执行文件；Windows 上尝试将 npm `codex.cmd` 映射为真实 vendor `codex.exe`。
pub fn resolve_manual_selection(selected: &Path) -> Result<PathBuf> {
    if !selected.is_file() {
        return Err(format!(
            "[CREEL_ERR:CLI_MANUAL_PATH_INVALID] Selected file does not exist or is unavailable: {}",
            selected.display()
        ));
    }
    if let Some(ext) = selected.extension().and_then(OsStr::to_str) {
        if is_windows_script_ext(ext) {
            if ext.eq_ignore_ascii_case("cmd") {
                if let Some(parent) = selected.parent() {
                    let mapped = codex_npm_vendor_path(parent);
                    if mapped.is_file() {
                        return Ok(mapped);
                    }
                }
            }
            return Err(format!(
                "[CREEL_ERR:CLI_SCRIPT_UNSUPPORTED:{ext}] Cannot execute script file (.{ext}) directly. Please select a real .exe executable."
            ));
        }
    }
    Ok(selected.to_path_buf())
}

pub fn resolve_executable_with(
    manual_path: Option<&str>,
    path_var: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    if let Some(raw) = manual_path.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = Path::new(raw);
        return resolve_manual_selection(candidate)
            .map(|path| ResolvedCli {
                path,
                source: CliSource::Manual,
            })
            .map_err(|message| ResolveError::InvalidPath {
                path: Some(raw.to_owned()),
                message,
            });
    }

    let dirs: Vec<_> = std_env::split_paths(path_var.unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    for dir in dirs {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let npm = codex_npm_vendor_path(&dir);
            if npm.is_file() {
                return Ok(ResolvedCli {
                    path: npm,
                    source: CliSource::Auto,
                });
            }
        }
        let path = dir.join(format!("codex{}", std_env::consts::EXE_SUFFIX));
        if path.is_file() {
            return Ok(ResolvedCli {
                path,
                source: CliSource::Auto,
            });
        }
    }
    #[cfg(any(windows, test))]
    if let Some(root) = local_app_data {
        if let Some(desktop) = codex_desktop_executable(Path::new(root)) {
            return Ok(ResolvedCli {
                path: desktop,
                source: CliSource::Auto,
            });
        }
    }
    Err(ResolveError::NotFound {
        message: "[CREEL_ERR:CLI_NOT_FOUND:codex] codex CLI not found. Check your CLI installation path.".into(),
    })
}

pub(super) fn initialize() -> Value {
    let info = json!({"name":"creel","version":env!("CARGO_PKG_VERSION")});
    json!({"id":1,"method":"initialize","params":{"clientInfo":info}})
}

pub(super) fn spawn_args() -> Vec<&'static str> {
    vec!["app-server", "--stdio"]
}

pub(super) fn spawn(cwd: &Path, manual_path: Option<&str>) -> Result<tokio::process::Child> {
    let exe = super::executable("codex", manual_path)?;
    spawn_with_proxy(&exe, &spawn_args(), cwd, &[])
}

pub(super) fn session(cwd: &Path, old: &Option<String>, mode: Option<&str>) -> Value {
    let (sandbox, approval_policy, reviewer) = approval::codex_mode_params(mode);
    let (method, mut params) = (
        if old.is_some() {
            "thread/resume"
        } else {
            "thread/start"
        },
        json!({"cwd":cwd,"sandbox":sandbox,"approvalPolicy":approval_policy,"approvalsReviewer":reviewer}),
    );
    if let Some(id) = old {
        params["threadId"] = json!(id);
    }
    json!({"id":2,"method":method,"params":params})
}

pub(super) fn confirmed_policy(result: &Value, mode: Option<&str>) -> Result<Value> {
    let (sandbox, policy, reviewer) = approval::codex_mode_params(mode);
    let kind = match sandbox {
        "danger-full-access" => "dangerFullAccess",
        "workspace-write" => "workspaceWrite",
        "read-only" => "readOnly",
        _ => return Err("Unsupported Codex sandbox".into()),
    };
    if result["sandbox"]["type"] != kind
        || result["approvalPolicy"] != policy
        || result["approvalsReviewer"] != reviewer
    {
        return Err("[CREEL_ERR:PERMISSION_MISMATCH] Codex permissions were not confirmed".into());
    }
    // Preserve the CLI's resolved roots and network restrictions.
    Ok(json!({
        "sandboxPolicy": result["sandbox"],
        "approvalPolicy": policy,
        "approvalsReviewer": reviewer,
    }))
}

pub(super) fn build_user_input_with_images(
    text: &str,
    choice: &Value,
    images: &[PreparedImage],
) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    if let Some(skills) = choice["skills"].as_array() {
        for skill in skills {
            if let (Some(name), Some(path)) = (skill["name"].as_str(), skill["path"].as_str()) {
                if !name.is_empty() && !path.is_empty() {
                    parts.push(json!({"type":"skill","name":name,"path":path}));
                }
            }
        }
    }
    for img in images {
        if !img.path.is_empty() {
            parts.push(json!({"type":"localImage","path":img.path}));
        }
    }
    if parts.is_empty() || !text.trim().is_empty() {
        parts.push(json!({"type":"text","text":text}));
    }
    Value::Array(parts)
}

pub(super) fn delta(msg: &Value) -> Option<&str> {
    match msg["method"].as_str()? {
        "item/agentMessage/delta" => msg["params"]["delta"].as_str(),
        _ => None,
    }
}

pub async fn run(
    cwd: &Path,
    native: &mut Option<String>,
    manual_path: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    steering: mpsc::Receiver<Steer>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
) -> Result<RunOutcome> {
    let mut child = spawn(cwd, manual_path)?;
    let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let outcome = exchange_with_images(
        cwd,
        native,
        prompt,
        images,
        stop,
        approvals,
        steering,
        on_sent,
        emit,
        pipes,
    )
    .await;
    if tokio::time::timeout(Duration::from_secs(1), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    outcome
}

pub(super) async fn exchange_with_images(
    cwd: &Path,
    native: &mut Option<String>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    mut approvals: mpsc::Receiver<(String, String)>,
    mut steering: mpsc::Receiver<Steer>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<RunOutcome> {
    let mut on_sent = Some(on_sent);
    let (text, choice) = prompt;
    let mut lines = BufReader::new(output).lines();
    write(&mut input, initialize()).await?;
    let mut sent = false;
    let mut steer_pending: Option<Steer> = None;
    let mut steer_closed = false;
    let mut turn = None;
    let mut stopping = false;
    let mut stop = stop;
    let mut interrupted = false;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut pending: HashMap<String, approval::PendingApproval> = HashMap::new();
    let mut subagents: HashMap<String, String> = HashMap::new();
    let mut subagent_msgs: HashMap<String, String> = HashMap::new();
    let mut approvals_closed = false;
    let mut next_approval = 0u64;
    let outcome = loop {
        enum Tick {
            Line(std::io::Result<Option<String>>),
            Approval(Option<(String, String)>),
            None,
        }
        let tick = tokio::select! {
            _=&mut stop,if !stopping=>{
                stopping=true;
                if !sent{break Ok(RunOutcome::Stopped)}
                for (aid, entry) in pending.drain() {
                    let _ = timeout(Duration::from_secs(2), write(&mut input, entry.build_cancel())).await;
                    let _ = emit(json!({"approvalResolved":{"id":aid,"outcome":"cancelled","label":"Cancelled"}}));
                }
                deadline=tokio::time::Instant::now()+Duration::from_secs(12);
                Tick::None
            }
            _=tokio::time::sleep_until(deadline),if !sent||stopping=>{
                break Err(if stopping{
                    "[CREEL_ERR:CLI_STOP_UNCONFIRMED] Stop was not confirmed. Check the native CLI session."
                }else{
                    "[CREEL_ERR:CLI_TIMEOUT] Connection timed out. Check your CLI sign-in status."
                }.into())
            }
            request = steering.recv(), if !stopping && !steer_closed && steer_pending.is_none() => {
                let Some(req) = request else {
                    steer_closed = true;
                    continue;
                };
                if turn.as_ref() != Some(&req.turn_id) {
                    let _ = req.ack.send(Err("Turn changed".into()));
                    continue;
                }
                write(&mut input, json!({"id":"steer","method":"turn/steer","params":{
                    "threadId":native,"expectedTurnId":req.turn_id,
                    "input":build_user_input_with_images(&req.text, &Value::Null, &[])
                }})).await?;
                steer_pending = Some(req);
                continue;
            }
            reply = approvals.recv(), if !pending.is_empty() && !approvals_closed => Tick::Approval(reply),
            line=lines.next_line()=>Tick::Line(line),
        };
        match tick {
            Tick::Approval(Some((aid, option_id))) => {
                if let Some(entry) = pending.remove(&aid) {
                    if let Some((reply, outcome, selected_kind, label)) =
                        entry.build_reply(&option_id)
                    {
                        write(&mut input, reply).await?;
                        emit(json!({"approvalResolved":{"id":aid,"outcome":outcome,"selectedKind":selected_kind,"label":label}}))?;
                    } else {
                        pending.insert(aid, entry);
                    }
                }
            }
            Tick::Approval(None) => {
                approvals_closed = true;
            }
            Tick::Line(line) => {
                let Some(line) = line.map_err(|e| e.to_string())? else {
                    break Err("[CREEL_ERR:CLI_DISCONNECTED:codex] codex disconnected. Check your CLI version and sign-in status.".into());
                };
                let msg: Value =
                    serde_json::from_str(&line).map_err(|_| "CLI returned invalid JSON")?;
                let method = msg["method"].as_str().unwrap_or_default();
                if !method.is_empty() && msg.get("id").is_some() {
                    if sent && !stopping {
                        let aid = format!("a{}", {
                            next_approval += 1;
                            next_approval
                        });
                        if let Some((event, entry)) = approval::parse_request(&msg, &aid) {
                            pending.insert(aid, entry);
                            emit(json!({"approval": event}))?;
                            continue;
                        }
                    }
                    write(&mut input, deny(&msg)).await?;
                    if sent {
                        emit(json!({"activity":{"kind":"approval_denied","label":"Permission request denied","detail":method}}))?;
                    }
                    continue;
                }
                if msg["id"] == "steer" {
                    if let Some(req) = steer_pending.take() {
                        let result = if msg["result"]["turnId"] == req.turn_id {
                            emit(json!({"steered":req.text}))?;
                            Ok(())
                        } else {
                            Err(msg["error"]["message"]
                                .as_str()
                                .unwrap_or("Steer rejected")
                                .to_owned())
                        };
                        let _ = req.ack.send(result);
                    }
                    continue;
                }
                if let Some(e) = msg["error"]["message"].as_str() {
                    if e.contains("already has an active writer") {
                        break Err("[CREEL_ERR:SESSION_IN_USE] This session is active in another window or process (read-only here). Start a new chat to continue.".into());
                    }
                    break Err(e.to_owned());
                }
                let result = &msg["result"];
                match msg["id"].as_u64() {
                    Some(1) => {
                        write(&mut input, json!({"method":"initialized"})).await?;
                        write(&mut input, session(cwd, native, choice["mode"].as_str())).await?;
                    }
                    Some(2) => {
                        let id = result["thread"]["id"]
                            .as_str()
                            .ok_or("Missing native session ID")?;
                        let permissions = confirmed_policy(result, choice["mode"].as_str())?;
                        *native = Some(id.to_owned());
                        let part = build_user_input_with_images(text, choice, images);
                        let mut req = json!({
                            "id":3,
                            "method":"turn/start",
                            "params":permissions
                        });
                        req["params"]["threadId"] = json!(id);
                        req["params"]["input"] = part;
                        for field in ["model", "effort"] {
                            if let Some(value) = choice[field].as_str() {
                                req["params"][field] = json!(value);
                            }
                        }
                        write(&mut input, req).await?;
                        sent = true;
                        if let Some(cb) = on_sent.take() {
                            cb(id);
                        }
                        emit(json!({"phase":"generating"}))?;
                    }
                    _ if sent => {
                        let p = &msg["params"];
                        if let Some(incoming_thread) = p["threadId"].as_str() {
                            if Some(incoming_thread) != native.as_deref() {
                                if let Some(path) = subagents.get(incoming_thread).cloned() {
                                    if let Some(ev) = subagent_stream_event(
                                        &msg,
                                        incoming_thread,
                                        &path,
                                        &mut subagent_msgs,
                                    ) {
                                        emit(ev)?;
                                    }
                                }
                                continue;
                            }
                        }
                        if method == "serverRequest/resolved" {
                            let rid = &p["requestId"];
                            let expired: Vec<String> = pending
                                .iter()
                                .filter(|(_, entry)| {
                                    approval::matches_request_id(&entry.request_id, rid)
                                })
                                .map(|(aid, _)| aid.clone())
                                .collect();
                            for aid in expired {
                                pending.remove(&aid);
                                emit(json!({"approvalResolved":{"id":aid,"outcome":"expired","label":"Expired"}}))?;
                            }
                            continue;
                        }
                        if let (Some(active), Some(incoming)) = (
                            turn.as_deref(),
                            p["turnId"].as_str().or(p["turn"]["id"].as_str()),
                        ) {
                            if active != incoming {
                                continue;
                            }
                        }
                        if matches!(method, "item/started" | "item/completed")
                            && p["item"]["type"].as_str() == Some("subAgentActivity")
                        {
                            if let Some(tid) =
                                p["item"]["agentThreadId"].as_str().filter(|s| !s.is_empty())
                            {
                                let path = p["item"]["agentPath"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .to_owned();
                                subagents.entry(tid.to_owned()).or_insert(path);
                                if p["item"]["kind"].as_str() == Some("started") {
                                    subagent_msgs.remove(tid);
                                }
                            }
                        }
                        if let Some(event) = activity(&msg) {
                            emit(event)?;
                        }
                        if method == "thread/tokenUsage/updated" {
                            if let Some(cu) = usage::parse_codex_context_usage(&msg, usage::now_ms())
                            {
                                emit(json!({"contextUsage": cu}))?;
                            }
                        } else if method == "context/compacted" {
                            emit(json!({"contextCompacted": true}))?;
                        } else if method == "account/rateLimits/updated" {
                            let snap = usage::parse_codex_rate_limits(p, usage::now_ms());
                            if !snap["groups"].as_array().is_none_or(|g| g.is_empty()) {
                                emit(json!({"rateLimits": snap}))?;
                            }
                        }
                        if let Some(s) = delta(&msg) {
                            emit(json!({"delta":s,"messageId":p["itemId"]}))?;
                        }
                        match method {
                            "turn/started" => {
                                turn = msg["params"]["turn"]["id"].as_str().map(str::to_owned);
                                emit(json!({"steerTurnId":turn}))?;
                            }
                            "turn/completed" => {
                                let t = &msg["params"]["turn"];
                                break match t["status"].as_str() {
                                    Some("completed") => Ok(RunOutcome::Completed),
                                    Some("interrupted") => Ok(RunOutcome::Stopped),
                                    _ => Err(t["error"]["message"]
                                        .as_str()
                                        .unwrap_or("Generation failed")
                                        .to_owned()),
                                };
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Tick::None => {}
        }
        // Codex 在 turn/started 前可能拒绝中断，先记住用户意图。
        if stopping && !interrupted && turn.is_some() {
            let cancel = json!({
                "id":4,
                "method":"turn/interrupt",
                "params":{"threadId":native,"turnId":turn}
            });
            match timeout(Duration::from_secs(3), write(&mut input, cancel)).await {
                Ok(Ok(())) => interrupted = true,
                Ok(Err(_)) | Err(_) => {
                    break Err(
                        "[CREEL_ERR:CLI_STOP_UNCONFIRMED] Stop was not confirmed. Check the native CLI session."
                            .into(),
                    );
                }
            }
        }
    };
    for (aid, _) in pending.drain() {
        let _ = emit(json!({"approvalResolved":{"id":aid,"outcome":"expired","label":"Expired"}}));
    }
    outcome
}
