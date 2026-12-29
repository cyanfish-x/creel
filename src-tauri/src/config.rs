use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock},
};

pub const CONFIG_VERSION: u32 = 1;
pub const CONFIG_FILE: &str = "local-config.json";
pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 524_288_000;
pub const DEFAULT_MAX_AGE_DAYS: u32 = 30;

fn default_version() -> u32 {
    CONFIG_VERSION
}

fn default_max_total_bytes() -> Option<u64> {
    Some(DEFAULT_MAX_TOTAL_BYTES)
}

fn default_max_age_days() -> Option<u32> {
    Some(DEFAULT_MAX_AGE_DAYS)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct CliPathsConfig {
    pub paths: std::collections::BTreeMap<String, Option<String>>,
}

impl CliPathsConfig {
    pub fn get(&self, agent: &str) -> Option<&str> {
        let raw = self.paths.get(agent)?.as_deref()?;
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    pub fn set(&mut self, agent: &str, path: Option<String>) -> Result<(), String> {
        if !crate::adapters::registry().contains(agent) {
            return Err("Unknown agent".into());
        }
        let normalized = path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        self.paths.insert(agent.to_owned(), normalized);
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentsConfig {
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default = "default_max_total_bytes")]
    pub max_total_bytes: Option<u64>,
    #[serde(default = "default_max_age_days")]
    pub max_age_days: Option<u32>,
}

impl Default for AttachmentsConfig {
    fn default() -> Self {
        Self {
            dir: None,
            max_total_bytes: default_max_total_bytes(),
            max_age_days: default_max_age_days(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    Inherit,
    System,
    Manual,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    #[serde(default)]
    pub mode: ProxyMode,
    #[serde(default)]
    pub url: Option<String>,
}

pub fn normalize_proxy_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Proxy URL cannot be empty".into());
    }
    if trimmed.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '\'' | '"' | '`' | ';' | '$' | '|' | '&' | '<' | '>')
    }) {
        return Err("Proxy URL contains invalid characters".into());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let lower = with_scheme.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("socks5://") {
        r
    } else if let Some(r) = lower.strip_prefix("socks5h://") {
        r
    } else {
        return Err("Proxy URL must use http://, https://, or socks5://".into());
    };
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with(':') {
        return Err("Proxy URL must include a host".into());
    }
    Ok(with_scheme)
}

#[cfg(test)]
fn parse_reg_dword(val: &str) -> Option<u32> {
    let trimmed = val.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    }
}

#[cfg(any(windows, test))]
fn resolve_windows_proxy_server(enabled: bool, server: Option<&str>) -> Option<String> {
    if !enabled {
        return None;
    }
    let raw = server?.trim();
    if raw.is_empty() {
        return None;
    }
    let chosen = if raw.contains('=') {
        let mut https_val = None;
        let mut http_val = None;
        let mut socks_val = None;
        for part in raw.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "https" => https_val = Some(val.to_owned()),
                "http" => http_val = Some(val.to_owned()),
                "socks" => {
                    let with_scheme = if val.contains("://") {
                        val.to_owned()
                    } else {
                        format!("socks5://{val}")
                    };
                    socks_val = Some(with_scheme);
                }
                _ => {}
            }
        }
        https_val.or(http_val).or(socks_val)?
    } else {
        raw.to_owned()
    };
    normalize_proxy_url(&chosen).ok()
}

#[cfg(test)]
pub fn parse_windows_system_proxy(reg_output: &str) -> Option<String> {
    let mut enabled = false;
    let mut server: Option<String> = None;

    for line in reg_output.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("proxyenable") {
            if let Some(idx) = trimmed.find("REG_DWORD") {
                let val = trimmed[idx + "REG_DWORD".len()..].trim();
                enabled = parse_reg_dword(val).is_some_and(|n| n != 0);
            }
        } else if lower.starts_with("proxyserver") {
            if let Some(idx) = trimmed.find("REG_SZ") {
                let val = trimmed[idx + "REG_SZ".len()..].trim();
                if !val.is_empty() {
                    server = Some(val.to_owned());
                }
            }
        }
    }

    resolve_windows_proxy_server(enabled, server.as_deref())
}

#[cfg(windows)]
pub fn read_windows_system_proxy() -> Option<String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};

    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    let enabled = key.get_value::<u32, _>("ProxyEnable").unwrap_or(0) != 0;
    let server = key.get_value::<String, _>("ProxyServer").ok();
    resolve_windows_proxy_server(enabled, server.as_deref())
}

#[cfg(not(windows))]
pub fn read_windows_system_proxy() -> Option<String> {
    None
}

pub fn resolve_effective_proxy_with_system(
    cfg: &ProxyConfig,
    system_proxy: Option<&str>,
) -> Option<String> {
    match cfg.mode {
        ProxyMode::Inherit => None,
        ProxyMode::System => system_proxy.map(str::to_owned),
        ProxyMode::Manual => cfg
            .url
            .as_deref()
            .and_then(|raw| normalize_proxy_url(raw).ok()),
    }
}

pub fn resolve_effective_proxy(cfg: &ProxyConfig) -> Option<String> {
    match cfg.mode {
        ProxyMode::System => read_windows_system_proxy(),
        _ => resolve_effective_proxy_with_system(cfg, None),
    }
}

fn runtime_proxy_slot() -> &'static RwLock<ProxyConfig> {
    static SLOT: OnceLock<RwLock<ProxyConfig>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(ProxyConfig::default()))
}

pub fn set_runtime_proxy_config(cfg: ProxyConfig) {
    *runtime_proxy_slot().write().unwrap() = cfg;
}

pub fn current_effective_proxy() -> Option<String> {
    let cfg = runtime_proxy_slot().read().unwrap().clone();
    resolve_effective_proxy(&cfg)
}

pub fn apply_proxy_env(cmd: &mut tokio::process::Command, proxy_url: Option<&str>) {
    let Some(url) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    cmd.env("HTTP_PROXY", url)
        .env("HTTPS_PROXY", url)
        .env("ALL_PROXY", url)
        .env("http_proxy", url)
        .env("https_proxy", url)
        .env("all_proxy", url);
    if std::env::var_os("NO_PROXY").is_none() && std::env::var_os("no_proxy").is_none() {
        cmd.env("NO_PROXY", "localhost,127.0.0.1,::1")
            .env("no_proxy", "localhost,127.0.0.1,::1");
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomAgentConfig {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

pub fn normalize_custom_agent(mut cfg: CustomAgentConfig) -> Result<CustomAgentConfig, String> {
    cfg.id = cfg.id.trim().to_ascii_lowercase();
    cfg.name = cfg.name.trim().to_owned();
    cfg.command = cfg.command.trim().to_owned();
    cfg.args = cfg
        .args
        .into_iter()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
        .collect();
    if cfg.id.is_empty() || cfg.id.len() > 32 {
        return Err("Agent ID must be 1-32 characters".into());
    }
    let mut chars = cfg.id.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !first_ok || !rest_ok {
        return Err("Agent ID can only contain lowercase letters, digits, '-' and '_'".into());
    }
    if cfg.id == "all" || crate::adapters::registry().is_builtin_id(&cfg.id) {
        return Err("Agent ID conflicts with a built-in agent".into());
    }
    if cfg.name.is_empty() || cfg.name.chars().count() > 48 {
        return Err("Agent name must be 1-48 characters".into());
    }
    if cfg.command.is_empty() {
        return Err("Executable path or command cannot be empty".into());
    }
    Ok(cfg)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub cli_paths: CliPathsConfig,
    #[serde(default)]
    pub attachments: AttachmentsConfig,
    #[serde(default)]
    pub proxy: ProxyConfig,
    #[serde(default)]
    pub custom_agents: Vec<CustomAgentConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_mode: Option<String>,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            cli_paths: CliPathsConfig::default(),
            attachments: AttachmentsConfig::default(),
            proxy: ProxyConfig::default(),
            custom_agents: Vec::new(),
            close_mode: None,
        }
    }
}

#[derive(Clone)]
pub struct LocalConfigStore {
    path: Option<PathBuf>,
    state: Arc<Mutex<LocalConfig>>,
    write_lock: Arc<Mutex<()>>,
}

impl Default for LocalConfigStore {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl LocalConfigStore {
    pub fn in_memory() -> Self {
        Self {
            path: None,
            state: Arc::new(Mutex::new(LocalConfig::default())),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn with_dir(app_data_dir: PathBuf) -> Self {
        let path = app_data_dir.join(CONFIG_FILE);
        let config = load_from_disk(&path);
        Self {
            path: Some(path),
            state: Arc::new(Mutex::new(config)),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    #[cfg(test)]
    pub fn snapshot(&self) -> LocalConfig {
        self.state.lock().unwrap().clone()
    }

    pub fn cli_path(&self, agent: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .cli_paths
            .get(agent)
            .map(str::to_owned)
    }

    pub fn custom_agents(&self) -> Vec<CustomAgentConfig> {
        self.state.lock().unwrap().custom_agents.clone()
    }

    pub fn upsert_custom_agent(
        &self,
        raw: CustomAgentConfig,
    ) -> Result<Vec<CustomAgentConfig>, String> {
        let cfg = normalize_custom_agent(raw)?;
        let _write_guard = self.write_lock.lock().unwrap();
        let mut candidate = self.state.lock().unwrap().clone();
        if let Some(existing) = candidate
            .custom_agents
            .iter_mut()
            .find(|item| item.id == cfg.id)
        {
            *existing = cfg;
        } else {
            candidate.custom_agents.push(cfg);
        }
        if let Some(ref path) = self.path {
            save_to_disk(path, &candidate)?;
        }
        let list = candidate.custom_agents.clone();
        *self.state.lock().unwrap() = candidate;
        Ok(list)
    }

    pub fn remove_custom_agent(&self, id: &str) -> Result<Vec<CustomAgentConfig>, String> {
        let _write_guard = self.write_lock.lock().unwrap();
        let mut candidate = self.state.lock().unwrap().clone();
        candidate.custom_agents.retain(|item| item.id != id);
        if let Some(ref path) = self.path {
            save_to_disk(path, &candidate)?;
        }
        let list = candidate.custom_agents.clone();
        *self.state.lock().unwrap() = candidate;
        Ok(list)
    }

    pub fn attachments_config(&self) -> AttachmentsConfig {
        self.state.lock().unwrap().attachments.clone()
    }

    pub fn proxy_config(&self) -> ProxyConfig {
        self.state.lock().unwrap().proxy.clone()
    }

    pub fn set_proxy_config(&self, mode: ProxyMode, url: Option<String>) -> Result<ProxyConfig, String> {
        let _write_guard = self.write_lock.lock().unwrap();
        let mut guard = self.state.lock().unwrap();
        let normalized_url = match mode {
            ProxyMode::Manual => Some(normalize_proxy_url(url.as_deref().unwrap_or(""))?),
            ProxyMode::Inherit | ProxyMode::System => {
                // 非 manual 模式下保留既有合法 url（方便切回），忽略未校验草稿。
                guard
                    .proxy
                    .url
                    .as_deref()
                    .and_then(|raw| normalize_proxy_url(raw).ok())
            }
        };
        let next = ProxyConfig {
            mode,
            url: normalized_url,
        };
        let mut candidate = guard.clone();
        candidate.version = CONFIG_VERSION;
        candidate.proxy = next.clone();
        if let Some(file) = &self.path {
            save_to_disk(file, &candidate)?;
        }
        *guard = candidate;
        Ok(next)
    }

    pub fn close_mode(&self) -> Option<String> {
        self.state.lock().unwrap().close_mode.clone()
    }

    pub fn cache_close_mode(&self, mode: &str) -> Result<(), String> {
        let _write_guard = self.write_lock.lock().unwrap();
        let mut guard = self.state.lock().unwrap();
        if guard.close_mode.as_deref().unwrap_or("busy") == mode {
            return Ok(());
        }
        let mut candidate = guard.clone();
        candidate.close_mode = Some(mode.to_owned());
        if let Some(file) = &self.path {
            save_to_disk(file, &candidate)?;
        }
        *guard = candidate;
        Ok(())
    }

    pub fn set_attachments_dir(&self, dir: Option<String>) -> Result<(), String> {
        let normalized = dir
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty());
        let _write_guard = self.write_lock.lock().unwrap();
        let mut guard = self.state.lock().unwrap();
        let mut candidate = guard.clone();
        candidate.version = CONFIG_VERSION;
        candidate.attachments.dir = normalized;
        if let Some(file) = &self.path {
            save_to_disk(file, &candidate)?;
        }
        *guard = candidate;
        Ok(())
    }

    pub fn set_attachments_policy(
        &self,
        max_total_bytes: Option<u64>,
        max_age_days: Option<u32>,
    ) -> Result<(), String> {
        let _write_guard = self.write_lock.lock().unwrap();
        let mut guard = self.state.lock().unwrap();
        let mut candidate = guard.clone();
        candidate.version = CONFIG_VERSION;
        candidate.attachments.max_total_bytes = max_total_bytes;
        candidate.attachments.max_age_days = max_age_days;
        if let Some(file) = &self.path {
            save_to_disk(file, &candidate)?;
        }
        *guard = candidate;
        Ok(())
    }

    pub fn set_cli_path(&self, agent: &str, path: Option<String>) -> Result<(), String> {
        let _write_guard = self.write_lock.lock().unwrap();
        let next = {
            let mut guard = self.state.lock().unwrap();
            let mut candidate = guard.clone();
            candidate.version = CONFIG_VERSION;
            candidate.cli_paths.set(agent, path)?;
            if let Some(file) = &self.path {
                save_to_disk(file, &candidate)?;
            }
            *guard = candidate.clone();
            candidate
        };
        let _ = next;
        Ok(())
    }
}

fn load_from_disk(path: &Path) -> LocalConfig {
    let Ok(raw) = fs::read_to_string(path) else {
        return LocalConfig::default();
    };
    let Ok(parsed) = serde_json::from_str::<LocalConfig>(&raw) else {
        return LocalConfig::default();
    };
    if parsed.version != CONFIG_VERSION {
        return LocalConfig::default();
    }
    parsed
}

fn save_to_disk(path: &Path, config: &LocalConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create config directory: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(config).map_err(|e| format!("Failed to serialize config: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("Failed to write temporary config file: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Failed to save config file: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_atomic_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalConfigStore::with_dir(dir.path().to_path_buf());
        let initial = store.snapshot();
        assert_eq!(initial.version, 1);
        assert_eq!(initial.cli_paths.get("codex"), None);
        assert_eq!(initial.cli_paths.get("agy"), None);
        assert_eq!(initial.attachments.dir, None);
        assert_eq!(initial.attachments.max_total_bytes, Some(DEFAULT_MAX_TOTAL_BYTES));
        assert_eq!(initial.attachments.max_age_days, Some(DEFAULT_MAX_AGE_DAYS));

        store
            .set_cli_path("codex", Some("  C:\\Tools\\codex.exe  ".into()))
            .unwrap();
        assert_eq!(
            store.cli_path("codex").as_deref(),
            Some("C:\\Tools\\codex.exe")
        );
        assert!(dir.path().join(CONFIG_FILE).is_file());
        assert!(!dir.path().join("local-config.json.tmp").exists());

        let reloaded = LocalConfigStore::with_dir(dir.path().to_path_buf());
        assert_eq!(
            reloaded.cli_path("codex").as_deref(),
            Some("C:\\Tools\\codex.exe")
        );
        assert_eq!(reloaded.cli_path("agy"), None);

        reloaded.set_cli_path("codex", Some("   ".into())).unwrap();
        assert_eq!(reloaded.cli_path("codex"), None);

        let cleared = LocalConfigStore::with_dir(dir.path().to_path_buf());
        assert_eq!(cleared.cli_path("codex"), None);
    }

    #[test]
    fn rejects_unknown_agent() {
        let store = LocalConfigStore::in_memory();
        assert!(store.set_cli_path("other", Some("x".into())).is_err());
    }

    #[test]
    fn preserves_explicit_null_attachment_limits_and_defaults_omitted_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE);
        fs::write(
            &path,
            r#"{
                "version": 1,
                "cliPaths": { "agy": "D:\\bin\\agy.exe" },
                "attachments": { "dir": null, "maxTotalBytes": null, "maxAgeDays": null }
            }"#,
        )
        .unwrap();
        let store = LocalConfigStore::with_dir(dir.path().to_path_buf());
        let cfg = store.snapshot();
        assert_eq!(cfg.cli_paths.get("agy"), Some("D:\\bin\\agy.exe"));
        assert_eq!(cfg.attachments.max_total_bytes, None);
        assert_eq!(cfg.attachments.max_age_days, None);

        fs::write(&path, r#"{ "version": 1 }"#).unwrap();
        let defaulted = LocalConfigStore::with_dir(dir.path().to_path_buf()).snapshot();
        assert_eq!(
            defaulted.attachments.max_total_bytes,
            Some(DEFAULT_MAX_TOTAL_BYTES)
        );
        assert_eq!(defaulted.attachments.max_age_days, Some(DEFAULT_MAX_AGE_DAYS));
    }

    #[test]
    fn ignores_corrupt_or_future_version_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE);
        fs::write(&path, "{not-json").unwrap();
        assert_eq!(
            LocalConfigStore::with_dir(dir.path().to_path_buf()).snapshot(),
            LocalConfig::default()
        );

        fs::write(&path, r#"{ "version": 99, "cliPaths": { "codex": "x" } }"#).unwrap();
        assert_eq!(
            LocalConfigStore::with_dir(dir.path().to_path_buf()).snapshot(),
            LocalConfig::default()
        );
    }

    #[test]
    fn persists_attachments_dir_and_policy_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalConfigStore::with_dir(dir.path().to_path_buf());
        store
            .set_attachments_dir(Some("  D:\\creel-attachments  ".into()))
            .unwrap();
        store
            .set_attachments_policy(Some(200 * 1024 * 1024), Some(7))
            .unwrap();

        let reloaded = LocalConfigStore::with_dir(dir.path().to_path_buf());
        let att = reloaded.attachments_config();
        assert_eq!(att.dir.as_deref(), Some("D:\\creel-attachments"));
        assert_eq!(att.max_total_bytes, Some(200 * 1024 * 1024));
        assert_eq!(att.max_age_days, Some(7));

        reloaded.set_attachments_dir(Some("   ".into())).unwrap();
        reloaded.set_attachments_policy(None, None).unwrap();
        let cleared = LocalConfigStore::with_dir(dir.path().to_path_buf()).attachments_config();
        assert_eq!(cleared.dir, None);
        assert_eq!(cleared.max_total_bytes, None);
        assert_eq!(cleared.max_age_days, None);
    }

    #[test]
    fn validates_and_persists_proxy_config_and_parses_windows_registry() {
        assert_eq!(
            normalize_proxy_url("127.0.0.1:7890").unwrap(),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_url("socks5://127.0.0.1:1080").unwrap(),
            "socks5://127.0.0.1:1080"
        );
        assert!(normalize_proxy_url("   ").is_err());
        assert!(normalize_proxy_url("ftp://127.0.0.1:21").is_err());
        assert!(normalize_proxy_url("http://127.0.0.1:7890';calc").is_err());
        assert!(normalize_proxy_url("http://127.0.0.1:7890`whoami").is_err());
        assert!(normalize_proxy_url("http://127.0.0.1:7890$env:X").is_err());

        let reg_simple = r"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    127.0.0.1:7890
";
        assert_eq!(
            parse_windows_system_proxy(reg_simple),
            Some("http://127.0.0.1:7890".into())
        );

        let reg_leading_zero = r"
    ProxyEnable    REG_DWORD    0x00000001
    ProxyServer    REG_SZ    socks=socks5://127.0.0.1:1080
";
        assert_eq!(
            parse_windows_system_proxy(reg_leading_zero),
            Some("socks5://127.0.0.1:1080".into())
        );

        let reg_socks_bare = r"
    ProxyEnable    REG_DWORD    1
    ProxyServer    REG_SZ    socks=127.0.0.1:1081
";
        assert_eq!(
            parse_windows_system_proxy(reg_socks_bare),
            Some("socks5://127.0.0.1:1081".into())
        );

        let reg_multi = r"
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    http=127.0.0.1:8080;https=127.0.0.1:8443
";
        assert_eq!(
            parse_windows_system_proxy(reg_multi),
            Some("http://127.0.0.1:8443".into())
        );

        let reg_off = r"
    ProxyEnable    REG_DWORD    0x0
    ProxyServer    REG_SZ    127.0.0.1:7890
";
        assert_eq!(parse_windows_system_proxy(reg_off), None);

        let dir = tempfile::tempdir().unwrap();
        let store = LocalConfigStore::with_dir(dir.path().to_path_buf());
        let saved = store
            .set_proxy_config(ProxyMode::Manual, Some("127.0.0.1:7890".into()))
            .unwrap();
        assert_eq!(saved.mode, ProxyMode::Manual);
        assert_eq!(saved.url.as_deref(), Some("http://127.0.0.1:7890"));

        // 切到 system 模式传入未校验草稿时，不应覆盖既有合法 url。
        let sys_saved = store
            .set_proxy_config(ProxyMode::System, Some("ftp://bad';evil".into()))
            .unwrap();
        assert_eq!(sys_saved.mode, ProxyMode::System);
        assert_eq!(sys_saved.url.as_deref(), Some("http://127.0.0.1:7890"));

        let reloaded = LocalConfigStore::with_dir(dir.path().to_path_buf()).proxy_config();
        assert_eq!(reloaded, sys_saved);

        // 验证 apply_proxy_env 会注入大小写变量且补齐 localhost NO_PROXY。
        let mut cmd = tokio::process::Command::new("echo");
        apply_proxy_env(&mut cmd, Some("http://127.0.0.1:7890"));
        let envs: std::collections::HashMap<_, _> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().to_ascii_lowercase(),
                    v.map(|x| x.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(envs.get("http_proxy").and_then(|v| v.as_deref()), Some("http://127.0.0.1:7890"));
        assert_eq!(envs.get("https_proxy").and_then(|v| v.as_deref()), Some("http://127.0.0.1:7890"));
        assert_eq!(envs.get("all_proxy").and_then(|v| v.as_deref()), Some("http://127.0.0.1:7890"));
        if std::env::var_os("NO_PROXY").is_none() && std::env::var_os("no_proxy").is_none() {
            assert_eq!(
                envs.get("no_proxy").and_then(|v| v.as_deref()),
                Some("localhost,127.0.0.1,::1")
            );
        }
    }

    #[test]
    fn validates_and_persists_custom_acp_agents() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalConfigStore::with_dir(dir.path().to_path_buf());

        assert!(store
            .upsert_custom_agent(CustomAgentConfig {
                id: "codex".into(),
                name: "Conflict".into(),
                command: "C:\\a.exe".into(),
                args: vec![],
                env: Default::default(),
                enabled: true,
            })
            .is_err());

        assert!(store
            .upsert_custom_agent(CustomAgentConfig {
                id: "bad id!".into(),
                name: "Bad".into(),
                command: "C:\\a.exe".into(),
                args: vec![],
                env: Default::default(),
                enabled: true,
            })
            .is_err());

        let saved = store
            .upsert_custom_agent(CustomAgentConfig {
                id: "  ZCode-1 ".into(),
                name: " Zcode ".into(),
                command: " C:\\bin\\zcode.exe ".into(),
                args: vec![" acp ".into(), "   ".into()],
                env: Default::default(),
                enabled: true,
            })
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "zcode-1");
        assert_eq!(saved[0].name, "Zcode");
        assert_eq!(saved[0].args, vec!["acp"]);

        let reloaded = LocalConfigStore::with_dir(dir.path().to_path_buf()).custom_agents();
        assert_eq!(reloaded, saved);

        let after_rm = store.remove_custom_agent("zcode-1").unwrap();
        assert!(after_rm.is_empty());
    }
}
