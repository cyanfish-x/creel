use super::{
    AgentAdapter, AgentCapabilities, AgentDescriptor, CliCommandsDescriptor,
    PermissionModeDescriptor, ProfileDescriptor,
};
use std::path::Path;

pub struct AgyAdapter;

impl AgentAdapter for AgyAdapter {
    fn id(&self) -> &str {
        "agy"
    }

    fn descriptor(&self) -> AgentDescriptor {
        AgentDescriptor {
            id: "agy".into(),
            name: "Antigravity".into(),
            icon: "agy".into(),
            custom: false,
            default_permission_mode: "ask".into(),
            permission_modes: vec![
                PermissionModeDescriptor {
                    value: "ask".into(),
                    tone: None,
                },
                PermissionModeDescriptor {
                    value: "turbo".into(),
                    tone: Some("danger".into()),
                },
            ],
            default_source: "agy_cli".into(),
            profiles: vec![
                ProfileDescriptor {
                    id: "agy_cli".into(),
                    channel: "cli".into(),
                    can_create: true,
                    default_create: true,
                    app_data_dir: Some(crate::agent::AGY_CLI_DIR.into()),
                },
                ProfileDescriptor {
                    id: "agy_desktop".into(),
                    channel: "desktop".into(),
                    can_create: true,
                    default_create: false,
                    app_data_dir: Some(crate::agent::AGY_APP_DIR.into()),
                },
            ],
            cli: CliCommandsDescriptor {
                login: "agy login".into(),
                update: Some("agy update".into()),
                install: Some(
                    r#"powershell -ExecutionPolicy ByPass -c "irm https://antigravity.google/cli/install.ps1 | iex""#
                        .into(),
                ),
                install_alt: None,
            },
            capabilities: AgentCapabilities {
                streaming: true,
                cancel: true,
                history_list: true,
                history_load: true,
                history_pagination: false,
                models: true,
                reasoning_effort: true,
                approvals: true,
                images: true,
                skills: true,
                steer: false,
                structured_skill_input: false,
                slash_commands: true,
                native_search: false,
                quota_usage: true,
                token_stats: true,
                self_install: cfg!(windows),
                self_update: true,
                supports_profiles: true,
                needs_history_cwd_for_stats: true,
            },
        }
    }

    fn resolve_app_data_dir(&self, source: Option<&str>) -> Option<&'static str> {
        crate::agent::agy_dir_for_source(source)
    }

    fn default_app_data_dir(&self) -> Option<&'static str> {
        Some(crate::agent::AGY_CLI_DIR)
    }

    fn is_temp_sandbox_cwd(&self, path: &Path) -> bool {
        let slash = path
            .display()
            .to_string()
            .replace('\\', "/")
            .to_ascii_lowercase();
        (slash.contains("/.gemini/antigravity/brain/")
            || slash.contains("/.gemini/antigravity-cli/brain/"))
            && (slash.contains("/scratch/") || slash.ends_with("/scratch"))
    }

    fn install_script(&self) -> Option<&'static str> {
        Some("irm https://antigravity.google/cli/install.ps1 | iex")
    }
}
