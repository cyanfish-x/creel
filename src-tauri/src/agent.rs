use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env as std_env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliSource {
    Auto,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCli {
    pub path: PathBuf,
    pub source: CliSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    InvalidPath {
        path: Option<String>,
        message: String,
    },
    NotFound {
        message: String,
    },
}

impl ResolveError {
    pub fn message(&self) -> &str {
        match self {
            ResolveError::InvalidPath { message, .. } | ResolveError::NotFound { message } => {
                message
            }
        }
    }
}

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
fn codex_npm_vendor_path(base: &Path) -> PathBuf {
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
        let candidate = entry.path().join(format!("codex{}", std_env::consts::EXE_SUFFIX));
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

fn is_windows_script_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "cmd" | "bat" | "ps1")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Stopped,
}

/// 校验用户手动选择的可执行文件；在 Windows 上尝试将 npm `codex.cmd` 映射为真实 vendor `codex.exe`。
pub fn resolve_manual_selection(name: &str, selected: &Path) -> Result<PathBuf> {
    if !matches!(name, "codex" | "agy") {
        return Err("Unknown agent".into());
    }
    if !selected.is_file() {
        return Err(format!(
            "[CREEL_ERR:CLI_MANUAL_PATH_INVALID] Selected file does not exist or is unavailable: {}",
            selected.display()
        ));
    }
    if let Some(ext) = selected.extension().and_then(OsStr::to_str) {
        if is_windows_script_ext(ext) {
            if name == "codex" && ext.eq_ignore_ascii_case("cmd") {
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
    name: &str,
    manual_path: Option<&str>,
    path_var: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    if let Some(raw) = manual_path.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = Path::new(raw);
        return resolve_manual_selection(name, candidate)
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
    if name == "agy" {
        if let Some(root) = local_app_data {
            dirs.push(PathBuf::from(root).join("agy").join("bin"));
        }
    }
    for dir in dirs {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if name == "codex" {
            let npm = codex_npm_vendor_path(&dir);
            if npm.is_file() {
                return Ok(ResolvedCli {
                    path: npm,
                    source: CliSource::Auto,
                });
            }
        }
        let path = dir.join(format!("{name}{}", std_env::consts::EXE_SUFFIX));
        if path.is_file() {
            return Ok(ResolvedCli {
                path,
                source: CliSource::Auto,
            });
        }
    }
    #[cfg(any(windows, test))]
    if name == "codex" {
        if let Some(root) = local_app_data {
            if let Some(desktop) = codex_desktop_executable(Path::new(root)) {
                return Ok(ResolvedCli {
                    path: desktop,
                    source: CliSource::Auto,
                });
            }
        }
    }
    Err(ResolveError::NotFound {
        message: format!(
            "[CREEL_ERR:CLI_NOT_FOUND:{name}] {name} CLI not found. Check your CLI installation path."
        ),
    })
}

#[cfg(any(windows, test))]
pub(crate) fn join_path_segments(segments: impl IntoIterator<Item = String>) -> Option<String> {
    let parts: Vec<String> = segments
        .into_iter()
        .map(|s| s.trim().trim_matches(';').to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(";"))
}

#[cfg(windows)]
fn read_windows_registry_path() -> Option<std::ffi::OsString> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    // 通过 .NET Environment API 以 UTF-8 读取并自动展开 %VAR%，避免 reg query 在非 UTF-8 OEM
    // 代码页下损坏含中文的用户名路径，且 User/Machine 互不阻塞。
    let script = concat!(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); ",
        "@([Environment]::GetEnvironmentVariable('Path', 'User'), ",
        "[Environment]::GetEnvironmentVariable('Path', 'Machine')) | ",
        "Where-Object { $_ } | ForEach-Object { $_ }"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    join_path_segments(text.lines().map(str::to_owned)).map(std::ffi::OsString::from)
}

pub fn resolve_executable(
    name: &str,
    manual_path: Option<&str>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    let path_var = std_env::var_os("PATH");
    let local_app_data = std_env::var_os("LOCALAPPDATA");
    let res = resolve_executable_with(
        name,
        manual_path,
        path_var.as_deref(),
        local_app_data.as_deref(),
    );
    #[cfg(windows)]
    if matches!(res, Err(ResolveError::NotFound { .. })) {
        if let Some(reg_path) = read_windows_registry_path() {
            return resolve_executable_with(
                name,
                manual_path,
                Some(reg_path.as_os_str()),
                local_app_data.as_deref(),
            );
        }
    }
    res
}

fn executable(name: &str, manual_path: Option<&str>) -> Result<PathBuf> {
    resolve_executable(name, manual_path)
        .map(|r| r.path)
        .map_err(|e| e.message().to_owned())
}

async fn write(stdin: &mut (impl AsyncWrite + Unpin), mut msg: Value) -> Result<()> {
    msg["jsonrpc"] = json!("2.0");
    let mut bytes = msg.to_string().into_bytes();
    bytes.push(b'\n');
    stdin.write_all(&bytes).await.map_err(|e| e.to_string())
}

fn session(agy: bool, cwd: &Path, old: &Option<String>, mode: Option<&str>) -> Value {
    let (method, mut params) = if agy {
        (
            if old.is_some() {
                "session/load"
            } else {
                "session/new"
            },
            json!({"cwd":cwd,"mcpServers":[]}),
        )
    } else {
        let (sandbox, approval_policy, reviewer) = approval::codex_mode_params(mode);
        (
            if old.is_some() {
                "thread/resume"
            } else {
                "thread/start"
            },
            json!({"cwd":cwd,"sandbox":sandbox,"approvalPolicy":approval_policy,"approvalsReviewer":reviewer}),
        )
    };
    if let Some(id) = old {
        params[if agy { "sessionId" } else { "threadId" }] = json!(id);
    }
    json!({"id":2,"method":method,"params":params})
}

mod activity;
mod approval;
mod diff;
pub mod env;
mod history;
mod history_cache;
mod models;
mod skills;
pub mod usage;
use activity::{parse_activity as activity, subagent_stream_event};
use approval::deny;
pub use history::{cache_agy_texts, list, load, search_agy_cache, search_codex};
pub use history_cache::HistoryCache;
pub use models::ModelCache;
pub use usage::UsageCache;

fn initialize(agy: bool) -> Value {
    let info = json!({"name":"creel","version":env!("CARGO_PKG_VERSION")});
    let init = if agy {
        json!({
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
        })
    } else {
        json!({"clientInfo":info})
    };
    json!({"id":1,"method":"initialize","params":init})
}

pub const AGY_CLI_DIR: &str = "antigravity-cli";
pub const AGY_APP_DIR: &str = "antigravity";

pub fn agy_dir_for_source(source: Option<&str>) -> Option<&'static str> {
    match source.map(str::trim) {
        Some("agy_desktop") | Some("agy_app") | Some(AGY_APP_DIR) => Some(AGY_APP_DIR),
        Some("agy_cli") | Some(AGY_CLI_DIR) => Some(AGY_CLI_DIR),
        _ => None,
    }
}

fn spawn_args<'a>(
    agy: bool,
    app_data_dir: Option<&'a str>,
    skip_permissions: bool,
) -> Vec<&'a str> {
    if agy {
        let mut args = vec!["acp"];
        if let Some(dir) = app_data_dir {
            args.push("--app-data-dir");
            args.push(dir);
        }
        if skip_permissions {
            args.push("--dangerously-skip-permissions");
        }
        args
    } else {
        vec!["app-server", "--stdio"]
    }
}

fn find_command_in_path(trimmed: &str, path_var: &OsStr) -> Option<PathBuf> {
    for dir in std_env::split_paths(path_var) {
        let candidate = dir.join(trimmed);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        if !trimmed.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = dir.join(format!("{trimmed}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

pub(crate) fn resolve_custom_command(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = PathBuf::from(trimmed);
    if direct.is_file() {
        return Some(direct);
    }
    if direct.is_absolute() {
        return None;
    }
    if let Some(path_var) = std_env::var_os("PATH") {
        if let Some(found) = find_command_in_path(trimmed, &path_var) {
            return Some(found);
        }
    }
    #[cfg(windows)]
    if let Some(reg_path) = read_windows_registry_path() {
        if let Some(found) = find_command_in_path(trimmed, &reg_path) {
            return Some(found);
        }
    }
    None
}

fn spawn(
    name: &str,
    cwd: &Path,
    app_data_dir: Option<&str>,
    skip_permissions: bool,
    manual_path: Option<&str>,
) -> Result<tokio::process::Child> {
    if let Some(launch) = crate::adapters::registry()
        .get(name)
        .and_then(|a| a.custom_launch())
    {
        let exe = resolve_custom_command(&launch.command).ok_or_else(|| {
            format!(
                "[CREEL_ERR:CLI_NOT_FOUND:{name}] Custom ACP executable not found: {}",
                launch.command
            )
        })?;
        let mut cmd = Command::new(exe);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        crate::config::apply_proxy_env(
            &mut cmd,
            crate::config::current_effective_proxy().as_deref(),
        );
        for (k, v) in &launch.env {
            cmd.env(k, v);
        }
        let child = cmd
            .args(&launch.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(child);
    }
    let agy = match name {
        "agy" => true,
        "codex" => false,
        _ => return Err("Unknown agent".into()),
    };
    let mut cmd = Command::new(executable(name, manual_path)?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    crate::config::apply_proxy_env(
        &mut cmd,
        crate::config::current_effective_proxy().as_deref(),
    );
    let child = cmd
        .args(spawn_args(agy, app_data_dir, skip_permissions))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(child)
}

fn delta(msg: &Value) -> Option<&str> {
    match msg["method"].as_str()? {
        "item/agentMessage/delta" => msg["params"]["delta"].as_str(),
        "session/update" if msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk" => {
            msg["params"]["update"]["content"]["text"].as_str()
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedImage {
    pub path: String,
    pub mime: String,
    pub base64: Option<String>,
}

pub struct Steer {
    pub turn_id: String,
    pub text: String,
    pub ack: oneshot::Sender<Result<()>>,
}

pub async fn run(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    app_data_dir: Option<&str>,
    manual_path: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    steering: mpsc::Receiver<Steer>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
) -> Result<RunOutcome> {
    let skip_permissions = name == "agy" && approval::agy_skip_permissions(prompt.1["mode"].as_str());
    let mut child = spawn(name, cwd, app_data_dir, skip_permissions, manual_path)?;
    let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let outcome = exchange_with_images(
        name, cwd, native, prompt, images, stop, approvals, steering, on_sent, emit, pipes,
    )
    .await;
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    outcome
}

#[cfg(test)]
fn build_user_input(agy: bool, text: &str, choice: &Value) -> Value {
    build_user_input_with_images(agy, text, choice, &[])
}

fn build_user_input_with_images(
    agy: bool,
    text: &str,
    choice: &Value,
    images: &[PreparedImage],
) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    if agy {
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
        return Value::Array(parts);
    }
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

async fn encode_images_for_agy(images: &[PreparedImage]) -> Result<Vec<PreparedImage>> {
    let owned = images.to_vec();
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::with_capacity(owned.len());
        for mut img in owned {
            if img.base64.is_none() {
                let bytes = std::fs::read(&img.path)
                    .map_err(|e| format!("Failed to read image attachment: {e}"))?;
                img.base64 = Some(crate::fs::encode_base64(&bytes));
            }
            out.push(img);
        }
        Ok(out)
    })
    .await
    .map_err(|e| format!("Image encoding task failed: {e}"))?
}

#[cfg(test)]
async fn exchange(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    prompt: (&str, &Value),
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    emit: impl Fn(Value) -> Result<()>,
    pipes: (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<RunOutcome> {
    exchange_with_images(name, cwd, native, prompt, &[], stop, approvals, mpsc::channel(1).1, |_| {}, emit, pipes)
        .await
}

async fn exchange_with_images(
    name: &str,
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
    let agy = name != "codex";
    let mut lines = BufReader::new(output).lines();
    write(&mut input, initialize(agy)).await?;
    let mut sent = false;
    let mut steer_pending: Option<Steer> = None;
    let mut steer_closed = false;
    let mut turn = None;
    let mut agy_thought_seq: u64 = 0;
    let mut agy_thought_open: Option<String> = None;
    let mut agy_step_tool_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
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
                    let _ = write(&mut input, entry.build_cancel()).await;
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
            request = steering.recv(), if !agy && !stopping && !steer_closed && steer_pending.is_none() => {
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
                    "input":build_user_input_with_images(false, &req.text, &Value::Null, &[])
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
                    if let Some((reply, outcome, selected_kind, label)) = entry.build_reply(&option_id) {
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
                let msg: Value = serde_json::from_str(&line).map_err(|_| "CLI returned invalid JSON")?;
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
                            Err(msg["error"]["message"].as_str().unwrap_or("Steer rejected").to_owned())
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
                        if !agy {
                            write(&mut input, json!({"method":"initialized"})).await?;
                        }
                        write(&mut input, session(agy, cwd, native, choice["mode"].as_str())).await?;
                    }
                    Some(2) => {
                        let id = if agy {
                            &result["sessionId"]
                        } else {
                            &result["thread"]["id"]
                        };
                        let id = id.as_str().ok_or("Missing native session ID")?;
                        *native = Some(id.to_owned());
                        if agy {
                            tokio::select! {
                                _=&mut stop=>break Ok(RunOutcome::Stopped),
                                res=timeout(Duration::from_secs(20),models::apply(&mut input,&mut lines,id,choice))=>res.map_err(|_|"Configuration timed out")??,
                            }
                        }
                        let encoded_images;
                        let effective_images: &[PreparedImage] = if agy && !images.is_empty() {
                            encoded_images = tokio::select! {
                                _ = &mut stop => break Ok(RunOutcome::Stopped),
                                res = encode_images_for_agy(images) => res?,
                            };
                            &encoded_images
                        } else {
                            images
                        };
                        let part = build_user_input_with_images(agy, text, choice, effective_images);
                        let mut req = if agy {
                            json!({"id":3,"method":"session/prompt","params":{"sessionId":id,"prompt":part}})
                        } else {
                            json!({"id":3,"method":"turn/start","params":{"threadId":id,"input":part}})
                        };
                        if !agy {
                            for field in ["model", "effort"] {
                                if let Some(value) = choice[field].as_str() {
                                    req["params"][field] = json!(value);
                                }
                            }
                        }
                        write(&mut input, req).await?;
                        sent = true;
                        if let Some(cb) = on_sent.take() {
                            cb(id);
                        }
                        emit(json!({"phase":"generating"}))?;
                    }
                    Some(3) if agy => {
                        break match result["stopReason"].as_str() {
                            Some("end_turn") => Ok(RunOutcome::Completed),
                            Some("cancelled") => Ok(RunOutcome::Stopped),
                            _ => Err(format!("Generation ended · {}", result["stopReason"])),
                        }
                    }
                    _ if sent => {
                        let p = &msg["params"];
                        if let Some(incoming_thread) = p["threadId"].as_str() {
                            if Some(incoming_thread) != native.as_deref() {
                                if !agy {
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
                                }
                                continue;
                            }
                        } else if p["sessionId"]
                            .as_str()
                            .is_some_and(|id| Some(id) != native.as_deref())
                        {
                            continue;
                        }
                        if method == "serverRequest/resolved" {
                            let rid = &p["requestId"];
                            let expired: Vec<String> = pending
                                .iter()
                                .filter(|(_, entry)| approval::matches_request_id(&entry.request_id, rid))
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
                        if !agy
                            && matches!(method, "item/started" | "item/completed")
                            && p["item"]["type"].as_str() == Some("subAgentActivity")
                        {
                            if let Some(tid) = p["item"]["agentThreadId"].as_str().filter(|s| !s.is_empty()) {
                                let path = p["item"]["agentPath"].as_str().unwrap_or_default().to_owned();
                                subagents.entry(tid.to_owned()).or_insert(path);
                                if p["item"]["kind"].as_str() == Some("started") {
                                    subagent_msgs.remove(tid);
                                }
                            }
                        }
                        if agy && method == "session/update" {
                            let su = p["update"]["sessionUpdate"].as_str().unwrap_or_default();
                            if su == "agent_thought_chunk" {
                                let text = p["update"]["content"]["text"].as_str().unwrap_or_default();
                                if !text.is_empty() {
                                    let tid = agy_thought_open.get_or_insert_with(|| {
                                        agy_thought_seq += 1;
                                        format!("thought:{agy_thought_seq}")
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
                                    if let Some(tid) = agy_thought_open.take() {
                                        emit(json!({
                                            "activity": {
                                                "id": tid,
                                                "kind": "reasoning",
                                                "status": "completed",
                                            }
                                        }))?;
                                    }
                                }
                                let is_step_tool_update = if matches!(su, "tool_call" | "tool_call_update") {
                                    let tcid = p["update"]["toolCallId"].as_str().filter(|s| !s.is_empty());
                                    if p["update"]["name"].as_str() == Some("update_steps") {
                                        if let Some(id) = tcid {
                                            agy_step_tool_ids.insert(id.to_owned());
                                        }
                                        true
                                    } else {
                                        tcid.is_some_and(|id| agy_step_tool_ids.contains(id))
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
                        } else if let Some(event) = activity(&msg) {
                            emit(event)?;
                        }
                        if method == "thread/tokenUsage/updated" {
                            if let Some(cu) = usage::parse_codex_context_usage(&msg, usage::now_ms()) {
                                emit(json!({"contextUsage": cu}))?;
                            }
                        } else if method == "context/compacted" {
                            emit(json!({"contextCompacted": true}))?;
                        } else if method == "account/rateLimits/updated" {
                            let snap = usage::parse_codex_rate_limits(p, usage::now_ms());
                            if !snap["groups"].as_array().is_none_or(|g| g.is_empty()) {
                                emit(json!({"rateLimits": snap}))?;
                            }
                        } else if method == "session/update"
                            && p["update"]["sessionUpdate"] == "usage_update"
                        {
                            if let Some(cu) =
                                usage::parse_agy_context_usage(&p["update"], usage::now_ms())
                            {
                                emit(json!({"contextUsage": cu}))?;
                            }
                        }
                        if let Some(s) = delta(&msg) {
                            let mut e = json!({"delta":s});
                            if !agy {
                                e["messageId"] = p["itemId"].clone();
                            }
                            emit(e)?;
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
        if stopping && !interrupted && (agy || turn.is_some()) {
            let cancel = if agy {
                json!({"method":"session/cancel","params":{"sessionId":native}})
            } else {
                json!({"id":4,"method":"turn/interrupt","params":{"threadId":native,"turnId":turn}})
            };
            write(&mut input, cancel).await?;
            interrupted = true;
        }
    };
    if let Some(tid) = agy_thought_open.take() {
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

#[cfg(test)]
mod tests;
