//! 统一运行时管理器（RuntimeManager）。
//!
//! 负责：
//! - 按工作区与配置作用域划分受管实例；
//! - 为每次连接分配单调递增的实例代次（`generation`）；
//! - 原子维护 `(agent, scope, native_id) <-> session_id` 反向索引，阻止双写者；
//! - 维护配置代次（`config_epoch`）失效与旧代次安全排空；
//! - 协调 CLI 登录/更新/安装维护互斥与空闲排空（RAII `MaintenanceGuard`）；
//! - 在单一临界区内复核全部会话修订号、借用租约、在途 RPC、入站待处理消息与会话级自动续轮宽限期，安全回收空闲实例；
//! - 隔离处理异常断连与无响应实例（`Unresponsive` 绝不静默淘汰），按会话去重统计活跃工作数供托盘和关窗判定。
#![allow(dead_code)]
use super::{process_tree::ManagedProcess, transport::JsonRpcTransport};
use crate::runtime_contract::{Binding, Change, Session};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// 后台子任务结束后到原生自动续轮开始前的宽限窗口，避免间隙误回收。
pub(crate) const DEFAULT_AUTO_TURN_GRACE: Duration = Duration::from_secs(10);
pub(crate) const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RuntimeKey {
    pub agent: String,
    pub workspace: String,
    pub profile: Option<String>,
    pub policy_scope: Option<String>,
    pub manual_path: Option<String>,
    pub proxy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct IdentityKey {
    pub agent: String,
    pub scope: String,
    pub native_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstanceState {
    Active,
    Draining,
    Unresponsive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RuntimeError {
    MaintenanceActive { agent: String },
    AgentBusy { agent: String },
    InstanceUnavailable { generation: String },
    SingleWriterConflict { native_id: String, owner_session: String },
    SessionAlreadyBound { session_id: String, generation: String },
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuntimeError::MaintenanceActive { agent } => {
                write!(f, "CLI maintenance in progress for {agent}")
            }
            RuntimeError::AgentBusy { agent } => {
                write!(f, "Agent {agent} has active work")
            }
            RuntimeError::InstanceUnavailable { generation } => {
                write!(f, "Runtime instance {generation} is unavailable")
            }
            RuntimeError::SingleWriterConflict {
                native_id,
                owner_session,
            } => {
                write!(
                    f,
                    "Native session {native_id} already has active writer {owner_session}"
                )
            }
            RuntimeError::SessionAlreadyBound {
                session_id,
                generation,
            } => {
                write!(
                    f,
                    "Session {session_id} is still bound to live generation {generation}"
                )
            }
        }
    }
}

/// 锁外执行优雅停机与进程树回收的句柄。
pub(crate) struct ShutdownHandle {
    pub generation: String,
    transport: JsonRpcTransport,
    process: Option<ManagedProcess>,
}

impl ShutdownHandle {
    pub(crate) async fn shutdown(self, grace: Duration) {
        self.transport.close_stdin();
        if let Some(proc) = self.process {
            proc.shutdown(grace).await;
        }
        self.transport.force_close("shutdown");
    }

    pub(crate) fn kill_now(mut self) {
        self.transport.force_close("shutdown");
        if let Some(mut proc) = self.process.take() {
            proc.kill_tree();
        }
    }

    /// 在后台异步运行时优雅关闭一组实例（同步 Tauri 命令也能走 Tauri 全局异步运行时，不退化为强杀）。
    pub(crate) fn spawn_all(handles: Vec<Self>, grace: Duration) {
        if handles.is_empty() {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            for handle in handles {
                rt.spawn(async move {
                    handle.shutdown(grace).await;
                });
            }
        } else if cfg!(test) {
            for handle in handles {
                handle.kill_now();
            }
        } else {
            for handle in handles {
                tauri::async_runtime::spawn(async move {
                    handle.shutdown(grace).await;
                });
            }
        }
    }
}

/// 借用活跃实例的 RAII 租约：持有期间阻止空闲回收并自动在释放时刷新 `last_activity`。
pub(crate) struct InstanceLease {
    manager: RuntimeManager,
    generation: String,
    transport: JsonRpcTransport,
}

impl InstanceLease {
    pub(crate) fn generation(&self) -> &str {
        &self.generation
    }

    pub(crate) fn transport(&self) -> &JsonRpcTransport {
        &self.transport
    }
}

impl Drop for InstanceLease {
    fn drop(&mut self) {
        let mut state = self.manager.inner.lock().unwrap();
        let now = Instant::now();
        if let Some(inst) = state.instances.get_mut(&self.generation) {
            inst.active_leases = inst.active_leases.saturating_sub(1);
            inst.last_activity = now;
        }
        let drained = state.collect_reapable_draining(now);
        drop(state);
        ShutdownHandle::spawn_all(drained, DEFAULT_SHUTDOWN_GRACE);
    }
}

/// 空闲回收观测快照：回收前必须在锁内逐项复核所有绑定修订号、租约、在途 RPC 与入站消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IdleCandidate {
    pub generation: String,
    pub observed_revisions: BTreeMap<String, u32>,
}

struct ManagedInstance {
    generation: String,
    key: RuntimeKey,
    config_epoch: u64,
    state: InstanceState,
    transport: JsonRpcTransport,
    process: Option<ManagedProcess>,
    bound_sessions: BTreeSet<String>,
    active_leases: usize,
    last_activity: Instant,
}

struct SessionEntry {
    agent: String,
    contract: Session,
    identity: Option<IdentityKey>,
    pending_auto_turn_until: Option<Instant>,
}

#[derive(Default)]
struct ManagerState {
    next_generation: u64,
    global_epoch: u64,
    agent_epochs: HashMap<String, u64>,
    maintaining: BTreeSet<String>,
    instances: HashMap<String, ManagedInstance>,
    sessions: HashMap<String, SessionEntry>,
    native_writers: HashMap<IdentityKey, String>,
}

impl ManagerState {
    fn current_epoch(&self, agent: &str) -> u64 {
        let local = self.agent_epochs.get(agent).copied().unwrap_or(0);
        self.global_epoch.saturating_add(local)
    }

    fn instance_has_active_work(&self, inst: &ManagedInstance) -> bool {
        if inst.active_leases > 0
            || inst.transport.in_flight_rpcs() > 0
            || inst.transport.pending_inbound() > 0
        {
            return true;
        }
        inst.bound_sessions.iter().any(|sid| {
            self.sessions.get(sid).is_some_and(|entry| {
                !entry.contract.control().is_disconnected() && entry.contract.control().has_work()
            })
        })
    }

    fn instance_within_auto_turn_grace(&self, inst: &ManagedInstance, now: Instant) -> bool {
        inst.bound_sessions.iter().any(|sid| {
            self.sessions.get(sid).is_some_and(|entry| {
                !entry.contract.control().is_disconnected()
                    && entry
                        .pending_auto_turn_until
                        .is_some_and(|until| now < until)
            })
        })
    }

    fn live_writer_for(&self, id_key: &IdentityKey) -> Option<&str> {
        let owner = self.native_writers.get(id_key)?;
        let live = self
            .sessions
            .get(owner)
            .is_some_and(|e| !e.contract.control().is_disconnected());
        live.then_some(owner.as_str())
    }

    fn remove_instance_for_shutdown(
        &mut self,
        generation: &str,
        mark_sessions_disconnected: bool,
    ) -> Option<(ShutdownHandle, Vec<(String, Value)>)> {
        let inst = self.instances.remove(generation)?;
        let mut updates = Vec::new();
        for sid in &inst.bound_sessions {
            if let Some(entry) = self.sessions.get_mut(sid) {
                if entry.contract.binding().generation != generation {
                    continue;
                }
                if let Some(id_key) = entry.identity.as_ref() {
                    if self.native_writers.get(id_key).map(String::as_str) == Some(sid.as_str()) {
                        self.native_writers.remove(id_key);
                    }
                }
                entry.pending_auto_turn_until = None;
                if mark_sessions_disconnected {
                    let binding = entry.contract.binding().clone();
                    if entry.contract.apply(&binding, Change::Disconnect) {
                        if let Ok(snap) = serde_json::to_value(&entry.contract) {
                            updates.push((sid.clone(), snap));
                        }
                    }
                } else {
                    self.sessions.remove(sid);
                }
            }
        }
        let handle = ShutdownHandle {
            generation: inst.generation,
            transport: inst.transport,
            process: inst.process,
        };
        Some((handle, updates))
    }

    fn collect_reapable_draining(&mut self, now: Instant) -> Vec<ShutdownHandle> {
        let ids: Vec<String> = self
            .instances
            .values()
            .filter(|inst| {
                inst.state == InstanceState::Draining
                    && !self.instance_has_active_work(inst)
                    && !self.instance_within_auto_turn_grace(inst, now)
            })
            .map(|inst| inst.generation.clone())
            .collect();
        let mut out = Vec::with_capacity(ids.len());
        for gen_id in ids {
            if let Some((handle, _)) = self.remove_instance_for_shutdown(&gen_id, false) {
                out.push(handle);
            }
        }
        out
    }
}

/// CLI 登录/更新/安装期间持有的维护互斥守卫。
/// Drop 时自动释放维护锁并递增该助手配置代次，确保失败或取消都不会泄漏锁。
pub(crate) struct MaintenanceGuard {
    manager: RuntimeManager,
    agent: String,
    released: bool,
}

impl Drop for MaintenanceGuard {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            let mut state = self.manager.inner.lock().unwrap();
            state.maintaining.remove(&self.agent);
            let entry = state.agent_epochs.entry(self.agent.clone()).or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct RuntimeManager {
    inner: Arc<Mutex<ManagerState>>,
}

impl RuntimeManager {
    /// 查找并借用可复用的当前代次活跃实例，返回带 RAII 租约的句柄（防止借出到使用间被回收）。
    pub(crate) fn find_reusable(
        &self,
        key: &RuntimeKey,
    ) -> Result<Option<InstanceLease>, RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        if state.maintaining.contains(&key.agent) {
            return Err(RuntimeError::MaintenanceActive {
                agent: key.agent.clone(),
            });
        }
        let expected_epoch = state.current_epoch(&key.agent);
        let chosen = state
            .instances
            .values()
            .filter(|inst| {
                inst.state == InstanceState::Active
                    && inst.config_epoch == expected_epoch
                    && inst.key == *key
                    && !inst.transport.is_closing_or_closed()
            })
            .max_by_key(|inst| inst.last_activity)
            .map(|inst| inst.generation.clone());
        let Some(generation) = chosen else {
            return Ok(None);
        };
        let inst = state.instances.get_mut(&generation).unwrap();
        inst.active_leases += 1;
        inst.last_activity = Instant::now();
        let transport = inst.transport.clone();
        Ok(Some(InstanceLease {
            manager: self.clone(),
            generation,
            transport,
        }))
    }

    /// 按指定实例代次借用活跃租约（复用已有会话绑定时防空闲回收竞态）。
    pub(crate) fn acquire_lease(
        &self,
        generation: &str,
    ) -> Result<Option<InstanceLease>, RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        let Some(agent) = state
            .instances
            .get(generation)
            .map(|inst| inst.key.agent.clone())
        else {
            return Ok(None);
        };
        if state.maintaining.contains(&agent) {
            return Err(RuntimeError::MaintenanceActive { agent });
        }
        let Some(inst) = state.instances.get_mut(generation) else {
            return Ok(None);
        };
        if inst.state != InstanceState::Active || inst.transport.is_closing_or_closed() {
            return Ok(None);
        }
        inst.active_leases += 1;
        inst.last_activity = Instant::now();
        let transport = inst.transport.clone();
        Ok(Some(InstanceLease {
            manager: self.clone(),
            generation: generation.to_owned(),
            transport,
        }))
    }

    /// 首次发送在提交前失败时回滚未落地的绑定与单写者索引，避免重试撞上 `SingleWriterConflict`。
    pub(crate) fn rollback_unbound_session(&self, session_id: &str, binding: &Binding) {
        let mut state = self.inner.lock().unwrap();
        let matches = state
            .sessions
            .get(session_id)
            .is_some_and(|e| e.contract.binding() == binding);
        if !matches {
            return;
        }
        if let Some(entry) = state.sessions.remove(session_id) {
            if let Some(id_key) = entry.identity.as_ref() {
                if state.native_writers.get(id_key).map(String::as_str) == Some(session_id) {
                    state.native_writers.remove(id_key);
                }
            }
        }
        if let Some(inst) = state.instances.get_mut(&binding.generation) {
            inst.bound_sessions.remove(session_id);
        }
    }

    /// 登记一个新启动的受管实例，返回唯一实例代次。
    pub(crate) fn register_instance(
        &self,
        key: RuntimeKey,
        transport: JsonRpcTransport,
        process: Option<ManagedProcess>,
    ) -> Result<String, RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        if state.maintaining.contains(&key.agent) {
            return Err(RuntimeError::MaintenanceActive { agent: key.agent });
        }
        state.next_generation += 1;
        let generation = format!("inst-{}", state.next_generation);
        let config_epoch = state.current_epoch(&key.agent);
        state.instances.insert(
            generation.clone(),
            ManagedInstance {
                generation: generation.clone(),
                key,
                config_epoch,
                state: InstanceState::Active,
                transport,
                process,
                bound_sessions: BTreeSet::new(),
                active_leases: 0,
                last_activity: Instant::now(),
            },
        );
        Ok(generation)
    }

    pub(crate) fn transport(&self, generation: &str) -> Option<JsonRpcTransport> {
        self.inner
            .lock()
            .unwrap()
            .instances
            .get(generation)
            .map(|i| i.transport.clone())
    }

    pub(crate) fn instance_state(&self, generation: &str) -> Option<InstanceState> {
        self.inner
            .lock()
            .unwrap()
            .instances
            .get(generation)
            .map(|i| i.state)
    }

    /// 将 Creel 会话绑定到指定活跃实例代次；若已知原生身份则原子校验单写者。
    pub(crate) fn bind_session(
        &self,
        session_id: &str,
        generation: &str,
        identity: Option<IdentityKey>,
    ) -> Result<Binding, RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        let agent = {
            let inst = state.instances.get(generation).ok_or_else(|| {
                RuntimeError::InstanceUnavailable {
                    generation: generation.to_owned(),
                }
            })?;
            if inst.state != InstanceState::Active || inst.transport.is_closing_or_closed() {
                return Err(RuntimeError::InstanceUnavailable {
                    generation: generation.to_owned(),
                });
            }
            if state.maintaining.contains(&inst.key.agent) {
                return Err(RuntimeError::MaintenanceActive {
                    agent: inst.key.agent.clone(),
                });
            }
            inst.key.agent.clone()
        };

        if let Some(ref id_key) = identity {
            if let Some(owner) = state.live_writer_for(id_key) {
                if owner != session_id {
                    return Err(RuntimeError::SingleWriterConflict {
                        native_id: id_key.native_id.clone(),
                        owner_session: owner.to_owned(),
                    });
                }
            }
        }

        if let Some(existing) = state.sessions.get(session_id) {
            if !existing.contract.control().is_disconnected() {
                if existing.contract.binding().generation != generation {
                    return Err(RuntimeError::SessionAlreadyBound {
                        session_id: session_id.to_owned(),
                        generation: existing.contract.binding().generation.clone(),
                    });
                }
                let existing_binding = existing.contract.binding().clone();
                if let Some(id_key) = identity {
                    if let Some(cur_id) = existing.identity.as_ref() {
                        if cur_id != &id_key {
                            return Err(RuntimeError::SingleWriterConflict {
                                native_id: id_key.native_id,
                                owner_session: session_id.to_owned(),
                            });
                        }
                    } else {
                        state
                            .sessions
                            .get_mut(session_id)
                            .unwrap()
                            .identity = Some(id_key.clone());
                        state
                            .native_writers
                            .insert(id_key, session_id.to_owned());
                    }
                }
                return Ok(existing_binding);
            }
        }

        let binding = Binding {
            session_id: session_id.to_owned(),
            generation: generation.to_owned(),
        };
        if let Some(ref id_key) = identity {
            state
                .native_writers
                .insert(id_key.clone(), session_id.to_owned());
        }
        state.sessions.insert(
            session_id.to_owned(),
            SessionEntry {
                agent,
                contract: Session::new(binding.clone()),
                identity,
                pending_auto_turn_until: None,
            },
        );
        if let Some(inst) = state.instances.get_mut(generation) {
            inst.bound_sessions.insert(session_id.to_owned());
            inst.last_activity = Instant::now();
        }
        Ok(binding)
    }

    /// 首次确认原生会话 ID 后原子建立单写者反向索引；已有不同原生身份时拒绝覆盖。
    pub(crate) fn bind_native_identity(
        &self,
        binding: &Binding,
        identity: IdentityKey,
    ) -> Result<(), RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(owner) = state.live_writer_for(&identity) {
            if owner != binding.session_id {
                return Err(RuntimeError::SingleWriterConflict {
                    native_id: identity.native_id,
                    owner_session: owner.to_owned(),
                });
            }
        }
        let Some(entry) = state.sessions.get_mut(&binding.session_id) else {
            return Err(RuntimeError::InstanceUnavailable {
                generation: binding.generation.clone(),
            });
        };
        if entry.contract.binding() != binding || entry.contract.control().is_disconnected() {
            return Err(RuntimeError::InstanceUnavailable {
                generation: binding.generation.clone(),
            });
        }
        if let Some(existing) = entry.identity.as_ref() {
            if existing == &identity {
                return Ok(());
            }
            return Err(RuntimeError::SingleWriterConflict {
                native_id: identity.native_id,
                owner_session: binding.session_id.clone(),
            });
        }
        entry.identity = Some(identity.clone());
        state
            .native_writers
            .insert(identity, binding.session_id.clone());
        Ok(())
    }

    /// 按原生身份查找当前未断连的活跃绑定会话 ID。
    pub(crate) fn session_for_native(&self, identity: &IdentityKey) -> Option<String> {
        let state = self.inner.lock().unwrap();
        state.live_writer_for(identity).map(str::to_owned)
    }

    /// 对指定绑定应用控制状态转换，返回最新全量控制快照（若被拒绝、实例不活跃或代次不匹配返回 None）。
    /// - 新请求 `Change::Submit` 仅在实例 `Active`、未关闭且未处于维护锁时受理；
    /// - 禁止经此接口直接传 `Change::Disconnect`（必须走 `handle_disconnect` 以保证绑定与单写者原子清理）；
    /// - 既有工作的事件（`Finish`/`Task`/`Ask`/`Resolve`/`Receipt`/自动轮 `Start(_, None)`）在 `Draining` 上继续放行。
    pub(crate) fn apply_change(
        &self,
        binding: &Binding,
        change: Change<'_>,
    ) -> (Option<Value>, Vec<ShutdownHandle>) {
        self.apply_change_with_grace(binding, change, DEFAULT_AUTO_TURN_GRACE)
    }

    pub(crate) fn apply_change_with_grace(
        &self,
        binding: &Binding,
        change: Change<'_>,
        auto_turn_grace: Duration,
    ) -> (Option<Value>, Vec<ShutdownHandle>) {
        if matches!(change, Change::Disconnect) {
            return (None, Vec::new());
        }
        let mut state = self.inner.lock().unwrap();
        let Some(inst) = state.instances.get(&binding.generation) else {
            return (None, Vec::new());
        };
        if matches!(change, Change::Submit(_))
            && (inst.state != InstanceState::Active
                || inst.transport.is_closing_or_closed()
                || state.maintaining.contains(&inst.key.agent))
        {
            return (None, Vec::new());
        }

        let is_task_terminal = matches!(change, Change::Task(_, _, s) if s.is_terminal());
        let is_auto_turn_start = matches!(change, Change::Start(_, None));
        let now = Instant::now();

        let snap = {
            let Some(entry) = state.sessions.get_mut(&binding.session_id) else {
                return (None, Vec::new());
            };
            if !entry.contract.apply(binding, change) {
                return (None, Vec::new());
            }
            if is_task_terminal && !auto_turn_grace.is_zero() {
                let until = now + auto_turn_grace;
                entry.pending_auto_turn_until = Some(
                    entry
                        .pending_auto_turn_until
                        .map_or(until, |prev| prev.max(until)),
                );
            } else if is_auto_turn_start {
                entry.pending_auto_turn_until = None;
            }
            serde_json::to_value(&entry.contract).ok()
        };

        if let Some(inst) = state.instances.get_mut(&binding.generation) {
            inst.last_activity = now;
        }

        let drained = state.collect_reapable_draining(now);
        (snap, drained)
    }

    /// 读取会话当前权威控制快照（用于 WebView 重载后恢复状态）。
    pub(crate) fn session_snapshot(&self, session_id: &str) -> Option<Value> {
        let state = self.inner.lock().unwrap();
        state
            .sessions
            .get(session_id)
            .and_then(|entry| serde_json::to_value(&entry.contract).ok())
    }

    /// 按会话去重返回有活跃工作（前台轮次、后台任务、待审批或待确认发送）的会话 ID 集合；
    /// 仅有空闲常驻进程或已断连失效的绑定不计入活跃。
    pub(crate) fn active_work_session_ids(&self) -> std::collections::HashSet<String> {
        let state = self.inner.lock().unwrap();
        state
            .sessions
            .iter()
            .filter(|(_, entry)| {
                !entry.contract.control().is_disconnected() && entry.contract.control().has_work()
            })
            .map(|(sid, _)| sid.clone())
            .collect()
    }

    pub(crate) fn active_work_session_count(&self) -> usize {
        self.active_work_session_ids().len()
    }

    /// 供 `load_session` / `fork_session` 检查受管会话或同原生会话是否处于活跃状态（含自动续轮宽限期）。
    pub(crate) fn is_session_or_native_busy(
        &self,
        agent: &str,
        session_id: Option<&str>,
        native_id: &str,
    ) -> bool {
        let state = self.inner.lock().unwrap();
        let now = Instant::now();
        let entry_busy = |entry: &SessionEntry| {
            entry.agent == agent
                && !entry.contract.control().is_disconnected()
                && (entry.contract.control().has_work()
                    || entry
                        .pending_auto_turn_until
                        .is_some_and(|until| now < until))
        };
        if let Some(sid) = session_id {
            if state.sessions.get(sid).is_some_and(entry_busy) {
                return true;
            }
        }
        state.sessions.values().any(|entry| {
            entry_busy(entry)
                && entry
                    .identity
                    .as_ref()
                    .is_some_and(|id| id.native_id == native_id)
        })
    }

    pub(crate) fn agent_has_active_work(&self, agent: &str) -> bool {
        let state = self.inner.lock().unwrap();
        state
            .instances
            .values()
            .any(|inst| inst.key.agent == agent && state.instance_has_active_work(inst))
            || state.sessions.values().any(|entry| {
                entry.agent == agent
                    && !entry.contract.control().is_disconnected()
                    && entry.contract.control().has_work()
            })
    }

    /// 配置变更（CLI 路径、账户、缓存清理等）时使指定助手旧代次停止接收新会话，
    /// 立即排空无活跃工作的旧实例，保留仍有活跃任务的旧实例直至其完成。
    pub(crate) fn invalidate_agent(&self, agent: &str) -> Vec<ShutdownHandle> {
        let mut state = self.inner.lock().unwrap();
        let entry = state.agent_epochs.entry(agent.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
        for inst in state.instances.values_mut() {
            if inst.key.agent == agent && inst.state == InstanceState::Active {
                inst.state = InstanceState::Draining;
            }
        }
        state.collect_reapable_draining(Instant::now())
    }

    /// 全局配置变更（如网络代理切换）时使全部助手旧代次进入排空。
    pub(crate) fn invalidate_all(&self) -> Vec<ShutdownHandle> {
        let mut state = self.inner.lock().unwrap();
        state.global_epoch = state.global_epoch.saturating_add(1);
        for inst in state.instances.values_mut() {
            if inst.state == InstanceState::Active {
                inst.state = InstanceState::Draining;
            }
        }
        state.collect_reapable_draining(Instant::now())
    }

    /// CLI 维护（登录/更新/安装）入口：
    /// 先阻止新实例与新请求，再在同一临界区核对活跃工作；
    /// 若存在冲突立即解除阻止并返回 `AgentBusy`，否则排空空闲实例并返回 RAII 守卫。
    pub(crate) fn begin_maintenance(
        &self,
        agent: &str,
    ) -> Result<(MaintenanceGuard, Vec<ShutdownHandle>), RuntimeError> {
        let mut state = self.inner.lock().unwrap();
        if state.maintaining.contains(agent) {
            return Err(RuntimeError::MaintenanceActive {
                agent: agent.to_owned(),
            });
        }
        state.maintaining.insert(agent.to_owned());

        let has_busy = state
            .instances
            .values()
            .any(|inst| inst.key.agent == agent && state.instance_has_active_work(inst))
            || state.sessions.values().any(|entry| {
                entry.agent == agent
                    && !entry.contract.control().is_disconnected()
                    && entry.contract.control().has_work()
            });
        if has_busy {
            state.maintaining.remove(agent);
            return Err(RuntimeError::AgentBusy {
                agent: agent.to_owned(),
            });
        }

        let entry = state.agent_epochs.entry(agent.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
        let ids: Vec<String> = state
            .instances
            .values()
            .filter(|inst| inst.key.agent == agent)
            .map(|inst| inst.generation.clone())
            .collect();
        let mut drained = Vec::with_capacity(ids.len());
        for gen_id in ids {
            if let Some((handle, _)) = state.remove_instance_for_shutdown(&gen_id, false) {
                drained.push(handle);
            }
        }
        Ok((
            MaintenanceGuard {
                manager: self.clone(),
                agent: agent.to_owned(),
                released: false,
            },
            drained,
        ))
    }

    /// 观测当前满足空闲条件的候选实例及其所有绑定会话的 revision。
    /// `Unresponsive` 故障实例绝不作为空闲候选，必须由 `handle_disconnect` 单独收口。
    pub(crate) fn observe_idle_candidates(&self, idle_ttl: Duration) -> Vec<IdleCandidate> {
        let state = self.inner.lock().unwrap();
        let now = Instant::now();
        let mut candidates = Vec::new();
        for inst in state.instances.values() {
            if inst.state == InstanceState::Unresponsive
                || state.instance_has_active_work(inst)
                || state.instance_within_auto_turn_grace(inst, now)
            {
                continue;
            }
            let expired = inst.state == InstanceState::Draining
                || now.saturating_duration_since(inst.last_activity) >= idle_ttl;
            if !expired {
                continue;
            }
            let mut observed_revisions = BTreeMap::new();
            for sid in &inst.bound_sessions {
                if let Some(entry) = state.sessions.get(sid) {
                    observed_revisions.insert(sid.clone(), entry.contract.revision());
                }
            }
            candidates.push(IdleCandidate {
                generation: inst.generation.clone(),
                observed_revisions,
            });
        }
        candidates
    }

    /// 在单一临界区内对照观测版本复核空闲条件；只要任一绑定推进、有租约、有在途 RPC 或待处理入站消息即放弃回收。
    pub(crate) fn try_reap_observed(
        &self,
        candidate: &IdleCandidate,
        idle_ttl: Duration,
    ) -> Option<ShutdownHandle> {
        let mut state = self.inner.lock().unwrap();
        let now = Instant::now();
        let can_reap = {
            let Some(inst) = state.instances.get(&candidate.generation) else {
                return None;
            };
            if inst.state == InstanceState::Unresponsive
                || inst.active_leases > 0
                || inst.transport.in_flight_rpcs() > 0
                || inst.transport.pending_inbound() > 0
                || state.instance_within_auto_turn_grace(inst, now)
            {
                return None;
            }
            let expired = inst.state == InstanceState::Draining
                || now.saturating_duration_since(inst.last_activity) >= idle_ttl;
            if !expired {
                return None;
            }
            if inst.bound_sessions.len() != candidate.observed_revisions.len() {
                return None;
            }
            inst.bound_sessions.iter().all(|sid| {
                candidate.observed_revisions.get(sid).is_some_and(|&rev| {
                    state
                        .sessions
                        .get(sid)
                        .is_some_and(|entry| entry.contract.idle_at(rev))
                })
            })
        };
        if !can_reap {
            return None;
        }
        state
            .remove_instance_for_shutdown(&candidate.generation, false)
            .map(|(handle, _)| handle)
    }

    /// 容量淘汰：仅按最久未使用顺序回收严格空闲且非故障的实例，绝不终止活跃或 `Unresponsive` 实例。
    pub(crate) fn evict_idle_for_capacity(&self, max_instances: usize) -> Vec<ShutdownHandle> {
        let mut state = self.inner.lock().unwrap();
        if state.instances.len() <= max_instances {
            return Vec::new();
        }
        let now = Instant::now();
        let mut idle: Vec<(Instant, String)> = state
            .instances
            .values()
            .filter(|inst| {
                inst.state != InstanceState::Unresponsive
                    && !state.instance_has_active_work(inst)
                    && !state.instance_within_auto_turn_grace(inst, now)
            })
            .map(|inst| (inst.last_activity, inst.generation.clone()))
            .collect();
        idle.sort_by_key(|(ts, _)| *ts);

        let need = state.instances.len().saturating_sub(max_instances);
        let mut evicted = Vec::new();
        for (_, gen_id) in idle.into_iter().take(need) {
            if let Some((handle, _)) = state.remove_instance_for_shutdown(&gen_id, false) {
                evicted.push(handle);
            }
        }
        evicted
    }

    /// 将无响应实例标为暂停分配，供探测或 `handle_disconnect` 单独收口。
    pub(crate) fn mark_unresponsive(&self, generation: &str) -> bool {
        let mut state = self.inner.lock().unwrap();
        if let Some(inst) = state.instances.get_mut(generation) {
            inst.state = InstanceState::Unresponsive;
            true
        } else {
            false
        }
    }

    /// 实例 EOF、崩溃或失联：使该代所有绑定失效并产出最新控制快照，不影响其他实例。
    pub(crate) fn handle_disconnect(
        &self,
        generation: &str,
    ) -> (Option<ShutdownHandle>, Vec<(String, Value)>) {
        let mut state = self.inner.lock().unwrap();
        match state.remove_instance_for_shutdown(generation, true) {
            Some((handle, updates)) => (Some(handle), updates),
            None => (None, Vec::new()),
        }
    }

    /// 取出全部受管实例供应用退出时清理进程树。
    pub(crate) fn drain_all(&self) -> Vec<ShutdownHandle> {
        let mut state = self.inner.lock().unwrap();
        let ids: Vec<String> = state.instances.keys().cloned().collect();
        let mut handles = Vec::with_capacity(ids.len());
        for gen_id in ids {
            if let Some((handle, _)) = state.remove_instance_for_shutdown(&gen_id, true) {
                handles.push(handle);
            }
        }
        handles
    }

    /// 同步立即终止所有受管实例进程树（用于 Tauri `RunEvent::Exit`）。
    pub(crate) fn kill_all_now(&self) {
        for handle in self.drain_all() {
            handle.kill_now();
        }
    }

    /// 执行一轮带版本围栏的安全空闲回收，返回所有被移出池的待停机句柄。
    pub(crate) fn sweep_idle(&self, idle_ttl: Duration) -> Vec<ShutdownHandle> {
        let candidates = self.observe_idle_candidates(idle_ttl);
        let mut handles = Vec::new();
        for candidate in candidates {
            if let Some(handle) = self.try_reap_observed(&candidate, idle_ttl) {
                handles.push(handle);
            }
        }
        handles
    }

    #[cfg(test)]
    pub(crate) fn instance_count(&self) -> usize {
        self.inner.lock().unwrap().instances.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::transport::{TransportConfig, TransportStreams};
    use crate::runtime_contract::{Owner, TaskStatus};
    use tokio::io::{duplex, AsyncWriteExt, DuplexStream};

    struct TestPipe {
        _server_read: DuplexStream,
        server_write: DuplexStream,
        streams: TransportStreams,
    }

    fn key(agent: &str, workspace: &str) -> RuntimeKey {
        RuntimeKey {
            agent: agent.into(),
            workspace: workspace.into(),
            profile: None,
            policy_scope: Some("guarded".into()),
            manual_path: None,
            proxy: None,
        }
    }

    fn spawn_test_transport() -> (JsonRpcTransport, TestPipe) {
        let (client_in, server_read) = duplex(4096);
        let (server_write, client_out) = duplex(4096);
        let (transport, streams) =
            JsonRpcTransport::spawn(client_in, client_out, TransportConfig::default());
        (
            transport,
            TestPipe {
                _server_read: server_read,
                server_write,
                streams,
            },
        )
    }

    #[tokio::test]
    async fn fenced_idle_reap_aborts_on_new_request_auto_turn_or_grace_window() {
        let mgr = RuntimeManager::default();
        let (t, _p) = spawn_test_transport();
        let g = mgr
            .register_instance(key("zcode-desktop", "p1"), t, None)
            .unwrap();
        let b = mgr.bind_session("s1", &g, None).unwrap();
        let b2 = mgr.bind_session("s2", &g, None).unwrap();

        let candidates = mgr.observe_idle_candidates(Duration::ZERO);
        assert_eq!(candidates.len(), 1);
        let (snap, _) = mgr.apply_change(&b, Change::Submit("req-1"));
        assert!(snap.is_some());
        assert!(mgr.try_reap_observed(&candidates[0], Duration::ZERO).is_none());
        assert_eq!(mgr.instance_count(), 1);

        // 主轮启动并派发后台任务，主轮完成后后台任务仍在运行 -> 不可回收。
        let _ = mgr.apply_change(&b, Change::Start("t1", Some("req-1")));
        let _ = mgr.apply_change(&b, Change::Task("job-1", "t1", TaskStatus::Running));
        let _ = mgr.apply_change(&b, Change::Finish("t1"));
        assert!(mgr.observe_idle_candidates(Duration::ZERO).is_empty());

        // 后台任务完成后进入会话级自动续轮宽限期；其他会话轮次或用户追问轮次都不得提前清除 s1 的宽限期。
        let _ = mgr.apply_change_with_grace(
            &b,
            Change::Task("job-1", "t1", TaskStatus::Completed),
            Duration::from_secs(30),
        );
        let _ = mgr.apply_change(&b2, Change::Start("s2-turn", None));
        let _ = mgr.apply_change(&b2, Change::Finish("s2-turn"));
        let _ = mgr.apply_change(&b, Change::Submit("follow-1"));
        let _ = mgr.apply_change(&b, Change::Start("t2", Some("follow-1")));
        let _ = mgr.apply_change(&b, Change::Finish("t2"));
        assert!(mgr.observe_idle_candidates(Duration::ZERO).is_empty());

        // s1 收到真正的自动续轮 Start(_, None) 并完成后清除宽限期 -> 再次观测即可安全回收。
        let _ = mgr.apply_change(&b, Change::Start("auto-1", None));
        let _ = mgr.apply_change(&b, Change::Finish("auto-1"));
        let candidates = mgr.observe_idle_candidates(Duration::ZERO);
        assert_eq!(candidates.len(), 1);
        let handle = mgr.try_reap_observed(&candidates[0], Duration::ZERO).unwrap();
        assert_eq!(handle.generation, g);
        assert_eq!(mgr.instance_count(), 0);
        handle.shutdown(Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn config_invalidation_blocks_new_submit_on_draining_and_preserves_active_until_done() {
        let mgr = RuntimeManager::default();
        let (t1, _p1) = spawn_test_transport();
        let (t2, _p2) = spawn_test_transport();
        let g_active = mgr
            .register_instance(key("zcode-desktop", "p1"), t1, None)
            .unwrap();
        let g_idle = mgr
            .register_instance(key("zcode-desktop", "p2"), t2, None)
            .unwrap();

        let b = mgr.bind_session("s1", &g_active, None).unwrap();
        let _ = mgr.apply_change(&b, Change::Start("t1", None));
        let _ = mgr.apply_change(&b, Change::Task("job", "t1", TaskStatus::Running));
        let _ = mgr.apply_change(&b, Change::Finish("t1"));
        let _ = mgr.apply_change(&b, Change::Ask("perm-1", Owner::Task("job".into())));

        let drained = mgr.invalidate_agent("zcode-desktop");
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].generation, g_idle);
        assert_eq!(mgr.instance_state(&g_active), Some(InstanceState::Draining));
        assert!(mgr.find_reusable(&key("zcode-desktop", "p1")).unwrap().is_none());
        assert!(mgr.bind_session("s2", &g_active, None).is_err());

        // Draining 实例即使前景空闲，也必须阻止新 Submit 沿用旧配置；但允许原绑定审批结算。
        assert!(mgr.apply_change(&b, Change::Submit("stale-follow")).0.is_none());
        // 禁止直接经 apply_change 绕过 handle_disconnect。
        assert!(mgr.apply_change(&b, Change::Disconnect).0.is_none());

        let (snap, more) = mgr.apply_change(&b, Change::Resolve("perm-1"));
        assert!(snap.is_some());
        assert!(more.is_empty());

        let (snap, more) = mgr.apply_change_with_grace(
            &b,
            Change::Task("job", "t1", TaskStatus::Completed),
            Duration::ZERO,
        );
        assert!(snap.is_some());
        assert_eq!(more.len(), 1);
        assert_eq!(more[0].generation, g_active);
        assert_eq!(mgr.instance_count(), 0);
    }

    #[tokio::test]
    async fn maintenance_mutex_rejects_busy_drains_idle_and_releases_on_drop() {
        let mgr = RuntimeManager::default();
        let (t1, _p1) = spawn_test_transport();
        let g = mgr.register_instance(key("codex", "p1"), t1, None).unwrap();
        let b = mgr.bind_session("s1", &g, None).unwrap();
        let _ = mgr.apply_change(&b, Change::Start("t1", None));

        let err = mgr.begin_maintenance("codex").err().unwrap();
        assert!(matches!(err, RuntimeError::AgentBusy { ref agent } if agent == "codex"));
        {
            let lease = mgr.find_reusable(&key("codex", "p1")).unwrap();
            assert!(lease.is_some());
        }

        let _ = mgr.apply_change(&b, Change::Finish("t1"));
        {
            let (_guard, drained) = mgr.begin_maintenance("codex").unwrap();
            assert_eq!(drained.len(), 1);
            assert_eq!(mgr.instance_count(), 0);
            assert!(matches!(
                mgr.find_reusable(&key("codex", "p1")),
                Err(RuntimeError::MaintenanceActive { .. })
            ));
            let (t_new, _p_new) = spawn_test_transport();
            assert!(matches!(
                mgr.register_instance(key("codex", "p1"), t_new, None),
                Err(RuntimeError::MaintenanceActive { .. })
            ));
            assert!(mgr
                .find_reusable(&key("zcode-desktop", "p1"))
                .unwrap()
                .is_none());
        }

        let (t_after, _p_after) = spawn_test_transport();
        assert!(mgr
            .register_instance(key("codex", "p1"), t_after, None)
            .is_ok());
    }

    #[tokio::test]
    async fn unresponsive_never_silently_reaped_and_disconnect_isolates_peers() {
        let mgr = RuntimeManager::default();
        let (t1, _p1) = spawn_test_transport();
        let (t2, _p2) = spawn_test_transport();
        let g1 = mgr.register_instance(key("codex", "p1"), t1, None).unwrap();
        let g2 = mgr
            .register_instance(key("zcode-desktop", "p2"), t2, None)
            .unwrap();

        let id_key = IdentityKey {
            agent: "codex".into(),
            scope: "default".into(),
            native_id: "thread-1".into(),
        };
        let b1 = mgr.bind_session("s1", &g1, Some(id_key.clone())).unwrap();
        let b2 = mgr.bind_session("s2", &g2, None).unwrap();

        // 单写者校验：禁止其他会话绑定同一原生 ID，且同代重复绑定不同原生 ID 也被拒绝。
        assert!(matches!(
            mgr.bind_session("s-dup", &g1, Some(id_key.clone())),
            Err(RuntimeError::SingleWriterConflict { .. })
        ));
        let other_id = IdentityKey {
            agent: "codex".into(),
            scope: "default".into(),
            native_id: "thread-other".into(),
        };
        assert!(matches!(
            mgr.bind_session("s1", &g1, Some(other_id.clone())),
            Err(RuntimeError::SingleWriterConflict { .. })
        ));
        assert!(matches!(
            mgr.bind_native_identity(&b1, other_id),
            Err(RuntimeError::SingleWriterConflict { .. })
        ));
        assert_eq!(mgr.session_for_native(&id_key).as_deref(), Some("s1"));

        // 空闲实例不计入活跃；前台+后台+审批按会话去重计数。
        assert_eq!(mgr.active_work_session_count(), 0);
        let _ = mgr.apply_change(&b1, Change::Submit("q1"));
        let _ = mgr.apply_change(&b1, Change::Start("t1", Some("q1")));
        let _ = mgr.apply_change(&b1, Change::Task("job1", "t1", TaskStatus::Running));
        let _ = mgr.apply_change(&b1, Change::Ask("perm1", Owner::Task("job1".into())));
        let _ = mgr.apply_change(&b2, Change::Start("t2", None));
        assert_eq!(mgr.active_work_session_count(), 2);

        // 标记无响应后，空闲回收和容量淘汰均不得静默删除故障实例，必须经 handle_disconnect 通知受影响会话。
        assert!(mgr.mark_unresponsive(&g1));
        assert_eq!(mgr.instance_state(&g1), Some(InstanceState::Unresponsive));
        assert!(mgr.find_reusable(&key("codex", "p1")).unwrap().is_none());
        assert!(mgr.apply_change(&b1, Change::Submit("blocked")).0.is_none());
        assert!(mgr.sweep_idle(Duration::ZERO).is_empty());
        assert!(mgr.evict_idle_for_capacity(0).is_empty());
        assert_eq!(mgr.instance_count(), 2);

        let (handle, updates) = mgr.handle_disconnect(&g1);
        assert!(handle.is_some());
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].0, "s1");
        assert_eq!(updates[0].1["control"]["disconnected"], true);
        assert_eq!(updates[0].1["control"]["tasks"]["job1"]["status"], "unknown");
        assert_eq!(updates[0].1["control"]["approvals"], serde_json::json!({}));
        assert!(mgr.session_for_native(&id_key).is_none());

        let snap2 = mgr.session_snapshot("s2").unwrap();
        assert_eq!(snap2["control"]["disconnected"], false);
        assert_eq!(snap2["control"]["foreground"], "t2");
        assert_eq!(mgr.active_work_session_count(), 1);
        assert!(!mgr.agent_has_active_work("codex"));
        {
            let (_guard, drained) = mgr.begin_maintenance("codex").unwrap();
            assert!(drained.is_empty());
        }

        let (t3, _p3) = spawn_test_transport();
        let g3 = mgr.register_instance(key("codex", "p1"), t3, None).unwrap();
        assert!(mgr.bind_session("s1", &g3, Some(id_key)).is_ok());

        let evicted = mgr.evict_idle_for_capacity(1);
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].generation, g3);
        assert_eq!(mgr.instance_count(), 1);
        assert!(mgr.transport(&g2).is_some());
    }

    #[tokio::test]
    async fn pending_inbound_lease_and_in_flight_rpc_block_idle_reap() {
        let mgr = RuntimeManager::default();
        let (t, mut pipe) = spawn_test_transport();
        let g = mgr
            .register_instance(key("zcode-desktop", "p1"), t.clone(), None)
            .unwrap();
        let b1 = mgr.bind_session("s1", &g, None).unwrap();
        let b2 = mgr.bind_session("s2", &g, None).unwrap();

        // 1. 借用租约期间阻止空闲回收。
        {
            let _lease = mgr.find_reusable(&key("zcode-desktop", "p1")).unwrap().unwrap();
            assert!(mgr.observe_idle_candidates(Duration::ZERO).is_empty());
        }

        // 2. 管道已有入站待处理通知但消费端尚未处理完毕 -> 不得回收。
        pipe.server_write
            .write_all(b"{\"method\":\"session/event\",\"params\":{\"type\":\"auto\"}}\n")
            .await
            .unwrap();
        pipe.server_write.flush().await.unwrap();
        let item = pipe.streams.notifications.recv().await.unwrap();
        assert_eq!(t.pending_inbound(), 1);
        assert!(mgr.observe_idle_candidates(Duration::ZERO).is_empty());
        drop(item);
        assert_eq!(t.pending_inbound(), 0);

        // 3. 在途 RPC 阻止空闲回收。
        let t_call = t.clone();
        let rpc_task = tokio::spawn(async move {
            t_call
                .call(
                    "session/list",
                    serde_json::json!({"limit": 1}),
                    Duration::from_secs(5),
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(t.in_flight_rpcs(), 1);
        assert!(mgr.observe_idle_candidates(Duration::ZERO).is_empty());

        // 同代由 None 补绑原生身份应原子校验并拒绝其他会话冲突。
        let id = IdentityKey {
            agent: "zcode-desktop".into(),
            scope: "default".into(),
            native_id: "sess-1".into(),
        };
        assert!(mgr.bind_session("s1", &g, Some(id.clone())).is_ok());
        assert!(matches!(
            mgr.bind_native_identity(&b2, id.clone()),
            Err(RuntimeError::SingleWriterConflict { .. })
        ));
        assert!(mgr.bind_native_identity(&b1, id).is_ok());

        rpc_task.abort();
        let _ = rpc_task.await;
        assert_eq!(t.in_flight_rpcs(), 0);
        let handles = mgr.sweep_idle(Duration::ZERO);
        assert_eq!(handles.len(), 1);
        assert_eq!(mgr.instance_count(), 0);
    }

    #[tokio::test]
    async fn bounded_contract_retention_prunes_old_settled_entries_and_blocks_resurrection() {
        let mut s = Session::new(Binding {
            session_id: "chat".into(),
            generation: "inst-1".into(),
        });
        let b = s.binding().clone();
        for i in 0..70 {
            let req = format!("r{i}");
            let turn = format!("t{i}");
            assert!(s.apply(&b, Change::Submit(&req)));
            assert!(s.apply(&b, Change::Start(&turn, Some(&req))));
            if i == 0 {
                assert!(s.apply(&b, Change::Task("long-job", &turn, TaskStatus::Running)));
            } else {
                let job = format!("j{i}");
                assert!(s.apply(&b, Change::Task(&job, &turn, TaskStatus::Running)));
                assert!(s.apply(&b, Change::Task(&job, &turn, TaskStatus::Completed)));
            }
            assert!(s.apply(&b, Change::Finish(&turn)));
        }
        let v = serde_json::to_value(&s).unwrap();
        assert!(v["control"]["requests"].as_object().unwrap().len() <= 32);
        assert!(v["control"]["tasks"].as_object().unwrap().len() <= 65);
        assert_eq!(v["control"]["tasks"]["long-job"]["status"], "running");

        // 已被裁剪出快照的已完结任务 j1 再次回放或轮询时，绝不能复活成僵尸任务或刷新修订号。
        let rev_before = s.revision();
        assert!(!s.apply(&b, Change::Task("j1", "t1", TaskStatus::Running)));
        assert!(!s.apply(&b, Change::Task("j1", "t1", TaskStatus::Completed)));
        assert_eq!(s.revision(), rev_before);

        assert!(s.apply(&b, Change::Task("long-job", "t0", TaskStatus::Completed)));
        assert!(s.idle_at(s.revision()));
    }
}
