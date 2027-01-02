//! 统一桌面任务通知服务。
//!
//! 所有助手链路（托管运行时 Codex / ZCode、旧链路 Antigravity / 外部 ACP）共用此单一入口：
//! - 统一前景抑制、短窗口去重/防刷屏、中英文文案、Agent 展示名与项目上下文；
//! - Windows Toast 放到 `spawn_blocking` 执行，失败时记录诊断日志并在 dev 态自动回退已注册 AUMID；
//! - 后台非前景态叠加任务栏闪烁（`request_user_attention`）兜底，防止系统专注助手吞掉提醒；
//! - 自动化后台验证模式（`verify_root().is_some()`）不弹系统 Toast、不闪烁任务栏，保持零干扰。

use crate::runtime::SessionEventHub;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, UserAttentionType};

/// 同会话同类事件的默认防抖合并窗口（毫秒）。
const COALESCE_WINDOW_MS: u64 = 1_500;
/// 通知正文副标题（命令/错误摘要）最大字符数。
const MAX_DETAIL_CHARS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TaskNoticeKind {
    ApprovalRequested,
    TurnCompleted,
    TurnFailed,
    BackgroundTaskCompleted,
    BackgroundTaskFailed,
    RuntimeDisconnected,
}

impl TaskNoticeKind {
    pub(crate) fn is_urgent(self) -> bool {
        matches!(
            self,
            Self::ApprovalRequested
                | Self::TurnFailed
                | Self::BackgroundTaskFailed
                | Self::RuntimeDisconnected
        )
    }

    pub(crate) fn status_text(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::ApprovalRequested, true) => "Task needs approval",
            (Self::ApprovalRequested, false) => "任务等待审批",
            (Self::TurnCompleted, true) => "Task completed",
            (Self::TurnCompleted, false) => "任务已完成",
            (Self::TurnFailed, true) => "Task failed",
            (Self::TurnFailed, false) => "任务执行失败",
            (Self::BackgroundTaskCompleted, true) => "Background task completed",
            (Self::BackgroundTaskCompleted, false) => "后台任务已完成",
            (Self::BackgroundTaskFailed, true) => "Background task failed",
            (Self::BackgroundTaskFailed, false) => "后台任务执行失败",
            (Self::RuntimeDisconnected, true) => "Agent disconnected",
            (Self::RuntimeDisconnected, false) => "助手连接已断开",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TaskNotice {
    pub session_id: String,
    pub agent: String,
    pub kind: TaskNoticeKind,
    pub project_name: Option<String>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormattedToast {
    pub title: String,
    pub line1: String,
    pub line2: Option<String>,
    pub urgent: bool,
}

/// 按 `(session_id, kind)` 做短窗口去重，避免并发子任务或连环事件刷屏。
#[derive(Default)]
pub(crate) struct NotificationGate {
    last_sent: Mutex<HashMap<(String, TaskNoticeKind), u64>>,
}

impl NotificationGate {
    pub(crate) fn should_notify(&self, session_id: &str, kind: TaskNoticeKind, now_ms: u64) -> bool {
        let mut map = self.last_sent.lock().unwrap();
        // 轻量清理过期条目，防止长驻进程内存缓慢增长。
        if map.len() > 256 {
            map.retain(|_, ts| now_ms.saturating_sub(*ts) < COALESCE_WINDOW_MS * 4);
        }
        let key = (session_id.to_owned(), kind);
        if let Some(&prev) = map.get(&key) {
            if now_ms.saturating_sub(prev) < COALESCE_WINDOW_MS {
                return false;
            }
        }
        map.insert(key, now_ms);
        true
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn project_name_from_path(path: &Path) -> Option<String> {
    let raw = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(raw.to_owned())
}

pub(crate) fn project_name_from_cwd(cwd: &str, is_no_project: bool) -> Option<String> {
    if is_no_project {
        return None;
    }
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return None;
    }
    project_name_from_path(Path::new(trimmed))
}

/// 清理错误/命令详情：去除内部 `[CREEL_ERR:...]` 前缀、折叠空白并按字符安全截断。
pub(crate) fn sanitize_detail(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("[CREEL_ERR:") {
        if let Some(end) = rest.find(']') {
            s = rest[end + 1..].trim();
        }
    }
    // 折叠换行为空格，仅保留单行可读摘要。
    let mut collapsed = String::with_capacity(s.len().min(MAX_DETAIL_CHARS + 8));
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws && !collapsed.is_empty() {
                collapsed.push(' ');
                prev_ws = true;
            }
        } else {
            collapsed.push(ch);
            prev_ws = false;
        }
    }
    let cleaned = collapsed.trim();
    if cleaned.is_empty() {
        return None;
    }
    let count = cleaned.chars().count();
    if count <= MAX_DETAIL_CHARS {
        Some(cleaned.to_owned())
    } else {
        let mut out: String = cleaned.chars().take(MAX_DETAIL_CHARS - 1).collect();
        out.push('…');
        Some(out)
    }
}

/// 从归一化审批事件 JSON 中提取一行简洁可读的操作摘要。
pub(crate) fn extract_approval_detail(approval: &Value) -> Option<String> {
    let detail = approval["detail"]
        .as_str()
        .and_then(sanitize_detail)
        .filter(|s| s != "null" && s != "{}");
    let title = approval["title"].as_str().and_then(sanitize_detail);
    match (title, detail) {
        (_, Some(d)) => Some(d),
        (Some(t), None) => Some(t),
        (None, None) => None,
    }
}

pub(crate) fn resolve_agent_display_name(agent_id: &str) -> String {
    if let Some(adapter) = crate::adapters::registry().get(agent_id) {
        let name = adapter.descriptor().name;
        if !name.trim().is_empty() {
            return name;
        }
    }
    match agent_id {
        "codex" => "Codex".to_owned(),
        "agy" => "Antigravity".to_owned(),
        "zcode-desktop" => "ZCode".to_owned(),
        other => other.to_owned(),
    }
}

pub(crate) fn format_toast(
    agent_display: &str,
    project_name: Option<&str>,
    kind: TaskNoticeKind,
    detail: Option<&str>,
    english: bool,
) -> FormattedToast {
    let title = match project_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(project) => format!("Creel · {agent_display} · {project}"),
        None => format!("Creel · {agent_display}"),
    };
    let line1 = kind.status_text(english).to_owned();
    let line2 = detail.and_then(sanitize_detail);
    FormattedToast {
        title,
        line1,
        line2,
        urgent: kind.is_urgent(),
    }
}

/// 从托管会话上下文（`SessionEventHub`）自动补全项目名并派发桌面通知。
pub(crate) fn dispatch_session(
    app: &AppHandle,
    session_id: &str,
    agent: &str,
    kind: TaskNoticeKind,
    detail: Option<&str>,
) {
    let project_name = app
        .try_state::<SessionEventHub>()
        .and_then(|hub| hub.session_project_name(session_id));
    dispatch(
        app,
        TaskNotice {
            session_id: session_id.to_owned(),
            agent: agent.to_owned(),
            kind,
            project_name,
            detail: detail.map(str::to_owned),
        },
    );
}

/// 统一桌面通知入口：前景抑制 → 去重门控 → 格式化 → 任务栏闪烁兜底 + Windows Toast。
pub(crate) fn dispatch(app: &AppHandle, notice: TaskNotice) {
    // 自动化后台验证模式不触发系统通知或任务栏闪烁；显式 --foreground 验证允许实测真实通知。
    let background_verify = crate::verify_root().is_some()
        && std::env::var("CREEL_VERIFY_FOREGROUND").as_deref() != Ok("1");
    if background_verify {
        return;
    }
    if crate::tray::window_foreground(app.clone()) {
        return;
    }
    if let Some(gate) = app.try_state::<NotificationGate>() {
        if !gate.should_notify(&notice.session_id, notice.kind, now_epoch_ms()) {
            return;
        }
    }

    let english = crate::tray::is_english(app);
    let agent_display = resolve_agent_display_name(&notice.agent);
    let formatted = format_toast(
        &agent_display,
        notice.project_name.as_deref(),
        notice.kind,
        notice.detail.as_deref(),
        english,
    );

    request_taskbar_attention(app, formatted.urgent);
    show_os_toast(app, notice.session_id, formatted);
}

fn request_taskbar_attention(app: &AppHandle, urgent: bool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let attention = if urgent {
        UserAttentionType::Critical
    } else {
        UserAttentionType::Informational
    };
    if let Err(err) = window.request_user_attention(Some(attention)) {
        eprintln!("[creel][notify] request_user_attention failed: {err}");
    }
}

#[cfg(windows)]
fn is_aumid_registered(app_id: &str) -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if hkcu
        .open_subkey(format!("Software\\Classes\\AppUserModelId\\{app_id}"))
        .is_ok()
    {
        return true;
    }
    if hkcu
        .open_subkey(format!(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\{app_id}"
        ))
        .is_ok()
    {
        return true;
    }
    // 开始菜单 Creel.lnk 由正式版安装器创建，只绑定正式版 AUMID，绝不代表 .debug / .verify 派生标识已注册。
    if !app_id.contains(".debug") {
        if let Some(app_data) = std::env::var_os("APPDATA") {
            let shortcut = Path::new(&app_data)
                .join("Microsoft\\Windows\\Start Menu\\Programs\\Creel.lnk");
            if shortcut.is_file() {
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
fn show_toast_with_aumid(
    app: AppHandle,
    aumid: &str,
    chat: String,
    formatted: &FormattedToast,
) -> std::result::Result<(), String> {
    use tauri::Emitter;
    let mut toast = tauri_winrt_notification::Toast::new(aumid)
        .title(&formatted.title)
        .text1(&formatted.line1);
    if let Some(ref line2) = formatted.line2 {
        toast = toast.text2(line2);
    }
    if formatted.urgent {
        toast = toast.duration(tauri_winrt_notification::Duration::Long);
    }
    toast
        .on_activated(move |_| {
            let _ = app.emit_to("main", "tray-select", &chat);
            crate::tray::restore(&app);
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn resolve_windows_aumid(
    primary_aumid: &str,
    is_dev: bool,
    is_registered: impl Fn(&str) -> bool,
) -> String {
    if is_registered(primary_aumid) {
        return primary_aumid.to_owned();
    }
    if is_dev {
        // debug 构建在 main.rs 中给 identifier 追加了 ".debug"（验证实例还追加 ".verify<pid>"），
        // 优先复用已安装的正式 AUMID（保留 Creel 应用名与图标），否则回退 PowerShell AUMID。
        if let Some((release_aumid, _)) = primary_aumid.split_once(".debug") {
            if !release_aumid.is_empty() && is_registered(release_aumid) {
                return release_aumid.to_owned();
            }
        }
        return tauri_winrt_notification::Toast::POWERSHELL_APP_ID.to_owned();
    }
    primary_aumid.to_owned()
}

#[cfg(windows)]
fn show_os_toast(app: &AppHandle, chat: String, formatted: FormattedToast) {
    let primary_aumid = app.config().identifier.clone();
    let app_for_task = app.clone();
    let is_dev = cfg!(debug_assertions) || tauri::is_dev();
    tauri::async_runtime::spawn_blocking(move || {
        let aumid = resolve_windows_aumid(&primary_aumid, is_dev, is_aumid_registered);
        if let Err(err) =
            show_toast_with_aumid(app_for_task.clone(), &aumid, chat.clone(), &formatted)
        {
            eprintln!("[creel][notify] WinRT Toast failed (aumid={aumid}): {err}");
            let fallback = tauri_winrt_notification::Toast::POWERSHELL_APP_ID;
            if is_dev && aumid != fallback {
                if let Err(fb_err) = show_toast_with_aumid(app_for_task, fallback, chat, &formatted)
                {
                    eprintln!(
                        "[creel][notify] WinRT Toast dev fallback failed (aumid={fallback}): {fb_err}"
                    );
                }
            }
        }
    });
}

#[cfg(not(windows))]
fn show_os_toast(_app: &AppHandle, _chat: String, _formatted: FormattedToast) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn format_toast_localizes_and_includes_project_and_detail() {
        let zh = format_toast(
            "Codex",
            Some("creel"),
            TaskNoticeKind::ApprovalRequested,
            Some("cargo test --manifest-path src-tauri/Cargo.toml"),
            false,
        );
        assert_eq!(zh.title, "Creel · Codex · creel");
        assert_eq!(zh.line1, "任务等待审批");
        assert_eq!(
            zh.line2.as_deref(),
            Some("cargo test --manifest-path src-tauri/Cargo.toml")
        );
        assert!(zh.urgent);

        let en = format_toast(
            "Antigravity",
            None,
            TaskNoticeKind::TurnCompleted,
            None,
            true,
        );
        assert_eq!(en.title, "Creel · Antigravity");
        assert_eq!(en.line1, "Task completed");
        assert_eq!(en.line2, None);
        assert!(!en.urgent);

        let bg_fail = format_toast(
            "ZCode",
            Some("demo"),
            TaskNoticeKind::BackgroundTaskFailed,
            None,
            false,
        );
        assert_eq!(bg_fail.title, "Creel · ZCode · demo");
        assert_eq!(bg_fail.line1, "后台任务执行失败");
        assert!(bg_fail.urgent);

        let disc = format_toast(
            "Codex",
            Some("creel"),
            TaskNoticeKind::RuntimeDisconnected,
            None,
            true,
        );
        assert_eq!(disc.line1, "Agent disconnected");
        assert!(disc.urgent);
    }

    #[test]
    fn sanitize_detail_strips_error_code_collapses_whitespace_and_truncates_utf8() {
        assert_eq!(
            sanitize_detail("[CREEL_ERR:SESSION_IN_USE]  This session\nis active\telsewhere "),
            Some("This session is active elsewhere".to_owned())
        );
        assert_eq!(sanitize_detail("   \n\t  "), None);
        assert_eq!(sanitize_detail("[CREEL_ERR:EMPTY]   "), None);

        let long_zh = "测试中文截断".repeat(30);
        let out = sanitize_detail(&long_zh).unwrap();
        assert_eq!(out.chars().count(), MAX_DETAIL_CHARS);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn extract_approval_detail_prefers_readable_detail_over_title() {
        let cmd = json!({
            "title": "Allow command execution",
            "detail": "git status\n--short"
        });
        assert_eq!(
            extract_approval_detail(&cmd).as_deref(),
            Some("git status --short")
        );

        let empty_detail = json!({
            "title": "Write",
            "detail": "{}"
        });
        assert_eq!(extract_approval_detail(&empty_detail).as_deref(), Some("Write"));

        let empty = json!({});
        assert_eq!(extract_approval_detail(&empty), None);
    }

    #[test]
    fn project_name_from_cwd_respects_no_project_flag() {
        assert_eq!(
            project_name_from_cwd(r"D:\dev_work\creel", false).as_deref(),
            Some("creel")
        );
        assert_eq!(project_name_from_cwd(r"D:\dev_work\creel", true), None);
        assert_eq!(project_name_from_cwd("   ", false), None);
    }

    #[test]
    fn notification_gate_coalesces_same_session_kind_only_within_window() {
        let gate = NotificationGate::default();
        assert!(gate.should_notify("chat-1", TaskNoticeKind::ApprovalRequested, 1_000));
        // 同会话同类在窗口内去重
        assert!(!gate.should_notify("chat-1", TaskNoticeKind::ApprovalRequested, 2_000));
        // 同会话不同类不被抑制
        assert!(gate.should_notify("chat-1", TaskNoticeKind::TurnFailed, 2_000));
        // 不同会话同类不被抑制
        assert!(gate.should_notify("chat-2", TaskNoticeKind::ApprovalRequested, 2_000));
        // 超过窗口后允许再次通知
        assert!(gate.should_notify("chat-1", TaskNoticeKind::ApprovalRequested, 2_600));
    }

    #[test]
    fn resolve_agent_display_name_maps_builtin_ids() {
        assert_eq!(resolve_agent_display_name("codex"), "Codex");
        assert_eq!(resolve_agent_display_name("agy"), "Antigravity");
        assert_eq!(resolve_agent_display_name("zcode-desktop"), "ZCode");
        assert_eq!(resolve_agent_display_name("custom-bot"), "custom-bot");
    }

    #[cfg(windows)]
    #[test]
    fn resolve_windows_aumid_handles_debug_suffix_and_fallback() {
        // 1. 主 AUMID 已注册时直接沿用
        assert_eq!(
            resolve_windows_aumid("dev.cyanfish.creel", false, |id| id == "dev.cyanfish.creel"),
            "dev.cyanfish.creel"
        );
        // 2. debug 构建（.debug 或 .debug.verify<pid> 未注册）但本机装有正式版时，复用正式版 AUMID
        assert_eq!(
            resolve_windows_aumid("dev.cyanfish.creel.debug", true, |id| {
                id == "dev.cyanfish.creel"
            }),
            "dev.cyanfish.creel"
        );
        assert_eq!(
            resolve_windows_aumid("dev.cyanfish.creel.debug.verify12345", true, |id| {
                id == "dev.cyanfish.creel"
            }),
            "dev.cyanfish.creel"
        );
        // 3. debug 构建且正式版也未安装时，回退 PowerShell AUMID，避免 Windows 静默丢弃
        assert_eq!(
            resolve_windows_aumid("dev.cyanfish.creel.debug", true, |_| false),
            tauri_winrt_notification::Toast::POWERSHELL_APP_ID
        );
        // 4. 正式构建始终保持主 AUMID
        assert_eq!(
            resolve_windows_aumid("dev.cyanfish.creel", false, |_| false),
            "dev.cyanfish.creel"
        );
    }

    #[test]
    fn session_hub_project_name_respects_no_project() {
        use crate::runtime::SessionMetadata;
        use crate::runtime_contract::Binding;

        let hub = SessionEventHub::default();
        hub.register_session(
            Binding {
                session_id: "chat-proj".into(),
                generation: "g1".into(),
            },
            json!({}),
            SessionMetadata {
                agent: "codex".into(),
                project: 0,
                cwd: r"D:\dev_work\creel".into(),
                is_no_project: false,
                native_id: None,
                source: None,
            },
        );
        hub.register_session(
            Binding {
                session_id: "chat-noproj".into(),
                generation: "g1".into(),
            },
            json!({}),
            SessionMetadata {
                agent: "codex".into(),
                project: 1,
                cwd: r"C:\Users\Spring\AppData\Roaming\Creel\no-project".into(),
                is_no_project: true,
                native_id: None,
                source: None,
            },
        );

        assert_eq!(hub.session_project_name("chat-proj").as_deref(), Some("creel"));
        assert_eq!(hub.session_project_name("chat-noproj"), None);
        assert_eq!(hub.session_project_name("chat-missing"), None);
    }
}
