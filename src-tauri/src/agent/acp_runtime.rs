use super::{
    acp_pool,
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
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, Lines},
    sync::{mpsc, oneshot},
    time::timeout,
};

pub(crate) const MODEL_CONFIG_UNAVAILABLE_PREFIX: &str =
    "[CREEL_ERR:CLI_MODEL_CONFIG_UNAVAILABLE:";

pub(crate) fn model_config_unavailable(name: &str) -> String {
    format!(
        "{MODEL_CONFIG_UNAVAILABLE_PREFIX}{name}] {name} failed to load model configuration. Check your network or proxy settings and retry."
    )
}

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

pub(super) fn session_with_id(id: u64, cwd: &Path, old: Option<&str>) -> Value {
    let (method, mut params) = (
        if old.is_some() {
            "session/load"
        } else {
            "session/new"
        },
        json!({"cwd":cwd,"mcpServers":[]}),
    );
    if let Some(sid) = old {
        params["sessionId"] = json!(sid);
    }
    json!({"id":id,"method":method,"params":params})
}

#[cfg(test)]
pub(super) fn session(cwd: &Path, old: Option<&str>) -> Value {
    session_with_id(2, cwd, old)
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
    native: Option<&str>,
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

#[derive(Clone, Copy)]
enum ReqKind<'a> {
    Init,
    Session,
    Config(&'a str),
    Prompt,
}

trait AcpStreamIo {
    type Writer: AsyncWrite + Unpin;
    type Reader: AsyncBufRead + Unpin;
    fn io_mut(&mut self) -> (&mut Self::Writer, &mut Lines<Self::Reader>);
    fn next_id(&mut self) -> u64;
    fn advance_id_to(&mut self, next: u64);
}

impl AcpStreamIo for acp_pool::AcpWorker {
    type Writer = tokio::process::ChildStdin;
    type Reader = BufReader<tokio::process::ChildStdout>;
    fn io_mut(&mut self) -> (&mut Self::Writer, &mut Lines<Self::Reader>) {
        (&mut self.input, &mut self.lines)
    }
    fn next_id(&mut self) -> u64 {
        acp_pool::AcpWorker::next_id(self)
    }
    fn advance_id_to(&mut self, next: u64) {
        acp_pool::AcpWorker::advance_id_to(self, next);
    }
}

async fn run_pooled_retry<W, Acq, AcqFut, Rel>(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    require_model_config: bool,
    mut stop: oneshot::Receiver<()>,
    mut approvals: mpsc::Receiver<(String, String)>,
    on_sent: impl FnOnce(&str),
    mut emit: impl Fn(Value) -> Result<()>,
    mut acquire: Acq,
    mut release: Rel,
) -> Result<RunOutcome>
where
    W: AcpStreamIo,
    Acq: FnMut(usize) -> AcqFut,
    AcqFut: Future<Output = Result<(W, bool)>>,
    Rel: FnMut(W, Option<String>),
{
    let mut on_sent = Some(on_sent);
    for attempt in 0..2 {
        if matches!(stop.try_recv(), Ok(())) {
            return Ok(RunOutcome::Stopped);
        }
        let (mut worker, from_pool) = tokio::select! {
            res = &mut stop => {
                if res.is_ok() {
                    return Ok(RunOutcome::Stopped);
                }
                acquire(attempt).await?
            }
            res = acquire(attempt) => res?,
        };
        let mut seq = worker.next_id();
        let mut alloc_id = |_kind: ReqKind<'_>| {
            let id = seq;
            seq += 1;
            id
        };
        let mut sent = false;
        let mut committed_session: Option<String> = None;
        let mut handle_sent = Some(|sid: &str| {
            committed_session = Some(sid.to_owned());
            if let Some(cb) = on_sent.take() {
                cb(sid);
            }
        });
        let outcome = {
            let (input, lines) = worker.io_mut();
            exchange_stream(
                name,
                cwd,
                native,
                prompt,
                images,
                true,
                require_model_config,
                &mut alloc_id,
                &mut stop,
                &mut approvals,
                &mut handle_sent,
                &mut emit,
                &mut sent,
                input,
                lines,
            )
            .await
        };
        worker.advance_id_to(seq);
        match outcome {
            Ok(RunOutcome::Completed) => {
                let sid = committed_session.or_else(|| native.map(str::to_owned));
                release(worker, sid);
                return Ok(RunOutcome::Completed);
            }
            Ok(RunOutcome::Stopped) => {
                drop(worker);
                return Ok(RunOutcome::Stopped);
            }
            Err(err) => {
                drop(worker);
                if !sent && matches!(stop.try_recv(), Ok(())) {
                    return Ok(RunOutcome::Stopped);
                }
                let retryable = attempt == 0
                    && !sent
                    && (from_pool || err.starts_with(MODEL_CONFIG_UNAVAILABLE_PREFIX));
                if retryable {
                    continue;
                }
                return Err(err);
            }
        }
    }
    Err(model_config_unavailable(name))
}

pub(crate) async fn run_agy_pooled(
    cwd: &Path,
    app_data_dir: Option<&str>,
    skip_permissions: bool,
    manual_path: Option<&str>,
    native: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
) -> Result<RunOutcome> {
    let key = acp_pool::AgyPoolKey::for_agy(app_data_dir, skip_permissions, manual_path);
    run_pooled_retry(
        "agy",
        cwd,
        native,
        prompt,
        images,
        true,
        stop,
        approvals,
        on_sent,
        emit,
        |attempt| {
            let key = key.clone();
            async move {
                if attempt == 0 {
                    acp_pool::acquire_agy(cwd, app_data_dir, skip_permissions, manual_path).await
                } else {
                    acp_pool::acquire_fresh_agy(cwd, key)
                        .await
                        .map(|w| (w, false))
                }
            }
        },
        acp_pool::release_agy_after_close,
    )
    .await
}

pub(super) async fn exchange_with_images(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    mut stop: oneshot::Receiver<()>,
    mut approvals: mpsc::Receiver<(String, String)>,
    on_sent: impl FnOnce(&str),
    mut emit: impl Fn(Value) -> Result<()>,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<RunOutcome> {
    let mut on_sent = Some(on_sent);
    let mut lines = BufReader::new(output).lines();
    let mut sent = false;
    let mut legacy_ids = |kind: ReqKind<'_>| match kind {
        ReqKind::Init => 1,
        ReqKind::Session => 2,
        ReqKind::Prompt => 3,
        ReqKind::Config("model") => 5,
        ReqKind::Config("thought_level") => 6,
        ReqKind::Config(_) => 7,
    };
    exchange_stream(
        name,
        cwd,
        native,
        prompt,
        images,
        false,
        false,
        &mut legacy_ids,
        &mut stop,
        &mut approvals,
        &mut on_sent,
        &mut emit,
        &mut sent,
        &mut input,
        &mut lines,
    )
    .await
}

#[cfg(test)]
struct TestStreamIo<W, R> {
    input: W,
    lines: Lines<R>,
    next_id: u64,
}

#[cfg(test)]
impl<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin> AcpStreamIo for TestStreamIo<W, R> {
    type Writer = W;
    type Reader = R;
    fn io_mut(&mut self) -> (&mut Self::Writer, &mut Lines<Self::Reader>) {
        (&mut self.input, &mut self.lines)
    }
    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    fn advance_id_to(&mut self, next: u64) {
        if next > self.next_id {
            self.next_id = next;
        }
    }
}

#[cfg(test)]
pub(super) async fn exchange_reused_for_test(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    prompt: (&str, &Value),
    start_id: u64,
    mut emit: impl Fn(Value) -> Result<()>,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> (Result<RunOutcome>, bool, u64) {
    let mut seq = start_id;
    let mut alloc_id = |_kind: ReqKind<'_>| {
        let id = seq;
        seq += 1;
        id
    };
    let (_tx, mut stop) = oneshot::channel();
    let (_atx, mut approvals) = mpsc::channel(4);
    let mut committed: Option<String> = None;
    let mut on_sent = Some(|id: &str| {
        committed = Some(id.to_owned());
    });
    let mut lines = BufReader::new(output).lines();
    let mut sent = false;
    let outcome = exchange_stream(
        name,
        cwd,
        native.as_deref(),
        prompt,
        &[],
        true,
        true,
        &mut alloc_id,
        &mut stop,
        &mut approvals,
        &mut on_sent,
        &mut emit,
        &mut sent,
        &mut input,
        &mut lines,
    )
    .await;
    if let Some(id) = committed {
        *native = Some(id);
    }
    (outcome, sent, seq)
}

#[cfg(test)]
pub(super) async fn run_pooled_retry_for_test<W, R, Acq, AcqFut>(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    prompt: (&str, &Value),
    stop: oneshot::Receiver<()>,
    emit: impl Fn(Value) -> Result<()>,
    mut acquire: Acq,
) -> (Result<RunOutcome>, Option<String>, Vec<(u64, Option<String>)>)
where
    W: AsyncWrite + Unpin,
    R: AsyncBufRead + Unpin,
    Acq: FnMut(usize) -> AcqFut,
    AcqFut: Future<Output = Result<(W, R, u64, bool)>>,
{
    let (_atx, approvals) = mpsc::channel(4);
    let mut committed: Option<String> = None;
    let mut released = Vec::new();
    let res = run_pooled_retry(
        name,
        cwd,
        native,
        prompt,
        &[],
        true,
        stop,
        approvals,
        |sid| {
            committed = Some(sid.to_owned());
        },
        emit,
        |attempt| {
            let fut = acquire(attempt);
            async move {
                let (input, reader, next_id, from_pool) = fut.await?;
                Ok((
                    TestStreamIo {
                        input,
                        lines: reader.lines(),
                        next_id,
                    },
                    from_pool,
                ))
            }
        },
        |worker, sid| {
            released.push((worker.next_id, sid));
        },
    )
    .await;
    (res, committed, released)
}

async fn exchange_stream<F, E>(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    already_initialized: bool,
    require_model_config: bool,
    next_id: &mut impl FnMut(ReqKind<'_>) -> u64,
    stop: &mut oneshot::Receiver<()>,
    approvals: &mut mpsc::Receiver<(String, String)>,
    on_sent: &mut Option<F>,
    emit: &mut E,
    sent: &mut bool,
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
) -> Result<RunOutcome>
where
    F: FnOnce(&str),
    E: Fn(Value) -> Result<()>,
{
    let (text, choice) = prompt;
    let mut init_req_id: Option<u64> = None;
    let mut session_req_id: Option<u64> = None;
    let mut prompt_req_id: Option<u64> = None;
    if already_initialized {
        let sid_req = next_id(ReqKind::Session);
        session_req_id = Some(sid_req);
        write(input, session_with_id(sid_req, cwd, native)).await?;
    } else {
        let id = next_id(ReqKind::Init);
        init_req_id = Some(id);
        let mut req = initialize();
        req["id"] = json!(id);
        write(input, req).await?;
    }
    let mut active_session: Option<String> = native.map(str::to_owned);
    let mut thought_seq: u64 = 0;
    let mut thought_open: Option<String> = None;
    let mut reviewers = super::agy_subagents::Tracker::default();
    let mut step_tool_ids: HashSet<String> = HashSet::new();
    let mut stopping = false;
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
            _=&mut *stop,if !stopping=>{
                stopping=true;
                if !*sent{break Ok(RunOutcome::Stopped)}
                for (aid, entry) in pending.drain() {
                    let _ = timeout(Duration::from_secs(2), write(input, entry.build_cancel())).await;
                    let _ = emit(json!({"approvalResolved":{"id":aid,"outcome":"cancelled","label":"Cancelled"}}));
                }
                deadline=tokio::time::Instant::now()+Duration::from_secs(12);
                Tick::None
            }
            _=tokio::time::sleep_until(deadline),if !*sent||stopping=>{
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
                        write(input, reply).await?;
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
                    if *sent && !stopping {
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
                    write(input, deny(&msg)).await?;
                    if *sent {
                        emit(json!({"activity":{"kind":"approval_denied","label":"Permission request denied","detail":method}}))?;
                    }
                    continue;
                }
                let msg_id = msg["id"].as_u64();
                let matches_pending_id = msg_id.is_some()
                    && (msg_id == init_req_id
                        || msg_id == session_req_id
                        || msg_id == prompt_req_id);
                if let Some(e) = msg["error"]["message"].as_str() {
                    if msg_id.is_some() && !matches_pending_id {
                        continue;
                    }
                    if e.contains("already has an active writer") {
                        break Err("[CREEL_ERR:SESSION_IN_USE] This session is active in another window or process (read-only here). Start a new chat to continue.".into());
                    }
                    break Err(e.to_owned());
                }
                let result = &msg["result"];
                if msg_id.is_some() && msg_id == init_req_id {
                    init_req_id = None;
                    let sid_req = next_id(ReqKind::Session);
                    session_req_id = Some(sid_req);
                    write(input, session_with_id(sid_req, cwd, native)).await?;
                } else if msg_id.is_some() && msg_id == session_req_id {
                    session_req_id = None;
                    let id = result["sessionId"]
                        .as_str()
                        .ok_or("Missing native session ID")?;
                    let session_has_model_config = models::has_model_config(result);
                    if require_model_config && !session_has_model_config {
                        break Err(model_config_unavailable(name));
                    }
                    let mut alloc_config_id = |key: &str| next_id(ReqKind::Config(key));
                    let apply_res = tokio::select! {
                        _=&mut *stop=>break Ok(RunOutcome::Stopped),
                        res=timeout(Duration::from_secs(20),models::apply_with_ids(input,lines,id,choice,&mut alloc_config_id))=>res.map_err(|_|"Configuration timed out".to_owned()),
                    };
                    match apply_res {
                        Ok(Ok(())) => {}
                        Ok(Err(models::ApplyError::Rpc(err))) => {
                            if !session_has_model_config {
                                break Err(model_config_unavailable(name));
                            }
                            break Err(err);
                        }
                        Ok(Err(models::ApplyError::Other(err))) => break Err(err),
                        Err(timeout_err) => break Err(timeout_err),
                    }
                    let encoded_images;
                    let effective_images: &[PreparedImage] = if !images.is_empty() {
                        encoded_images = tokio::select! {
                            _ = &mut *stop => break Ok(RunOutcome::Stopped),
                            res = encode_images_base64(images) => res?,
                        };
                        &encoded_images
                    } else {
                        images
                    };
                    let part = build_user_input_with_images(text, effective_images);
                    let pid = next_id(ReqKind::Prompt);
                    prompt_req_id = Some(pid);
                    let req = json!({
                        "id":pid,
                        "method":"session/prompt",
                        "params":{"sessionId":id,"prompt":part}
                    });
                    write(input, req).await?;
                    *sent = true;
                    active_session = Some(id.to_owned());
                    if let Some(cb) = on_sent.take() {
                        cb(id);
                    }
                    emit(json!({"phase":"generating"}))?;
                } else if msg_id.is_some() && msg_id == prompt_req_id {
                    if let Some(sid) = active_session.as_deref() {
                        for update in reviewers.refresh(sid).await {
                            emit(update)?;
                        }
                    }
                    break match result["stopReason"].as_str() {
                        Some("end_turn") => Ok(RunOutcome::Completed),
                        Some("cancelled") => Ok(RunOutcome::Stopped),
                        _ => Err(format!("Generation ended · {}", result["stopReason"])),
                    };
                } else if *sent && msg_id.is_none() {
                    let p = &msg["params"];
                    if p["sessionId"]
                        .as_str()
                        .is_some_and(|id| Some(id) != active_session.as_deref())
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
                                if name == "agy" && matches!(su, "tool_call" | "tool_call_update") {
                                    if let Some(sid) = active_session.as_deref() {
                                        for update in reviewers.update(sid, &p["update"]).await {
                                            emit(update)?;
                                        }
                                    }
                                }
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
            }
            Tick::None => {}
        }
        if stopping && !interrupted {
            let cancel = json!({"method":"session/cancel","params":{"sessionId":active_session}});
            match timeout(Duration::from_secs(3), write(input, cancel)).await {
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
