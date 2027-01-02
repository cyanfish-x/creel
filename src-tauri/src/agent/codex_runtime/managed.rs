//! M4 Codex 统一托管运行时接入。
//!
//! 解决主轮结束后关闭 stdin / 强杀进程导致后台子线程中断的核心问题：
//! - 通过 `ManagedProcess::spawn_command` + `JsonRpcTransport` + `RuntimeManager` 托管按工作区隔离的常驻 `codex app-server --stdio`；
//! - 主轮 `turn/completed` 仅收口前景轮次与轮次级审批，不关闭管道、不中断后台子线程；
//! - 子线程通知与跨轮审批按父子线程映射精准回写原轮，追问或中断主轮均不串台；
//! - 权限模式切换先检查后台任务冲突，无冲突时经 `thread/unsubscribe` + `thread/resume` 重新回读确认 `confirmed_policy`；
//! - 完整支持 `turn/steer`、`turn/interrupt`（含 `turn/started` 前的停止意图缓存）、`turn/plan/updated`、`context/compacted`、`account/rateLimits/updated` 与 `serverRequest/resolved`。

use super::{
    build_user_input_with_images, confirmed_policy, delta, initialize, spawn_args,
};
use crate::{
    agent::{
        activity::{parse_activity as activity, subagent_stream_event},
        approval::{self, deny},
        locate_cli, usage, PreparedImage, Result,
    },
    notify::TaskNoticeKind,
    runtime::{
        manager::{DEFAULT_SHUTDOWN_GRACE, RuntimeKey, RuntimeManager, ShutdownHandle},
        process_tree::ManagedProcess,
        session_hub::{
            ApprovalDelivery, SessionEventEnvelope, SessionEventHub, SessionEventKind,
            SessionMetadata, RUNTIME_SESSION_EVENT,
        },
        subagent_hub::{SubAgentEventEnvelope, SubAgentHub, RUNTIME_SUBAGENT_EVENT},
        transport::{
            JsonRpcTransport, Notification, ServerRequest, TransportConfig, TransportError,
            TransportStreams,
        },
        IdentityKey,
    },
    runtime_contract::{Binding, Change, Delivery, Owner, TaskStatus},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};
use tokio::{
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

pub(crate) const ID: &str = "codex";

const RPC_TIMEOUT: Duration = Duration::from_secs(35);
const SEND_ACK_TIMEOUT: Duration = Duration::from_secs(35);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const STEER_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TTL: Duration = Duration::from_secs(5 * 60);
const REAP_INTERVAL: Duration = Duration::from_secs(30);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn format_codex_rpc_error(err: TransportError) -> String {
    let msg = err.to_string();
    if msg.contains("already has an active writer") {
        "[CREEL_ERR:SESSION_IN_USE] This session is active in another window or process (read-only here). Start a new chat to continue.".into()
    } else {
        msg
    }
}

fn subagent_task_status(act_kind: &str, item_status: Option<&str>, is_start: bool) -> TaskStatus {
    match act_kind {
        "started" => TaskStatus::Running,
        "completed" | "shutdown" => TaskStatus::Completed,
        "interrupted" => TaskStatus::Cancelled,
        "errored" | "failed" => TaskStatus::Failed,
        _ => match item_status {
            Some("in_progress" | "inProgress" | "running" | "pending") => TaskStatus::Running,
            Some("completed" | "success" | "succeeded") => TaskStatus::Completed,
            Some("failed" | "error") => TaskStatus::Failed,
            Some("stopped" | "interrupted" | "cancelled" | "canceled") => TaskStatus::Cancelled,
            _ if is_start => TaskStatus::Running,
            _ => TaskStatus::Completed,
        },
    }
}

fn is_terminal_status(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
    )
}

/// 抽象 Codex 托管运行时的桌面副作用下沉接口，离线协议测试与生产路径共用同一驱动。
pub(crate) trait CodexEventSink: Send + Sync + 'static {
    fn emit_envelope(&self, envelope: &SessionEventEnvelope);
    fn emit_subagent(&self, _envelope: &SubAgentEventEnvelope) {}
    fn on_session_committed(&self, session_id: &str, native_id: &str);
    fn on_context_usage(&self, native_id: &str, context_usage: &Value);
    fn on_rate_limits(&self, snapshot: &Value);
    fn on_turn_finished(&self, native_id: &str);
    fn refresh_tray(&self);
    fn notify_background_event(&self, session_id: &str, kind: TaskNoticeKind, detail: Option<&str>);
}

pub(crate) struct TauriCodexSink {
    app: tauri::AppHandle,
}

impl TauriCodexSink {
    pub(crate) fn new(app: tauri::AppHandle) -> Arc<Self> {
        Arc::new(Self { app })
    }
}

impl CodexEventSink for TauriCodexSink {
    fn emit_envelope(&self, envelope: &SessionEventEnvelope) {
        let _ = self.app.emit_to("main", RUNTIME_SESSION_EVENT, envelope);
    }

    fn emit_subagent(&self, envelope: &SubAgentEventEnvelope) {
        let _ = self.app.emit_to("main", RUNTIME_SUBAGENT_EVENT, envelope);
    }

    fn on_session_committed(&self, session_id: &str, native_id: &str) {
        let state = self.app.state::<crate::Shared>();
        let mut store = state.lock().unwrap();
        for ((_, agent, chat), session) in store.sessions.iter_mut() {
            if agent == ID && chat == session_id {
                session.native = Some(native_id.to_owned());
            }
        }
    }

    fn on_context_usage(&self, native_id: &str, context_usage: &Value) {
        let usage_cache = self.app.state::<crate::agent::UsageCache>();
        usage_cache.store_context(ID, native_id, context_usage.clone());
    }

    fn on_rate_limits(&self, snapshot: &Value) {
        let usage_cache = self.app.state::<crate::agent::UsageCache>();
        usage_cache.store(ID, snapshot.clone());
    }

    fn on_turn_finished(&self, native_id: &str) {
        let history_cache = self.app.state::<crate::agent::HistoryCache>();
        history_cache.invalidate_session(ID, native_id);
        if let Some(adapter) = crate::adapters::registry().get(ID) {
            adapter.refresh_index(&self.app, true);
        }
    }

    fn refresh_tray(&self) {
        crate::tray::refresh(&self.app);
    }

    fn notify_background_event(
        &self,
        session_id: &str,
        kind: TaskNoticeKind,
        detail: Option<&str>,
    ) {
        crate::notify::dispatch_session(&self.app, session_id, ID, kind, detail);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModeKey {
    sandbox: &'static str,
    approval_policy: &'static str,
    reviewer: &'static str,
}

impl ModeKey {
    fn from_mode(mode: Option<&str>) -> Self {
        let (sandbox, approval_policy, reviewer) = approval::codex_mode_params(mode);
        Self {
            sandbox,
            approval_policy,
            reviewer,
        }
    }
}

struct PendingSendInfo {
    request_id: String,
    question: String,
}

struct SubAgentEntry {
    task_id: String,
    orig_turn_id: String,
    path: String,
    terminal: bool,
}

struct PendingApprovalEntry {
    turn_id: String,
    task_id: Option<String>,
    pending: approval::PendingApproval,
}

struct SessionTrack {
    binding: Binding,
    native_id: String,
    confirmed_mode: Option<ModeKey>,
    confirmed_permissions: Value,
    active_turn_id: Option<String>,
    last_turn_id: Option<String>,
    stop_requested_turn: Option<String>,
    stop_requested_before_start: bool,
    pending_send: Option<PendingSendInfo>,
    /// `agentThreadId` -> 发起该子线程的原始轮次与任务标识
    subagents: HashMap<String, SubAgentEntry>,
    /// 子线程复用轮次序号（同一 `agentThreadId` 再次启动时分配新 `task_id`）
    subagent_run_seq: u64,
    /// `agentThreadId` -> 最近一次子线程回复摘要（供 `subagent_stream_event` 使用）
    subagent_msgs: HashMap<String, String>,
    /// 运行中的后台任务 `task_id` 集合
    running_tasks: HashSet<String>,
    /// `approval_id` -> 待审批条目
    pending_approvals: HashMap<String, PendingApprovalEntry>,
}

impl SessionTrack {
    fn has_active_work(&self) -> bool {
        self.active_turn_id.is_some()
            || !self.running_tasks.is_empty()
            || !self.pending_approvals.is_empty()
            || self.pending_send.is_some()
    }
}

#[derive(Debug)]
enum StopPrep {
    Interrupt { native_id: String, turn_id: String },
    DeferredBeforeStart,
    AlreadyStopping,
    Idle,
}

#[derive(Debug)]
enum PermissionState {
    Reuse(Value),
    NeedsSwitch { has_running_background: bool },
    NotRegistered,
}

enum DriverCmd {
    RegisterSession {
        native_id: String,
        binding: Binding,
        confirmed_mode: ModeKey,
        confirmed_permissions: Value,
        ack: oneshot::Sender<()>,
    },
    UnregisterSession {
        native_id: String,
    },
    QueryPermissionState {
        native_id: String,
        requested_mode: ModeKey,
        ack: oneshot::Sender<PermissionState>,
    },
    InvalidateConfirmedPermissions {
        native_id: String,
        ack: oneshot::Sender<()>,
    },
    UpdateConfirmedPermissions {
        native_id: String,
        confirmed_mode: ModeKey,
        confirmed_permissions: Value,
        ack: oneshot::Sender<()>,
    },
    ExpectSend {
        native_id: String,
        request_id: String,
        question: String,
        ack: oneshot::Sender<()>,
    },
    ClearPendingSend {
        native_id: String,
        request_id: String,
    },
    PrepareStop {
        native_id: String,
        ack: oneshot::Sender<StopPrep>,
    },
    ClearStopRequested {
        native_id: String,
        turn_id: String,
    },
    PrepareSteer {
        native_id: String,
        expected_turn_id: String,
        ack: oneshot::Sender<Result<Binding>>,
    },
}

struct DriverHandle {
    cmd_tx: mpsc::UnboundedSender<DriverCmd>,
}

/// 全局 Codex 托管运行时入口：连接 `RuntimeManager`、`SessionEventHub` 与各代次事件泵。
#[derive(Clone, Default)]
pub(crate) struct CodexManagedRuntime {
    drivers: Arc<Mutex<HashMap<String, DriverHandle>>>,
    session_bindings: Arc<Mutex<HashMap<String, (Binding, String /* native_id */)>>>,
    reaper_started: Arc<AtomicBool>,
    subagent_hub: SubAgentHub,
}

impl CodexManagedRuntime {
    pub(crate) fn with_subagent_hub(subagent_hub: SubAgentHub) -> Self {
        Self {
            subagent_hub,
            ..Self::default()
        }
    }
}

pub(crate) struct ManagedSendParams<'a> {
    pub session_id: &'a str,
    pub project: usize,
    pub cwd: &'a Path,
    pub workspace_key: &'a str,
    pub is_no_project: bool,
    pub existing_native: Option<&'a str>,
    pub manual_path: Option<&'a str>,
    pub source: Option<&'a str>,
    pub request_id: &'a str,
    pub text: &'a str,
    pub choice: &'a Value,
    pub images: &'a [PreparedImage],
}

pub(crate) struct ManagedSendResult {
    pub binding: Binding,
    pub native_id: String,
    pub delivered: bool,
    pub control: Value,
}

impl CodexManagedRuntime {
    fn ensure_reaper(&self, manager: RuntimeManager) {
        if self.reaper_started.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let drivers = self.drivers.clone();
            rt.spawn(async move {
                let mut ticker = tokio::time::interval(REAP_INTERVAL);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    let handles = manager.sweep_idle(IDLE_TTL);
                    if !handles.is_empty() {
                        {
                            let mut map = drivers.lock().unwrap();
                            for h in &handles {
                                map.remove(&h.generation);
                            }
                        }
                        ShutdownHandle::spawn_all(handles, DEFAULT_SHUTDOWN_GRACE);
                    }
                }
            });
        } else {
            self.reaper_started.store(false, Ordering::Release);
        }
    }

    /// 供生产路径与离线协议测试共用：登记已握手的 transport/process 并启动单读事件泵。
    pub(crate) fn attach_instance(
        &self,
        key: RuntimeKey,
        transport: JsonRpcTransport,
        streams: TransportStreams,
        process: Option<ManagedProcess>,
        manager: RuntimeManager,
        hub: SessionEventHub,
        sink: Arc<dyn CodexEventSink>,
    ) -> Result<String> {
        let generation = manager
            .register_instance(key, transport.clone(), process)
            .map_err(|e| e.to_string())?;
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (approval_tx, approval_rx) = mpsc::channel::<ApprovalDelivery>(64);
        self.drivers.lock().unwrap().insert(
            generation.clone(),
            DriverHandle {
                cmd_tx: cmd_tx.clone(),
            },
        );
        let drivers = self.drivers.clone();
        let session_bindings = self.session_bindings.clone();
        let subagent_hub = self.subagent_hub.clone();
        let gen_owned = generation.clone();
        tokio::spawn(async move {
            run_instance_driver(
                gen_owned,
                transport,
                streams,
                cmd_tx,
                cmd_rx,
                approval_tx,
                approval_rx,
                manager,
                hub,
                subagent_hub,
                sink,
                drivers,
                session_bindings,
            )
            .await;
        });
        Ok(generation)
    }

    async fn spawn_real_instance(
        &self,
        cwd: &Path,
        manual_path: Option<&str>,
        key: RuntimeKey,
        manager: RuntimeManager,
        hub: SessionEventHub,
        sink: Arc<dyn CodexEventSink>,
    ) -> Result<(String, JsonRpcTransport)> {
        let resolved = locate_cli(ID, manual_path)
            .await
            .map_err(|e| e.message().to_owned())?;

        let mut cmd = Command::new(&resolved.path);
        crate::config::apply_proxy_env(
            &mut cmd,
            crate::config::current_effective_proxy().as_deref(),
        );
        cmd.args(spawn_args())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut proc = ManagedProcess::spawn_command(cmd)?;
        let stdin = proc.take_stdin().ok_or("Codex stdin")?;
        let stdout = proc.take_stdout().ok_or("Codex stdout")?;
        let (transport, streams) = JsonRpcTransport::spawn(
            stdin,
            stdout,
            TransportConfig {
                inject_jsonrpc_version: true,
                ..TransportConfig::default()
            },
        );

        // 先完成一次性 initialize + initialized 握手，失败时不污染 RuntimeManager。
        let init_params = initialize()["params"].clone();
        if let Err(err) = transport.call("initialize", init_params, RPC_TIMEOUT).await {
            let _ = transport.close_stdin();
            proc.kill_tree();
            return Err(match err {
                TransportError::Timeout { .. } => {
                    "[CREEL_ERR:CLI_TIMEOUT] Connection timed out. Check your CLI sign-in status."
                        .into()
                }
                other => format_codex_rpc_error(other),
            });
        }
        if let Err(err) = transport.notify("initialized", Value::Null).await {
            let _ = transport.close_stdin();
            proc.kill_tree();
            return Err(format_codex_rpc_error(err));
        }

        let generation = self.attach_instance(
            key,
            transport.clone(),
            streams,
            Some(proc),
            manager,
            hub,
            sink,
        )?;
        Ok((generation, transport))
    }

    async fn acquire_or_spawn(
        &self,
        key: &RuntimeKey,
        cwd: &Path,
        manual_path: Option<&str>,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: Arc<dyn CodexEventSink>,
    ) -> Result<(
        String,
        JsonRpcTransport,
        Option<String>,
        Option<crate::runtime::manager::InstanceLease>,
    )> {
        if let Some(lease) = manager.find_reusable(key).map_err(|e| e.to_string())? {
            let g = lease.generation().to_owned();
            let t = lease.transport().clone();
            return Ok((g, t, None, Some(lease)));
        }
        let (gen_id, transport) = self
            .spawn_real_instance(cwd, manual_path, key.clone(), manager.clone(), hub.clone(), sink)
            .await?;
        let lease = manager
            .acquire_lease(&gen_id)
            .map_err(|e| e.to_string())?;
        Ok((gen_id, transport, None, lease))
    }

    /// 向受管 Codex 实例提交一轮消息。已有活跃绑定时持租约复用同代次实例，保护后台子线程不断连。
    pub(crate) async fn send(
        &self,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: Arc<dyn CodexEventSink>,
        params: ManagedSendParams<'_>,
    ) -> Result<ManagedSendResult> {
        self.ensure_reaper(manager.clone());
        let requested_mode_raw = params.choice["mode"].as_str();
        let requested_mode = ModeKey::from_mode(requested_mode_raw);

        ShutdownHandle::spawn_all(manager.sweep_idle(IDLE_TTL), DEFAULT_SHUTDOWN_GRACE);

        let key = RuntimeKey {
            agent: ID.into(),
            workspace: params.workspace_key.to_owned(),
            profile: None,
            policy_scope: None,
            manual_path: params
                .manual_path
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            proxy: crate::config::current_effective_proxy(),
        };

        // 1. 优先持租约复用本会话当前仍活跃的绑定；否则借用同工作区实例或启动新受管实例。
        let existing_pair = self
            .session_bindings
            .lock()
            .unwrap()
            .get(params.session_id)
            .cloned();

        let (generation, transport, existing_native_bound, _lease) =
            if let Some((old_binding, bound_native)) = existing_pair {
                if let Some(lease) = manager
                    .acquire_lease(&old_binding.generation)
                    .map_err(|e| e.to_string())?
                {
                    let g = lease.generation().to_owned();
                    let t = lease.transport().clone();
                    (g, t, Some(bound_native), Some(lease))
                } else if manager.instance_state(&old_binding.generation).is_some() {
                    return Err("Codex 配置或连接已变更，请待当前后台任务完成后重试".into());
                } else {
                    self.session_bindings
                        .lock()
                        .unwrap()
                        .remove(params.session_id);
                    self.acquire_or_spawn(
                        &key,
                        params.cwd,
                        params.manual_path,
                        manager,
                        hub,
                        sink.clone(),
                    )
                    .await?
                }
            } else {
                self.acquire_or_spawn(
                    &key,
                    params.cwd,
                    params.manual_path,
                    manager,
                    hub,
                    sink.clone(),
                )
                .await?
            };

        let was_new_session = existing_native_bound.is_none();
        let target_native = existing_native_bound
            .as_deref()
            .or(params.existing_native);
        let identity = target_native.map(|nid| IdentityKey {
            agent: ID.into(),
            scope: "default".into(),
            native_id: nid.to_owned(),
        });

        let binding = manager
            .bind_session(params.session_id, &generation, identity)
            .map_err(|e| e.to_string())?;

        // 2. 在控制面取得写入资格（Submit -> Writing）。
        let (submit_snap, _) = manager.apply_change(&binding, Change::Submit(params.request_id));
        let Some(submit_ctrl) = submit_snap else {
            return Err("当前会话正在生成或存在待确认请求".into());
        };

        let meta = SessionMetadata {
            agent: ID.into(),
            project: params.project,
            cwd: params.cwd.display().to_string(),
            is_no_project: params.is_no_project,
            native_id: target_native.map(str::to_owned),
            source: params.source.map(str::to_owned),
        };

        // 3. 打开/复用线程、核验权限回读、注册事件泵并预设 ExpectSend。
        let mut driver_registered_native: Option<String> = None;
        let mut opened_on_instance_native: Option<String> = None;
        let prepare_res: Result<(String, Value, mpsc::UnboundedSender<DriverCmd>)> = async {
            let cmd_tx = self
                .drivers
                .lock()
                .unwrap()
                .get(&generation)
                .map(|d| d.cmd_tx.clone())
                .ok_or("Codex 实例驱动已退出")?;

            let (native_id, confirmed_permissions) = if was_new_session {
                let (method, mut req_params) = if target_native.is_some() {
                    (
                        "thread/resume",
                        json!({
                            "cwd": params.cwd,
                            "sandbox": requested_mode.sandbox,
                            "approvalPolicy": requested_mode.approval_policy,
                            "approvalsReviewer": requested_mode.reviewer,
                        }),
                    )
                } else {
                    (
                        "thread/start",
                        json!({
                            "cwd": params.cwd,
                            "sandbox": requested_mode.sandbox,
                            "approvalPolicy": requested_mode.approval_policy,
                            "approvalsReviewer": requested_mode.reviewer,
                        }),
                    )
                };
                if let Some(nid) = target_native {
                    req_params["threadId"] = json!(nid);
                }
                let result = transport
                    .call(method, req_params, RPC_TIMEOUT)
                    .await
                    .map_err(format_codex_rpc_error)?;
                let id = result["thread"]["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("Missing native session ID")?
                    .to_owned();

                // 先核对单写者冲突，避免误卸载已被其他会话持有的线程。
                manager
                    .bind_native_identity(
                        &binding,
                        IdentityKey {
                            agent: ID.into(),
                            scope: "default".into(),
                            native_id: id.clone(),
                        },
                    )
                    .map_err(|e| e.to_string())?;
                opened_on_instance_native = Some(id.clone());

                let permissions = confirmed_policy(&result, requested_mode_raw)?;

                let (reg_tx, reg_rx) = oneshot::channel();
                cmd_tx
                    .send(DriverCmd::RegisterSession {
                        native_id: id.clone(),
                        binding: binding.clone(),
                        confirmed_mode: requested_mode.clone(),
                        confirmed_permissions: permissions.clone(),
                        ack: reg_tx,
                    })
                    .map_err(|_| "Codex 实例驱动已关闭")?;
                let _ = reg_rx.await;
                driver_registered_native = Some(id.clone());
                (id, permissions)
            } else {
                let nid = existing_native_bound.clone().unwrap();
                let (q_tx, q_rx) = oneshot::channel();
                cmd_tx
                    .send(DriverCmd::QueryPermissionState {
                        native_id: nid.clone(),
                        requested_mode: requested_mode.clone(),
                        ack: q_tx,
                    })
                    .map_err(|_| "Codex 实例驱动已关闭")?;
                let state = q_rx.await.map_err(|_| "Codex 实例驱动已关闭")?;
                match state {
                    PermissionState::Reuse(perms) => (nid, perms),
                    PermissionState::NeedsSwitch {
                        has_running_background: true,
                    } => {
                        return Err(
                            "[CREEL_ERR:PERMISSION_CHANGE_BUSY] Cannot change permission mode while background sub-agents are running. Wait for them to finish first."
                                .into(),
                        );
                    }
                    PermissionState::NeedsSwitch {
                        has_running_background: false,
                    } => {
                        // 切换前先使本地已确认权限失效，防止卸载成功但后续 resume/回读失败导致权限失步。
                        let (inv_tx, inv_rx) = oneshot::channel();
                        cmd_tx
                            .send(DriverCmd::InvalidateConfirmedPermissions {
                                native_id: nid.clone(),
                                ack: inv_tx,
                            })
                            .map_err(|_| "Codex 实例驱动已关闭")?;
                        let _ = inv_rx.await;

                        // Codex 对已加载线程直接 thread/resume 会忽略新权限，必须先 thread/unsubscribe 再 thread/resume。
                        // 仅容忍服务端 RPC 级“未加载/不支持”，传输断连与超时必须显式失败。
                        match transport
                            .call("thread/unsubscribe", json!({"threadId": nid}), RPC_TIMEOUT)
                            .await
                        {
                            Ok(_) | Err(TransportError::Rpc(_)) => {}
                            Err(err) => return Err(format_codex_rpc_error(err)),
                        }
                        let result = transport
                            .call(
                                "thread/resume",
                                json!({
                                    "threadId": nid,
                                    "cwd": params.cwd,
                                    "sandbox": requested_mode.sandbox,
                                    "approvalPolicy": requested_mode.approval_policy,
                                    "approvalsReviewer": requested_mode.reviewer,
                                }),
                                RPC_TIMEOUT,
                            )
                            .await
                            .map_err(format_codex_rpc_error)?;
                        let permissions = confirmed_policy(&result, requested_mode_raw)?;
                        let (u_tx, u_rx) = oneshot::channel();
                        cmd_tx
                            .send(DriverCmd::UpdateConfirmedPermissions {
                                native_id: nid.clone(),
                                confirmed_mode: requested_mode.clone(),
                                confirmed_permissions: permissions.clone(),
                                ack: u_tx,
                            })
                            .map_err(|_| "Codex 实例驱动已关闭")?;
                        let _ = u_rx.await;
                        (nid, permissions)
                    }
                    PermissionState::NotRegistered => {
                        return Err("Codex 会话绑定已失效，请重试".into());
                    }
                }
            };

            let mut ready_meta = meta.clone();
            ready_meta.native_id = Some(native_id.clone());
            hub.register_session(binding.clone(), submit_ctrl.clone(), ready_meta);

            let (exp_tx, exp_rx) = oneshot::channel();
            cmd_tx
                .send(DriverCmd::ExpectSend {
                    native_id: native_id.clone(),
                    request_id: params.request_id.to_owned(),
                    question: params.text.to_owned(),
                    ack: exp_tx,
                })
                .map_err(|_| "Codex 实例驱动已关闭")?;
            let _ = exp_rx.await;

            Ok((native_id, confirmed_permissions, cmd_tx))
        }
        .await;

        let (native_id, confirmed_permissions, cmd_tx) = match prepare_res {
            Ok(ok) => ok,
            Err(err) => {
                if was_new_session {
                    if let Some(ref nid) = opened_on_instance_native {
                        let _ = transport
                            .call("thread/unsubscribe", json!({"threadId": nid}), Duration::from_secs(2))
                            .await;
                    }
                    if let Some(ref nid) = driver_registered_native {
                        if let Some(d) = self.drivers.lock().unwrap().get(&generation) {
                            let _ = d.cmd_tx.send(DriverCmd::UnregisterSession {
                                native_id: nid.clone(),
                            });
                        }
                    }
                    manager.rollback_unbound_session(params.session_id, &binding);
                    hub.remove_session(params.session_id);
                } else {
                    let (ctrl, drained) = manager.apply_change(
                        &binding,
                        Change::Receipt(params.request_id, Delivery::Rejected),
                    );
                    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                    if let Some(env) = hub.publish(
                        &binding,
                        SessionEventKind::Control,
                        ctrl,
                        None,
                        Some(params.request_id.to_owned()),
                        None,
                        None,
                        json!({}),
                    ) {
                        sink.emit_envelope(&env);
                    }
                }
                sink.refresh_tray();
                return Err(err);
            }
        };

        // 在发出 turn/start 前即写入 session_bindings，保证首轮在途或 turn/started 抢先到达时 stop()/steer() 立即可用。
        self.session_bindings
            .lock()
            .unwrap()
            .insert(params.session_id.to_owned(), (binding.clone(), native_id.clone()));

        // 4. 发送 turn/start 并等待原生回执（支持 turn/started 抢先于回执到达）。
        let mut start_params = confirmed_permissions;
        start_params["threadId"] = json!(native_id);
        start_params["input"] = build_user_input_with_images(params.text, params.choice, params.images);
        for field in ["model", "effort"] {
            if let Some(value) = params.choice[field].as_str().filter(|s| !s.is_empty()) {
                start_params[field] = json!(value);
            }
        }

        let send_res = transport
            .call("turn/start", start_params, SEND_ACK_TIMEOUT)
            .await;

        match send_res {
            Ok(_ack) => {
                sink.on_session_committed(params.session_id, &native_id);

                let (ctrl_after, drained) = manager.apply_change(
                    &binding,
                    Change::Receipt(params.request_id, Delivery::AwaitingTurn),
                );
                ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                let latest_ctrl = ctrl_after
                    .or_else(|| manager.session_snapshot(params.session_id))
                    .unwrap_or_else(|| submit_ctrl.clone());
                if let Some(env) = hub.publish(
                    &binding,
                    SessionEventKind::Control,
                    Some(latest_ctrl.clone()),
                    None,
                    Some(params.request_id.to_owned()),
                    None,
                    None,
                    json!({"nativeId": native_id}),
                ) {
                    sink.emit_envelope(&env);
                }
                sink.refresh_tray();
                Ok(ManagedSendResult {
                    binding,
                    native_id,
                    delivered: true,
                    control: latest_ctrl,
                })
            }
            Err(TransportError::Rpc(rpc_err)) => {
                let _ = cmd_tx.send(DriverCmd::ClearPendingSend {
                    native_id: native_id.clone(),
                    request_id: params.request_id.to_owned(),
                });
                let msg = format_codex_rpc_error(TransportError::Rpc(rpc_err));
                if was_new_session {
                    {
                        let mut map = self.session_bindings.lock().unwrap();
                        if map.get(params.session_id).is_some_and(|(b, _)| b == &binding) {
                            map.remove(params.session_id);
                        }
                    }
                    let _ = transport
                        .call(
                            "thread/unsubscribe",
                            json!({"threadId": native_id}),
                            Duration::from_secs(2),
                        )
                        .await;
                    let _ = cmd_tx.send(DriverCmd::UnregisterSession {
                        native_id: native_id.clone(),
                    });
                    manager.rollback_unbound_session(params.session_id, &binding);
                    hub.remove_session(params.session_id);
                } else {
                    let (ctrl, drained) = manager.apply_change(
                        &binding,
                        Change::Receipt(params.request_id, Delivery::Rejected),
                    );
                    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                    if let Some(env) = hub.publish(
                        &binding,
                        SessionEventKind::Control,
                        ctrl,
                        None,
                        Some(params.request_id.to_owned()),
                        None,
                        None,
                        json!({}),
                    ) {
                        sink.emit_envelope(&env);
                    }
                }
                sink.refresh_tray();
                Err(msg)
            }
            Err(err) => {
                // 超时或断连：先检查 turn/started 是否已受理；未受理则进入 Unknown，保留绑定且禁止自动重发。
                let already_accepted = manager
                    .session_snapshot(params.session_id)
                    .and_then(|s| s["control"]["requests"][params.request_id].as_str().map(str::to_owned))
                    .is_some_and(|st| st == "accepted");
                if already_accepted {
                    sink.on_session_committed(params.session_id, &native_id);
                    let latest_ctrl = manager
                        .session_snapshot(params.session_id)
                        .unwrap_or_else(|| submit_ctrl.clone());
                    sink.refresh_tray();
                    return Ok(ManagedSendResult {
                        binding,
                        native_id,
                        delivered: true,
                        control: latest_ctrl,
                    });
                }
                let (ctrl, drained) = manager.apply_change(
                    &binding,
                    Change::Receipt(params.request_id, Delivery::Unknown),
                );
                ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                if let Some(env) = hub.publish(
                    &binding,
                    SessionEventKind::Control,
                    ctrl,
                    None,
                    Some(params.request_id.to_owned()),
                    None,
                    None,
                    json!({"nativeId": native_id}),
                ) {
                    sink.emit_envelope(&env);
                }
                sink.refresh_tray();
                Err(format!("发送结果待确认，请核对会话后再决定是否重试：{err}"))
            }
        }
    }

    /// 仅停止当前活动前景轮次，不关闭连接、不中断后台子线程。
    /// 若 `turn/started` 尚未到达，记录中断意图并在 `turn/started` 到达时立即发出 `turn/interrupt`。
    pub(crate) async fn stop(
        &self,
        manager: &RuntimeManager,
        session_id: &str,
        generation: &str,
    ) -> Result<&'static str> {
        let Some((binding, native_id)) = self
            .session_bindings
            .lock()
            .unwrap()
            .get(session_id)
            .cloned()
        else {
            return Ok("idle");
        };
        if !generation.is_empty() && binding.generation != generation {
            return Ok("idle");
        }
        let Some(transport) = manager.transport(&binding.generation) else {
            return Ok("idle");
        };
        let Some(cmd_tx) = self
            .drivers
            .lock()
            .unwrap()
            .get(&binding.generation)
            .map(|d| d.cmd_tx.clone())
        else {
            return Ok("idle");
        };

        let (prep_tx, prep_rx) = oneshot::channel();
        if cmd_tx
            .send(DriverCmd::PrepareStop {
                native_id: native_id.clone(),
                ack: prep_tx,
            })
            .is_err()
        {
            return Ok("idle");
        }

        match prep_rx.await.unwrap_or(StopPrep::Idle) {
            StopPrep::Idle => Ok("idle"),
            StopPrep::AlreadyStopping => Ok("already_stopping"),
            StopPrep::DeferredBeforeStart => Ok("sent"),
            StopPrep::Interrupt { native_id, turn_id } => {
                match transport
                    .call(
                        "turn/interrupt",
                        json!({"threadId": native_id, "turnId": turn_id}),
                        STOP_TIMEOUT,
                    )
                    .await
                {
                    Ok(_) => Ok("sent"),
                    Err(err) => {
                        let _ = cmd_tx.send(DriverCmd::ClearStopRequested { native_id, turn_id });
                        Err(format!("Codex turn/interrupt: {err}"))
                    }
                }
            }
        }
    }

    /// 在当前活跃前景轮次上发送 `turn/steer` 引导，并经 `SessionEventHub` 持久化与广播。
    pub(crate) async fn steer(
        &self,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: Arc<dyn CodexEventSink>,
        session_id: &str,
        generation: &str,
        turn_id: &str,
        text: &str,
    ) -> Result<()> {
        if text.trim().is_empty() {
            return Err("引导内容不能为空".into());
        }
        let Some((binding, native_id)) = self
            .session_bindings
            .lock()
            .unwrap()
            .get(session_id)
            .cloned()
        else {
            return Err("当前会话未在生成".into());
        };
        if !generation.is_empty() && binding.generation != generation {
            return Err("会话连接已变更".into());
        }
        let Some(transport) = manager.transport(&binding.generation) else {
            return Err("会话连接已断开".into());
        };
        let Some(cmd_tx) = self
            .drivers
            .lock()
            .unwrap()
            .get(&binding.generation)
            .map(|d| d.cmd_tx.clone())
        else {
            return Err("Codex 实例驱动已关闭".into());
        };

        let (prep_tx, prep_rx) = oneshot::channel();
        cmd_tx
            .send(DriverCmd::PrepareSteer {
                native_id: native_id.clone(),
                expected_turn_id: turn_id.to_owned(),
                ack: prep_tx,
            })
            .map_err(|_| "Codex 实例驱动已关闭")?;
        let active_binding = prep_rx
            .await
            .map_err(|_| "Codex 实例驱动已关闭")??;

        let res = transport
            .call(
                "turn/steer",
                json!({
                    "threadId": native_id,
                    "expectedTurnId": turn_id,
                    "input": build_user_input_with_images(text, &Value::Null, &[]),
                }),
                STEER_TIMEOUT,
            )
            .await
            .map_err(format_codex_rpc_error)?;

        if res["turnId"].as_str() != Some(turn_id) {
            return Err("Steer rejected".into());
        }

        if let Some(env) = hub.publish(
            &active_binding,
            SessionEventKind::TurnSteered,
            None,
            Some(turn_id.to_owned()),
            None,
            None,
            None,
            json!({ "steered": text }),
        ) {
            sink.emit_envelope(&env);
        }
        Ok(())
    }
}

/// 单个受管 Codex 实例的唯一事件泵（单读消费 + 因果排空 + 跨轮子线程/审批路由）。
#[allow(clippy::too_many_arguments)]
async fn run_instance_driver(
    generation: String,
    transport: JsonRpcTransport,
    mut streams: TransportStreams,
    cmd_tx: mpsc::UnboundedSender<DriverCmd>,
    mut cmd_rx: mpsc::UnboundedReceiver<DriverCmd>,
    approval_tx: mpsc::Sender<ApprovalDelivery>,
    mut approval_rx: mpsc::Receiver<ApprovalDelivery>,
    manager: RuntimeManager,
    hub: SessionEventHub,
    subagent_hub: SubAgentHub,
    sink: Arc<dyn CodexEventSink>,
    drivers: Arc<Mutex<HashMap<String, DriverHandle>>>,
    session_bindings: Arc<Mutex<HashMap<String, (Binding, String)>>>,
) {
    let mut sessions: HashMap<String /* native_id */, SessionTrack> = HashMap::new();
    let mut next_approval_seq: u64 = 0;
    let mut closed_rx = streams.closed;

    loop {
        tokio::select! {
            biased;
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(DriverCmd::RegisterSession {
                        native_id,
                        binding,
                        confirmed_mode,
                        confirmed_permissions,
                        ack,
                    }) => {
                        sessions.entry(native_id.clone()).and_modify(|s| {
                            s.binding = binding.clone();
                            s.confirmed_mode = Some(confirmed_mode.clone());
                            s.confirmed_permissions = confirmed_permissions.clone();
                        }).or_insert_with(|| SessionTrack {
                            binding,
                            native_id,
                            confirmed_mode: Some(confirmed_mode),
                            confirmed_permissions,
                            active_turn_id: None,
                            last_turn_id: None,
                            stop_requested_turn: None,
                            stop_requested_before_start: false,
                            pending_send: None,
                            subagents: HashMap::new(),
                            subagent_run_seq: 0,
                            subagent_msgs: HashMap::new(),
                            running_tasks: HashSet::new(),
                            pending_approvals: HashMap::new(),
                        });
                        let _ = ack.send(());
                    }
                    Some(DriverCmd::UnregisterSession { native_id }) => {
                        if let Some(track) = sessions.remove(&native_id) {
                            for aid in track.pending_approvals.keys() {
                                hub.unregister_approval(&track.binding, aid);
                            }
                        }
                    }
                    Some(DriverCmd::QueryPermissionState { native_id, requested_mode, ack }) => {
                        let state = match sessions.get(&native_id) {
                            Some(track)
                                if track.confirmed_mode.as_ref() == Some(&requested_mode) =>
                            {
                                PermissionState::Reuse(track.confirmed_permissions.clone())
                            }
                            Some(track) => {
                                let has_running_background = !track.running_tasks.is_empty()
                                    || track
                                        .pending_approvals
                                        .values()
                                        .any(|a| a.task_id.is_some());
                                PermissionState::NeedsSwitch {
                                    has_running_background,
                                }
                            }
                            None => PermissionState::NotRegistered,
                        };
                        let _ = ack.send(state);
                    }
                    Some(DriverCmd::InvalidateConfirmedPermissions { native_id, ack }) => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            track.confirmed_mode = None;
                        }
                        let _ = ack.send(());
                    }
                    Some(DriverCmd::UpdateConfirmedPermissions {
                        native_id,
                        confirmed_mode,
                        confirmed_permissions,
                        ack,
                    }) => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            track.confirmed_mode = Some(confirmed_mode);
                            track.confirmed_permissions = confirmed_permissions;
                        }
                        let _ = ack.send(());
                    }
                    Some(DriverCmd::ExpectSend { native_id, request_id, question, ack }) => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            track.pending_send = Some(PendingSendInfo { request_id, question });
                            track.stop_requested_before_start = false;
                        }
                        let _ = ack.send(());
                    }
                    Some(DriverCmd::ClearPendingSend { native_id, request_id }) => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if track
                                .pending_send
                                .as_ref()
                                .is_some_and(|p| p.request_id == request_id)
                            {
                                track.pending_send = None;
                                track.stop_requested_before_start = false;
                            }
                        }
                    }
                    Some(DriverCmd::PrepareStop { native_id, ack }) => {
                        let prep = if let Some(track) = sessions.get_mut(&native_id) {
                            if let Some(tid) = track.active_turn_id.clone() {
                                if track.stop_requested_turn.as_deref() == Some(tid.as_str()) {
                                    StopPrep::AlreadyStopping
                                } else {
                                    track.stop_requested_turn = Some(tid.clone());
                                    cancel_turn_approvals(
                                        track,
                                        &tid,
                                        &transport,
                                        &manager,
                                        &hub,
                                        &sink,
                                    )
                                    .await;
                                    StopPrep::Interrupt {
                                        native_id: native_id.clone(),
                                        turn_id: tid,
                                    }
                                }
                            } else if track.pending_send.is_some() {
                                if track.stop_requested_before_start {
                                    StopPrep::AlreadyStopping
                                } else {
                                    track.stop_requested_before_start = true;
                                    StopPrep::DeferredBeforeStart
                                }
                            } else {
                                StopPrep::Idle
                            }
                        } else {
                            StopPrep::Idle
                        };
                        let _ = ack.send(prep);
                    }
                    Some(DriverCmd::ClearStopRequested { native_id, turn_id }) => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if track.stop_requested_turn.as_deref() == Some(turn_id.as_str()) {
                                track.stop_requested_turn = None;
                            }
                        }
                    }
                    Some(DriverCmd::PrepareSteer { native_id, expected_turn_id, ack }) => {
                        let res = match sessions.get(&native_id) {
                            Some(track)
                                if track.active_turn_id.as_deref()
                                    == Some(expected_turn_id.as_str())
                                    && track.stop_requested_turn.as_deref()
                                        != Some(expected_turn_id.as_str()) =>
                            {
                                Ok(track.binding.clone())
                            }
                            _ => Err("Turn changed".into()),
                        };
                        let _ = ack.send(res);
                    }
                    None => break,
                }
            }
            delivery = approval_rx.recv() => {
                if let Some(delivery) = delivery {
                    handle_approval_delivery(
                        delivery,
                        &mut sessions,
                        &transport,
                        &manager,
                        &hub,
                        &sink,
                    ).await;
                }
            }
            req_item = streams.requests.recv() => {
                let Some(req_item) = req_item else {
                    break;
                };
                // 先排空此前已入队的通知（如 turn/started、subAgentActivity），保持 stdout 因果序。
                while let Ok(notif_item) = streams.notifications.try_recv() {
                    handle_notification(
                        &notif_item,
                        &mut sessions,
                        &transport,
                        &cmd_tx,
                        &manager,
                        &hub,
                        &subagent_hub,
                        &sink,
                    );
                }
                handle_server_request(
                    &req_item,
                    &mut sessions,
                    &mut next_approval_seq,
                    &transport,
                    &approval_tx,
                    &manager,
                    &hub,
                    &sink,
                ).await;
            }
            notif_item = streams.notifications.recv() => {
                let Some(notif_item) = notif_item else {
                    break;
                };
                handle_notification(
                    &notif_item,
                    &mut sessions,
                    &transport,
                    &cmd_tx,
                    &manager,
                    &hub,
                    &subagent_hub,
                    &sink,
                );
            }
            changed = closed_rx.changed() => {
                if changed.is_err() || closed_rx.borrow().is_some() {
                    break;
                }
            }
        }
    }

    // 传输断开或实例退出：排空残余通知后使该代次绑定失效，避免挂起待答审批或误标任务完成（T07）。
    while let Ok(notif_item) = streams.notifications.try_recv() {
        handle_notification(
            &notif_item,
            &mut sessions,
            &transport,
            &cmd_tx,
            &manager,
            &hub,
            &subagent_hub,
            &sink,
        );
    }

    drivers.lock().unwrap().remove(&generation);
    {
        let mut map = session_bindings.lock().unwrap();
        map.retain(|_, (b, _)| b.generation != generation);
    }
    hub.clear_generation_approvals(&generation);

    let (_handle, updates) = manager.handle_disconnect(&generation);
    for (session_id, ctrl) in updates {
        if let Some(track) = sessions
            .values()
            .find(|t| t.binding.session_id == session_id)
        {
            let had_active_work = track.has_active_work();
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::Control,
                Some(ctrl),
                None,
                None,
                None,
                None,
                json!({"disconnected": true}),
            ) {
                sink.emit_envelope(&env);
            }
            if had_active_work {
                sink.notify_background_event(
                    &track.binding.session_id,
                    TaskNoticeKind::RuntimeDisconnected,
                    None,
                );
            }
        }
    }
    sink.refresh_tray();
}

async fn cancel_turn_approvals(
    track: &mut SessionTrack,
    turn_id: &str,
    transport: &JsonRpcTransport,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn CodexEventSink>,
) {
    let to_cancel: Vec<String> = track
        .pending_approvals
        .iter()
        .filter(|(_, entry)| entry.turn_id == turn_id && entry.task_id.is_none())
        .map(|(aid, _)| aid.clone())
        .collect();
    for aid in to_cancel {
        if let Some(entry) = track.pending_approvals.remove(&aid) {
            hub.unregister_approval(&track.binding, &aid);
            let reply = entry.pending.build_cancel();
            let _ = timeout(
                Duration::from_secs(2),
                send_rpc_response(transport, &entry.pending.request_id, &reply),
            )
            .await;
            let (ctrl, drained) = manager.apply_change(&track.binding, Change::Resolve(&aid));
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::ApprovalResolved,
                ctrl,
                Some(entry.turn_id),
                None,
                entry.task_id,
                Some(aid.clone()),
                json!({"approvalResolved": {"id": aid, "outcome": "cancelled", "label": "Cancelled"}}),
            ) {
                sink.emit_envelope(&env);
            }
        }
    }
}

fn expire_approvals_matching<F>(
    track: &mut SessionTrack,
    predicate: F,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn CodexEventSink>,
) where
    F: Fn(&PendingApprovalEntry) -> bool,
{
    let to_expire: Vec<String> = track
        .pending_approvals
        .iter()
        .filter(|(_, entry)| predicate(entry))
        .map(|(aid, _)| aid.clone())
        .collect();
    for aid in to_expire {
        if let Some(entry) = track.pending_approvals.remove(&aid) {
            hub.unregister_approval(&track.binding, &aid);
            let (ctrl, drained) = manager.apply_change(&track.binding, Change::Resolve(&aid));
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::ApprovalResolved,
                ctrl,
                Some(entry.turn_id),
                None,
                entry.task_id,
                Some(aid.clone()),
                json!({"approvalResolved": {"id": aid, "outcome": "expired", "label": "Expired"}}),
            ) {
                sink.emit_envelope(&env);
            }
        }
    }
}

async fn send_rpc_response(
    transport: &JsonRpcTransport,
    request_id: &Value,
    reply_msg: &Value,
) -> std::result::Result<(), TransportError> {
    if let Some(err) = reply_msg.get("error").filter(|v| !v.is_null()) {
        let code = err["code"].as_i64().unwrap_or(-32601);
        let msg = err["message"]
            .as_str()
            .unwrap_or("Unsupported client request");
        transport.reply_error(request_id.clone(), code, msg).await
    } else {
        transport
            .reply_result(request_id.clone(), reply_msg["result"].clone())
            .await
    }
}

async fn handle_approval_delivery(
    delivery: ApprovalDelivery,
    sessions: &mut HashMap<String, SessionTrack>,
    transport: &JsonRpcTransport,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn CodexEventSink>,
) {
    let mut found: Option<(String, String)> = None;
    for (nid, track) in sessions.iter() {
        if track.binding.session_id == delivery.session_id
            && track.pending_approvals.contains_key(&delivery.approval_id)
        {
            found = Some((nid.clone(), delivery.approval_id.clone()));
            break;
        }
    }
    let Some((nid, aid)) = found else {
        let _ = delivery
            .ack
            .send(Err("Approval request has already been resolved or expired".into()));
        return;
    };
    let track = sessions.get_mut(&nid).unwrap();
    let Some(entry) = track.pending_approvals.get(&aid) else {
        let _ = delivery
            .ack
            .send(Err("Approval request has already been resolved or expired".into()));
        return;
    };
    let Some((reply_msg, outcome, selected_kind, label)) =
        entry.pending.build_reply(&delivery.option_id)
    else {
        let _ = delivery.ack.send(Err("Unsupported approval option".into()));
        return;
    };

    if let Err(err) = send_rpc_response(transport, &entry.pending.request_id, &reply_msg).await {
        let _ = delivery
            .ack
            .send(Err(format!("Failed to deliver approval reply: {err}")));
        return;
    }

    let entry = track.pending_approvals.remove(&aid).unwrap();
    hub.unregister_approval(&track.binding, &aid);
    let (ctrl, drained) = manager.apply_change(&track.binding, Change::Resolve(&aid));
    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);

    if let Some(env) = hub.publish(
        &track.binding,
        SessionEventKind::ApprovalResolved,
        ctrl,
        Some(entry.turn_id),
        None,
        entry.task_id,
        Some(aid.clone()),
        json!({
            "approvalResolved": {
                "id": aid,
                "outcome": outcome,
                "selectedKind": selected_kind,
                "label": label,
            }
        }),
    ) {
        sink.emit_envelope(&env);
    }
    sink.refresh_tray();
    let _ = delivery.ack.send(Ok(()));
}

async fn handle_server_request(
    req: &ServerRequest,
    sessions: &mut HashMap<String, SessionTrack>,
    next_approval_seq: &mut u64,
    transport: &JsonRpcTransport,
    approval_tx: &mpsc::Sender<ApprovalDelivery>,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn CodexEventSink>,
) {
    let thread_id = req.params["threadId"].as_str().unwrap_or_default();

    // 1. 优先判断是父线程前景轮次审批，还是已识别的后台子线程审批（支持跨轮审批 T01）。
    enum Attribution {
        Parent {
            native_id: String,
            turn_id: String,
        },
        SubAgent {
            native_id: String,
            turn_id: String,
            task_id: String,
        },
    }

    let attribution = if let Some(track) = sessions.get(thread_id) {
        match track.active_turn_id.as_deref() {
            Some(active_tid)
                if track.stop_requested_turn.as_deref() != Some(active_tid) =>
            {
                Some(Attribution::Parent {
                    native_id: thread_id.to_owned(),
                    turn_id: active_tid.to_owned(),
                })
            }
            _ => None,
        }
    } else {
        sessions.iter().find_map(|(nid, track)| {
            let sub = track.subagents.get(thread_id)?;
            if track.running_tasks.contains(&sub.task_id) {
                Some(Attribution::SubAgent {
                    native_id: nid.clone(),
                    turn_id: sub.orig_turn_id.clone(),
                    task_id: sub.task_id.clone(),
                })
            } else {
                None
            }
        })
    };

    let Some(attr) = attribution else {
        let reply = deny(&req.raw);
        let _ = send_rpc_response(transport, &req.id, &reply).await;
        return;
    };

    let (native_id, turn_id, task_id, owner) = match attr {
        Attribution::Parent { native_id, turn_id } => {
            (native_id, turn_id.clone(), None, Owner::Turn(turn_id))
        }
        Attribution::SubAgent {
            native_id,
            turn_id,
            task_id,
        } => (
            native_id,
            turn_id,
            Some(task_id.clone()),
            Owner::Task(task_id),
        ),
    };

    let Some(track) = sessions.get_mut(&native_id) else {
        let reply = deny(&req.raw);
        let _ = send_rpc_response(transport, &req.id, &reply).await;
        return;
    };

    *next_approval_seq = next_approval_seq.saturating_add(1);
    let aid = format!("a{}", *next_approval_seq);
    let Some((event, pending)) = approval::parse_request(&req.raw, &aid) else {
        let reply = deny(&req.raw);
        let _ = send_rpc_response(transport, &req.id, &reply).await;
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnActivity,
            None,
            Some(turn_id),
            None,
            task_id,
            None,
            json!({"activity":{"kind":"approval_denied","label":"Permission request denied","detail":req.method}}),
        ) {
            sink.emit_envelope(&env);
        }
        return;
    };

    let (ctrl, drained) = manager.apply_change(&track.binding, Change::Ask(&aid, owner));
    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
    if ctrl.is_none() {
        let reply = deny(&req.raw);
        let _ = send_rpc_response(transport, &req.id, &reply).await;
        return;
    }

    hub.register_approval(&track.binding, &aid, approval_tx.clone());
    track.pending_approvals.insert(
        aid.clone(),
        PendingApprovalEntry {
            turn_id: turn_id.clone(),
            task_id: task_id.clone(),
            pending,
        },
    );

    let approval_detail = crate::notify::extract_approval_detail(&event);
    if let Some(env) = hub.publish(
        &track.binding,
        SessionEventKind::ApprovalRequested,
        ctrl,
        Some(turn_id),
        None,
        task_id,
        Some(aid),
        json!({"approval": event}),
    ) {
        sink.emit_envelope(&env);
    }
    sink.refresh_tray();
    sink.notify_background_event(
        &track.binding.session_id,
        TaskNoticeKind::ApprovalRequested,
        approval_detail.as_deref(),
    );
}

fn project_codex_subagent_notification(
    notif: &Notification,
    incoming_thread: &str,
    subagent_hub: &SubAgentHub,
    sink: &Arc<dyn CodexEventSink>,
) {
    let method = notif.method.as_str();
    let p = &notif.params;
    let turn_id = p["turn"]["id"]
        .as_str()
        .or_else(|| p["turnId"].as_str())
        .filter(|s| !s.is_empty());

    if method == "turn/started" {
        let tid = turn_id.unwrap_or("sub-turn");
        for env in subagent_hub.ingest_turn_started(ID, incoming_thread, tid, None, now_ms()) {
            sink.emit_subagent(&env);
        }
        return;
    }

    if method == "turn/completed" {
        let t = &p["turn"];
        let status_str = t["status"].as_str().unwrap_or("completed");
        let stopped = status_str == "interrupted";
        let error = if status_str == "completed" || stopped {
            None
        } else {
            Some(
                t["error"]["message"]
                    .as_str()
                    .unwrap_or("Generation failed"),
            )
        };
        for env in
            subagent_hub.ingest_turn_finished(ID, incoming_thread, turn_id, stopped, error, now_ms())
        {
            sink.emit_subagent(&env);
        }
        return;
    }

    if let Some(ev) = activity(&notif.raw) {
        let envs = if ev.get("boundary").is_some() || ev.get("snapshot").is_some() {
            subagent_hub.ingest_delta(ID, incoming_thread, turn_id, ev)
        } else {
            subagent_hub.ingest_activity(ID, incoming_thread, turn_id, ev)
        };
        for env in envs {
            sink.emit_subagent(&env);
        }
    }

    if let Some(s) = delta(&notif.raw) {
        for env in subagent_hub.ingest_delta(
            ID,
            incoming_thread,
            turn_id,
            json!({"delta": s, "messageId": p["itemId"]}),
        ) {
            sink.emit_subagent(&env);
        }
    }
}

fn handle_notification(
    notif: &Notification,
    sessions: &mut HashMap<String, SessionTrack>,
    transport: &JsonRpcTransport,
    cmd_tx: &mpsc::UnboundedSender<DriverCmd>,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    subagent_hub: &SubAgentHub,
    sink: &Arc<dyn CodexEventSink>,
) {
    let method = notif.method.as_str();
    let p = &notif.params;

    // 1. 账户级限额通知不绑定具体 threadId：直接更新缓存并广播给任意已注册 hub 的受管会话。
    if method == "account/rateLimits/updated" {
        let snap = usage::parse_codex_rate_limits(p, usage::now_ms());
        if !snap["groups"].as_array().is_none_or(|g| g.is_empty()) {
            sink.on_rate_limits(&snap);
            if let Some(env) = sessions.values().find_map(|track| {
                hub.publish(
                    &track.binding,
                    SessionEventKind::RateLimits,
                    None,
                    None,
                    None,
                    None,
                    None,
                    json!({"rateLimits": snap}),
                )
            }) {
                sink.emit_envelope(&env);
            }
        }
        return;
    }

    // 2. 服务端主动结算挂起审批（serverRequest/resolved）：按 requestId 在所有会话中匹配（含跨轮审批）。
    if method == "serverRequest/resolved" {
        let rid = &p["requestId"];
        for track in sessions.values_mut() {
            expire_approvals_matching(
                track,
                |entry| approval::matches_request_id(&entry.pending.request_id, rid),
                manager,
                hub,
                sink,
            );
        }
        sink.refresh_tray();
        return;
    }

    let Some(incoming_thread) = p["threadId"].as_str().filter(|s| !s.is_empty()) else {
        return;
    };

    // 3. 若 threadId 属于某个父会话的子线程，分流至对应子 Agent 卡片（跨轮安全 T03）。
    if !sessions.contains_key(incoming_thread) {
        let parent_nid = sessions
            .iter()
            .find(|(_, track)| track.subagents.contains_key(incoming_thread))
            .map(|(nid, _)| nid.clone());
        let Some(parent_nid) = parent_nid else {
            return;
        };
        // 将子线程完整原始通知（含正文增量、思考与工具细节）分流到独立 SubAgentHub 投影，绝不污染父会话轮次。
        project_codex_subagent_notification(notif, incoming_thread, subagent_hub, sink);

        let track = sessions.get_mut(&parent_nid).unwrap();
        let (task_id, orig_turn_id, path) = {
            let need_fresh_run = method == "turn/started"
                && track
                    .subagents
                    .get(incoming_thread)
                    .is_some_and(|s| s.terminal);
            if need_fresh_run {
                track.subagent_run_seq = track.subagent_run_seq.saturating_add(1);
                let fresh_id = format!("sub:{incoming_thread}#{}", track.subagent_run_seq);
                let anchor = track
                    .active_turn_id
                    .clone()
                    .or_else(|| track.last_turn_id.clone());
                if let Some(entry) = track.subagents.get_mut(incoming_thread) {
                    entry.task_id = fresh_id;
                    if let Some(tid) = anchor {
                        entry.orig_turn_id = tid;
                    }
                    entry.terminal = false;
                }
            }
            let Some(entry) = track.subagents.get(incoming_thread) else {
                return;
            };
            (
                entry.task_id.clone(),
                entry.orig_turn_id.clone(),
                entry.path.clone(),
            )
        };
        let Some(mut ev) = subagent_stream_event(
            &notif.raw,
            incoming_thread,
            &path,
            &mut track.subagent_msgs,
        ) else {
            return;
        };
        if let Some(obj) = ev.get_mut("activity").and_then(Value::as_object_mut) {
            obj.insert("id".into(), json!(task_id));
            obj.insert("background".into(), json!(true));
        }

        let mut ctrl = None;
        let mut notify_kind: Option<TaskNoticeKind> = None;
        if method == "turn/started" {
            let (c, drained) = manager.apply_change(
                &track.binding,
                Change::Task(&task_id, &orig_turn_id, TaskStatus::Running),
            );
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if c.is_some() {
                track.running_tasks.insert(task_id.clone());
            }
            ctrl = c;
        } else if method == "turn/completed" {
            let status = match p["turn"]["status"].as_str().unwrap_or("completed") {
                "interrupted" => TaskStatus::Cancelled,
                "failed" => TaskStatus::Failed,
                _ => TaskStatus::Completed,
            };
            track.running_tasks.remove(&task_id);
            if let Some(entry) = track.subagents.get_mut(incoming_thread) {
                entry.terminal = true;
            }
            expire_approvals_matching(
                track,
                |entry| entry.task_id.as_deref() == Some(task_id.as_str()),
                manager,
                hub,
                sink,
            );
            let (c, drained) = manager.apply_change(
                &track.binding,
                Change::Task(&task_id, &orig_turn_id, status),
            );
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            ctrl = c;
            if track.active_turn_id.is_none() {
                notify_kind = match status {
                    TaskStatus::Failed => Some(TaskNoticeKind::BackgroundTaskFailed),
                    TaskStatus::Completed => Some(TaskNoticeKind::BackgroundTaskCompleted),
                    _ => None,
                };
            }
        }

        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TaskUpdated,
            ctrl,
            Some(orig_turn_id),
            None,
            Some(task_id),
            None,
            ev,
        ) {
            sink.emit_envelope(&env);
        }
        if method == "turn/completed" || method == "turn/started" {
            sink.refresh_tray();
        }
        if let Some(kind) = notify_kind {
            sink.notify_background_event(&track.binding.session_id, kind, None);
        }
        return;
    }

    // 4. 父线程通知处理。
    let Some(track) = sessions.get_mut(incoming_thread) else {
        return;
    };

    // 4a. 上下文用量与压缩不依赖当前前景轮次是否活跃。
    if method == "thread/tokenUsage/updated" {
        if let Some(cu) = usage::parse_codex_context_usage(&notif.raw, usage::now_ms()) {
            sink.on_context_usage(&track.native_id, &cu);
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::ContextUsage,
                None,
                track.active_turn_id.clone(),
                None,
                None,
                None,
                json!({"contextUsage": cu}),
            ) {
                sink.emit_envelope(&env);
            }
        }
        return;
    }
    if method == "context/compacted" {
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::ContextUsage,
            None,
            track.active_turn_id.clone(),
            None,
            None,
            None,
            json!({"contextCompacted": true}),
        ) {
            sink.emit_envelope(&env);
        }
        return;
    }

    // 4b. subAgentActivity 必须先于前景轮次过滤处理，确保主轮结束后或追问后到达的子任务终态仍能回写原轮。
    if matches!(method, "item/started" | "item/completed")
        && p["item"]["type"].as_str() == Some("subAgentActivity")
    {
        let item = &p["item"];
        let tid = item["agentThreadId"].as_str().unwrap_or_default();
        if !tid.is_empty() {
            let path = item["agentPath"].as_str().unwrap_or_default().to_owned();
            let act_kind = item["kind"].as_str().unwrap_or_default();
            let status = subagent_task_status(
                act_kind,
                item["status"].as_str(),
                method == "item/started",
            );
            let sub_model = item["model"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let sub_effort = item["reasoningEffort"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let sub_prompt = item["prompt"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            subagent_hub.register_child(ID, tid, sub_model, sub_effort, sub_prompt);
            if is_terminal_status(status) {
                let status_str = match status {
                    TaskStatus::Failed => "failed",
                    TaskStatus::Cancelled => "stopped",
                    _ => "completed",
                };
                for env in subagent_hub.ingest_status(ID, tid, status_str, false, None) {
                    sink.emit_subagent(&env);
                }
            }
            let (task_id, orig_turn_id) = if let Some(existing) = track.subagents.get_mut(tid) {
                if !path.is_empty() {
                    existing.path = path;
                }
                if existing.terminal && status == TaskStatus::Running {
                    track.subagent_run_seq = track.subagent_run_seq.saturating_add(1);
                    existing.task_id = format!("sub:{tid}#{}", track.subagent_run_seq);
                    if let Some(anchor) = track
                        .active_turn_id
                        .clone()
                        .or_else(|| track.last_turn_id.clone())
                    {
                        existing.orig_turn_id = anchor;
                    }
                    existing.terminal = false;
                }
                (existing.task_id.clone(), existing.orig_turn_id.clone())
            } else if let Some(anchor) = track
                .active_turn_id
                .clone()
                .or_else(|| track.last_turn_id.clone())
            {
                let initial_task_id = format!("sub:{tid}");
                track.subagents.insert(
                    tid.to_owned(),
                    SubAgentEntry {
                        task_id: initial_task_id.clone(),
                        orig_turn_id: anchor.clone(),
                        path,
                        terminal: false,
                    },
                );
                (initial_task_id, anchor)
            } else {
                return;
            };
            if method == "item/started" && act_kind == "started" {
                track.subagent_msgs.remove(tid);
            }
            let (ctrl, drained) = manager.apply_change(
                &track.binding,
                Change::Task(&task_id, &orig_turn_id, status),
            );
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if status == TaskStatus::Running {
                if ctrl.is_some() {
                    track.running_tasks.insert(task_id.clone());
                }
            } else if is_terminal_status(status) {
                track.running_tasks.remove(&task_id);
                if let Some(entry) = track.subagents.get_mut(tid) {
                    entry.terminal = true;
                }
                expire_approvals_matching(
                    track,
                    |entry| entry.task_id.as_deref() == Some(task_id.as_str()),
                    manager,
                    hub,
                    sink,
                );
            }

            if let Some(mut ev) = activity(&notif.raw) {
                if let Some(obj) = ev.get_mut("activity").and_then(Value::as_object_mut) {
                    obj.insert("id".into(), json!(task_id));
                    obj.insert("background".into(), json!(true));
                }
                if let Some(env) = hub.publish(
                    &track.binding,
                    SessionEventKind::TaskUpdated,
                    ctrl,
                    Some(orig_turn_id),
                    None,
                    Some(task_id),
                    None,
                    ev,
                ) {
                    sink.emit_envelope(&env);
                }
            }
            sink.refresh_tray();
            return;
        }
    }

    // 4c. 轮次开始与结束。
    if method == "turn/started" {
        let Some(turn_id) = p["turn"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            return;
        };
        let pending = track.pending_send.take();
        let (request_id, question, auto_turn) = match pending {
            Some(info) => (Some(info.request_id), info.question, false),
            None => (None, String::new(), true),
        };
        track.active_turn_id = Some(turn_id.clone());
        track.last_turn_id = Some(turn_id.clone());
        track.stop_requested_turn = None;

        let (ctrl, drained) = manager.apply_change(
            &track.binding,
            Change::Start(&turn_id, request_id.as_deref()),
        );
        ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);

        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnStarted,
            ctrl,
            Some(turn_id.clone()),
            request_id,
            None,
            None,
            json!({
                "question": question,
                "auto": auto_turn,
                "started": now_ms(),
                "steerTurnId": turn_id,
            }),
        ) {
            sink.emit_envelope(&env);
        }
        sink.refresh_tray();

        // 若用户在 turn/started 到达前已点击停止，此刻立即异步发出 turn/interrupt；失败时恢复可重试状态。
        if track.stop_requested_before_start {
            track.stop_requested_before_start = false;
            track.stop_requested_turn = Some(turn_id.clone());
            let transport_clone = transport.clone();
            let cmd_tx_clone = cmd_tx.clone();
            let nid = track.native_id.clone();
            tokio::spawn(async move {
                if transport_clone
                    .call(
                        "turn/interrupt",
                        json!({"threadId": nid, "turnId": turn_id}),
                        STOP_TIMEOUT,
                    )
                    .await
                    .is_err()
                {
                    let _ = cmd_tx_clone.send(DriverCmd::ClearStopRequested {
                        native_id: nid,
                        turn_id,
                    });
                }
            });
        }
        return;
    }

    if method == "turn/completed" {
        let t = &p["turn"];
        let incoming_tid = t["id"]
            .as_str()
            .or_else(|| p["turnId"].as_str())
            .map(str::to_owned);
        let Some(active_tid) = track.active_turn_id.clone() else {
            return;
        };
        if incoming_tid.as_deref().is_some_and(|id| id != active_tid) {
            // 迟到旧轮终态不得结束新轮（T05）。
            return;
        }
        let status_str = t["status"].as_str().unwrap_or("completed");
        let stopped = status_str == "interrupted";
        let error = if status_str == "completed" || stopped {
            None
        } else {
            Some(
                t["error"]["message"]
                    .as_str()
                    .unwrap_or("Generation failed")
                    .to_owned(),
            )
        };

        track.active_turn_id = None;
        track.stop_requested_turn = None;
        track.stop_requested_before_start = false;

        // 仅清理当前前景轮次级审批，保留后台子线程跨轮审批。
        expire_approvals_matching(
            track,
            |entry| entry.turn_id == active_tid && entry.task_id.is_none(),
            manager,
            hub,
            sink,
        );

        let (ctrl, drained) = manager.apply_change(&track.binding, Change::Finish(&active_tid));
        ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);

        let mut payload = json!({
            "stopped": stopped,
            "ended": now_ms(),
        });
        if let Some(ref err) = error {
            payload["error"] = json!(err);
        }
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnFinished,
            ctrl,
            Some(active_tid),
            None,
            None,
            None,
            payload,
        ) {
            sink.emit_envelope(&env);
        }
        sink.on_turn_finished(&track.native_id);
        sink.refresh_tray();
        if !stopped {
            sink.notify_background_event(
                &track.binding.session_id,
                if error.is_some() {
                    TaskNoticeKind::TurnFailed
                } else {
                    TaskNoticeKind::TurnCompleted
                },
                error.as_deref(),
            );
        }
        return;
    }

    // 4d. 前景轮次内容流：仅在当前活动轮次匹配时归约。
    let Some(active_tid) = track.active_turn_id.clone() else {
        return;
    };
    if let Some(incoming_tid) = p["turnId"].as_str().or(p["turn"]["id"].as_str()) {
        if incoming_tid != active_tid {
            return;
        }
    }

    if let Some(ev) = activity(&notif.raw) {
        if ev.get("boundary").is_some() || ev.get("snapshot").is_some() {
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::TurnDelta,
                None,
                Some(active_tid.clone()),
                None,
                None,
                None,
                ev,
            ) {
                sink.emit_envelope(&env);
            }
        } else if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnActivity,
            None,
            Some(active_tid.clone()),
            None,
            None,
            None,
            ev,
        ) {
            sink.emit_envelope(&env);
        }
    }

    if let Some(s) = delta(&notif.raw) {
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnDelta,
            None,
            Some(active_tid),
            None,
            None,
            None,
            json!({"delta": s, "messageId": p["itemId"]}),
        ) {
            sink.emit_envelope(&env);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[derive(Default)]
    struct TestSink {
        envelopes: Mutex<Vec<SessionEventEnvelope>>,
        committed: Mutex<Vec<(String, String)>>,
        finished_natives: Mutex<Vec<String>>,
        rate_limits: Mutex<Vec<Value>>,
        context_usages: Mutex<Vec<(String, Value)>>,
        notifications: Mutex<Vec<(String, TaskNoticeKind, Option<String>)>>,
    }

    impl CodexEventSink for TestSink {
        fn emit_envelope(&self, envelope: &SessionEventEnvelope) {
            self.envelopes.lock().unwrap().push(envelope.clone());
        }
        fn on_session_committed(&self, session_id: &str, native_id: &str) {
            self.committed
                .lock()
                .unwrap()
                .push((session_id.to_owned(), native_id.to_owned()));
        }
        fn on_context_usage(&self, native_id: &str, context_usage: &Value) {
            self.context_usages
                .lock()
                .unwrap()
                .push((native_id.to_owned(), context_usage.clone()));
        }
        fn on_rate_limits(&self, snapshot: &Value) {
            self.rate_limits.lock().unwrap().push(snapshot.clone());
        }
        fn on_turn_finished(&self, native_id: &str) {
            self.finished_natives
                .lock()
                .unwrap()
                .push(native_id.to_owned());
        }
        fn refresh_tray(&self) {}
        fn notify_background_event(
            &self,
            session_id: &str,
            kind: TaskNoticeKind,
            detail: Option<&str>,
        ) {
            self.notifications
                .lock()
                .unwrap()
                .push((session_id.to_owned(), kind, detail.map(str::to_owned)));
        }
    }

    async fn send_line(w: &mut (impl AsyncWriteExt + Unpin), val: Value) {
        let mut s = val.to_string();
        s.push('\n');
        w.write_all(s.as_bytes()).await.unwrap();
        w.flush().await.unwrap();
    }

    fn make_key(workspace: &str) -> RuntimeKey {
        RuntimeKey {
            agent: ID.into(),
            workspace: workspace.into(),
            profile: None,
            policy_scope: None,
            manual_path: None,
            proxy: None,
        }
    }

    async fn wait_for<F>(mut cond: F)
    where
        F: FnMut() -> bool,
    {
        for _ in 0..150 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition timed out");
    }

    #[tokio::test]
    async fn codex_subagent_survives_main_turn_and_follow_up_routes_to_orig_turn() {
        let (c_in, s_in) = duplex(16384);
        let (mut s_out, c_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(c_in, c_out, TransportConfig::default());

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        let _gen = rt
            .attach_instance(
                make_key("proj-a"),
                transport,
                streams,
                None,
                mgr.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(s_in).lines();

            // 1. thread/start
            let req1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req1["method"], "thread/start");
            send_line(
                &mut s_out,
                json!({
                    "id": req1["id"],
                    "result": {
                        "thread": {"id": "th-main"},
                        "sandbox": {"type": "readOnly"},
                        "approvalPolicy": "on-request",
                        "approvalsReviewer": "user"
                    }
                }),
            )
            .await;

            // 2. turn/start (turn-1)
            let req2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req2["method"], "turn/start");
            send_line(&mut s_out, json!({"id": req2["id"], "result": {"turn": {"id": "turn-1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-main", "turn": {"id": "turn-1"}}})).await;
            send_line(
                &mut s_out,
                json!({
                    "method": "item/started",
                    "params": {
                        "threadId": "th-main",
                        "turnId": "turn-1",
                        "item": {
                            "id": "sa-1",
                            "type": "subAgentActivity",
                            "agentThreadId": "th-child-1",
                            "agentPath": "reviewer/sec",
                            "kind": "started"
                        }
                    }
                }),
            )
            .await;
            send_line(
                &mut s_out,
                json!({"method": "item/agentMessage/delta", "params": {"threadId": "th-main", "turnId": "turn-1", "itemId": "m1", "delta": "PARENT_DONE"}}),
            )
            .await;
            send_line(
                &mut s_out,
                json!({"method": "turn/completed", "params": {"threadId": "th-main", "turn": {"id": "turn-1", "status": "completed"}}}),
            )
            .await;

            // 3. 主轮结束后继续收到追问 turn/start (turn-2)，同时不发 thread/resume 且 stdin 保持打开。
            let req3: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req3["method"], "turn/start");
            assert_eq!(req3["params"]["threadId"], "th-main");
            send_line(&mut s_out, json!({"id": req3["id"], "result": {"turn": {"id": "turn-2"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-main", "turn": {"id": "turn-2"}}})).await;
            send_line(
                &mut s_out,
                json!({"method": "item/agentMessage/delta", "params": {"threadId": "th-main", "turnId": "turn-2", "itemId": "m2", "delta": "FOLLOW_OK"}}),
            )
            .await;
            send_line(
                &mut s_out,
                json!({"method": "turn/completed", "params": {"threadId": "th-main", "turn": {"id": "turn-2", "status": "completed"}}}),
            )
            .await;

            // 4. 追问结束后，原 turn-1 的后台子线程才汇报消息与终态（T03）。
            send_line(
                &mut s_out,
                json!({
                    "method": "item/completed",
                    "params": {
                        "threadId": "th-child-1",
                        "item": {"type": "agentMessage", "text": "CHILD_DONE"}
                    }
                }),
            )
            .await;
            send_line(
                &mut s_out,
                json!({
                    "method": "turn/completed",
                    "params": {"threadId": "th-child-1", "turn": {"id": "c-t1", "status": "completed"}}
                }),
            )
            .await;

            // 保持连接直到测试结束，验证未主动关闭 stdin。
            let _ = tokio::time::sleep(Duration::from_millis(200)).await;
            drop(s_out);
        });

        let choice = json!({"mode": "read-only"});
        let r1 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-c1",
                    project: 0,
                    cwd: Path::new("proj-a"),
                    workspace_key: "proj-a",
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("codex"),
                    request_id: "req-1",
                    text: "start child",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .unwrap();
        assert_eq!(r1.native_id, "th-main");

        // 等待 turn-1 完成，确认后台任务仍在 running 且活跃会话仍计入托盘。
        wait_for(|| {
            hub.snapshot_session("chat-c1")
                .is_some_and(|s| s.turns.len() == 1 && s.turns[0].outcome.as_deref() == Some("completed"))
        })
        .await;
        let snap1 = hub.snapshot_session("chat-c1").unwrap();
        assert_eq!(snap1.turns[0].reply, "PARENT_DONE");
        assert_eq!(snap1.turns[0].blocks[0]["status"], "in_progress");
        assert!(mgr.active_work_session_ids().contains("chat-c1"));

        // 追问 FOLLOW_OK。
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-c1",
                project: 0,
                cwd: Path::new("proj-a"),
                workspace_key: "proj-a",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "req-2",
                text: "follow up",
                choice: &choice,
                images: &[],
            },
        )
        .await
        .unwrap();

        // 等待 turn-2 与子线程均完成，验证子线程更新精准回写 turn-1 且未污染 turn-2。
        wait_for(|| {
            hub.snapshot_session("chat-c1").is_some_and(|s| {
                s.turns.len() == 2
                    && s.turns[1].outcome.as_deref() == Some("completed")
                    && s.turns[0].blocks[0]["status"] == "completed"
            })
        })
        .await;
        let snap2 = hub.snapshot_session("chat-c1").unwrap();
        assert_eq!(snap2.turns[0].blocks[0]["subAgent"]["lastMessage"], "CHILD_DONE");
        assert_eq!(snap2.turns[1].reply, "FOLLOW_OK");
        assert_eq!(snap2.turns[1].blocks.len(), 1);
        assert!(!mgr.active_work_session_ids().contains("chat-c1"));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn codex_cross_turn_subagent_approval_and_server_request_resolved() {
        let (c_in, s_in) = duplex(16384);
        let (mut s_out, c_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(c_in, c_out, TransportConfig::default());

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        let gen = rt
            .attach_instance(
                make_key("proj-b"),
                transport,
                streams,
                None,
                mgr.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(s_in).lines();
            let req1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(
                &mut s_out,
                json!({
                    "id": req1["id"],
                    "result": {
                        "thread": {"id": "th-p"},
                        "sandbox": {"type": "workspaceWrite"},
                        "approvalPolicy": "on-request",
                        "approvalsReviewer": "user"
                    }
                }),
            )
            .await;

            let req2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(&mut s_out, json!({"id": req2["id"], "result": {"turn": {"id": "t1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-p", "turn": {"id": "t1"}}})).await;
            send_line(
                &mut s_out,
                json!({
                    "method": "item/started",
                    "params": {
                        "threadId": "th-p",
                        "turnId": "t1",
                        "item": {
                            "id": "sa-1",
                            "type": "subAgentActivity",
                            "agentThreadId": "th-sub",
                            "agentPath": "worker",
                            "kind": "started"
                        }
                    }
                }),
            )
            .await;
            // 主轮先结束，随后子线程发起跨轮审批！
            send_line(
                &mut s_out,
                json!({"method": "turn/completed", "params": {"threadId": "th-p", "turn": {"id": "t1", "status": "completed"}}}),
            )
            .await;
            send_line(
                &mut s_out,
                json!({
                    "id": "srv-req-1",
                    "method": "item/commandExecution/requestApproval",
                    "params": {"threadId": "th-sub", "command": "cargo test", "reason": "run tests"}
                }),
            )
            .await;

            // 验证客户端答复 decision: "accept"
            let reply1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply1["id"], "srv-req-1");
            assert_eq!(reply1["result"]["decision"], "accept");

            // 再发一条审批并由服务端通过 serverRequest/resolved 主动过期。
            send_line(
                &mut s_out,
                json!({
                    "id": "srv-req-2",
                    "method": "item/fileChange/requestApproval",
                    "params": {"threadId": "th-sub", "reason": "edit file"}
                }),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            send_line(
                &mut s_out,
                json!({"method": "serverRequest/resolved", "params": {"requestId": "srv-req-2"}}),
            )
            .await;

            // 未知线程的审批应被安全拒绝。
            send_line(
                &mut s_out,
                json!({
                    "id": "srv-req-unknown",
                    "method": "item/commandExecution/requestApproval",
                    "params": {"threadId": "th-ghost", "command": "rm -rf /"}
                }),
            )
            .await;
            let reply_unknown: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply_unknown["id"], "srv-req-unknown");
            assert_eq!(reply_unknown["result"]["decision"], "decline");

            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(s_out);
        });

        let choice = json!({"mode": "on-request"});
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-ap",
                project: 0,
                cwd: Path::new("proj-b"),
                workspace_key: "proj-b",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "req-ap",
                text: "run sub",
                choice: &choice,
                images: &[],
            },
        )
        .await
        .unwrap();

        // 等待主轮结束且子线程跨轮审批出现。
        wait_for(|| {
            hub.snapshot_session("chat-ap").is_some_and(|s| {
                s.turns[0].outcome.as_deref() == Some("completed")
                    && s.turns[0]
                        .blocks
                        .iter()
                        .any(|b| b["id"] == "approval:a1" && b["status"] == "pending")
            })
        })
        .await;

        hub.respond_permission("chat-ap", &gen, "a1", "accept")
            .await
            .unwrap();

        // 等待第二条审批出现并被 serverRequest/resolved 置为 expired。
        wait_for(|| {
            hub.snapshot_session("chat-ap").is_some_and(|s| {
                s.turns[0]
                    .blocks
                    .iter()
                    .any(|b| b["id"] == "approval:a2" && b["status"] == "expired")
            })
        })
        .await;

        let notices = sink.notifications.lock().unwrap().clone();
        assert!(
            notices.iter().any(|(sid, kind, _)| {
                sid == "chat-ap" && *kind == TaskNoticeKind::TurnCompleted
            }),
            "expected main turn completion notice, got: {notices:?}"
        );
        assert!(
            notices.iter().any(|(sid, kind, detail)| {
                sid == "chat-ap"
                    && *kind == TaskNoticeKind::ApprovalRequested
                    && detail.as_deref().is_some_and(|d| !d.is_empty())
            }),
            "expected approval notice with detail, got: {notices:?}"
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn codex_permission_readback_mode_switch_and_busy_guard() {
        let (c_in, s_in) = duplex(16384);
        let (mut s_out, c_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(c_in, c_out, TransportConfig::default());

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        let _gen = rt
            .attach_instance(
                make_key("proj-perm"),
                transport,
                streams,
                None,
                mgr.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(s_in).lines();

            // 1. thread/start (read-only)
            let req1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req1["method"], "thread/start");
            send_line(
                &mut s_out,
                json!({
                    "id": req1["id"],
                    "result": {
                        "thread": {"id": "th-perm"},
                        "sandbox": {"type": "readOnly"},
                        "approvalPolicy": "on-request",
                        "approvalsReviewer": "user"
                    }
                }),
            )
            .await;

            // 2. turn/start #1
            let req2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req2["method"], "turn/start");
            assert_eq!(req2["params"]["sandboxPolicy"]["type"], "readOnly");
            send_line(&mut s_out, json!({"id": req2["id"], "result": {"turn": {"id": "t1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-perm", "turn": {"id": "t1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-perm", "turn": {"id": "t1", "status": "completed"}}})).await;

            // 3. 切换权限为 full -> 必须先 thread/unsubscribe 再 thread/resume。
            let req3: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req3["method"], "thread/unsubscribe");
            send_line(&mut s_out, json!({"id": req3["id"], "result": {"status": "unsubscribed"}})).await;

            let req4: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req4["method"], "thread/resume");
            assert_eq!(req4["params"]["sandbox"], "danger-full-access");
            send_line(
                &mut s_out,
                json!({
                    "id": req4["id"],
                    "result": {
                        "thread": {"id": "th-perm"},
                        "sandbox": {"type": "dangerFullAccess"},
                        "approvalPolicy": "never",
                        "approvalsReviewer": "user"
                    }
                }),
            )
            .await;

            // 4. turn/start #2 (带子任务运行中)
            let req5: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(req5["method"], "turn/start");
            assert_eq!(req5["params"]["sandboxPolicy"]["type"], "dangerFullAccess");
            send_line(&mut s_out, json!({"id": req5["id"], "result": {"turn": {"id": "t2"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-perm", "turn": {"id": "t2"}}})).await;
            send_line(
                &mut s_out,
                json!({
                    "method": "item/started",
                    "params": {
                        "threadId": "th-perm",
                        "turnId": "t2",
                        "item": {
                            "id": "sa-busy",
                            "type": "subAgentActivity",
                            "agentThreadId": "th-busy-sub",
                            "agentPath": "worker",
                            "kind": "started"
                        }
                    }
                }),
            )
            .await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-perm", "turn": {"id": "t2", "status": "completed"}}})).await;

            tokio::time::sleep(Duration::from_millis(120)).await;
            drop(s_out);
        });

        let ro = json!({"mode": "read-only"});
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-perm",
                project: 0,
                cwd: Path::new("proj-perm"),
                workspace_key: "proj-perm",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "r1",
                text: "first",
                choice: &ro,
                images: &[],
            },
        )
        .await
        .unwrap();

        wait_for(|| {
            hub.snapshot_session("chat-perm")
                .is_some_and(|s| s.turns.len() == 1 && s.turns[0].outcome.as_deref() == Some("completed"))
        })
        .await;

        let full = json!({"mode": "full"});
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-perm",
                project: 0,
                cwd: Path::new("proj-perm"),
                workspace_key: "proj-perm",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "r2",
                text: "second",
                choice: &full,
                images: &[],
            },
        )
        .await
        .unwrap();

        wait_for(|| {
            hub.snapshot_session("chat-perm")
                .is_some_and(|s| s.turns.len() == 2 && s.turns[1].outcome.as_deref() == Some("completed"))
        })
        .await;

        // 有后台子任务运行时切换权限模式必须被明确拒绝，防止静音降级或误杀子线程。
        let err = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-perm",
                    project: 0,
                    cwd: Path::new("proj-perm"),
                    workspace_key: "proj-perm",
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("codex"),
                    request_id: "r3",
                    text: "switch while busy",
                    choice: &ro,
                    images: &[],
                },
            )
            .await
            .err()
            .unwrap();
        assert!(err.contains("CREEL_ERR:PERMISSION_CHANGE_BUSY"), "got: {err}");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn codex_steer_stop_before_turn_started_and_eof_disconnect() {
        let (c_in, s_in) = duplex(16384);
        let (mut s_out, c_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(c_in, c_out, TransportConfig::default());

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        let gen = rt
            .attach_instance(
                make_key("proj-steer"),
                transport,
                streams,
                None,
                mgr.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(s_in).lines();

            let req1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(
                &mut s_out,
                json!({
                    "id": req1["id"],
                    "result": {
                        "thread": {"id": "th-s"},
                        "sandbox": {"type": "readOnly"},
                        "approvalPolicy": "on-request",
                        "approvalsReviewer": "user"
                    }
                }),
            )
            .await;

            // turn-1: 演示 steer 与 plan
            let req2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(&mut s_out, json!({"id": req2["id"], "result": {"turn": {"id": "t1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-s", "turn": {"id": "t1"}}})).await;
            send_line(
                &mut s_out,
                json!({
                    "method": "turn/plan/updated",
                    "params": {
                        "threadId": "th-s",
                        "turnId": "t1",
                        "plan": [{"step": "Check code", "status": "inProgress"}]
                    }
                }),
            )
            .await;

            let steer_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(steer_req["method"], "turn/steer");
            assert_eq!(steer_req["params"]["expectedTurnId"], "t1");
            send_line(&mut s_out, json!({"id": steer_req["id"], "result": {"turnId": "t1"}})).await;

            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-s", "turn": {"id": "t1", "status": "completed"}}})).await;

            // turn-2: 演示 turn/started 到达前点击 stop -> 延迟发出 turn/interrupt。
            let req3: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(&mut s_out, json!({"id": req3["id"], "result": {"turn": {"id": "t2"}}})).await;
            tokio::time::sleep(Duration::from_millis(60)).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-s", "turn": {"id": "t2"}}})).await;

            let intr_req: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(intr_req["method"], "turn/interrupt");
            assert_eq!(intr_req["params"]["turnId"], "t2");
            send_line(&mut s_out, json!({"id": intr_req["id"], "result": {}})).await;
            // 启动一个后台子任务后再断开 EOF，验证 T07 断连置 unknown。
            send_line(
                &mut s_out,
                json!({
                    "method": "item/started",
                    "params": {
                        "threadId": "th-s",
                        "turnId": "t2",
                        "item": {
                            "id": "sa-eof",
                            "type": "subAgentActivity",
                            "agentThreadId": "th-sub-eof",
                            "agentPath": "bg",
                            "kind": "started"
                        }
                    }
                }),
            )
            .await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-s", "turn": {"id": "t2", "status": "interrupted"}}})).await;
            tokio::time::sleep(Duration::from_millis(40)).await;
            // 突然关闭 stdout -> EOF 断连。
            drop(s_out);
        });

        let choice = json!({"mode": "read-only"});
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-st",
                project: 0,
                cwd: Path::new("proj-steer"),
                workspace_key: "proj-steer",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "rs1",
                text: "hello",
                choice: &choice,
                images: &[],
            },
        )
        .await
        .unwrap();

        wait_for(|| {
            hub.snapshot_session("chat-st")
                .is_some_and(|s| s.turns.len() == 1 && s.turns[0].steer_turn_id.as_deref() == Some("t1"))
        })
        .await;

        rt.steer(&mgr, &hub, sink.clone(), "chat-st", &gen, "t1", "focus tests")
            .await
            .unwrap();

        wait_for(|| {
            hub.snapshot_session("chat-st")
                .is_some_and(|s| s.turns[0].outcome.as_deref() == Some("completed"))
        })
        .await;
        let snap1 = hub.snapshot_session("chat-st").unwrap();
        assert_eq!(snap1.turns[0].guidance, vec!["focus tests".to_owned()]);
        assert_eq!(snap1.turns[0].plan.as_ref().unwrap()["steps"][0]["status"], "completed");

        // 发第二轮后在 turn/started 到达前立刻 stop()。
        rt.send(
            &mgr,
            &hub,
            sink.clone(),
            ManagedSendParams {
                session_id: "chat-st",
                project: 0,
                cwd: Path::new("proj-steer"),
                workspace_key: "proj-steer",
                is_no_project: false,
                existing_native: None,
                manual_path: None,
                source: Some("codex"),
                request_id: "rs2",
                text: "cancel early",
                choice: &choice,
                images: &[],
            },
        )
        .await
        .unwrap();

        let stop_res = rt.stop(&mgr, "chat-st", &gen).await.unwrap();
        assert_eq!(stop_res, "sent");

        // 等待断连后，t2 为 stopped 且后台任务标记为 unknown。
        wait_for(|| {
            hub.snapshot_session("chat-st")
                .is_some_and(|s| s.control["control"]["disconnected"] == true)
        })
        .await;
        let snap_end = hub.snapshot_session("chat-st").unwrap();
        assert_eq!(snap_end.turns[1].outcome.as_deref(), Some("stopped"));
        assert_eq!(snap_end.turns[1].blocks[0]["status"], "unknown");

        // 核对通知：t1 完成通知 1 次，t2 手动停止不通知，但因后台任务仍在运行断连应通知 RuntimeDisconnected。
        let notices = sink.notifications.lock().unwrap().clone();
        assert_eq!(
            notices
                .iter()
                .filter(|(sid, kind, _)| sid == "chat-st" && *kind == TaskNoticeKind::TurnCompleted)
                .count(),
            1,
            "stopped turn must not emit TurnCompleted, got: {notices:?}"
        );
        assert!(
            notices.iter().any(|(sid, kind, _)| {
                sid == "chat-st" && *kind == TaskNoticeKind::RuntimeDisconnected
            }),
            "disconnect while background task running must emit RuntimeDisconnected, got: {notices:?}"
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn codex_shared_instance_isolates_approvals_recovers_mode_failure_and_reuses_subagent() {
        let (c_in, s_in) = duplex(32768);
        let (mut s_out, c_out) = duplex(32768);
        let (transport, streams) = JsonRpcTransport::spawn(c_in, c_out, TransportConfig::default());

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        let gen = rt
            .attach_instance(
                make_key("proj-shared"),
                transport,
                streams,
                None,
                mgr.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(s_in).lines();

            // Session A: thread/start + turn/start + approval req-A
            let a_start: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(a_start["method"], "thread/start");
            send_line(&mut s_out, json!({"id": a_start["id"], "result": {"thread": {"id": "th-A"}, "sandbox": {"type": "readOnly"}, "approvalPolicy": "on-request", "approvalsReviewer": "user"}})).await;
            let a_turn: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(&mut s_out, json!({"id": a_turn["id"], "result": {"turn": {"id": "ta1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-A", "turn": {"id": "ta1"}}})).await;
            send_line(&mut s_out, json!({"id": "srv-A", "method": "item/commandExecution/requestApproval", "params": {"threadId": "th-A", "command": "echo A"}})).await;

            // Session B: thread/start + turn/start + approval req-B (同实例双会话)
            let b_start: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(b_start["method"], "thread/start");
            send_line(&mut s_out, json!({"id": b_start["id"], "result": {"thread": {"id": "th-B"}, "sandbox": {"type": "readOnly"}, "approvalPolicy": "on-request", "approvalsReviewer": "user"}})).await;
            let b_turn: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            send_line(&mut s_out, json!({"id": b_turn["id"], "result": {"turn": {"id": "tb1"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-B", "turn": {"id": "tb1"}}})).await;
            send_line(&mut s_out, json!({"id": "srv-B", "method": "item/commandExecution/requestApproval", "params": {"threadId": "th-B", "command": "echo B"}})).await;

            // 先答复 Session B 的审批，确认服务端收到的是 srv-B 而非 srv-A！
            let reply_b: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply_b["id"], "srv-B");
            assert_eq!(reply_b["result"]["decision"], "accept");

            // 结束 A 和 B
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-A", "turn": {"id": "ta1", "status": "completed"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-B", "turn": {"id": "tb1", "status": "completed"}}})).await;

            // Session A 尝试切 full -> unsubscribe 成功但 resume 返回错误权限（触发 PERMISSION_MISMATCH）
            let unsub1: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(unsub1["method"], "thread/unsubscribe");
            send_line(&mut s_out, json!({"id": unsub1["id"], "result": {"status": "unsubscribed"}})).await;
            let res_bad: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(res_bad["method"], "thread/resume");
            send_line(&mut s_out, json!({"id": res_bad["id"], "result": {"thread": {"id": "th-A"}, "sandbox": {"type": "readOnly"}, "approvalPolicy": "on-request", "approvalsReviewer": "user"}})).await;

            // Session A 切回 read-only 重试：因为 confirmed_mode 已失效，必须重新 thread/unsubscribe + thread/resume！
            let unsub2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(unsub2["method"], "thread/unsubscribe");
            send_line(&mut s_out, json!({"id": unsub2["id"], "result": {"status": "unsubscribed"}})).await;
            let res_ok: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(res_ok["method"], "thread/resume");
            send_line(&mut s_out, json!({"id": res_ok["id"], "result": {"thread": {"id": "th-A"}, "sandbox": {"type": "readOnly"}, "approvalPolicy": "on-request", "approvalsReviewer": "user"}})).await;
            let a_turn2: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(a_turn2["method"], "turn/start");
            send_line(&mut s_out, json!({"id": a_turn2["id"], "result": {"turn": {"id": "ta2"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-A", "turn": {"id": "ta2"}}})).await;

            // 子线程跑完第一轮后被二次复用（send_input），第二轮仍能正常发起并响应审批！
            send_line(&mut s_out, json!({"method": "item/started", "params": {"threadId": "th-A", "turnId": "ta2", "item": {"id": "sa-r", "type": "subAgentActivity", "agentThreadId": "th-reuse", "agentPath": "w", "kind": "started"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-reuse", "turn": {"id": "ct1", "status": "completed"}}})).await;
            send_line(&mut s_out, json!({"method": "turn/completed", "params": {"threadId": "th-A", "turn": {"id": "ta2", "status": "completed"}}})).await;
            // 二次复用同一 th-reuse：
            send_line(&mut s_out, json!({"method": "turn/started", "params": {"threadId": "th-reuse", "turn": {"id": "ct2"}}})).await;
            send_line(&mut s_out, json!({"id": "srv-reuse", "method": "item/commandExecution/requestApproval", "params": {"threadId": "th-reuse", "command": "echo reuse"}})).await;

            let reply_reuse: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(reply_reuse["id"], "srv-reuse");
            assert_eq!(reply_reuse["result"]["decision"], "accept");

            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(s_out);
        });

        let ro = json!({"mode": "read-only"});
        rt.send(&mgr, &hub, sink.clone(), ManagedSendParams {
            session_id: "chat-A", project: 0, cwd: Path::new("proj-shared"), workspace_key: "proj-shared",
            is_no_project: false, existing_native: None, manual_path: None, source: Some("codex"),
            request_id: "ra1", text: "A", choice: &ro, images: &[],
        }).await.unwrap();
        wait_for(|| hub.snapshot_session("chat-A").is_some_and(|s| s.turns.len() == 1 && !s.turns[0].blocks.is_empty())).await;

        rt.send(&mgr, &hub, sink.clone(), ManagedSendParams {
            session_id: "chat-B", project: 0, cwd: Path::new("proj-shared"), workspace_key: "proj-shared",
            is_no_project: false, existing_native: None, manual_path: None, source: Some("codex"),
            request_id: "rb1", text: "B", choice: &ro, images: &[],
        }).await.unwrap();
        wait_for(|| hub.snapshot_session("chat-B").is_some_and(|s| s.turns.len() == 1 && !s.turns[0].blocks.is_empty())).await;

        let aid_a = hub.snapshot_session("chat-A").unwrap().turns[0].blocks[0]["approval"]["id"].as_str().unwrap().to_owned();
        let aid_b = hub.snapshot_session("chat-B").unwrap().turns[0].blocks[0]["approval"]["id"].as_str().unwrap().to_owned();
        assert_ne!(aid_a, aid_b, "同实例多会话审批 ID 不得冲突");
        // 跨会话错误投递必须被拒绝
        assert!(hub.respond_permission("chat-A", &gen, &aid_b, "accept").await.is_err());
        // 正确投递给 chat-B
        hub.respond_permission("chat-B", &gen, &aid_b, "accept").await.unwrap();

        wait_for(|| hub.snapshot_session("chat-A").is_some_and(|s| s.turns[0].outcome.is_some())).await;

        // Session A 切 full 遭遇 PERMISSION_MISMATCH
        let full = json!({"mode": "full"});
        let err = rt.send(&mgr, &hub, sink.clone(), ManagedSendParams {
            session_id: "chat-A", project: 0, cwd: Path::new("proj-shared"), workspace_key: "proj-shared",
            is_no_project: false, existing_native: None, manual_path: None, source: Some("codex"),
            request_id: "ra2", text: "A-full", choice: &full, images: &[],
        }).await.err().unwrap();
        assert!(err.contains("CREEL_ERR:PERMISSION_MISMATCH"));

        // 切回 read-only 必须重新走 thread/resume 并成功发送
        rt.send(&mgr, &hub, sink.clone(), ManagedSendParams {
            session_id: "chat-A", project: 0, cwd: Path::new("proj-shared"), workspace_key: "proj-shared",
            is_no_project: false, existing_native: None, manual_path: None, source: Some("codex"),
            request_id: "ra3", text: "A-ro", choice: &ro, images: &[],
        }).await.unwrap();

        // 等待复用子线程发起第二轮审批并成功答复
        wait_for(|| {
            hub.snapshot_session("chat-A").is_some_and(|s| {
                s.turns.len() == 2
                    && s.turns[1]
                        .blocks
                        .iter()
                        .any(|b| b["kind"] == "approval" && b["status"] == "pending")
            })
        }).await;
        let aid_reuse = hub.snapshot_session("chat-A").unwrap().turns[1]
            .blocks
            .iter()
            .find(|b| b["kind"] == "approval" && b["status"] == "pending")
            .unwrap()["approval"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        hub.respond_permission("chat-A", &gen, &aid_reuse, "accept").await.unwrap();

        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "uses real Codex CLI account quota"]
    async fn live_codex_managed_subagent_followup_and_permission_switch() {
        let dir = std::env::temp_dir().join(format!("creel-live-codex-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let workspace_key = dir.display().to_string().to_lowercase();

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = CodexManagedRuntime::default();

        struct Cleanup {
            mgr: RuntimeManager,
            dir: std::path::PathBuf,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                self.mgr.kill_all_now();
                for _ in 0..20 {
                    if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        let _guard = Cleanup {
            mgr: mgr.clone(),
            dir: dir.clone(),
        };

        let start = std::time::Instant::now();
        let choice_ro = json!({"mode": "read-only", "effort": "low"});
        let prompt1 = "Isolated lifecycle test. Spawn exactly one native background subagent. Its task: without tools or files, list numbers 1 to 500 then say CHILD_DONE. You must immediately reply PARENT_DONE and end your turn WITHOUT waiting. If unavailable say UNSUPPORTED. No shell commands, no file access, no other tools.";

        eprintln!("[live-codex] sending turn 1 (read-only) in {}", dir.display());
        let r1 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-codex-1",
                    project: 0,
                    cwd: &dir,
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("codex"),
                    request_id: "live-req-1",
                    text: prompt1,
                    choice: &choice_ro,
                    images: &[],
                },
            )
            .await
            .expect("turn 1 send failed");
        eprintln!(
            "[live-codex +{:.2}s] turn 1 sent: native_id={} gen={}",
            start.elapsed().as_secs_f64(),
            r1.native_id,
            r1.binding.generation
        );

        // 等待主轮结束（最多 90s）
        let t1_deadline = std::time::Instant::now() + Duration::from_secs(90);
        while std::time::Instant::now() < t1_deadline {
            if let Some(snap) = hub.snapshot_session("live-codex-1") {
                if snap.turns.first().and_then(|t| t.outcome.as_deref()).is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let snap1 = hub.snapshot_session("live-codex-1").expect("missing snap1");
        let t1_outcome = snap1.turns[0].outcome.clone();
        let active_after_t1 = mgr.active_work_session_ids();
        let sub_blocks_t1: Vec<_> = snap1.turns[0]
            .blocks
            .iter()
            .filter(|b| b["kind"] == "subAgent")
            .cloned()
            .collect();
        eprintln!(
            "[live-codex +{:.2}s] turn 1 done: outcome={:?} reply={:?} sub_blocks={} active_sessions={:?}",
            start.elapsed().as_secs_f64(),
            t1_outcome,
            snap1.turns[0].reply.chars().take(120).collect::<String>(),
            sub_blocks_t1.len(),
            active_after_t1
        );
        assert_eq!(t1_outcome.as_deref(), Some("completed"));

        // 立刻追问 FOLLOW_OK（验证常驻复用且不打断后台子线程）
        eprintln!("[live-codex +{:.2}s] sending turn 2 follow-up (same read-only mode)", start.elapsed().as_secs_f64());
        let r2 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-codex-1",
                    project: 0,
                    cwd: &dir,
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: Some(&r1.native_id),
                    manual_path: None,
                    source: Some("codex"),
                    request_id: "live-req-2",
                    text: "Reply only FOLLOW_OK. Do not wait. No tools.",
                    choice: &choice_ro,
                    images: &[],
                },
            )
            .await
            .expect("turn 2 follow-up failed");
        assert_eq!(r2.binding.generation, r1.binding.generation, "must reuse same managed instance");

        // 等待 turn 2 完成，以及若存在后台子线程则等待其完成（最多 120s）
        let t2_deadline = std::time::Instant::now() + Duration::from_secs(120);
        while std::time::Instant::now() < t2_deadline {
            let t2_done = hub
                .snapshot_session("live-codex-1")
                .is_some_and(|s| s.turns.len() >= 2 && s.turns[1].outcome.is_some());
            let still_active = mgr.active_work_session_ids().contains("live-codex-1");
            if t2_done && !still_active {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let snap2 = hub.snapshot_session("live-codex-1").expect("missing snap2");
        eprintln!(
            "[live-codex +{:.2}s] after turn 2 & bg drain: turns={} t2_reply={:?} t1_subagents={:?} active={:?}",
            start.elapsed().as_secs_f64(),
            snap2.turns.len(),
            snap2.turns.get(1).map(|t| &t.reply),
            snap2.turns[0]
                .blocks
                .iter()
                .filter(|b| b["kind"] == "subAgent")
                .map(|b| (b["id"].clone(), b["status"].clone(), b["subAgent"]["state"].clone()))
                .collect::<Vec<_>>(),
            mgr.active_work_session_ids()
        );
        assert!(snap2.turns.len() >= 2);
        assert_eq!(snap2.turns[1].outcome.as_deref(), Some("completed"));
        assert!(snap2.turns[1].reply.contains("FOLLOW_OK"), "unexpected t2 reply: {}", snap2.turns[1].reply);
        assert!(
            !mgr.active_work_session_ids().contains("live-codex-1"),
            "background tasks should be settled before mode switch"
        );

        // 切换权限模式 read-only -> full，验证真机 thread/unsubscribe + thread/resume + confirmed_policy！
        let choice_full = json!({"mode": "full", "effort": "low"});
        eprintln!("[live-codex +{:.2}s] sending turn 3 with permission switch read-only -> full", start.elapsed().as_secs_f64());
        let r3 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-codex-1",
                    project: 0,
                    cwd: &dir,
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: Some(&r1.native_id),
                    manual_path: None,
                    source: Some("codex"),
                    request_id: "live-req-3",
                    text: "Reply only MODE_OK. No tools.",
                    choice: &choice_full,
                    images: &[],
                },
            )
            .await
            .expect("turn 3 permission switch failed");
        assert_eq!(r3.binding.generation, r1.binding.generation);

        let t3_deadline = std::time::Instant::now() + Duration::from_secs(60);
        while std::time::Instant::now() < t3_deadline {
            if hub
                .snapshot_session("live-codex-1")
                .is_some_and(|s| s.turns.len() >= 3 && s.turns[2].outcome.is_some())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let snap3 = hub.snapshot_session("live-codex-1").expect("missing snap3");
        eprintln!(
            "[live-codex +{:.2}s] turn 3 done: outcome={:?} reply={:?}",
            start.elapsed().as_secs_f64(),
            snap3.turns[2].outcome,
            snap3.turns[2].reply
        );
        assert_eq!(snap3.turns[2].outcome.as_deref(), Some("completed"));
        assert!(snap3.turns[2].reply.contains("MODE_OK"), "unexpected t3 reply: {}", snap3.turns[2].reply);
    }
}
