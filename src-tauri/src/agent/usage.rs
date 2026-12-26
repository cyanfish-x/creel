use super::{codex_runtime, executable, write, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::Mutex as AsyncMutex,
    time::timeout,
};

const FRESH_TTL_MS: i64 = 60_000;
const CACHE_FILE: &str = "usage-cache.json";
const CACHE_VERSION: u32 = 2;
const MAX_CONTEXT_ENTRIES: usize = 200;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default, Serialize, Deserialize)]
struct UsageDisk {
    version: u32,
    usage: HashMap<String, (i64, Value)>,
    contexts: HashMap<String, Value>,
}

#[derive(Default)]
struct UsageState {
    entries: HashMap<String, (i64, Value)>,
    contexts: HashMap<String, Value>,
    refreshing: HashMap<String, bool>,
}

#[derive(Clone, Default)]
pub struct UsageCache {
    path: Option<PathBuf>,
    state: Arc<StdMutex<UsageState>>,
    locks: Arc<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
}

impl UsageCache {
    pub fn with_dir(dir: PathBuf) -> Self {
        let path = dir.join(CACHE_FILE);
        let mut state = UsageState::default();
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(disk) = serde_json::from_slice::<UsageDisk>(&bytes) {
                if disk.version == CACHE_VERSION {
                    state.entries = disk.usage;
                    state.contexts = disk.contexts;
                }
            }
        }
        Self {
            path: Some(path),
            state: Arc::new(StdMutex::new(state)),
            locks: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    fn snapshot_bytes(&self, state: &UsageState) -> Option<Vec<u8>> {
        self.path.as_ref()?;
        let disk = UsageDisk {
            version: CACHE_VERSION,
            usage: state.entries.clone(),
            contexts: state.contexts.clone(),
        };
        serde_json::to_vec(&disk).ok()
    }

    fn write_bytes(&self, bytes: Vec<u8>) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, &bytes).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }

    pub fn lock(&self, agent: &str) -> Arc<AsyncMutex<()>> {
        self.locks
            .lock()
            .unwrap()
            .entry(agent.to_owned())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    /// 返回 `(snapshot, is_fresh)`，便于 SWR 策略立刻回传旧缓存并在后台静默刷新。
    pub fn cached_any(&self, agent: &str) -> Option<(Value, bool)> {
        let now = now_ms();
        let guard = self.state.lock().unwrap();
        let (ts, value) = guard.entries.get(agent)?;
        let fresh = now.saturating_sub(*ts) < FRESH_TTL_MS;
        Some((value.clone(), fresh))
    }

    pub fn cached(&self, agent: &str) -> Option<Value> {
        let (value, fresh) = self.cached_any(agent)?;
        fresh.then_some(value)
    }

    pub fn begin_refresh(&self, agent: &str) -> bool {
        let mut guard = self.state.lock().unwrap();
        if guard.refreshing.get(agent).copied().unwrap_or(false) {
            return false;
        }
        guard.refreshing.insert(agent.to_owned(), true);
        true
    }

    pub fn end_refresh(&self, agent: &str) {
        self.state.lock().unwrap().refreshing.remove(agent);
    }

    pub fn store(&self, agent: &str, value: Value) {
        let bytes = {
            let mut guard = self.state.lock().unwrap();
            guard.entries.insert(agent.to_owned(), (now_ms(), value));
            self.snapshot_bytes(&guard)
        };
        if let Some(bytes) = bytes {
            self.write_bytes(bytes);
        }
    }

    pub fn store_context(&self, agent: &str, native_id: &str, ctx: Value) {
        let key = format!("{agent}:{native_id}");
        let incoming_used = ctx["usedTokens"].as_i64().unwrap_or(0);
        let bytes = {
            let mut guard = self.state.lock().unwrap();
            if incoming_used == 0
                && guard
                    .contexts
                    .get(&key)
                    .and_then(|v| v["usedTokens"].as_i64())
                    .is_some_and(|prev| prev > 0)
            {
                return;
            }
            guard.contexts.insert(key, ctx);
            if guard.contexts.len() > MAX_CONTEXT_ENTRIES {
                let mut keys: Vec<(String, i64)> = guard
                    .contexts
                    .iter()
                    .map(|(k, v)| (k.clone(), v["updatedAt"].as_i64().unwrap_or(0)))
                    .collect();
                keys.sort_by_key(|(_, ts)| *ts);
                let remove_count = guard.contexts.len() - MAX_CONTEXT_ENTRIES;
                for (k, _) in keys.into_iter().take(remove_count) {
                    guard.contexts.remove(&k);
                }
            }
            self.snapshot_bytes(&guard)
        };
        if let Some(bytes) = bytes {
            self.write_bytes(bytes);
        }
    }

    pub fn clear_agent(&self, agent: &str) {
        let prefix = format!("{agent}:");
        let bytes = {
            let mut guard = self.state.lock().unwrap();
            let removed_entry = guard.entries.remove(agent).is_some();
            let before_ctx = guard.contexts.len();
            guard.contexts.retain(|k, _| !k.starts_with(&prefix));
            if removed_entry || guard.contexts.len() != before_ctx {
                self.snapshot_bytes(&guard)
            } else {
                None
            }
        };
        if let Some(bytes) = bytes {
            self.write_bytes(bytes);
        }
    }

    pub fn get_context(&self, agent: &str, native_id: &str) -> Option<Value> {
        let key = format!("{agent}:{native_id}");
        self.state.lock().unwrap().contexts.get(&key).cloned()
    }
}

/// 将 RFC 3339 时间字符串（如 `2026-12-28T03:40:10Z`）转为 Unix 秒级时间戳。
pub fn parse_rfc3339_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b' ') {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let minute: i64 = s[14..16].parse().ok()?;
    let second: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // 跳过可选小数秒
    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot.bytes().take_while(|b| b.is_ascii_digit()).count();
        rest = &after_dot[digits..];
    }
    let offset_secs: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else if (rest.starts_with('+') || rest.starts_with('-')) && rest.len() >= 6 && rest.as_bytes()[3] == b':' {
        let sign = if rest.starts_with('+') { 1 } else { -1 };
        let oh: i64 = rest[1..3].parse().ok()?;
        let om: i64 = rest[4..6].parse().ok()?;
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second - offset_secs)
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

fn window_meta(mins: Option<i64>, fallback_id: &str) -> (String, String) {
    match mins {
        Some(300) => ("5h".into(), "5h limit".into()),
        Some(10080) => ("weekly".into(), "Weekly limit".into()),
        Some(m) if m > 0 && m % 1440 == 0 => {
            let d = m / 1440;
            (format!("{d}d"), format!("{d}d limit"))
        }
        Some(m) if m > 0 && m % 60 == 0 => {
            let h = m / 60;
            (format!("{h}h"), format!("{h}h limit"))
        }
        Some(m) if m > 0 => (format!("{m}m"), format!("{m}m limit")),
        _ => (fallback_id.into(), fallback_id.into()),
    }
}

fn parse_codex_bucket(id: &str, v: &Value) -> Option<Value> {
    let used = v["usedPercent"].as_i64()?;
    let remaining = (100 - used).clamp(0, 100);
    let (window, label) = window_meta(v["windowDurationMins"].as_i64(), id);
    let mut bucket = json!({
        "id": id,
        "window": window,
        "label": label,
        "remainingPercent": remaining,
    });
    if let Some(ts) = v["resetsAt"].as_i64() {
        bucket["resetsAt"] = json!(ts);
    }
    Some(bucket)
}

fn parse_codex_snapshot(limit_id: &str, snap: &Value) -> Option<Value> {
    let mut buckets = Vec::new();
    for (key, suffix) in [("primary", "primary"), ("secondary", "secondary")] {
        if let Some(b) = parse_codex_bucket(&format!("{limit_id}-{suffix}"), &snap[key]) {
            buckets.push(b);
        }
    }
    if buckets.is_empty() {
        return None;
    }
    let name = snap["limitName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if limit_id == "codex" {
                "Codex".into()
            } else {
                limit_id.to_owned()
            }
        });
    Some(json!({ "name": name, "buckets": buckets }))
}

pub fn parse_codex_rate_limits(raw: &Value, fetched_at: i64) -> Value {
    let mut groups = Vec::new();
    if let Some(map) = raw["rateLimitsByLimitId"].as_object() {
        for (id, snap) in map {
            if let Some(g) = parse_codex_snapshot(id, snap) {
                groups.push(g);
            }
        }
    }
    if groups.is_empty() && raw["rateLimits"].is_object() {
        let id = raw["rateLimits"]["limitId"]
            .as_str()
            .unwrap_or("codex");
        if let Some(g) = parse_codex_snapshot(id, &raw["rateLimits"]) {
            groups.push(g);
        }
    }
    let mut out = json!({
        "agent": "codex",
        "fetchedAt": fetched_at,
        "groups": groups,
    });
    if let Some(plan) = raw["rateLimits"]["planType"].as_str() {
        out["planType"] = json!(plan);
    }
    out
}

pub fn parse_agy_usage(raw: &Value, fetched_at: i64) -> Result<Value> {
    let groups_raw = raw["command"]["data"]["groups"]
        .as_array()
        .ok_or("Antigravity usage response missing groups data")?;
    let mut groups = Vec::new();
    for g in groups_raw {
        let Some(name) = g["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut buckets = Vec::new();
        for b in g["buckets"].as_array().into_iter().flatten() {
            let Some(frac) = b["remaining_fraction"].as_f64() else {
                continue;
            };
            let remaining = (frac * 100.0).round().clamp(0.0, 100.0) as i64;
            let window = b["window"].as_str().unwrap_or_default();
            let id = b["id"].as_str().unwrap_or(window);
            let label = match window {
                "weekly" => "Weekly limit".to_owned(),
                "5h" => "5h limit".to_owned(),
                _ => b["name"].as_str().unwrap_or(window).to_owned(),
            };
            let mut bucket = json!({
                "id": id,
                "window": window,
                "label": label,
                "remainingPercent": remaining,
            });
            if let Some(ts) = b["reset_time"].as_str().and_then(parse_rfc3339_secs) {
                bucket["resetsAt"] = json!(ts);
            }
            if let Some(desc) = b["description"].as_str().filter(|s| !s.is_empty()) {
                bucket["description"] = json!(desc);
            }
            buckets.push(bucket);
        }
        if !buckets.is_empty() {
            groups.push(json!({ "name": name, "buckets": buckets }));
        }
    }
    Ok(json!({
        "agent": "agy",
        "fetchedAt": fetched_at,
        "groups": groups,
    }))
}

pub fn parse_codex_context_usage(msg: &Value, updated_at: i64) -> Option<Value> {
    let tu = &msg["params"]["tokenUsage"];
    let last = if tu["last"].is_object() {
        &tu["last"]
    } else if tu["total"].is_object() {
        &tu["total"]
    } else {
        return None;
    };
    let used = last["totalTokens"].as_i64()?;
    let mut out = json!({
        "usedTokens": used,
        "updatedAt": updated_at,
    });
    if let Some(window) = tu["modelContextWindow"].as_i64() {
        if window > 0 {
            out["windowTokens"] = json!(window);
        }
    }
    let mut breakdown = serde_json::Map::new();
    for (src, dst) in [
        ("inputTokens", "input"),
        ("cachedInputTokens", "cachedInput"),
        ("cacheWriteInputTokens", "cacheWrite"),
        ("outputTokens", "output"),
        ("reasoningOutputTokens", "reasoning"),
    ] {
        if let Some(n) = last[src].as_i64() {
            breakdown.insert(dst.into(), json!(n));
        }
    }
    if !breakdown.is_empty() {
        out["breakdown"] = Value::Object(breakdown);
    }
    Some(out)
}

pub fn parse_agy_context_usage(update: &Value, updated_at: i64) -> Option<Value> {
    let used = update["used"].as_i64()?;
    let creel_tu = &update["_meta"]["creel"]["turnUsage"];
    let tu = if creel_tu.is_object() {
        creel_tu
    } else {
        &update["_meta"]["antigravity"]["turnUsage"]
    };
    // Agy 每轮开始会先下发 `used: 0` 且无 `turnUsage` 的占位事件，忽略以免覆盖已有记录。
    if used == 0 && !tu.is_object() {
        return None;
    }
    let mut out = json!({
        "usedTokens": used,
        "updatedAt": updated_at,
    });
    if let Some(window) = update["size"].as_i64() {
        if window > 0 {
            out["windowTokens"] = json!(window);
        }
    }
    if tu.is_object() {
        let mut breakdown = serde_json::Map::new();
        for (keys, dst) in [
            (&["inputTokens"][..], "input"),
            (&["cachedInputTokens", "cachedReadTokens"][..], "cachedInput"),
            (&["cacheWriteTokens", "cachedWriteTokens"][..], "cacheWrite"),
            (&["outputTokens"][..], "output"),
            (&["reasoningTokens", "thoughtTokens"][..], "reasoning"),
        ] {
            if let Some(n) = keys.iter().find_map(|k| tu[*k].as_i64()) {
                breakdown.insert(dst.into(), json!(n));
            }
        }
        if !breakdown.is_empty() {
            out["breakdown"] = Value::Object(breakdown);
        }
    }
    Some(out)
}

pub async fn fetch(agent: &str, cwd: &Path, manual_path: Option<&str>) -> Result<Value> {
    let adapter = crate::adapters::registry()
        .get(agent)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    adapter.fetch_usage(cwd, manual_path).await
}

pub(crate) async fn fetch_agy(manual_path: Option<&str>) -> Result<Value> {
    let mut cmd = Command::new(executable("agy", manual_path)?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    crate::config::apply_proxy_env(
        &mut cmd,
        crate::config::current_effective_proxy().as_deref(),
    );
    let output = timeout(
        Duration::from_secs(15),
        cmd.args(["usage", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Timed out reading Antigravity usage")?
    .map_err(|e| format!("Failed to start agy usage: {e}"))?;
    if !output.status.success() {
        return Err("Failed to read Antigravity usage. Check your sign-in status.".into());
    }
    let raw: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Antigravity usage returned invalid JSON")?;
    parse_agy_usage(&raw, now_ms())
}

pub(crate) async fn fetch_codex(cwd: &Path, manual_path: Option<&str>) -> Result<Value> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let outcome = timeout(Duration::from_secs(15), async {
        write(&mut input, codex_runtime::initialize()).await?;
        loop {
            let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? else {
                break Err("CLI disconnected while reading Codex usage".into());
            };
            let msg: Value = serde_json::from_str(&line).map_err(|_| "Codex returned invalid JSON")?;
            if let Some(e) = msg["error"]["message"].as_str() {
                break Err(e.to_owned());
            }
            match msg["id"].as_u64() {
                Some(1) => {
                    write(&mut input, json!({"method":"initialized"})).await?;
                    write(
                        &mut input,
                        json!({"id":2,"method":"account/rateLimits/read"}),
                    )
                    .await?;
                }
                Some(2) => {
                    break Ok(parse_codex_rate_limits(&msg["result"], now_ms()));
                }
                _ => {}
            }
        }
    })
    .await;
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    outcome.map_err(|_| "读取 Codex 用量超时".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_timestamps() {
        assert_eq!(parse_rfc3339_secs("2026-12-28T03:40:10Z"), Some(1798429210));
        assert_eq!(parse_rfc3339_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_secs("2026-12-22T18:13:20.500Z"), Some(1797963200));
        assert_eq!(parse_rfc3339_secs(""), None);
    }

    #[test]
    fn parses_codex_rate_limits_snapshot() {
        let raw = json!({
            "rateLimits": {
                "limitId": "codex",
                "limitName": null,
                "primary": { "usedPercent": 3, "windowDurationMins": 300, "resetsAt": 1797963255 },
                "secondary": { "usedPercent": 115, "windowDurationMins": 10080, "resetsAt": 1798331768 },
                "planType": "plus"
            },
            "rateLimitsByLimitId": {
                "codex": {
                    "limitId": "codex",
                    "limitName": null,
                    "primary": { "usedPercent": 3, "windowDurationMins": 300, "resetsAt": 1797963255 },
                    "secondary": { "usedPercent": 115, "windowDurationMins": 10080, "resetsAt": 1798331768 },
                    "planType": "plus"
                }
            }
        });
        let out = parse_codex_rate_limits(&raw, 1000);
        assert_eq!(out["agent"], "codex");
        assert_eq!(out["planType"], "plus");
        assert_eq!(out["groups"][0]["name"], "Codex");
        assert_eq!(out["groups"][0]["buckets"][0]["window"], "5h");
        assert_eq!(out["groups"][0]["buckets"][0]["remainingPercent"], 97);
        assert_eq!(out["groups"][0]["buckets"][1]["window"], "weekly");
        assert_eq!(out["groups"][0]["buckets"][1]["remainingPercent"], 0);
    }

    #[test]
    fn parses_agy_usage_with_missing_reset_time() {
        let raw = json!({
            "command": {
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.6595,
                                    "reset_time": "2026-12-28T03:40:10Z",
                                    "description": "5 days, 13 hours"
                                },
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.7528,
                                    "reset_time": "2026-12-22T18:13:20Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 1
                                }
                            ]
                        }
                    ]
                }
            }
        });
        let out = parse_agy_usage(&raw, 2000).unwrap();
        assert_eq!(out["agent"], "agy");
        assert_eq!(out["groups"].as_array().unwrap().len(), 2);
        assert_eq!(out["groups"][0]["buckets"][0]["remainingPercent"], 66);
        assert_eq!(out["groups"][0]["buckets"][0]["resetsAt"], 1798429210);
        assert_eq!(out["groups"][1]["buckets"][0]["remainingPercent"], 100);
        assert!(out["groups"][1]["buckets"][0].get("resetsAt").is_none());
    }

    #[test]
    fn parses_context_usage_for_both_agents() {
        let codex = json!({
            "method": "thread/tokenUsage/updated",
            "params": {
                "tokenUsage": {
                    "last": { "totalTokens": 21994, "inputTokens": 21989, "cachedInputTokens": 0, "cacheWriteInputTokens": 0, "outputTokens": 5, "reasoningOutputTokens": 0 },
                    "total": { "totalTokens": 99999, "inputTokens": 99990, "cachedInputTokens": 0, "cacheWriteInputTokens": 0, "outputTokens": 9, "reasoningOutputTokens": 0 },
                    "modelContextWindow": 258400
                }
            }
        });
        let c = parse_codex_context_usage(&codex, 5).unwrap();
        assert_eq!(c["usedTokens"], 21994);
        assert_eq!(c["windowTokens"], 258400);
        assert_eq!(c["breakdown"]["input"], 21989);
        assert_eq!(c["breakdown"]["output"], 5);

        let agy = json!({
            "sessionUpdate": "usage_update",
            "used": 16692,
            "size": 1048576,
            "_meta": {
                "antigravity": {
                    "turnUsage": {
                        "inputTokens": 16670,
                        "outputTokens": 22,
                        "cachedReadTokens": 0,
                        "cachedWriteTokens": 0,
                        "thoughtTokens": 20,
                        "totalTokens": 16692
                    }
                }
            }
        });
        let a = parse_agy_context_usage(&agy, 6).unwrap();
        assert_eq!(a["usedTokens"], 16692);
        assert_eq!(a["windowTokens"], 1048576);
        assert_eq!(a["breakdown"]["reasoning"], 20);
    }

    #[test]
    fn persists_usage_and_context_cache_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        let cache = UsageCache::with_dir(dir.path().to_path_buf());
        let snap = json!({ "agent": "agy", "fetchedAt": 1, "groups": [] });
        let ctx = json!({ "usedTokens": 1234, "windowTokens": 10000, "updatedAt": 2 });
        cache.store("agy", snap.clone());
        cache.store_context("agy", "s1", ctx.clone());

        let reloaded = UsageCache::with_dir(dir.path().to_path_buf());
        assert_eq!(reloaded.cached("agy"), Some(snap));
        assert_eq!(reloaded.get_context("agy", "s1"), Some(ctx));
    }

    #[test]
    fn ignores_zero_placeholder_context_updates() {
        let placeholder = json!({
            "sessionUpdate": "usage_update",
            "used": 0,
            "size": 1048576
        });
        assert!(parse_agy_context_usage(&placeholder, 1).is_none());

        let cache = UsageCache::default();
        let real = json!({ "usedTokens": 16692, "windowTokens": 1048576, "updatedAt": 10 });
        let zero = json!({ "usedTokens": 0, "windowTokens": 1048576, "updatedAt": 20 });
        cache.store_context("agy", "s1", real.clone());
        cache.store_context("agy", "s1", zero);
        assert_eq!(cache.get_context("agy", "s1"), Some(real));
    }

    #[test]
    fn parses_creel_meta_turn_usage_extension() {
        let update = json!({
            "sessionUpdate": "usage_update",
            "used": 16420,
            "size": 200000,
            "_meta": {
                "creel": {
                    "turnUsage": {
                        "inputTokens": 12000,
                        "cachedInputTokens": 3800,
                        "outputTokens": 620,
                        "reasoningTokens": 240
                    }
                }
            }
        });
        let parsed = parse_agy_context_usage(&update, 42).unwrap();
        assert_eq!(parsed["usedTokens"], 16420);
        assert_eq!(parsed["windowTokens"], 200000);
        assert_eq!(parsed["breakdown"]["input"], 12000);
        assert_eq!(parsed["breakdown"]["cachedInput"], 3800);
        assert_eq!(parsed["breakdown"]["output"], 620);
        assert_eq!(parsed["breakdown"]["reasoning"], 240);
    }
}
