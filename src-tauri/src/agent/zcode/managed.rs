//! M3 ZCode 统一托管运行时接入。
//!
//! 解决主轮结束后释放进程导致后台子 Agent 被连带终止的核心问题：
//! - 通过 `ManagedProcess::spawn_command` + `JsonRpcTransport` + `RuntimeManager` 托管按工作区隔离的常驻 ZCode app-server；
//! - 主轮结束仅收口前景轮次，不关闭连接，后台审查者继续运行并可触发跨轮审批与原生自动汇总轮；
//! - 跨轮 `interaction/requestPermission` 先排空同源入站通知保序，再按显式归属与活跃后台任务判定，无法核实时安全拒绝；
//! - 后台任务状态更新始终按发起时的原始 `turn_id` 回写原轮，追问或自动续轮互不串台；
//! - 轮末 `session/messages` 快照异步拉取并通过命令通道回传，不阻塞单读事件泵；
//! - 单点提交与失败回滚闭环，多轮复用同样校验图片支持并同步模型/推理档位切换。

use super::{
    assets, model_key, node, send_params,
    transcript::{self, Stream},
    v4_subagent, workspace, DEFAULT_MODE, ID, MODES,
};
use crate::{
    agent::{approval, locate_cli, PreparedImage, Result},
    notify::TaskNoticeKind,
    runtime::{
        manager::{DEFAULT_SHUTDOWN_GRACE, RuntimeKey, RuntimeManager, ShutdownHandle},
        process_tree::ManagedProcess,
        session_hub::{
            ApprovalDelivery, SessionEventEnvelope, SessionEventHub, SessionEventKind,
            SessionMetadata, RUNTIME_SESSION_EVENT,
        },
        subagent_hub::{
            SubAgentEventEnvelope, SubAgentEventKind, SubAgentHub, SubAgentOpenResult,
            RUNTIME_SUBAGENT_EVENT,
        },
        transport::{JsonRpcTransport, Notification, ServerRequest, TransportConfig, TransportStreams},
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

const RPC_TIMEOUT: Duration = Duration::from_secs(35);
const SEND_ACK_TIMEOUT: Duration = Duration::from_secs(35);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_TTL: Duration = Duration::from_secs(5 * 60);
const REAP_INTERVAL: Duration = Duration::from_secs(30);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn task_status_from_activity(status: Option<&str>) -> TaskStatus {
    match status {
        Some("in_progress" | "running" | "pending" | "dispatched") => TaskStatus::Running,
        Some("completed" | "success" | "succeeded") => TaskStatus::Completed,
        Some("failed" | "error") => TaskStatus::Failed,
        Some("stopped" | "cancelled" | "canceled") => TaskStatus::Cancelled,
        _ => TaskStatus::Unknown,
    }
}

/// 抽象桌面事件与副作用下沉接口，方便离线测试与桌面生产路径共享同一协议驱动。
pub(crate) trait ZCodeEventSink: Send + Sync + 'static {
    fn emit_envelope(&self, envelope: &SessionEventEnvelope);
    fn emit_subagent(&self, _envelope: &SubAgentEventEnvelope) {}
    fn on_session_committed(&self, session_id: &str, native_id: &str);
    fn on_turn_finished(&self, native_id: &str);
    fn refresh_tray(&self);
    fn notify_background_event(&self, session_id: &str, kind: TaskNoticeKind, detail: Option<&str>);
}

pub(crate) struct TauriZCodeSink {
    app: tauri::AppHandle,
}

impl TauriZCodeSink {
    pub(crate) fn new(app: tauri::AppHandle) -> Arc<Self> {
        Arc::new(Self { app })
    }
}

impl ZCodeEventSink for TauriZCodeSink {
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

    fn on_turn_finished(&self, native_id: &str) {
        let history_cache = self.app.state::<crate::agent::HistoryCache>();
        history_cache.invalidate_session(ID, native_id);
        super::index::schedule(&self.app, true);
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

struct PendingSendInfo {
    request_id: String,
    question: String,
}

struct PendingApprovalEntry {
    request_id: String,
    turn_id: String,
    task_id: Option<String>,
    pending: approval::PendingApproval,
}

struct SessionTrack {
    binding: Binding,
    native_id: String,
    active_turn_id: Option<String>,
    started_message_id: Option<String>,
    stop_requested_turn: Option<String>,
    stream: Stream,
    pending_send: Option<PendingSendInfo>,
    /// `task_id` (parentToolCallId / toolCallId) -> 发起该后台任务的原始 `turn_id`
    task_turns: HashMap<String, String>,
    /// 运行中的后台任务集合，用于跨轮审批归属判定
    running_tasks: HashSet<String>,
    /// `childSessionId` -> `task_id`，用于在多个并发子任务时精准归属跨轮审批
    child_session_tasks: HashMap<String, String>,
    pending_approvals: HashMap<String, PendingApprovalEntry>,
    resolved_request_ids: HashSet<String>,
    next_approval_seq: u64,
}

impl SessionTrack {
    fn has_active_work(&self) -> bool {
        self.active_turn_id.is_some()
            || !self.running_tasks.is_empty()
            || !self.pending_approvals.is_empty()
            || self.pending_send.is_some()
    }
}

enum DriverCmd {
    RegisterSession {
        native_id: String,
        binding: Binding,
        ack: oneshot::Sender<()>,
    },
    UnregisterSession {
        native_id: String,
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
    MarkStopRequested {
        native_id: String,
        turn_id: String,
        ack: oneshot::Sender<()>,
    },
    ClearStopRequested {
        native_id: String,
        turn_id: String,
    },
    ApplyTurnSnapshot {
        native_id: String,
        turn_id: String,
        messages: Vec<Value>,
    },
    WatchV4Subagent {
        creel_sub_id: String,
        topic: String,
        initial_tx: oneshot::Sender<v4_subagent::V4SnapshotView>,
    },
    BindV4SubscriptionId {
        creel_sub_id: String,
        v4_subscription_id: String,
    },
    UnwatchV4Subagent {
        creel_sub_id: String,
    },
}

struct V4Watcher {
    topic: String,
    v4_subscription_id: Option<String>,
    state: v4_subagent::V4ConversationState,
    initial_tx: Option<oneshot::Sender<v4_subagent::V4SnapshotView>>,
}

struct DriverHandle {
    cmd_tx: mpsc::UnboundedSender<DriverCmd>,
}

/// 全局 ZCode 托管运行时入口：连接 `RuntimeManager`、`SessionEventHub` 与各代次事件泵。
#[derive(Clone, Default)]
pub(crate) struct ZCodeManagedRuntime {
    drivers: Arc<Mutex<HashMap<String, DriverHandle>>>,
    session_bindings: Arc<Mutex<HashMap<String, (Binding, String /* native_id */)>>>,
    session_settings: Arc<Mutex<HashMap<String /* native_id */, Value>>>,
    reaper_started: Arc<AtomicBool>,
    subagent_hub: SubAgentHub,
}

impl ZCodeManagedRuntime {
    pub(crate) fn with_subagent_hub(subagent_hub: SubAgentHub) -> Self {
        Self {
            subagent_hub,
            ..Self::default()
        }
    }

    /// 尝试复用父会话已有的受管 ZCode 连接，按需发起 V4 子会话实时订阅。
    /// 若父会话无常驻连接或目标 CLI 不支持 `v4/conversation/subscribe`，返回 `Ok(None)` 以回退只读 `session/messages`。
    pub(crate) async fn subscribe_subagent(
        &self,
        manager: &RuntimeManager,
        parent_session_id: Option<&str>,
        parent_native_id: Option<&str>,
        child_id: &str,
    ) -> Result<Option<SubAgentOpenResult>> {
        let binding = {
            let map = self.session_bindings.lock().unwrap();
            parent_session_id
                .and_then(|sid| map.get(sid).map(|(b, _)| b.clone()))
                .or_else(|| {
                    parent_native_id.and_then(|nid| {
                        map.values()
                            .find(|(_, native)| native == nid)
                            .map(|(b, _)| b.clone())
                    })
                })
        };
        let Some(binding) = binding else {
            return Ok(None);
        };
        let Some(transport) = manager.transport(&binding.generation) else {
            return Ok(None);
        };
        let cmd_tx = {
            let drivers = self.drivers.lock().unwrap();
            drivers
                .get(&binding.generation)
                .map(|h| h.cmd_tx.clone())
        };
        let Some(cmd_tx) = cmd_tx else {
            return Ok(None);
        };

        let topic = format!("conversation/{child_id}");
        let conn_id = format!("creel-{}", binding.generation);
        let v4_sub_holder: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let holder_for_close = v4_sub_holder.clone();
        let transport_for_close = transport.clone();
        let cmd_tx_for_close = cmd_tx.clone();
        let topic_for_close = topic.clone();
        let conn_for_close = conn_id.clone();
        let creel_sub_id_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let creel_id_for_close = creel_sub_id_holder.clone();

        let creel_sub_id = self.subagent_hub.register_subscription(
            ID,
            child_id,
            Some(Box::new(move || {
                let sub_id = creel_id_for_close.lock().unwrap().clone();
                if !sub_id.is_empty() {
                    let _ = cmd_tx_for_close.send(DriverCmd::UnwatchV4Subagent {
                        creel_sub_id: sub_id,
                    });
                }
                if let Some(v4_id) = holder_for_close.lock().unwrap().take() {
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        rt.spawn(async move {
                            let _ = transport_for_close
                                .call(
                                    "v4/conversation/unsubscribe",
                                    json!({
                                        "subscriptionId": v4_id,
                                        "connectionId": conn_for_close,
                                        "topic": topic_for_close,
                                    }),
                                    Duration::from_secs(3),
                                )
                                .await;
                        });
                    }
                }
            })),
        );
        *creel_sub_id_holder.lock().unwrap() = creel_sub_id.clone();

        let (initial_tx, initial_rx) = oneshot::channel();
        if cmd_tx
            .send(DriverCmd::WatchV4Subagent {
                creel_sub_id: creel_sub_id.clone(),
                topic: topic.clone(),
                initial_tx,
            })
            .is_err()
        {
            self.subagent_hub.close(&creel_sub_id);
            return Ok(None);
        }

        let sub_res = transport
            .call(
                "v4/conversation/subscribe",
                json!({
                    "topic": topic,
                    "connectionId": conn_id,
                    "clientMode": "desktop-continuous",
                }),
                Duration::from_secs(6),
            )
            .await;

        let Ok(res) = sub_res else {
            self.subagent_hub.close(&creel_sub_id);
            return Ok(None);
        };

        if let Some(v4_id) = res["ack"]["subscriptionId"]
            .as_str()
            .or_else(|| res["subscriptionId"].as_str())
            .filter(|s| !s.is_empty())
        {
            *v4_sub_holder.lock().unwrap() = Some(v4_id.to_owned());
            let _ = cmd_tx.send(DriverCmd::BindV4SubscriptionId {
                creel_sub_id: creel_sub_id.clone(),
                v4_subscription_id: v4_id.to_owned(),
            });
        }

        match timeout(Duration::from_secs(4), initial_rx).await {
            Ok(Ok(view)) => Ok(Some(SubAgentOpenResult {
                subscription_id: creel_sub_id,
                live: view.live,
                status: view.status,
                model: view.model,
                effort: view.effort,
                turns: view.turns,
                seq: 0,
                notice: view.notice,
            })),
            _ => {
                self.subagent_hub.close(&creel_sub_id);
                Ok(None)
            }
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

impl ZCodeManagedRuntime {
    fn ensure_reaper(&self, manager: RuntimeManager) {
        if self.reaper_started.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let drivers = self.drivers.clone();
            rt.spawn(async move {
                let mut ticker = tokio::time::interval(REAP_INTERVAL);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    ticker.tick().await;
                    let handles = manager.sweep_idle(IDLE_TTL);
                    for handle in handles {
                        drivers.lock().unwrap().remove(&handle.generation);
                        tokio::spawn(async move {
                            handle.shutdown(DEFAULT_SHUTDOWN_GRACE).await;
                        });
                    }
                }
            });
        } else {
            self.reaper_started.store(false, Ordering::Release);
        }
    }

    /// 供生产路径与离线测试共用：将指定 transport/process 登记到 `RuntimeManager` 并启动单读事件泵。
    pub(crate) fn attach_instance(
        &self,
        key: RuntimeKey,
        transport: JsonRpcTransport,
        streams: TransportStreams,
        process: Option<ManagedProcess>,
        manager: RuntimeManager,
        hub: SessionEventHub,
        sink: Arc<dyn ZCodeEventSink>,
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
        let session_settings = self.session_settings.clone();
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
                session_settings,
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
        sink: Arc<dyn ZCodeEventSink>,
    ) -> Result<(String, JsonRpcTransport)> {
        let resolved = locate_cli(ID, manual_path)
            .await
            .map_err(|e| e.message().to_owned())?;
        let (cli, config) = assets(&resolved.path)?;
        let node_exe = node()?;

        let mut cmd = Command::new(&node_exe);
        crate::config::apply_proxy_env(
            &mut cmd,
            crate::config::current_effective_proxy().as_deref(),
        );
        cmd.env(
            "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE",
            config.to_str().ok_or("Provider path")?,
        )
        .args([
            cli.to_str().ok_or("CLI path")?,
            "app-server",
            "--stdio",
            "--surface",
            "desktop",
        ])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

        let mut proc = ManagedProcess::spawn_command(cmd)?;
        let stdin = proc.take_stdin().ok_or("ZCode stdin")?;
        let stdout = proc.take_stdout().ok_or("ZCode stdout")?;
        let (transport, streams) = JsonRpcTransport::spawn(
            stdin,
            stdout,
            TransportConfig {
                inject_jsonrpc_version: false,
                ..TransportConfig::default()
            },
        );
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

    /// 向受管 ZCode 实例提交一轮消息。已有活跃绑定时持租约复用同代次实例，避免双写或中断后台任务。
    pub(crate) async fn send(
        &self,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: Arc<dyn ZCodeEventSink>,
        params: ManagedSendParams<'_>,
    ) -> Result<ManagedSendResult> {
        self.ensure_reaper(manager.clone());
        let requested_mode = match params.choice.get("mode") {
            None | Some(Value::Null) => DEFAULT_MODE,
            Some(Value::String(mode)) if MODES.contains(&mode.as_str()) => mode.as_str(),
            _ => return Err("ZCode 不支持该权限模式".into()),
        };

        // 主动清扫已归于空闲的 Draining 实例，避免配置变更后无谓等待定时回收。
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
                    return Err("ZCode 配置或连接已变更，请待当前后台任务完成后重试".into());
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

        // 2. 在控制面取得写入资格（Submit -> Writing），但尚未向前端广播绑定，待前置校验全部通过后再提交。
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

        // 3. 初始化会话（或复用已有订阅）、校验图片支持、切换模型/档位与权限模式、登记事件泵。
        let mut driver_registered_native: Option<String> = None;
        let prepare_res: Result<(String, mpsc::UnboundedSender<DriverCmd>)> = async {
            let need_open = was_new_session;
            let (native_id, settings_val) = if need_open {
                let s = if let Some(nid) = target_native {
                    transport
                        .call(
                            "session/resume",
                            json!({"sessionId": nid, "workspace": workspace(params.cwd)}),
                            RPC_TIMEOUT,
                        )
                        .await
                        .map_err(|e| format!("ZCode session/resume: {e}"))?
                } else {
                    transport
                        .call(
                            "session/create",
                            json!({"workspace": workspace(params.cwd), "mode": requested_mode}),
                            RPC_TIMEOUT,
                        )
                        .await
                        .map_err(|e| format!("ZCode session/create: {e}"))?
                };
                let id = s["session"]["sessionId"]
                    .as_str()
                    .ok_or("ZCode 未返回会话 ID")?
                    .to_owned();
                if target_native.is_some_and(|old| old != id) {
                    return Err("ZCode 会话不匹配".into());
                }
                (id, s)
            } else {
                let nid = existing_native_bound.clone().unwrap();
                let cached = self
                    .session_settings
                    .lock()
                    .unwrap()
                    .get(&nid)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                (nid, cached)
            };

            // 无论首轮还是多轮追问，均校验图片支持并按需切换模型与推理档位。
            if !params.images.is_empty() {
                let selected = params.choice["model"]
                    .as_str()
                    .filter(|k| !k.is_empty())
                    .map(str::to_owned)
                    .or_else(|| model_key(&settings_val["settings"]["model"]["current"]));
                let available = &settings_val["settings"]["model"]["available"];
                if !available.as_array().into_iter().flatten().any(|m| {
                    selected.is_some()
                        && model_key(&m["ref"]) == selected
                        && m["properties"]["inputFormat"]["supportsImage"] == true
                }) {
                    return Err("ZCode 当前模型不支持图片输入".into());
                }
            }
            let updated_settings =
                select_model_transport(&transport, &native_id, &settings_val, params.choice)
                    .await?;
            let mode = transport
                .call(
                    "session/setMode",
                    json!({"sessionId": native_id, "mode": requested_mode}),
                    RPC_TIMEOUT,
                )
                .await
                .map_err(|e| format!("ZCode session/setMode: {e}"))?;
            if mode["settings"]["permission"]["mode"] != requested_mode {
                return Err(format!("ZCode 未启用 {requested_mode} 模式"));
            }

            let cmd_tx = self
                .drivers
                .lock()
                .unwrap()
                .get(&generation)
                .map(|d| d.cmd_tx.clone())
                .ok_or("ZCode 实例驱动已退出")?;

            // 先检查单写者再注册到事件泵并订阅，确保订阅期间的实时事件不丢失；任一步失败均完整回滚。
            manager
                .bind_native_identity(
                    &binding,
                    IdentityKey {
                        agent: ID.into(),
                        scope: "default".into(),
                        native_id: native_id.clone(),
                    },
                )
                .map_err(|e| e.to_string())?;

            let (reg_ack_tx, reg_ack_rx) = oneshot::channel();
            cmd_tx
                .send(DriverCmd::RegisterSession {
                    native_id: native_id.clone(),
                    binding: binding.clone(),
                    ack: reg_ack_tx,
                })
                .map_err(|_| "ZCode 实例驱动已关闭")?;
            let _ = reg_ack_rx.await;
            driver_registered_native = Some(native_id.clone());

            if need_open {
                transport
                    .call(
                        "session/subscribe",
                        json!({"sessionId": native_id, "deliveryKind": "desktop-continuous"}),
                        RPC_TIMEOUT,
                    )
                    .await
                    .map_err(|e| format!("ZCode session/subscribe: {e}"))?;
            }

            // 合并缓存本会话最新模型设置（保留 available 列表，防止 session/setModel 精简响应覆盖丢失）。
            let mut merged_settings = settings_val;
            if let Some(ref updated) = updated_settings {
                merge_session_settings(&mut merged_settings, updated);
            }
            if merged_settings.is_null() {
                merged_settings = mode;
            }
            self.session_settings
                .lock()
                .unwrap()
                .insert(native_id.clone(), merged_settings);

            // 在发出 session/send 前登记 hub 投影与 ExpectSend，使抢先到达的 turn.started 能立即路由。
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
                .map_err(|_| "ZCode 实例驱动已关闭")?;
            let _ = exp_rx.await;

            Ok((native_id, cmd_tx))
        }
        .await;

        let (native_id, cmd_tx) = match prepare_res {
            Ok(ok) => ok,
            Err(err) => {
                if was_new_session {
                    if let Some(ref nid) = driver_registered_native {
                        self.session_settings.lock().unwrap().remove(nid);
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

        // 4. 发送 session/send 并等待原生受理回执（支持 turn.started 抢先于回执到达）。
        let send_res = transport
            .call(
                "session/send",
                send_params(&native_id, params.text, params.images),
                SEND_ACK_TIMEOUT,
            )
            .await;

        match send_res {
            Ok(result) if result["accepted"] == true => {
                self.session_bindings
                    .lock()
                    .unwrap()
                    .insert(params.session_id.to_owned(), (binding.clone(), native_id.clone()));
                let (ctrl, drained) = manager.apply_change(
                    &binding,
                    Change::Receipt(params.request_id, Delivery::AwaitingTurn),
                );
                ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                let latest_ctrl = ctrl
                    .or_else(|| manager.session_snapshot(params.session_id))
                    .unwrap_or_else(|| json!({}));
                sink.on_session_committed(params.session_id, &native_id);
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
            Ok(result) => {
                let err_msg = result["message"]
                    .as_str()
                    .unwrap_or("ZCode 未受理请求")
                    .to_owned();
                self.rollback_after_send_rejected(
                    &generation,
                    &binding,
                    params.session_id,
                    &native_id,
                    params.request_id,
                    was_new_session,
                    &cmd_tx,
                    manager,
                    hub,
                    &sink,
                );
                Err(err_msg)
            }
            Err(crate::runtime::TransportError::Rpc(rpc_err)) => {
                self.rollback_after_send_rejected(
                    &generation,
                    &binding,
                    params.session_id,
                    &native_id,
                    params.request_id,
                    was_new_session,
                    &cmd_tx,
                    manager,
                    hub,
                    &sink,
                );
                Err(format!("ZCode session/send: {}", rpc_err.message))
            }
            Err(err) => {
                // 先核对 turn.started 是否已抢先到达并将该请求置为 Accepted；若是则按已送达成功返回！
                if let Some(snap) = manager.session_snapshot(params.session_id) {
                    if snap["control"]["requests"][params.request_id] == "accepted" {
                        self.session_bindings.lock().unwrap().insert(
                            params.session_id.to_owned(),
                            (binding.clone(), native_id.clone()),
                        );
                        sink.on_session_committed(params.session_id, &native_id);
                        return Ok(ManagedSendResult {
                            binding,
                            native_id,
                            delivered: true,
                            control: snap,
                        });
                    }
                }
                // 冻结 pending_send 防止随后的自动汇总轮误抢占该超时请求，然后标记 Unknown 并尝试即时对账。
                let _ = cmd_tx.send(DriverCmd::ClearPendingSend {
                    native_id: native_id.clone(),
                    request_id: params.request_id.to_owned(),
                });
                self.session_bindings
                    .lock()
                    .unwrap()
                    .insert(params.session_id.to_owned(), (binding.clone(), native_id.clone()));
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

                // 仅当是全新空会话且连接仍存活时，可安全确认历史中确无新可见用户消息以自愈恢复 Rejected；
                // 若已有历史消息或确认已落地但尚未收到 turn.started，则保持 Unknown 等待人工核对/重连，
                // 绝不推进到无等待者的 AwaitingTurn 造成死锁，也绝不自动重发。
                if was_new_session && !transport.is_closing_or_closed() {
                    let transport_reconcile = transport.clone();
                    let manager_reconcile = manager.clone();
                    let hub_reconcile = hub.clone();
                    let sink_reconcile = sink.clone();
                    let binding_reconcile = binding.clone();
                    let native_reconcile = native_id.clone();
                    let req_reconcile = params.request_id.to_owned();
                    tokio::spawn(async move {
                        if let Ok(hist) = transport_reconcile
                            .call(
                                "session/messages",
                                json!({"sessionId": native_reconcile, "direction": "forward"}),
                                SNAPSHOT_TIMEOUT,
                            )
                            .await
                        {
                            let any_visible_user = hist["messages"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|m| {
                                    m["info"]["role"] == "user"
                                        && m["parts"].as_array().into_iter().flatten().any(|p| {
                                            (p["type"] == "text"
                                                && p["synthetic"] != true
                                                && p["text"]
                                                    .as_str()
                                                    .is_some_and(|s| !s.trim().is_empty()))
                                                || matches!(
                                                    p["type"].as_str(),
                                                    Some("file" | "attachment")
                                                )
                                        })
                                });
                            if !any_visible_user {
                                let (ctrl, drained) = manager_reconcile.apply_change(
                                    &binding_reconcile,
                                    Change::Receipt(&req_reconcile, Delivery::Rejected),
                                );
                                ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                                if let Some(env) = hub_reconcile.publish(
                                    &binding_reconcile,
                                    SessionEventKind::Control,
                                    ctrl,
                                    None,
                                    Some(req_reconcile),
                                    None,
                                    None,
                                    json!({}),
                                ) {
                                    sink_reconcile.emit_envelope(&env);
                                }
                                sink_reconcile.refresh_tray();
                            }
                        }
                    });
                }

                Err(format!("ZCode 发送状态待确认：{err}"))
            }
        }
    }

    async fn acquire_or_spawn(
        &self,
        key: &RuntimeKey,
        cwd: &Path,
        manual_path: Option<&str>,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: Arc<dyn ZCodeEventSink>,
    ) -> Result<(
        String,
        JsonRpcTransport,
        Option<String>,
        Option<crate::runtime::InstanceLease>,
    )> {
        if let Some(lease) = manager.find_reusable(key).map_err(|e| e.to_string())? {
            let g = lease.generation().to_owned();
            let t = lease.transport().clone();
            return Ok((g, t, None, Some(lease)));
        }
        let (g, t) = self
            .spawn_real_instance(
                cwd,
                manual_path,
                key.clone(),
                manager.clone(),
                hub.clone(),
                sink,
            )
            .await?;
        let lease = manager.acquire_lease(&g).map_err(|e| e.to_string())?;
        Ok((g, t, None, lease))
    }

    #[allow(clippy::too_many_arguments)]
    fn rollback_after_send_rejected(
        &self,
        _generation: &str,
        binding: &Binding,
        session_id: &str,
        native_id: &str,
        request_id: &str,
        was_new_session: bool,
        cmd_tx: &mpsc::UnboundedSender<DriverCmd>,
        manager: &RuntimeManager,
        hub: &SessionEventHub,
        sink: &Arc<dyn ZCodeEventSink>,
    ) {
        let _ = cmd_tx.send(DriverCmd::ClearPendingSend {
            native_id: native_id.to_owned(),
            request_id: request_id.to_owned(),
        });
        // 若 turn.started 未曾落地且是全新会话，完整撤销绑定，不残留空原生会话或单写者索引。
        let already_started = manager
            .session_snapshot(session_id)
            .is_some_and(|s| s["control"]["requests"][request_id] == "accepted");
        if was_new_session && !already_started {
            self.session_bindings.lock().unwrap().remove(session_id);
            self.session_settings.lock().unwrap().remove(native_id);
            let _ = cmd_tx.send(DriverCmd::UnregisterSession {
                native_id: native_id.to_owned(),
            });
            manager.rollback_unbound_session(session_id, binding);
            hub.remove_session(session_id);
        } else {
            let (ctrl, drained) = manager.apply_change(
                binding,
                Change::Receipt(request_id, Delivery::Rejected),
            );
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if let Some(env) = hub.publish(
                binding,
                SessionEventKind::Control,
                ctrl,
                None,
                Some(request_id.to_owned()),
                None,
                None,
                json!({}),
            ) {
                sink.emit_envelope(&env);
            }
        }
        sink.refresh_tray();
    }

    /// 停止当前活动前景轮次，不关闭共享进程，也不终止独立存活的后台子任务。
    /// 若当前无活跃前景轮次（例如仅剩后台任务），直接返回 `"idle"` 避免前端卡在 `"stopping"`。
    pub(crate) async fn stop(
        &self,
        manager: &RuntimeManager,
        session_id: &str,
        generation: &str,
    ) -> Result<&'static str> {
        let pair = self
            .session_bindings
            .lock()
            .unwrap()
            .get(session_id)
            .cloned();
        let Some((binding, native_id)) = pair else {
            return Ok("idle");
        };
        if !generation.is_empty() && binding.generation != generation {
            return Ok("idle");
        }
        let active_fg = manager
            .session_snapshot(session_id)
            .and_then(|s| s["control"]["foreground"].as_str().map(str::to_owned));
        let Some(fg_turn) = active_fg else {
            return Ok("idle");
        };
        let Some(transport) = manager.transport(&binding.generation) else {
            return Ok("idle");
        };

        // 先标记本轮已请求停止（确保后续若仍收到 turn.completed 也标为 stopped），
        // 但不前置销毁前台审批，避免 session/stop 失败时审批卡死。
        let cmd_tx = self
            .drivers
            .lock()
            .unwrap()
            .get(&binding.generation)
            .map(|d| d.cmd_tx.clone());
        if let Some(ref cmd_tx) = cmd_tx {
            let (tx, rx) = oneshot::channel();
            let _ = cmd_tx.send(DriverCmd::MarkStopRequested {
                native_id: native_id.clone(),
                turn_id: fg_turn.clone(),
                ack: tx,
            });
            let _ = timeout(Duration::from_secs(1), rx).await;
        }

        if transport
            .call("session/stop", json!({"sessionId": native_id}), STOP_TIMEOUT)
            .await
            .is_err()
        {
            if let Some(ref cmd_tx) = cmd_tx {
                let _ = cmd_tx.send(DriverCmd::ClearStopRequested {
                    native_id,
                    turn_id: fg_turn,
                });
            }
            return Err("ZCode 未确认停止".into());
        }
        Ok("sent")
    }
}

async fn select_model_transport(
    transport: &JsonRpcTransport,
    id: &str,
    s: &Value,
    choice: &Value,
) -> Result<Option<Value>> {
    let Some(key) = choice["model"].as_str().filter(|k| !k.is_empty()) else {
        return Ok(None);
    };
    let current_key = model_key(&s["settings"]["model"]["current"]);
    let current_effort = s["settings"]["thoughtLevel"]["current"].as_str();
    let entry = s["settings"]["model"]["available"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| model_key(&a["ref"]).as_deref() == Some(key))
        .ok_or("ZCode 所选模型已不可用")?;
    let mut model = entry["ref"].clone();
    let effort = choice["effort"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| entry["reasoning"]["defaultLevel"].as_str());
    if current_key.as_deref() == Some(key) && effort.is_none_or(|v| current_effort == Some(v)) {
        return Ok(None);
    }
    if let Some(level) = effort {
        model["options"] = json!({"reasoningLevel": level});
    }
    let state = transport
        .call(
            "session/setModel",
            json!({"sessionId": id, "model": model}),
            RPC_TIMEOUT,
        )
        .await
        .map_err(|e| format!("ZCode session/setModel: {e}"))?;
    if model_key(&state["settings"]["model"]["current"]).as_deref() != Some(key)
        || effort.is_some_and(|v| state["settings"]["thoughtLevel"]["current"] != v)
    {
        return Err("ZCode 模型或推理档位切换未生效".into());
    }
    Ok(Some(state))
}

fn merge_session_settings(base: &mut Value, update: &Value) {
    let Some(upd_settings) = update.get("settings").and_then(Value::as_object) else {
        return;
    };
    if !base.is_object() {
        *base = json!({});
    }
    let settings = base
        .as_object_mut()
        .unwrap()
        .entry("settings".to_owned())
        .or_insert_with(|| json!({}));
    let Some(base_settings) = settings.as_object_mut() else {
        return;
    };
    if let Some(upd_model) = upd_settings.get("model").and_then(Value::as_object) {
        let model_entry = base_settings
            .entry("model".to_owned())
            .or_insert_with(|| json!({}));
        if let Some(base_model) = model_entry.as_object_mut() {
            if let Some(cur) = upd_model.get("current").filter(|v| !v.is_null()) {
                base_model.insert("current".to_owned(), cur.clone());
            }
            if let Some(avail) = upd_model
                .get("available")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
            {
                base_model.insert("available".to_owned(), avail.clone());
            }
        }
    }
    if let Some(tl) = upd_settings.get("thoughtLevel").filter(|v| v.is_object()) {
        base_settings.insert("thoughtLevel".to_owned(), tl.clone());
    }
}

fn has_explicit_background_origin(params: &Value, parent_native_id: &str) -> bool {
    let origin = &params["origin"];
    origin["parentToolCallId"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
        || origin["taskId"].as_str().is_some_and(|s| !s.is_empty())
        || origin["childSessionId"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != parent_native_id)
        || origin["sessionId"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != parent_native_id)
}

/// 解析跨轮或轮内审批请求归属。
/// 1. 若携带显式 `origin` 后台标识（不含父会话自身 ID），仅按活跃后台任务匹配，不匹配时直接返回 `None` 安全拒绝；
/// 2. 无显式后台标识且 `turnId` 命中当前前台轮（或无运行中后台任务时缺省 `turnId`）归属前台轮；
/// 3. 其余跨轮请求按 `toolCallId` 匹配，无冲突标识且恰好唯一运行中后台任务时归属该任务，否则安全拒绝。
fn resolve_permission_owner(
    track: &SessionTrack,
    params: &Value,
) -> Option<(Owner, String /* target_turn_id */, Option<String> /* task_id */)> {
    let explicit_origin = has_explicit_background_origin(params, &track.native_id);
    if explicit_origin {
        let candidates = [
            params["origin"]["parentToolCallId"].as_str(),
            params["origin"]["taskId"].as_str(),
            params["toolCallId"].as_str(),
        ];
        for cand in candidates.into_iter().flatten() {
            if track.running_tasks.contains(cand) {
                if let Some(orig_turn) = track.task_turns.get(cand) {
                    return Some((
                        Owner::Task(cand.to_owned()),
                        orig_turn.clone(),
                        Some(cand.to_owned()),
                    ));
                }
            }
        }
        if let Some(child_sid) = params["origin"]["childSessionId"]
            .as_str()
            .or_else(|| params["origin"]["sessionId"].as_str())
        {
            if let Some(task_id) = track.child_session_tasks.get(child_sid) {
                if track.running_tasks.contains(task_id) {
                    if let Some(orig_turn) = track.task_turns.get(task_id) {
                        return Some((
                            Owner::Task(task_id.clone()),
                            orig_turn.clone(),
                            Some(task_id.clone()),
                        ));
                    }
                }
            }
        }
        // 载荷已声明明确 origin 但未匹配任何运行中后台任务 -> 绝不误归属，直接安全拒绝。
        return None;
    }

    let incoming_turn = params["turnId"].as_str().filter(|s| !s.is_empty());
    if let Some(fg) = track.active_turn_id.as_deref() {
        if incoming_turn == Some(fg) || (incoming_turn.is_none() && track.running_tasks.is_empty())
        {
            return Some((Owner::Turn(fg.to_owned()), fg.to_owned(), None));
        }
    }

    if let Some(tcid) = params["toolCallId"].as_str().filter(|s| !s.is_empty()) {
        if track.running_tasks.contains(tcid) {
            if let Some(orig_turn) = track.task_turns.get(tcid) {
                return Some((
                    Owner::Task(tcid.to_owned()),
                    orig_turn.clone(),
                    Some(tcid.to_owned()),
                ));
            }
        }
    }

    // 无冲突标识且当前会话恰好仅有一个运行中后台任务（M0 buildprobe 实测场景），安全归属该任务。
    if track.running_tasks.len() == 1 {
        let task_id = track.running_tasks.iter().next().unwrap();
        if let Some(orig_turn) = track.task_turns.get(task_id) {
            return Some((
                Owner::Task(task_id.clone()),
                orig_turn.clone(),
                Some(task_id.clone()),
            ));
        }
    }

    None
}

fn settle_local_approvals<F>(
    track: &mut SessionTrack,
    hub: &SessionEventHub,
    sink: &Arc<dyn ZCodeEventSink>,
    outcome: &str,
    label: &str,
    predicate: F,
) where
    F: Fn(&PendingApprovalEntry) -> bool,
{
    let matched: Vec<String> = track
        .pending_approvals
        .iter()
        .filter(|(_, entry)| predicate(entry))
        .map(|(aid, _)| aid.clone())
        .collect();
    for aid in matched {
        if let Some(entry) = track.pending_approvals.remove(&aid) {
            if !entry.request_id.is_empty() {
                track.resolved_request_ids.insert(entry.request_id);
            }
            hub.unregister_approval(&track.binding, &aid);
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::ApprovalResolved,
                None,
                Some(entry.turn_id),
                None,
                entry.task_id,
                Some(aid.clone()),
                json!({"approvalResolved": {"id": aid, "outcome": outcome, "label": label}}),
            ) {
                sink.emit_envelope(&env);
            }
        }
    }
}

async fn default_reply_server_request(transport: &JsonRpcTransport, req: &ServerRequest) {
    let result = match req.method.as_str() {
        "session/requestRuntimePreferences" => {
            json!({"nativeSearchEnhancementsEnabled": false})
        }
        "session/readReplyLanguage" | "interaction/requestOfficialMcpAuthHeaders" => json!({}),
        "interaction/requestPermission" => json!({"decision": "deny"}),
        _ => {
            let _ = transport
                .reply_error(req.id.clone(), -32601, "Unsupported client request")
                .await;
            return;
        }
    };
    let _ = transport.reply_result(req.id.clone(), result).await;
}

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
    sink: Arc<dyn ZCodeEventSink>,
    drivers: Arc<Mutex<HashMap<String, DriverHandle>>>,
    session_bindings: Arc<Mutex<HashMap<String, (Binding, String)>>>,
    session_settings: Arc<Mutex<HashMap<String, Value>>>,
) {
    let mut sessions: HashMap<String, SessionTrack> = HashMap::new();
    let mut v4_watchers: HashMap<String, V4Watcher> = HashMap::new();

    loop {
        tokio::select! {
            biased;
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    DriverCmd::RegisterSession { native_id, binding, ack } => {
                        sessions.entry(native_id.clone()).or_insert_with(|| SessionTrack {
                            binding,
                            native_id,
                            active_turn_id: None,
                            started_message_id: None,
                            stop_requested_turn: None,
                            stream: Stream::default(),
                            pending_send: None,
                            task_turns: HashMap::new(),
                            running_tasks: HashSet::new(),
                            child_session_tasks: HashMap::new(),
                            pending_approvals: HashMap::new(),
                            resolved_request_ids: HashSet::new(),
                            next_approval_seq: 0,
                        });
                        let _ = ack.send(());
                    }
                    DriverCmd::UnregisterSession { native_id } => {
                        sessions.remove(&native_id);
                    }
                    DriverCmd::ExpectSend { native_id, request_id, question, ack } => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            track.pending_send = Some(PendingSendInfo { request_id, question });
                        }
                        let _ = ack.send(());
                    }
                    DriverCmd::ClearPendingSend { native_id, request_id } => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if track.pending_send.as_ref().is_some_and(|p| p.request_id == request_id) {
                                track.pending_send = None;
                            }
                        }
                    }
                    DriverCmd::MarkStopRequested { native_id, turn_id, ack } => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if track.active_turn_id.as_deref() == Some(turn_id.as_str()) {
                                track.stop_requested_turn = Some(turn_id);
                            }
                        }
                        let _ = ack.send(());
                    }
                    DriverCmd::ClearStopRequested { native_id, turn_id } => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if track.stop_requested_turn.as_deref() == Some(turn_id.as_str()) {
                                track.stop_requested_turn = None;
                            }
                        }
                    }
                    DriverCmd::ApplyTurnSnapshot { native_id, turn_id, messages } => {
                        if let Some(track) = sessions.get_mut(&native_id) {
                            if let Some(mut snapshot) = transcript::final_blocks(&messages) {
                                if let Some(blocks) = snapshot["transcriptBlocks"].as_array_mut() {
                                    track.stream.reconcile(blocks);
                                    // 轮次已收口时，避免迟到的轮末快照把残留的非后台运行中块重新复活为转圈态。
                                    if track.active_turn_id.as_deref() != Some(turn_id.as_str()) {
                                        for block in blocks.iter_mut() {
                                            if block["background"] == true {
                                                continue;
                                            }
                                            if let Some(st) = block["status"].as_str() {
                                                if matches!(
                                                    st,
                                                    "in_progress"
                                                        | "pending"
                                                        | "pendingInit"
                                                        | "running"
                                                        | "dispatched"
                                                ) {
                                                    block["status"] = json!("unknown");
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(env) = hub.publish(
                                    &track.binding,
                                    SessionEventKind::TurnBlocksSnapshot,
                                    None,
                                    Some(turn_id),
                                    None,
                                    None,
                                    None,
                                    snapshot,
                                ) {
                                    sink.emit_envelope(&env);
                                }
                            }
                        }
                    }
                    DriverCmd::WatchV4Subagent {
                        creel_sub_id,
                        topic,
                        initial_tx,
                    } => {
                        v4_watchers.insert(
                            creel_sub_id,
                            V4Watcher {
                                topic,
                                v4_subscription_id: None,
                                state: v4_subagent::V4ConversationState::default(),
                                initial_tx: Some(initial_tx),
                            },
                        );
                    }
                    DriverCmd::BindV4SubscriptionId {
                        creel_sub_id,
                        v4_subscription_id,
                    } => {
                        if let Some(w) = v4_watchers.get_mut(&creel_sub_id) {
                            w.v4_subscription_id = Some(v4_subscription_id);
                        }
                    }
                    DriverCmd::UnwatchV4Subagent { creel_sub_id } => {
                        v4_watchers.remove(&creel_sub_id);
                    }
                }
            }
            Some(delivery) = approval_rx.recv() => {
                handle_approval_delivery(
                    delivery,
                    &mut sessions,
                    &transport,
                    &manager,
                    &hub,
                    &sink,
                ).await;
            }
            Some(req_item) = streams.requests.recv() => {
                // 先排空在 stdout 上早于本次反向调用到达的入站通知，严格保持因果顺序
                // （避免 interaction/requestPermission 抢跑在 turn.started / session.updated 之前）。
                while let Ok(notif_item) = streams.notifications.try_recv() {
                    handle_notification(
                        &notif_item,
                        &mut sessions,
                        &mut v4_watchers,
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
                    &transport,
                    &approval_tx,
                    &manager,
                    &hub,
                    &sink,
                ).await;
            }
            Some(notif_item) = streams.notifications.recv() => {
                handle_notification(
                    &notif_item,
                    &mut sessions,
                    &mut v4_watchers,
                    &transport,
                    &cmd_tx,
                    &manager,
                    &hub,
                    &subagent_hub,
                    &sink,
                );
            }
            changed = streams.closed.changed() => {
                if changed.is_err() || streams.closed.borrow().is_some() {
                    break;
                }
            }
            else => break,
        }
    }

    // 断连或停机收口：清理该代次驱动、缓存与审批，通过 RuntimeManager::handle_disconnect 通知受影响会话。
    drivers.lock().unwrap().remove(&generation);
    hub.clear_generation_approvals(&generation);
    let dropped_natives: Vec<String> = {
        let mut map = session_bindings.lock().unwrap();
        let mut removed = Vec::new();
        map.retain(|_, (b, nid)| {
            if b.generation == generation {
                removed.push(nid.clone());
                false
            } else {
                true
            }
        });
        removed
    };
    if !dropped_natives.is_empty() {
        let mut settings = session_settings.lock().unwrap();
        for nid in dropped_natives {
            settings.remove(&nid);
        }
    }
    let (handle, updates) = manager.handle_disconnect(&generation);
    for (_sid, ctrl_snap) in updates {
        let sid = ctrl_snap["binding"]["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let had_active_work = sessions
            .values()
            .find(|t| t.binding.session_id == sid)
            .is_some_and(SessionTrack::has_active_work);
        let binding = Binding {
            session_id: sid.clone(),
            generation: generation.clone(),
        };
        if let Some(env) = hub.publish(
            &binding,
            SessionEventKind::Control,
            Some(ctrl_snap),
            None,
            None,
            None,
            None,
            json!({}),
        ) {
            sink.emit_envelope(&env);
        }
        if had_active_work {
            sink.notify_background_event(&sid, TaskNoticeKind::RuntimeDisconnected, None);
        }
    }
    sink.refresh_tray();
    if let Some(h) = handle {
        h.shutdown(DEFAULT_SHUTDOWN_GRACE).await;
    }
}

async fn handle_approval_delivery(
    delivery: ApprovalDelivery,
    sessions: &mut HashMap<String, SessionTrack>,
    transport: &JsonRpcTransport,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn ZCodeEventSink>,
) {
    let found = sessions.values_mut().find_map(|track| {
        (track.binding.session_id == delivery.session_id
            && track.pending_approvals.contains_key(&delivery.approval_id))
            .then_some(track)
    });
    let Some(track) = found else {
        let _ = delivery
            .ack
            .send(Err("Approval request no longer pending".into()));
        return;
    };

    let reply_built = track
        .pending_approvals
        .get(&delivery.approval_id)
        .and_then(|entry| entry.pending.build_reply(&delivery.option_id));
    let Some((msg, outcome, kind, label)) = reply_built else {
        let _ = delivery.ack.send(Err("无效的审批选项".into()));
        return;
    };

    let req_json_id = msg["id"].clone();
    let result_val = msg["result"].clone();
    if let Err(err) = transport.reply_result(req_json_id, result_val).await {
        let _ = delivery
            .ack
            .send(Err(format!("Failed to deliver approval reply: {err}")));
        return;
    }

    if let Some(entry) = track.pending_approvals.remove(&delivery.approval_id) {
        if !entry.request_id.is_empty() {
            track.resolved_request_ids.insert(entry.request_id);
        }
        hub.unregister_approval(&track.binding, &delivery.approval_id);
        let (ctrl, drained) = manager.apply_change(
            &track.binding,
            Change::Resolve(&delivery.approval_id),
        );
        ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::ApprovalResolved,
            ctrl,
            Some(entry.turn_id),
            None,
            entry.task_id,
            Some(delivery.approval_id.clone()),
            json!({
                "approvalResolved": {
                    "id": delivery.approval_id,
                    "outcome": outcome,
                    "selectedKind": kind,
                    "label": label,
                }
            }),
        ) {
            sink.emit_envelope(&env);
        }
        sink.refresh_tray();
    }
    let _ = delivery.ack.send(Ok(()));
}

async fn handle_server_request(
    req: &ServerRequest,
    sessions: &mut HashMap<String, SessionTrack>,
    transport: &JsonRpcTransport,
    approval_tx: &mpsc::Sender<ApprovalDelivery>,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    sink: &Arc<dyn ZCodeEventSink>,
) {
    if req.method != "interaction/requestPermission" {
        default_reply_server_request(transport, req).await;
        return;
    }

    let Some(session_id) = req.params["sessionId"].as_str() else {
        default_reply_server_request(transport, req).await;
        return;
    };
    let Some(track) = sessions.get_mut(session_id) else {
        default_reply_server_request(transport, req).await;
        return;
    };

    let rid = req.params["requestId"].as_str().unwrap_or_default();
    if !rid.is_empty() && track.resolved_request_ids.contains(rid) {
        return;
    }

    if !rid.is_empty() {
        if let Some(existing_aid) = track
            .pending_approvals
            .iter()
            .find(|(_, entry)| entry.request_id == rid)
            .map(|(aid, _)| aid.clone())
        {
            if let Some((_, parsed)) = approval::parse_request(&req.raw, &existing_aid) {
                if let Some(slot) = track.pending_approvals.get_mut(&existing_aid) {
                    slot.pending = parsed;
                }
                return;
            }
        }
    }

    let Some((owner, target_turn_id, task_id)) = resolve_permission_owner(track, &req.params) else {
        eprintln!(
            "ZCode: safely denying unattributed permission request (session={session_id}, turnId={:?})",
            req.params["turnId"].as_str()
        );
        default_reply_server_request(transport, req).await;
        return;
    };

    track.next_approval_seq += 1;
    let aid = format!("a{}", track.next_approval_seq);
    let Some((event, parsed)) = approval::parse_request(&req.raw, &aid) else {
        default_reply_server_request(transport, req).await;
        return;
    };

    let (ctrl, drained) = manager.apply_change(&track.binding, Change::Ask(&aid, owner));
    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
    let Some(ctrl_snap) = ctrl else {
        default_reply_server_request(transport, req).await;
        return;
    };

    track.pending_approvals.insert(
        aid.clone(),
        PendingApprovalEntry {
            request_id: rid.to_owned(),
            turn_id: target_turn_id.clone(),
            task_id: task_id.clone(),
            pending: parsed,
        },
    );
    hub.register_approval(&track.binding, &aid, approval_tx.clone());
    let approval_detail = crate::notify::extract_approval_detail(&event);
    if let Some(env) = hub.publish(
        &track.binding,
        SessionEventKind::ApprovalRequested,
        Some(ctrl_snap),
        Some(target_turn_id),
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

fn is_explicit_auto_turn(payload: &Value) -> bool {
    payload["auto"].as_bool() == Some(true)
        || matches!(
            payload["source"]
                .as_str()
                .or_else(|| payload["trigger"].as_str()),
            Some("background" | "subagent" | "auto" | "system")
        )
}

fn handle_notification(
    notif: &Notification,
    sessions: &mut HashMap<String, SessionTrack>,
    v4_watchers: &mut HashMap<String, V4Watcher>,
    transport: &JsonRpcTransport,
    cmd_tx: &mpsc::UnboundedSender<DriverCmd>,
    manager: &RuntimeManager,
    hub: &SessionEventHub,
    subagent_hub: &SubAgentHub,
    sink: &Arc<dyn ZCodeEventSink>,
) {
    if notif.method == "v4/conversation/frame" {
        let topic = notif.params["topic"].as_str().unwrap_or_default();
        let incoming_sub_id = notif.params["subscriptionId"]
            .as_str()
            .filter(|s| !s.is_empty());
        for (creel_sub_id, watcher) in v4_watchers.iter_mut() {
            if watcher.topic != topic {
                continue;
            }
            if let (Some(bound), Some(inc)) = (watcher.v4_subscription_id.as_deref(), incoming_sub_id)
            {
                if bound != inc {
                    continue;
                }
            }
            if let Some(view) = watcher.state.apply_wire_notification(&notif.params) {
                if let Some(tx) = watcher.initial_tx.take() {
                    let _ = tx.send(view);
                } else if let Some(env) = subagent_hub.emit_for_subscription(
                    creel_sub_id,
                    SubAgentEventKind::Snapshot,
                    json!({
                        "turns": view.turns,
                        "live": view.live,
                        "status": view.status,
                        "model": view.model,
                        "effort": view.effort,
                        "notice": view.notice,
                    }),
                ) {
                    sink.emit_subagent(&env);
                }
            }
        }
        return;
    }
    if notif.method != "session/event" {
        return;
    }
    let e = &notif.params;
    let Some(native_id) = e["sessionId"].as_str() else {
        return;
    };
    let Some(track) = sessions.get_mut(native_id) else {
        return;
    };
    let event_type = e["type"].as_str().unwrap_or_default();

    // 1. 后台任务进度与终态（session.updated）：无论当前主轮是否已结束或已追问，均按原 turn_id 回写。
    if event_type == "session.updated" {
        if let Some(job_event) = track.stream.job(&e["payload"]) {
            let activity = &job_event["activity"];
            if let Some(task_id) = activity["id"].as_str().filter(|s| !s.is_empty()) {
                let status = task_status_from_activity(activity["status"].as_str());
                let orig_turn = track
                    .task_turns
                    .get(task_id)
                    .cloned()
                    .or_else(|| e["turnId"].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                    .or_else(|| track.active_turn_id.clone());
                if let Some(turn_id) = orig_turn {
                    track
                        .task_turns
                        .entry(task_id.to_owned())
                        .or_insert_with(|| turn_id.clone());
                    if let Some(child_sid) = activity["subAgent"]["threadId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        subagent_hub.register_child(ID, child_sid, None, None, None);
                        track
                            .child_session_tasks
                            .insert(child_sid.to_owned(), task_id.to_owned());
                    }
                    let was_running = track.running_tasks.contains(task_id);
                    if status == TaskStatus::Running {
                        track.running_tasks.insert(task_id.to_owned());
                    } else if status.is_terminal() {
                        track.running_tasks.remove(task_id);
                    }
                    let (ctrl, drained) = manager.apply_change(
                        &track.binding,
                        Change::Task(task_id, &turn_id, status),
                    );
                    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);

                    // 状态推进或运行中元数据补充（如补充 childSessionId/description）均广播；已终态重复事件去重。
                    let should_emit = ctrl.is_some() || (status == TaskStatus::Running && was_running);
                    if should_emit {
                        if let Some(env) = hub.publish(
                            &track.binding,
                            SessionEventKind::TaskUpdated,
                            ctrl,
                            Some(turn_id),
                            None,
                            Some(task_id.to_owned()),
                            None,
                            json!({"activity": activity}),
                        ) {
                            sink.emit_envelope(&env);
                        }
                        if status.is_terminal() {
                            settle_local_approvals(
                                track,
                                hub,
                                sink,
                                "expired",
                                "Expired",
                                |entry| entry.task_id.as_deref() == Some(task_id),
                            );
                            sink.on_turn_finished(&track.native_id);
                            if track.active_turn_id.is_none() {
                                match status {
                                    TaskStatus::Failed => sink.notify_background_event(
                                        &track.binding.session_id,
                                        TaskNoticeKind::BackgroundTaskFailed,
                                        None,
                                    ),
                                    TaskStatus::Completed => sink.notify_background_event(
                                        &track.binding.session_id,
                                        TaskNoticeKind::BackgroundTaskCompleted,
                                        None,
                                    ),
                                    _ => {}
                                }
                            }
                        }
                        sink.refresh_tray();
                    }
                }
            }
        }
        return;
    }

    // 2. 轮次开始（用户发送轮或后台任务完成触发的原生自动汇总轮）。
    if event_type == "turn.started" {
        let Some(turn_id) = e["turnId"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let (request_id, question, auto) = if is_explicit_auto_turn(&e["payload"]) {
            (None, String::new(), true)
        } else {
            match track.pending_send.take() {
                Some(info) => (Some(info.request_id), info.question, false),
                None => (None, String::new(), true),
            }
        };
        let (ctrl, drained) = manager.apply_change(
            &track.binding,
            Change::Start(turn_id, request_id.as_deref()),
        );
        ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
        let Some(ctrl_snap) = ctrl else {
            return;
        };
        track.active_turn_id = Some(turn_id.to_owned());
        track.started_message_id = e["payload"]["messageId"].as_str().map(str::to_owned);
        track.stop_requested_turn = None;
        track.stream.reset_turn();
        if !auto {
            sink.on_session_committed(&track.binding.session_id, &track.native_id);
        }
        if let Some(env) = hub.publish(
            &track.binding,
            SessionEventKind::TurnStarted,
            Some(ctrl_snap),
            Some(turn_id.to_owned()),
            request_id,
            None,
            None,
            json!({
                "auto": auto,
                "question": question,
                "started": now_ms(),
            }),
        ) {
            sink.emit_envelope(&env);
        }
        sink.refresh_tray();
        return;
    }

    // 3. 权限外部结算通知（可能归属前台或后台审批，不限制于当前 active_turn_id）。
    if event_type == "permission.resolved" {
        if let Some(rid) = e["payload"]["requestId"].as_str().filter(|s| !s.is_empty()) {
            track.resolved_request_ids.insert(rid.to_owned());
            let matched: Vec<String> = track
                .pending_approvals
                .iter()
                .filter(|(_, entry)| entry.request_id == rid)
                .map(|(aid, _)| aid.clone())
                .collect();
            for aid in matched {
                if let Some(entry) = track.pending_approvals.remove(&aid) {
                    hub.unregister_approval(&track.binding, &aid);
                    let (ctrl, drained) =
                        manager.apply_change(&track.binding, Change::Resolve(&aid));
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
            sink.refresh_tray();
        }
        return;
    }

    // 4. 仅处理归属当前活跃前台轮次的正文、工具与轮次终态；迟到旧轮终态直接忽略（T05）。
    let Some(active_turn) = track.active_turn_id.clone() else {
        return;
    };
    if e["turnId"].as_str() != Some(active_turn.as_str()) {
        return;
    }

    for ev in track.stream.update(e) {
        if ev.get("delta").is_some() {
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::TurnDelta,
                None,
                Some(active_turn.clone()),
                None,
                None,
                None,
                ev,
            ) {
                sink.emit_envelope(&env);
            }
        } else if let Some(activity) = ev.get("activity") {
            let is_bg = activity["background"] == true;
            let mut ctrl_snap = None;
            let mut task_id_opt = None;
            let mut target_turn = active_turn.clone();
            let mut bg_terminal = None;
            if is_bg {
                if let Some(tid) = activity["id"].as_str().filter(|s| !s.is_empty()) {
                    task_id_opt = Some(tid.to_owned());
                    let orig_turn = track
                        .task_turns
                        .entry(tid.to_owned())
                        .or_insert_with(|| active_turn.clone())
                        .clone();
                    target_turn = orig_turn.clone();
                    if let Some(child_sid) = activity["subAgent"]["threadId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        track
                            .child_session_tasks
                            .insert(child_sid.to_owned(), tid.to_owned());
                    }
                    let status = task_status_from_activity(activity["status"].as_str());
                    if status == TaskStatus::Running {
                        track.running_tasks.insert(tid.to_owned());
                    } else if status.is_terminal() {
                        track.running_tasks.remove(tid);
                        bg_terminal = Some(tid.to_owned());
                    }
                    let (ctrl, drained) = manager.apply_change(
                        &track.binding,
                        Change::Task(tid, &orig_turn, status),
                    );
                    ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
                    ctrl_snap = ctrl;
                }
            }
            let kind = if is_bg {
                SessionEventKind::TaskUpdated
            } else {
                SessionEventKind::TurnActivity
            };
            if let Some(env) = hub.publish(
                &track.binding,
                kind,
                ctrl_snap,
                Some(target_turn),
                None,
                task_id_opt,
                None,
                ev,
            ) {
                sink.emit_envelope(&env);
            }
            if let Some(ref tid) = bg_terminal {
                settle_local_approvals(
                    track,
                    hub,
                    sink,
                    "expired",
                    "Expired",
                    |entry| entry.task_id.as_deref() == Some(tid.as_str()),
                );
            }
            if is_bg {
                sink.refresh_tray();
            }
        }
    }

    match event_type {
        "turn.completed" | "turn.failed" => {
            if let Some(closed_thought) = track.stream.close() {
                if let Some(env) = hub.publish(
                    &track.binding,
                    SessionEventKind::TurnActivity,
                    None,
                    Some(active_turn.clone()),
                    None,
                    None,
                    None,
                    closed_thought,
                ) {
                    sink.emit_envelope(&env);
                }
            }
            let was_stopped =
                track.stop_requested_turn.take().as_deref() == Some(active_turn.as_str());
            // 仅正常结束/失败时异步拉取轮末 session/messages 快照并通过 DriverCmd 回传，不阻塞单读事件泵。
            if !was_stopped {
                if let Some(mid) = track.started_message_id.take() {
                    let transport_bg = transport.clone();
                    let cmd_tx_bg = cmd_tx.clone();
                    let native_bg = track.native_id.clone();
                    let turn_bg = active_turn.clone();
                    tokio::spawn(async move {
                        if let Ok(d) = transport_bg
                            .call(
                                "session/messages",
                                json!({"sessionId": native_bg, "direction": "forward", "afterMessageId": mid}),
                                SNAPSHOT_TIMEOUT,
                            )
                            .await
                        {
                            if let Some(ms) = d["messages"].as_array().cloned() {
                                let _ = cmd_tx_bg.send(DriverCmd::ApplyTurnSnapshot {
                                    native_id: native_bg,
                                    turn_id: turn_bg,
                                    messages: ms,
                                });
                            }
                        }
                    });
                }
            } else {
                track.started_message_id = None;
            }
            let (ap_outcome, ap_label) = if was_stopped {
                ("cancelled", "Cancelled")
            } else {
                ("expired", "Expired")
            };
            settle_local_approvals(track, hub, sink, ap_outcome, ap_label, |entry| {
                entry.task_id.is_none() && entry.turn_id == active_turn
            });
            track.active_turn_id = None;
            let (ctrl, drained) =
                manager.apply_change(&track.binding, Change::Finish(&active_turn));
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            let error = (!was_stopped && event_type == "turn.failed").then(|| {
                e["payload"]["error"]["message"]
                    .as_str()
                    .unwrap_or("ZCode 请求失败")
                    .to_owned()
            });
            let notify_kind = if error.is_some() {
                TaskNoticeKind::TurnFailed
            } else {
                TaskNoticeKind::TurnCompleted
            };
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::TurnFinished,
                ctrl,
                Some(active_turn),
                None,
                None,
                None,
                json!({
                    "stopped": was_stopped,
                    "error": error,
                    "delivered": true,
                    "ended": now_ms(),
                }),
            ) {
                sink.emit_envelope(&env);
            }
            sink.on_turn_finished(&track.native_id);
            sink.refresh_tray();
            if !was_stopped {
                sink.notify_background_event(
                    &track.binding.session_id,
                    notify_kind,
                    error.as_deref(),
                );
            }
        }
        "turn.cancelled" | "turn.stopped" | "turn.interrupted" => {
            if let Some(closed_thought) = track.stream.close() {
                if let Some(env) = hub.publish(
                    &track.binding,
                    SessionEventKind::TurnActivity,
                    None,
                    Some(active_turn.clone()),
                    None,
                    None,
                    None,
                    closed_thought,
                ) {
                    sink.emit_envelope(&env);
                }
            }
            settle_local_approvals(track, hub, sink, "cancelled", "Cancelled", |entry| {
                entry.task_id.is_none() && entry.turn_id == active_turn
            });
            track.active_turn_id = None;
            track.started_message_id = None;
            track.stop_requested_turn = None;
            let (ctrl, drained) =
                manager.apply_change(&track.binding, Change::Finish(&active_turn));
            ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
            if let Some(env) = hub.publish(
                &track.binding,
                SessionEventKind::TurnFinished,
                ctrl,
                Some(active_turn),
                None,
                None,
                None,
                json!({
                    "stopped": true,
                    "delivered": true,
                    "ended": now_ms(),
                }),
            ) {
                sink.emit_envelope(&env);
            }
            sink.on_turn_finished(&track.native_id);
            sink.refresh_tray();
        }
        _ => {}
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
        finished: Mutex<Vec<String>>,
        notifications: Mutex<Vec<(String, TaskNoticeKind, Option<String>)>>,
    }

    impl ZCodeEventSink for TestSink {
        fn emit_envelope(&self, envelope: &SessionEventEnvelope) {
            self.envelopes.lock().unwrap().push(envelope.clone());
        }
        fn on_session_committed(&self, session_id: &str, native_id: &str) {
            self.committed
                .lock()
                .unwrap()
                .push((session_id.to_owned(), native_id.to_owned()));
        }
        fn on_turn_finished(&self, native_id: &str) {
            self.finished.lock().unwrap().push(native_id.to_owned());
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

    async fn send_line(w: &mut (impl tokio::io::AsyncWrite + Unpin), val: Value) {
        let mut s = val.to_string();
        s.push('\n');
        w.write_all(s.as_bytes()).await.unwrap();
        w.flush().await.unwrap();
    }

    #[tokio::test]
    async fn m3_three_background_reviewers_cross_turn_approval_followup_and_auto_summary() {
        let dir = tempfile::tempdir().unwrap();
        let workspace_key = dir.path().display().to_string().to_lowercase();
        let manager = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let zcode_rt = ZCodeManagedRuntime::default();

        let (client_in, server_read) = duplex(16384);
        let (mut server_write, client_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(
            client_in,
            client_out,
            TransportConfig {
                inject_jsonrpc_version: false,
                ..TransportConfig::default()
            },
        );
        let key = RuntimeKey {
            agent: ID.into(),
            workspace: workspace_key.clone(),
            profile: None,
            policy_scope: None,
            manual_path: None,
            proxy: crate::config::current_effective_proxy(),
        };
        let gen_id = zcode_rt
            .attach_instance(
                key,
                transport,
                streams,
                None,
                manager.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let (perm_reply_tx, perm_reply_rx) = oneshot::channel::<Value>();
        let (server_done_tx, server_done_rx) = oneshot::channel::<()>();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            let mut send_count = 0u32;
            let mut perm_reply_tx = Some(perm_reply_tx);
            let mut server_done_tx = Some(server_done_tx);
            while let Some(line) = lines.next_line().await.unwrap() {
                let m: Value = serde_json::from_str(&line).unwrap();
                if m.get("method").is_none() {
                    if m["id"] == "bg-perm-rpc-1" {
                        if let Some(tx) = perm_reply_tx.take() {
                            let _ = tx.send(m.clone());
                        }
                    }
                    continue;
                }
                let method = m["method"].as_str().unwrap_or_default();
                let id = m["id"].clone();
                match method {
                    "session/create" => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {
                                "session": {"sessionId": "z-sess-1"},
                                "settings": {"model": {"current": {"providerId": "p", "modelId": "m"}, "available": []}}
                            }}),
                        )
                        .await;
                    }
                    "session/setMode" => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {"settings": {"permission": {"mode": "build"}}}}),
                        )
                        .await;
                    }
                    "session/subscribe" => {
                        send_line(&mut server_write, json!({"id": id, "result": {}})).await;
                    }
                    "session/send" => {
                        send_count += 1;
                        send_line(&mut server_write, json!({"id": id, "result": {"accepted": true}})).await;
                        if send_count == 1 {
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.started","sessionId":"z-sess-1","turnId":"turn-1","payload":{"messageId":"msg-u1"}}})).await;
                            for (idx, child) in [("rev-1", "child-1"), ("rev-2", "child-2"), ("rev-3", "child-3")] {
                                send_line(&mut server_write, json!({"method":"session/event","params":{
                                    "type":"session.updated","sessionId":"z-sess-1","turnId":"turn-1",
                                    "payload":{"agentId":idx,"background":true,"parentToolCallId":idx,"childSessionId":child,"description":idx}
                                }})).await;
                            }
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"model.streaming","sessionId":"z-sess-1","turnId":"turn-1","payload":{"kind":"text_delta","assistantMessageId":"a1","delta":"已派发三名审查者。"}}})).await;
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"z-sess-1","turnId":"turn-1","payload":{}}})).await;

                            // 紧随主轮结束发出跨轮审批（相同 sessionId、不同子 turnId），验证因果排空保序。
                            send_line(&mut server_write, json!({
                                "id":"bg-perm-rpc-1",
                                "method":"interaction/requestPermission",
                                "params":{
                                    "sessionId":"z-sess-1",
                                    "turnId":"child-turn-99",
                                    "requestId":"perm-req-bg",
                                    "origin":{"childSessionId":"child-1"},
                                    "toolName":"Write",
                                    "input":{"path":"ok.txt"},
                                    "options":[
                                        {"kind":"allow_once","optionId":"allow_once"},
                                        {"kind":"deny","optionId":"deny"}
                                    ]
                                }
                            })).await;
                        } else if send_count == 2 {
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.started","sessionId":"z-sess-1","turnId":"turn-2","payload":{"messageId":"msg-u2"}}})).await;
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"z-sess-1","turnId":"turn-1","payload":{}}})).await;
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"model.streaming","sessionId":"z-sess-1","turnId":"turn-2","payload":{"kind":"text_delta","assistantMessageId":"a2","delta":"收到追问。"}}})).await;

                            for (idx, child) in [("rev-1", "child-1"), ("rev-2", "child-2"), ("rev-3", "child-3")] {
                                send_line(&mut server_write, json!({"method":"session/event","params":{
                                    "type":"session.updated","sessionId":"z-sess-1","turnId":Value::Null,
                                    "payload":{"agentId":idx,"background":true,"parentToolCallId":idx,"childSessionId":child,"status":"completed"}
                                }})).await;
                            }
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"z-sess-1","turnId":"turn-2","payload":{}}})).await;

                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.started","sessionId":"z-sess-1","turnId":"turn-auto","payload":{"messageId":"msg-auto"}}})).await;
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"model.streaming","sessionId":"z-sess-1","turnId":"turn-auto","payload":{"kind":"text_delta","assistantMessageId":"a3","delta":"三名审查者汇总结论。"}}})).await;
                            send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"z-sess-1","turnId":"turn-auto","payload":{}}})).await;
                            if let Some(tx) = server_done_tx.take() {
                                let _ = tx.send(());
                            }
                        }
                    }
                    "session/messages" => {
                        send_line(&mut server_write, json!({"id": id, "result": {"messages": []}})).await;
                    }
                    _ => {
                        send_line(&mut server_write, json!({"id": id, "result": {}})).await;
                    }
                }
            }
        });

        let choice = json!({"mode": "build"});
        let res1 = zcode_rt
            .send(
                &manager,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-m3",
                    project: 0,
                    cwd: dir.path(),
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "req-1",
                    text: "派发三名审查者",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .unwrap();
        assert_eq!(res1.binding.generation, gen_id);
        assert_eq!(res1.native_id, "z-sess-1");
        assert!(res1.delivered);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(snap) = hub.snapshot_session("chat-m3") {
                if snap.control["control"]["foreground"].is_null()
                    && snap.control["control"]["approvals"].get("a1").is_some()
                {
                    assert_eq!(snap.control["control"]["approvals"]["a1"], json!({"task": "rev-1"}));
                    assert_eq!(snap.control["control"]["tasks"]["rev-1"]["status"], "running");
                    assert_eq!(snap.control["control"]["tasks"]["rev-2"]["status"], "running");
                    assert_eq!(snap.control["control"]["tasks"]["rev-3"]["status"], "running");
                    break;
                }
            }
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for cross-turn approval");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // 仅剩后台任务时调用 stop() 必须返回 idle，不能让前端卡在 stopping。
        assert_eq!(zcode_rt.stop(&manager, "chat-m3", &gen_id).await.unwrap(), "idle");

        hub.respond_permission("chat-m3", &gen_id, "a1", "allow_once")
            .await
            .unwrap();
        let reply = timeout(Duration::from_secs(2), perm_reply_rx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reply["result"]["decision"], "allow");

        let res2 = zcode_rt
            .send(
                &manager,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-m3",
                    project: 0,
                    cwd: dir.path(),
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: Some("z-sess-1"),
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "req-2",
                    text: "继续追问",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .unwrap();
        assert_eq!(res2.binding.generation, gen_id);

        timeout(Duration::from_secs(5), server_done_rx)
            .await
            .unwrap()
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let final_snap = loop {
            if let Some(snap) = hub.snapshot_session("chat-m3") {
                if snap.turns.len() == 3 && snap.turns[2].outcome.as_deref() == Some("completed") {
                    break snap;
                }
            }
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for auto summary turn");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };

        assert_eq!(final_snap.turns[0].turn_id, "turn-1");
        assert!(!final_snap.turns[0].auto_turn);
        assert_eq!(final_snap.turns[1].turn_id, "turn-2");
        assert!(!final_snap.turns[1].auto_turn);
        assert_eq!(final_snap.turns[1].reply, "收到追问。");
        assert_eq!(final_snap.turns[2].turn_id, "turn-auto");
        assert!(final_snap.turns[2].auto_turn);
        assert_eq!(final_snap.turns[2].question, "");
        assert_eq!(final_snap.turns[2].reply, "三名审查者汇总结论。");

        for rev in ["rev-1", "rev-2", "rev-3"] {
            let block = final_snap.turns[0]
                .blocks
                .iter()
                .find(|b| b["id"] == rev)
                .expect("reviewer block should stay on turn-1");
            assert_eq!(block["status"], "completed");
            assert!(final_snap.turns[1].blocks.iter().all(|b| b["id"] != rev));
        }

        let notices = sink.notifications.lock().unwrap().clone();
        assert!(
            notices.iter().any(|(sid, kind, detail)| {
                sid == "chat-m3"
                    && *kind == TaskNoticeKind::ApprovalRequested
                    && detail.as_deref().is_some_and(|d| !d.is_empty())
            }),
            "expected cross-turn approval notice with detail, got: {notices:?}"
        );
        // rev-1/2/3 在前台 turn-2 进行中结束，不提前打扰，由 turn-2 与 auto 轮次终态通知。
        assert!(
            notices.iter().all(|(_, kind, _)| *kind != TaskNoticeKind::BackgroundTaskCompleted),
            "background tasks finishing during an active foreground turn should not double-notify: {notices:?}"
        );
        assert_eq!(
            notices
                .iter()
                .filter(|(sid, kind, _)| {
                    sid == "chat-m3" && *kind == TaskNoticeKind::TurnCompleted
                })
                .count(),
            3,
            "expected completion notices for turn-1, follow-up turn-2 and auto summary turn, got: {notices:?}"
        );

        server.abort();
    }

    #[tokio::test]
    async fn zcode_idle_background_task_and_active_disconnect_emit_notifications() {
        let dir = tempfile::tempdir().unwrap();
        let workspace_key = dir.path().display().to_string().to_lowercase();
        let manager = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let zcode_rt = ZCodeManagedRuntime::default();

        let (client_in, server_read) = duplex(16384);
        let (mut server_write, client_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(
            client_in,
            client_out,
            TransportConfig {
                inject_jsonrpc_version: false,
                ..TransportConfig::default()
            },
        );
        let key = RuntimeKey {
            agent: ID.into(),
            workspace: workspace_key.clone(),
            profile: None,
            policy_scope: None,
            manual_path: None,
            proxy: crate::config::current_effective_proxy(),
        };
        let _gen_id = zcode_rt
            .attach_instance(
                key,
                transport,
                streams,
                None,
                manager.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let id = msg["id"].clone();
                let method = msg["method"].as_str().unwrap_or_default();
                match method {
                    "session/create" => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {
                                "session": {"sessionId": "z-bg-1"},
                                "settings": {"model": {"current": {"providerId": "p", "modelId": "m"}, "available": []}}
                            }}),
                        )
                        .await;
                    }
                    "session/setMode" => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {"settings": {"permission": {"mode": "build"}}}}),
                        )
                        .await;
                    }
                    "session/send" => {
                        send_line(&mut server_write, json!({"id": id, "result": {"accepted": true}})).await;
                        send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.started","sessionId":"z-bg-1","turnId":"t1","payload":{"messageId":"m1"}}})).await;
                        send_line(&mut server_write, json!({"method":"session/event","params":{
                            "type":"session.updated","sessionId":"z-bg-1","turnId":"t1",
                            "payload":{"agentId":"bg-1","background":true,"parentToolCallId":"bg-1","childSessionId":"c1","description":"bg-1"}
                        }})).await;
                        send_line(&mut server_write, json!({"method":"session/event","params":{
                            "type":"session.updated","sessionId":"z-bg-1","turnId":"t1",
                            "payload":{"agentId":"bg-2","background":true,"parentToolCallId":"bg-2","childSessionId":"c2","description":"bg-2"}
                        }})).await;
                        // 主轮先结束，前台进入空闲
                        send_line(&mut server_write, json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"z-bg-1","turnId":"t1","payload":{}}})).await;
                        // 前台空闲期间 bg-1 失败结束 -> 应触发 BackgroundTaskFailed
                        send_line(&mut server_write, json!({"method":"session/event","params":{
                            "type":"session.updated","sessionId":"z-bg-1","turnId":Value::Null,
                            "payload":{"agentId":"bg-1","background":true,"parentToolCallId":"bg-1","childSessionId":"c1","status":"failed"}
                        }})).await;
                        // bg-2 仍在运行期间连接异常断开 -> 应触发 RuntimeDisconnected
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        drop(server_write);
                        break;
                    }
                    _ => {
                        send_line(&mut server_write, json!({"id": id, "result": {}})).await;
                    }
                }
            }
        });

        let choice = json!({"mode": "build"});
        zcode_rt
            .send(
                &manager,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-bg-disc",
                    project: 0,
                    cwd: dir.path(),
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "req-bg-1",
                    text: "run background",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if hub
                .snapshot_session("chat-bg-disc")
                .is_some_and(|s| s.control["control"]["disconnected"] == true)
            {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for disconnect");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let notices = sink.notifications.lock().unwrap().clone();
        assert!(
            notices.iter().any(|(sid, kind, _)| {
                sid == "chat-bg-disc" && *kind == TaskNoticeKind::TurnCompleted
            }),
            "expected TurnCompleted, got: {notices:?}"
        );
        assert!(
            notices.iter().any(|(sid, kind, _)| {
                sid == "chat-bg-disc" && *kind == TaskNoticeKind::BackgroundTaskFailed
            }),
            "expected BackgroundTaskFailed while foreground idle, got: {notices:?}"
        );
        assert!(
            notices.iter().any(|(sid, kind, _)| {
                sid == "chat-bg-disc" && *kind == TaskNoticeKind::RuntimeDisconnected
            }),
            "expected RuntimeDisconnected while bg-2 running, got: {notices:?}"
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn m3_init_failure_rolls_back_cleanly_allowing_retry() {
        let dir = tempfile::tempdir().unwrap();
        let workspace_key = dir.path().display().to_string().to_lowercase();
        let manager = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let zcode_rt = ZCodeManagedRuntime::default();

        let (client_in, server_read) = duplex(16384);
        let (mut server_write, client_out) = duplex(16384);
        let (transport, streams) = JsonRpcTransport::spawn(
            client_in,
            client_out,
            TransportConfig {
                inject_jsonrpc_version: false,
                ..TransportConfig::default()
            },
        );
        let key = RuntimeKey {
            agent: ID.into(),
            workspace: workspace_key.clone(),
            profile: None,
            policy_scope: None,
            manual_path: None,
            proxy: crate::config::current_effective_proxy(),
        };
        let _gen = zcode_rt
            .attach_instance(
                key,
                transport,
                streams,
                None,
                manager.clone(),
                hub.clone(),
                sink.clone(),
            )
            .unwrap();

        let server = tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            let mut attempt = 0u32;
            while let Some(line) = lines.next_line().await.unwrap() {
                let m: Value = serde_json::from_str(&line).unwrap();
                let Some(method) = m["method"].as_str() else { continue };
                let id = m["id"].clone();
                match method {
                    "session/create" => {
                        attempt += 1;
                        let sid = format!("z-retry-{attempt}");
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {
                                "session": {"sessionId": sid},
                                "settings": {"model": {"current": {"providerId": "p", "modelId": "m"}, "available": []}}
                            }}),
                        )
                        .await;
                    }
                    "session/setMode" => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "result": {"settings": {"permission": {"mode": "guarded"}}}}),
                        )
                        .await;
                    }
                    "session/subscribe" if attempt == 1 => {
                        send_line(
                            &mut server_write,
                            json!({"id": id, "error": {"code": -32000, "message": "temporary subscribe failure"}}),
                        )
                        .await;
                    }
                    "session/subscribe" => {
                        send_line(&mut server_write, json!({"id": id, "result": {}})).await;
                    }
                    "session/send" => {
                        send_line(&mut server_write, json!({"id": id, "result": {"accepted": true}})).await;
                    }
                    _ => {
                        send_line(&mut server_write, json!({"id": id, "result": {}})).await;
                    }
                }
            }
        });

        let choice = json!({"mode": "guarded"});
        // 首次发送在 session/subscribe 失败 -> 必须回滚单写者绑定和 hub，不锁死新会话。
        let first_err = zcode_rt
            .send(
                &manager,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-retry",
                    project: 0,
                    cwd: dir.path(),
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "req-fail",
                    text: "hello",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .err()
            .unwrap();
        assert!(first_err.contains("session/subscribe"));
        assert!(hub.snapshot_session("chat-retry").is_none());

        // 重试必须成功建立新原生会话，不能撞上 SingleWriterConflict。
        let second = zcode_rt
            .send(
                &manager,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "chat-retry",
                    project: 0,
                    cwd: dir.path(),
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "req-ok",
                    text: "hello",
                    choice: &choice,
                    images: &[],
                },
            )
            .await
            .unwrap();
        assert_eq!(second.native_id, "z-retry-2");
        assert!(second.delivered);
        server.abort();
    }

    #[test]
    fn t09_zcode_history_replay_splits_auto_summary_even_with_synthetic_user_parent() {
        let messages = vec![
            json!({
                "info": {"role": "user", "messageId": "msg-u1", "time": {"created": 100}},
                "parts": [{"type": "text", "text": "派发审查者"}]
            }),
            json!({
                "info": {"role": "assistant", "messageId": "msg-a1", "parentMessageId": "msg-u1", "time": {"completed": 200}},
                "parts": [{"type": "text", "text": "已派发。"}]
            }),
            // 合成用户消息（synthetic: true）不能被计入 visible_user_ids，否则会吞掉自动汇总分轮。
            json!({
                "info": {"role": "user", "messageId": "msg-bg-notif-9", "time": {"created": 290}},
                "parts": [{"type": "text", "synthetic": true, "text": "<background-notification>done</background-notification>"}]
            }),
            json!({
                "info": {"role": "assistant", "messageId": "msg-auto-1", "parentMessageId": "msg-bg-notif-9", "time": {"created": 300, "completed": 400}},
                "parts": [{"type": "text", "text": "后台审查者汇总完成。"}]
            }),
            json!({
                "info": {"role": "assistant", "messageId": "msg-auto-2", "parentMessageId": "msg-bg-notif-9", "time": {"completed": 450}},
                "parts": [{"type": "text", "text": "补充结论。"}]
            }),
        ];
        let history = transcript::replay(&messages);
        let turns = history["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["question"], "派发审查者");
        assert_eq!(turns[0]["reply"], "已派发。");
        assert!(turns[0].get("autoTurn").is_none());
        assert_eq!(turns[1]["autoTurn"], true);
        assert_eq!(turns[1]["question"], "");
        assert_eq!(turns[1]["reply"], "后台审查者汇总完成。\n\n补充结论。");
    }

    #[test]
    fn permission_owner_denies_conflicting_explicit_origin_without_single_task_fallback() {
        let mut track = SessionTrack {
            binding: Binding {
                session_id: "s1".into(),
                generation: "inst-1".into(),
            },
            native_id: "z1".into(),
            active_turn_id: Some("t-fg".into()),
            started_message_id: None,
            stop_requested_turn: None,
            stream: Stream::default(),
            pending_send: None,
            task_turns: HashMap::from([("job-1".into(), "t-origin".into())]),
            running_tasks: HashSet::from(["job-1".into()]),
            child_session_tasks: HashMap::from([("child-1".into(), "job-1".into())]),
            pending_approvals: HashMap::new(),
            resolved_request_ids: HashSet::new(),
            next_approval_seq: 0,
        };
        // 明确 origin 指向不存在的 child-999 -> 安全拒绝，绝不兜底误归属给 job-1。
        assert!(resolve_permission_owner(
            &track,
            &json!({"turnId": "child-turn", "origin": {"childSessionId": "child-999"}})
        )
        .is_none());
        // 明确 origin 命中 child-1 -> 归属 job-1 的原始轮次 t-origin，不被前台 t-fg 截胡。
        assert_eq!(
            resolve_permission_owner(
                &track,
                &json!({"origin": {"childSessionId": "child-1"}})
            ),
            Some((
                Owner::Task("job-1".into()),
                "t-origin".into(),
                Some("job-1".into())
            ))
        );
        // 父会话自身 origin（sessionId == native_id）和主代理 agentId 必须正常归属当前前台轮，不得误拒。
        assert_eq!(
            resolve_permission_owner(
                &track,
                &json!({"turnId": "t-fg", "origin": {"sessionId": "z1", "agentId": "main"}})
            ),
            Some((Owner::Turn("t-fg".into()), "t-fg".into(), None))
        );
        // 缺省 turnId 且仍有运行中后台任务时，不盲目归属前台；清空后台任务后再归属前台。
        track.running_tasks.clear();
        assert_eq!(
            resolve_permission_owner(&track, &json!({})),
            Some((Owner::Turn("t-fg".into()), "t-fg".into(), None))
        );

        // merge_session_settings 保留 available 列表不被 session/setModel 精简响应覆盖。
        let mut base = json!({
            "settings": {
                "model": {
                    "current": {"providerId": "p", "modelId": "m1"},
                    "available": [{"ref": {"providerId": "p", "modelId": "m1"}}]
                },
                "thoughtLevel": {"current": "low"}
            }
        });
        merge_session_settings(
            &mut base,
            &json!({
                "settings": {
                    "model": {"current": {"providerId": "p", "modelId": "m2"}},
                    "thoughtLevel": {"current": "high"}
                }
            }),
        );
        assert_eq!(base["settings"]["model"]["current"]["modelId"], "m2");
        assert_eq!(base["settings"]["model"]["available"].as_array().unwrap().len(), 1);
        assert_eq!(base["settings"]["thoughtLevel"]["current"], "high");
    }

    #[tokio::test]
    #[ignore = "uses real ZCode Desktop CLI account quota"]
    async fn live_zcode_managed_subagent_followup_auto_turn_and_cross_turn_approval() {
        let dir = std::env::temp_dir().join(format!("creel-live-zcode-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let workspace_key = dir.display().to_string().to_lowercase();

        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();
        let sink = Arc::new(TestSink::default());
        let rt = ZCodeManagedRuntime::default();

        struct Cleanup {
            mgr: RuntimeManager,
            dirs: Vec<std::path::PathBuf>,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                self.mgr.kill_all_now();
                for dir in &self.dirs {
                    for _ in 0..20 {
                        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }
        let dir_b = std::env::temp_dir().join(format!("creel-live-zcode-build-{}", now_ms()));
        std::fs::create_dir_all(&dir_b).unwrap();
        let _guard = Cleanup {
            mgr: mgr.clone(),
            dirs: vec![dir.clone(), dir_b.clone()],
        };

        let start = std::time::Instant::now();

        // 场景 A：guarded 模式，后台子 Agent + 主轮结束后追问 + 原生自动汇总轮（T02/T03/T09）
        let choice_guarded = json!({"mode": "guarded"});
        let prompt_a = "Isolated lifecycle test. Spawn exactly one native background subagent. Its task: without tools or files, list numbers 1 to 500 then say CHILD_DONE. You must immediately reply PARENT_DONE and end your turn WITHOUT waiting. If unavailable say UNSUPPORTED. No shell commands, no file access, no other tools.";

        eprintln!("[live-zcode-A] sending turn 1 (guarded) in {}", dir.display());
        let ra1 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-zcode-a",
                    project: 0,
                    cwd: &dir,
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "za-req-1",
                    text: prompt_a,
                    choice: &choice_guarded,
                    images: &[],
                },
            )
            .await
            .expect("zcode A turn 1 send failed");
        eprintln!(
            "[live-zcode-A +{:.2}s] turn 1 sent: native={} gen={}",
            start.elapsed().as_secs_f64(),
            ra1.native_id,
            ra1.binding.generation
        );

        let t1_deadline = std::time::Instant::now() + Duration::from_secs(90);
        while std::time::Instant::now() < t1_deadline {
            if let Some(snap) = hub.snapshot_session("live-zcode-a") {
                if snap.turns.first().and_then(|t| t.outcome.as_deref()).is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let snap_a1 = hub.snapshot_session("live-zcode-a").expect("missing snap_a1");
        eprintln!(
            "[live-zcode-A +{:.2}s] turn 1 done: outcome={:?} reply={:?} blocks={} active={:?}",
            start.elapsed().as_secs_f64(),
            snap_a1.turns[0].outcome,
            snap_a1.turns[0].reply.chars().take(120).collect::<String>(),
            snap_a1.turns[0].blocks.len(),
            mgr.active_work_session_ids()
        );
        assert_eq!(snap_a1.turns[0].outcome.as_deref(), Some("completed"));

        // 立刻追问 FOLLOW_OK
        eprintln!("[live-zcode-A +{:.2}s] sending turn 2 follow-up", start.elapsed().as_secs_f64());
        let ra2 = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-zcode-a",
                    project: 0,
                    cwd: &dir,
                    workspace_key: &workspace_key,
                    is_no_project: false,
                    existing_native: Some(&ra1.native_id),
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "za-req-2",
                    text: "Reply only FOLLOW_OK. Do not wait. No tools.",
                    choice: &choice_guarded,
                    images: &[],
                },
            )
            .await
            .expect("zcode A turn 2 follow-up failed");
        assert_eq!(ra2.binding.generation, ra1.binding.generation);

        // 等待追问完成、后台任务结束及可能的自动汇总轮完成（最多 120s）
        let settle_deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut saw_auto_turn = false;
        let mut idle_since: Option<std::time::Instant> = None;
        while std::time::Instant::now() < settle_deadline {
            if let Some(snap) = hub.snapshot_session("live-zcode-a") {
                if snap.turns.iter().any(|t| t.auto_turn) {
                    saw_auto_turn = true;
                }
                let all_turns_done = snap.turns.len() >= 2 && snap.turns.iter().all(|t| t.outcome.is_some());
                let active = mgr.active_work_session_ids().contains("live-zcode-a");
                if all_turns_done && !active {
                    let since = *idle_since.get_or_insert_with(std::time::Instant::now);
                    if saw_auto_turn || since.elapsed() >= Duration::from_secs(8) {
                        break;
                    }
                } else {
                    idle_since = None;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let snap_a2 = hub.snapshot_session("live-zcode-a").expect("missing snap_a2");
        for (i, t) in snap_a2.turns.iter().enumerate() {
            eprintln!(
                "[live-zcode-A] turn[{i}]: id={} auto={} outcome={:?} q={:?} reply={:?} bg_blocks={:?}",
                t.turn_id,
                t.auto_turn,
                t.outcome,
                t.question.chars().take(40).collect::<String>(),
                t.reply.chars().take(120).collect::<String>(),
                t.blocks
                    .iter()
                    .filter(|b| b["background"] == true)
                    .map(|b| (b["id"].clone(), b["status"].clone()))
                    .collect::<Vec<_>>()
            );
        }
        assert!(snap_a2.turns.len() >= 2);
        assert!(
            snap_a2.turns.iter().any(|t| t.reply.contains("FOLLOW_OK")),
            "expected FOLLOW_OK in turns"
        );
        for t in snap_a2.turns.iter().filter(|t| t.auto_turn) {
            assert!(t.question.is_empty(), "autoTurn must not fabricate user question");
        }

        // 场景 B：build 模式真实跨轮审批（T01）
        let workspace_key_b = dir_b.display().to_string().to_lowercase();
        let choice_build = json!({"mode": "build"});
        let prompt_b = "Isolated test. Spawn one native BACKGROUND subagent. Its only task: use the Write tool once to create a file m0-test.txt containing OK in this empty workspace. If denied report DENIED and do not retry. No other tools or actions. Parent must immediately reply PARENT_DONE without waiting. Do not create file yourself.";

        eprintln!("[live-zcode-B] sending build mode cross-turn approval test in {}", dir_b.display());
        let rb = rt
            .send(
                &mgr,
                &hub,
                sink.clone(),
                ManagedSendParams {
                    session_id: "live-zcode-b",
                    project: 1,
                    cwd: &dir_b,
                    workspace_key: &workspace_key_b,
                    is_no_project: false,
                    existing_native: None,
                    manual_path: None,
                    source: Some("zcode_desktop"),
                    request_id: "zb-req-1",
                    text: prompt_b,
                    choice: &choice_build,
                    images: &[],
                },
            )
            .await
            .expect("zcode B send failed");

        let b_deadline = std::time::Instant::now() + Duration::from_secs(100);
        let mut handled_approvals: HashSet<String> = HashSet::new();
        let mut saw_cross_turn_approval = false;
        let mut idle_b: Option<std::time::Instant> = None;
        while std::time::Instant::now() < b_deadline {
            if let Some(snap) = hub.snapshot_session("live-zcode-b") {
                let main_done = snap.turns.first().and_then(|t| t.outcome.as_deref()).is_some();
                for t in &snap.turns {
                    for b in &t.blocks {
                        if b["kind"] == "approval" && b["status"] == "pending" {
                            if let Some(aid) = b["approval"]["id"].as_str() {
                                if handled_approvals.insert(aid.to_owned()) {
                                    let deny_opt = b["approval"]["options"]
                                        .as_array()
                                        .and_then(|opts| {
                                            opts.iter()
                                                .find(|o| o["tone"] == "deny" || o["kind"] == "reject_once")
                                                .and_then(|o| o["id"].as_str())
                                        })
                                        .unwrap_or("deny")
                                        .to_owned();
                                    if main_done {
                                        saw_cross_turn_approval = true;
                                    }
                                    eprintln!(
                                        "[live-zcode-B +{:.2}s] approval arrived! aid={} turn={} taskId={:?} main_done={} replying option={}",
                                        start.elapsed().as_secs_f64(),
                                        aid,
                                        t.turn_id,
                                        b.get("taskId"),
                                        main_done,
                                        deny_opt
                                    );
                                    hub.respond_permission(
                                        "live-zcode-b",
                                        &rb.binding.generation,
                                        aid,
                                        &deny_opt,
                                    )
                                    .await
                                    .expect("respond_permission failed");
                                }
                            }
                        }
                    }
                }
                let all_done = !snap.turns.is_empty() && snap.turns.iter().all(|t| t.outcome.is_some());
                let active = mgr.active_work_session_ids().contains("live-zcode-b");
                if all_done && !active && (!handled_approvals.is_empty() || main_done) {
                    let since = *idle_b.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed() >= Duration::from_secs(10) {
                        break;
                    }
                } else {
                    idle_b = None;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let file_created = dir_b.join("m0-test.txt").exists();
        let snap_b = hub.snapshot_session("live-zcode-b").expect("missing snap_b");
        eprintln!(
            "[live-zcode-B +{:.2}s] done: turns={} handled_approvals={:?} saw_cross_turn={} file_created={}",
            start.elapsed().as_secs_f64(),
            snap_b.turns.len(),
            handled_approvals,
            saw_cross_turn_approval,
            file_created
        );
        for (i, t) in snap_b.turns.iter().enumerate() {
            eprintln!(
                "[live-zcode-B] turn[{i}]: id={} auto={} outcome={:?} reply={:?}",
                t.turn_id,
                t.auto_turn,
                t.outcome,
                t.reply.chars().take(120).collect::<String>()
            );
        }
        assert!(!handled_approvals.is_empty(), "expected at least one real approval request in build mode");
        assert!(!file_created, "denied Write approval must NOT create m0-test.txt");
    }
}
