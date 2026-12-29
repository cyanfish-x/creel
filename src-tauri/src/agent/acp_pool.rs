use super::{acp_runtime, approval, write, Result, AGY_CLI_DIR};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex as StdMutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout},
    time::timeout,
};

const MAX_IDLE_PER_KEY: usize = 2;
const IDLE_TTL: Duration = Duration::from_secs(5 * 60);
const REAP_INTERVAL: Duration = Duration::from_secs(60);
const INIT_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AgyPoolKey {
    pub app_data_dir: String,
    pub skip_permissions: bool,
    pub manual_path: Option<String>,
    pub proxy: Option<String>,
}

impl AgyPoolKey {
    pub(crate) fn for_agy(
        app_data_dir: Option<&str>,
        skip_permissions: bool,
        manual_path: Option<&str>,
    ) -> Self {
        Self {
            app_data_dir: app_data_dir
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(AGY_CLI_DIR)
                .to_owned(),
            skip_permissions,
            manual_path: manual_path
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            proxy: crate::config::current_effective_proxy(),
        }
    }
}

pub(crate) struct AcpWorker {
    pub(crate) key: AgyPoolKey,
    child: Child,
    pub(crate) input: ChildStdin,
    pub(crate) lines: Lines<BufReader<ChildStdout>>,
    next_req_id: u64,
    pub(crate) init_result: Value,
    last_used: Instant,
}

impl AcpWorker {
    pub(crate) fn next_id(&mut self) -> u64 {
        let id = self.next_req_id;
        self.next_req_id += 1;
        id
    }

    pub(crate) fn advance_id_to(&mut self, next: u64) {
        if next > self.next_req_id {
            self.next_req_id = next;
        }
    }

    pub(crate) fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(crate) fn kill_now(&mut self) {
        let _ = self.child.start_kill();
    }

    /// 结束当前会话以便把热进程放回空闲池；返回 false 表示管道异常或超时，调用方应丢弃该进程。
    pub(crate) async fn close_session(&mut self, session_id: &str) -> bool {
        if session_id.is_empty() {
            return true;
        }
        let req_id = self.next_id();
        let req = json!({
            "id": req_id,
            "method": "session/close",
            "params": { "sessionId": session_id }
        });
        let closing = async {
            write(&mut self.input, req).await?;
            while let Some(line) = self.lines.next_line().await.map_err(|e| e.to_string())? {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    return Err("invalid json".to_owned());
                };
                if msg.get("method").is_some() {
                    if msg.get("id").is_some() {
                        write(&mut self.input, approval::deny(&msg)).await?;
                    }
                    continue;
                }
                if msg["id"] == req_id {
                    return Ok::<(), String>(());
                }
            }
            Err("eof".to_owned())
        };
        timeout(CLOSE_TIMEOUT, closing)
            .await
            .is_ok_and(|res| res.is_ok())
    }
}

impl Drop for AcpWorker {
    fn drop(&mut self) {
        self.kill_now();
    }
}

fn worker_spawn_dir(fallback_cwd: &Path) -> PathBuf {
    let temp = std::env::temp_dir();
    if temp.is_dir() {
        return temp;
    }
    fallback_cwd.to_path_buf()
}

async fn initialize_worker(
    key: AgyPoolKey,
    mut child: Child,
) -> Result<AcpWorker> {
    let mut input = child.stdin.take().ok_or("Missing ACP stdin")?;
    let stdout = child.stdout.take().ok_or("Missing ACP stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let init_res = timeout(INIT_TIMEOUT, async {
        write(&mut input, acp_runtime::initialize()).await?;
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            let msg: Value =
                serde_json::from_str(&line).map_err(|_| "CLI returned invalid JSON")?;
            if msg.get("method").is_some() {
                if msg.get("id").is_some() {
                    write(&mut input, approval::deny(&msg)).await?;
                }
                continue;
            }
            if msg["id"] == 1 {
                if let Some(result) = msg.get("result") {
                    return Ok(result.clone());
                }
                return Err(msg["error"]["message"]
                    .as_str()
                    .unwrap_or("ACP initialize failed")
                    .to_owned());
            }
        }
        Err("[CREEL_ERR:CLI_DISCONNECTED:agy] agy disconnected. Check your CLI version and sign-in status.".to_owned())
    })
    .await
    .map_err(|_| "[CREEL_ERR:CLI_TIMEOUT] Connection timed out. Check your CLI sign-in status.".to_owned())?;

    match init_res {
        Ok(init_result) => Ok(AcpWorker {
            key,
            child,
            input,
            lines,
            next_req_id: 2,
            init_result,
            last_used: Instant::now(),
        }),
        Err(err) => {
            let _ = child.start_kill();
            Err(err)
        }
    }
}

struct AgyPool {
    idle: StdMutex<HashMap<AgyPoolKey, Vec<AcpWorker>>>,
    reaper_started: AtomicBool,
}

impl AgyPool {
    fn new() -> Self {
        Self {
            idle: StdMutex::new(HashMap::new()),
            reaper_started: AtomicBool::new(false),
        }
    }

    fn ensure_reaper(&self) {
        if self.reaper_started.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut interval = tokio::time::interval(REAP_INTERVAL);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    pool().sweep_expired();
                }
            });
        } else {
            self.reaper_started.store(false, Ordering::Release);
        }
    }

    fn sweep_expired(&self) {
        let now = Instant::now();
        let current_proxy = crate::config::current_effective_proxy();
        let mut stale = Vec::new();
        {
            let mut map = self.idle.lock().unwrap();
            map.retain(|key, workers| {
                let proxy_ok = key.proxy == current_proxy;
                let mut kept = Vec::with_capacity(workers.len());
                for mut w in workers.drain(..) {
                    if proxy_ok
                        && now.saturating_duration_since(w.last_used) < IDLE_TTL
                        && w.is_alive()
                    {
                        kept.push(w);
                    } else {
                        stale.push(w);
                    }
                }
                *workers = kept;
                !workers.is_empty()
            });
        }
        drop(stale);
    }

    fn pop_idle(&self, key: &AgyPoolKey) -> Option<AcpWorker> {
        self.sweep_expired();
        let mut map = self.idle.lock().unwrap();
        let list = map.get_mut(key)?;
        while let Some(mut worker) = list.pop() {
            if worker.is_alive() {
                if list.is_empty() {
                    map.remove(key);
                }
                return Some(worker);
            }
        }
        map.remove(key);
        None
    }

    fn push_idle(&self, mut worker: AcpWorker) {
        if !worker.is_alive() {
            return;
        }
        if worker.key.proxy != crate::config::current_effective_proxy() {
            return;
        }
        worker.last_used = Instant::now();
        let mut evicted = None;
        {
            let mut map = self.idle.lock().unwrap();
            let list = map.entry(worker.key.clone()).or_default();
            list.push(worker);
            if list.len() > MAX_IDLE_PER_KEY {
                evicted = Some(list.remove(0));
            }
        }
        drop(evicted);
    }

    fn clear_all(&self) {
        let drained: Vec<AcpWorker> = {
            let mut map = self.idle.lock().unwrap();
            map.drain().flat_map(|(_, v)| v).collect()
        };
        for mut w in drained {
            w.kill_now();
        }
    }
}

fn pool() -> &'static AgyPool {
    static POOL: OnceLock<AgyPool> = OnceLock::new();
    POOL.get_or_init(AgyPool::new)
}

/// 从复用池获取一个已初始化的 Agy ACP 进程；返回 `(worker, from_pool)`。
pub(crate) async fn acquire_agy(
    cwd: &Path,
    app_data_dir: Option<&str>,
    skip_permissions: bool,
    manual_path: Option<&str>,
) -> Result<(AcpWorker, bool)> {
    let key = AgyPoolKey::for_agy(app_data_dir, skip_permissions, manual_path);
    if let Some(worker) = pool().pop_idle(&key) {
        return Ok((worker, true));
    }
    let worker = acquire_fresh_agy(cwd, key).await?;
    Ok((worker, false))
}

/// 强制启动并初始化一个全新的 Agy ACP 进程（用于冷启动异常自愈重试）。
pub(crate) async fn acquire_fresh_agy(cwd: &Path, key: AgyPoolKey) -> Result<AcpWorker> {
    pool().ensure_reaper();
    let spawn_dir = worker_spawn_dir(cwd);
    let child = acp_runtime::spawn_cli(
        "agy",
        &spawn_dir,
        Some(&key.app_data_dir),
        key.skip_permissions,
        key.manual_path.as_deref(),
    )?;
    initialize_worker(key, child).await
}

/// 将健康进程归还到空闲复用池；异常或已退出的进程直接销毁。
pub(crate) fn release_agy(worker: AcpWorker) {
    pool().push_idle(worker);
}

/// 立即销毁全部空闲复用进程（应用退出、切换代理或修改 CLI 路径时调用）。
pub(crate) fn clear_all() {
    pool().clear_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_key_normalizes_default_dir_and_manual_path() {
        let a = AgyPoolKey::for_agy(None, false, None);
        let b = AgyPoolKey::for_agy(Some(" antigravity-cli "), false, Some("   "));
        assert_eq!(a, b);
        assert_eq!(a.app_data_dir, AGY_CLI_DIR);
        assert_eq!(a.manual_path, None);

        let desktop = AgyPoolKey::for_agy(Some("antigravity"), false, None);
        assert_ne!(a, desktop);

        let turbo = AgyPoolKey::for_agy(None, true, None);
        assert_ne!(a, turbo);
    }

    #[test]
    fn worker_spawn_dir_prefers_neutral_temp_dir() {
        let dir = worker_spawn_dir(Path::new("nonexistent-project-dir"));
        assert!(dir.is_dir());
    }

    #[tokio::test]
    #[ignore = "spawns local agy acp (read-only, no prompt)"]
    async fn live_agy_pool_reuses_worker_and_cleans_up() {
        clear_all();
        let cwd = std::env::current_dir().unwrap();
        let t0 = Instant::now();
        let first = super::super::models::catalog_agy(&cwd, None, None)
            .await
            .expect("first catalog_agy");
        let first_ms = t0.elapsed().as_millis();
        assert!(
            first["models"]
                .as_array()
                .is_some_and(|m| !m.is_empty()),
            "expected non-empty models"
        );

        let t1 = Instant::now();
        let second = super::super::models::catalog_agy(&cwd, None, None)
            .await
            .expect("second catalog_agy (reused)");
        let second_ms = t1.elapsed().as_millis();
        assert_eq!(
            first["models"].as_array().map(Vec::len),
            second["models"].as_array().map(Vec::len)
        );
        eprintln!("live_agy_pool_reuses_worker: first={first_ms}ms second={second_ms}ms");
        assert!(
            second_ms < 2500,
            "expected reused worker to finish quickly, got {second_ms}ms (first={first_ms}ms)"
        );

        let idle_before = pool().idle.lock().unwrap().values().map(Vec::len).sum::<usize>();
        assert!(idle_before >= 1, "worker should be pooled after clean call");
        clear_all();
        let idle_after = pool().idle.lock().unwrap().values().map(Vec::len).sum::<usize>();
        assert_eq!(idle_after, 0, "clear_all must drain and kill idle workers");
    }
}
