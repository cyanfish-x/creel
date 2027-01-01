use serde::Serialize;
use serde_json::{json, Value};
use std::{
    env as std_env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    process::Command,
    sync::{mpsc, oneshot},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Stopped,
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

pub struct RunRequest<'a> {
    pub cwd: &'a Path,
    pub native: Option<&'a str>,
    pub app_data_dir: Option<&'a str>,
    pub manual_path: Option<&'a str>,
    pub prompt: (&'a str, &'a Value),
    pub images: &'a [PreparedImage],
    pub stop: oneshot::Receiver<()>,
    pub approvals: mpsc::Receiver<(String, String)>,
    pub steering: mpsc::Receiver<Steer>,
    pub on_sent: Box<dyn FnOnce(&str) + Send + 'a>,
    pub emit: Box<dyn Fn(Value) -> Result<()> + Send + 'a>,
}

pub(crate) fn is_windows_script_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "cmd" | "bat" | "ps1")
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

pub fn resolve_manual_selection(name: &str, selected: &Path) -> Result<PathBuf> {
    let adapter = crate::adapters::registry()
        .get(name)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    adapter.resolve_manual_selection(selected)
}

pub fn resolve_executable_with(
    name: &str,
    manual_path: Option<&str>,
    path_var: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    let Some(adapter) = crate::adapters::registry().get(name) else {
        return Err(ResolveError::NotFound {
            message: format!("[CREEL_ERR:CLI_NOT_FOUND:{name}] Unknown agent: {name}"),
        });
    };
    adapter.resolve_executable_with(manual_path, path_var, local_app_data)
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
    if let Some(root) = crate::verify_root() {
        if name == "codex" && std_env::var("CREEL_VERIFY_CODEX").as_deref() == Ok("fixture") {
            let path = root.join("desktop-codex.exe");
            if path.is_file() {
                return Ok(ResolvedCli { path, source: CliSource::Manual });
            }
        }
        return Err(ResolveError::NotFound {
            message: "后台界面验证未启用真实 CLI".into(),
        });
    }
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

// Windows 的 PATH 回退及桌面安装目录探测可能访问注册表，避免占用异步工作线程。
pub(crate) async fn locate_cli(
    name: &str,
    manual_path: Option<&str>,
) -> std::result::Result<ResolvedCli, ResolveError> {
    let name = name.to_owned();
    let path = manual_path.map(str::to_owned);
    tokio::task::spawn_blocking(move || resolve_executable(&name, path.as_deref()))
        .await
        .map_err(|e| ResolveError::NotFound { message: e.to_string() })?
}

pub(super) fn executable(name: &str, manual_path: Option<&str>) -> Result<PathBuf> {
    resolve_executable(name, manual_path)
        .map(|r| r.path)
        .map_err(|e| e.message().to_owned())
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

pub(crate) fn spawn_with_proxy(
    exe: &Path,
    args: &[&str],
    cwd: &Path,
    extra_env: &[(&str, &str)],
) -> Result<tokio::process::Child> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    crate::config::apply_proxy_env(
        &mut cmd,
        crate::config::current_effective_proxy().as_deref(),
    );
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())
}

pub(super) async fn write(stdin: &mut (impl AsyncWrite + Unpin), mut msg: Value) -> Result<()> {
    msg["jsonrpc"] = json!("2.0");
    let mut bytes = msg.to_string().into_bytes();
    bytes.push(b'\n');
    stdin.write_all(&bytes).await.map_err(|e| e.to_string())
}

pub(super) async fn encode_images_base64(images: &[PreparedImage]) -> Result<Vec<PreparedImage>> {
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

pub async fn run(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    app_data_dir: Option<&str>,
    manual_path: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    steering: mpsc::Receiver<Steer>,
    on_sent: impl FnOnce(&str) + Send,
    emit: impl Fn(Value) -> Result<()> + Send,
) -> Result<RunOutcome> {
    let adapter = crate::adapters::registry()
        .get(name)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    let req = RunRequest {
        cwd,
        native,
        app_data_dir,
        manual_path,
        prompt,
        images,
        stop,
        approvals,
        steering,
        on_sent: Box::new(on_sent),
        emit: Box::new(emit),
    };
    adapter.run_session(req).await
}

pub(crate) mod acp_pool;
pub(crate) mod acp_runtime;
mod activity;
pub(crate) mod agy_subagents;
pub(crate) mod approval;
pub(crate) mod codex_runtime;
mod diff;
pub mod env;
pub(crate) mod history;
mod history_cache;
pub(crate) mod models;
mod skills;
pub mod usage;
pub(crate) mod zcode;

pub use history_cache::HistoryCache;
pub use models::ModelCache;
pub use usage::UsageCache;

#[cfg(test)]
use activity::parse_activity as activity;
#[cfg(test)]
use approval::deny;
#[cfg(test)]
use codex_runtime::codex_npm_vendor_path;
#[cfg(test)]
fn spawn_args<'a>(
    agy: bool,
    app_data_dir: Option<&'a str>,
    skip_permissions: bool,
) -> Vec<&'a str> {
    if agy {
        acp_runtime::spawn_args(app_data_dir, skip_permissions)
    } else {
        codex_runtime::spawn_args()
    }
}
#[cfg(test)]
fn session(agy: bool, cwd: &Path, old: &Option<String>, mode: Option<&str>) -> Value {
    if agy {
        acp_runtime::session(cwd, old.as_deref())
    } else {
        codex_runtime::session(cwd, old.as_deref(), mode)
    }
}
#[cfg(test)]
fn delta(msg: &Value) -> Option<&str> {
    codex_runtime::delta(msg).or_else(|| acp_runtime::delta(msg))
}
#[cfg(test)]
fn build_user_input(agy: bool, text: &str, choice: &Value) -> Value {
    build_user_input_with_images(agy, text, choice, &[])
}
#[cfg(test)]
fn build_user_input_with_images(
    agy: bool,
    text: &str,
    choice: &Value,
    images: &[PreparedImage],
) -> Value {
    if agy {
        acp_runtime::build_user_input_with_images(text, images)
    } else {
        codex_runtime::build_user_input_with_images(text, choice, images)
    }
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
    pipes: (impl tokio::io::AsyncWrite + Unpin, impl tokio::io::AsyncRead + Unpin),
) -> Result<RunOutcome> {
    let mut committed = None;
    let outcome = exchange_with_images(
        name,
        cwd,
        native.as_deref(),
        prompt,
        &[],
        stop,
        approvals,
        mpsc::channel(1).1,
        |id| {
            committed = Some(id.to_owned());
        },
        emit,
        pipes,
    )
    .await;
    if let Some(id) = committed {
        *native = Some(id);
    }
    outcome
}
#[cfg(test)]
async fn exchange_with_images(
    name: &str,
    cwd: &Path,
    native: Option<&str>,
    prompt: (&str, &Value),
    images: &[PreparedImage],
    stop: oneshot::Receiver<()>,
    approvals: mpsc::Receiver<(String, String)>,
    steering: mpsc::Receiver<Steer>,
    on_sent: impl FnOnce(&str),
    emit: impl Fn(Value) -> Result<()>,
    pipes: (impl tokio::io::AsyncWrite + Unpin, impl tokio::io::AsyncRead + Unpin),
) -> Result<RunOutcome> {
    if name == "codex" {
        codex_runtime::exchange_with_images(
            cwd, native, prompt, images, stop, approvals, steering, on_sent, emit, pipes,
        )
        .await
    } else {
        acp_runtime::exchange_with_images(
            name, cwd, native, prompt, images, stop, approvals, on_sent, emit, pipes,
        )
        .await
    }
}

#[cfg(test)]
mod tests;
