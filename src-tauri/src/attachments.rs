use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{hash_map::RandomState, HashMap, HashSet},
    fs as stdfs,
    hash::{BuildHasher, Hasher},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ATTACHMENTS_PER_TURN: usize = 10;
pub const MAX_TURN_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

const INDEX_FILE: &str = "index.json";
const INDEX_VERSION: u32 = 1;
const ALLOWED_EXTS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
];

static ID_SEQ: AtomicU64 = AtomicU64::new(0);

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

#[derive(Default, Serialize, Deserialize)]
struct DiskIndex {
    version: u32,
    turns: HashMap<String, HashMap<usize, Vec<AttachmentMeta>>>,
}

struct StoreInner {
    dir: PathBuf,
    canonical_dir: PathBuf,
    index: DiskIndex,
}

#[derive(Clone)]
pub struct AttachmentStore {
    inner: Result<Arc<Mutex<StoreInner>>, String>,
}

impl AttachmentStore {
    pub fn with_dir(dir: PathBuf) -> Self {
        match init_dir(&dir) {
            Ok((canonical_dir, index)) => Self {
                inner: Ok(Arc::new(Mutex::new(StoreInner {
                    dir,
                    canonical_dir,
                    index,
                }))),
            },
            Err(err) => Self { inner: Err(err) },
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            inner: Err(reason.into()),
        }
    }

    fn inner(&self) -> Result<&Arc<Mutex<StoreInner>>, String> {
        self.inner.as_ref().map_err(Clone::clone)
    }

    pub fn save_bytes(&self, bytes: &[u8], name: Option<String>) -> Result<AttachmentMeta, String> {
        if bytes.is_empty() {
            return Err("图片内容为空".into());
        }
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err("单张图片超过 10 MB 上限".into());
        }
        let (ext, mime) = detect_image_format(bytes)
            .ok_or_else(|| "仅支持 PNG、JPEG、WebP 或 GIF 图片".to_owned())?;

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

        let arc = self.inner()?;
        let inner = arc.lock().unwrap();
        stdfs::create_dir_all(&inner.dir).map_err(|e| format!("附件目录不可用：{e}"))?;

        let id = generate_id(bytes);
        let file_name = format!("{id}.{ext}");
        let dest = inner.dir.join(&file_name);
        let tmp = inner.dir.join(format!("{file_name}.tmp"));
        stdfs::write(&tmp, bytes).map_err(|e| format!("保存图片失败：{e}"))?;
        if let Err(e) = stdfs::rename(&tmp, &dest) {
            let _ = stdfs::remove_file(&tmp);
            return Err(format!("写入图片失败：{e}"));
        }
        let canonical = stdfs::canonicalize(&dest).unwrap_or(dest);
        let display_path = crate::fs::clean_display_path(&canonical);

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
        let arc = self.inner()?;
        let inner = arc.lock().unwrap();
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
                            .map_err(|e| format!("删除临时图片失败：{e}"))?;
                        removed = true;
                    }
                }
            }
        }
        Ok(removed)
    }

    pub fn resolve_for_send(&self, ids: &[String]) -> Result<Vec<ResolvedAttachment>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if ids.len() > MAX_ATTACHMENTS_PER_TURN {
            return Err(format!("单条消息最多发送 {MAX_ATTACHMENTS_PER_TURN} 张图片"));
        }
        let arc = self.inner()?;
        let inner = arc.lock().unwrap();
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
                return Err("单条消息图片总大小超过 20 MB 上限".into());
            }
            let meta = AttachmentMeta {
                id: id.clone(),
                path: crate::fs::clean_display_path(&canon),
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
        let arc = self.inner()?;
        let mut inner = arc.lock().unwrap();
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

    pub fn hydrate_loaded_turns(&self, agent: &str, native_id: &str, loaded: &mut Value) {
        let Ok(arc) = self.inner() else {
            return;
        };
        let Some(turns) = loaded["turns"].as_array_mut() else {
            return;
        };
        let inner = arc.lock().unwrap();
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

            if agent == "codex" {
                if let Some(raw_paths) = turn.get("rawImagePaths").and_then(Value::as_array) {
                    for p in raw_paths.iter().filter_map(Value::as_str) {
                        if let Some(meta) = meta_from_controlled_path(&inner.canonical_dir, p) {
                            if seen_ids.insert(meta.id.clone()) {
                                hydrated.push(meta);
                            }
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
}

fn session_key(agent: &str, native_id: &str) -> String {
    format!("{agent}:{native_id}")
}

fn init_dir(dir: &Path) -> Result<(PathBuf, DiskIndex), String> {
    stdfs::create_dir_all(dir).map_err(|e| format!("初始化附件目录失败：{e}"))?;
    let canonical = stdfs::canonicalize(dir).map_err(|e| format!("解析附件目录失败：{e}"))?;
    let index = load_index(dir);
    Ok((canonical, index))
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
    stdfs::create_dir_all(dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
    let payload = serde_json::to_vec(index).map_err(|e| format!("序列化附件索引失败：{e}"))?;
    let dest = dir.join(INDEX_FILE);
    let tmp = dir.join(format!("{INDEX_FILE}.tmp"));
    stdfs::write(&tmp, payload).map_err(|e| format!("写入附件索引失败：{e}"))?;
    if let Err(e) = stdfs::rename(&tmp, &dest) {
        let _ = stdfs::remove_file(&tmp);
        return Err(format!("提交附件索引失败：{e}"));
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
        return Err("无效的图片附件编号".into());
    }
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("图片附件编号包含非法字符".into());
    }
    Ok(())
}

fn locate_by_id(dir: &Path, canonical_dir: &Path, id: &str) -> Result<(PathBuf, &'static str, u64), String> {
    for (ext, mime) in ALLOWED_EXTS {
        let candidate = dir.join(format!("{id}.{ext}"));
        if candidate.is_file() {
            let canon = stdfs::canonicalize(&candidate)
                .map_err(|e| format!("解析附件路径失败：{e}"))?;
            if !canon.starts_with(canonical_dir) {
                return Err("附件路径越界".into());
            }
            let size = stdfs::metadata(&canon)
                .map_err(|e| format!("读取附件信息失败：{e}"))?
                .len();
            if size > MAX_ATTACHMENT_BYTES as u64 {
                return Err("单张图片超过 10 MB 上限".into());
            }
            return Ok((canon, *mime, size));
        }
    }
    Err("图片附件不存在或已被清理".into())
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
            path: crate::fs::clean_display_path(&canon),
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
        path: crate::fs::clean_display_path(&canon),
        mime: (*mime).to_owned(),
        size,
        name: None,
        missing: false,
    })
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
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let rand_a = RandomState::new().build_hasher().finish();
    let rand_b = RandomState::new().build_hasher().finish();
    let mut hasher = Sha256::new();
    hasher.update(ts.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(rand_a.to_le_bytes());
    hasher.update(rand_b.to_le_bytes());
    hasher.update(bytes);
    let digest = hasher.finalize();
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
    const SAMPLE_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

    #[test]
    fn saves_validates_and_resolves_only_by_opaque_id() {
        let dir = tempdir().unwrap();
        let store = AttachmentStore::with_dir(dir.path().join("attachments"));

        let saved = store.save_bytes(SAMPLE_PNG, Some("shot.png".into())).unwrap();
        assert_eq!(saved.mime, "image/png");
        assert_eq!(saved.size, SAMPLE_PNG.len() as u64);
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
}
