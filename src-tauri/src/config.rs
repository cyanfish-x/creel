use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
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
#[serde(rename_all = "camelCase")]
pub struct CliPathsConfig {
    #[serde(default)]
    pub codex: Option<String>,
    #[serde(default)]
    pub agy: Option<String>,
}

impl CliPathsConfig {
    pub fn get(&self, agent: &str) -> Option<&str> {
        let raw = match agent {
            "codex" => self.codex.as_deref(),
            "agy" => self.agy.as_deref(),
            _ => None,
        }?;
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    pub fn set(&mut self, agent: &str, path: Option<String>) -> Result<(), String> {
        let normalized = path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        match agent {
            "codex" => self.codex = normalized,
            "agy" => self.agy = normalized,
            _ => return Err("Unknown agent".into()),
        }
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub cli_paths: CliPathsConfig,
    #[serde(default)]
    pub attachments: AttachmentsConfig,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            cli_paths: CliPathsConfig::default(),
            attachments: AttachmentsConfig::default(),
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

    pub fn attachments_config(&self) -> AttachmentsConfig {
        self.state.lock().unwrap().attachments.clone()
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
        assert_eq!(initial.cli_paths.codex, None);
        assert_eq!(initial.cli_paths.agy, None);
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
        assert_eq!(cfg.cli_paths.agy.as_deref(), Some("D:\\bin\\agy.exe"));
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
}
