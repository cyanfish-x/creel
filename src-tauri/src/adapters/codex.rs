use super::{
    AgentAdapter, AgentCapabilities, AgentDescriptor, BoxFuture, CliCommandsDescriptor,
    LatestVersionSpec, PermissionModeDescriptor, ProfileDescriptor, SearchContext,
};
use crate::agent::{
    codex_runtime, env, history, models, usage, HistoryCache, ResolveError, ResolvedCli,
    RunOutcome, RunRequest,
};
use serde_json::Value;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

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

    fn latest_version_spec(&self) -> Option<LatestVersionSpec> {
        Some(LatestVersionSpec {
            url: "https://registry.npmjs.org/@openai/codex/latest",
            json_field: "version",
        })
    }

    fn resolve_manual_selection(&self, selected: &Path) -> Result<PathBuf, String> {
        codex_runtime::resolve_manual_selection(selected)
    }

    fn resolve_executable_with(
        &self,
        manual_path: Option<&str>,
        path_var: Option<&OsStr>,
        local_app_data: Option<&OsStr>,
    ) -> Result<ResolvedCli, ResolveError> {
        codex_runtime::resolve_executable_with(manual_path, path_var, local_app_data)
    }

    fn auth_probe_args(&self) -> &'static [&'static str] {
        &["login", "status"]
    }

    fn parse_version(&self, stdout: &str, stderr: &str) -> Option<String> {
        env::default_parse_version("codex", stdout, stderr)
    }

    fn parse_auth_status(
        &self,
        success: bool,
        stdout: &str,
        stderr: &str,
    ) -> (bool, Option<String>, Option<String>, Option<String>) {
        if !success {
            return (false, None, Some("Not signed in".into()), None);
        }
        let lower = format!("{stdout}\n{stderr}").to_lowercase();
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
        (
            true,
            Some("unknown".into()),
            Some("Signed in".into()),
            None,
        )
    }

    fn run_session<'a>(
        &'a self,
        req: RunRequest<'a>,
    ) -> BoxFuture<'a, Result<RunOutcome, String>> {
        Box::pin(async move {
            codex_runtime::run(
                req.cwd,
                req.native,
                req.manual_path,
                req.prompt,
                req.images,
                req.stop,
                req.approvals,
                req.steering,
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
        Box::pin(async move { models::catalog_codex(cwd, model, manual_path).await })
    }

    fn list_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move { history::list_codex(cwd, manual_path).await })
    }

    fn load_session<'a>(
        &'a self,
        cwd: &'a Path,
        native_id: &'a str,
        _app_data_dir: Option<&'a str>,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move { history::load_codex(cwd, native_id, manual_path).await })
    }

    fn search_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        term: &'a str,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move { history::search_codex(cwd, term, manual_path).await })
    }

    fn search_with_cache<'a>(
        &'a self,
        ctx: SearchContext<'a>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move {
            if let Some(cached) = ctx.history_cache.get_codex_search(ctx.query) {
                return Ok(cached);
            }
            let manual = ctx.local_config.cli_path("codex");
            let items = history::search_codex(ctx.cwd, ctx.query, manual.as_deref()).await?;
            ctx.history_cache.put_codex_search(ctx.query, items.clone());
            Ok(items)
        })
    }

    fn fetch_usage<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move { usage::fetch_codex(cwd, manual_path).await })
    }

    fn on_cache_cleared(&self, history_cache: &HistoryCache) {
        history_cache.clear_search_cache();
    }

    fn on_session_invalidated(&self, history_cache: &HistoryCache, _native_id: &str) {
        history_cache.clear_search_cache();
    }
}
