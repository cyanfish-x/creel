use super::{
    AgentAdapter, AgentCapabilities, AgentDescriptor, BoxFuture, CliCommandsDescriptor,
    LatestVersionSpec, PermissionModeDescriptor, ProfileDescriptor, SearchContext,
};
use crate::agent::{
    acp_runtime, approval, env, history, models, usage, HistoryCache, ResolveError, ResolvedCli,
    RunOutcome, RunRequest,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    path::Path,
};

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

    fn latest_version_spec(&self) -> Option<LatestVersionSpec> {
        #[cfg(all(windows, target_arch = "aarch64"))]
        const URL: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/windows_arm64.json";
        #[cfg(all(windows, not(target_arch = "aarch64")))]
        const URL: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/windows_amd64.json";
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        const URL: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/darwin_arm64.json";
        #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
        const URL: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/darwin_amd64.json";
        #[cfg(not(any(windows, target_os = "macos")))]
        const URL: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json";
        Some(LatestVersionSpec {
            url: URL,
            json_field: "version",
        })
    }

    fn resolve_executable_with(
        &self,
        manual_path: Option<&str>,
        path_var: Option<&OsStr>,
        local_app_data: Option<&OsStr>,
    ) -> Result<ResolvedCli, ResolveError> {
        acp_runtime::resolve_cli_executable_with(
            "agy",
            manual_path,
            path_var,
            local_app_data,
            Some(&["agy", "bin"]),
        )
    }

    fn parse_version(&self, stdout: &str, stderr: &str) -> Option<String> {
        env::default_parse_version("agy", stdout, stderr)
    }

    fn is_unsupported_login_output(&self, stdout: &str, stderr: &str) -> bool {
        let lower = format!("{stdout}\n{stderr}").to_lowercase();
        lower.contains("unexpected argument \"login\"")
            || lower.contains("unexpected argument 'login'")
            || lower.contains("unknown command \"login\"")
            || lower.contains("unknown command 'login'")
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
            let skip = approval::agy_skip_permissions(req.prompt.1["mode"].as_str());
            let mut child = acp_runtime::spawn_cli(
                "agy",
                req.cwd,
                req.app_data_dir,
                skip,
                req.manual_path,
            )?;
            acp_runtime::run(
                "agy",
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
        Box::pin(async move {
            let child = acp_runtime::spawn_cli("agy", cwd, None, false, manual_path)?;
            models::catalog_acp(
                child,
                cwd,
                model,
                models::AcpCatalogOptions {
                    enrich_agy_skills: true,
                    builtin_agy_modes: true,
                },
            )
            .await
        })
    }

    fn is_catalog_stale(&self, catalog: &Value) -> bool {
        !models::is_acp_fully_probed(catalog)
    }

    fn list_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move { history::list_agy(cwd, manual_path).await })
    }

    fn load_session<'a>(
        &'a self,
        cwd: &'a Path,
        native_id: &'a str,
        app_data_dir: Option<&'a str>,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            history::load_acp("agy", None, cwd, native_id, app_data_dir, manual_path, true).await
        })
    }

    fn search_with_cache<'a>(
        &'a self,
        ctx: SearchContext<'a>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let mut summaries = ctx.history_cache.cached_list("agy").unwrap_or_default();
            if summaries.is_empty() {
                let lock = ctx.history_cache.list_lock("agy");
                let _guard = lock.lock().await;
                if let Some(cached) = ctx.history_cache.cached_list("agy") {
                    summaries = cached;
                } else if let Ok(list) = crate::fetch_and_store_list(
                    ctx.state,
                    ctx.history_cache,
                    ctx.local_config,
                    "agy",
                    ctx.cwd,
                )
                .await
                {
                    summaries = list;
                }
            }
            let sources_snapshot: HashMap<String, String> = ctx
                .state
                .lock()
                .unwrap()
                .session_dirs
                .iter()
                .filter_map(|((a, id), dir)| (a == "agy").then(|| (id.clone(), dir.clone())))
                .collect();
            let stale = ctx.history_cache.stale_agy_sessions(&summaries, |s| {
                s["appDataDir"].as_str().map(str::to_owned).or_else(|| {
                    s["nativeId"]
                        .as_str()
                        .and_then(|id| sources_snapshot.get(id).cloned())
                })
            });
            if !stale.is_empty() {
                let updated_map: HashMap<String, i64> =
                    stale.iter().map(|(id, _, _, ts)| (id.clone(), *ts)).collect();
                let to_fetch: Vec<(String, String, Option<String>)> = stale
                    .into_iter()
                    .map(|(id, scwd, src, _)| (id, scwd, src))
                    .collect();
                let manual = ctx.local_config.cli_path("agy");
                if let Ok(fetched) =
                    history::cache_agy_texts(ctx.cwd, &to_fetch, manual.as_deref()).await
                {
                    let valid_ids: HashSet<String> = summaries
                        .iter()
                        .filter_map(|s| s["nativeId"].as_str().map(str::to_owned))
                        .collect();
                    ctx.history_cache
                        .store_agy_texts(fetched, &updated_map, &valid_ids);
                }
            }
            let text_map = ctx.history_cache.agy_text_map();
            Ok(history::search_agy_cache(&summaries, &text_map, ctx.query))
        })
    }

    fn fetch_usage<'a>(
        &'a self,
        _cwd: &'a Path,
        manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move { usage::fetch_agy(manual_path).await })
    }

    fn on_cache_cleared(&self, history_cache: &HistoryCache) {
        history_cache.clear_text_cache();
    }

    fn on_session_invalidated(&self, history_cache: &HistoryCache, native_id: &str) {
        history_cache.remove_text_entry(native_id);
    }
}
