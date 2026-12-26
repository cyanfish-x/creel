mod stream;
#[cfg(test)]
mod tests;

pub use stream::{redact_sensitive, CliProcessOutcome};
#[cfg(test)]
use stream::{extract_auth_url, strip_ansi};
use stream::{compact_text, run_capture_with_timeout, run_cli_process, truncate_line};

use super::{resolve_executable, CliSource, ResolveError};
use crate::config::LocalConfigStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

pub const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(3 * 60);
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub fn can_self_update(agent: &str) -> bool {
    crate::adapters::registry()
        .get(agent)
        .is_some_and(|a| a.descriptor().capabilities.self_update)
}

pub fn can_install_in_app(agent: &str) -> bool {
    crate::adapters::registry()
        .get(agent)
        .is_some_and(|a| a.descriptor().capabilities.self_install)
}

pub fn install_script(agent: &str) -> Option<&'static str> {
    crate::adapters::registry()
        .get(agent)
        .and_then(|a| a.install_script())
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
    crate::adapters::registry()
        .get(agent)
        .is_some_and(|a| a.is_unsupported_login_output(stdout, stderr))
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


pub(crate) fn default_parse_version(agent: &str, stdout: &str, stderr: &str) -> Option<String> {
    let raw = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let cli_prefix = format!("{agent}-cli ");
    let plain_prefix = format!("{agent} ");
    let stripped = raw
        .strip_prefix(&cli_prefix)
        .or_else(|| raw.strip_prefix(&plain_prefix))
        .unwrap_or(raw);
    let clean = redact_sensitive(stripped);
    let compact = compact_text(&clean, 64);
    (!compact.is_empty()).then_some(compact)
}

pub fn parse_version_output(agent: &str, stdout: &str, stderr: &str) -> Option<String> {
    match crate::adapters::registry().get(agent) {
        Some(adapter) => adapter.parse_version(stdout, stderr),
        None => default_parse_version(agent, stdout, stderr),
    }
}

pub fn parse_auth_status(
    agent: &str,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> (bool, Option<String>, Option<String>, Option<String>) {
    match crate::adapters::registry().get(agent) {
        Some(adapter) => adapter.parse_auth_status(success, stdout, stderr),
        None => (false, None, None, Some("Unknown agent".into())),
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
    if let Some(launch) = crate::adapters::registry()
        .get(agent)
        .and_then(|a| a.custom_launch())
    {
        return match super::resolve_custom_command(&launch.command) {
            Some(path) => CliEnvStatus {
                agent: agent.to_owned(),
                status: "ready".into(),
                source: CliSource::Manual,
                path: Some(path.display().to_string()),
                version: None,
                auth_method: None,
                auth_summary: Some("ACP".into()),
                detail_code: None,
                detail: None,
                can_update: false,
                checked_at,
            },
            None => CliEnvStatus {
                agent: agent.to_owned(),
                status: "not_found".into(),
                source: CliSource::Manual,
                path: Some(launch.command),
                version: None,
                auth_method: None,
                auth_summary: None,
                detail_code: Some("cli_not_found".into()),
                detail: Some("Executable not found".into()),
                can_update: false,
                checked_at,
            },
        };
    }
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
    let auth_args: &[&str] = crate::adapters::registry()
        .get(agent)
        .map(|a| a.auth_probe_args())
        .unwrap_or(&["login", "--status"]);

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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliLatestVersion {
    pub latest_version: String,
    pub checked_at: i64,
}

const LATEST_VERSION_TTL_MS: i64 = 30 * 60 * 1000;
const LATEST_VERSION_TIMEOUT: Duration = Duration::from_secs(6);

fn latest_version_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, CliLatestVersion>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CliLatestVersion>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

async fn fetch_json_field(
    url: &str,
    json_field: &str,
    proxy_url: Option<&str>,
) -> Option<String> {
    #[cfg(windows)]
    let bin = "curl.exe";
    #[cfg(not(windows))]
    let bin = "curl";
    let mut cmd = tokio::process::Command::new(bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    crate::config::apply_proxy_env(&mut cmd, proxy_url);
    cmd.args([
        "-fsSL",
        "--max-time",
        "6",
        "-A",
        concat!("creel/", env!("CARGO_PKG_VERSION")),
    ]);
    if let Some(p) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--proxy", p]);
    }
    cmd.arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(LATEST_VERSION_TIMEOUT + Duration::from_secs(2), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let body: Value = serde_json::from_slice(&output.stdout).ok()?;
    let raw = body.get(json_field)?.as_str()?.trim();
    let clean = raw.strip_prefix('v').unwrap_or(raw).trim();
    if clean.is_empty() {
        return None;
    }
    Some(compact_text(&redact_sensitive(clean), 32))
}

pub async fn check_latest_versions(
    force: bool,
    proxy_url: Option<&str>,
) -> std::collections::HashMap<String, CliLatestVersion> {
    let now = now_ms();
    let specs: Vec<(String, crate::adapters::LatestVersionSpec)> = crate::adapters::registry()
        .all()
        .into_iter()
        .filter_map(|a| a.latest_version_spec().map(|s| (a.id().to_owned(), s)))
        .collect();
    let mut out = std::collections::HashMap::new();
    let mut to_fetch = Vec::new();
    {
        let guard = latest_version_cache().lock().unwrap();
        for (id, spec) in specs {
            if !force {
                if let Some(cached) = guard.get(&id) {
                    if now.saturating_sub(cached.checked_at) < LATEST_VERSION_TTL_MS {
                        out.insert(id, cached.clone());
                        continue;
                    }
                }
            }
            to_fetch.push((id, spec));
        }
    }
    if to_fetch.is_empty() {
        return out;
    }
    let proxy_owned = proxy_url.map(str::to_owned);
    let mut set = tokio::task::JoinSet::new();
    for (id, spec) in to_fetch {
        let proxy = proxy_owned.clone();
        set.spawn(async move {
            let latest = fetch_json_field(spec.url, spec.json_field, proxy.as_deref()).await?;
            Some((
                id,
                CliLatestVersion {
                    latest_version: latest,
                    checked_at: now_ms(),
                },
            ))
        });
    }
    let mut fetched = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(Some(pair)) = res {
            fetched.push(pair);
        }
    }
    if !fetched.is_empty() {
        let mut guard = latest_version_cache().lock().unwrap();
        for (id, entry) in fetched {
            guard.insert(id.clone(), entry.clone());
            out.insert(id, entry);
        }
    }
    out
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
        if !crate::adapters::registry().contains(target) {
            return Err("Unknown agent".into());
        }
        let manual = config.cli_path(target);
        return Ok(vec![
            probe_agent(target, manual.as_deref(), proxy_ref).await,
        ]);
    }
    let ids = crate::adapters::registry().ids();
    let mut set = tokio::task::JoinSet::new();
    for (idx, id) in ids.into_iter().enumerate() {
        let manual = config.cli_path(&id);
        let proxy_owned = proxy.clone();
        set.spawn(async move {
            (
                idx,
                probe_agent(&id, manual.as_deref(), proxy_owned.as_deref()).await,
            )
        });
    }
    let mut indexed = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(pair) = res {
            indexed.push(pair);
        }
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    Ok(indexed.into_iter().map(|(_, st)| st).collect())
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
        if !crate::adapters::registry().contains(agent) {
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
