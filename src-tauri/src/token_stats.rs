use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const CACHE_FILE: &str = "token-stats-cache.json";
const CACHE_VERSION: u32 = 2;
const HEAD_HASH_BYTES: usize = 256;
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024; // 单行上限 8 MiB，防止异常大行 OOM
const MAX_SCAN_DEPTH: usize = 8;
const HEATMAP_DAYS: i64 = 252; // 36 周，铺满设置弹窗宽度
const PROGRESS_BATCH_FILES: usize = 24;
const PROGRESS_INTERVAL_MS: u128 = 300;
const CHECKPOINT_DIRTY_FILES: usize = 100;
const CHECKPOINT_INTERVAL_MS: u128 = 3_000;
pub const FRESH_TTL_MS: i64 = 30_000;
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
/// 合理事件时间戳下限：2020-01-01T00:00:00Z，防止异常 1970 时间戳拉爆月度趋势图
const MIN_VALID_TS_MS: i64 = 1_577_836_800_000;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenEvent {
    pub ts: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// 已扣除缓存后的净未缓存输入 token
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// 包含 reasoning/thought 的总输出 token
    pub output: u64,
    /// output 中的推理/思考子集，展示用，不重复计入 total
    pub reasoning: u64,
}

impl TokenEvent {
    pub fn total_tokens(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct RawUsageSnapshot {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    reasoning: u64,
}

impl RawUsageSnapshot {
    fn covers(&self, prev: &Self) -> bool {
        self.input >= prev.input
            && self.cache_read >= prev.cache_read
            && self.cache_write >= prev.cache_write
            && self.output >= prev.output
            && self.reasoning >= prev.reasoning
    }

    fn delta_from(&self, prev: &Self) -> Self {
        Self {
            input: self.input.saturating_sub(prev.input),
            cache_read: self.cache_read.saturating_sub(prev.cache_read),
            cache_write: self.cache_write.saturating_sub(prev.cache_write),
            output: self.output.saturating_sub(prev.output),
            reasoning: self.reasoning.saturating_sub(prev.reasoning),
        }
    }

    fn is_zero(&self) -> bool {
        self.input == 0
            && self.cache_read == 0
            && self.cache_write == 0
            && self.output == 0
            && self.reasoning == 0
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
struct CachedFileEntry {
    source: String,
    size: u64,
    mtime_ns: i128,
    offset: u64,
    head_hash: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    has_tur: bool,
    /// 仅存储基于业务 ID 的去重键（Codex `r:<response_id>`、Agy `s:<step_index>`），不存单调偏移键
    #[serde(default)]
    seen_ids: Vec<String>,
    #[serde(default)]
    last_total: Option<RawUsageSnapshot>,
    #[serde(default)]
    events: Vec<TokenEvent>,
}

#[derive(Default, Serialize, Deserialize)]
struct DiskStatsCache {
    version: u32,
    updated_at: i64,
    files: HashMap<String, CachedFileEntry>,
}

#[derive(Clone, Debug)]
pub struct ScanRoots {
    pub codex_sessions: Vec<PathBuf>,
    pub agy_cli_brain: Option<PathBuf>,
    pub agy_app_brain: Option<PathBuf>,
}

impl ScanRoots {
    pub fn detect_default() -> Self {
        let home = crate::verify_root().map(PathBuf::into_os_string).or_else(|| std::env::var_os("USERPROFILE"))
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        let Some(home) = home else {
            return Self {
                codex_sessions: Vec::new(),
                agy_cli_brain: None,
                agy_app_brain: None,
            };
        };
        let codex_home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        Self {
            codex_sessions: vec![
                codex_home.join("sessions"),
                codex_home.join("archived_sessions"),
            ],
            agy_cli_brain: Some(home.join(".gemini").join("antigravity-cli").join("brain")),
            agy_app_brain: Some(home.join(".gemini").join("antigravity").join("brain")),
        }
    }

    pub fn agy_brain_dirs(&self) -> impl Iterator<Item = &Path> {
        self.agy_cli_brain
            .as_deref()
            .into_iter()
            .chain(self.agy_app_brain.as_deref())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ScanProgress {
    pub scanned: usize,
    pub total: usize,
}

#[derive(Default)]
struct StoreInner {
    zcode: Vec<CachedFileEntry>,
    files: HashMap<String, CachedFileEntry>,
    updated_at: i64,
    progress: ScanProgress,
}

#[derive(Clone)]
pub struct TokenStatsStore {
    cache_path: Option<PathBuf>,
    roots: ScanRoots,
    inner: Arc<StdMutex<StoreInner>>,
    write_lock: Arc<StdMutex<()>>,
    scanning: Arc<AtomicBool>,
}

impl Default for TokenStatsStore {
    fn default() -> Self {
        Self::new(None, ScanRoots::detect_default())
    }
}

impl TokenStatsStore {
    pub fn with_cache_dir(cache_dir: Option<PathBuf>) -> Self {
        Self::new(cache_dir, ScanRoots::detect_default())
    }

    pub fn new(cache_dir: Option<PathBuf>, roots: ScanRoots) -> Self {
        let cache_path = cache_dir.map(|d| d.join(CACHE_FILE));
        let disk = cache_path
            .as_deref()
            .map(load_disk_cache)
            .unwrap_or_default();
        Self {
            cache_path,
            roots,
            inner: Arc::new(StdMutex::new(StoreInner {
                files: disk.files,
                zcode: Vec::new(),
                updated_at: disk.updated_at,
                progress: ScanProgress::default(),
            })),
            write_lock: Arc::new(StdMutex::new(())),
            scanning: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_zcode(&self, sessions: Vec<(String, Vec<TokenEvent>)>) {
        self.inner.lock().unwrap().zcode = sessions
            .into_iter()
            .map(|(session_id, events)| CachedFileEntry {
                source: "zcode_desktop".into(),
                session_id,
                events,
                ..Default::default()
            })
            .collect();
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::Acquire)
    }

    pub fn updated_at(&self) -> i64 {
        self.inner.lock().unwrap().updated_at
    }

    pub fn is_stale(&self) -> bool {
        let updated = self.updated_at();
        updated == 0 || now_ms().saturating_sub(updated) >= FRESH_TTL_MS
    }

    /// 如果当前没有在扫描，则在低优先级后台线程启动增量扫描；若已在扫描则返回 false（单飞锁）。
    pub fn trigger_background_scan<F>(&self, on_progress: F) -> bool
    where
        F: Fn(bool, ScanProgress, bool) + Send + 'static,
    {
        if self
            .scanning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        // 在返回前立即重置进度，防止前端在后台线程拿到锁之前闪现上一次 100% 的旧进度。
        {
            let mut inner = self.inner.lock().unwrap();
            inner.progress = ScanProgress {
                scanned: 0,
                total: 0,
            };
        }
        let store = self.clone();
        let spawned = std::thread::Builder::new()
            .name("creel-token-scan".into())
            .spawn(move || {
                lower_current_thread_priority();
                store.run_scan_sync(on_progress);
            });
        if spawned.is_err() {
            self.scanning.store(false, Ordering::Release);
            return false;
        }
        true
    }

    /// 同步执行一次增量扫描（主要用于单元测试）。
    #[cfg(test)]
    pub fn scan_sync(&self) {
        if self
            .scanning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.run_scan_sync(|_, _, _| {});
    }

    fn run_scan_sync<F>(&self, on_progress: F)
    where
        F: Fn(bool, ScanProgress, bool),
    {
        struct ResetFlag(Arc<AtomicBool>);
        impl Drop for ResetFlag {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let guard = ResetFlag(self.scanning.clone());

        let discovered = discover_source_files(&self.roots);
        let total = discovered.len();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.progress = ScanProgress { scanned: 0, total };
        }
        on_progress(true, ScanProgress { scanned: 0, total }, false);

        let valid_keys: HashSet<String> = discovered.iter().map(|f| path_key(&f.path)).collect();

        // 仅克隆现有文件的元数据快照用于比对，避免在磁盘 I/O 期间持有内存锁
        let mut working: HashMap<String, CachedFileEntry> = {
            let inner = self.inner.lock().unwrap();
            inner.files.clone()
        };
        let mut changed_any = false;
        let before_len = working.len();
        working.retain(|k, _| valid_keys.contains(k));
        if working.len() != before_len {
            changed_any = true;
        }

        let mut last_emit = Instant::now();
        let mut last_checkpoint = Instant::now();
        let mut dirty_since_checkpoint = 0usize;
        let mut batch_dirty: Vec<(String, CachedFileEntry)> = Vec::new();

        for (idx, src) in discovered.iter().enumerate() {
            let key = path_key(&src.path);
            let existing = working.get(&key);
            if let Some(updated_entry) = scan_single_file(src, existing) {
                working.insert(key.clone(), updated_entry.clone());
                batch_dirty.push((key, updated_entry));
                dirty_since_checkpoint += 1;
                changed_any = true;
            }
            let scanned = idx + 1;
            // 循环内仅发送“进行中”进度；终态由循环外完成落盘并释放 scanning 标志后统一发出
            if scanned < total {
                let has_new = !batch_dirty.is_empty();
                let should_emit = batch_dirty.len() >= PROGRESS_BATCH_FILES
                    || last_emit.elapsed().as_millis() >= PROGRESS_INTERVAL_MS;
                if should_emit {
                    {
                        let mut inner = self.inner.lock().unwrap();
                        if has_new {
                            for (k, v) in batch_dirty.drain(..) {
                                inner.files.insert(k, v);
                            }
                            inner.updated_at = now_ms();
                        }
                        inner.progress = ScanProgress { scanned, total };
                    }
                    // 检查点写盘限频：避免 O(N^2) 全表重复序列化，同时冷扫中途退出也能保留大部分进度
                    if dirty_since_checkpoint >= CHECKPOINT_DIRTY_FILES
                        && last_checkpoint.elapsed().as_millis() >= CHECKPOINT_INTERVAL_MS
                    {
                        self.save_disk();
                        dirty_since_checkpoint = 0;
                        last_checkpoint = Instant::now();
                    }
                    last_emit = Instant::now();
                    on_progress(true, ScanProgress { scanned, total }, has_new);
                }
            }
        }

        let final_has_new = !batch_dirty.is_empty() || changed_any;
        {
            let mut inner = self.inner.lock().unwrap();
            for (k, v) in batch_dirty.drain(..) {
                inner.files.insert(k, v);
            }
            inner.files.retain(|k, _| valid_keys.contains(k));
            inner.updated_at = now_ms();
            inner.progress = ScanProgress { scanned: total, total };
        }
        if final_has_new || total == 0 {
            self.save_disk();
        }
        // 显式先清除 scanning 标志，再发送唯一一次完成通知，避免前端重查时读到陈旧 scanning=true
        drop(guard);
        on_progress(false, ScanProgress { scanned: total, total }, final_has_new);
    }

    fn save_disk(&self) {
        let Some(path) = &self.cache_path else {
            return;
        };
        let _write_guard = self.write_lock.lock().unwrap();
        let snapshot = {
            let inner = self.inner.lock().unwrap();
            DiskStatsCache {
                version: CACHE_VERSION,
                updated_at: inner.updated_at,
                files: inner.files.clone(),
            }
        };
        save_disk_cache(path, &snapshot);
    }

    pub fn query(
        &self,
        period: &str,
        source_filter: &str,
        utc_offset_mins: i32,
        agy_cwds: &HashMap<String, String>,
    ) -> Value {
        self.query_at(period, source_filter, utc_offset_mins, agy_cwds, now_ms())
    }

    pub fn query_at(
        &self,
        period: &str,
        source_filter: &str,
        utc_offset_mins: i32,
        agy_cwds: &HashMap<String, String>,
        reference_now_ms: i64,
    ) -> Value {
        // 直接借用 inner.files 中的事件切片聚合，避免全量深拷贝 Vec<TokenEvent> 与内部 String
        let scanning = self.is_scanning();
        let inner = self.inner.lock().unwrap();
        aggregate_files(
            &inner.files,
            &inner.zcode,
            period,
            source_filter,
            utc_offset_mins,
            agy_cwds,
            reference_now_ms,
            scanning,
            inner.progress,
            inner.updated_at,
        )
    }
}

#[cfg(windows)]
fn lower_current_thread_priority() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(h_thread: *mut std::ffi::c_void, n_priority: i32) -> i32;
    }
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(not(windows))]
fn lower_current_thread_priority() {}

#[derive(Clone, Debug)]
struct DiscoveredFile {
    path: PathBuf,
    source: &'static str,
    size: u64,
    mtime_ns: i128,
}

fn path_key(path: &Path) -> String {
    let raw = path.display().to_string();
    #[cfg(windows)]
    {
        raw.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

fn mtime_ns_of(meta: &fs::Metadata) -> i128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0)
}

fn discover_source_files(roots: &ScanRoots) -> Vec<DiscoveredFile> {
    let mut out = Vec::new();
    for dir in &roots.codex_sessions {
        if dir.is_dir() {
            collect_jsonl_recursive(dir, "codex", 0, &mut out);
        }
    }
    if let Some(ref brain) = roots.agy_cli_brain {
        if brain.is_dir() {
            collect_agy_transcripts(brain, "agy_cli", &mut out);
        }
    }
    if let Some(ref brain) = roots.agy_app_brain {
        if brain.is_dir() {
            collect_agy_transcripts(brain, "agy_app", &mut out);
        }
    }
    // 最新修改的文件排在前面，边扫边出数据时今天与近期指标最先出现
    out.sort_by(|a, b| b.mtime_ns.cmp(&a.mtime_ns));
    out
}

fn collect_jsonl_recursive(
    dir: &Path,
    source: &'static str,
    depth: usize,
    out: &mut Vec<DiscoveredFile>,
) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_jsonl_recursive(&path, source, depth + 1, out);
        } else if ft.is_file() {
            let is_jsonl = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"));
            if !is_jsonl {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.len() > 0 {
                    out.push(DiscoveredFile {
                        path,
                        source,
                        size: meta.len(),
                        mtime_ns: mtime_ns_of(&meta),
                    });
                }
            }
        }
    }
}

fn collect_agy_transcripts(brain: &Path, source: &'static str, out: &mut Vec<DiscoveredFile>) {
    let Ok(entries) = fs::read_dir(brain) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let transcript = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript_full.jsonl");
        if let Ok(meta) = fs::symlink_metadata(&transcript) {
            if meta.is_file() && meta.len() > 0 {
                out.push(DiscoveredFile {
                    path: transcript,
                    source,
                    size: meta.len(),
                    mtime_ns: mtime_ns_of(&meta),
                });
            }
        }
    }
}

fn compute_head_hash(file: &mut File) -> std::io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut buf = [0u8; HEAD_HASH_BYTES];
    let n = file.read(&mut buf)?;
    let digest = Sha256::digest(&buf[..n]);
    let mut hex = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// 扫描单个文件。如果与缓存完全一致返回 `None`；若遇文件独占锁读取失败也返回 `None`（保留旧缓存）。
fn scan_single_file(
    src: &DiscoveredFile,
    existing: Option<&CachedFileEntry>,
) -> Option<CachedFileEntry> {
    if let Some(prev) = existing {
        if prev.size == src.size && prev.mtime_ns == src.mtime_ns && prev.source == src.source {
            return None;
        }
    }
    let mut file = File::open(&src.path).ok()?;
    let head_hash = compute_head_hash(&mut file).ok()?;

    let incremental = existing.filter(|prev| {
        prev.source == src.source
            && prev.offset <= src.size
            && !prev.head_hash.is_empty()
            && prev.head_hash == head_hash
    });

    let mut entry = if let Some(prev) = incremental {
        prev.clone()
    } else {
        CachedFileEntry {
            source: src.source.to_owned(),
            session_id: extract_default_session_id(src.source, &src.path),
            ..CachedFileEntry::default()
        }
    };
    entry.size = src.size;
    entry.mtime_ns = src.mtime_ns;
    entry.head_hash = head_hash;

    let start_offset = if incremental.is_some() { entry.offset } else { 0 };
    let needs_full_rescan = parse_from_offset(&mut file, start_offset, &mut entry).ok()?;
    if needs_full_rescan {
        // 旧模式增量读期间首次发现 token_usage_record，彻底重置上下文与事件并从 0 重扫
        entry.events.clear();
        entry.seen_ids.clear();
        entry.last_total = None;
        entry.cwd.clear();
        entry.model.clear();
        entry.session_id = extract_default_session_id(&entry.source, &src.path);
        entry.offset = 0;
        let _ = parse_from_offset(&mut file, 0, &mut entry).ok()?;
    }
    Some(entry)
}

fn extract_default_session_id(source: &str, path: &Path) -> String {
    if source == "codex" {
        return path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
    }
    // <brain>/<conv_id>/.system_generated/logs/transcript_full.jsonl
    path.parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned()
}

/// 有上限逐行读取，防止超长异常行导致 OOM。
/// 返回 `(总消耗字节数, 是否因超限被跳过, 是否以 \n 结束)`。
fn read_line_bounded(
    reader: &mut BufReader<&mut File>,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<(usize, bool, bool)> {
    buf.clear();
    let mut consumed = 0usize;
    let mut oversized = false;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            return Ok((consumed, oversized, false));
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if !oversized {
                if buf.len() + take <= max_bytes {
                    buf.extend_from_slice(&avail[..take]);
                } else {
                    oversized = true;
                    buf.clear();
                }
            }
            reader.consume(take);
            consumed += take;
            return Ok((consumed, oversized, true));
        }
        let len = avail.len();
        if !oversized {
            if buf.len() + len <= max_bytes {
                buf.extend_from_slice(avail);
            } else {
                oversized = true;
                buf.clear();
            }
        }
        reader.consume(len);
        consumed += len;
    }
}

/// 返回 `Ok(true)` 表示需要从 0 偏移全量重扫该文件（用于避免新旧事件混算）。
fn parse_from_offset(
    file: &mut File,
    start_offset: u64,
    entry: &mut CachedFileEntry,
) -> std::io::Result<bool> {
    file.seek(SeekFrom::Start(start_offset))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut line_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut seen: HashSet<String> = entry.seen_ids.iter().cloned().collect();
    let mut current_offset = start_offset;
    let is_codex = entry.source == "codex";

    loop {
        let (n, oversized, ended_with_nl) =
            read_line_bounded(&mut reader, &mut line_buf, MAX_LINE_BYTES)?;
        if n == 0 {
            break;
        }
        if oversized {
            if ended_with_nl {
                current_offset += n as u64;
                continue;
            }
            break;
        }

        let line = trim_ascii(&line_buf);
        // 末尾无换行符时必须验证为完整合法 JSON 才推进 offset，避免截断在嵌套 `}` 时丢失事件
        let parsed_tail = if !ended_with_nl {
            if line.len() < 2 || line[0] != b'{' || line[line.len() - 1] != b'}' {
                break;
            }
            match serde_json::from_slice::<Value>(line) {
                Ok(v) => Some(v),
                Err(_) => break,
            }
        } else {
            None
        };

        current_offset += n as u64;

        if line.len() < 16 || line[0] != b'{' {
            continue;
        }
        if is_codex {
            let rescan = parse_codex_line(line, parsed_tail, entry, &mut seen);
            if rescan {
                return Ok(true);
            }
        } else {
            parse_agy_line(line, parsed_tail, entry, &mut seen);
        }
    }

    entry.offset = current_offset;
    entry.seen_ids = seen.into_iter().collect();
    Ok(false)
}

fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
    while let Some(&b) = bytes.first() {
        if b.is_ascii_whitespace() {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    while let Some(&b) = bytes.last() {
        if b.is_ascii_whitespace() {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    find_bytes(haystack, needle).is_some()
}

/// 从 JSON 头部快速提取紧跟 `prefix`（如 `"type":"`）的字符串值字节切片。
fn json_str_after<'a>(head: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let start = find_bytes(head, prefix)? + prefix.len();
    let rest = &head[start..];
    let end = rest.iter().position(|&b| b == b'"')?;
    Some(&rest[..end])
}

fn parse_codex_line(
    line: &[u8],
    pre_parsed: Option<Value>,
    entry: &mut CachedFileEntry,
    seen: &mut HashSet<String>,
) -> bool {
    // O(1) 头部快筛：Codex rollout 99%+ 大行（response_item/world_state/item_completed）在头部前 256 字节即可跳过，
    // 若头部格式异常（如键序重排或带空格）再回退全行字节匹配。
    let head = &line[..line.len().min(256)];
    if let Some(top) = json_str_after(head, b"\"type\":\"") {
        match top {
            b"session_meta" | b"turn_context" | b"token_usage_record" => {}
            b"event_msg" => {
                if let Some(pt) = json_str_after(head, b"\"payload\":{\"type\":\"") {
                    if pt != b"token_count" && pt != b"thread_settings_applied" {
                        return false;
                    }
                } else if !contains_bytes(line, b"\"token_count\"")
                    && !contains_bytes(line, b"\"thread_settings_applied\"")
                {
                    return false;
                }
            }
            _ => return false,
        }
    } else {
        let is_meta = contains_bytes(line, b"\"session_meta\"");
        let is_turn = contains_bytes(line, b"\"turn_context\"");
        let is_settings = contains_bytes(line, b"\"thread_settings_applied\"");
        let is_tur = contains_bytes(line, b"\"token_usage_record\"");
        let is_tc =
            contains_bytes(line, b"\"token_count\"") && contains_bytes(line, b"\"event_msg\"");
        if !is_meta && !is_turn && !is_settings && !is_tur && !is_tc {
            return false;
        }
    }

    let val = match pre_parsed {
        Some(v) => v,
        None => match serde_json::from_slice::<Value>(line) {
            Ok(v) => v,
            Err(_) => return false,
        },
    };
    let top_type = val["type"].as_str().unwrap_or_default();
    let payload = &val["payload"];

    match top_type {
        "session_meta" => {
            if let Some(id) = non_empty_str(&payload["id"]) {
                entry.session_id = id.to_owned();
            }
            if let Some(cwd) = non_empty_str(&payload["cwd"]) {
                entry.cwd = cwd.to_owned();
            }
            if let Some(model) = non_empty_str(&payload["model"]) {
                entry.model = model.to_owned();
            }
        }
        "turn_context" => {
            if let Some(cwd) = non_empty_str(&payload["cwd"]) {
                entry.cwd = cwd.to_owned();
            }
            if let Some(model) = non_empty_str(&payload["model"]) {
                entry.model = model.to_owned();
            }
        }
        "event_msg" if payload["type"].as_str() == Some("thread_settings_applied") => {
            let settings = &payload["thread_settings"];
            if let Some(cwd) = non_empty_str(&settings["cwd"]) {
                entry.cwd = cwd.to_owned();
            }
            if let Some(model) = non_empty_str(&settings["model"]) {
                entry.model = model.to_owned();
            }
        }
        "token_usage_record" => {
            if !entry.has_tur {
                entry.has_tur = true;
                if !entry.events.is_empty() {
                    // 此前记录过 legacy token_count，触发单文件重扫以保证纯 token_usage_record 口径
                    return true;
                }
            }
            if let Some(resp_id) = non_empty_str(&payload["response_id"]) {
                if !seen.insert(format!("r:{resp_id}")) {
                    return false;
                }
            }
            let Some(raw) = parse_codex_raw_usage(&payload["usage"]) else {
                return false;
            };
            if raw.is_zero() {
                return false;
            }
            let ts = non_empty_str(&val["timestamp"])
                .and_then(parse_rfc3339_ms)
                .unwrap_or(0);
            if ts < MIN_VALID_TS_MS {
                return false;
            }
            let model = non_empty_str(&payload["model"])
                .unwrap_or(entry.model.as_str())
                .to_owned();
            let net_input = raw
                .input
                .saturating_sub(raw.cache_read.saturating_add(raw.cache_write));
            entry.events.push(TokenEvent {
                ts,
                model,
                cwd: entry.cwd.clone(),
                input: net_input,
                cache_read: raw.cache_read,
                cache_write: raw.cache_write,
                output: raw.output,
                reasoning: raw.reasoning,
            });
        }
        "event_msg" if payload["type"].as_str() == Some("token_count") => {
            if entry.has_tur {
                return false;
            }
            // 先校验时间戳再推进 last_total，避免非法时间戳行污染累计基准
            let ts = non_empty_str(&val["timestamp"])
                .and_then(parse_rfc3339_ms)
                .unwrap_or(0);
            if ts < MIN_VALID_TS_MS {
                return false;
            }
            let info = &payload["info"];
            let total = parse_codex_raw_usage(&info["total_token_usage"]);
            let last = parse_codex_raw_usage(&info["last_token_usage"]);
            let delta = match (total, &entry.last_total, last) {
                (Some(tot), Some(prev), last_opt) => {
                    if tot == *prev {
                        return false;
                    }
                    let d = if tot.covers(prev) {
                        tot.delta_from(prev)
                    } else if let Some(l) = last_opt {
                        l
                    } else {
                        tot.clone()
                    };
                    entry.last_total = Some(tot);
                    d
                }
                (Some(tot), None, last_opt) => {
                    entry.last_total = Some(tot.clone());
                    last_opt.unwrap_or(tot)
                }
                (None, _, Some(l)) => l,
                (None, _, None) => return false,
            };
            if delta.is_zero() {
                return false;
            }
            let net_input = delta
                .input
                .saturating_sub(delta.cache_read.saturating_add(delta.cache_write));
            entry.events.push(TokenEvent {
                ts,
                model: entry.model.clone(),
                cwd: entry.cwd.clone(),
                input: net_input,
                cache_read: delta.cache_read,
                cache_write: delta.cache_write,
                output: delta.output,
                reasoning: delta.reasoning,
            });
        }
        _ => {}
    }
    false
}

fn parse_codex_raw_usage(v: &Value) -> Option<RawUsageSnapshot> {
    if !v.is_object() {
        return None;
    }
    let input = v["input_tokens"].as_u64().unwrap_or(0);
    let cache_read = v["cached_input_tokens"].as_u64().unwrap_or(0);
    let cache_write = v["cache_write_input_tokens"].as_u64().unwrap_or(0);
    let output = v["output_tokens"].as_u64().unwrap_or(0);
    let reasoning = v["reasoning_output_tokens"].as_u64().unwrap_or(0);
    if input == 0 && cache_read == 0 && cache_write == 0 && output == 0 && reasoning == 0 {
        return None;
    }
    Some(RawUsageSnapshot {
        input,
        cache_read,
        cache_write,
        output,
        reasoning,
    })
}

fn parse_agy_line(
    line: &[u8],
    pre_parsed: Option<Value>,
    entry: &mut CachedFileEntry,
    seen: &mut HashSet<String>,
) {
    // 字节快筛：覆盖全部 4 种 token 字段
    if !contains_bytes(line, b"\"MODEL\"")
        || (!contains_bytes(line, b"\"input_tokens\"")
            && !contains_bytes(line, b"\"output_tokens\"")
            && !contains_bytes(line, b"\"cache_read_tokens\"")
            && !contains_bytes(line, b"\"cache_write_tokens\""))
    {
        return;
    }
    let val = match pre_parsed {
        Some(v) => v,
        None => match serde_json::from_slice::<Value>(line) {
            Ok(v) => v,
            Err(_) => return,
        },
    };
    if val["source"].as_str() != Some("MODEL") {
        return;
    }
    let input = val["input_tokens"].as_u64().unwrap_or(0);
    let cache_read = val["cache_read_tokens"].as_u64().unwrap_or(0);
    let cache_write = val["cache_write_tokens"].as_u64().unwrap_or(0);
    let output = val["output_tokens"].as_u64().unwrap_or(0);
    let reasoning = val["thought_tokens"]
        .as_u64()
        .or_else(|| val["reasoning_tokens"].as_u64())
        .unwrap_or(0);
    if input == 0 && cache_read == 0 && cache_write == 0 && output == 0 {
        return;
    }
    let ts = non_empty_str(&val["created_at"])
        .and_then(parse_rfc3339_ms)
        .unwrap_or(0);
    if ts < MIN_VALID_TS_MS {
        return;
    }
    if let Some(step_idx) = val["step_index"].as_i64() {
        if !seen.insert(format!("s:{step_idx}")) {
            return;
        }
    }
    let model = non_empty_str(&val["model"]).unwrap_or_default().to_owned();
    entry.events.push(TokenEvent {
        ts,
        model,
        cwd: entry.cwd.clone(),
        input,
        cache_read,
        cache_write,
        output,
        reasoning,
    });
}

fn non_empty_str(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// 将 RFC 3339 时间字符串（如 `2026-12-23T14:05:24.050Z` 或带 `+08:00` 偏移）解析为 Unix 毫秒。
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-'
        || b[7] != b'-'
        || (b[10] != b'T' && b[10] != b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = s.get(19..)?;
    let mut frac_ms: i64 = 0;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits_len = after_dot
            .bytes()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let take = digits_len.min(3);
        let mut val: i64 = 0;
        for ch in after_dot.as_bytes()[..take].iter() {
            val = val * 10 + (ch - b'0') as i64;
        }
        for _ in take..3 {
            val *= 10;
        }
        frac_ms = val;
        rest = after_dot.get(digits_len..)?;
    }
    let offset_secs: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else if rest.len() == 6
        && (rest.starts_with('+') || rest.starts_with('-'))
        && rest.as_bytes()[3] == b':'
    {
        let sign = if rest.starts_with('+') { 1 } else { -1 };
        let oh: i64 = rest.get(1..3)?.parse().ok()?;
        let om: i64 = rest.get(4..6)?.parse().ok()?;
        if oh > 23 || om > 59 {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_secs;
    Some(secs * 1000 + frac_ms)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

fn format_date_from_day(day_index: i64) -> String {
    let (y, m, d) = civil_from_days(day_index);
    format!("{y:04}-{m:02}-{d:02}")
}

fn format_short_date_from_day(day_index: i64) -> String {
    let (_, m, d) = civil_from_days(day_index);
    format!("{m:02}-{d:02}")
}

/// 公开 API 费率表（美元 / 1M tokens）：`(input, cache_read, cache_write, output)`。
/// 仅供按量折算参考，订阅制配额不直接按此扣费。
#[derive(Clone, Copy, Debug)]
struct ModelRates {
    input: f64,
    cache_read: f64,
    cache_write: f64,
    output: f64,
}

fn strip_effort_suffix(model: &str) -> &str {
    let mut s = model.trim();
    for suffix in [
        "-persistent",
        "-tiered-high",
        "-tiered-medium",
        "-tiered-low",
        "-tiered",
        "-xhigh",
        "-minimal",
        "-medium",
        "-ultra",
        "-high",
        "-low",
        "-max",
        "-none",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.is_empty() {
                s = stripped;
            }
        }
    }
    s
}

fn model_rates(model: &str) -> Option<ModelRates> {
    let lower = strip_effort_suffix(model).to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    // OpenAI / Codex 系列（更具体的前缀放前面）
    if lower.starts_with("gpt-6.3") || lower.starts_with("gpt-6-pro") {
        return Some(ModelRates { input: 2.50, cache_read: 0.25, cache_write: 2.50, output: 15.00 });
    }
    if lower.starts_with("gpt-6.2") || lower.starts_with("gpt-6-luna") || lower.starts_with("gpt-6") {
        return Some(ModelRates { input: 1.75, cache_read: 0.175, cache_write: 1.75, output: 14.00 });
    }
    if lower.starts_with("gpt-5-mini") || lower.starts_with("gpt-5-nano") {
        return Some(ModelRates { input: 0.25, cache_read: 0.025, cache_write: 0.25, output: 2.00 });
    }
    if lower.starts_with("gpt-5") || lower.contains("codex") {
        return Some(ModelRates { input: 1.25, cache_read: 0.125, cache_write: 1.25, output: 10.00 });
    }
    if lower.starts_with("gpt-4.1-mini") || lower.starts_with("gpt-4o-mini") || lower.starts_with("o4-mini") || lower.starts_with("o3-mini") {
        return Some(ModelRates { input: 0.40, cache_read: 0.10, cache_write: 0.40, output: 1.60 });
    }
    if lower.starts_with("gpt-4.1") || lower.starts_with("gpt-4o") || lower.starts_with("o3") {
        return Some(ModelRates { input: 2.00, cache_read: 0.50, cache_write: 2.00, output: 8.00 });
    }
    // Gemini / Antigravity 系列：flash-lite 必须在 flash 之前匹配
    if lower.contains("flash-lite") || lower.starts_with("gemini-helium") || lower.starts_with("gemini-2.0-flash") {
        return Some(ModelRates { input: 0.10, cache_read: 0.025, cache_write: 0.10, output: 0.40 });
    }
    if lower.starts_with("gemini-4-neon") || lower.starts_with("gemini-3-pro") || lower.starts_with("gemini-2.5-pro") {
        return Some(ModelRates { input: 1.25, cache_read: 0.31, cache_write: 1.25, output: 10.00 });
    }
    if lower.starts_with("gemini-4-carbon") || lower.starts_with("gemini-4-hydrogen") || lower.starts_with("gemini-3-flash") || lower.starts_with("gemini-2.5-flash") {
        return Some(ModelRates { input: 0.30, cache_read: 0.075, cache_write: 0.30, output: 2.50 });
    }
    if lower.starts_with("gemini") {
        return Some(ModelRates { input: 0.50, cache_read: 0.125, cache_write: 0.50, output: 3.00 });
    }
    // Claude 系列
    if lower.starts_with("claude-opus") || lower.contains("opus") {
        return Some(ModelRates { input: 15.00, cache_read: 1.50, cache_write: 18.75, output: 75.00 });
    }
    if lower.starts_with("claude-sonnet") || lower.contains("sonnet") {
        return Some(ModelRates { input: 3.00, cache_read: 0.30, cache_write: 3.75, output: 15.00 });
    }
    if lower.starts_with("claude-haiku") || lower.contains("haiku") {
        return Some(ModelRates { input: 0.80, cache_read: 0.08, cache_write: 1.00, output: 4.00 });
    }
    None
}

pub fn estimate_event_cost_usd(ev: &TokenEvent) -> Option<f64> {
    let rates = model_rates(&ev.model)?;
    let usd = (ev.input as f64 * rates.input
        + ev.cache_read as f64 * rates.cache_read
        + ev.cache_write as f64 * rates.cache_write
        + ev.output as f64 * rates.output)
        / 1_000_000.0;
    Some(usd)
}

fn normalize_period(period: &str) -> &'static str {
    match period {
        "today" => "today",
        "7d" => "7d",
        "30d" => "30d",
        _ => "all",
    }
}

fn normalize_source_filter(filter: &str) -> &'static str {
    match filter {
        "zcode_desktop" => "zcode_desktop",
        "codex" => "codex",
        "agy" => "agy",
        "agy_cli" => "agy_cli",
        "agy_app" => "agy_app",
        _ => "all",
    }
}

fn source_matches(source: &str, filter: &str) -> bool {
    match filter {
        "all" => true,
        "agy" => source == "agy_cli" || source == "agy_app",
        other => source == other,
    }
}

#[derive(Default)]
struct BucketAcc {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    reasoning: u64,
    calls: u64,
    cost_usd: f64,
    priced_calls: u64,
    unpriced_calls: u64,
}

impl BucketAcc {
    fn add(&mut self, ev: &TokenEvent, cost: Option<f64>) {
        self.input = self.input.saturating_add(ev.input);
        self.cache_read = self.cache_read.saturating_add(ev.cache_read);
        self.cache_write = self.cache_write.saturating_add(ev.cache_write);
        self.output = self.output.saturating_add(ev.output);
        self.reasoning = self.reasoning.saturating_add(ev.reasoning);
        self.calls = self.calls.saturating_add(1);
        if let Some(c) = cost {
            self.cost_usd += c;
            self.priced_calls += 1;
        } else {
            self.unpriced_calls += 1;
        }
    }

    fn total_tokens(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }

    fn cache_hit_rate(&self) -> f64 {
        let prompt = self
            .input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write);
        if prompt == 0 {
            0.0
        } else {
            self.cache_read as f64 / prompt as f64
        }
    }
}

fn round_usd(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn normalize_project_key(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    let stripped = trimmed.trim_end_matches(['\\', '/']);
    let display_trimmed = if stripped.is_empty() {
        trimmed
    } else if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        // 保留 Windows 盘符根目录如 `D:\`
        trimmed
    } else {
        stripped
    };
    let key = {
        #[cfg(windows)]
        {
            display_trimmed.replace('/', "\\").to_lowercase()
        }
        #[cfg(not(windows))]
        {
            display_trimmed.to_owned()
        }
    };
    let name = Path::new(display_trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(display_trimmed)
        .to_owned();
    (key, name)
}

#[allow(clippy::too_many_arguments)]
fn aggregate_files(
    files: &HashMap<String, CachedFileEntry>,
    zcode: &[CachedFileEntry],
    raw_period: &str,
    raw_source_filter: &str,
    utc_offset_mins: i32,
    agy_cwds: &HashMap<String, String>,
    reference_now_ms: i64,
    scanning: bool,
    progress: ScanProgress,
    updated_at: i64,
) -> Value {
    let period = normalize_period(raw_period);
    let source_filter = normalize_source_filter(raw_source_filter);
    let offset_ms = (utc_offset_mins as i64).clamp(-14 * 60, 14 * 60) * 60_000;
    let local_now_ms = reference_now_ms + offset_ms;
    let today_day = local_now_ms.div_euclid(DAY_MS);
    let today_start_local = today_day * DAY_MS;
    let max_reasonable_ts = reference_now_ms + DAY_MS;

    let min_local_ms: Option<i64> = match period {
        "today" => Some(today_start_local),
        "7d" => Some((today_day - 6) * DAY_MS),
        "30d" => Some((today_day - 29) * DAY_MS),
        _ => None,
    };

    let heatmap_start_day = today_day - (HEATMAP_DAYS - 1);
    let mut heatmap_days: HashMap<i64, (u64, u64, f64)> = HashMap::new();

    let mut summary = BucketAcc::default();
    let mut by_source: HashMap<String, BucketAcc> = HashMap::new();
    let mut by_model: HashMap<String, BucketAcc> = HashMap::new();
    let mut by_project: HashMap<String, (String, String, BucketAcc)> = HashMap::new();

    let mut hour_buckets: Vec<BucketAcc> = (0..24).map(|_| BucketAcc::default()).collect();
    let mut day_buckets: HashMap<i64, BucketAcc> = HashMap::new();

    for entry in files.values().chain(zcode) {
        if !source_matches(&entry.source, source_filter) {
            continue;
        }
        let fallback_cwd = if !entry.cwd.is_empty() {
            entry.cwd.as_str()
        } else if !entry.session_id.is_empty() {
            agy_cwds
                .get(&entry.session_id)
                .map(String::as_str)
                .unwrap_or("")
        } else {
            ""
        };
        for ev in &entry.events {
            if ev.ts < MIN_VALID_TS_MS || ev.ts > max_reasonable_ts {
                continue;
            }
            let local_ts = ev.ts + offset_ms;
            let ev_day = local_ts.div_euclid(DAY_MS);
            let cost = estimate_event_cost_usd(ev);

            if ev_day >= heatmap_start_day && ev_day <= today_day {
                let slot = heatmap_days.entry(ev_day).or_insert((0, 0, 0.0));
                slot.0 = slot.0.saturating_add(ev.total_tokens());
                slot.1 = slot.1.saturating_add(1);
                if let Some(c) = cost {
                    slot.2 += c;
                }
            }

            if let Some(min_ms) = min_local_ms {
                if local_ts < min_ms || local_ts >= (today_day + 1) * DAY_MS {
                    continue;
                }
            }

            summary.add(ev, cost);
            by_source.entry(entry.source.clone()).or_default().add(ev, cost);

            let model_key = if ev.model.is_empty() {
                "unknown".to_owned()
            } else {
                ev.model.clone()
            };
            by_model.entry(model_key).or_default().add(ev, cost);

            let raw_cwd = if !ev.cwd.is_empty() {
                ev.cwd.as_str()
            } else {
                fallback_cwd
            };
            let (proj_key, proj_name) = normalize_project_key(raw_cwd);
            let effective_key = if proj_key.is_empty() {
                "__unassigned__".to_owned()
            } else {
                proj_key
            };
            let proj_entry = by_project
                .entry(effective_key)
                .or_insert_with(|| (proj_name, raw_cwd.to_owned(), BucketAcc::default()));
            if proj_entry.1.is_empty() && !raw_cwd.is_empty() {
                proj_entry.1 = raw_cwd.to_owned();
            }
            proj_entry.2.add(ev, cost);

            if period == "today" {
                let hour = ((local_ts - today_start_local) / HOUR_MS).clamp(0, 23) as usize;
                hour_buckets[hour].add(ev, cost);
            } else {
                day_buckets.entry(ev_day).or_default().add(ev, cost);
            }
        }
    }

    let series: Vec<Value> = match period {
        "today" => hour_buckets
            .iter()
            .enumerate()
            .map(|(h, acc)| {
                json!({
                    "key": format!("{h:02}:00"),
                    "label": format!("{h:02}:00"),
                    "totalTokens": acc.total_tokens(),
                    "inputTokens": acc.input,
                    "cacheReadTokens": acc.cache_read,
                    "cacheWriteTokens": acc.cache_write,
                    "outputTokens": acc.output,
                    "calls": acc.calls,
                    "costUsd": round_usd(acc.cost_usd),
                })
            })
            .collect(),
        "7d" | "30d" => {
            let span = if period == "7d" { 7 } else { 30 };
            let start_day = today_day - (span - 1);
            (start_day..=today_day)
                .map(|d| {
                    let acc = day_buckets.get(&d);
                    json!({
                        "key": format_date_from_day(d),
                        "label": format_short_date_from_day(d),
                        "totalTokens": acc.map(BucketAcc::total_tokens).unwrap_or(0),
                        "inputTokens": acc.map(|a| a.input).unwrap_or(0),
                        "cacheReadTokens": acc.map(|a| a.cache_read).unwrap_or(0),
                        "cacheWriteTokens": acc.map(|a| a.cache_write).unwrap_or(0),
                        "outputTokens": acc.map(|a| a.output).unwrap_or(0),
                        "calls": acc.map(|a| a.calls).unwrap_or(0),
                        "costUsd": round_usd(acc.map(|a| a.cost_usd).unwrap_or(0.0)),
                    })
                })
                .collect()
        }
        _ => {
            let min_day = day_buckets.keys().copied().min();
            let max_day = day_buckets
                .keys()
                .copied()
                .max()
                .unwrap_or(today_day)
                .max(today_day);
            match min_day {
                None => Vec::new(),
                Some(first) if max_day - first <= 60 => (first..=max_day)
                    .map(|d| {
                        let acc = day_buckets.get(&d);
                        json!({
                            "key": format_date_from_day(d),
                            "label": format_short_date_from_day(d),
                            "totalTokens": acc.map(BucketAcc::total_tokens).unwrap_or(0),
                            "inputTokens": acc.map(|a| a.input).unwrap_or(0),
                            "cacheReadTokens": acc.map(|a| a.cache_read).unwrap_or(0),
                            "cacheWriteTokens": acc.map(|a| a.cache_write).unwrap_or(0),
                            "outputTokens": acc.map(|a| a.output).unwrap_or(0),
                            "calls": acc.map(|a| a.calls).unwrap_or(0),
                            "costUsd": round_usd(acc.map(|a| a.cost_usd).unwrap_or(0.0)),
                        })
                    })
                    .collect(),
                Some(first) => {
                    let mut months: HashMap<(i64, u32), BucketAcc> = HashMap::new();
                    for (d, acc) in &day_buckets {
                        let (y, m, _) = civil_from_days(*d);
                        let slot = months.entry((y, m)).or_default();
                        slot.input = slot.input.saturating_add(acc.input);
                        slot.cache_read = slot.cache_read.saturating_add(acc.cache_read);
                        slot.cache_write = slot.cache_write.saturating_add(acc.cache_write);
                        slot.output = slot.output.saturating_add(acc.output);
                        slot.reasoning = slot.reasoning.saturating_add(acc.reasoning);
                        slot.calls = slot.calls.saturating_add(acc.calls);
                        slot.cost_usd += acc.cost_usd;
                    }
                    let (mut y, mut m, _) = civil_from_days(first);
                    let (end_y, end_m, _) = civil_from_days(max_day);
                    let mut out = Vec::new();
                    while (y, m) <= (end_y, end_m) {
                        let acc = months.get(&(y, m));
                        let key = format!("{y:04}-{m:02}");
                        out.push(json!({
                            "key": key,
                            "label": format!("{y:04}-{m:02}"),
                            "totalTokens": acc.map(BucketAcc::total_tokens).unwrap_or(0),
                            "inputTokens": acc.map(|a| a.input).unwrap_or(0),
                            "cacheReadTokens": acc.map(|a| a.cache_read).unwrap_or(0),
                            "cacheWriteTokens": acc.map(|a| a.cache_write).unwrap_or(0),
                            "outputTokens": acc.map(|a| a.output).unwrap_or(0),
                            "calls": acc.map(|a| a.calls).unwrap_or(0),
                            "costUsd": round_usd(acc.map(|a| a.cost_usd).unwrap_or(0.0)),
                        }));
                        m += 1;
                        if m > 12 {
                            m = 1;
                            y += 1;
                        }
                    }
                    out
                }
            }
        }
    };

    let mut non_zero_totals: Vec<u64> = heatmap_days
        .values()
        .map(|(t, _, _)| *t)
        .filter(|t| *t > 0)
        .collect();
    non_zero_totals.sort_unstable();
    let q = |p: f64| -> u64 {
        if non_zero_totals.is_empty() {
            return 0;
        }
        let idx = ((non_zero_totals.len() - 1) as f64 * p).round() as usize;
        non_zero_totals[idx]
    };
    let (q1, q2, q3) = (q(0.25), q(0.50), q(0.75));
    let heatmap: Vec<Value> = (heatmap_start_day..=today_day)
        .map(|d| {
            let (total, calls, cost) = heatmap_days.get(&d).copied().unwrap_or((0, 0, 0.0));
            let level = if total == 0 {
                0
            } else if q1 == q3 {
                // 仅有单一活跃档位时展示明显高亮色阶，避免全灰淡
                3
            } else if total <= q1 {
                1
            } else if total <= q2 {
                2
            } else if total <= q3 {
                3
            } else {
                4
            };
            let weekday = (d + 3).rem_euclid(7);
            json!({
                "date": format_date_from_day(d),
                "weekday": weekday,
                "totalTokens": total,
                "calls": calls,
                "costUsd": round_usd(cost),
                "level": level,
            })
        })
        .collect();

    let mut source_rows: Vec<(String, BucketAcc)> = by_source.into_iter().collect();
    source_rows.sort_by(|a, b| b.1.total_tokens().cmp(&a.1.total_tokens()));
    let by_source_json: Vec<Value> = source_rows
        .into_iter()
        .map(|(id, acc)| {
            json!({
                "id": id,
                "totalTokens": acc.total_tokens(),
                "inputTokens": acc.input,
                "cacheReadTokens": acc.cache_read,
                "cacheWriteTokens": acc.cache_write,
                "outputTokens": acc.output,
                "reasoningTokens": acc.reasoning,
                "calls": acc.calls,
                "cacheHitRate": acc.cache_hit_rate(),
                "costUsd": round_usd(acc.cost_usd),
                "priced": acc.priced_calls > 0,
            })
        })
        .collect();

    let mut model_rows: Vec<(String, BucketAcc)> = by_model.into_iter().collect();
    model_rows.sort_by(|a, b| b.1.total_tokens().cmp(&a.1.total_tokens()));
    let by_model_json: Vec<Value> = model_rows
        .into_iter()
        .take(30)
        .map(|(name, acc)| {
            json!({
                "model": name,
                "totalTokens": acc.total_tokens(),
                "inputTokens": acc.input,
                "cacheReadTokens": acc.cache_read,
                "cacheWriteTokens": acc.cache_write,
                "outputTokens": acc.output,
                "reasoningTokens": acc.reasoning,
                "calls": acc.calls,
                "cacheHitRate": acc.cache_hit_rate(),
                "costUsd": round_usd(acc.cost_usd),
                "priced": acc.priced_calls > 0,
            })
        })
        .collect();

    let mut project_rows: Vec<(String, String, String, BucketAcc)> = by_project
        .into_iter()
        .map(|(k, (name, path, acc))| (k, name, path, acc))
        .collect();
    project_rows.sort_by(|a, b| b.3.total_tokens().cmp(&a.3.total_tokens()));
    let by_project_json: Vec<Value> = project_rows
        .into_iter()
        .take(30)
        .map(|(key, name, path, acc)| {
            json!({
                "key": key,
                "name": name,
                "path": path,
                "totalTokens": acc.total_tokens(),
                "inputTokens": acc.input,
                "cacheReadTokens": acc.cache_read,
                "cacheWriteTokens": acc.cache_write,
                "outputTokens": acc.output,
                "calls": acc.calls,
                "cacheHitRate": acc.cache_hit_rate(),
                "costUsd": round_usd(acc.cost_usd),
                "priced": acc.priced_calls > 0,
            })
        })
        .collect();

    json!({
        "period": period,
        "sourceFilter": source_filter,
        "scanning": scanning,
        "progress": {
            "scanned": progress.scanned,
            "total": progress.total,
        },
        "updatedAt": updated_at,
        "fileCount": files.len(),
        "summary": {
            "totalTokens": summary.total_tokens(),
            "inputTokens": summary.input,
            "cacheReadTokens": summary.cache_read,
            "cacheWriteTokens": summary.cache_write,
            "outputTokens": summary.output,
            "reasoningTokens": summary.reasoning,
            "calls": summary.calls,
            "cacheHitRate": summary.cache_hit_rate(),
            "estimatedCostUsd": round_usd(summary.cost_usd),
            "pricedCalls": summary.priced_calls,
            "unpricedCalls": summary.unpriced_calls,
        },
        "series": series,
        "heatmap": heatmap,
        "bySource": by_source_json,
        "byModel": by_model_json,
        "byProject": by_project_json,
    })
}

fn load_disk_cache(path: &Path) -> DiskStatsCache {
    let Ok(bytes) = fs::read(path) else {
        return DiskStatsCache::default();
    };
    let Ok(disk) = serde_json::from_slice::<DiskStatsCache>(&bytes) else {
        return DiskStatsCache::default();
    };
    if disk.version != CACHE_VERSION {
        return DiskStatsCache::default();
    }
    disk
}

fn save_disk_cache(path: &Path, disk: &DiskStatsCache) {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let Ok(bytes) = serde_json::to_vec(disk) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_rfc3339_with_millis_offsets_and_rejects_malformed_utf8() {
        assert_eq!(
            parse_rfc3339_ms("2026-12-23T14:05:24.050Z"),
            Some(1798034724050)
        );
        assert_eq!(
            parse_rfc3339_ms("2026-12-23T22:05:24.050+08:00"),
            Some(1798034724050)
        );
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
        // 含非 ASCII 字节的畸形偏移不得 panic
        assert_eq!(parse_rfc3339_ms("2026-12-23T14:05:24+08:中0"), None);
        assert_eq!(parse_rfc3339_ms("2026-12-23T14:05:24+25:00"), None);
        assert_eq!(parse_rfc3339_ms("2026-12-23T14:05:24+08:00extra"), None);
        assert_eq!(parse_rfc3339_ms("invalid"), None);
    }

    #[test]
    fn civil_date_roundtrips_leap_years() {
        for (y, m, d) in [(1970, 1, 1), (2024, 2, 29), (2026, 12, 23), (2000, 3, 1)] {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d));
        }
    }

    #[test]
    fn codex_prefers_tur_and_deduplicates_without_double_counting_tc() {
        let dir = tempfile::tempdir().unwrap();
        let sessions_dir = dir.path().join("codex");
        fs::create_dir_all(&sessions_dir).unwrap();
        let file_path = sessions_dir.join("rollout-1.jsonl");
        let content = concat!(
            "{\"timestamp\":\"2026-12-23T10:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-1\",\"cwd\":\"D:\\\\work\\\\demo\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:01.000Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.2-sol\",\"cwd\":\"D:\\\\work\\\\demo\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:05.000Z\",\"type\":\"token_usage_record\",\"payload\":{\"response_id\":\"resp_1\",\"usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"cache_write_input_tokens\":100,\"output_tokens\":50,\"reasoning_output_tokens\":20,\"total_tokens\":1050}}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:05.003Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"cache_write_input_tokens\":100,\"output_tokens\":50,\"reasoning_output_tokens\":20,\"total_tokens\":1050},\"total_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"cache_write_input_tokens\":100,\"output_tokens\":50,\"reasoning_output_tokens\":20,\"total_tokens\":1050}}}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:05.010Z\",\"type\":\"token_usage_record\",\"payload\":{\"response_id\":\"resp_1\",\"usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"cache_write_input_tokens\":100,\"output_tokens\":50,\"reasoning_output_tokens\":20,\"total_tokens\":1050}}}\n"
        );
        fs::write(&file_path, content).unwrap();

        let store = TokenStatsStore::new(
            Some(dir.path().join("cache")),
            ScanRoots {
                codex_sessions: vec![sessions_dir],
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        store.scan_sync();

        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();
        let res = store.query_at("today", "all", 0, &HashMap::new(), now);
        assert_eq!(res["summary"]["calls"], 1);
        assert_eq!(res["summary"]["inputTokens"], 500);
        assert_eq!(res["summary"]["cacheReadTokens"], 400);
        assert_eq!(res["summary"]["cacheWriteTokens"], 100);
        assert_eq!(res["summary"]["outputTokens"], 50);
        assert_eq!(res["summary"]["reasoningTokens"], 20);
        assert_eq!(res["summary"]["totalTokens"], 1050);
        assert_eq!(res["byModel"][0]["model"], "gpt-6.2-sol");
        assert_eq!(res["byProject"][0]["name"], "demo");
    }

    #[test]
    fn codex_legacy_token_count_uses_monotonic_delta() {
        let dir = tempfile::tempdir().unwrap();
        let sessions_dir = dir.path().join("codex");
        fs::create_dir_all(&sessions_dir).unwrap();
        let file_path = sessions_dir.join("legacy.jsonl");
        let content = concat!(
            "{\"timestamp\":\"2026-12-23T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"s-old\",\"cwd\":\"/proj/a\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:01Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:01:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":500,\"cached_input_tokens\":100,\"output_tokens\":20},\"total_token_usage\":{\"input_tokens\":500,\"cached_input_tokens\":100,\"output_tokens\":20}}}}\n",
            "{\"timestamp\":\"2026-12-23T10:01:01Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":500,\"cached_input_tokens\":100,\"output_tokens\":20},\"total_token_usage\":{\"input_tokens\":500,\"cached_input_tokens\":100,\"output_tokens\":20}}}}\n",
            "{\"timestamp\":\"2026-12-23T10:02:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":800,\"cached_input_tokens\":500,\"output_tokens\":40},\"total_token_usage\":{\"input_tokens\":1300,\"cached_input_tokens\":600,\"output_tokens\":60}}}}\n"
        );
        fs::write(&file_path, content).unwrap();

        let store = TokenStatsStore::new(
            None,
            ScanRoots {
                codex_sessions: vec![sessions_dir],
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        store.scan_sync();

        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();
        let res = store.query_at("today", "codex", 0, &HashMap::new(), now);
        assert_eq!(res["summary"]["calls"], 2);
        assert_eq!(res["summary"]["inputTokens"], 700);
        assert_eq!(res["summary"]["cacheReadTokens"], 600);
        assert_eq!(res["summary"]["outputTokens"], 60);
        assert_eq!(res["summary"]["totalTokens"], 1360);
    }

    #[test]
    fn partial_eof_line_ending_with_nested_brace_is_not_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let sessions_dir = dir.path().join("codex");
        fs::create_dir_all(&sessions_dir).unwrap();
        let file_path = sessions_dir.join("partial.jsonl");

        // 末尾未换行且截断在子对象闭合符 `}`
        let part1 = concat!(
            "{\"timestamp\":\"2026-12-23T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"p1\",\"cwd\":\"/proj\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:01Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.2-sol\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:05Z\",\"type\":\"token_usage_record\",\"payload\":{\"response_id\":\"r1\",\"usage\":{\"input_tokens\":500,\"output_tokens\":20}"
        );
        fs::write(&file_path, part1).unwrap();

        let store = TokenStatsStore::new(
            None,
            ScanRoots {
                codex_sessions: vec![sessions_dir],
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        store.scan_sync();
        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();
        assert_eq!(store.query_at("today", "all", 0, &HashMap::new(), now)["summary"]["calls"], 0);

        // 补齐剩余半行，增量扫描必须能完整读到该事件
        let mut f = fs::OpenOptions::new().append(true).open(&file_path).unwrap();
        write!(f, "}}}}\n").unwrap();
        drop(f);

        store.scan_sync();
        let res = store.query_at("today", "all", 0, &HashMap::new(), now);
        assert_eq!(res["summary"]["calls"], 1);
        assert_eq!(res["summary"]["totalTokens"], 520);
    }

    #[test]
    fn full_rescan_on_tur_upgrade_resets_model_and_cwd_context() {
        let dir = tempfile::tempdir().unwrap();
        let sessions_dir = dir.path().join("codex");
        fs::create_dir_all(&sessions_dir).unwrap();
        let file_path = sessions_dir.join("upgrade.jsonl");

        let initial = concat!(
            "{\"timestamp\":\"2026-12-23T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"u1\",\"cwd\":\"/proj/one\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:01Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:01:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":200,\"output_tokens\":10},\"total_token_usage\":{\"input_tokens\":200,\"output_tokens\":10}}}}\n"
        );
        fs::write(&file_path, initial).unwrap();

        let store = TokenStatsStore::new(
            None,
            ScanRoots {
                codex_sessions: vec![sessions_dir],
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        store.scan_sync();

        // 追加新的 turn_context（切换模型）以及 token_usage_record
        let mut f = fs::OpenOptions::new().append(true).open(&file_path).unwrap();
        write!(
            f,
            concat!(
                "{{\"timestamp\":\"2026-12-23T10:02:00Z\",\"type\":\"turn_context\",\"payload\":{{\"model\":\"gpt-6.3-astra\",\"cwd\":\"/proj/two\"}}}}\n",
                "{{\"timestamp\":\"2026-12-23T10:02:05Z\",\"type\":\"token_usage_record\",\"payload\":{{\"response_id\":\"r2\",\"usage\":{{\"input_tokens\":300,\"output_tokens\":30}}}}}}\n"
            )
        )
        .unwrap();
        drop(f);

        store.scan_sync();
        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();
        let res = store.query_at("today", "all", 0, &HashMap::new(), now);
        // 触发重扫后仅保留 token_usage_record（1 条），不混算旧 token_count，且模型为 gpt-6.3-astra
        assert_eq!(res["summary"]["calls"], 1);
        assert_eq!(res["summary"]["totalTokens"], 330);
        assert_eq!(res["byModel"][0]["model"], "gpt-6.3-astra");
        assert_eq!(res["byProject"][0]["name"], "two");
    }

    #[test]
    fn parses_agy_cli_and_app_transcripts_and_incremental_append() {
        let dir = tempfile::tempdir().unwrap();
        let cli_logs = dir
            .path()
            .join("agy-cli")
            .join("conv-1")
            .join(".system_generated")
            .join("logs");
        let app_logs = dir
            .path()
            .join("agy-app")
            .join("conv-2")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&cli_logs).unwrap();
        fs::create_dir_all(&app_logs).unwrap();

        let cli_file = cli_logs.join("transcript_full.jsonl");
        let app_file = app_logs.join("transcript_full.jsonl");

        fs::write(
            &cli_file,
            "{\"step_index\":1,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-12-23T08:00:00Z\",\"model\":\"gemini-4-neon-high\",\"input_tokens\":2000,\"cache_read_tokens\":8000,\"output_tokens\":100}\n",
        )
        .unwrap();
        fs::write(
            &app_file,
            concat!(
                "{\"step_index\":0,\"source\":\"USER\",\"content\":\"hello\"}\n",
                "{\"step_index\":1,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-12-22T08:00:00Z\",\"model\":\"gemini-helium-medium\",\"input_tokens\":500,\"cache_read_tokens\":500,\"output_tokens\":50}\n"
            ),
        )
        .unwrap();

        let cache_dir = dir.path().join("cache");
        let roots = ScanRoots {
            codex_sessions: Vec::new(),
            agy_cli_brain: Some(dir.path().join("agy-cli")),
            agy_app_brain: Some(dir.path().join("agy-app")),
        };
        let store = TokenStatsStore::new(Some(cache_dir.clone()), roots.clone());
        store.scan_sync();

        let mut agy_cwds = HashMap::new();
        agy_cwds.insert("conv-1".into(), "D:\\dev_work\\creel".into());
        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();

        let res = store.query_at("7d", "all", 0, &agy_cwds, now);
        assert_eq!(res["summary"]["calls"], 2);
        assert_eq!(res["summary"]["totalTokens"], 11150);
        assert_eq!(res["bySource"].as_array().unwrap().len(), 2);
        assert_eq!(res["byProject"][0]["name"], "creel");

        let mut f = fs::OpenOptions::new().append(true).open(&cli_file).unwrap();
        writeln!(
            f,
            "{{\"step_index\":2,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-12-23T09:00:00Z\",\"model\":\"gemini-4-neon-high\",\"input_tokens\":300,\"cache_read_tokens\":9700,\"output_tokens\":80}}"
        )
        .unwrap();
        drop(f);

        let reloaded = TokenStatsStore::new(Some(cache_dir), roots);
        reloaded.scan_sync();
        let res2 = reloaded.query_at("today", "agy_cli", 0, &agy_cwds, now);
        assert_eq!(res2["summary"]["calls"], 2);
        assert_eq!(res2["summary"]["inputTokens"], 2300);
        assert_eq!(res2["summary"]["cacheReadTokens"], 17700);
        assert_eq!(res2["summary"]["outputTokens"], 180);
        assert!(res2["summary"]["estimatedCostUsd"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn pricing_matches_flash_lite_before_flash_and_marks_unknown() {
        let base = TokenEvent {
            ts: MIN_VALID_TS_MS + 1000,
            model: "gpt-6.2-sol".into(),
            cwd: String::new(),
            input: 1_000_000,
            cache_read: 0,
            cache_write: 0,
            output: 1_000_000,
            reasoning: 0,
        };
        assert!((estimate_event_cost_usd(&base).unwrap() - 15.75).abs() < 1e-6);

        let flash_lite = TokenEvent {
            model: "gemini-2.5-flash-lite".into(),
            ..base.clone()
        };
        // flash-lite: 0.10 + 0.40 = 0.50（不应被 gemini-2.5-flash 的 2.80 遮蔽）
        assert!((estimate_event_cost_usd(&flash_lite).unwrap() - 0.50).abs() < 1e-6);

        let unknown = TokenEvent {
            model: "custom-local-model".into(),
            ..base
        };
        assert!(estimate_event_cost_usd(&unknown).is_none());
    }

    #[test]
    fn timezone_offset_splits_today_and_normalizes_invalid_params() {
        let dir = tempfile::tempdir().unwrap();
        let cli_logs = dir
            .path()
            .join("agy-cli")
            .join("conv-tz")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&cli_logs).unwrap();
        // 2026-12-22T20:00:00Z = UTC+8 的 2026-12-23 04:00:00
        fs::write(
            cli_logs.join("transcript_full.jsonl"),
            "{\"step_index\":1,\"source\":\"MODEL\",\"created_at\":\"2026-12-22T20:00:00Z\",\"model\":\"gemini-helium-low\",\"input_tokens\":100,\"output_tokens\":20}\n",
        )
        .unwrap();

        let store = TokenStatsStore::new(
            None,
            ScanRoots {
                codex_sessions: Vec::new(),
                agy_cli_brain: Some(dir.path().join("agy-cli")),
                agy_app_brain: None,
            },
        );
        store.scan_sync();

        let ref_now = parse_rfc3339_ms("2026-12-23T02:00:00Z").unwrap(); // UTC+8 为 12-23 10:00
        let utc_today = store.query_at("today", "agy", 0, &HashMap::new(), ref_now);
        assert_eq!(utc_today["summary"]["calls"], 0);

        let cn_today = store.query_at("today", "agy", 480, &HashMap::new(), ref_now);
        assert_eq!(cn_today["summary"]["calls"], 1);
        assert_eq!(cn_today["series"][4]["totalTokens"], 120);

        let normalized = store.query_at("bad-period", "bad-source", 0, &HashMap::new(), ref_now);
        assert_eq!(normalized["period"], "all");
        assert_eq!(normalized["sourceFilter"], "all");
    }

    #[test]
    fn scanning_flag_is_false_when_final_progress_callback_fires() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStatsStore::new(
            Some(dir.path().join("cache")),
            ScanRoots {
                codex_sessions: Vec::new(),
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let store_check = store.clone();
        assert!(store.trigger_background_scan(move |scanning, _progress, _has_new| {
            if !scanning {
                let _ = tx.send(store_check.is_scanning());
            }
        }));
        let still_scanning = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(!still_scanning);
    }

    #[test]
    fn codex_event_msg_thread_settings_applied_updates_model_and_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let sessions_dir = dir.path().join("codex");
        fs::create_dir_all(&sessions_dir).unwrap();
        let file_path = sessions_dir.join("settings.jsonl");
        let content = concat!(
            "{\"timestamp\":\"2026-12-23T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"s-cfg\",\"cwd\":\"/proj/old\"}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:01Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"item_completed\",\"item\":{\"text\":\"ignore\"}}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:02Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"thread_settings_applied\",\"thread_settings\":{\"cwd\":\"/proj/new\",\"model\":\"gpt-6.3-astra\"}}}\n",
            "{\"timestamp\":\"2026-12-23T10:00:05Z\",\"type\":\"token_usage_record\",\"payload\":{\"response_id\":\"rs1\",\"usage\":{\"input_tokens\":400,\"output_tokens\":20}}}\n"
        );
        fs::write(&file_path, content).unwrap();

        let store = TokenStatsStore::new(
            None,
            ScanRoots {
                codex_sessions: vec![sessions_dir],
                agy_cli_brain: None,
                agy_app_brain: None,
            },
        );
        store.scan_sync();

        let now = parse_rfc3339_ms("2026-12-23T12:00:00Z").unwrap();
        let res = store.query_at("today", "codex", 0, &HashMap::new(), now);
        assert_eq!(res["summary"]["calls"], 1);
        assert_eq!(res["summary"]["totalTokens"], 420);
        assert_eq!(res["byModel"][0]["model"], "gpt-6.3-astra");
        assert_eq!(res["byProject"][0]["name"], "new");
    }
}
