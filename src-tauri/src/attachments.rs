use crate::config::AttachmentsConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs as stdfs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ATTACHMENTS_PER_TURN: usize = 10;
pub const MAX_TURN_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
pub const ORPHAN_GRACE_SECS: u64 = 24 * 60 * 60;
pub const CUSTOM_SUBDIR_NAME: &str = "creel-attachments";

const INDEX_FILE: &str = "index.json";
const INDEX_VERSION: u32 = 1;
const ALLOWED_EXTS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentMeta {
    pub id: String,
    pub path: String,
    pub mime: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAttachment {
    pub meta: AttachmentMeta,
    pub canonical_path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub dir: String,
    pub is_default: bool,
    pub total_bytes: u64,
    pub file_count: u64,
    pub orphan_bytes: u64,
    pub orphan_count: u64,
    pub max_total_bytes: Option<u64>,
    pub max_age_days: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CleanupResult {
    pub removed_files: u64,
    pub freed_bytes: u64,
    pub stats: StorageStats,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct DiskIndex {
    version: u32,
    turns: HashMap<String, HashMap<usize, Vec<AttachmentMeta>>>,
}

struct StoreInner {
    dir: PathBuf,
    canonical_dir: PathBuf,
    index: DiskIndex,
}

enum StoreState {
    Ready(StoreInner),
    Unavailable { dir: Option<PathBuf>, reason: String },
}

#[derive(Clone)]
pub struct AttachmentStore {
    state: Arc<Mutex<StoreState>>,
}

struct ScannedFile {
    path: PathBuf,
    id: String,
    size: u64,
    modified: SystemTime,
    is_tmp: bool,
    referenced: bool,
}

impl AttachmentStore {
    pub fn with_dir(dir: PathBuf) -> Self {
        let state = match init_dir(&dir) {
            Ok((canonical_dir, index)) => StoreState::Ready(StoreInner {
                dir,
                canonical_dir,
                index,
            }),
            Err(reason) => StoreState::Unavailable {
                dir: Some(dir),
                reason,
            },
        };
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            state: Arc::new(Mutex::new(StoreState::Unavailable {
                dir: None,
                reason: reason.into(),
            })),
        }
    }

    pub fn current_dir(&self) -> Option<PathBuf> {
        match &*self.state.lock().unwrap() {
            StoreState::Ready(inner) => Some(inner.dir.clone()),
            StoreState::Unavailable { dir, .. } => dir.clone(),
        }
    }

    #[cfg(test)]
    pub fn save_bytes(&self, bytes: &[u8], name: Option<String>) -> Result<AttachmentMeta, String> {
        self.save_bytes_with_policy(bytes, name, None)
    }

    pub fn save_bytes_with_policy(
        &self,
        bytes: &[u8],
        name: Option<String>,
        policy: Option<&AttachmentsConfig>,
    ) -> Result<AttachmentMeta, String> {
        if bytes.is_empty() {
            return Err("[CREEL_ERR:ATTACHMENT_EMPTY] Image content is empty.".into());
        }
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err("[CREEL_ERR:ATTACHMENT_TOO_LARGE] Single image exceeds the 10 MB limit.".into());
        }
        let (ext, mime) = detect_image_format(bytes)
            .ok_or_else(|| "[CREEL_ERR:ATTACHMENT_UNSUPPORTED_FORMAT] Only PNG, JPEG, WebP, or GIF images are supported.".to_owned())?;

        let clean_name = name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .map(|n| {
                n.chars()
                    .take(120)
                    .filter(|c| !c.is_control())
                    .collect::<String>()
            })
            .filter(|n| !n.is_empty());

        let mut guard = self.state.lock().unwrap();
        let inner = ready_inner_mut(&mut guard)?;
        stdfs::create_dir_all(&inner.dir).map_err(|e| format!("Attachment folder unavailable: {e}"))?;

        let id = generate_id(bytes);
        let file_name = format!("{id}.{ext}");
        let dest = inner.dir.join(&file_name);

        if dest.is_file() {
            // 同内容哈希去重复用，刷新 mtime 避免刚重发的旧图在随后配额清理中被优先淘汰。
            if let Ok(file) = stdfs::OpenOptions::new().write(true).open(&dest) {
                let _ = file.set_modified(SystemTime::now());
            }
        } else {
            let tmp = inner.dir.join(format!("{file_name}.tmp"));
            stdfs::write(&tmp, bytes).map_err(|e| format!("Failed to save image: {e}"))?;
            if let Err(e) = stdfs::rename(&tmp, &dest) {
                let _ = stdfs::remove_file(&tmp);
                return Err(format!("Failed to write image: {e}"));
            }
        }

        if let Some(cfg) = policy {
            if cfg.max_total_bytes.is_some() || cfg.max_age_days.is_some() {
                let _ = cleanup_locked(inner, "expired", cfg, Some(&id), SystemTime::now());
            }
        }

        let canonical = stdfs::canonicalize(&dest).unwrap_or(dest);
        let display_path = allow_attachment_path(&canonical);

        Ok(AttachmentMeta {
            id,
            path: display_path,
            mime: mime.to_owned(),
            size: bytes.len() as u64,
            name: clean_name,
            missing: false,
        })
    }

    pub fn delete_unreferenced(&self, id: &str) -> Result<bool, String> {
        validate_id(id)?;
        let mut guard = self.state.lock().unwrap();
        let inner = ready_inner_mut(&mut guard)?;
        if is_id_referenced(&inner.index, id) {
            return Ok(false);
        }
        let mut removed = false;
        for (ext, _) in ALLOWED_EXTS {
            let candidate = inner.dir.join(format!("{id}.{ext}"));
            if candidate.is_file() {
                if let Ok(canon) = stdfs::canonicalize(&candidate) {
                    if canon.starts_with(&inner.canonical_dir) {
                        stdfs::remove_file(&canon)
                            .map_err(|e| format!("Failed to delete temporary image: {e}"))?;
                        removed = true;
                    }
                }
            }
        }
        Ok(removed)
    }

    pub fn resolve_by_id(&self, id: &str) -> Result<ResolvedAttachment, String> {
        validate_id(id)?;
        let guard = self.state.lock().unwrap();
        let inner = ready_inner(&guard)?;
        let (canon, mime, size) = locate_by_id(&inner.dir, &inner.canonical_dir, id)?;
        let display_path = allow_attachment_path(&canon);
        Ok(ResolvedAttachment {
            meta: AttachmentMeta {
                id: id.to_owned(),
                path: display_path,
                mime: mime.to_owned(),
                size,
                name: None,
                missing: false,
            },
            canonical_path: canon,
        })
    }

    pub fn resolve_for_send(&self, ids: &[String]) -> Result<Vec<ResolvedAttachment>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if ids.len() > MAX_ATTACHMENTS_PER_TURN {
            return Err(format!(
                "[CREEL_ERR:ATTACHMENT_COUNT_LIMIT:{MAX_ATTACHMENTS_PER_TURN}] At most {MAX_ATTACHMENTS_PER_TURN} images can be sent in a single message."
            ));
        }
        let guard = self.state.lock().unwrap();
        let inner = ready_inner(&guard)?;
        let mut out = Vec::with_capacity(ids.len());
        let mut total_bytes: usize = 0;
        let mut seen = HashSet::new();

        for id in ids {
            validate_id(id)?;
            if !seen.insert(id.as_str()) {
                continue;
            }
            let (canon, mime, size) = locate_by_id(&inner.dir, &inner.canonical_dir, id)?;
            total_bytes = total_bytes.saturating_add(size as usize);
            if total_bytes > MAX_TURN_ATTACHMENT_BYTES {
                return Err("[CREEL_ERR:ATTACHMENT_TOTAL_TOO_LARGE] Total image size in a single message exceeds the 20 MB limit.".into());
            }
            let display_path = allow_attachment_path(&canon);
            let meta = AttachmentMeta {
                id: id.clone(),
                path: display_path,
                mime: mime.to_owned(),
                size,
                name: None,
                missing: false,
            };
            out.push(ResolvedAttachment {
                meta,
                canonical_path: canon,
            });
        }
        Ok(out)
    }

    pub fn record_turn(
        &self,
        agent: &str,
        native_id: &str,
        turn_index: usize,
        metas: &[AttachmentMeta],
    ) -> Result<(), String> {
        if metas.is_empty() || native_id.trim().is_empty() {
            return Ok(());
        }
        let mut guard = self.state.lock().unwrap();
        let inner = ready_inner_mut(&mut guard)?;
        let key = session_key(agent, native_id);
        let entry = inner.index.turns.entry(key).or_default();
        entry.insert(
            turn_index,
            metas
                .iter()
                .map(|m| {
                    let mut cloned = m.clone();
                    cloned.missing = false;
                    cloned
                })
                .collect(),
        );
        save_index(&inner.dir, &inner.index)
    }

    pub fn fork_turns(&self, agent: &str, from: &str, to: &str, keep: usize) -> Result<(), String> {
        let mut guard = self.state.lock().unwrap();
        let inner = ready_inner_mut(&mut guard)?;
        if let Some(mut refs) = inner.index.turns.get(&session_key(agent, from)).cloned() {
            refs.retain(|index, _| *index < keep);
            inner.index.turns.insert(session_key(agent, to), refs);
            save_index(&inner.dir, &inner.index)?;
        }
        Ok(())
    }

    pub fn hydrate_loaded_turns(&self, agent: &str, native_id: &str, loaded: &mut Value) {
        let Some(turns) = loaded["turns"].as_array_mut() else {
            return;
        };
        let guard = self.state.lock().unwrap();
        let Ok(inner) = ready_inner(&guard) else {
            return;
        };
        let key = session_key(agent, native_id);
        let indexed = inner.index.turns.get(&key);

        for (idx, turn) in turns.iter_mut().enumerate() {
            let mut hydrated: Vec<AttachmentMeta> = Vec::new();
            let mut seen_ids = HashSet::new();

            if let Some(metas) = indexed.and_then(|m| m.get(&idx)) {
                for m in metas {
                    if !seen_ids.insert(m.id.clone()) {
                        continue;
                    }
                    hydrated.push(refresh_meta(&inner.dir, &inner.canonical_dir, m));
                }
            }

            if let Some(raw_paths) = turn.get("rawImagePaths").and_then(Value::as_array) {
                for p in raw_paths.iter().filter_map(Value::as_str) {
                    if let Some(meta) = meta_from_controlled_path(&inner.canonical_dir, p) {
                        if seen_ids.insert(meta.id.clone()) {
                            hydrated.push(meta);
                        }
                    }
                }
            }

            if let Some(obj) = turn.as_object_mut() {
                obj.remove("rawImagePaths");
                if !hydrated.is_empty() {
                    obj.insert("images".to_owned(), json!(hydrated));
                }
            }
        }
    }

    pub fn stats(
        &self,
        default_dir: &Path,
        policy: &AttachmentsConfig,
    ) -> Result<StorageStats, String> {
        self.stats_at(default_dir, policy, SystemTime::now())
    }

    pub fn stats_at(
        &self,
        default_dir: &Path,
        policy: &AttachmentsConfig,
        now: SystemTime,
    ) -> Result<StorageStats, String> {
        let guard = self.state.lock().unwrap();
        let inner = ready_inner(&guard)?;
        Ok(compute_stats(inner, default_dir, policy, now))
    }

    pub fn cleanup(
        &self,
        mode: &str,
        default_dir: &Path,
        policy: &AttachmentsConfig,
    ) -> Result<CleanupResult, String> {
        self.cleanup_at(mode, default_dir, policy, None, SystemTime::now())
    }

    pub fn cleanup_at(
        &self,
        mode: &str,
        default_dir: &Path,
        policy: &AttachmentsConfig,
        protected_id: Option<&str>,
        now: SystemTime,
    ) -> Result<CleanupResult, String> {
        let mut guard = self.state.lock().unwrap();
        let inner = ready_inner_mut(&mut guard)?;
        let (removed_files, freed_bytes) = cleanup_locked(inner, mode, policy, protected_id, now)?;
        let stats = compute_stats(inner, default_dir, policy, now);
        Ok(CleanupResult {
            removed_files,
            freed_bytes,
            stats,
        })
    }

    /// 跨盘安全迁移附件与索引到目标目录，并在失败时完整回滚新目录、保持旧目录不变。
    pub fn migrate_to<F>(
        &self,
        target_dir: &Path,
        default_dir: &Path,
        policy: &AttachmentsConfig,
        persist_config: F,
    ) -> Result<StorageStats, String>
    where
        F: FnOnce(Option<String>) -> Result<(), String>,
    {
        if is_filesystem_root(target_dir) {
            return Err("[CREEL_ERR:STORAGE_ROOT_FORBIDDEN] Cannot use a drive root directly as the attachment storage folder.".into());
        }

        let mut guard = self.state.lock().unwrap();
        match &mut *guard {
            StoreState::Unavailable { dir: old_dir, .. } => {
                // 原自定义目录已不可访问（如移动盘拔出），允许直接重绑/恢复到目标目录。
                if let Some(prev) = old_dir {
                    if paths_overlap(prev, target_dir) {
                        return Err("[CREEL_ERR:STORAGE_DIR_CONFLICT] The new folder cannot be the same as, or inside/containing, the current attachment folder.".into());
                    }
                }
                let (target_canon, index) = init_writable_dir(target_dir)?;
                let is_default = same_path(&target_canon, default_dir);
                let persist_val = (!is_default).then(|| crate::fs::clean_display_path(&target_canon));
                persist_config(persist_val)?;
                let new_inner = StoreInner {
                    dir: target_canon.clone(),
                    canonical_dir: target_canon,
                    index,
                };
                let stats = compute_stats(&new_inner, default_dir, policy, SystemTime::now());
                *guard = StoreState::Ready(new_inner);
                Ok(stats)
            }
            StoreState::Ready(inner) => {
                if paths_overlap(&inner.dir, target_dir)
                    || paths_overlap(&inner.canonical_dir, target_dir)
                {
                    return Err("[CREEL_ERR:STORAGE_DIR_CONFLICT] The new folder cannot be the same as, or inside/containing, the current attachment folder.".into());
                }

                let target_existed = target_dir.exists();
                if target_existed && !target_dir.is_dir() {
                    return Err("[CREEL_ERR:STORAGE_NOT_DIR] Target path is not a folder.".into());
                }
                let (target_canon, _) = init_writable_dir(target_dir)?;
                if paths_overlap(&inner.canonical_dir, &target_canon) {
                    if !target_existed {
                        let _ = stdfs::remove_dir(&target_canon);
                    }
                    return Err("[CREEL_ERR:STORAGE_DIR_CONFLICT] The new folder cannot be the same as, or inside/containing, the current attachment folder.".into());
                }

                let old_dir = inner.dir.clone();
                let old_index_path = old_dir.join(INDEX_FILE);
                let files_to_migrate = collect_migratable_files(&old_dir)?;
                let mut copied_files: Vec<PathBuf> = Vec::new();
                let mut old_image_files: Vec<PathBuf> = Vec::new();
                let mut old_tmp_files: Vec<PathBuf> = Vec::new();

                for (src_path, file_name, expected_size, is_tmp) in files_to_migrate {
                    if is_tmp {
                        old_tmp_files.push(src_path);
                        continue;
                    }
                    let dst_path = target_canon.join(&file_name);
                    if let Err(e) = copy_and_verify(&src_path, &dst_path, expected_size) {
                        rollback_migration(&copied_files, None, &target_canon, !target_existed);
                        return Err(format!("Failed to copy attachment file: {e}"));
                    }
                    copied_files.push(dst_path);
                    old_image_files.push(src_path);
                }

                let migrated_index = rewrite_index_paths(&inner.index, &target_canon);
                let new_index_path = target_canon.join(INDEX_FILE);
                if let Err(e) = save_index(&target_canon, &migrated_index) {
                    rollback_migration(&copied_files, Some(&new_index_path), &target_canon, !target_existed);
                    return Err(e);
                }
                if let Err(e) = verify_index_file(&new_index_path) {
                    rollback_migration(&copied_files, Some(&new_index_path), &target_canon, !target_existed);
                    return Err(e);
                }

                let is_default = same_path(&target_canon, default_dir);
                let persist_val = (!is_default).then(|| crate::fs::clean_display_path(&target_canon));
                if let Err(e) = persist_config(persist_val) {
                    rollback_migration(&copied_files, Some(&new_index_path), &target_canon, !target_existed);
                    return Err(e);
                }

                inner.dir = target_canon.clone();
                inner.canonical_dir = target_canon;
                inner.index = migrated_index;
                for p in &copied_files {
                    let _ = allow_attachment_path(p);
                }

                // 持久化与内存句柄均已切换成功，再尽力清理旧目录文件。
                for p in old_image_files {
                    let _ = stdfs::remove_file(p);
                }
                for p in old_tmp_files {
                    let _ = stdfs::remove_file(p);
                }
                if old_index_path.is_file() {
                    let _ = stdfs::remove_file(old_index_path);
                }

                Ok(compute_stats(inner, default_dir, policy, SystemTime::now()))
            }
        }
    }
}

fn ready_inner(state: &StoreState) -> Result<&StoreInner, String> {
    match state {
        StoreState::Ready(inner) => Ok(inner),
        StoreState::Unavailable { reason, .. } => Err(reason.clone()),
    }
}

fn ready_inner_mut(state: &mut StoreState) -> Result<&mut StoreInner, String> {
    match state {
        StoreState::Ready(inner) => Ok(inner),
        StoreState::Unavailable { reason, .. } => Err(reason.clone()),
    }
}

fn session_key(agent: &str, native_id: &str) -> String {
    format!("{agent}:{native_id}")
}

fn init_dir(dir: &Path) -> Result<(PathBuf, DiskIndex), String> {
    stdfs::create_dir_all(dir).map_err(|e| format!("Failed to initialize attachment folder: {e}"))?;
    let canonical = stdfs::canonicalize(dir).map_err(|e| format!("Failed to resolve attachment folder: {e}"))?;
    let index = load_index(dir);
    Ok((canonical, index))
}

fn init_writable_dir(dir: &Path) -> Result<(PathBuf, DiskIndex), String> {
    let (canonical, index) = init_dir(dir)?;
    verify_dir_writable(&canonical)?;
    Ok((canonical, index))
}

fn verify_dir_writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(".creel-write-test.tmp");
    stdfs::write(&probe, b"ok").map_err(|e| format!("Target folder is not writable: {e}"))?;
    let _ = stdfs::remove_file(&probe);
    Ok(())
}

pub fn is_filesystem_root(path: &Path) -> bool {
    path.parent().is_none()
}

fn normalize_cmp_path(path: &Path) -> String {
    let cleaned = crate::fs::clean_display_path(path);
    let trimmed = cleaned.trim_end_matches(['\\', '/']);
    #[cfg(windows)]
    {
        trimmed.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        if trimmed.is_empty() && cleaned.starts_with('/') {
            "/".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let ca = stdfs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = stdfs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    normalize_cmp_path(&ca) == normalize_cmp_path(&cb)
}

pub fn paths_overlap(a: &Path, b: &Path) -> bool {
    let na = normalize_cmp_path(a);
    let nb = normalize_cmp_path(b);
    if na == nb {
        return true;
    }
    #[cfg(windows)]
    let sep = '\\';
    #[cfg(not(windows))]
    let sep = '/';
    let a_prefix = if na.ends_with(sep) {
        na.clone()
    } else {
        format!("{na}{sep}")
    };
    let b_prefix = if nb.ends_with(sep) {
        nb.clone()
    } else {
        format!("{nb}{sep}")
    };
    nb.starts_with(&a_prefix) || na.starts_with(&b_prefix)
}

/// 解析用户选择的自定义附件文件夹：禁止根目录；非空且不含 `index.json` 时自动定位到 `creel-attachments` 子目录。
pub fn resolve_target_attachments_dir(selected: &Path) -> Result<PathBuf, String> {
    if is_filesystem_root(selected) {
        return Err("不能直接选择磁盘根目录作为附件存储目录".into());
    }
    if selected.exists() && !selected.is_dir() {
        return Err("[CREEL_ERR:STORAGE_NOT_DIR] Selected path is not a folder.".into());
    }
    let has_index = selected.join(INDEX_FILE).is_file();
    let is_non_empty = stdfs::read_dir(selected)
        .ok()
        .and_then(|mut it| it.next())
        .is_some();
    if is_non_empty && !has_index {
        Ok(selected.join(CUSTOM_SUBDIR_NAME))
    } else {
        Ok(selected.to_path_buf())
    }
}

fn collect_migratable_files(dir: &Path) -> Result<Vec<(PathBuf, String, u64, bool)>, String> {
    let entries = stdfs::read_dir(dir).map_err(|e| format!("Failed to read old attachment folder: {e}"))?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if file_name == INDEX_FILE {
            continue;
        }
        if file_name.ends_with(".tmp") {
            out.push((path, file_name, 0, true));
            continue;
        }
        if is_managed_image_path(&path).is_some() {
            let size = stdfs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            out.push((path, file_name, size, false));
        }
    }
    Ok(out)
}

fn copy_and_verify(src: &Path, dst: &Path, expected_size: u64) -> Result<(), String> {
    let copied = stdfs::copy(src, dst).map_err(|e| e.to_string())?;
    let actual_size = stdfs::metadata(dst).map(|m| m.len()).map_err(|e| e.to_string())?;
    if copied != expected_size || actual_size != expected_size {
        let _ = stdfs::remove_file(dst);
        return Err("Copied file size mismatch.".into());
    }
    Ok(())
}

fn rewrite_index_paths(index: &DiskIndex, target_canon: &Path) -> DiskIndex {
    let mut cloned = index.clone();
    cloned.version = INDEX_VERSION;
    for turns in cloned.turns.values_mut() {
        for metas in turns.values_mut() {
            for meta in metas.iter_mut() {
                if validate_id(&meta.id).is_ok() {
                    if let Ok((canon, mime, size)) = locate_by_id(target_canon, target_canon, &meta.id) {
                        meta.path = crate::fs::clean_display_path(&canon);
                        meta.mime = mime.to_owned();
                        meta.size = size;
                        meta.missing = false;
                        continue;
                    }
                }
                if let Some(ext) = ALLOWED_EXTS
                    .iter()
                    .find(|(_, m)| *m == meta.mime)
                    .map(|(e, _)| *e)
                {
                    meta.path = crate::fs::clean_display_path(&target_canon.join(format!("{}.{ext}", meta.id)));
                }
            }
        }
    }
    cloned
}

fn verify_index_file(path: &Path) -> Result<(), String> {
    let bytes = stdfs::read(path).map_err(|e| format!("Failed to verify new attachment index: {e}"))?;
    let parsed: DiskIndex =
        serde_json::from_slice(&bytes).map_err(|e| format!("New attachment index is corrupted: {e}"))?;
    if parsed.version != INDEX_VERSION {
        return Err("New attachment index version mismatch.".into());
    }
    Ok(())
}

fn rollback_migration(
    copied_files: &[PathBuf],
    new_index_path: Option<&Path>,
    target_dir: &Path,
    remove_dir_if_empty: bool,
) {
    for p in copied_files {
        let _ = stdfs::remove_file(p);
    }
    if let Some(idx) = new_index_path {
        let _ = stdfs::remove_file(idx);
    }
    if remove_dir_if_empty {
        let _ = stdfs::remove_dir(target_dir);
    }
}

fn is_managed_image_path(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    validate_id(stem).ok()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    ALLOWED_EXTS.iter().any(|(e, _)| *e == ext).then(|| stem.to_owned())
}

fn scan_dir_files(dir: &Path, index: &DiskIndex) -> Vec<ScannedFile> {
    let Ok(entries) = stdfs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file_name == INDEX_FILE {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let size = meta.len();
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if file_name.ends_with(".tmp") {
            out.push(ScannedFile {
                path,
                id: String::new(),
                size,
                modified,
                is_tmp: true,
                referenced: false,
            });
            continue;
        }
        if let Some(id) = is_managed_image_path(&path) {
            let referenced = is_id_referenced(index, &id);
            out.push(ScannedFile {
                path,
                id,
                size,
                modified,
                is_tmp: false,
                referenced,
            });
        }
    }
    out
}

fn age_secs(modified: SystemTime, now: SystemTime) -> u64 {
    now.duration_since(modified).map(|d| d.as_secs()).unwrap_or(0)
}

fn compute_stats(
    inner: &StoreInner,
    default_dir: &Path,
    policy: &AttachmentsConfig,
    now: SystemTime,
) -> StorageStats {
    let files = scan_dir_files(&inner.dir, &inner.index);
    let mut total_bytes = 0u64;
    let mut file_count = 0u64;
    let mut orphan_bytes = 0u64;
    let mut orphan_count = 0u64;

    for f in files {
        if f.is_tmp {
            orphan_bytes = orphan_bytes.saturating_add(f.size);
            orphan_count += 1;
            continue;
        }
        total_bytes = total_bytes.saturating_add(f.size);
        file_count += 1;
        if !f.referenced && age_secs(f.modified, now) >= ORPHAN_GRACE_SECS {
            orphan_bytes = orphan_bytes.saturating_add(f.size);
            orphan_count += 1;
        }
    }

    StorageStats {
        dir: crate::fs::clean_display_path(&inner.canonical_dir),
        is_default: same_path(&inner.canonical_dir, default_dir),
        total_bytes,
        file_count,
        orphan_bytes,
        orphan_count,
        max_total_bytes: policy.max_total_bytes,
        max_age_days: policy.max_age_days,
    }
}

fn cleanup_locked(
    inner: &StoreInner,
    mode: &str,
    policy: &AttachmentsConfig,
    protected_id: Option<&str>,
    now: SystemTime,
) -> Result<(u64, u64), String> {
    if !matches!(mode, "expired" | "all") {
        return Err("Unknown cleanup mode.".into());
    }
    let files = scan_dir_files(&inner.dir, &inner.index);
    let mut removed_files = 0u64;
    let mut freed_bytes = 0u64;
    let mut remove_file = |f: &ScannedFile| {
        if stdfs::remove_file(&f.path).is_ok() {
            removed_files += 1;
            freed_bytes = freed_bytes.saturating_add(f.size);
            true
        } else {
            false
        }
    };

    if mode == "all" {
        for f in &files {
            if !f.is_tmp && protected_id == Some(f.id.as_str()) {
                continue;
            }
            remove_file(f);
        }
        return Ok((removed_files, freed_bytes));
    }

    // 1) 先清理残留 .tmp 与超过 24h 的未引用孤儿图片
    let mut remaining: Vec<&ScannedFile> = Vec::new();
    for f in &files {
        if f.is_tmp {
            remove_file(f);
            continue;
        }
        let is_protected = protected_id == Some(f.id.as_str());
        if !is_protected && !f.referenced && age_secs(f.modified, now) >= ORPHAN_GRACE_SECS {
            remove_file(f);
            continue;
        }
        remaining.push(f);
    }

    // 2) 按保留天数清理超期图片（保留 index.json 元数据）
    let mut after_age: Vec<&ScannedFile> = Vec::new();
    if let Some(days) = policy.max_age_days {
        let max_age_secs = Duration::from_secs(u64::from(days) * 86_400).as_secs();
        for f in remaining {
            let is_protected = protected_id == Some(f.id.as_str());
            if !is_protected && age_secs(f.modified, now) >= max_age_secs {
                remove_file(f);
            } else {
                after_age.push(f);
            }
        }
    } else {
        after_age = remaining;
    }

    // 3) 仍超过总容量配额时，按修改时间从最老开始淘汰
    if let Some(max_bytes) = policy.max_total_bytes {
        let mut total: u64 = after_age.iter().map(|f| f.size).sum();
        if total > max_bytes {
            after_age.sort_by_key(|f| f.modified);
            for f in after_age {
                if total <= max_bytes {
                    break;
                }
                if protected_id == Some(f.id.as_str()) {
                    continue;
                }
                if remove_file(f) {
                    total = total.saturating_sub(f.size);
                }
            }
        }
    }

    Ok((removed_files, freed_bytes))
}

fn load_index(dir: &Path) -> DiskIndex {
    let path = dir.join(INDEX_FILE);
    let Ok(bytes) = stdfs::read(path) else {
        return DiskIndex {
            version: INDEX_VERSION,
            ..DiskIndex::default()
        };
    };
    serde_json::from_slice::<DiskIndex>(&bytes)
        .ok()
        .filter(|d| d.version == INDEX_VERSION)
        .unwrap_or_else(|| DiskIndex {
            version: INDEX_VERSION,
            ..DiskIndex::default()
        })
}

fn save_index(dir: &Path, index: &DiskIndex) -> Result<(), String> {
    stdfs::create_dir_all(dir).map_err(|e| format!("Failed to create attachment folder: {e}"))?;
    let payload = serde_json::to_vec(index).map_err(|e| format!("Failed to serialize attachment index: {e}"))?;
    let dest = dir.join(INDEX_FILE);
    let tmp = dir.join(format!("{INDEX_FILE}.tmp"));
    stdfs::write(&tmp, payload).map_err(|e| format!("Failed to write attachment index: {e}"))?;
    if let Err(e) = stdfs::rename(&tmp, &dest) {
        let _ = stdfs::remove_file(&tmp);
        return Err(format!("Failed to commit attachment index: {e}"));
    }
    Ok(())
}

fn is_id_referenced(index: &DiskIndex, id: &str) -> bool {
    index
        .turns
        .values()
        .flat_map(|t| t.values())
        .flatten()
        .any(|m| m.id == id)
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 64 {
        return Err("Invalid image attachment ID.".into());
    }
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Image attachment ID contains invalid characters.".into());
    }
    Ok(())
}

fn locate_by_id(dir: &Path, canonical_dir: &Path, id: &str) -> Result<(PathBuf, &'static str, u64), String> {
    for (ext, mime) in ALLOWED_EXTS {
        let candidate = dir.join(format!("{id}.{ext}"));
        if candidate.is_file() {
            let canon = stdfs::canonicalize(&candidate)
                .map_err(|e| format!("Failed to resolve attachment path: {e}"))?;
            if !canon.starts_with(canonical_dir) {
                return Err("Attachment path is outside allowed folder.".into());
            }
            let size = stdfs::metadata(&canon)
                .map_err(|e| format!("Failed to read attachment metadata: {e}"))?
                .len();
            if size > MAX_ATTACHMENT_BYTES as u64 {
                return Err("[CREEL_ERR:ATTACHMENT_TOO_LARGE] Single image exceeds the 10 MB limit.".into());
            }
            return Ok((canon, *mime, size));
        }
    }
    Err("Image attachment does not exist or has been cleaned up.".into())
}

fn allow_attachment_path(canon: &Path) -> String {
    let display_path = crate::fs::clean_display_path(canon);
    crate::fs::allow_external_file(&display_path);
    display_path
}

fn refresh_meta(dir: &Path, canonical_dir: &Path, meta: &AttachmentMeta) -> AttachmentMeta {
    if validate_id(&meta.id).is_err() {
        let mut missing = meta.clone();
        missing.missing = true;
        return missing;
    }
    match locate_by_id(dir, canonical_dir, &meta.id) {
        Ok((canon, mime, size)) => AttachmentMeta {
            id: meta.id.clone(),
            path: allow_attachment_path(&canon),
            mime: mime.to_owned(),
            size,
            name: meta.name.clone(),
            missing: false,
        },
        Err(_) => {
            let mut missing = meta.clone();
            missing.missing = true;
            missing
        }
    }
}

fn meta_from_controlled_path(canonical_dir: &Path, raw: &str) -> Option<AttachmentMeta> {
    let candidate = PathBuf::from(raw);
    let canon = stdfs::canonicalize(&candidate).ok()?;
    if !canon.starts_with(canonical_dir) {
        return None;
    }
    let stem = canon.file_stem()?.to_str()?;
    validate_id(stem).ok()?;
    let ext = canon.extension()?.to_str()?.to_ascii_lowercase();
    let (_, mime) = ALLOWED_EXTS.iter().find(|(e, _)| *e == ext)?;
    let size = stdfs::metadata(&canon).ok()?.len();
    Some(AttachmentMeta {
        id: stem.to_owned(),
        path: allow_attachment_path(&canon),
        mime: (*mime).to_owned(),
        size,
        name: None,
        missing: false,
    })
}

const MAX_CLIPBOARD_IMAGE_DIM: u32 = 16_384;
const MAX_CLIPBOARD_DECODE_BYTES: u64 = 128 * 1024 * 1024;

/// 将受控附件字节流解码为 RGBA8 像素数据，供系统剪贴板写入（GIF 取首帧）。
pub fn decode_attachment_rgba(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed to detect image format for clipboard: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_CLIPBOARD_IMAGE_DIM);
    limits.max_image_height = Some(MAX_CLIPBOARD_IMAGE_DIM);
    limits.max_alloc = Some(MAX_CLIPBOARD_DECODE_BYTES);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| format!("Failed to decode image for clipboard: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("Decoded image has zero dimensions.".into());
    }
    Ok((w as usize, h as usize, rgba.into_raw()))
}

pub fn ext_for_mime(mime: &str) -> &'static str {
    ALLOWED_EXTS
        .iter()
        .find(|(_, m)| *m == mime)
        .map(|(ext, _)| *ext)
        .unwrap_or("png")
}

/// 清理导出默认文件名：移除非法路径字符并确保扩展名与实际图片格式一致。
pub fn sanitize_export_filename(id: &str, mime: &str, suggested: Option<&str>) -> String {
    let ext = ext_for_mime(mime);
    let raw = suggested
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit(['/', '\\']).next().unwrap_or(s))
        .unwrap_or("");
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.');
    if cleaned.is_empty() {
        return format!("{id}.{ext}");
    }
    let stem = match cleaned.rfind('.') {
        Some(0) => "",
        Some(idx) => {
            let cur_ext = cleaned[idx + 1..].to_ascii_lowercase();
            let matches_actual = cur_ext == ext || (ext == "jpg" && cur_ext == "jpeg");
            if matches_actual {
                return cleaned.to_owned();
            }
            &cleaned[..idx]
        }
        None => cleaned,
    };
    let stem = stem.trim().trim_end_matches('.');
    if stem.is_empty() {
        format!("{id}.{ext}")
    } else {
        format!("{stem}.{ext}")
    }
}

pub fn detect_image_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(("png", "image/png"));
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(("gif", "image/gif"));
    }
    None
}

fn generate_id(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const SAMPLE_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R',
    ];
    const SAMPLE_PNG_2: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x01, 0x02, 0x03, 0x04,
    ];
    const SAMPLE_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

    fn set_mtime(path: &Path, ts: SystemTime) {
        let file = stdfs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(ts).unwrap();
    }

    #[test]
    fn saves_validates_and_resolves_only_by_opaque_id() {
        let dir = tempdir().unwrap();
        let store = AttachmentStore::with_dir(dir.path().join("attachments"));

        let saved = store.save_bytes(SAMPLE_PNG, Some("shot.png".into())).unwrap();
        assert_eq!(saved.mime, "image/png");
        assert_eq!(saved.size, SAMPLE_PNG.len() as u64);
        assert_eq!(saved.id.len(), 32);
        assert!(saved.id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(PathBuf::from(&saved.path).is_file());

        let resolved = store.resolve_for_send(&[saved.id.clone()]).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].meta.mime, "image/png");

        // 拒绝路径穿越与非法字符
        assert!(store.resolve_for_send(&["../secret".into()]).is_err());
        assert!(store.resolve_for_send(&["C:\\Windows\\win.ini".into()]).is_err());
        // 拒绝非图片内容
        assert!(store.save_bytes(b"not an image", None).is_err());
    }

    #[test]
    fn deduplicates_identical_images_by_sha256_and_protects_multi_turn_refs() {
        let dir = tempdir().unwrap();
        let att_dir = dir.path().join("attachments");
        let store = AttachmentStore::with_dir(att_dir.clone());

        let first = store.save_bytes(SAMPLE_PNG, Some("a.png".into())).unwrap();
        let second = store.save_bytes(SAMPLE_PNG, Some("b.png".into())).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(first.path, second.path);

        let stats = store.stats(&att_dir, &AttachmentsConfig::default()).unwrap();
        assert_eq!(stats.file_count, 1);

        // 两轮引用同一张图，删除保护始终生效
        store.record_turn("agy", "s1", 0, &[first.clone()]).unwrap();
        store.record_turn("codex", "t1", 1, &[second.clone()]).unwrap();
        assert_eq!(store.delete_unreferenced(&first.id).unwrap(), false);
        assert!(PathBuf::from(&first.path).is_file());
    }

    #[test]
    fn fork_persists_only_retained_turns_and_preserves_source() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("attachments");
        let store = AttachmentStore::with_dir(path.clone());
        let first = store.save_bytes(SAMPLE_PNG, None).unwrap();
        let last = store.save_bytes(SAMPLE_GIF, None).unwrap();
        for (i, image) in [&first, &last].into_iter().enumerate() {
            store.record_turn("codex", "original", i, std::slice::from_ref(image)).unwrap();
        }
        store.fork_turns("codex", "original", "fork", 1).unwrap();
        drop(store);

        let store = AttachmentStore::with_dir(path);
        let load = |agent, id| {
            let mut data = json!({"turns": [{}, {}]});
            store.hydrate_loaded_turns(agent, id, &mut data);
            data
        };
        let fork = load("codex", "fork");
        assert_eq!(fork["turns"][0]["images"][0]["id"], first.id);
        assert!(fork["turns"][1]["images"][0].is_null());
        assert!(load("agy", "fork")["turns"][0]["images"][0].is_null());
        let source = load("codex", "original");
        assert_eq!(source["turns"][0]["images"][0]["id"], first.id);
        assert_eq!(source["turns"][1]["images"][0]["id"], last.id);
    }

    #[test]
    fn enforces_per_turn_limits_and_protects_referenced_attachments() {
        let dir = tempdir().unwrap();
        let store = AttachmentStore::with_dir(dir.path().join("attachments"));
        let gif = store.save_bytes(SAMPLE_GIF, None).unwrap();
        let png = store.save_bytes(SAMPLE_PNG, None).unwrap();

        let too_many: Vec<String> = (0..=MAX_ATTACHMENTS_PER_TURN).map(|_| gif.id.clone()).collect();
        assert!(store.resolve_for_send(&too_many).is_err());

        store.record_turn("agy", "s1", 0, &[png.clone()]).unwrap();
        assert_eq!(store.delete_unreferenced(&png.id).unwrap(), false);
        assert!(PathBuf::from(&png.path).is_file());

        assert_eq!(store.delete_unreferenced(&gif.id).unwrap(), true);
        assert!(!PathBuf::from(&gif.path).exists());

        // 重载索引后仍可回填 Agy 轮次，并标记已缺失文件
        let reloaded = AttachmentStore::with_dir(dir.path().join("attachments"));
        let mut loaded = json!({
            "turns": [
                { "question": "看图", "reply": "ok", "notice": "", "outcome": "已完成", "blocks": [] }
            ]
        });
        reloaded.hydrate_loaded_turns("agy", "s1", &mut loaded);
        let imgs = loaded["turns"][0]["images"].as_array().unwrap();
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0]["id"], png.id);
        assert!(imgs[0].get("missing").is_none());

        stdfs::remove_file(&png.path).unwrap();
        let mut loaded2 = json!({
            "turns": [
                { "question": "看图", "reply": "ok", "notice": "", "outcome": "已完成", "blocks": [] }
            ]
        });
        reloaded.hydrate_loaded_turns("agy", "s1", &mut loaded2);
        assert_eq!(loaded2["turns"][0]["images"][0]["missing"], true);
    }

    #[test]
    fn cleans_orphans_expired_and_over_quota_while_preserving_index_for_missing_fallback() {
        let dir = tempdir().unwrap();
        let att_dir = dir.path().join("attachments");
        let store = AttachmentStore::with_dir(att_dir.clone());
        let now = SystemTime::now();

        let orphan_old = store.save_bytes(SAMPLE_GIF, None).unwrap();
        set_mtime(Path::new(&orphan_old.path), now - Duration::from_secs(ORPHAN_GRACE_SECS + 60));

        let ref_old = store.save_bytes(SAMPLE_PNG, None).unwrap();
        store.record_turn("agy", "s1", 0, &[ref_old.clone()]).unwrap();
        set_mtime(Path::new(&ref_old.path), now - Duration::from_secs(10 * 86_400));

        let ref_new = store.save_bytes(SAMPLE_PNG_2, None).unwrap();
        store.record_turn("agy", "s1", 1, &[ref_new.clone()]).unwrap();
        set_mtime(Path::new(&ref_new.path), now - Duration::from_secs(3600));

        let tmp_file = att_dir.join("stale.png.tmp");
        stdfs::write(&tmp_file, b"tmp").unwrap();

        let policy = AttachmentsConfig {
            dir: None,
            max_total_bytes: Some(SAMPLE_PNG_2.len() as u64),
            max_age_days: Some(30),
        };
        let stats = store.stats_at(&att_dir, &policy, now).unwrap();
        assert_eq!(stats.file_count, 3);
        assert_eq!(stats.orphan_count, 2); // orphan_old + tmp_file

        // 清理 expired：删 orphan_old、tmp_file，以及超配额时最老的 ref_old，保留 ref_new
        let res = store.cleanup_at("expired", &att_dir, &policy, None, now).unwrap();
        assert_eq!(res.removed_files, 3);
        assert!(!tmp_file.exists());
        assert!(!PathBuf::from(&orphan_old.path).exists());
        assert!(!PathBuf::from(&ref_old.path).exists());
        assert!(PathBuf::from(&ref_new.path).is_file());

        // index.json 仍保留，hydrate_loaded_turns 自动将已淘汰图片标为 missing: true
        let mut loaded = json!({
            "turns": [
                { "question": "q1", "reply": "a1", "notice": "", "outcome": "已完成", "blocks": [] },
                { "question": "q2", "reply": "a2", "notice": "", "outcome": "已完成", "blocks": [] }
            ]
        });
        store.hydrate_loaded_turns("agy", "s1", &mut loaded);
        assert_eq!(loaded["turns"][0]["images"][0]["missing"], true);
        assert!(loaded["turns"][1]["images"][0].get("missing").is_none());

        // 按天数清理
        let ttl_policy = AttachmentsConfig {
            dir: None,
            max_total_bytes: None,
            max_age_days: Some(7),
        };
        set_mtime(Path::new(&ref_new.path), now - Duration::from_secs(8 * 86_400));
        let ttl_res = store.cleanup_at("expired", &att_dir, &ttl_policy, None, now).unwrap();
        assert_eq!(ttl_res.removed_files, 1);
        assert!(!PathBuf::from(&ref_new.path).exists());

        // cleanup("all") 删除所有图片但保留 index.json
        let fresh = store.save_bytes(SAMPLE_PNG, None).unwrap();
        store.record_turn("codex", "t1", 0, &[fresh.clone()]).unwrap();
        let all_res = store.cleanup("all", &att_dir, &ttl_policy).unwrap();
        assert_eq!(all_res.removed_files, 1);
        assert!(!PathBuf::from(&fresh.path).exists());
        assert!(att_dir.join(INDEX_FILE).is_file());
    }

    #[test]
    fn validates_target_dir_and_handles_migration_and_rollback() {
        let dir = tempdir().unwrap();
        let default_dir = dir.path().join("default-att");
        let store = AttachmentStore::with_dir(default_dir.clone());
        let saved = store.save_bytes(SAMPLE_PNG, Some("pic.png".into())).unwrap();
        store.record_turn("agy", "s1", 0, &[saved.clone()]).unwrap();

        // 禁止根目录
        #[cfg(windows)]
        assert!(resolve_target_attachments_dir(Path::new("C:\\")).is_err());
        #[cfg(not(windows))]
        assert!(resolve_target_attachments_dir(Path::new("/")).is_err());

        // 非空且不含 index.json 时自动定位到 creel-attachments 子目录
        let non_empty = dir.path().join("user-folder");
        stdfs::create_dir_all(&non_empty).unwrap();
        stdfs::write(non_empty.join("notes.txt"), b"keep me").unwrap();
        assert_eq!(
            resolve_target_attachments_dir(&non_empty).unwrap(),
            non_empty.join(CUSTOM_SUBDIR_NAME)
        );

        let policy = AttachmentsConfig::default();

        // 禁止与当前目录相同或互为父子目录
        assert!(store.migrate_to(&default_dir, &default_dir, &policy, |_| Ok(())).is_err());
        assert!(store
            .migrate_to(&default_dir.join("child"), &default_dir, &policy, |_| Ok(()))
            .is_err());
        assert!(store.migrate_to(dir.path(), &default_dir, &policy, |_| Ok(())).is_err());

        // 持久化失败时必须完整回滚，旧目录完好无损
        let rollback_target = dir.path().join("rollback-target");
        let err = store.migrate_to(&rollback_target, &default_dir, &policy, |_| {
            Err("模拟配置写入失败".into())
        });
        assert!(err.is_err());
        assert!(PathBuf::from(&saved.path).is_file());
        assert!(!rollback_target.exists());
        assert!(store.stats(&default_dir, &policy).unwrap().is_default);

        // 成功迁移到新目录，旧文件已清理，历史回填指向新路径
        let target = non_empty.join(CUSTOM_SUBDIR_NAME);
        let migrated_stats = store
            .migrate_to(&target, &default_dir, &policy, |new_dir| {
                assert!(new_dir.is_some());
                Ok(())
            })
            .unwrap();
        assert!(!migrated_stats.is_default);
        assert_eq!(migrated_stats.file_count, 1);
        assert!(!PathBuf::from(&saved.path).exists());

        let mut loaded = json!({
            "turns": [
                { "question": "看图", "reply": "ok", "notice": "", "outcome": "已完成", "blocks": [] }
            ]
        });
        store.hydrate_loaded_turns("agy", "s1", &mut loaded);
        let new_path = loaded["turns"][0]["images"][0]["path"].as_str().unwrap();
        assert!(PathBuf::from(new_path).starts_with(stdfs::canonicalize(&target).unwrap()) || new_path.contains(CUSTOM_SUBDIR_NAME));
        assert!(PathBuf::from(new_path).is_file());
    }

    #[test]
    fn hydrates_codex_controlled_paths_and_ignores_external_paths() {
        let dir = tempdir().unwrap();
        let store = AttachmentStore::with_dir(dir.path().join("attachments"));
        let png = store.save_bytes(SAMPLE_PNG, None).unwrap();

        let mut loaded = json!({
            "turns": [
                {
                    "question": "",
                    "rawImagePaths": [png.path, "C:\\outside\\secret.png"],
                    "reply": "ok",
                    "notice": "",
                    "outcome": "已完成",
                    "blocks": []
                }
            ]
        });
        store.hydrate_loaded_turns("codex", "t1", &mut loaded);
        let imgs = loaded["turns"][0]["images"].as_array().unwrap();
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0]["id"], png.id);
        assert!(loaded["turns"][0].get("rawImagePaths").is_none());
    }

    #[test]
    fn saved_and_resolved_attachments_are_allowlisted_for_external_preview() {
        let dir = tempdir().unwrap();
        let store = AttachmentStore::with_dir(dir.path().join("attachments"));
        let png = store.save_bytes(SAMPLE_PNG, Some("shot.png".into())).unwrap();
        let preview = crate::fs::read_image_external(&png.path).unwrap();
        assert_eq!(preview["mime"], "image/png");
        assert_eq!(preview["truncated"], false);

        let resolved = store.resolve_by_id(&png.id).unwrap();
        assert_eq!(resolved.meta.id, png.id);
        let preview2 = crate::fs::read_image_external(&resolved.meta.path).unwrap();
        assert_eq!(preview2["mime"], "image/png");
    }

    #[test]
    fn sanitizes_export_filenames_and_enforces_actual_ext() {
        assert_eq!(
            sanitize_export_filename("abc123", "image/png", Some("报错截图.png")),
            "报错截图.png"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/jpeg", Some("photo.jpeg")),
            "photo.jpeg"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/webp", Some("C:\\dir\\a:b*?.png")),
            "ab.webp"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/png", Some("noext")),
            "noext.png"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/gif", None),
            "abc123.gif"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/png", Some(".png")),
            "abc123.png"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/png", Some("???.png")),
            "abc123.png"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/png", Some("foo...")),
            "foo.png"
        );
        assert_eq!(
            sanitize_export_filename("abc123", "image/webp", Some("   ")),
            "abc123.webp"
        );
    }

    #[test]
    fn decodes_all_supported_image_formats_to_rgba_and_rejects_corrupt_bytes() {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            3,
            image::Rgba([10, 20, 30, 255]),
        ));
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::WebP,
            image::ImageFormat::Gif,
        ] {
            let mut buf = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut buf), format)
                .unwrap();
            let (w, h, rgba) = decode_attachment_rgba(&buf).unwrap();
            assert_eq!((w, h), (2, 3));
            assert_eq!(rgba.len(), 2 * 3 * 4);
            assert_eq!(&rgba[..4], &[10, 20, 30, 255]);
        }

        let mut jpg_buf = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            2,
            3,
            image::Rgb([10, 20, 30]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut jpg_buf), image::ImageFormat::Jpeg)
        .unwrap();
        let (jw, jh, jrgba) = decode_attachment_rgba(&jpg_buf).unwrap();
        assert_eq!((jw, jh), (2, 3));
        assert_eq!(jrgba.len(), 2 * 3 * 4);

        assert!(decode_attachment_rgba(b"not an image").is_err());
    }

    #[test]
    fn migrated_attachments_are_immediately_allowlisted_and_resolvable() {
        let dir = tempdir().unwrap();
        let def = dir.path().join("default");
        let target = dir.path().join("migrated");
        stdfs::create_dir_all(&target).unwrap();
        let store = AttachmentStore::with_dir(def.clone());
        let saved = store.save_bytes(SAMPLE_PNG, Some("shot.png".into())).unwrap();
        let policy = AttachmentsConfig::default();

        store
            .migrate_to(&target, &def, &policy, |_| Ok(()))
            .unwrap();
        let resolved = store.resolve_by_id(&saved.id).unwrap();
        assert_ne!(resolved.meta.path, saved.path);
        let preview = crate::fs::read_image_external(&resolved.meta.path).unwrap();
        assert_eq!(preview["mime"], "image/png");
    }
}