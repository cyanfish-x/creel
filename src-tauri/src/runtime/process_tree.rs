//! 受管子进程与进程树清理。
//! Windows 上以 `CREATE_SUSPENDED` 创建子进程，先绑定启用 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
//! 的 Job Object 再恢复执行，彻底消除启动初期的逃逸窗口，保证父进程正常退出、被杀、挂起、
//! 崩溃或应用关闭时回收整棵受管进程树。
#![allow(dead_code)]
use std::time::Duration;
use tokio::process::{Child, Command};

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
        OpenProcess, CREATE_NO_WINDOW, CREATE_SUSPENDED, PROCESS_SET_QUOTA,
        PROCESS_SUSPEND_RESUME, PROCESS_TERMINATE,
    };

    #[link(name = "ntdll")]
    extern "system" {
        fn NtResumeProcess(process_handle: HANDLE) -> i32;
    }

    pub(super) const SPAWN_SUSPENDED_FLAGS: u32 = CREATE_NO_WINDOW | CREATE_SUSPENDED;

    fn is_valid_handle(handle: HANDLE) -> bool {
        !handle.is_null() && handle != INVALID_HANDLE_VALUE
    }

    /// 封装 Win32 Job Object 句柄，关闭或进程崩溃时自动终止所有归属进程。
    pub(super) struct WindowsJob(HANDLE);

    // SAFETY: Win32 HANDLE 可安全跨线程转移所有权，本结构不暴露并发共享。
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

        /// 将挂起创建的进程加入 Job 后恢复执行，返回 `(job_attached, resume_ok)`。
        pub(super) fn assign_and_resume(&self, pid: u32) -> (bool, bool) {
            if !is_valid_handle(self.0) || pid == 0 {
                return (false, false);
            }
            let proc_handle = unsafe {
                OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_SUSPEND_RESUME,
                    0,
                    pid,
                )
            };
            if !is_valid_handle(proc_handle) {
                return (false, false);
            }
            let attached = unsafe { AssignProcessToJobObject(self.0, proc_handle) } != 0;
            let resumed = unsafe { NtResumeProcess(proc_handle) } == 0;
            unsafe {
                CloseHandle(proc_handle);
            }
            (attached, resumed)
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

    pub(super) fn resume_pid(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let proc_handle = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        if !is_valid_handle(proc_handle) {
            return false;
        }
        let ok = unsafe { NtResumeProcess(proc_handle) } == 0;
        unsafe {
            CloseHandle(proc_handle);
        }
        ok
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

/// 受管子进程句柄：持有 `tokio::process::Child` 与 Windows Job Object。
pub(crate) struct ManagedProcess {
    child: Child,
    #[cfg(windows)]
    job: Option<win_job::WindowsJob>,
    #[cfg(windows)]
    job_attached: bool,
}

impl ManagedProcess {
    /// 以挂起方式启动命令并先纳入 Windows Job Object 再恢复执行，避免早期派生子进程逃逸。
    /// 非 Windows 平台直接启动。调用方可在传入的 `Command` 上设置参数、目录、环境变量与 stdio。
    pub(crate) fn spawn_command(mut cmd: Command) -> Result<Self, String> {
        cmd.kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(win_job::SPAWN_SUSPENDED_FLAGS);
            let mut child = cmd.spawn().map_err(|e| e.to_string())?;
            let pid = child.id().unwrap_or(0);
            let job = win_job::WindowsJob::new_kill_on_close();
            let (attached, resumed) = match job.as_ref() {
                Some(j) => j.assign_and_resume(pid),
                None => (false, win_job::resume_pid(pid)),
            };
            if !resumed {
                let _ = child.start_kill();
                return Err("Failed to resume suspended managed child process".into());
            }
            if !attached {
                eprintln!(
                    "ManagedProcess: failed to attach pid {pid} to Windows Job Object; falling back to direct kill"
                );
            }
            Ok(Self {
                child,
                job: if attached { job } else { None },
                job_attached: attached,
            })
        }
        #[cfg(not(windows))]
        {
            let child = cmd.spawn().map_err(|e| e.to_string())?;
            Ok(Self { child })
        }
    }

    /// 将已启动的子进程纳入进程树管理（用于无法挂起创建的兼容入口）。
    pub(crate) fn attach(child: Child) -> Self {
        #[cfg(windows)]
        {
            let pid = child.id().unwrap_or(0);
            let job = win_job::WindowsJob::new_kill_on_close();
            let job_attached = job.as_ref().is_some_and(|j| j.assign_pid(pid));
            if !job_attached {
                eprintln!(
                    "ManagedProcess: failed to attach existing pid {pid} to Windows Job Object"
                );
            }
            Self {
                child,
                job: if job_attached { job } else { None },
                job_attached,
            }
        }
        #[cfg(not(windows))]
        {
            Self { child }
        }
    }

    pub(crate) fn take_stdin(&mut self) -> Option<tokio::process::ChildStdin> {
        self.child.stdin.take()
    }

    pub(crate) fn take_stdout(&mut self) -> Option<tokio::process::ChildStdout> {
        self.child.stdout.take()
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    #[cfg(windows)]
    pub(crate) fn job_attached(&self) -> bool {
        self.job_attached
    }

    pub(crate) fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// 优雅等待退出（调用前应先关闭 stdin），超时后强制终止整棵受管进程树。
    pub(crate) async fn shutdown(mut self, grace: Duration) {
        if tokio::time::timeout(grace, self.child.wait())
            .await
            .is_err()
        {
            self.kill_tree();
            let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        } else {
            // 主进程虽已自行退出，仍需关闭 Job Object 以清理滞留的后代进程。
            #[cfg(windows)]
            if let Some(mut job) = self.job.take() {
                job.terminate_and_close();
            }
        }
    }

    /// 同步立即终止整棵受管进程树（用于应用退出或 Drop 兜底）。
    pub(crate) fn kill_tree(&mut self) {
        #[cfg(windows)]
        if let Some(mut job) = self.job.take() {
            job.terminate_and_close();
        }
        let _ = self.child.start_kill();
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    fn pid_is_alive(pid: u32) -> bool {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) } != 0;
        unsafe {
            CloseHandle(handle);
        }
        ok && code == STILL_ACTIVE as u32
    }

    async fn wait_pid_dead(pid: u32, timeout_dur: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout_dur;
        while tokio::time::Instant::now() < deadline {
            if !pid_is_alive(pid) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        !pid_is_alive(pid)
    }

    async fn spawn_parent_with_sleeper_grandchild(parent_exits_early: bool) -> (ManagedProcess, u32) {
        let tmp = tempfile::tempdir().unwrap();
        let pid_file = tmp.path().join("grandchild.pid");
        let pid_path = pid_file.to_string_lossy().replace('\'', "''");
        let tail = if parent_exits_early {
            "Start-Sleep -Milliseconds 120; exit 0"
        } else {
            "Start-Sleep -Seconds 60"
        };
        let script = format!(
            "$p = Start-Process -FilePath 'cmd.exe' -ArgumentList '/c','ping -n 60 127.0.0.1 >nul' -WindowStyle Hidden -PassThru; \
             Set-Content -Path '{pid_path}' -Value $p.Id -NoNewline; \
             {tail}"
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let managed = ManagedProcess::spawn_command(cmd).expect("spawn suspended in job");
        assert!(managed.job_attached(), "expected Windows Job Object attach");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let grandchild_pid = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    break pid;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for grandchild pid"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(
            pid_is_alive(grandchild_pid),
            "grandchild {grandchild_pid} should be running before shutdown"
        );
        (managed, grandchild_pid)
    }

    /// 串行覆盖挂起创建并入 Job 后的四种清理路径（正常退出、外部强杀、挂起超时、Drop），
    /// 避免并发拉起多个 PowerShell 抢占同进程其他测试的 I/O 窗口。
    #[tokio::test]
    async fn process_tree_cleans_grandchild_across_exit_kill_hang_and_drop() {
        // 1. 父进程自行退出，孙进程滞留 -> shutdown 关闭 Job 后清理孙进程。
        let (managed, grandchild_pid) = spawn_parent_with_sleeper_grandchild(true).await;
        managed.shutdown(Duration::from_secs(3)).await;
        assert!(
            wait_pid_dead(grandchild_pid, Duration::from_secs(3)).await,
            "grandchild {grandchild_pid} survived normal parent exit"
        );

        // 2. 父进程被外部强杀，孙进程在 Job 关闭前仍存活，关闭 Job 后被清理。
        let (mut managed, grandchild_pid) = spawn_parent_with_sleeper_grandchild(false).await;
        managed.child.start_kill().expect("kill parent");
        let _ = tokio::time::timeout(Duration::from_secs(3), managed.child.wait()).await;
        assert!(
            pid_is_alive(grandchild_pid),
            "grandchild should still be alive before job closes"
        );
        managed.shutdown(Duration::from_secs(1)).await;
        assert!(
            wait_pid_dead(grandchild_pid, Duration::from_secs(3)).await,
            "grandchild {grandchild_pid} survived killed parent cleanup"
        );

        // 3. 父进程挂起不退出 -> shutdown 超时后终止整棵进程树。
        let (managed, grandchild_pid) = spawn_parent_with_sleeper_grandchild(false).await;
        managed.shutdown(Duration::from_millis(120)).await;
        assert!(
            wait_pid_dead(grandchild_pid, Duration::from_secs(3)).await,
            "grandchild {grandchild_pid} survived hung parent shutdown"
        );

        // 4. 句柄直接 Drop -> KILL_ON_JOB_CLOSE 清理孙进程。
        let (managed, grandchild_pid) = spawn_parent_with_sleeper_grandchild(false).await;
        drop(managed);
        assert!(
            wait_pid_dead(grandchild_pid, Duration::from_secs(3)).await,
            "grandchild {grandchild_pid} survived ManagedProcess drop"
        );
    }
}
