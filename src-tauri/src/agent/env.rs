use super::{resolve_executable, CliSource, ResolveError};
use crate::config::LocalConfigStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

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
) -> Result<(bool, String, String), String> {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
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
                checked_at,
            };
        }
    };

    let path_str = resolved.path.display().to_string();
    let (ver_ok, ver_out, ver_err) =
        match run_capture_with_timeout(&resolved.path, &["--version"], version_timeout).await {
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
        match run_capture_with_timeout(&resolved.path, auth_args, auth_timeout).await {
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
                    checked_at,
                };
            }
        };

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
        checked_at,
    }
}

pub async fn probe_agent(agent: &str, manual_path: Option<&str>) -> CliEnvStatus {
    probe_agent_with_timeouts(agent, manual_path, VERSION_TIMEOUT, AUTH_TIMEOUT).await
}

pub async fn probe_agents(
    config: &LocalConfigStore,
    agent: Option<&str>,
) -> Result<Vec<CliEnvStatus>, String> {
    if let Some(target) = agent {
        if !matches!(target, "codex" | "agy") {
            return Err("Unknown agent".into());
        }
        let manual = config.cli_path(target);
        return Ok(vec![probe_agent(target, manual.as_deref()).await]);
    }
    let codex_manual = config.cli_path("codex");
    let agy_manual = config.cli_path("agy");
    let (codex, agy) = tokio::join!(
        probe_agent("codex", codex_manual.as_deref()),
        probe_agent("agy", agy_manual.as_deref())
    );
    Ok(vec![codex, agy])
}

struct ActiveLogin {
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Default)]
pub struct LoginManager {
    active: Arc<Mutex<HashMap<String, ActiveLogin>>>,
}

impl LoginManager {
    pub fn cancel(&self, agent: &str) -> bool {
        let sender = self
            .active
            .lock()
            .unwrap()
            .get_mut(agent)
            .and_then(|entry| entry.cancel.take());
        if let Some(tx) = sender {
            let _ = tx.send(());
            true
        } else {
            false
        }
    }

    pub fn cancel_all(&self) {
        let senders: Vec<oneshot::Sender<()>> = self
            .active
            .lock()
            .unwrap()
            .values_mut()
            .filter_map(|entry| entry.cancel.take())
            .collect();
        for tx in senders {
            let _ = tx.send(());
        }
    }

    pub fn start(
        &self,
        agent: &str,
        config: LocalConfigStore,
        emit: impl Fn(Value) -> () + Send + Sync + 'static,
    ) -> Result<bool, String> {
        if !matches!(agent, "codex" | "agy") {
            return Err("Unknown agent".into());
        }
        let resolved = resolve_executable(agent, config.cli_path(agent).as_deref())
            .map_err(|e| e.message().to_owned())?;

        let (cancel_tx, cancel_rx) = oneshot::channel();
        {
            let mut active = self.active.lock().unwrap();
            if active.contains_key(agent) {
                return Ok(false);
            }
            active.insert(
                agent.to_owned(),
                ActiveLogin {
                    cancel: Some(cancel_tx),
                },
            );
        }

        let agent_owned = agent.to_owned();
        let manager = self.clone();
        emit(json!({ "agent": agent_owned, "phase": "running" }));

        let args = vec!["login".to_owned()];
        tauri::async_runtime::spawn(async move {
            let result =
                run_login_process(&resolved.path, &args, LOGIN_TIMEOUT, cancel_rx, |url| {
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "running",
                        "authUrl": url,
                    }));
                })
                .await;

            manager.active.lock().unwrap().remove(&agent_owned);

            match result {
                LoginOutcome::Completed { .. } => {
                    let manual = config.cli_path(&agent_owned);
                    let env = probe_agent(&agent_owned, manual.as_deref()).await;
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "completed",
                        "env": env,
                    }));
                }
                LoginOutcome::Cancelled => {
                    emit(json!({
                        "agent": agent_owned,
                        "phase": "cancelled",
                        "messageCode": "login_cancelled",
                        "message": "Sign-in cancelled",
                    }));
                }
                LoginOutcome::Failed {
                    message,
                    message_code,
                    auth_url,
                } => {
                    let mut payload = json!({
                        "agent": agent_owned,
                        "phase": "failed",
                        "message": compact_text(&redact_sensitive(&message), 160),
                    });
                    if let Some(code) = message_code {
                        payload["messageCode"] = json!(code);
                    }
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

#[derive(Debug, PartialEq, Eq)]
pub enum LoginOutcome {
    Completed {
        auth_url: Option<String>,
    },
    Cancelled,
    Failed {
        message: String,
        message_code: Option<&'static str>,
        auth_url: Option<String>,
    },
}

pub async fn run_login_process(
    executable: &Path,
    args: &[String],
    max_duration: Duration,
    mut cancel_rx: oneshot::Receiver<()>,
    mut on_auth_url: impl FnMut(String),
) -> LoginOutcome {
    let mut cmd = Command::new(executable);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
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
            return LoginOutcome::Failed {
                message: format!("Failed to start sign-in process: {}", redact_sensitive(&e.to_string())),
                message_code: Some("login_failed"),
                auth_url: None,
            };
        }
    };

    let (line_tx, mut line_rx) = mpsc::channel::<String>(64);
    if let Some(stdout) = child.stdout.take() {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    drop(line_tx);

    let mut auth_url: Option<String> = None;
    let mut last_line: Option<String> = None;
    let mut handle_line = |line: String| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(url) = extract_auth_url(trimmed) {
            if auth_url.as_deref() != Some(url.as_str()) {
                auth_url = Some(url.clone());
                on_auth_url(url);
            }
        }
        last_line = Some(redact_sensitive(trimmed));
    };

    let deadline = tokio::time::Instant::now() + max_duration;
    let mut pipes_open = true;
    let exit_status = loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return LoginOutcome::Cancelled;
            }
            _ = tokio::time::sleep_until(deadline) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return LoginOutcome::Failed {
                    message: format!(
                        "Sign-in timed out ({} min). Retry or copy the command to sign in manually.",
                        (max_duration.as_secs() / 60).max(1)
                    ),
                    message_code: Some("login_timeout"),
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
        Ok(status) if status.success() => LoginOutcome::Completed { auth_url },
        Ok(status) => LoginOutcome::Failed {
            message: last_line.unwrap_or_else(|| {
                format!(
                    "Sign-in process exited (code {})",
                    status
                        .code()
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "unknown".into())
                )
            }),
            message_code: Some("login_exited"),
            auth_url,
        },
        Err(e) => LoginOutcome::Failed {
            message: format!(
                "Failed waiting for sign-in process: {}",
                redact_sensitive(&e.to_string())
            ),
            message_code: Some("login_failed"),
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
        let status = probe_agent("codex", Some(&missing.display().to_string())).await;
        assert_eq!(status.status, "invalid_path");
        assert_eq!(status.source, CliSource::Manual);
        assert_eq!(status.path, Some(missing.display().to_string()));
        assert!(status.version.is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn probes_single_agent_timeout_isolated() {
        // Use cmd.exe /C timeout or powershell? We'll invoke powershell directly for fake sleep.
        let ps = Path::new("powershell.exe");
        let res = run_capture_with_timeout(
            ps,
            &["-NoProfile", "-Command", "Start-Sleep -Seconds 5"],
            Duration::from_millis(250),
        )
        .await;
        assert!(res.is_err());
        assert!(res.unwrap_err().to_lowercase().contains("timed out"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn login_process_extracts_url_and_supports_cancel_and_completion() {
        let ps = Path::new("powershell.exe");
        let mut urls = Vec::new();
        let (_tx, rx) = oneshot::channel();
        let args = vec![
            "-NoProfile".into(),
            "-Command".into(),
            "Write-Output 'Open https://example.com/oauth?code=123'; exit 0".into(),
        ];
        let outcome = run_login_process(ps, &args, Duration::from_secs(5), rx, |u| urls.push(u)).await;
        assert_eq!(
            outcome,
            LoginOutcome::Completed {
                auth_url: Some("https://example.com/oauth?code=123".into())
            }
        );
        assert_eq!(urls, vec!["https://example.com/oauth?code=123"]);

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
        let cancelled =
            run_login_process(ps, &sleep_args, Duration::from_secs(5), cancel_rx, |_| {}).await;
        let _ = cancel_handle.await;
        assert_eq!(cancelled, LoginOutcome::Cancelled);
    }
}
