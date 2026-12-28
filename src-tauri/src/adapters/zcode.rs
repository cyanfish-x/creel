use super::*;
use crate::agent::{zcode, CliSource};

pub struct ZCode;
const ID: &str = "zcode-desktop";

fn install_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let key =
            r"Microsoft\Windows\CurrentVersion\Uninstall\268ce9e6-a30b-5890-ad18-d4b3ebba5377";
        for hive in [
            r"HKCU\Software",
            r"HKLM\Software",
            r"HKLM\Software\WOW6432Node",
        ] {
            let Ok(out) = std::process::Command::new("reg.exe")
                .creation_flags(0x08000000)
                .args(["query", &format!("{hive}\\{key}"), "/v", "InstallLocation"])
                .output()
            else {
                continue;
            };
            if let Some((_, v)) = String::from_utf8_lossy(&out.stdout).split_once("REG_SZ") {
                let dir = PathBuf::from(v.trim());
                if dir.join("ZCode.exe").is_file() {
                    return Some(dir);
                }
            }
        }
    }
    None
}
impl AgentAdapter for ZCode {
    fn id(&self) -> &str {
        ID
    }
    fn descriptor(&self) -> AgentDescriptor {
        AgentDescriptor {
            id: ID.into(),
            name: "ZCode".into(),
            icon: "zcode".into(),
            custom: false,
            default_permission_mode: "guarded".into(),
            permission_modes: vec![PermissionModeDescriptor {
                value: "guarded".into(),
                tone: None,
            }],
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
                images: false,
                skills: false,
                steer: false,
                structured_skill_input: false,
                slash_commands: false,
                native_search: false,
                quota_usage: false,
                token_stats: false,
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
            .chain(install_dir());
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
    fn run_session<'a>(&'a self, req: RunRequest<'a>) -> BoxFuture<'a, Result<RunOutcome, String>> {
        Box::pin(zcode::run(req))
    }
}
