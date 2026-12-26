use super::{
    AgentAdapter, AgentCapabilities, AgentDescriptor, CliCommandsDescriptor, CustomLaunch,
    PermissionModeDescriptor, ProfileDescriptor,
};
use crate::config::CustomAgentConfig;

pub struct CustomAcpAdapter {
    config: CustomAgentConfig,
}

impl CustomAcpAdapter {
    pub fn new(config: CustomAgentConfig) -> Self {
        Self { config }
    }
}

impl AgentAdapter for CustomAcpAdapter {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn custom_launch(&self) -> Option<CustomLaunch> {
        Some(CustomLaunch {
            command: self.config.command.clone(),
            args: self.config.args.clone(),
            env: self.config.env.clone(),
        })
    }

    fn descriptor(&self) -> AgentDescriptor {
        AgentDescriptor {
            id: self.config.id.clone(),
            name: self.config.name.clone(),
            icon: "spark".into(),
            custom: true,
            default_permission_mode: "ask".into(),
            permission_modes: vec![PermissionModeDescriptor {
                value: "ask".into(),
                tone: None,
            }],
            default_source: self.config.id.clone(),
            profiles: vec![ProfileDescriptor {
                id: self.config.id.clone(),
                channel: "cli".into(),
                can_create: true,
                default_create: true,
                app_data_dir: None,
            }],
            cli: CliCommandsDescriptor {
                login: String::new(),
                update: None,
                install: None,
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
                skills: false,
                steer: false,
                structured_skill_input: false,
                slash_commands: true,
                native_search: false,
                quota_usage: false,
                token_stats: false,
                self_install: false,
                self_update: false,
                supports_profiles: false,
                needs_history_cwd_for_stats: false,
            },
        }
    }
}
