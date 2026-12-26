mod acp;
mod agy;
mod codex;

use crate::config::CustomAgentConfig;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::Future,
    path::Path,
    pin::Pin,
    sync::{Arc, OnceLock, RwLock},
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomLaunch {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionModeDescriptor {
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDescriptor {
    pub id: String,
    pub channel: String,
    pub can_create: bool,
    pub default_create: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_data_dir: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliCommandsDescriptor {
    pub login: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_alt: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    pub streaming: bool,
    pub cancel: bool,
    pub history_list: bool,
    pub history_load: bool,
    pub history_pagination: bool,
    pub models: bool,
    pub reasoning_effort: bool,
    pub approvals: bool,
    pub images: bool,
    pub skills: bool,
    pub steer: bool,
    pub structured_skill_input: bool,
    pub slash_commands: bool,
    pub native_search: bool,
    pub quota_usage: bool,
    pub token_stats: bool,
    pub self_install: bool,
    pub self_update: bool,
    pub supports_profiles: bool,
    pub needs_history_cwd_for_stats: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDescriptor {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub custom: bool,
    pub default_permission_mode: String,
    pub permission_modes: Vec<PermissionModeDescriptor>,
    pub default_source: String,
    pub profiles: Vec<ProfileDescriptor>,
    pub cli: CliCommandsDescriptor,
    pub capabilities: AgentCapabilities,
}

/// 分层 Agent 适配器契约（L1 核心 / L2 历史与模型 / L3 生态增强）。
pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> &str;
    fn descriptor(&self) -> AgentDescriptor;

    fn custom_launch(&self) -> Option<CustomLaunch> {
        None
    }

    fn resolve_app_data_dir(&self, _source: Option<&str>) -> Option<&'static str> {
        None
    }

    fn default_app_data_dir(&self) -> Option<&'static str> {
        None
    }

    fn is_standalone_cwd(&self, _path: &Path) -> bool {
        false
    }

    fn is_temp_sandbox_cwd(&self, _path: &Path) -> bool {
        false
    }

    fn install_script(&self) -> Option<&'static str> {
        None
    }

    fn list_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        let id = self.id().to_owned();
        Box::pin(async move { crate::agent::list(&id, cwd, manual_path).await })
    }

    fn load_session<'a>(
        &'a self,
        cwd: &'a Path,
        native_id: &'a str,
        app_data_dir: Option<&'a str>,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        let id = self.id().to_owned();
        Box::pin(async move {
            crate::agent::load(&id, cwd, native_id, app_data_dir, manual_path).await
        })
    }

    fn search_sessions<'a>(
        &'a self,
        _cwd: &'a Path,
        _term: &'a str,
        _manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_usage<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        let id = self.id().to_owned();
        Box::pin(async move { crate::agent::usage::fetch(&id, cwd, manual_path).await })
    }
}

pub struct AdapterRegistry {
    builtin: Vec<Arc<dyn AgentAdapter>>,
    custom: RwLock<Vec<Arc<dyn AgentAdapter>>>,
}

impl AdapterRegistry {
    pub fn builtin() -> Self {
        Self {
            builtin: vec![
                Arc::new(codex::CodexAdapter),
                Arc::new(agy::AgyAdapter),
            ],
            custom: RwLock::new(Vec::new()),
        }
    }

    pub fn is_builtin_id(&self, id: &str) -> bool {
        self.builtin.iter().any(|a| a.id() == id)
    }

    pub fn sync_custom_agents(&self, configs: &[CustomAgentConfig]) {
        let mut next: Vec<Arc<dyn AgentAdapter>> = Vec::new();
        for cfg in configs {
            if !cfg.enabled || self.is_builtin_id(&cfg.id) {
                continue;
            }
            next.push(Arc::new(acp::CustomAcpAdapter::new(cfg.clone())));
        }
        *self.custom.write().unwrap() = next;
    }

    fn snapshot(&self) -> Vec<Arc<dyn AgentAdapter>> {
        let mut list = self.builtin.clone();
        list.extend(self.custom.read().unwrap().iter().cloned());
        list
    }

    pub fn ids(&self) -> Vec<String> {
        self.snapshot()
            .into_iter()
            .map(|a| a.id().to_owned())
            .collect()
    }

    pub fn descriptors(&self) -> Vec<AgentDescriptor> {
        self.snapshot()
            .into_iter()
            .map(|a| a.descriptor())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn AgentAdapter>> {
        if let Some(found) = self.builtin.iter().find(|a| a.id() == id) {
            return Some(found.clone());
        }
        self.custom
            .read()
            .unwrap()
            .iter()
            .find(|a| a.id() == id)
            .cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    #[cfg(test)]
    pub fn resolve_app_data_dir(&self, agent: &str, source: Option<&str>) -> Option<&'static str> {
        self.get(agent)?.resolve_app_data_dir(source)
    }

    pub fn is_standalone_cwd(&self, path: &Path) -> bool {
        self.snapshot().iter().any(|a| a.is_standalone_cwd(path))
    }

    pub fn is_temp_sandbox_cwd(&self, path: &Path) -> bool {
        self.snapshot().iter().any(|a| a.is_temp_sandbox_cwd(path))
    }
}

static REGISTRY: OnceLock<AdapterRegistry> = OnceLock::new();

pub fn registry() -> &'static AdapterRegistry {
    REGISTRY.get_or_init(AdapterRegistry::builtin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_exposes_codex_and_agy_descriptors_with_capabilities() {
        let reg = AdapterRegistry::builtin();
        assert_eq!(reg.ids(), vec!["codex", "agy"]);
        assert!(reg.contains("codex"));
        assert!(reg.contains("agy"));
        assert!(!reg.contains("unknown"));

        let descs = reg.descriptors();
        assert_eq!(descs.len(), 2);

        let codex = &descs[0];
        assert_eq!(codex.id, "codex");
        assert!(!codex.custom);
        assert_eq!(codex.default_permission_mode, "read-only");
        assert_eq!(codex.default_source, "codex_cli");
        assert!(codex.capabilities.structured_skill_input);
        assert!(codex.capabilities.native_search);
        assert!(codex.capabilities.history_pagination);
        assert!(!codex.capabilities.self_update);
        assert!(!codex.capabilities.needs_history_cwd_for_stats);

        let agy = &descs[1];
        assert_eq!(agy.id, "agy");
        assert!(!agy.custom);
        assert_eq!(agy.default_permission_mode, "ask");
        assert_eq!(agy.default_source, "agy_cli");
        assert!(!agy.capabilities.structured_skill_input);
        assert!(!agy.capabilities.native_search);
        assert!(agy.capabilities.self_update);
        assert!(agy.capabilities.needs_history_cwd_for_stats);
        assert_eq!(agy.profiles.len(), 2);
        assert!(agy.profiles.iter().all(|p| p.can_create));
    }

    #[test]
    fn registry_delegates_standalone_and_sandbox_path_checks() {
        let reg = AdapterRegistry::builtin();
        assert!(reg.is_standalone_cwd(Path::new(
            r"C:\Users\Spring\Documents\Codex\2026-12-25\new-chat"
        )));
        assert!(!reg.is_standalone_cwd(Path::new(r"D:\dev_work\creel")));

        assert!(reg.is_temp_sandbox_cwd(Path::new(
            r"C:\Users\Spring\.gemini\antigravity\brain\abc\scratch\probe"
        )));
        assert!(!reg.is_temp_sandbox_cwd(Path::new(r"D:\dev_work\creel")));

        assert_eq!(
            reg.resolve_app_data_dir("agy", Some("agy_desktop")),
            Some(crate::agent::AGY_APP_DIR)
        );
        assert_eq!(
            reg.resolve_app_data_dir("agy", Some("agy_cli")),
            Some(crate::agent::AGY_CLI_DIR)
        );
        assert_eq!(reg.resolve_app_data_dir("codex", Some("codex_desktop")), None);
    }

    #[test]
    fn registry_hot_syncs_custom_acp_agents_and_protects_builtins() {
        let reg = AdapterRegistry::builtin();
        reg.sync_custom_agents(&[
            CustomAgentConfig {
                id: "codex".into(),
                name: "Shadow".into(),
                command: "C:\\fake.exe".into(),
                args: vec![],
                env: BTreeMap::new(),
                enabled: true,
            },
            CustomAgentConfig {
                id: "zcode".into(),
                name: "Zcode".into(),
                command: "C:\\zcode.exe".into(),
                args: vec!["acp".into()],
                env: BTreeMap::new(),
                enabled: true,
            },
            CustomAgentConfig {
                id: "disabled-agent".into(),
                name: "Disabled".into(),
                command: "C:\\disabled.exe".into(),
                args: vec![],
                env: BTreeMap::new(),
                enabled: false,
            },
        ]);

        assert_eq!(reg.ids(), vec!["codex", "agy", "zcode"]);
        let zcode = reg.get("zcode").unwrap();
        let desc = zcode.descriptor();
        assert!(desc.custom);
        assert_eq!(desc.name, "Zcode");
        assert!(!desc.capabilities.quota_usage);
        assert!(desc.capabilities.streaming);
        assert_eq!(zcode.custom_launch().unwrap().args, vec!["acp"]);
        assert!(!reg.contains("disabled-agent"));

        reg.sync_custom_agents(&[]);
        assert_eq!(reg.ids(), vec!["codex", "agy"]);
    }
}
