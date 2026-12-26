use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs as stdfs,
    path::{Component, Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use tauri::State;

use crate::Shared;

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 8192;
const MAX_SEARCH_VISITED: usize = 12_000;
const DEFAULT_SEARCH_LIMIT: usize = 50;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    "__pycache__",
    ".venv",
];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    ListDir {
        #[serde(default)]
        path: String,
    },
    ReadFile {
        path: String,
        #[serde(default)]
        external: bool,
    },
    ReadImage {
        path: String,
        #[serde(default)]
        external: bool,
    },
    SearchFiles {
        #[serde(default)]
        query: String,
        limit: Option<usize>,
    },
    Reveal {
        path: String,
        #[serde(default)]
        external: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

fn to_slash(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn canonical_root(root: &Path) -> Result<PathBuf, String> {
    stdfs::canonicalize(root).map_err(|e| format!("Project folder unavailable: {e}"))
}

fn resolve_inside(root: &Path, rel: &str) -> Result<(PathBuf, PathBuf), String> {
    let base = canonical_root(root)?;
    let trimmed = rel.trim().replace('\\', "/");
    let rel_path = Path::new(&trimmed);
    if rel_path.is_absolute() {
        return Err("Path must be relative.".into());
    }
    let mut joined = base.clone();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => joined.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Access outside project folder is not allowed.".into());
            }
        }
    }
    let resolved = stdfs::canonicalize(&joined).map_err(|e| format!("Path does not exist or is inaccessible: {e}"))?;
    if !resolved.starts_with(&base) {
        return Err("不允许访问项目目录之外的路径".into());
    }
    Ok((base, resolved))
}

pub fn list_dir(root: &Path, rel: &str) -> Result<Value, String> {
    let (base, target) = resolve_inside(root, rel)?;
    if !target.is_dir() {
        return Err("Target is not a directory.".into());
    }
    let mut entries = Vec::new();
    let reader = stdfs::read_dir(&target).map_err(|e| format!("Failed to read directory: {e}"))?;
    for item in reader {
        let Ok(entry) = item else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let is_dir = meta.is_dir();
        let name = entry.file_name().to_string_lossy().into_owned();
        let abs = entry.path();
        let rel_out = abs
            .strip_prefix(&base)
            .map(to_slash)
            .unwrap_or_else(|_| name.clone());
        entries.push(DirEntry {
            name,
            path: rel_out,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let rel_dir = target.strip_prefix(&base).map(to_slash).unwrap_or_default();
    Ok(json!({
        "root": base.display().to_string(),
        "path": rel_dir,
        "entries": entries,
    }))
}

fn external_allowlist() -> &'static Mutex<HashSet<PathBuf>> {
    static ALLOWLIST: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    ALLOWLIST.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn normalize_external_path(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    // 兼容 ACP/file URI 带前导斜杠的 Windows 盘符，如 /d:/foo/bar
    let bytes = s.as_bytes();
    if bytes.len() >= 4
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && bytes[3] == b'/'
    {
        return s[1..].to_owned();
    }
    s
}

fn resolve_absolute(raw: &str) -> Result<PathBuf, String> {
    let normalized = normalize_external_path(raw);
    let path = Path::new(&normalized);
    if !path.is_absolute() {
        return Err("Path must be absolute.".into());
    }
    stdfs::canonicalize(path).map_err(|e| format!("Path does not exist or is inaccessible: {e}"))
}

/// 登记会话工具调用中实际出现过的外部文件，收紧项目外只读预览与定位边界。
pub(crate) fn allow_external_file(raw: &str) {
    let normalized = normalize_external_path(raw);
    let path = Path::new(&normalized);
    if !path.is_absolute() {
        return;
    }
    if let Ok(canon) = stdfs::canonicalize(path) {
        if canon.is_file() {
            external_allowlist().lock().unwrap().insert(canon);
        }
    }
}

fn resolve_allowed_external(raw: &str) -> Result<PathBuf, String> {
    let target = resolve_absolute(raw)?;
    if !external_allowlist().lock().unwrap().contains(&target) {
        return Err("Access to external paths not seen in session tool calls is not allowed.".into());
    }
    Ok(target)
}

pub fn read_file_external(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Err("File path cannot be empty.".into());
    }
    let target = resolve_allowed_external(raw)?;
    let display = clean_display_path(&target);
    read_file_at(&target, &display.replace('\\', "/"))
}

pub fn read_file(root: &Path, rel: &str) -> Result<Value, String> {
    if rel.trim().is_empty() {
        return Err("File path cannot be empty.".into());
    }
    let (base, target) = resolve_inside(root, rel)?;
    let rel_out = target.strip_prefix(&base).map(to_slash).unwrap_or_default();
    read_file_at(&target, &rel_out)
}

fn read_file_at(target: &Path, rel_out: &str) -> Result<Value, String> {
    let meta = stdfs::metadata(target).map_err(|e| format!("Failed to read file metadata: {e}"))?;
    if !meta.is_file() {
        return Err("Target is not a file.".into());
    }
    let size = meta.len();
    let abs_out = clean_display_path(target);
    if size > MAX_READ_BYTES {
        return Ok(json!({
            "path": rel_out,
            "absPath": abs_out,
            "size": size,
            "content": Value::Null,
            "binary": false,
            "truncated": true,
        }));
    }
    let bytes = stdfs::read(target).map_err(|e| format!("Failed to read file: {e}"))?;
    let sniff_len = bytes.len().min(BINARY_SNIFF_BYTES);
    if bytes[..sniff_len].contains(&0) {
        return Ok(json!({
            "path": rel_out,
            "absPath": abs_out,
            "size": size,
            "content": Value::Null,
            "binary": true,
            "truncated": false,
        }));
    }
    match String::from_utf8(bytes) {
        Ok(content) => Ok(json!({
            "path": rel_out,
            "absPath": abs_out,
            "size": size,
            "content": content,
            "binary": false,
            "truncated": false,
        })),
        Err(_) => Ok(json!({
            "path": rel_out,
            "absPath": abs_out,
            "size": size,
            "content": Value::Null,
            "binary": true,
            "truncated": false,
        })),
    }
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn read_image_external(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Err("File path cannot be empty.".into());
    }
    let target = resolve_allowed_external(raw)?;
    let display = clean_display_path(&target);
    read_image_at(&target, &display.replace('\\', "/"))
}

pub fn read_image(root: &Path, rel: &str) -> Result<Value, String> {
    if rel.trim().is_empty() {
        return Err("File path cannot be empty.".into());
    }
    let (base, target) = resolve_inside(root, rel)?;
    let rel_out = target.strip_prefix(&base).map(to_slash).unwrap_or_default();
    read_image_at(&target, &rel_out)
}

fn read_image_at(target: &Path, rel_out: &str) -> Result<Value, String> {
    let meta = stdfs::metadata(target).map_err(|e| format!("Failed to read file metadata: {e}"))?;
    if !meta.is_file() {
        return Err("Target is not a file.".into());
    }
    let mime = image_mime(target).ok_or("[CREEL_ERR:FS_UNSUPPORTED_IMAGE] Unsupported image format.")?;
    let size = meta.len();
    let abs_out = clean_display_path(target);
    if size > MAX_IMAGE_BYTES {
        return Ok(json!({
            "path": rel_out,
            "absPath": abs_out,
            "size": size,
            "mime": mime,
            "dataUrl": Value::Null,
            "truncated": true,
        }));
    }
    let bytes = stdfs::read(target).map_err(|e| format!("Failed to read image: {e}"))?;
    let encoded = encode_base64(&bytes);
    Ok(json!({
        "path": rel_out,
        "absPath": abs_out,
        "size": size,
        "mime": mime,
        "dataUrl": format!("data:{mime};base64,{encoded}"),
        "truncated": false,
    }))
}

pub(crate) fn clean_display_path(path: &Path) -> String {
    let raw = path.display().to_string();
    #[cfg(windows)]
    {
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return stripped.to_owned();
        }
    }
    raw
}

fn score_match(rel_lower: &str, name_lower: &str, query_lower: &str) -> Option<u8> {
    if query_lower.is_empty() {
        return Some(1);
    }
    if name_lower == query_lower {
        return Some(5);
    }
    if name_lower.starts_with(query_lower) {
        return Some(4);
    }
    if name_lower.contains(query_lower) {
        return Some(3);
    }
    if rel_lower.contains(query_lower) {
        return Some(2);
    }
    None
}

pub fn search_files(root: &Path, query: &str, limit: usize) -> Result<Value, String> {
    let base = canonical_root(root)?;
    let query_lower = query.trim().replace('\\', "/").to_lowercase();
    let max_results = limit.clamp(1, 200);
    let mut stack = vec![base.clone()];
    let mut visited = 0usize;
    let mut matches: Vec<(u8, usize, String)> = Vec::new();

    while let Some(dir) = stack.pop() {
        if visited >= MAX_SEARCH_VISITED {
            break;
        }
        let Ok(reader) = stdfs::read_dir(&dir) else {
            continue;
        };
        for item in reader {
            let Ok(entry) = item else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(ft) = entry.file_type() else { continue };
            let abs = entry.path();
            if ft.is_dir() {
                if IGNORED_DIRS.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
                    continue;
                }
                stack.push(abs);
            } else if ft.is_file() {
                visited += 1;
                if visited >= MAX_SEARCH_VISITED {
                    break;
                }
                let Ok(rel) = abs.strip_prefix(&base) else {
                    continue;
                };
                let rel_str = to_slash(rel);
                let rel_lower = rel_str.to_lowercase();
                let name_lower = name.to_lowercase();
                if let Some(score) = score_match(&rel_lower, &name_lower, &query_lower) {
                    matches.push((score, rel_str.len(), rel_str));
                }
            }
        }
    }

    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    let files: Vec<String> = matches
        .into_iter()
        .take(max_results)
        .map(|(_, _, path)| path)
        .collect();
    Ok(json!({ "files": files }))
}

fn reveal_command_args(target: &Path) -> (&'static str, Vec<String>, &'static str) {
    let display = clean_display_path(target);
    let is_dir = target.is_dir();
    #[cfg(windows)]
    {
        if is_dir {
            ("explorer", vec![display], "File Explorer")
        } else {
            ("explorer", vec![format!("/select,{display}")], "File Explorer")
        }
    }
    #[cfg(target_os = "macos")]
    {
        if is_dir {
            ("open", vec![display], "Finder")
        } else {
            ("open", vec!["-R".to_owned(), display], "Finder")
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if is_dir {
            ("xdg-open", vec![display], "file manager")
        } else {
            let parent = target.parent().unwrap_or(target);
            ("xdg-open", vec![clean_display_path(parent)], "file manager")
        }
    }
}

pub(crate) fn reveal_at(target: &Path) -> Result<Value, String> {
    let (program, args, manager_label) = reveal_command_args(target);
    std::process::Command::new(program)
        .args(&args)
        .spawn()
        .map_err(|e| format!("Failed to open {manager_label}: {e}"))?;
    Ok(json!({ "ok": true }))
}

fn reveal(root: &Path, rel: &str) -> Result<Value, String> {
    let (_, target) = resolve_inside(root, rel)?;
    reveal_at(&target)
}

fn reveal_external(raw: &str) -> Result<Value, String> {
    let target = resolve_allowed_external(raw)?;
    reveal_at(&target)
}

#[tauri::command]
pub async fn fs(state: State<'_, Shared>, project: usize, request: Request) -> Result<Value, String> {
    let root = state
        .lock()
        .unwrap()
        .folders
        .get(project)
        .ok_or("Project not found")?
        .clone();
    tokio::task::spawn_blocking(move || match request {
        Request::ListDir { path } => list_dir(&root, &path),
        Request::ReadFile { path, external } => {
            if external {
                read_file_external(&path)
            } else {
                read_file(&root, &path)
            }
        }
        Request::ReadImage { path, external } => {
            if external {
                read_image_external(&path)
            } else {
                read_image(&root, &path)
            }
        }
        Request::SearchFiles { query, limit } => {
            search_files(&root, &query, limit.unwrap_or(DEFAULT_SEARCH_LIMIT))
        }
        Request::Reveal { path, external } => {
            if external {
                reveal_external(&path)
            } else {
                reveal(&root, &path)
            }
        }
    })
    .await
    .map_err(|e| format!("File operation failed: {e}"))?
}

#[cfg(test)]
mod tests;
