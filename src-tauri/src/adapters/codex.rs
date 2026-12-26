use super::{
    AgentAdapter, AgentCapabilities, AgentDescriptor, BoxFuture, CliCommandsDescriptor,
    PermissionModeDescriptor, ProfileDescriptor,
};
use serde_json::Value;
use std::path::Path;

pub struct CodexAdapter;

fn is_yyyy_mm_dd(segment: &str) -> bool {
    let b = segment.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

/// 识别 Codex Desktop 自动生成的无项目沙箱目录，如 `<Documents>/Codex/2026-12-25/new-chat`。
pub(crate) fn is_codex_desktop_standalone_path(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if parts.len() < 4 {
        return false;
    }
    let n = parts.len();
    parts[n - 4] == "documents" && parts[n - 3] == "codex" && is_yyyy_mm_dd(&parts[n - 2])
}

impl AgentAdapter for CodexAdapter {
    fn id(&self) -> &str {
        "codex"
    }

    fn descriptor(&self) -> AgentDescriptor {
        AgentDescriptor {
            id: "codex".into(),
            name: "Codex".into(),
            icon: "codex".into(),
            custom: false,
            default_permission_mode: "read-only".into(),
            permission_modes: vec![
                PermissionModeDescriptor {
                    value: "read-only".into(),
                    tone: None,
                },
                PermissionModeDescriptor {
                    value: "on-request".into(),
                    tone: None,
                },
                PermissionModeDescriptor {
                    value: "auto".into(),
                    tone: None,
                },
                PermissionModeDescriptor {
                    value: "full".into(),
                    tone: Some("danger".into()),
                },
            ],
            default_source: "codex_cli".into(),
            profiles: vec![
                ProfileDescriptor {
                    id: "codex_cli".into(),
                    channel: "cli".into(),
                    can_create: true,
                    default_create: true,
                    app_data_dir: None,
                },
                ProfileDescriptor {
                    id: "codex_desktop".into(),
                    channel: "desktop".into(),
                    can_create: false,
                    default_create: false,
                    app_data_dir: None,
                },
            ],
            cli: CliCommandsDescriptor {
                login: "codex login".into(),
                update: None,
                install: Some(
                    r#"powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex""#
                        .into(),
                ),
                install_alt: Some("npm install -g @openai/codex".into()),
            },
            capabilities: AgentCapabilities {
                streaming: true,
                cancel: true,
                history_list: true,
                history_load: true,
                history_pagination: true,
                models: true,
                reasoning_effort: true,
                approvals: true,
                images: true,
                skills: true,
                steer: true,
                structured_skill_input: true,
                slash_commands: false,
                native_search: true,
                quota_usage: true,
                token_stats: true,
                self_install: cfg!(windows),
                self_update: false,
                supports_profiles: false,
                needs_history_cwd_for_stats: false,
            },
        }
    }

    fn is_standalone_cwd(&self, path: &Path) -> bool {
        is_codex_desktop_standalone_path(path)
    }

    fn install_script(&self) -> Option<&'static str> {
        Some("irm https://chatgpt.com/codex/install.ps1 | iex")
    }

    fn search_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        term: &'a str,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move { crate::agent::search_codex(cwd, term, manual_path).await })
    }
}
