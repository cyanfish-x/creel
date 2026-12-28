mod acp;
mod agy;
mod codex;
mod zcode;

use crate::{
    agent::{
        acp_runtime, history, models, HistoryCache, ResolveError, ResolvedCli, RunOutcome,
        RunRequest,
    },
    config::{CustomAgentConfig, LocalConfigStore},
    Shared,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, OnceLock, RwLock},
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatestVersionSpec {
    pub url: &'static str,
    pub json_field: &'static str,
}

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

pub struct SearchContext<'a> {
    pub state: &'a Shared,
    pub history_cache: &'a HistoryCache,
    pub local_config: &'a LocalConfigStore,
    pub cwd: &'a Path,
    pub query: &'a str,
}

/// 分层 Agent 适配器契约（L1 核心 / L2 历史与模型 / L3 生态增强）。
/// 默认实现遵循标准 ACP 协议 + Creel 扩展，具体适配器只需覆写自身差异。
pub trait AgentAdapter: Send + Sync {
    fn version_command(&self, path: &Path) -> Result<(PathBuf, Vec<String>), String> {
        Ok((path.to_path_buf(), vec!["--version".into()]))
    }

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

    fn latest_version_spec(&self) -> Option<LatestVersionSpec> {
        None
    }

    fn resolve_manual_selection(&self, selected: &Path) -> Result<PathBuf, String> {
        acp_runtime::resolve_cli_manual_selection(selected)
    }

    fn resolve_executable_with(
        &self,
        manual_path: Option<&str>,
        path_var: Option<&OsStr>,
        local_app_data: Option<&OsStr>,
    ) -> Result<ResolvedCli, ResolveError> {
        acp_runtime::resolve_cli_executable_with(
            self.id(),
            manual_path,
            path_var,
            local_app_data,
            None,
        )
    }

    fn auth_probe_args(&self) -> &'static [&'static str] {
        &["login", "--status"]
    }

    fn parse_version(&self, stdout: &str, stderr: &str) -> Option<String> {
        crate::agent::env::default_parse_version(self.id(), stdout, stderr)
    }

    fn is_unsupported_login_output(&self, _stdout: &str, _stderr: &str) -> bool {
        false
    }

    fn parse_auth_status(
        &self,
        success: bool,
        _stdout: &str,
        _stderr: &str,
    ) -> (bool, Option<String>, Option<String>, Option<String>) {
        if success {
            (
                true,
                Some("unknown".into()),
                Some("Signed in".into()),
                None,
            )
        } else {
            (false, None, Some("Not signed in".into()), None)
        }
    }

    fn run_session<'a>(
        &'a self,
        req: RunRequest<'a>,
    ) -> BoxFuture<'a, Result<RunOutcome, String>> {
        let id = self.id().to_owned();
        let launch = self.custom_launch();
        Box::pin(async move {
            let mut child = match launch {
                Some(ref spec) => acp_runtime::spawn_custom(&id, spec, req.cwd)?,
                None => acp_runtime::spawn_cli(
                    &id,
                    req.cwd,
                    req.app_data_dir,
                    false,
                    req.manual_path,
                )?,
            };
            acp_runtime::run(
                &id,
                req.cwd,
                req.native,
                &mut child,
                req.prompt,
                req.images,
                req.stop,
                req.approvals,
                req.on_sent,
                req.emit,
            )
            .await
        })
    }

    fn query_catalog<'a>(
        &'a self,
        cwd: &'a Path,
        model: Option<String>,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        let id = self.id().to_owned();
        let launch = self.custom_launch();
        Box::pin(async move {
            let child = match launch {
                Some(ref spec) => acp_runtime::spawn_custom(&id, spec, cwd)?,
                None => acp_runtime::spawn_cli(&id, cwd, None, false, manual_path)?,
            };
            models::catalog_acp(child, cwd, model, models::AcpCatalogOptions::default()).await
        })
    }

    fn is_catalog_stale(&self, _catalog: &Value) -> bool {
        false
    }

    fn list_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        let id = self.id().to_owned();
        let launch = self.custom_launch();
        Box::pin(async move { history::list_acp(&id, launch.as_ref(), cwd, manual_path).await })
    }

    fn load_session<'a>(
        &'a self,
        cwd: &'a Path,
        native_id: &'a str,
        app_data_dir: Option<&'a str>,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        let id = self.id().to_owned();
        let launch = self.custom_launch();
        Box::pin(async move {
            history::load_acp(&id, launch.as_ref(), cwd, native_id, app_data_dir, manual_path, false)
                .await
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

    fn search_with_cache<'a>(
        &'a self,
        _ctx: SearchContext<'a>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_usage<'a>(
        &'a self,
        _cwd: &'a Path,
        _manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async { Err("Usage is not supported by this agent".into()) })
    }

    fn refresh_index(&self, _app: &tauri::AppHandle, _reload_list: bool) {}

    fn token_batches(&self, _cache: &HistoryCache) -> Vec<crate::token_stats::TokenBatch> {
        Vec::new()
    }

    fn on_cache_cleared(&self, _history_cache: &HistoryCache) {}

    fn on_session_invalidated(&self, _history_cache: &HistoryCache, _native_id: &str) {}
}

pub struct AdapterRegistry {
    builtin: Vec<Arc<dyn AgentAdapter>>,
    custom: RwLock<Vec<Arc<dyn AgentAdapter>>>,
}

impl AdapterRegistry {
    pub fn builtin() -> Self {
        Self {
            builtin: vec![Arc::new(codex::CodexAdapter), Arc::new(agy::AgyAdapter), Arc::new(zcode::ZCode)],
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

    pub fn all(&self) -> Vec<Arc<dyn AgentAdapter>> {
        let mut list = self.builtin.clone();
        list.extend(self.custom.read().unwrap().iter().cloned());
        list
    }

    pub fn ids(&self) -> Vec<String> {
        self.all().into_iter().map(|a| a.id().to_owned()).collect()
    }

    pub fn descriptors(&self) -> Vec<AgentDescriptor> {
        self.all().into_iter().map(|a| a.descriptor()).collect()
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
        self.all().iter().any(|a| a.is_standalone_cwd(path))
    }

    pub fn is_temp_sandbox_cwd(&self, path: &Path) -> bool {
        self.all().iter().any(|a| a.is_temp_sandbox_cwd(path))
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
        assert_eq!(reg.ids(), vec!["codex", "agy", "zcode-desktop"]);
        assert!(reg.contains("codex"));
        assert!(reg.contains("agy"));
        assert!(!reg.contains("unknown"));

        let descs = reg.descriptors();
        assert_eq!(descs.len(), 3);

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

        assert_eq!(reg.ids(), vec!["codex", "agy", "zcode-desktop", "zcode"]);
        let zcode = reg.get("zcode").unwrap();
        let desc = zcode.descriptor();
        assert!(desc.custom);
        assert_eq!(desc.name, "Zcode");
        assert!(!desc.capabilities.quota_usage);
        assert!(desc.capabilities.streaming);
        assert!(zcode.latest_version_spec().is_none());
        assert!(reg.get("codex").unwrap().latest_version_spec().is_some());
        assert!(reg.get("agy").unwrap().latest_version_spec().is_some());
        assert_eq!(zcode.custom_launch().unwrap().args, vec!["acp"]);
        assert!(!reg.contains("disabled-agent"));

        reg.sync_custom_agents(&[]);
        assert_eq!(reg.ids(), vec!["codex", "agy", "zcode-desktop"]);
    }
}
