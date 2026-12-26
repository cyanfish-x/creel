use super::{
    activity::parse_activity as activity,
    approval::{self, deny},
    encode_images_base64, is_windows_script_ext, models, resolve_custom_command, spawn_with_proxy,
    usage, write, CliSource, PreparedImage, ResolveError, ResolvedCli, Result, RunOutcome,
};
use crate::adapters::CustomLaunch;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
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

pub fn resolve_cli_manual_selection(selected: &Path) -> Result<PathBuf> {
    if !selected.is_file() {
        return Err(format!(
            "[CREEL_ERR:CLI_MANUAL_PATH_INVALID] Selected file does not exist or is unavailable: {}",
            selected.display()
        ));
    }
    if let Some(ext) = selected.extension().and_then(OsStr::to_str) {
        if is_windows_script_ext(ext) {
            return Err(format!(
                "[CREEL_ERR:CLI_SCRIPT_UNSUPPORTED:{ext}] Cannot execute script file (.{ext}) directly. Please select a real .exe executable."
            ));
        }
    }
    Ok(selected.to_path_buf())
}

pub fn resolve_cli_executable_with(
    name: &str,
    manual_path: Option<&str>,
    path_var: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
    extra_dir_suffix: Option<&[&str]>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    if let Some(raw) = manual_path.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = Path::new(raw);
        return resolve_cli_manual_selection(candidate)
            .map(|path| ResolvedCli {
                path,
                source: CliSource::Manual,
            })
            .map_err(|message| ResolveError::InvalidPath {
                path: Some(raw.to_owned()),
                message,
            });
    }

    let mut dirs: Vec<_> = std_env::split_paths(path_var.unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    if let (Some(root), Some(suffix)) = (local_app_data, extra_dir_suffix) {
        let mut p = PathBuf::from(root);
        for seg in suffix {
            p.push(seg);
        }
        dirs.push(p);
    }
    for dir in dirs {
        let path = dir.join(format!("{name}{}", std_env::consts::EXE_SUFFIX));
        if path.is_file() {
            return Ok(ResolvedCli {
                path,
                source: CliSource::Auto,
            });
        }
    }
    Err(ResolveError::NotFound {
        message: format!(
            "[CREEL_ERR:CLI_NOT_FOUND:{name}] {name} CLI not found. Check your CLI installation path."
        ),
    })
}

pub(super) fn initialize() -> Value {
    let info = json!({"name":"creel","version":env!("CARGO_PKG_VERSION")});
    json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientInfo": info,
            "clientCapabilities": {
                "_meta": {
                    "creel": {
                        "version": 1,
                        "turnUsage": true,
                        "usage": true,
                        "searchSessions": true
                    }
                }
            }
        }
    })
}

pub(super) fn spawn_args<'a>(app_data_dir: Option<&'a str>, skip_permissions: bool) -> Vec<&'a str> {
    let mut args = vec!["acp"];
    if let Some(dir) = app_data_dir {
        args.push("--app-data-dir");
        args.push(dir);
    }
    if skip_permissions {
        args.push("--dangerously-skip-permissions");
    }
    args
}

pub(crate) fn spawn_cli(
    name: &str,
    cwd: &Path,
    app_data_dir: Option<&str>,
    skip_permissions: bool,
    manual_path: Option<&str>,
) -> Result<tokio::process::Child> {
    let exe = super::executable(name, manual_path)?;
    spawn_with_proxy(&exe, &spawn_args(app_data_dir, skip_permissions), cwd, &[])
}

pub(crate) fn spawn_custom(
    name: &str,
    launch: &CustomLaunch,
    cwd: &Path,
) -> Result<tokio::process::Child> {
    let exe = resolve_custom_command(&launch.command).ok_or_else(|| {
        format!(
            "[CREEL_ERR:CLI_NOT_FOUND:{name}] Custom ACP executable not found: {}",
            launch.command
        )
    })?;
    let args: Vec<&str> = launch.args.iter().map(String::as_str).collect();
    let env: Vec<(&str, &str)> = launch
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    spawn_with_proxy(&exe, &args, cwd, &env)
}

pub(super) fn session(cwd: &Path, old: &Option<String>) -> Value {
    let (method, mut params) = (
        if old.is_some() {
            "session/load"
        } else {
            "session/new"
        },
        json!({"cwd":cwd,"mcpServers":[]}),
    );
    if let Some(id) = old {
        params["sessionId"] = json!(id);
    }
    json!({"id":2,"method":method,"params":params})
}

pub(super) fn build_user_input_with_images(text: &str, images: &[PreparedImage]) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    for img in images {
        if let Some(data) = img.base64.as_deref() {
            if !data.is_empty() {
                parts.push(json!({"type":"image","mimeType":img.mime,"data":data}));
            }
        }
    }
    if parts.is_empty() || !text.trim().is_empty() {
        parts.push(json!({"type":"text","text":text}));
    }
    Value::Array(parts)
}

pub(super) fn delta(msg: &Value) -> Option<&str> {
    match msg["method"].as_str()? {
        "session/update" if msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk" => {
            msg["params"]["update"]["content"]["text"].as_str()
        }
        _ => None,
    }
}

pub async fn run(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    child: &mut tokio::process::Child,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
) -> Result<RunOutcome> {
    let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let outcome = exchange_with_images(
        name, cwd, native, prompt, images, stop, approvals, on_sent, emit, pipes,
    )
    .await;
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    outcome
}

pub(super) async fn exchange_with_images(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    mut approvals: mpsc::Receiver<(String, String)>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<RunOutcome> {
    let mut on_sent = Some(on_sent);
    let (text, choice) = prompt;
    let mut lines = BufReader::new(output).lines();
    write(&mut input, initialize()).await?;
    let mut sent = false;
    let mut thought_seq: u64 = 0;
    let mut thought_open: Option<String> = None;
    let mut step_tool_ids: HashSet<String> = HashSet::new();
    let mut stopping = false;
    let mut stop = stop;
    let mut interrupted = false;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut pending: HashMap<String, approval::PendingApproval> = HashMap::new();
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
                    break Err(format!(
                        "[CREEL_ERR:CLI_DISCONNECTED:{name}] {name} disconnected. Check your CLI version and sign-in status."
                    ));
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
                if let Some(e) = msg["error"]["message"].as_str() {
                    if e.contains("already has an active writer") {
                        break Err("[CREEL_ERR:SESSION_IN_USE] This session is active in another window or process (read-only here). Start a new chat to continue.".into());
                    }
                    break Err(e.to_owned());
                }
                let result = &msg["result"];
                match msg["id"].as_u64() {
                    Some(1) => {
                        write(&mut input, session(cwd, native)).await?;
                    }
                    Some(2) => {
                        let id = result["sessionId"]
                            .as_str()
                            .ok_or("Missing native session ID")?;
                        *native = Some(id.to_owned());
                        tokio::select! {
                            _=&mut stop=>break Ok(RunOutcome::Stopped),
                            res=timeout(Duration::from_secs(20),models::apply(&mut input,&mut lines,id,choice))=>res.map_err(|_|"Configuration timed out")??,
                        }
                        let encoded_images;
                        let effective_images: &[PreparedImage] = if !images.is_empty() {
                            encoded_images = tokio::select! {
                                _ = &mut stop => break Ok(RunOutcome::Stopped),
                                res = encode_images_base64(images) => res?,
                            };
                            &encoded_images
                        } else {
                            images
                        };
                        let part = build_user_input_with_images(text, effective_images);
                        let req = json!({
                            "id":3,
                            "method":"session/prompt",
                            "params":{"sessionId":id,"prompt":part}
                        });
                        write(&mut input, req).await?;
                        sent = true;
                        if let Some(cb) = on_sent.take() {
                            cb(id);
                        }
                        emit(json!({"phase":"generating"}))?;
                    }
                    Some(3) => {
                        break match result["stopReason"].as_str() {
                            Some("end_turn") => Ok(RunOutcome::Completed),
                            Some("cancelled") => Ok(RunOutcome::Stopped),
                            _ => Err(format!("Generation ended · {}", result["stopReason"])),
                        }
                    }
                    _ if sent => {
                        let p = &msg["params"];
                        if p["sessionId"]
                            .as_str()
                            .is_some_and(|id| Some(id) != native.as_deref())
                        {
                            continue;
                        }
                        if method == "session/update" {
                            let su = p["update"]["sessionUpdate"].as_str().unwrap_or_default();
                            if su == "agent_thought_chunk" {
                                let text =
                                    p["update"]["content"]["text"].as_str().unwrap_or_default();
                                if !text.is_empty() {
                                    let tid = thought_open.get_or_insert_with(|| {
                                        thought_seq += 1;
                                        format!("thought:{thought_seq}")
                                    });
                                    emit(json!({
                                        "activity": {
                                            "id": tid,
                                            "kind": "reasoning",
                                            "status": "in_progress",
                                            "append": text,
                                        }
                                    }))?;
                                } else {
                                    emit(json!({"phase": "thinking"}))?;
                                }
                            } else {
                                if matches!(
                                    su,
                                    "tool_call" | "tool_call_update" | "agent_message_chunk"
                                ) {
                                    if let Some(tid) = thought_open.take() {
                                        emit(json!({
                                            "activity": {
                                                "id": tid,
                                                "kind": "reasoning",
                                                "status": "completed",
                                            }
                                        }))?;
                                    }
                                }
                                let is_step_tool_update =
                                    if matches!(su, "tool_call" | "tool_call_update") {
                                        let tcid = p["update"]["toolCallId"]
                                            .as_str()
                                            .filter(|s| !s.is_empty());
                                        if p["update"]["name"].as_str() == Some("update_steps") {
                                            if let Some(id) = tcid {
                                                step_tool_ids.insert(id.to_owned());
                                            }
                                            true
                                        } else {
                                            tcid.is_some_and(|id| step_tool_ids.contains(id))
                                        }
                                    } else {
                                        false
                                    };
                                if is_step_tool_update {
                                    if let Some(event) = activity(&msg) {
                                        if event.get("plan").is_some() {
                                            emit(event)?;
                                        }
                                    }
                                } else if let Some(event) = activity(&msg) {
                                    emit(event)?;
                                }
                            }
                            if p["update"]["sessionUpdate"] == "usage_update" {
                                if let Some(cu) =
                                    usage::parse_agy_context_usage(&p["update"], usage::now_ms())
                                {
                                    emit(json!({"contextUsage": cu}))?;
                                }
                            }
                        }
                        if let Some(s) = delta(&msg) {
                            emit(json!({"delta":s}))?;
                        }
                    }
                    _ => {}
                }
            }
            Tick::None => {}
        }
        if stopping && !interrupted {
            let cancel = json!({"method":"session/cancel","params":{"sessionId":native}});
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
    if let Some(tid) = thought_open.take() {
        let _ = emit(json!({
            "activity": {
                "id": tid,
                "kind": "reasoning",
                "status": "completed",
            }
        }));
    }
    for (aid, _) in pending.drain() {
        let _ = emit(json!({"approvalResolved":{"id":aid,"outcome":"expired","label":"Expired"}}));
    }
    outcome
}
