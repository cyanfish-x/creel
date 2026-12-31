use super::{acp_runtime, approval, write, Result, AGY_CLI_DIR};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Mutex as StdMutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout},
    task::AbortHandle,
    time::timeout,
};

const MAX_IDLE_PER_KEY: usize = 1;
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
    generation: u64,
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

/// 统一只读/短操作在复用池中的结果描述：控制会话关闭与归还策略。
pub(crate) struct WorkerOk<T> {
    pub value: T,
    pub close_session: Option<String>,
    pub reusable: bool,
}

impl<T> WorkerOk<T> {
    pub(crate) fn keep(value: T) -> Self {
        Self {
            value,
            close_session: None,
            reusable: true,
        }
    }

    pub(crate) fn keep_after_close(value: T, session_id: Option<String>) -> Self {
        Self {
            value,
            close_session: session_id,
            reusable: true,
        }
    }

    pub(crate) fn discard(value: T) -> Self {
        Self {
            value,
            close_session: None,
            reusable: false,
        }
    }
}

pub(crate) struct WorkerErr {
    pub message: String,
    pub retry_on_fresh: bool,
}

impl WorkerErr {
    /// 传输层/超时错误：仅当借自空闲池时丢弃并重开重试一次。
    pub(crate) fn transport(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry_on_fresh: false,
        }
    }

    /// 冷启动配置缺失等可自愈错误：即便刚启动也丢弃并用新进程重试一次。
    pub(crate) fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry_on_fresh: true,
        }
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
    generation: u64,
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
            generation,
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
    closing: StdMutex<HashMap<u64, AbortHandle>>,
    next_closing_id: AtomicU64,
    generation: AtomicU64,
    paused: AtomicUsize,
    reaper_started: AtomicBool,
}

impl AgyPool {
    fn new() -> Self {
        Self {
            idle: StdMutex::new(HashMap::new()),
            closing: StdMutex::new(HashMap::new()),
            next_closing_id: AtomicU64::new(1),
            generation: AtomicU64::new(1),
            paused: AtomicUsize::new(0),
            reaper_started: AtomicBool::new(false),
        }
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire) > 0
    }

    fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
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
        // 空池时直接返回，避免无意义读取系统代理。
        if self.idle.lock().unwrap().is_empty() {
            return;
        }
        let now = Instant::now();
        let current_proxy = crate::config::current_effective_proxy();
        let current_gen = self.current_generation();
        let paused = self.is_paused();
        let mut stale = Vec::new();
        {
            let mut map = self.idle.lock().unwrap();
            map.retain(|key, workers| {
                let valid_bucket = !paused && key.proxy == current_proxy;
                let mut kept = Vec::with_capacity(workers.len());
                for mut w in workers.drain(..) {
                    if valid_bucket
                        && w.generation == current_gen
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
        if self.is_paused() {
            return None;
        }
        self.sweep_expired();
        let current_gen = self.current_generation();
        let mut map = self.idle.lock().unwrap();
        let list = map.get_mut(key)?;
        while let Some(mut worker) = list.pop() {
            if worker.generation == current_gen && worker.is_alive() {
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
        if self.is_paused() || worker.generation != self.current_generation() {
            return;
        }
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
            // 加锁后再核对一次代际与暂停态，防止与 clear_all / pause_and_clear 竞态入池。
            if self.is_paused() || worker.generation != self.current_generation() {
                return;
            }
            let list = map.entry(worker.key.clone()).or_default();
            list.push(worker);
            if list.len() > MAX_IDLE_PER_KEY {
                evicted = Some(list.remove(0));
            }
        }
        drop(evicted);
    }

    fn clear_all(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let handles: Vec<AbortHandle> = {
            let mut closing = self.closing.lock().unwrap();
            closing.drain().map(|(_, h)| h).collect()
        };
        for h in handles {
            h.abort();
        }
        let drained: Vec<AcpWorker> = {
            let mut map = self.idle.lock().unwrap();
            map.drain().flat_map(|(_, v)| v).collect()
        };
        for mut w in drained {
            w.kill_now();
        }
    }

    fn spawn_close_and_release(&self, mut worker: AcpWorker, session_id: Option<String>) {
        if self.is_paused() || worker.generation != self.current_generation() {
            drop(worker);
            return;
        }
        let Some(sid) = session_id.filter(|s| !s.is_empty()) else {
            self.push_idle(worker);
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            drop(worker);
            return;
        };
        let cid = self.next_closing_id.fetch_add(1, Ordering::Relaxed);
        let gen = worker.generation;
        let mut closing = self.closing.lock().unwrap();
        if self.is_paused() || gen != self.current_generation() {
            drop(closing);
            drop(worker);
            return;
        }
        let handle = rt.spawn(async move {
            let healthy = worker.close_session(&sid).await;
            pool().closing.lock().unwrap().remove(&cid);
            if healthy {
                pool().push_idle(worker);
            }
        });
        closing.insert(cid, handle.abort_handle());
    }
}

fn pool() -> &'static AgyPool {
    static POOL: OnceLock<AgyPool> = OnceLock::new();
    POOL.get_or_init(AgyPool::new)
}

/// 在 CLI 更新、登录、安装期间暂停 Agy 进程入池并立即销毁全部空闲进程（含在途关闭任务）。
/// Drop 时恢复入池并再次递增代际，确保维护前启动的旧进程不会残留。
pub(crate) struct AgyPoolPauseGuard;

impl Drop for AgyPoolPauseGuard {
    fn drop(&mut self) {
        pool().paused.fetch_sub(1, Ordering::AcqRel);
        pool().clear_all();
    }
}

pub(crate) fn pause_and_clear() -> AgyPoolPauseGuard {
    pool().paused.fetch_add(1, Ordering::AcqRel);
    pool().clear_all();
    AgyPoolPauseGuard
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
    let generation = pool().current_generation();
    let spawn_dir = worker_spawn_dir(cwd);
    let child = acp_runtime::spawn_cli(
        "agy",
        &spawn_dir,
        Some(&key.app_data_dir),
        key.skip_permissions,
        key.manual_path.as_deref(),
    )?;
    initialize_worker(key, generation, child).await
}

/// 异步关闭当前会话后归还健康进程，不阻塞调用方返回终态。
pub(crate) fn release_agy_after_close(worker: AcpWorker, session_id: Option<String>) {
    pool().spawn_close_and_release(worker, session_id);
}

/// 立即销毁全部空闲复用进程及在途后台关闭任务（应用退出、切换代理或修改 CLI 路径时调用）。
pub(crate) fn clear_all() {
    pool().clear_all();
}

/// 统一的 Agy 复用池执行器：先尝试复用空闲进程，若旧进程断连或回调显式标记可重试，自动丢弃并用新进程重试一次。
pub(crate) async fn run_with_agy<T, F, Fut>(
    cwd: &Path,
    app_data_dir: Option<&str>,
    skip_permissions: bool,
    manual_path: Option<&str>,
    mut op: F,
) -> Result<T>
where
    F: FnMut(AcpWorker) -> Fut,
    Fut: Future<Output = (AcpWorker, std::result::Result<WorkerOk<T>, WorkerErr>)>,
{
    let key = AgyPoolKey::for_agy(app_data_dir, skip_permissions, manual_path);
    for attempt in 0..2 {
        let (worker, from_pool) = if attempt == 0 {
            acquire_agy(cwd, app_data_dir, skip_permissions, manual_path).await?
        } else {
            (acquire_fresh_agy(cwd, key.clone()).await?, false)
        };
        let (worker, outcome) = op(worker).await;
        match outcome {
            Ok(done) => {
                if done.reusable {
                    release_agy_after_close(worker, done.close_session);
                }
                return Ok(done.value);
            }
            Err(err) => {
                let retryable = attempt == 0 && (from_pool || err.retry_on_fresh);
                drop(worker);
                if retryable {
                    continue;
                }
                return Err(err.message);
            }
        }
    }
    Err(acp_runtime::model_config_unavailable("agy"))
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

    #[test]
    fn pause_guard_refcounts_and_bumps_generation() {
        let g0 = pool().current_generation();
        assert!(!pool().is_paused());
        {
            let _p1 = pause_and_clear();
            assert!(pool().is_paused());
            let g1 = pool().current_generation();
            assert!(g1 > g0);
            {
                let _p2 = pause_and_clear();
                assert!(pool().is_paused());
            }
            assert!(pool().is_paused(), "outer guard must remain paused");
        }
        assert!(!pool().is_paused());
        assert!(pool().current_generation() > g0 + 2);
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
        let first_cmds = first["commands"].as_array().map(Vec::len).unwrap_or(0);
        assert!(first_cmds > 0, "expected non-empty agy commands on cold start");

        // 等待异步 session/close 归还完成再测复用命中。
        tokio::time::sleep(Duration::from_millis(80)).await;

        let t1 = Instant::now();
        let second = super::super::models::catalog_agy(&cwd, None, None)
            .await
            .expect("second catalog_agy (reused)");
        let second_ms = t1.elapsed().as_millis();
        assert_eq!(
            first["models"].as_array().map(Vec::len),
            second["models"].as_array().map(Vec::len)
        );
        let second_cmds = second["commands"].as_array().map(Vec::len).unwrap_or(0);
        assert!(second_cmds > 0, "expected non-empty agy commands on reused worker");
        eprintln!(
            "live_agy_pool_reuses_worker: first={first_ms}ms({first_cmds} cmds) second={second_ms}ms({second_cmds} cmds)"
        );
        assert!(
            second_ms < 2500,
            "expected reused worker to finish quickly, got {second_ms}ms (first={first_ms}ms)"
        );

        tokio::time::sleep(Duration::from_millis(80)).await;
        let idle_before = pool().idle.lock().unwrap().values().map(Vec::len).sum::<usize>();
        assert!(idle_before >= 1, "worker should be pooled after clean call");
        clear_all();
        let idle_after = pool().idle.lock().unwrap().values().map(Vec::len).sum::<usize>();
        assert_eq!(idle_after, 0, "clear_all must drain and kill idle workers");
    }
}
