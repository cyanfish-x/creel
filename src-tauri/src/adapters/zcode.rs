use super::*;
use crate::agent::{zcode, CliSource};

mod quota;

pub struct ZCode;
const ID: &str = "zcode-desktop";

fn install_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::{enums::*, RegKey};
        let mut dirs = Vec::new();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                let Ok(root) = RegKey::predef(hive).open_subkey_with_flags(
                    r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
                    KEY_READ | view,
                ) else {
                    continue;
                };
                for name in root.enum_keys().flatten() {
                    let Ok(key) = root.open_subkey(&name) else {
                        continue;
                    };
                    let Ok(display) = key.get_value::<String, _>("DisplayName") else {
                        continue;
                    };
                    if !display
                        .split_whitespace()
                        .next()
                        .is_some_and(|v| v.eq_ignore_ascii_case("ZCode"))
                    {
                        continue;
                    }
                    if let Ok(location) = key.get_value::<String, _>("InstallLocation") {
                        dirs.push(PathBuf::from(location));
                    }
                }
            }
        }
        dirs
    }
    #[cfg(not(windows))]
    Vec::new()
}
impl AgentAdapter for ZCode {
    fn version_command(&self, path: &Path) -> Result<(PathBuf, Vec<String>), String> {
        let (cli, _) = zcode::assets(path)?;
        Ok((
            zcode::node()?,
            vec![
                cli.to_str().ok_or("Invalid CLI path")?.into(),
                "--version".into(),
            ],
        ))
    }
    fn fetch_usage<'a>(
        &'a self,
        _cwd: &'a Path,
        _manual_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(quota::fetch())
    }

    fn auth_probe_args(&self) -> &'static [&'static str] {
        &[]
    }

    fn id(&self) -> &str {
        ID
    }
    fn descriptor(&self) -> AgentDescriptor {
        AgentDescriptor {
            id: ID.into(),
            name: "ZCode".into(),
            icon: "zcode".into(),
            custom: false,
            default_permission_mode: zcode::DEFAULT_MODE.into(),
            permission_modes: zcode::permission_modes(),
            default_source: "zcode_desktop".into(),
            profiles: vec![ProfileDescriptor {
                id: "zcode_desktop".into(),
                channel: "desktop".into(),
                can_create: true,
                default_create: true,
                app_data_dir: None,
            }],
            cli: CliCommandsDescriptor {
                login: "ZCode Desktop".into(),
                install: None,
                install_alt: None,
                update: None,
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
                slash_commands: false,
                native_search: false,
                quota_usage: true,
                token_stats: true,
                self_install: false,
                self_update: false,
                supports_profiles: true,
                needs_history_cwd_for_stats: false,
            },
        }
    }
    fn resolve_manual_selection(&self, path: &Path) -> Result<PathBuf, String> {
        let exe = if path.is_dir() {
            path.join("ZCode.exe")
        } else {
            path.to_path_buf()
        };
        if !exe.is_absolute()
            || !exe.is_file()
            || !exe
                .file_name()
                .is_some_and(|x| x.eq_ignore_ascii_case("ZCode.exe"))
        {
            return Err("请选择 ZCode Desktop 的 ZCode.exe".into());
        }
        zcode::assets(&exe)?;
        Ok(exe)
    }
    fn resolve_executable_with(
        &self,
        manual: Option<&str>,
        path: Option<&OsStr>,
        local: Option<&OsStr>,
    ) -> Result<ResolvedCli, ResolveError> {
        if let Some(m) = manual.filter(|s| !s.trim().is_empty()) {
            return self
                .resolve_manual_selection(Path::new(m))
                .map(|path| ResolvedCli {
                    path,
                    source: CliSource::Manual,
                })
                .map_err(|message| ResolveError::InvalidPath {
                    path: Some(m.into()),
                    message,
                });
        }
        let dirs = local
            .map(|x| Path::new(x).join("Programs/ZCode"))
            .into_iter()
            .chain(std::env::var_os("ProgramFiles").map(|x| Path::new(&x).join("ZCode")))
            .chain(path.into_iter().flat_map(std::env::split_paths))
            .chain(std::iter::once_with(install_dirs).flatten());
        dirs.filter(|d| d.is_absolute())
            .find_map(|d| self.resolve_manual_selection(&d.join("ZCode.exe")).ok())
            .map(|path| ResolvedCli {
                path,
                source: CliSource::Auto,
            })
            .ok_or_else(|| ResolveError::NotFound {
                message: "未找到 ZCode Desktop，请手动选择 ZCode.exe".into(),
            })
    }
    fn query_catalog<'a>(
        &'a self,
        cwd: &'a Path,
        _: Option<String>,
        path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(zcode::query_catalog(cwd, path))
    }
    fn list_sessions<'a>(
        &'a self,
        cwd: &'a Path,
        path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(zcode::list(cwd, path))
    }
    fn load_session<'a>(
        &'a self,
        cwd: &'a Path,
        id: &'a str,
        _: Option<&'a str>,
        path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(zcode::load(cwd, id, path))
    }
    fn refresh_index(&self, app: &tauri::AppHandle, reload_list: bool) {
        zcode::index::schedule(app, reload_list);
    }
    fn token_batches(&self, cache: &HistoryCache) -> Vec<crate::token_stats::TokenBatch> {
        cache.zcode_index.batches()
    }
    fn on_cache_cleared(&self, cache: &HistoryCache) {
        cache.zcode_index.clear(cache.zcode_index_path());
    }
    fn on_session_invalidated(&self, cache: &HistoryCache, native_id: &str) {
        cache
            .zcode_index
            .invalidate(native_id, cache.zcode_index_path().as_deref());
    }
    fn search_with_cache<'a>(
        &'a self,
        ctx: SearchContext<'a>,
    ) -> BoxFuture<'a, Result<Vec<Value>, String>> {
        Box::pin(async move { Ok(zcode::index::search(ctx)) })
    }
    fn run_session<'a>(&'a self, req: RunRequest<'a>) -> BoxFuture<'a, Result<RunOutcome, String>> {
        Box::pin(zcode::run(req))
    }
}
