use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, State};

use crate::{Shared, Store};

pub const MAX_TERMINALS: usize = 20;
const WRITE_QUEUE_CAPACITY: usize = 256;
const EVENT_QUEUE_CAPACITY: usize = 128;
const READ_BUF_SIZE: usize = 8192;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalEvent {
    Output { data: String },
    Exit { code: Option<u32> },
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct TerminalSpawned {
    pub id: String,
    pub shell: String,
    pub cwd: String,
}

enum PtyMsg {
    Output(String),
    Eof,
    Exited(Option<u32>),
}

/// 跨块增量 UTF-8 解码器：保留末尾不完整多字节序列至下一块，非法字节替换为 U+FFFD。
#[derive(Default)]
pub(crate) struct Utf8ChunkDecoder {
    pending: Vec<u8>,
}

impl Utf8ChunkDecoder {
    pub(crate) fn decode(&mut self, chunk: &[u8]) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        let owned;
        let mut slice = if self.pending.is_empty() {
            chunk
        } else {
            self.pending.extend_from_slice(chunk);
            owned = std::mem::take(&mut self.pending);
            owned.as_slice()
        };

        let mut out = String::new();
        loop {
            match std::str::from_utf8(slice) {
                Ok(valid) => {
                    out.push_str(valid);
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        // SAFETY: `std::str::from_utf8` 已保证 `..valid_up_to` 为合法 UTF-8。
                        let valid = unsafe { std::str::from_utf8_unchecked(&slice[..valid_up_to]) };
                        out.push_str(valid);
                    }
                    match err.error_len() {
                        None => {
                            self.pending.extend_from_slice(&slice[valid_up_to..]);
                            break;
                        }
                        Some(invalid_len) => {
                            out.push('\u{FFFD}');
                            slice = &slice[valid_up_to + invalid_len..];
                            if slice.is_empty() {
                                break;
                            }
                        }
                    }
                }
            }
        }
        out
    }

    pub(crate) fn flush(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let rem = std::mem::take(&mut self.pending);
        String::from_utf8_lossy(&rem).into_owned()
    }
}

#[cfg(windows)]
mod win_job {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    fn is_valid_handle(handle: HANDLE) -> bool {
        !handle.is_null() && handle != INVALID_HANDLE_VALUE
    }

    /// 封装 Win32 Job Object 句柄，确保在关闭或进程意外退出时原子销毁整棵子进程树。
    pub(super) struct WindowsJob(HANDLE);

    // SAFETY: Win32 HANDLE 可安全跨线程转移所有权，且外部通过 Mutex 串行访问。
    unsafe impl Send for WindowsJob {}

    impl WindowsJob {
        pub(super) fn new_kill_on_close() -> Option<Self> {
            let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if !is_valid_handle(handle) {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                unsafe {
                    CloseHandle(handle);
                }
                return None;
            }
            Some(Self(handle))
        }

        pub(super) fn assign_pid(&self, pid: u32) -> bool {
            if !is_valid_handle(self.0) || pid == 0 {
                return false;
            }
            let proc_handle =
                unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            if !is_valid_handle(proc_handle) {
                return false;
            }
            let ok = unsafe { AssignProcessToJobObject(self.0, proc_handle) } != 0;
            unsafe {
                CloseHandle(proc_handle);
            }
            ok
        }

        pub(super) fn terminate_and_close(&mut self) {
            if is_valid_handle(self.0) {
                unsafe {
                    TerminateJobObject(self.0, 1);
                    CloseHandle(self.0);
                }
                self.0 = ptr::null_mut();
            }
        }
    }

    impl Drop for WindowsJob {
        fn drop(&mut self) {
            if is_valid_handle(self.0) {
                unsafe {
                    CloseHandle(self.0);
                }
                self.0 = ptr::null_mut();
            }
        }
    }
}

struct TerminalSession {
    write_tx: mpsc::SyncSender<Vec<u8>>,
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    killer: Arc<Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>>,
    #[cfg(windows)]
    job: Arc<Mutex<Option<win_job::WindowsJob>>>,
    closed: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub struct TerminalManager {
    sessions: Arc<Mutex<HashMap<String, TerminalSession>>>,
    next_id: Arc<AtomicU64>,
}

impl TerminalManager {
    #[cfg(test)]
    pub(crate) fn spawn_with_callback<F>(
        &self,
        state: &Shared,
        project: usize,
        cols: u16,
        rows: u16,
        on_event: F,
    ) -> Result<TerminalSpawned, String>
    where
        F: FnMut(TerminalEvent) -> Result<(), String> + Send + 'static,
    {
        let cwd = {
            let store = state.lock().unwrap();
            resolve_cwd(&store, project)?
        };
        self.spawn_in_cwd(cwd, cols, rows, on_event)
    }

    fn spawn_in_cwd<F>(
        &self,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
        on_event: F,
    ) -> Result<TerminalSpawned, String>
    where
        F: FnMut(TerminalEvent) -> Result<(), String> + Send + 'static,
    {
        {
            let guard = self.sessions.lock().unwrap();
            if guard.len() >= MAX_TERMINALS {
                return Err(format!(
                    "[CREEL_ERR:TERMINAL_LIMIT:{MAX_TERMINALS}] 活跃终端数量已达上限"
                ));
            }
        }

        let cols = cols.clamp(2, 500);
        let rows = rows.clamp(1, 200);
        let (program, shell_name) = resolve_shell();

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("[CREEL_ERR:TERMINAL_SPAWN_FAILED] 创建伪终端失败: {e}"))?;

        let mut cmd = CommandBuilder::new(&program);
        cmd.cwd(&cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("[CREEL_ERR:TERMINAL_SPAWN_FAILED] 启动终端进程失败: {e}"))?;
        // 立即释放 slave 句柄，防止父进程持有副本阻塞 EOF 信号。
        drop(pair.slave);

        #[cfg(windows)]
        let job = child.process_id().and_then(|pid| {
            let job = win_job::WindowsJob::new_kill_on_close()?;
            job.assign_pid(pid).then_some(job)
        });

        let mut killer = child.clone_killer();
        let reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => {
                #[cfg(windows)]
                if let Some(mut j) = job {
                    j.terminate_and_close();
                }
                let _ = killer.kill();
                return Err(format!(
                    "[CREEL_ERR:TERMINAL_SPAWN_FAILED] 无法读取终端输出: {e}"
                ));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(e) => {
                #[cfg(windows)]
                if let Some(mut j) = job {
                    j.terminate_and_close();
                }
                let _ = killer.kill();
                return Err(format!(
                    "[CREEL_ERR:TERMINAL_SPAWN_FAILED] 无法打开终端输入流: {e}"
                ));
            }
        };

        let id_num = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("term-{id_num}");
        let closed = Arc::new(AtomicBool::new(false));
        let (write_tx, write_rx) = mpsc::sync_channel::<Vec<u8>>(WRITE_QUEUE_CAPACITY);
        let (evt_tx, evt_rx) = mpsc::sync_channel::<PtyMsg>(EVENT_QUEUE_CAPACITY);

        let session = TerminalSession {
            write_tx,
            master: Arc::new(Mutex::new(Some(pair.master))),
            killer: Arc::new(Mutex::new(Some(killer))),
            #[cfg(windows)]
            job: Arc::new(Mutex::new(job)),
            closed: Arc::clone(&closed),
        };

        {
            let mut guard = self.sessions.lock().unwrap();
            if guard.len() >= MAX_TERMINALS {
                drop(guard);
                cleanup_sessions(vec![session]);
                return Err(format!(
                    "[CREEL_ERR:TERMINAL_LIMIT:{MAX_TERMINALS}] 活跃终端数量已达上限"
                ));
            }
            guard.insert(id.clone(), session);
        }

        spawn_writer_thread(&id, write_rx, writer, Arc::clone(&closed));
        spawn_reader_thread(&id, reader, evt_tx.clone(), Arc::clone(&closed));
        spawn_waiter_thread(&id, child, evt_tx, Arc::clone(&closed));
        spawn_emitter_thread(
            id.clone(),
            Arc::clone(&self.sessions),
            evt_rx,
            closed,
            on_event,
        );

        Ok(TerminalSpawned {
            id,
            shell: shell_name,
            cwd: clean_display_path(&cwd),
        })
    }

    pub async fn write(&self, id: &str, data: String) -> Result<(), String> {
        let (tx, closed) = {
            let guard = self.sessions.lock().unwrap();
            let Some(sess) = guard.get(id) else {
                return Err("终端会话不存在或已关闭".to_owned());
            };
            (sess.write_tx.clone(), Arc::clone(&sess.closed))
        };
        let bytes = data.into_bytes();
        if bytes.is_empty() || closed.load(Ordering::Acquire) {
            return Ok(());
        }
        match tx.try_send(bytes) {
            Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => Ok(()),
            Err(mpsc::TrySendError::Full(mut pending)) => {
                tokio::task::spawn_blocking(move || loop {
                    if closed.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    match tx.try_send(pending) {
                        Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => return Ok(()),
                        Err(mpsc::TrySendError::Full(returned)) => {
                            pending = returned;
                            std::thread::sleep(Duration::from_millis(2));
                        }
                    }
                })
                .await
                .map_err(|e| format!("写入终端失败: {e}"))?
            }
        }
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let cols = cols.clamp(2, 500);
        let rows = rows.clamp(1, 200);
        let master = {
            let guard = self.sessions.lock().unwrap();
            let Some(sess) = guard.get(id) else {
                return Ok(());
            };
            Arc::clone(&sess.master)
        };
        let guard = master.lock().unwrap();
        if let Some(pty) = guard.as_ref() {
            pty.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("调整终端尺寸失败: {e}"))?;
        }
        Ok(())
    }

    pub fn close(&self, id: &str) -> Result<(), String> {
        let removed = self.sessions.lock().unwrap().remove(id);
        if let Some(sess) = removed {
            cleanup_sessions(vec![sess]);
        }
        Ok(())
    }

    pub fn close_all(&self) {
        let drained: Vec<TerminalSession> = {
            let mut guard = self.sessions.lock().unwrap();
            guard.drain().map(|(_, v)| v).collect()
        };
        cleanup_sessions(drained);
    }
}

fn cleanup_sessions(mut drained: Vec<TerminalSession>) {
    if drained.is_empty() {
        return;
    }
    let mut masters = Vec::with_capacity(drained.len());
    let mut write_txs = Vec::with_capacity(drained.len());
    for sess in drained.drain(..) {
        sess.closed.store(true, Ordering::Release);
        #[cfg(windows)]
        if let Some(mut job) = sess.job.lock().unwrap().take() {
            job.terminate_and_close();
        }
        if let Some(mut killer) = sess.killer.lock().unwrap().take() {
            // portable-pty 在 Windows 上部分版本的 kill 返回值存在语义反转，统一忽略。
            let _ = killer.kill();
        }
        if let Some(master) = sess.master.lock().unwrap().take() {
            masters.push(master);
        }
        write_txs.push(sess.write_tx);
    }
    // 将 master 句柄的析构放到后台线程，避免 ClosePseudoConsole 阻塞 UI 主线程。
    std::thread::spawn(move || {
        drop(write_txs);
        drop(masters);
    });
}

fn spawn_writer_thread(
    id: &str,
    write_rx: mpsc::Receiver<Vec<u8>>,
    mut writer: Box<dyn Write + Send>,
    closed: Arc<AtomicBool>,
) {
    let name = format!("creel-pty-write-{id}");
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        while let Ok(bytes) = write_rx.recv() {
            if closed.load(Ordering::Acquire) {
                break;
            }
            if writer.write_all(&bytes).is_err() {
                break;
            }
            if writer.flush().is_err() {
                break;
            }
        }
    });
}

fn send_pty_msg(tx: &mpsc::SyncSender<PtyMsg>, mut msg: PtyMsg, closed: &AtomicBool) -> bool {
    loop {
        if closed.load(Ordering::Acquire) {
            return false;
        }
        match tx.try_send(msg) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Disconnected(_)) => return false,
            Err(mpsc::TrySendError::Full(returned)) => {
                msg = returned;
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

fn spawn_reader_thread(
    id: &str,
    mut reader: Box<dyn Read + Send>,
    evt_tx: mpsc::SyncSender<PtyMsg>,
    closed: Arc<AtomicBool>,
) {
    let name = format!("creel-pty-read-{id}");
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        let mut buf = [0u8; READ_BUF_SIZE];
        let mut decoder = Utf8ChunkDecoder::default();
        loop {
            if closed.load(Ordering::Acquire) {
                break;
            }
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let rem = decoder.flush();
                    if !rem.is_empty() && !closed.load(Ordering::Acquire) {
                        send_pty_msg(&evt_tx, PtyMsg::Output(rem), &closed);
                    }
                    if !closed.load(Ordering::Acquire) {
                        send_pty_msg(&evt_tx, PtyMsg::Eof, &closed);
                    }
                    break;
                }
                Ok(n) => {
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    let text = decoder.decode(&buf[..n]);
                    if !text.is_empty() && !send_pty_msg(&evt_tx, PtyMsg::Output(text), &closed) {
                        break;
                    }
                }
            }
        }
    });
}

fn spawn_waiter_thread(
    id: &str,
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    evt_tx: mpsc::SyncSender<PtyMsg>,
    closed: Arc<AtomicBool>,
) {
    let name = format!("creel-pty-wait-{id}");
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        send_pty_msg(&evt_tx, PtyMsg::Exited(code), &closed);
    });
}

fn spawn_emitter_thread<F>(
    id: String,
    sessions: Arc<Mutex<HashMap<String, TerminalSession>>>,
    evt_rx: mpsc::Receiver<PtyMsg>,
    closed: Arc<AtomicBool>,
    on_event: F,
) where
    F: FnMut(TerminalEvent) -> Result<(), String> + Send + 'static,
{
    let name = format!("creel-pty-emit-{id}");
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        run_emitter(id, sessions, evt_rx, closed, on_event);
    });
}

fn run_emitter<F>(
    id: String,
    sessions: Arc<Mutex<HashMap<String, TerminalSession>>>,
    evt_rx: mpsc::Receiver<PtyMsg>,
    closed: Arc<AtomicBool>,
    mut on_event: F,
) where
    F: FnMut(TerminalEvent) -> Result<(), String>,
{
    const BATCH_WINDOW: Duration = Duration::from_millis(8);
    const BATCH_MAX_BYTES: usize = 32 * 1024;
    const EOF_WAIT_EXIT: Duration = Duration::from_millis(200);
    const EXIT_DRAIN_EOF: Duration = Duration::from_millis(150);

    let mut pending_text = String::new();
    let mut eof_seen = false;
    let mut eof_deadline: Option<Instant> = None;
    let mut exit_code: Option<Option<u32>> = None;
    let mut exit_deadline: Option<Instant> = None;

    let flush_text = |text: &mut String, on_event: &mut F, closed: &AtomicBool| -> bool {
        if text.is_empty() {
            return true;
        }
        if closed.load(Ordering::Acquire) {
            text.clear();
            return false;
        }
        let data = std::mem::take(text);
        on_event(TerminalEvent::Output { data }).is_ok()
    };

    let mut channel_failed = false;

    loop {
        if closed.load(Ordering::Acquire) {
            return;
        }

        let timeout = if eof_seen && exit_code.is_some() {
            break;
        } else if let Some(dl) = eof_deadline {
            let now = Instant::now();
            if now >= dl {
                break;
            }
            (dl - now).min(Duration::from_millis(20))
        } else if let Some(dl) = exit_deadline {
            let now = Instant::now();
            if now >= dl {
                break;
            }
            (dl - now).min(Duration::from_millis(20))
        } else {
            Duration::from_millis(50)
        };

        match evt_rx.recv_timeout(timeout) {
            Ok(msg) => {
                let mut batch_start: Option<Instant> = None;
                apply_pty_msg(
                    msg,
                    &mut pending_text,
                    &mut batch_start,
                    &mut eof_seen,
                    &mut eof_deadline,
                    &mut exit_code,
                    &mut exit_deadline,
                    EOF_WAIT_EXIT,
                    EXIT_DRAIN_EOF,
                );

                while pending_text.len() < BATCH_MAX_BYTES {
                    if let Some(start) = batch_start {
                        if start.elapsed() >= BATCH_WINDOW {
                            break;
                        }
                    }
                    match evt_rx.try_recv() {
                        Ok(next) => apply_pty_msg(
                            next,
                            &mut pending_text,
                            &mut batch_start,
                            &mut eof_seen,
                            &mut eof_deadline,
                            &mut exit_code,
                            &mut exit_deadline,
                            EOF_WAIT_EXIT,
                            EXIT_DRAIN_EOF,
                        ),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            eof_seen = true;
                            break;
                        }
                    }
                }

                if !flush_text(&mut pending_text, &mut on_event, &closed) {
                    channel_failed = true;
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    if !channel_failed && !closed.load(Ordering::Acquire) {
        while let Ok(msg) = evt_rx.try_recv() {
            match msg {
                PtyMsg::Output(s) => pending_text.push_str(&s),
                PtyMsg::Eof => {}
                PtyMsg::Exited(code) => exit_code = Some(code),
            }
        }
        if flush_text(&mut pending_text, &mut on_event, &closed)
            && !closed.load(Ordering::Acquire)
        {
            let final_code = exit_code.flatten();
            let _ = on_event(TerminalEvent::Exit { code: final_code });
        }
    }

    if !closed.load(Ordering::Acquire) {
        let removed = sessions.lock().unwrap().remove(&id);
        if let Some(sess) = removed {
            cleanup_sessions(vec![sess]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_pty_msg(
    msg: PtyMsg,
    pending_text: &mut String,
    batch_start: &mut Option<Instant>,
    eof_seen: &mut bool,
    eof_deadline: &mut Option<Instant>,
    exit_code: &mut Option<Option<u32>>,
    exit_deadline: &mut Option<Instant>,
    eof_wait_exit: Duration,
    exit_drain_eof: Duration,
) {
    match msg {
        PtyMsg::Output(s) => {
            if pending_text.is_empty() {
                *batch_start = Some(Instant::now());
            }
            pending_text.push_str(&s);
        }
        PtyMsg::Eof => {
            *eof_seen = true;
            if exit_code.is_none() && eof_deadline.is_none() {
                *eof_deadline = Some(Instant::now() + eof_wait_exit);
            }
        }
        PtyMsg::Exited(code) => {
            *exit_code = Some(code);
            if !*eof_seen && exit_deadline.is_none() {
                *exit_deadline = Some(Instant::now() + exit_drain_eof);
            }
        }
    }
}

fn clean_display_path(path: &Path) -> String {
    let raw = path.display().to_string();
    #[cfg(windows)]
    {
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return stripped.to_owned();
        }
    }
    raw
}

fn resolve_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let vars = ["USERPROFILE", "HOME"];
    #[cfg(not(windows))]
    let vars = ["HOME", "USERPROFILE"];

    for key in vars {
        if let Some(val) = std::env::var_os(key) {
            if !val.is_empty() {
                let p = PathBuf::from(val);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub(crate) fn resolve_cwd(store: &Store, project: usize) -> Result<PathBuf, String> {
    if store.no_project_id == Some(project) {
        if let Some(home) = resolve_home_dir() {
            return Ok(home);
        }
        let fallback = store
            .folders
            .get(project)
            .ok_or_else(|| "[CREEL_ERR:TERMINAL_SPAWN_FAILED] 无项目工作目录不可用".to_owned())?;
        if fallback.is_dir() {
            return Ok(fallback.clone());
        }
        return Err("[CREEL_ERR:TERMINAL_SPAWN_FAILED] 无项目工作目录不可用".to_owned());
    }

    let path = store
        .folders
        .get(project)
        .ok_or_else(|| "[CREEL_ERR:TERMINAL_SPAWN_FAILED] 项目不存在".to_owned())?;
    if !path.is_dir() {
        return Err("[CREEL_ERR:TERMINAL_SPAWN_FAILED] 项目目录不存在或不可访问".to_owned());
    }
    Ok(path.clone())
}

#[cfg(windows)]
fn find_in_path(exe: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn resolve_shell() -> (String, String) {
    #[cfg(windows)]
    {
        for (exe, short) in [
            ("pwsh.exe", "pwsh"),
            ("powershell.exe", "powershell"),
            ("cmd.exe", "cmd"),
        ] {
            if let Some(full) = find_in_path(exe) {
                return (full, short.to_owned());
            }
        }
        ("cmd.exe".to_owned(), "cmd".to_owned())
    }
    #[cfg(not(windows))]
    {
        if let Ok(shell) = std::env::var("SHELL") {
            let trimmed = shell.trim();
            if !trimmed.is_empty() && Path::new(trimmed).is_file() {
                let short = Path::new(trimmed)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("sh")
                    .to_owned();
                return (trimmed.to_owned(), short);
            }
        }
        for (path, short) in [
            ("/bin/zsh", "zsh"),
            ("/bin/bash", "bash"),
            ("/bin/sh", "sh"),
        ] {
            if Path::new(path).is_file() {
                return (path.to_owned(), short.to_owned());
            }
        }
        ("/bin/sh".to_owned(), "sh".to_owned())
    }
}

#[tauri::command]
pub async fn terminal_spawn(
    state: State<'_, Shared>,
    manager: State<'_, TerminalManager>,
    project: usize,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> Result<TerminalSpawned, String> {
    let cwd = {
        let store = state.lock().unwrap();
        resolve_cwd(&store, project)?
    };
    let mgr = manager.inner().clone();
    tokio::task::spawn_blocking(move || {
        mgr.spawn_in_cwd(cwd, cols, rows, move |ev| {
            on_event.send(ev).map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| format!("[CREEL_ERR:TERMINAL_SPAWN_FAILED] 启动终端任务异常: {e}"))?
}

#[tauri::command]
pub async fn terminal_write(
    manager: State<'_, TerminalManager>,
    id: String,
    data: String,
) -> Result<(), String> {
    manager.write(&id, data).await
}

#[tauri::command]
pub fn terminal_resize(
    manager: State<'_, TerminalManager>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    manager.resize(&id, cols, rows)
}

#[tauri::command]
pub fn terminal_close(manager: State<'_, TerminalManager>, id: String) -> Result<(), String> {
    manager.close(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as std_mpsc;
    use tempfile::tempdir;

    fn make_shared(folders: Vec<PathBuf>, no_project_id: Option<usize>) -> Shared {
        Mutex::new(Store {
            folders,
            no_project_id,
            ..Store::default()
        })
    }

    #[test]
    fn utf8_decoder_handles_split_cjk_emoji_and_invalid_bytes() {
        let mut dec = Utf8ChunkDecoder::default();
        // "你好" (6 bytes) + "🚀" (4 bytes)
        let bytes = "你好🚀".as_bytes();
        assert_eq!(dec.decode(&bytes[..2]), "");
        assert_eq!(dec.decode(&bytes[2..4]), "你");
        assert_eq!(dec.decode(&bytes[4..7]), "好");
        assert_eq!(dec.decode(&bytes[7..9]), "");
        assert_eq!(dec.decode(&bytes[9..]), "🚀");
        assert_eq!(dec.flush(), "");

        // Invalid byte interleaved with split CJK
        let mut mixed = Vec::new();
        mixed.push(b'a');
        mixed.push(0xFF);
        mixed.extend_from_slice(&"中".as_bytes()[..2]);
        assert_eq!(dec.decode(&mixed), "a\u{FFFD}");
        assert_eq!(dec.decode(&"中".as_bytes()[2..]), "中");

        // Trailing incomplete sequence flushed at EOF
        assert_eq!(dec.decode(&[0xE4, 0xB8]), "");
        assert_eq!(dec.flush(), "\u{FFFD}");
    }

    #[test]
    fn invalid_project_and_missing_dir_return_clean_spawn_error() {
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist-creel");
        let shared = make_shared(vec![missing], None);
        let mgr = TerminalManager::default();

        // Out of bounds project id
        let err_oob = mgr
            .spawn_with_callback(&shared, 99, 80, 24, |_| Ok(()))
            .unwrap_err();
        assert!(
            err_oob.starts_with("[CREEL_ERR:TERMINAL_SPAWN_FAILED] "),
            "unexpected error header: {err_oob}"
        );

        // Missing directory on disk: header must NOT contain path in :arg
        let err_missing = mgr
            .spawn_with_callback(&shared, 0, 80, 24, |_| Ok(()))
            .unwrap_err();
        assert!(
            err_missing.starts_with("[CREEL_ERR:TERMINAL_SPAWN_FAILED] "),
            "unexpected error header: {err_missing}"
        );
        let bracket_end = err_missing.find(']').unwrap();
        assert!(
            !err_missing[..bracket_end].contains("does-not-exist"),
            "path leaked into error header: {err_missing}"
        );
    }

    #[test]
    fn terminal_limit_returns_coded_error() {
        let tmp = tempdir().unwrap();
        let shared = make_shared(vec![tmp.path().to_path_buf()], None);
        let mgr = TerminalManager::default();

        // Pre-fill MAX_TERMINALS - 1 dummy slots, verify 20th real spawn succeeds and 21st hits limit.
        {
            let mut guard = mgr.sessions.lock().unwrap();
            for i in 0..(MAX_TERMINALS - 1) {
                let (write_tx, _write_rx) = mpsc::sync_channel(1);
                guard.insert(
                    format!("dummy-{i}"),
                    TerminalSession {
                        write_tx,
                        master: Arc::new(Mutex::new(None)),
                        killer: Arc::new(Mutex::new(None)),
                        #[cfg(windows)]
                        job: Arc::new(Mutex::new(None)),
                        closed: Arc::new(AtomicBool::new(false)),
                    },
                );
            }
        }

        let spawned = mgr
            .spawn_with_callback(&shared, 0, 80, 24, |_| Ok(()))
            .expect("20th terminal should succeed");

        let err = mgr
            .spawn_with_callback(&shared, 0, 80, 24, |_| Ok(()))
            .unwrap_err();
        assert_eq!(
            err,
            "[CREEL_ERR:TERMINAL_LIMIT:20] 活跃终端数量已达上限"
        );

        mgr.close(&spawned.id).unwrap();
        mgr.close_all();
        assert_eq!(mgr.sessions.lock().unwrap().len(), 0);
    }

    #[test]
    fn pty_spawn_write_echo_resize_and_idempotent_close() {
        let tmp = tempdir().unwrap();
        let shared = make_shared(vec![tmp.path().to_path_buf()], None);
        let mgr = TerminalManager::default();
        let (tx, rx) = std_mpsc::channel::<TerminalEvent>();

        let spawned = mgr
            .spawn_with_callback(&shared, 0, 80, 24, move |ev| {
                let _ = tx.send(ev);
                Ok(())
            })
            .expect("spawn pty");

        let rt = tokio::runtime::Runtime::new().unwrap();
        let marker = "CREEL_PTY_ECHO_OK_42";
        let mut cmd_sent = false;
        let mut collected = String::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if !cmd_sent && collected.contains("\x1b[6n") {
                rt.block_on(mgr.write(&spawned.id, "\x1b[1;1R".to_owned()))
                    .unwrap();
                rt.block_on(mgr.write(&spawned.id, format!("echo {marker}\r")))
                    .unwrap();
                cmd_sent = true;
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(TerminalEvent::Output { data }) => {
                    if data.contains("\x1b[6n") {
                        let _ = rt.block_on(mgr.write(&spawned.id, "\x1b[1;1R".to_owned()));
                    }
                    collected.push_str(&data);
                    if collected.contains(marker) {
                        break;
                    }
                }
                Ok(TerminalEvent::Exit { .. }) => break,
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    if !cmd_sent {
                        rt.block_on(mgr.write(&spawned.id, format!("echo {marker}\r")))
                            .unwrap();
                        cmd_sent = true;
                    }
                }
                Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(
            collected.contains(marker),
            "did not receive echoed marker; collected={collected:?}"
        );

        mgr.resize(&spawned.id, 120, 40).unwrap();
        mgr.resize(&spawned.id, 0, 0).unwrap();

        // Idempotent close
        mgr.close(&spawned.id).unwrap();
        mgr.close(&spawned.id).unwrap();
        assert!(mgr.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn close_all_cleans_all_active_sessions() {
        let tmp = tempdir().unwrap();
        let shared = make_shared(vec![tmp.path().to_path_buf()], None);
        let mgr = TerminalManager::default();

        let s1 = mgr
            .spawn_with_callback(&shared, 0, 80, 24, |_| Ok(()))
            .unwrap();
        let s2 = mgr
            .spawn_with_callback(&shared, 0, 80, 24, |_| Ok(()))
            .unwrap();
        assert_ne!(s1.id, s2.id);
        assert_eq!(mgr.sessions.lock().unwrap().len(), 2);

        mgr.close_all();
        assert_eq!(mgr.sessions.lock().unwrap().len(), 0);
    }

    #[cfg(windows)]
    fn is_win_pid_alive(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        };
        const STILL_ACTIVE_CODE: u32 = 259;

        let handle = unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid)
        };
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) } != 0;
        let signaled = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
        unsafe {
            CloseHandle(handle);
        }
        ok && exit_code == STILL_ACTIVE_CODE && !signaled
    }

    #[cfg(windows)]
    #[test]
    fn windows_job_object_terminates_grandchild_on_close() {
        let tmp = tempdir().unwrap();
        let shared = make_shared(vec![tmp.path().to_path_buf()], None);
        let mgr = TerminalManager::default();
        let (tx, rx) = std_mpsc::channel::<TerminalEvent>();

        let spawned = mgr
            .spawn_with_callback(&shared, 0, 120, 30, move |ev| {
                let _ = tx.send(ev);
                Ok(())
            })
            .expect("spawn pty");

        let pid_file = tmp.path().join("grandchild.pid");
        let pid_file_str = pid_file.to_string_lossy().replace('\'', "''");
        let ps_inner = format!(
            "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 30' -PassThru -WindowStyle Hidden; [System.IO.File]::WriteAllText('{pid_file_str}', $p.Id.ToString()); Write-Output 'GC_READY'"
        );
        let cmd_line = if spawned.shell == "cmd" {
            format!("powershell -NoProfile -Command \"{ps_inner}\"\r\n")
        } else {
            format!("{ps_inner}\r\n")
        };

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut cmd_sent = false;
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut gc_pid: Option<u32> = None;
        while Instant::now() < deadline {
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = raw.trim().parse::<u32>() {
                    gc_pid = Some(pid);
                    break;
                }
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(TerminalEvent::Output { data }) => {
                    if data.contains("\x1b[6n") {
                        let _ = rt.block_on(mgr.write(&spawned.id, "\x1b[1;1R".to_owned()));
                        if !cmd_sent {
                            let _ = rt.block_on(mgr.write(&spawned.id, cmd_line.clone()));
                            cmd_sent = true;
                        }
                    }
                }
                Ok(TerminalEvent::Exit { .. }) => break,
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    if !cmd_sent {
                        let _ = rt.block_on(mgr.write(&spawned.id, cmd_line.clone()));
                        cmd_sent = true;
                    }
                }
                Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        let pid = gc_pid.expect("grandchild process PID should have been written");
        assert!(is_win_pid_alive(pid), "grandchild pid {pid} should be alive before close");

        mgr.close(&spawned.id).unwrap();

        let wait_dead = Instant::now() + Duration::from_secs(3);
        while Instant::now() < wait_dead && is_win_pid_alive(pid) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !is_win_pid_alive(pid),
            "grandchild pid {pid} should be terminated by Job Object after close"
        );
    }

    #[test]
    fn no_project_cwd_prefers_home_and_falls_back_to_folder() {
        let tmp = tempdir().unwrap();
        let store = Store {
            folders: vec![tmp.path().to_path_buf()],
            no_project_id: Some(0),
            ..Store::default()
        };
        let resolved = resolve_cwd(&store, 0).expect("no_project cwd should resolve");
        assert!(resolved.is_dir());
        if let Some(expected_home) = resolve_home_dir() {
            assert_eq!(resolved, expected_home);
        } else {
            assert_eq!(resolved, tmp.path());
        }
    }

    #[test]
    fn natural_exit_emits_output_before_single_exit_and_cleans_session() {
        let tmp = tempdir().unwrap();
        let shared = make_shared(vec![tmp.path().to_path_buf()], None);
        let mgr = TerminalManager::default();
        let (tx, rx) = std_mpsc::channel::<TerminalEvent>();

        let spawned = mgr
            .spawn_with_callback(&shared, 0, 80, 24, move |ev| {
                let _ = tx.send(ev);
                Ok(())
            })
            .expect("spawn pty");

        let exit_cmd = if spawned.shell == "cmd" {
            "echo CREEL_BYE_99 & exit 0\r"
        } else {
            "echo CREEL_BYE_99; exit 0\r"
        };

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut cmd_sent = false;
        let mut output_all = String::new();
        let mut exit_events = Vec::new();
        let mut saw_output_before_exit = false;

        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(150)) {
                Ok(TerminalEvent::Output { data }) => {
                    if data.contains("\x1b[6n") {
                        let _ = rt.block_on(mgr.write(&spawned.id, "\x1b[1;1R".to_owned()));
                        if !cmd_sent {
                            let _ = rt.block_on(mgr.write(&spawned.id, exit_cmd.to_owned()));
                            cmd_sent = true;
                        }
                    }
                    output_all.push_str(&data);
                    if output_all.contains("CREEL_BYE_99") && exit_events.is_empty() {
                        saw_output_before_exit = true;
                    }
                }
                Ok(TerminalEvent::Exit { code }) => {
                    exit_events.push(code);
                    break;
                }
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    if !cmd_sent {
                        let _ = rt.block_on(mgr.write(&spawned.id, exit_cmd.to_owned()));
                        cmd_sent = true;
                    }
                }
                Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        // 确认无多余 Exit 事件。
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(100)) {
            if let TerminalEvent::Exit { code } = ev {
                exit_events.push(code);
            }
        }

        assert!(saw_output_before_exit, "output was not received before Exit: {output_all:?}");
        assert_eq!(exit_events, vec![Some(0)]);

        let clean_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < clean_deadline && !mgr.sessions.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(mgr.sessions.lock().unwrap().is_empty());
    }
}
