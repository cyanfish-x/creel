use super::{resolve_executable, CliSource, ResolveError};
use crate::config::LocalConfigStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(3 * 60);
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub fn can_self_update(agent: &str) -> bool {
    agent == "agy"
}

pub fn can_install_in_app(agent: &str) -> bool {
    cfg!(windows) && matches!(agent, "codex" | "agy")
}

pub fn install_script(agent: &str) -> Option<&'static str> {
    match agent {
        "codex" => Some("irm https://chatgpt.com/codex/install.ps1 | iex"),
        "agy" => Some("irm https://antigravity.google/cli/install.ps1 | iex"),
        _ => None,
    }
}

fn install_command_spec(
    agent: &str,
    proxy_url: Option<&str>,
) -> Result<(std::path::PathBuf, Vec<String>), String> {
    #[cfg(windows)]
    {
        let script = install_script(agent)
            .ok_or_else(|| "Unknown agent".to_owned())?;
        let command = if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
            let lower = proxy.to_ascii_lowercase();
            if lower.starts_with("socks5://") || lower.starts_with("socks5h://") {
                return Err(
                    "PowerShell installer does not support SOCKS5 proxies; please configure an HTTP proxy URL (e.g. http://127.0.0.1:7890)."
                        .into(),
                );
            }
            let escaped = proxy.replace('\'', "''");
            format!(
                "$env:HTTP_PROXY='{escaped}'; $env:HTTPS_PROXY='{escaped}'; $env:ALL_PROXY='{escaped}'; [Net.WebRequest]::DefaultWebProxy = New-Object Net.WebProxy('{escaped}'); {script}"
            )
        } else {
            script.to_owned()
        };
        Ok((
            std::path::PathBuf::from("powershell.exe"),
            vec![
                "-NoProfile".into(),
                "-ExecutionPolicy".into(),
                "ByPass".into(),
                "-Command".into(),
                command,
            ],
        ))
    }
    #[cfg(not(windows))]
    {
        let _ = (agent, proxy_url);
        Err("In-app CLI installation is currently supported on Windows only".into())
    }
}

pub fn is_unsupported_login_subcommand(agent: &str, stdout: &str, stderr: &str) -> bool {
    if agent != "agy" {
        return false;
    }
    let lower = format!("{stdout}\n{stderr}").to_lowercase();
    lower.contains("unexpected argument \"login\"")
        || lower.contains("unexpected argument 'login'")
        || lower.contains("unknown command \"login\"")
        || lower.contains("unknown command 'login'")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliEnvStatus {
    pub agent: String,
    pub status: String,
    pub source: CliSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub can_update: bool,
    pub checked_at: i64,
}

fn compact_text(text: &str, max_chars: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

/// 按字符数截断单行日志并保留原有缩进空白（不压缩连续空格）。
fn truncate_line(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

/// 剥离终端 ANSI 转义序列（CSI / OSC）与不可见控制字符，避免原始转义码进入卡片日志。
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(n) = chars.next() {
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OutputLine {
    stream: OutputStream,
    text: String,
    replace_prev: bool,
}

async fn read_progress_lines<R: AsyncRead + Unpin>(
    mut reader: R,
    stream: OutputStream,
    tx: mpsc::Sender<OutputLine>,
) {
    let mut chunk = [0u8; 1024];
    let mut buf: Vec<u8> = Vec::new();
    let mut prev_was_bare_cr = false;
    let mut just_ended_with_cr = false;

    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                for &b in &chunk[..n] {
                    if b == b'\r' {
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        let replace = prev_was_bare_cr;
                        prev_was_bare_cr = true;
                        just_ended_with_cr = true;
                        if tx
                            .send(OutputLine {
                                stream,
                                text,
                                replace_prev: replace,
                            })
                            .await
                            .is_err()
                        {
                            return;
                        }
                    } else if b == b'\n' {
                        if just_ended_with_cr {
                            prev_was_bare_cr = false;
                            just_ended_with_cr = false;
                            continue;
                        }
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        let replace = prev_was_bare_cr;
                        prev_was_bare_cr = false;
                        just_ended_with_cr = false;
                        if tx
                            .send(OutputLine {
                                stream,
                                text,
                                replace_prev: replace,
                            })
                            .await
                            .is_err()
                        {
                            return;
                        }
                    } else {
                        just_ended_with_cr = false;
                        if buf.len() < 8192 {
                            buf.push(b);
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }

    if !buf.is_empty() {
        let text = String::from_utf8_lossy(&buf).into_owned();
        let _ = tx
            .send(OutputLine {
                stream,
                text,
                replace_prev: prev_was_bare_cr,
            })
            .await;
    }
}

/// 脱敏输出中的邮箱地址，避免完整邮箱进入日志、UI 摘要或缓存。
pub fn redact_sensitive(text: &str) -> String {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let stripped = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.' | ';' | ':'));
        let is_email = stripped.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !domain.contains('@')
                && !stripped.starts_with("http://")
                && !stripped.starts_with("https://")
        });
        if is_email {
            let replaced = token.replace(stripped, "[redacted-email]");
            out.push(replaced);
        } else {
            out.push(token.to_owned());
        }
    }
    out.join(" ")
}

pub fn parse_version_output(agent: &str, stdout: &str, stderr: &str) -> Option<String> {
    let raw = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let stripped = match agent {
        "codex" => raw
            .strip_prefix("codex-cli ")
            .or_else(|| raw.strip_prefix("codex "))
            .unwrap_or(raw),
        "agy" => raw.strip_prefix("agy ").unwrap_or(raw),
        _ => raw,
    };
    let clean = redact_sensitive(stripped);
    let compact = compact_text(&clean, 64);
    (!compact.is_empty()).then_some(compact)
}

pub fn parse_auth_status(
    agent: &str,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> (bool, Option<String>, Option<String>, Option<String>) {
    let combined = format!("{stdout}\n{stderr}");
    let lower = combined.to_lowercase();
    if agent == "codex" {
        if success {
            if lower.contains("not logged in") || lower.contains("logged out") {
                return (false, None, Some("Not signed in".into()), None);
            }
            if lower.contains("chatgpt") {
                return (
                    true,
                    Some("chatgpt".into()),
                    Some("Signed in (ChatGPT)".into()),
                    None,
                );
            }
            if lower.contains("api key") || lower.contains("api_key") {
                return (
                    true,
                    Some("api_key".into()),
                    Some("Signed in (API Key)".into()),
                    None,
                );
            }
            return (
                true,
                Some("unknown".into()),
                Some("Signed in".into()),
                None,
            );
        }
        return (false, None, Some("Not signed in".into()), None);
    }

    if agent == "agy" {
        if success {
            if lower.contains("not signed in") || lower.contains("not logged in") {
                return (false, None, Some("Not signed in".into()), None);
            }
            if lower.contains("google oauth") {
                return (
                    true,
                    Some("google_oauth".into()),
                    Some("Signed in (Google OAuth)".into()),
                    None,
                );
            }
            return (
                true,
                Some("unknown".into()),
                Some("Signed in".into()),
                None,
            );
        }
        return (false, None, Some("Not signed in".into()), None);
    }

    (false, None, None, Some("Unknown agent".into()))
}

pub fn extract_auth_url(line: &str) -> Option<String> {
    let idx = line.find("https://")?;
    let rest = &line[idx..];
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
        .unwrap_or(rest.len());
    let mut url = rest[..end].trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | '.' | ';'));
    if url.len() <= "https://".len() {
        return None;
    }
    if url.contains("...") {
        url = url.trim_end_matches('.');
    }
    Some(url.to_owned())
}

async fn run_capture_with_timeout(
    path: &Path,
    args: &[&str],
    dur: Duration,
    proxy_url: Option<&str>,
) -> Result<(bool, String, String), String> {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    crate::config::apply_proxy_env(&mut cmd, proxy_url);
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start process: {}", redact_sensitive(&e.to_string())))?;

    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let capture = async {
        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        let (out_res, err_res, status_res) = tokio::join!(
            stdout.read_to_end(&mut out_buf),
            stderr.read_to_end(&mut err_buf),
            child.wait()
        );
        let status = status_res.map_err(|e| format!("Failed waiting for process: {e}"))?;
        let _ = (out_res, err_res);
        Ok::<(bool, String, String), String>((
            status.success(),
            String::from_utf8_lossy(&out_buf).into_owned(),
            String::from_utf8_lossy(&err_buf).into_owned(),
        ))
    };

    match timeout(dur, capture).await {
        Ok(res) => res,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("Command timed out ({}s)", dur.as_secs()))
        }
    }
}

fn detail_code_from_error_message(message: &str) -> Option<&'static str> {
    if message.contains("CLI_SCRIPT_UNSUPPORTED") {
        Some("script_unsupported")
    } else if message.contains("CLI_MANUAL_PATH_INVALID") {
        Some("manual_path_missing")
    } else if message.contains("CLI_NOT_FOUND") {
        Some("cli_not_found")
    } else {
        None
    }
}

fn strip_error_header(message: &str) -> &str {
    if let Some(rest) = message.strip_prefix("[CREEL_ERR:") {
        if let Some(end) = rest.find(']') {
            return rest[end + 1..].trim_start();
        }
    }
    message
}

pub async fn probe_agent_with_timeouts(
    agent: &str,
    manual_path: Option<&str>,
    version_timeout: Duration,
    auth_timeout: Duration,
    proxy_url: Option<&str>,
) -> CliEnvStatus {
    let checked_at = now_ms();
    let resolved = match resolve_executable(agent, manual_path) {
        Ok(r) => r,
        Err(ResolveError::InvalidPath { path, message }) => {
            let detail_code = detail_code_from_error_message(&message).map(str::to_owned);
            let plain = strip_error_header(&message);
            return CliEnvStatus {
                agent: agent.to_owned(),
                status: "invalid_path".into(),
                source: CliSource::Manual,
                path,
                version: None,
                auth_method: None,
                auth_summary: None,
                detail_code,
                detail: Some(compact_text(&redact_sensitive(plain), 160)),
                can_update: false,
                checked_at,
            };
        }
        Err(ResolveError::NotFound { message }) => {
            let plain = strip_error_header(&message);
            return CliEnvStatus {
                agent: agent.to_owned(),
                status: "not_found".into(),
                source: CliSource::Auto,
                path: None,
                version: None,
                auth_method: None,
                auth_summary: None,
                detail_code: Some("cli_not_found".into()),
                detail: Some(compact_text(&redact_sensitive(plain), 160)),
                can_update: false,
                checked_at,
            };
        }
    };

    let can_update = can_self_update(agent);
    let path_str = resolved.path.display().to_string();
    let (ver_ok, ver_out, ver_err) =
        match run_capture_with_timeout(&resolved.path, &["--version"], version_timeout, proxy_url)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                return CliEnvStatus {
                    agent: agent.to_owned(),
                    status: "error".into(),
                    source: resolved.source,
                    path: Some(path_str),
                    version: None,
                    auth_method: None,
                    auth_summary: None,
                    detail_code: Some("version_check_failed".into()),
                    detail: Some(compact_text(
                        &redact_sensitive(&format!("Version check failed: {err}")),
                        160,
                    )),
                    can_update,
                    checked_at,
                };
            }
        };

    if !ver_ok {
        let reason = ver_err
            .lines()
            .chain(ver_out.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Command --version exited with non-zero status");
        return CliEnvStatus {
            agent: agent.to_owned(),
            status: "error".into(),
            source: resolved.source,
            path: Some(path_str),
            version: None,
            auth_method: None,
            auth_summary: None,
            detail_code: Some("version_check_failed".into()),
            detail: Some(compact_text(&redact_sensitive(reason), 160)),
            can_update,
            checked_at,
        };
    }

    let version = parse_version_output(agent, &ver_out, &ver_err);
    let auth_args: &[&str] = if agent == "codex" {
        &["login", "status"]
    } else {
        &["login", "--status"]
    };

    let (auth_ok, auth_out, auth_err) =
        match run_capture_with_timeout(&resolved.path, auth_args, auth_timeout, proxy_url).await {
            Ok(res) => res,
            Err(err) => {
                return CliEnvStatus {
                    agent: agent.to_owned(),
                    status: "error".into(),
                    source: resolved.source,
                    path: Some(path_str),
                    version,
                    auth_method: None,
                    auth_summary: None,
                    detail_code: Some("auth_check_failed".into()),
                    detail: Some(compact_text(
                        &redact_sensitive(&format!("Sign-in status check failed: {err}")),
                        160,
                    )),
                    can_update,
                    checked_at,
                };
            }
        };

    if !auth_ok && is_unsupported_login_subcommand(agent, &auth_out, &auth_err) {
        let reason = auth_err
            .lines()
            .chain(auth_out.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Unsupported login subcommand");
        return CliEnvStatus {
            agent: agent.to_owned(),
            status: "error".into(),
            source: resolved.source,
            path: Some(path_str),
            version,
            auth_method: None,
            auth_summary: None,
            detail_code: Some("login_unsupported".into()),
            detail: Some(compact_text(&redact_sensitive(reason), 160)),
            can_update,
            checked_at,
        };
    }

    let (logged_in, auth_method, auth_summary, detail) =
        parse_auth_status(agent, auth_ok, &auth_out, &auth_err);
    CliEnvStatus {
        agent: agent.to_owned(),
        status: if logged_in { "ready" } else { "not_logged_in" }.into(),
        source: resolved.source,
        path: Some(path_str),
        version,
        auth_method,
        auth_summary,
        detail_code: None,
        detail,
        can_update,
        checked_at,
    }
}

pub async fn probe_agent(
    agent: &str,
    manual_path: Option<&str>,
    proxy_url: Option<&str>,
) -> CliEnvStatus {
    probe_agent_with_timeouts(agent, manual_path, VERSION_TIMEOUT, AUTH_TIMEOUT, proxy_url).await
}

pub async fn probe_agents(
    config: &LocalConfigStore,
    agent: Option<&str>,
) -> Result<Vec<CliEnvStatus>, String> {
    let proxy = crate::config::resolve_effective_proxy(&config.proxy_config());
    let proxy_ref = proxy.as_deref();
    if let Some(target) = agent {
        if !matches!(target, "codex" | "agy") {
            return Err("Unknown agent".into());
        }
        let manual = config.cli_path(target);
        return Ok(vec![
            probe_agent(target, manual.as_deref(), proxy_ref).await,
        ]);
    }
    let codex_manual = config.cli_path("codex");
    let agy_manual = config.cli_path("agy");
    let (codex, agy) = tokio::join!(
        probe_agent("codex", codex_manual.as_deref(), proxy_ref),
        probe_agent("agy", agy_manual.as_deref(), proxy_ref)
    );
    Ok(vec![codex, agy])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliTaskKind {
    Login,
    Update,
    Install,
}

impl CliTaskKind {
    fn codes(self) -> TaskCodes {
        match self {
            CliTaskKind::Login => TaskCodes {
                label: "Sign-in",
                cancelled: "login_cancelled",
                cancelled_msg: "Sign-in cancelled",
                timeout: "login_timeout",
                exited: "login_exited",
                failed: "login_failed",
            },
            CliTaskKind::Update => TaskCodes {
                label: "Update",
                cancelled: "update_cancelled",
                cancelled_msg: "Update cancelled",
                timeout: "update_timeout",
                exited: "update_exited",
                failed: "update_failed",
            },
            CliTaskKind::Install => TaskCodes {
                label: "Installation",
                cancelled: "install_cancelled",
                cancelled_msg: "Installation cancelled",
                timeout: "install_timeout",
                exited: "install_exited",
                failed: "install_failed",
            },
        }
    }
}

struct TaskCodes {
    label: &'static str,
    cancelled: &'static str,
    cancelled_msg: &'static str,
    timeout: &'static str,
    exited: &'static str,
    failed: &'static str,
}

struct ActiveTask {
    id: u64,
    kind: CliTaskKind,
    cancel: oneshot::Sender<()>,
}

/// 统一管理每个 agent 的登录 / 更新 / 安装后台子进程。
/// 同一 agent 任意时刻最多运行一个任务，通过单调 `task_id` 防止取消与立即重启时的误删竞态。
#[derive(Clone, Default)]
pub struct CliTaskRegistry {
    next_id: Arc<AtomicU64>,
    active: Arc<Mutex<HashMap<String, ActiveTask>>>,
}

impl CliTaskRegistry {
    fn begin(&self, agent: &str, kind: CliTaskKind) -> (u64, oneshot::Receiver<()>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let previous = self.active.lock().unwrap().insert(
            agent.to_owned(),
            ActiveTask {
                id,
                kind,
                cancel: cancel_tx,
            },
        );
        if let Some(prev) = previous {
            let _ = prev.cancel.send(());
        }
        (id, cancel_rx)
    }

    fn finish(&self, agent: &str, id: u64) {
        let mut active = self.active.lock().unwrap();
        if active.get(agent).is_some_and(|entry| entry.id == id) {
            active.remove(agent);
        }
    }

    pub fn cancel(&self, agent: &str, only_kind: Option<CliTaskKind>) -> bool {
        let mut active = self.active.lock().unwrap();
        let should_cancel = active
            .get(agent)
            .is_some_and(|entry| only_kind.is_none_or(|k| entry.kind == k));
        if !should_cancel {
            return false;
        }
        if let Some(entry) = active.remove(agent) {
            let _ = entry.cancel.send(());
            true
        } else {
            false
        }
    }

    pub fn cancel_all(&self) {
        let tasks: Vec<ActiveTask> = self.active.lock().unwrap().drain().map(|(_, v)| v).collect();
        for task in tasks {
            let _ = task.cancel.send(());
        }
    }

    pub fn start(
        &self,
        agent: &str,
        kind: CliTaskKind,
        config: LocalConfigStore,
        emit: impl Fn(Value) -> () + Send + Sync + 'static,
    ) -> Result<bool, String> {
        if !matches!(agent, "codex" | "agy") {
            return Err("Unknown agent".into());
        }
        let proxy = crate::config::resolve_effective_proxy(&config.proxy_config());
        let (executable, args, max_duration) = match kind {
            CliTaskKind::Login => {
                let resolved = resolve_executable(agent, config.cli_path(agent).as_deref())
                    .map_err(|e| e.message().to_owned())?;
                (resolved.path, vec!["login".to_owned()], LOGIN_TIMEOUT)
            }
            CliTaskKind::Update => {
                if !can_self_update(agent) {
                    return Err("This CLI does not support in-app update".into());
                }
                let resolved = resolve_executable(agent, config.cli_path(agent).as_deref())
                    .map_err(|e| e.message().to_owned())?;
                (resolved.path, vec!["update".to_owned()], UPDATE_TIMEOUT)
            }
            CliTaskKind::Install => {
                if !can_install_in_app(agent) {
                    return Err("In-app CLI installation is not available for this target".into());
                }
                let (exe, args) = install_command_spec(agent, proxy.as_deref())?;
                (exe, args, INSTALL_TIMEOUT)
            }
        };

        let (task_id, cancel_rx) = self.begin(agent, kind);
        let agent_owned = agent.to_owned();
        let registry = self.clone();
        let codes = kind.codes();
        emit(json!({ "agent": agent_owned, "phase": "running" }));

        tauri::async_runtime::spawn(async move {
            let mut unsupported_login_line: Option<String> = None;
            let mut last_emitted: Option<(String, bool)> = None;
            let outcome = run_cli_process(
                &executable,
                &args,
                max_duration,
                proxy.as_deref(),
                cancel_rx,
                |url| {
                    if kind == CliTaskKind::Login {
                        emit(json!({
                            "agent": agent_owned,
                            "phase": "running",
                            "authUrl": url,
                        }));
                    }
                },
                |line, replace| {
                    if kind == CliTaskKind::Login {
                        if unsupported_login_line.is_none()
                            && is_unsupported_login_subcommand(&agent_owned, &line, "")
                        {
                            unsupported_login_line = Some(line);
                        }
                        return;
                    }
                    let clean = truncate_line(&redact_sensitive(&line), 240);
                    if clean.trim().is_empty() {
                        return;
                    }
                    let pair = (clean.clone(), replace);
                    if last_emitted.as_ref() == Some(&pair) {
                        return;
                    }
                    last_emitted = Some(pair);
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "running",
                        "line": clean,
                        "replace": replace,
                    }));
                },
            )
            .await;

            registry.finish(&agent_owned, task_id);

            match outcome {
                CliProcessOutcome::Completed { .. } => {
                    let manual = config.cli_path(&agent_owned);
                    let env = probe_agent(&agent_owned, manual.as_deref(), proxy.as_deref()).await;
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "completed",
                        "env": env,
                    }));
                }
                CliProcessOutcome::Cancelled => {
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "cancelled",
                        "messageCode": codes.cancelled,
                        "message": codes.cancelled_msg,
                    }));
                }
                other => {
                    let (code, message, auth_url) =
                        map_process_failure(kind, codes, other, unsupported_login_line);
                    let mut payload = json!({
                        "agent": agent_owned,
                        "phase": "failed",
                        "messageCode": code,
                        "message": compact_text(&redact_sensitive(&message), 160),
                    });
                    if let Some(url) = auth_url {
                        payload["authUrl"] = json!(url);
                    }
                    emit(payload);
                }
            }
        });

        Ok(true)
    }
}

fn map_process_failure(
    kind: CliTaskKind,
    codes: TaskCodes,
    outcome: CliProcessOutcome,
    unsupported_login_line: Option<String>,
) -> (&'static str, String, Option<String>) {
    match outcome {
        CliProcessOutcome::TimedOut { minutes, auth_url } => (
            codes.timeout,
            format!(
                "{} timed out ({} min). Retry or copy the command to run manually.",
                codes.label, minutes
            ),
            auth_url,
        ),
        CliProcessOutcome::Exited {
            code,
            last_line,
            auth_url,
        } => {
            if kind == CliTaskKind::Login {
                if let Some(reason) = unsupported_login_line {
                    return ("login_unsupported", reason, auth_url);
                }
            }
            let message = last_line.unwrap_or_else(|| {
                format!(
                    "{} process exited (code {})",
                    codes.label,
                    code.map(|c| c.to_string()).unwrap_or_else(|| "unknown".into())
                )
            });
            (codes.exited, message, auth_url)
        }
        CliProcessOutcome::SpawnFailed { error } => (
            codes.failed,
            format!("Failed to start {} process: {}", codes.label.to_lowercase(), error),
            None,
        ),
        CliProcessOutcome::WaitFailed { error, auth_url } => (
            codes.failed,
            format!(
                "Failed waiting for {} process: {}",
                codes.label.to_lowercase(),
                error
            ),
            auth_url,
        ),
        CliProcessOutcome::Completed { .. } | CliProcessOutcome::Cancelled => {
            (codes.failed, format!("{} failed", codes.label), None)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliProcessOutcome {
    Completed {
        auth_url: Option<String>,
    },
    Cancelled,
    TimedOut {
        minutes: u64,
        auth_url: Option<String>,
    },
    Exited {
        code: Option<i32>,
        last_line: Option<String>,
        auth_url: Option<String>,
    },
    SpawnFailed {
        error: String,
    },
    WaitFailed {
        error: String,
        auth_url: Option<String>,
    },
}

async fn run_cli_process(
    executable: &Path,
    args: &[String],
    max_duration: Duration,
    proxy_url: Option<&str>,
    mut cancel_rx: oneshot::Receiver<()>,
    mut on_auth_url: impl FnMut(String),
    mut on_line: impl FnMut(String, bool),
) -> CliProcessOutcome {
    let mut cmd = Command::new(executable);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    crate::config::apply_proxy_env(&mut cmd, proxy_url);
    let mut child = match cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return CliProcessOutcome::SpawnFailed {
                error: redact_sensitive(&e.to_string()),
            };
        }
    };

    let (line_tx, mut line_rx) = mpsc::channel::<OutputLine>(64);
    if let Some(stdout) = child.stdout.take() {
        let tx = line_tx.clone();
        tokio::spawn(read_progress_lines(stdout, OutputStream::Stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = line_tx.clone();
        tokio::spawn(read_progress_lines(stderr, OutputStream::Stderr, tx));
    }
    drop(line_tx);

    let mut auth_url: Option<String> = None;
    let mut last_line: Option<String> = None;
    let mut last_stream: Option<OutputStream> = None;
    let mut handle_line = |item: OutputLine| {
        let cleaned = strip_ansi(&item.text);
        let trimmed_end = cleaned.trim_end();
        if trimmed_end.trim().is_empty() {
            return;
        }
        let redacted = redact_sensitive(trimmed_end);
        // 保留行首缩进（供滚动日志框显示），但单行摘要与 URL 提取仍使用去除首尾空白的文本。
        let leading_ws: String = trimmed_end
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        let line_with_indent = if leading_ws.is_empty() {
            redacted.clone()
        } else {
            format!("{leading_ws}{redacted}")
        };
        if let Some(url) = extract_auth_url(trimmed_end.trim()) {
            if auth_url.as_deref() != Some(url.as_str()) {
                auth_url = Some(url.clone());
                on_auth_url(url);
            }
        }
        let replace = item.replace_prev && last_stream == Some(item.stream);
        last_stream = Some(item.stream);
        last_line = Some(redacted);
        on_line(line_with_indent, replace);
    };

    let deadline = tokio::time::Instant::now() + max_duration;
    let mut pipes_open = true;
    let exit_status = loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return CliProcessOutcome::Cancelled;
            }
            _ = tokio::time::sleep_until(deadline) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return CliProcessOutcome::TimedOut {
                    minutes: (max_duration.as_secs() / 60).max(1),
                    auth_url,
                };
            }
            maybe_line = line_rx.recv(), if pipes_open => {
                match maybe_line {
                    Some(line) => handle_line(line),
                    None => pipes_open = false,
                }
            }
            res = child.wait() => {
                break res;
            }
        }
    };

    // 短暂排空管道里残留的输出，避免漏掉刚打印的授权链接或失败原因。
    let _ = timeout(Duration::from_millis(150), async {
        while let Some(line) = line_rx.recv().await {
            handle_line(line);
        }
    })
    .await;

    match exit_status {
        Ok(status) if status.success() => CliProcessOutcome::Completed { auth_url },
        Ok(status) => CliProcessOutcome::Exited {
            code: status.code(),
            last_line,
            auth_url,
        },
        Err(e) => CliProcessOutcome::WaitFailed {
            error: redact_sensitive(&e.to_string()),
            auth_url,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_emails_without_touching_urls_or_versions() {
        assert_eq!(
            redact_sensitive("Signed in as alice.smith@example.com (Google OAuth)."),
            "Signed in as [redacted-email] (Google OAuth)."
        );
        assert_eq!(
            redact_sensitive("Open https://auth.example.com/oauth?user=a@b.com now"),
            "Open https://auth.example.com/oauth?user=a@b.com now"
        );
        assert_eq!(redact_sensitive("0.179.0"), "0.179.0");
    }

    #[test]
    fn parses_versions_and_auth_summaries() {
        assert_eq!(
            parse_version_output("codex", "codex-cli 0.179.0\n", ""),
            Some("0.179.0".into())
        );
        assert_eq!(
            parse_version_output("agy", "1.6.3\r\n", ""),
            Some("1.6.3".into())
        );

        let codex_ok = parse_auth_status("codex", true, "Logged in using ChatGPT\n", "");
        assert_eq!(
            codex_ok,
            (
                true,
                Some("chatgpt".into()),
                Some("Signed in (ChatGPT)".into()),
                None
            )
        );

        let codex_api = parse_auth_status("codex", true, "Logged in using API key", "");
        assert_eq!(
            codex_api,
            (
                true,
                Some("api_key".into()),
                Some("Signed in (API Key)".into()),
                None
            )
        );

        let codex_no = parse_auth_status("codex", false, "", "Not logged in");
        assert_eq!(codex_no, (false, None, Some("Not signed in".into()), None));

        let agy_ok = parse_auth_status(
            "agy",
            true,
            "Signed in as someone@gmail.com (Google OAuth).\n",
            "",
        );
        assert_eq!(
            agy_ok,
            (
                true,
                Some("google_oauth".into()),
                Some("Signed in (Google OAuth)".into()),
                None
            )
        );
        assert!(!format!("{agy_ok:?}").contains("someone@gmail.com"));

        let agy_no = parse_auth_status("agy", false, "Not signed in", "");
        assert_eq!(agy_no, (false, None, Some("Not signed in".into()), None));
    }

    #[test]
    fn detects_unsupported_agy_login_subcommand() {
        assert!(is_unsupported_login_subcommand(
            "agy",
            "",
            "Error: unexpected argument \"login\".\nPrompts are read only from -p/--print"
        ));
        assert!(is_unsupported_login_subcommand(
            "agy",
            "unknown command 'login'",
            ""
        ));
        assert!(!is_unsupported_login_subcommand(
            "agy",
            "Not signed in",
            ""
        ));
        assert!(!is_unsupported_login_subcommand(
            "codex",
            "",
            "Error: unexpected argument \"login\"."
        ));
        assert!(can_self_update("agy"));
        assert!(!can_self_update("codex"));
        assert_eq!(
            install_script("codex"),
            Some("irm https://chatgpt.com/codex/install.ps1 | iex")
        );
        assert_eq!(
            install_script("agy"),
            Some("irm https://antigravity.google/cli/install.ps1 | iex")
        );
        assert_eq!(install_script("other"), None);
    }

    #[test]
    fn strips_ansi_escape_sequences() {
        assert_eq!(
            strip_ansi("\x1b[32mDownloading\x1b[0m 50%\x1b]0;title\x07!"),
            "Downloading 50%!"
        );
        assert_eq!(strip_ansi("plain\ttext"), "plain\ttext");
    }

    #[tokio::test]
    async fn read_progress_lines_handles_cr_overwrite_and_crlf() {
        let data = b"Downloading 10%\rDownloading 20%\rDone!\r\nInstalled.\r\n";
        let (tx, mut rx) = mpsc::channel(16);
        read_progress_lines(&data[..], OutputStream::Stdout, tx).await;
        let mut items = Vec::new();
        while let Some(item) = rx.recv().await {
            items.push((item.text, item.replace_prev));
        }
        assert_eq!(
            items,
            vec![
                ("Downloading 10%".into(), false),
                ("Downloading 20%".into(), true),
                ("Done!".into(), true),
                ("Installed.".into(), false),
            ]
        );
    }

    #[test]
    fn extracts_auth_url_cleanly() {
        assert_eq!(
            extract_auth_url("Please visit https://auth.openai.com/authorize?state=abc)."),
            Some("https://auth.openai.com/authorize?state=abc".into())
        );
        assert_eq!(
            extract_auth_url("no link here"),
            None
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn probes_missing_manual_path_as_invalid_without_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.exe");
        let status = probe_agent("codex", Some(&missing.display().to_string()), None).await;
        assert_eq!(status.status, "invalid_path");
        assert_eq!(status.source, CliSource::Manual);
        assert_eq!(status.path, Some(missing.display().to_string()));
        assert!(status.version.is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn probes_single_agent_timeout_isolated() {
        let ps = Path::new("powershell.exe");
        let res = run_capture_with_timeout(
            ps,
            &["-NoProfile", "-Command", "Start-Sleep -Seconds 5"],
            Duration::from_millis(250),
            None,
        )
        .await;
        assert!(res.is_err());
        assert!(res.unwrap_err().to_lowercase().contains("timed out"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cli_process_extracts_url_preserves_indent_and_supports_cancel() {
        let ps = Path::new("powershell.exe");
        let mut urls = Vec::new();
        let mut lines = Vec::new();
        let (_tx, rx) = oneshot::channel();
        let args = vec![
            "-NoProfile".into(),
            "-Command".into(),
            "Write-Output '  indented line'; Write-Output 'Open https://example.com/oauth?code=123'; exit 0".into(),
        ];
        let outcome = run_cli_process(
            ps,
            &args,
            Duration::from_secs(5),
            None,
            rx,
            |u| urls.push(u),
            |line, replace| lines.push((line, replace)),
        )
        .await;
        assert_eq!(
            outcome,
            CliProcessOutcome::Completed {
                auth_url: Some("https://example.com/oauth?code=123".into())
            }
        );
        assert_eq!(urls, vec!["https://example.com/oauth?code=123"]);
        assert_eq!(lines[0], ("  indented line".into(), false));

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let sleep_args = vec![
            "-NoProfile".into(),
            "-Command".into(),
            "Start-Sleep -Seconds 10".into(),
        ];
        let cancel_handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let _ = cancel_tx.send(());
        });
        let cancelled = run_cli_process(
            ps,
            &sleep_args,
            Duration::from_secs(5),
            None,
            cancel_rx,
            |_| {},
            |_, _| {},
        )
        .await;
        let _ = cancel_handle.await;
        assert_eq!(cancelled, CliProcessOutcome::Cancelled);
    }

    #[test]
    fn registry_replaces_cancelled_task_and_ignores_stale_finish() {
        let registry = CliTaskRegistry::default();
        let (id1, mut rx1) = registry.begin("agy", CliTaskKind::Update);
        assert!(registry.cancel("agy", Some(CliTaskKind::Update)));
        assert!(rx1.try_recv().is_ok());

        // 取消后立刻启动新任务不会被旧任务阻塞，且旧任务 finish 不会误删新任务。
        let (id2, mut rx2) = registry.begin("agy", CliTaskKind::Install);
        assert_ne!(id1, id2);
        registry.finish("agy", id1);
        assert!(rx2.try_recv().is_err());
        assert!(registry.cancel("agy", Some(CliTaskKind::Install)));
        assert!(rx2.try_recv().is_ok());
    }

    #[test]
    fn maps_multiline_unsupported_login_and_task_specific_timeout_labels() {
        let (code, msg, _) = map_process_failure(
            CliTaskKind::Login,
            CliTaskKind::Login.codes(),
            CliProcessOutcome::Exited {
                code: Some(2),
                last_line: Some("Prompts are read only from -p/--print".into()),
                auth_url: None,
            },
            Some(r#"Error: unexpected argument "login"."#.into()),
        );
        assert_eq!(code, "login_unsupported");
        assert_eq!(msg, r#"Error: unexpected argument "login"."#);

        let (upd_code, upd_msg, _) = map_process_failure(
            CliTaskKind::Update,
            CliTaskKind::Update.codes(),
            CliProcessOutcome::TimedOut {
                minutes: 3,
                auth_url: None,
            },
            None,
        );
        assert_eq!(upd_code, "update_timeout");
        assert!(upd_msg.starts_with("Update timed out"));

        let (inst_code, inst_msg, _) = map_process_failure(
            CliTaskKind::Install,
            CliTaskKind::Install.codes(),
            CliProcessOutcome::TimedOut {
                minutes: 5,
                auth_url: None,
            },
            None,
        );
        assert_eq!(inst_code, "install_timeout");
        assert!(inst_msg.starts_with("Installation timed out"));
    }

    #[tokio::test]
    async fn read_progress_lines_handles_split_crlf_across_chunks() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(16);
        let read_task = tokio::spawn(read_progress_lines(reader, OutputStream::Stdout, tx));
        writer.write_all(b"Step 1\r").await.unwrap();
        writer.flush().await.unwrap();
        writer.write_all(b"\nStep 2\rStep 2b\r\n").await.unwrap();
        drop(writer);
        read_task.await.unwrap();

        let mut items = Vec::new();
        while let Some(item) = rx.recv().await {
            items.push((item.text, item.replace_prev));
        }
        assert_eq!(
            items,
            vec![
                ("Step 1".into(), false),
                ("Step 2".into(), false),
                ("Step 2b".into(), true),
            ]
        );
    }
}
