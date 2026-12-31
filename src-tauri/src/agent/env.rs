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

fn codex_npm_root(path: &std::path::Path) -> Option<&std::path::Path> {
    #[cfg(any(windows, test))]
    for root in path.ancestors().skip(1) {
        if super::codex_runtime::codex_npm_vendor_path(root) == path
            && ["node.exe", "node_modules/npm/bin/npm-cli.js", "codex.cmd", "node_modules/@openai/codex/package.json"]
                .iter().all(|file| root.join(file).is_file())
        {
            return Some(root);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InstallChannel {
    Desktop,
    Npm,
    Standalone,
    External,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdateMethod {
    Desktop,
    Npm,
    Cli,
    External,
}

fn runtime_policy(agent: &str, path: &std::path::Path, local: Option<&std::path::Path>) -> (InstallChannel, UpdateMethod) {
    use InstallChannel::*;
    match agent {
        "zcode-desktop" => (Desktop, UpdateMethod::Desktop),
        "codex" if codex_npm_root(path).is_some() => (Npm, UpdateMethod::Npm),
        "codex" if local.is_some_and(|root| super::codex_runtime::is_desktop_path(root, path)) =>
            (Desktop, UpdateMethod::Desktop),
        "codex" if local.is_some_and(|root| super::codex_runtime::same_path(
            path, &root.join("Programs/OpenAI/Codex/bin/codex.exe")
        )) => (Standalone, UpdateMethod::External),
        _ if can_self_update(agent) => (Standalone, UpdateMethod::Cli),
        _ => (External, UpdateMethod::External),
    }
}

fn selected_policy(agent: &str, path: &std::path::Path) -> (InstallChannel, UpdateMethod) {
    let local = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    runtime_policy(agent, path, local.as_deref())
}

fn numeric_version(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

fn npm_update(root: &std::path::Path, version: &str) -> Result<(std::path::PathBuf, Vec<String>), String> {
    if numeric_version(version).is_none() {
        return Err("Invalid Codex version".into());
    }
    Ok((root.join("node.exe"), vec![
        root.join("node_modules/npm/bin/npm-cli.js").display().to_string(),
        "install".into(), "--global".into(), "--prefix".into(), root.display().to_string(),
        format!("@openai/codex@{version}"),
    ]))
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_channel: Option<InstallChannel>,
    #[serde(default)]
    pub update_method: Option<UpdateMethod>,
    #[serde(default)]
    pub fixed_desktop: bool,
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
                install_channel: None, update_method: None, fixed_desktop: false,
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
                install_channel: None, update_method: None, fixed_desktop: false,
                can_update: false,
                checked_at,
            },
        };
    }
    let resolved = match super::locate_cli(agent, manual_path).await {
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
                install_channel: None, update_method: None, fixed_desktop: false,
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
                detail_code: Some(if agent == "agy" && agy_desktop_installed() {
                    "agy_desktop_only"
                } else {
                    "cli_not_found"
                }.into()),
                detail: Some(compact_text(&redact_sensitive(plain), 160)),
                install_channel: None, update_method: None, fixed_desktop: false,
                can_update: false,
                checked_at,
            };
        }
    };

    let (channel, method) = selected_policy(agent, &resolved.path);
    let install_channel = Some(channel);
    let update_method = Some(method);
    let fixed_desktop = channel == InstallChannel::Desktop && manual_path.is_some_and(|p| p.starts_with(super::codex_runtime::FIXED));
    let can_update = matches!(method, UpdateMethod::Npm | UpdateMethod::Cli);
    let path_str = resolved.path.display().to_string();
    let version_check = async {
        let adapter = crate::adapters::registry().get(agent).ok_or("Unknown agent")?;
        let (command, args) = adapter.version_command(&resolved.path)?;
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        run_capture_with_timeout(&command, &args, version_timeout, proxy_url).await
    };
    let (ver_ok, ver_out, ver_err) = match version_check.await {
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
                install_channel, update_method, fixed_desktop,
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
            install_channel, update_method, fixed_desktop,
            can_update,
            checked_at,
        };
    }

    let version = parse_version_output(agent, &ver_out, &ver_err);
    let auth_args: &[&str] = crate::adapters::registry()
        .get(agent)
        .map(|a| a.auth_probe_args())
        .unwrap_or(&["login", "--status"]);

    if auth_args.is_empty() {
        return CliEnvStatus {
            agent: agent.into(), source: resolved.source, path: Some(path_str), checked_at,
            status: "ready".into(), version, detail: None, detail_code: None,
            auth_method: Some("unverified".into()), auth_summary: None, install_channel, update_method, fixed_desktop, can_update,
        };
    }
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
                    install_channel, update_method, fixed_desktop,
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
            install_channel, update_method, fixed_desktop,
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
        install_channel, update_method, fixed_desktop,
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
    agents: &[String],
    force: bool,
    proxy_url: Option<&str>,
) -> std::collections::HashMap<String, CliLatestVersion> {
    let now = now_ms();
    let specs: Vec<(String, crate::adapters::LatestVersionSpec)> = crate::adapters::registry()
        .all()
        .into_iter()
        .filter(|a| agents.iter().any(|id| id == a.id()))
        .filter_map(|a| a.latest_version_spec().map(|s| (a.id().to_owned(), s)))
        .collect();
    let mut out = std::collections::HashMap::new();
    let mut to_fetch = Vec::new();
    {
        let mut guard = latest_version_cache().lock().unwrap();
        for (id, spec) in specs {
            if !force {
                if let Some(cached) = guard.get(&id) {
                    if now.saturating_sub(cached.checked_at) < LATEST_VERSION_TTL_MS {
                        out.insert(id, cached.clone());
                        continue;
                    }
                }
            }
            guard.remove(&id);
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

fn agy_desktop_installed() -> bool {
    cfg!(windows) && std::env::var_os("LOCALAPPDATA").is_some_and(|base| {
        std::path::PathBuf::from(base).join("Programs/Antigravity/Antigravity.exe").is_file()
    })
}

fn verification_error(
    kind: CliTaskKind, env: &CliEnvStatus,
    target: Option<&(String, Option<String>)>,
) -> Option<&'static str> {
    if kind == CliTaskKind::Login {
        return None;
    }
    let usable = matches!(env.status.as_str(), "ready" | "not_logged_in");
    let Some((path, version)) = env.path.as_deref().zip(env.version.as_deref()).filter(|_| usable) else {
        return Some(if kind == CliTaskKind::Install { "install_unverified" } else { "update_unverified" });
    };
    let (expected_path, expected) = target?;
    if path != expected_path {
        return Some("update_path_changed");
    }
    let expected = expected.as_ref()?;
    // agy update 自行选择最新版，可能已超过缓存清单中的版本。
    let newer = env.agent == "agy" && numeric_version(version)
        .zip(numeric_version(expected)).is_some_and(|(a, b)| a > b);
    (version != expected && !newer).then_some("update_version_mismatch")
}

struct ActiveTask {
    id: u64,
    kind: CliTaskKind,
    cancel: Option<oneshot::Sender<()>>,
}

/// 统一管理每个 agent 的登录 / 更新 / 安装后台子进程。
/// 每个 agent 的任务互斥，取消请求不会提前释放执行权。
#[derive(Clone, Default)]
pub struct CliTaskRegistry {
    next_id: Arc<AtomicU64>,
    active: Arc<Mutex<HashMap<String, ActiveTask>>>,
}

impl CliTaskRegistry {
    pub fn updating(&self, agent: &str) -> bool {
        self.active.lock().unwrap().get(agent).is_some_and(|t| t.kind == CliTaskKind::Update)
    }

    fn begin(&self, agent: &str, kind: CliTaskKind) -> Result<(u64, oneshot::Receiver<()>), String> {
        let mut active = self.active.lock().unwrap();
        if active.contains_key(agent) {
            return Err("cli_task_busy".into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (cancel_tx, cancel_rx) = oneshot::channel();
        active.insert(
            agent.to_owned(),
            ActiveTask {
                id,
                kind,
                cancel: Some(cancel_tx),
            },
        );
        Ok((id, cancel_rx))
    }

    fn finish(&self, agent: &str, id: u64) {
        let mut active = self.active.lock().unwrap();
        if active.get(agent).is_some_and(|entry| entry.id == id) {
            active.remove(agent);
        }
    }

    pub fn cancel(&self, agent: &str, only_kind: Option<CliTaskKind>) -> bool {
        let mut active = self.active.lock().unwrap();
        // 等子进程确实退出再释放互斥，避免取消和下一次发送交错。
        active.get_mut(agent)
            .filter(|entry| only_kind.is_none_or(|k| entry.kind == k))
            .and_then(|entry| entry.cancel.take())
            .is_some_and(|cancel| cancel.send(()).is_ok())
    }

    pub fn cancel_all(&self) {
        let tasks: Vec<ActiveTask> = self.active.lock().unwrap().drain().map(|(_, v)| v).collect();
        for task in tasks {
            if let Some(cancel) = task.cancel { let _ = cancel.send(()); }
        }
    }

    #[allow(dead_code)]
    pub fn start(
        &self,
        agent: &str,
        kind: CliTaskKind,
        config: LocalConfigStore,
        target: Option<(String, Option<String>)>,
        emit: impl Fn(Value) -> () + Send + Sync + 'static,
    ) -> Result<bool, String> {
        self.start_with_runtime(agent, kind, config, None, target, emit)
    }

    pub fn start_with_runtime(
        &self,
        agent: &str,
        kind: CliTaskKind,
        config: LocalConfigStore,
        runtime: Option<crate::runtime::RuntimeManager>,
        target: Option<(String, Option<String>)>,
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
                let resolved = resolve_executable(agent, config.cli_path(agent).as_deref())
                    .map_err(|e| e.message().to_owned())?;
                let (path, version) = target.as_ref().ok_or("Missing CLI path")?;
                if resolved.path != std::path::Path::new(path) || version.as_ref().is_some_and(|expected| {
                    !latest_version_cache().lock().unwrap().get(agent)
                        .is_some_and(|v| v.latest_version == *expected)
                }) {
                    return Err("CLI path or version changed. Check again.".into());
                }
                let method = selected_policy(agent, &resolved.path).1;
                if method == UpdateMethod::Npm {
                    let root = codex_npm_root(&resolved.path).ok_or("Unknown Codex installation")?;
                    let version = version.as_deref().ok_or("Check for updates first")?;
                    // 用户可能在提示出现后从外部升级，避免用旧提示覆盖新安装。
                    let package = std::fs::read(root.join("node_modules/@openai/codex/package.json"))
                        .ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                        .filter(|pkg| pkg["name"] == "@openai/codex");
                    let current = package.as_ref()
                        .and_then(|pkg| pkg["version"].as_str())
                        .and_then(numeric_version)
                        .ok_or("Cannot confirm installed Codex version")?;
                    if numeric_version(version).is_none_or(|next| next <= current) {
                        return Err("Codex version changed. Check again.".into());
                    }
                    let (exe, args) = npm_update(root, version)?;
                    (exe, args, UPDATE_TIMEOUT)
                } else if method == UpdateMethod::Cli {
                    (resolved.path, vec!["update".to_owned()], UPDATE_TIMEOUT)
                } else {
                    return Err("This CLI does not support in-app update".into());
                }
            }
            CliTaskKind::Install => {
                if !can_install_in_app(agent) {
                    return Err("In-app CLI installation is not available for this target".into());
                }
                let (exe, args) = install_command_spec(agent, proxy.as_deref())?;
                (exe, args, INSTALL_TIMEOUT)
            }
        };

        let (task_id, cancel_rx) = self.begin(agent, kind)?;
        let (maintenance_guard, drained_handles) = if let Some(ref mgr) = runtime {
            match mgr.begin_maintenance(agent) {
                Ok((guard, drained)) => (Some(guard), drained),
                Err(err) => {
                    self.finish(agent, task_id);
                    return Err(match err {
                        crate::runtime::RuntimeError::AgentBusy { .. } => "agent_busy".to_owned(),
                        crate::runtime::RuntimeError::MaintenanceActive { .. } => {
                            "cli_task_busy".to_owned()
                        }
                        other => other.to_string(),
                    });
                }
            }
        } else {
            (None, Vec::new())
        };

        let pool_pause = (agent == "agy").then(super::acp_pool::pause_and_clear);
        let agent_owned = agent.to_owned();
        let registry = self.clone();
        let codes = kind.codes();
        emit(json!({ "agent": agent_owned, "phase": "running" }));

        tauri::async_runtime::spawn(async move {
            let _maintenance_guard = maintenance_guard;
            let _pool_pause = pool_pause;
            // 先等待全部已排空受管进程退出释放 Windows 文件锁，再启动登录/更新/安装子进程。
            if !drained_handles.is_empty() {
                let mut set = tokio::task::JoinSet::new();
                for handle in drained_handles {
                    set.spawn(async move {
                        handle
                            .shutdown(crate::runtime::manager::DEFAULT_SHUTDOWN_GRACE)
                            .await;
                    });
                }
                while set.join_next().await.is_some() {}
            }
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

            let final_payload = match outcome {
                CliProcessOutcome::Completed { .. } => {
                    let manual = config.cli_path(&agent_owned);
                    let env = probe_agent(&agent_owned, manual.as_deref(), proxy.as_deref()).await;
                    if let Some(code) = verification_error(kind, &env, target.as_ref()) {
                        let message = target.as_ref().and_then(|(path, version)| match code {
                            "update_path_changed" => {
                                Some(format!("{path} → {}", env.path.as_deref()?))
                            }
                            "update_version_mismatch" => Some(format!(
                                "{} / {}",
                                env.version.as_deref()?,
                                version.as_deref()?
                            )),
                            _ => None,
                        });
                        json!({
                            "agent": agent_owned, "phase": "failed", "env": env,
                            "messageCode": code, "message": message,
                        })
                    } else {
                        json!({
                            "agent": agent_owned,
                            "phase": "completed",
                            "env": env,
                        })
                    }
                }
                CliProcessOutcome::Cancelled => json!({
                    "agent": agent_owned,
                    "phase": "cancelled",
                    "messageCode": codes.cancelled,
                    "message": codes.cancelled_msg,
                }),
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
                    payload
                }
            };
            // 先释放池暂停、维护锁和任务槽，再发送终态事件，避免前端收到终态后立即重试撞锁。
            drop(_pool_pause);
            drop(_maintenance_guard);
            registry.finish(&agent_owned, task_id);
            emit(final_payload);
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
