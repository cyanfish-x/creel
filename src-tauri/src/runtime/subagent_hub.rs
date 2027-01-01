//! 右栏子 Agent 会话观察投影与按需订阅中心（SubAgentHub）。
//!
//! 职责：
//! - 与主会话 `SessionEventHub` 物理隔离，通过独立事件 `runtime-subagent-event` 仅向 `main` 视图推送；
//! - 为 Codex 同管道子线程维护有界内存投影（最多保留 48 条），前端打开右栏标签时在单次加锁内原子返回首帧快照并登记观察者，避免快照与增量间出现缺口或重复；
//! - 为 ZCode V4 订阅与 Antigravity 本地 transcript 追踪提供统一的 `subscriptionId` 生命周期与退订回调（关闭标签或退出应用时在锁外安全释放）；
//! - 维护已知子会话 ID 集合，供后端发送入口执行只读守卫，绝不把子会话写入主会话列表或允许用户向子会话发送消息。

use crate::runtime::session_hub::{join_reply_blocks, upsert_activity, ManagedTurnSnapshot};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::Emitter;

pub(crate) const RUNTIME_SUBAGENT_EVENT: &str = "runtime-subagent-event";

const MAX_RETAINED_STREAMS: usize = 48;
const MAX_KNOWN_CHILDREN: usize = 512;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SubAgentEventKind {
    Snapshot,
    Event,
    Status,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubAgentEventEnvelope {
    pub subscription_id: String,
    pub seq: u64,
    pub kind: SubAgentEventKind,
    pub payload: Value,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubAgentOpenResult {
    pub subscription_id: String,
    pub live: bool,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub turns: Vec<Value>,
    pub seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

pub(crate) trait SubAgentSink: Send + Sync + 'static {
    fn emit_subagent(&self, envelope: &SubAgentEventEnvelope);
}

pub(crate) struct TauriSubAgentSink {
    app: tauri::AppHandle,
}

impl TauriSubAgentSink {
    pub(crate) fn new(app: tauri::AppHandle) -> Arc<Self> {
        Arc::new(Self { app })
    }
}

impl SubAgentSink for TauriSubAgentSink {
    fn emit_subagent(&self, envelope: &SubAgentEventEnvelope) {
        let _ = self.app.emit_to("main", RUNTIME_SUBAGENT_EVENT, envelope);
    }
}

type StreamKey = (String /* agent */, String /* child_id */);

struct ProjectedSubAgentStream {
    status: String,
    live: bool,
    model: Option<String>,
    effort: Option<String>,
    prompt: Option<String>,
    turns: Vec<ManagedTurnSnapshot>,
    turn_index: HashMap<String, usize>,
    active_turn_id: Option<String>,
    notice: Option<String>,
    last_updated_ms: i64,
}

impl ProjectedSubAgentStream {
    fn new(model: Option<String>, effort: Option<String>, prompt: Option<String>) -> Self {
        Self {
            status: "running".into(),
            live: true,
            model,
            effort,
            prompt,
            turns: Vec::new(),
            turn_index: HashMap::new(),
            active_turn_id: None,
            notice: None,
            last_updated_ms: now_ms(),
        }
    }

    fn serialized_turns(&self) -> Vec<Value> {
        self.turns
            .iter()
            .filter_map(|t| serde_json::to_value(t).ok())
            .collect()
    }

    fn ensure_turn(&mut self, turn_id: &str, started_ms: i64) -> usize {
        if let Some(&idx) = self.turn_index.get(turn_id) {
            return idx;
        }
        let question = if self.turns.is_empty() {
            self.prompt.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let idx = self.turns.len();
        self.turns.push(ManagedTurnSnapshot {
            turn_id: turn_id.to_owned(),
            request_id: None,
            auto_turn: false,
            steer_turn_id: None,
            guidance: Vec::new(),
            question,
            reply: String::new(),
            notice: String::new(),
            notice_code: None,
            error: None,
            outcome: None,
            started: Some(started_ms),
            ended: None,
            plan: None,
            memory_references: Vec::new(),
            messages: HashMap::new(),
            blocks: Vec::new(),
        });
        self.turn_index.insert(turn_id.to_owned(), idx);
        idx
    }

    fn apply_delta(&mut self, turn_id: &str, payload: &Value) {
        let idx = self.ensure_turn(turn_id, now_ms());
        let turn = &mut self.turns[idx];
        if payload["boundary"].as_bool() == Some(true) {
            if turn
                .blocks
                .last()
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                turn.blocks.push(json!(""));
            }
            return;
        }
        if let Some(refs) = payload["memoryReferences"].as_array() {
            for entry in refs {
                if !turn.memory_references.iter().any(|existing| {
                    existing["location"] == entry["location"] && existing["note"] == entry["note"]
                }) {
                    turn.memory_references.push(entry.clone());
                }
            }
        }
        let msg_key = payload["messageId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|id| format!("m:{id}"));
        let delta = payload["delta"].as_str();
        let snapshot = payload["snapshot"].as_str();
        if delta.is_none() && snapshot.is_none() {
            return;
        }
        let existing_idx = msg_key
            .as_ref()
            .and_then(|k| turn.messages.get(k).copied());
        let block_idx = match existing_idx {
            Some(i) if i < turn.blocks.len() => i,
            _ => {
                let last_is_string = turn.blocks.last().is_some_and(Value::is_string);
                let last_is_empty = turn
                    .blocks
                    .last()
                    .and_then(Value::as_str)
                    .is_some_and(str::is_empty);
                let i = if last_is_string && (msg_key.is_none() || last_is_empty) {
                    turn.blocks.len() - 1
                } else {
                    turn.blocks.push(json!(""));
                    turn.blocks.len() - 1
                };
                if let Some(key) = msg_key {
                    turn.messages.insert(key, i);
                }
                i
            }
        };
        let prev = turn.blocks[block_idx]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let next = match snapshot {
            Some(s) => s.to_owned(),
            None => format!("{prev}{}", delta.unwrap_or_default()),
        };
        turn.blocks[block_idx] = json!(next);
        turn.reply = join_reply_blocks(&turn.blocks);
    }

    fn apply_activity(&mut self, turn_id: &str, payload: &Value) {
        let idx = self.ensure_turn(turn_id, now_ms());
        let turn = &mut self.turns[idx];
        if let Some(plan) = payload.get("plan").filter(|v| v.is_object()) {
            let steps = plan["steps"].as_array().cloned().unwrap_or_default();
            if steps.is_empty() {
                turn.plan = None;
            } else {
                let mut next_plan = json!({ "steps": steps });
                if let Some(exp) = plan["explanation"].as_str().filter(|s| !s.is_empty()) {
                    next_plan["explanation"] = json!(exp);
                }
                turn.plan = Some(next_plan);
            }
        }
        if let Some(notice) = payload["notice"].as_str().filter(|s| !s.is_empty()) {
            if payload["phase"].as_str() != Some("retrying") {
                turn.notice = notice.to_owned();
            }
        }
        if let Some(activity) = payload.get("activity").filter(|v| v.is_object()) {
            upsert_activity(&mut turn.blocks, activity);
        }
    }

    fn apply_finished(&mut self, turn_id: &str, stopped: bool, error: Option<&str>, ended_ms: i64) {
        let idx = self.ensure_turn(turn_id, ended_ms);
        let turn = &mut self.turns[idx];
        turn.ended = Some(ended_ms);
        if let Some(err) = error.filter(|s| !s.is_empty()) {
            turn.error = Some(err.to_owned());
            turn.outcome = Some("failed".into());
        } else if stopped {
            turn.outcome = Some("stopped".into());
        } else {
            turn.outcome = Some("completed".into());
        }
        let close_status = if stopped { "stopped" } else { "completed" };
        for block in &mut turn.blocks {
            if let Some(obj) = block.as_object_mut() {
                if obj.get("background").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let running = matches!(
                    obj.get("status").and_then(Value::as_str),
                    Some("in_progress" | "running" | "pending")
                );
                if running {
                    obj.insert("status".into(), json!(close_status));
                }
            }
        }
        if self.active_turn_id.as_deref() == Some(turn_id) {
            self.active_turn_id = None;
        }
        self.live = false;
        self.status = if error.is_some() {
            "failed".into()
        } else if stopped {
            "stopped".into()
        } else {
            "completed".into()
        };
    }
}

struct ActiveSubscription {
    key: StreamKey,
    seq: u64,
    on_close: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Default)]
struct SubAgentHubState {
    next_sub_seq: u64,
    streams: HashMap<StreamKey, ProjectedSubAgentStream>,
    subscriptions: HashMap<String, ActiveSubscription>,
    watchers_by_key: HashMap<StreamKey, HashSet<String>>,
    known_children: HashSet<StreamKey>,
    known_order: VecDeque<StreamKey>,
}

impl SubAgentHubState {
    fn mark_known(&mut self, key: StreamKey) {
        if self.known_children.insert(key.clone()) {
            self.known_order.push_back(key);
            while self.known_order.len() > MAX_KNOWN_CHILDREN {
                if let Some(old) = self.known_order.pop_front() {
                    self.known_children.remove(&old);
                }
            }
        }
    }

    fn evict_if_needed(&mut self) {
        if self.streams.len() <= MAX_RETAINED_STREAMS {
            return;
        }
        let victim = self
            .streams
            .iter()
            .filter(|(k, s)| {
                !s.live
                    && self
                        .watchers_by_key
                        .get(*k)
                        .is_none_or(HashSet::is_empty)
            })
            .min_by_key(|(_, s)| s.last_updated_ms)
            .map(|(k, _)| k.clone());
        if let Some(k) = victim {
            self.streams.remove(&k);
        }
    }

    fn alloc_subscription_id(&mut self) -> String {
        self.next_sub_seq = self.next_sub_seq.saturating_add(1);
        format!("sub-view-{}", self.next_sub_seq)
    }

    fn fanout(&mut self, key: &StreamKey, kind: SubAgentEventKind, payload: Value) -> Vec<SubAgentEventEnvelope> {
        let Some(sub_ids) = self.watchers_by_key.get(key) else {
            return Vec::new();
        };
        let ids: Vec<String> = sub_ids.iter().cloned().collect();
        let mut out = Vec::with_capacity(ids.len());
        for sub_id in ids {
            if let Some(sub) = self.subscriptions.get_mut(&sub_id) {
                sub.seq = sub.seq.saturating_add(1);
                out.push(SubAgentEventEnvelope {
                    subscription_id: sub_id,
                    seq: sub.seq,
                    kind,
                    payload: payload.clone(),
                });
            }
        }
        out
    }
}

#[derive(Clone, Default)]
pub(crate) struct SubAgentHub {
    inner: Arc<Mutex<SubAgentHubState>>,
}

impl SubAgentHub {
    pub(crate) fn register_child(
        &self,
        agent: &str,
        child_id: &str,
        model: Option<String>,
        effort: Option<String>,
        prompt: Option<String>,
    ) {
        if child_id.is_empty() {
            return;
        }
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let entry = state
            .streams
            .entry(key)
            .or_insert_with(|| ProjectedSubAgentStream::new(model.clone(), effort.clone(), prompt.clone()));
        if model.is_some() {
            entry.model = model;
        }
        if effort.is_some() {
            entry.effort = effort;
        }
        if prompt.is_some() && entry.prompt.is_none() {
            entry.prompt = prompt;
        }
        entry.last_updated_ms = now_ms();
        state.evict_if_needed();
    }

    pub(crate) fn is_known_child(&self, agent: &str, native_id: &str) -> bool {
        if native_id.is_empty() {
            return false;
        }
        let state = self.inner.lock().unwrap();
        state
            .known_children
            .contains(&(agent.to_owned(), native_id.to_owned()))
    }

    pub(crate) fn ingest_turn_started(
        &self,
        agent: &str,
        child_id: &str,
        turn_id: &str,
        question: Option<&str>,
        started_ms: i64,
    ) -> Vec<SubAgentEventEnvelope> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let resolved_question = {
            let entry = state
                .streams
                .entry(key.clone())
                .or_insert_with(|| ProjectedSubAgentStream::new(None, None, None));
            entry.live = true;
            entry.status = "running".into();
            entry.active_turn_id = Some(turn_id.to_owned());
            entry.last_updated_ms = started_ms;
            let idx = entry.ensure_turn(turn_id, started_ms);
            if let Some(q) = question.filter(|s| !s.is_empty()) {
                entry.turns[idx].question = q.to_owned();
            }
            entry.turns[idx].question.clone()
        };
        state.evict_if_needed();
        state.fanout(
            &key,
            SubAgentEventKind::Event,
            json!({
                "turnId": turn_id,
                "eventKind": "turnStarted",
                "payload": {
                    "question": resolved_question,
                    "started": started_ms,
                }
            }),
        )
    }

    pub(crate) fn ingest_delta(
        &self,
        agent: &str,
        child_id: &str,
        turn_id: Option<&str>,
        payload: Value,
    ) -> Vec<SubAgentEventEnvelope> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let resolved_turn_id = {
            let entry = state
                .streams
                .entry(key.clone())
                .or_insert_with(|| ProjectedSubAgentStream::new(None, None, None));
            let tid = turn_id
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| entry.active_turn_id.clone())
                .unwrap_or_else(|| format!("sub-turn-{}", entry.turns.len() + 1));
            entry.active_turn_id = Some(tid.clone());
            entry.live = true;
            entry.status = "running".into();
            entry.last_updated_ms = now_ms();
            entry.apply_delta(&tid, &payload);
            tid
        };
        state.fanout(
            &key,
            SubAgentEventKind::Event,
            json!({
                "turnId": resolved_turn_id,
                "eventKind": "turnDelta",
                "payload": payload,
            }),
        )
    }

    pub(crate) fn ingest_activity(
        &self,
        agent: &str,
        child_id: &str,
        turn_id: Option<&str>,
        payload: Value,
    ) -> Vec<SubAgentEventEnvelope> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let resolved_turn_id = {
            let entry = state
                .streams
                .entry(key.clone())
                .or_insert_with(|| ProjectedSubAgentStream::new(None, None, None));
            let tid = turn_id
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| entry.active_turn_id.clone())
                .unwrap_or_else(|| format!("sub-turn-{}", entry.turns.len() + 1));
            entry.active_turn_id = Some(tid.clone());
            entry.live = true;
            entry.status = "running".into();
            entry.last_updated_ms = now_ms();
            entry.apply_activity(&tid, &payload);
            tid
        };
        state.fanout(
            &key,
            SubAgentEventKind::Event,
            json!({
                "turnId": resolved_turn_id,
                "eventKind": "turnActivity",
                "payload": payload,
            }),
        )
    }

    pub(crate) fn ingest_turn_finished(
        &self,
        agent: &str,
        child_id: &str,
        turn_id: Option<&str>,
        stopped: bool,
        error: Option<&str>,
        ended_ms: i64,
    ) -> Vec<SubAgentEventEnvelope> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let resolved_turn_id = {
            let entry = state
                .streams
                .entry(key.clone())
                .or_insert_with(|| ProjectedSubAgentStream::new(None, None, None));
            let tid = turn_id
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| entry.active_turn_id.clone())
                .or_else(|| entry.turns.last().map(|t| t.turn_id.clone()))
                .unwrap_or_else(|| "sub-turn-1".into());
            entry.last_updated_ms = ended_ms;
            entry.apply_finished(&tid, stopped, error, ended_ms);
            tid
        };
        let mut payload = json!({
            "stopped": stopped,
            "ended": ended_ms,
        });
        if let Some(err) = error.filter(|s| !s.is_empty()) {
            payload["error"] = json!(err);
        }
        state.fanout(
            &key,
            SubAgentEventKind::Event,
            json!({
                "turnId": resolved_turn_id,
                "eventKind": "turnFinished",
                "payload": payload,
            }),
        )
    }

    pub(crate) fn ingest_status(
        &self,
        agent: &str,
        child_id: &str,
        status: &str,
        live: bool,
        notice: Option<String>,
    ) -> Vec<SubAgentEventEnvelope> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let entry = state
            .streams
            .entry(key.clone())
            .or_insert_with(|| ProjectedSubAgentStream::new(None, None, None));
        entry.status = status.to_owned();
        entry.live = live;
        if notice.is_some() {
            entry.notice = notice.clone();
        }
        entry.last_updated_ms = now_ms();
        let mut payload = json!({
            "status": status,
            "live": live,
        });
        if let Some(n) = notice {
            payload["notice"] = json!(n);
        }
        state.fanout(&key, SubAgentEventKind::Status, payload)
    }

    /// 原子读取已投影的实时流快照并登记观察者（保证首帧与后续增量零缺口、零重复）。
    pub(crate) fn subscribe_projected(
        &self,
        agent: &str,
        child_id: &str,
    ) -> Option<SubAgentOpenResult> {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        let (live, status, model, effort, turns, notice) = {
            let stream = state.streams.get(&key)?;
            if stream.turns.is_empty() && !stream.live {
                return None;
            }
            (
                stream.live,
                stream.status.clone(),
                stream.model.clone(),
                stream.effort.clone(),
                stream.serialized_turns(),
                stream.notice.clone(),
            )
        };
        let sub_id = state.alloc_subscription_id();
        state.subscriptions.insert(
            sub_id.clone(),
            ActiveSubscription {
                key: key.clone(),
                seq: 0,
                on_close: None,
            },
        );
        state
            .watchers_by_key
            .entry(key)
            .or_default()
            .insert(sub_id.clone());
        Some(SubAgentOpenResult {
            subscription_id: sub_id,
            live,
            status,
            model,
            effort,
            turns,
            seq: 0,
            notice,
        })
    }

    /// 登记外部驱动型订阅（如 ZCode V4 订阅、Agy 本地日志 tail 或已冷读但后续可能复用的 Codex 子线程）。
    pub(crate) fn register_subscription(
        &self,
        agent: &str,
        child_id: &str,
        on_close: Option<Box<dyn FnOnce() + Send>>,
    ) -> String {
        let key = (agent.to_owned(), child_id.to_owned());
        let mut state = self.inner.lock().unwrap();
        state.mark_known(key.clone());
        let sub_id = state.alloc_subscription_id();
        state.subscriptions.insert(
            sub_id.clone(),
            ActiveSubscription {
                key: key.clone(),
                seq: 0,
                on_close,
            },
        );
        state
            .watchers_by_key
            .entry(key)
            .or_default()
            .insert(sub_id.clone());
        sub_id
    }

    /// 向指定 `subscriptionId` 定向发送快照或增量帧（供 ZCode V4 订阅与 Agy 增量 tail 使用）。
    pub(crate) fn emit_for_subscription(
        &self,
        subscription_id: &str,
        kind: SubAgentEventKind,
        payload: Value,
    ) -> Option<SubAgentEventEnvelope> {
        let mut state = self.inner.lock().unwrap();
        let sub = state.subscriptions.get_mut(subscription_id)?;
        sub.seq = sub.seq.saturating_add(1);
        Some(SubAgentEventEnvelope {
            subscription_id: subscription_id.to_owned(),
            seq: sub.seq,
            kind,
            payload,
        })
    }

    pub(crate) fn is_subscription_active(&self, subscription_id: &str) -> bool {
        let state = self.inner.lock().unwrap();
        state.subscriptions.contains_key(subscription_id)
    }

    pub(crate) fn close(&self, subscription_id: &str) {
        let on_close = {
            let mut state = self.inner.lock().unwrap();
            let Some(sub) = state.subscriptions.remove(subscription_id) else {
                return;
            };
            if let Some(set) = state.watchers_by_key.get_mut(&sub.key) {
                set.remove(subscription_id);
                if set.is_empty() {
                    state.watchers_by_key.remove(&sub.key);
                }
            }
            sub.on_close
        };
        if let Some(cb) = on_close {
            cb();
        }
    }

    pub(crate) fn close_all(&self) {
        let callbacks: Vec<Box<dyn FnOnce() + Send>> = {
            let mut state = self.inner.lock().unwrap();
            state.watchers_by_key.clear();
            state
                .subscriptions
                .drain()
                .filter_map(|(_, sub)| sub.on_close)
                .collect()
        };
        for cb in callbacks {
            cb();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn codex_projection_preserves_turns_and_streams_to_watchers_without_gaps() {
        let hub = SubAgentHub::default();
        hub.register_child(
            "codex",
            "child-1",
            Some("gpt-6.3-astra".into()),
            Some("medium".into()),
            Some("Inspect auth flow".into()),
        );
        assert!(hub.is_known_child("codex", "child-1"));

        // 启动并在订阅前已写入部分内容
        assert!(hub
            .ingest_turn_started("codex", "child-1", "t-1", None, 1000)
            .is_empty());
        assert!(hub
            .ingest_delta(
                "codex",
                "child-1",
                Some("t-1"),
                json!({"delta": "Step 1: ", "messageId": "m1"}),
            )
            .is_empty());
        assert!(hub
            .ingest_activity(
                "codex",
                "child-1",
                Some("t-1"),
                json!({"activity": {"id": "cmd-1", "kind": "commandExecution", "status": "in_progress", "command": "rg auth"}}),
            )
            .is_empty());

        // 打开标签页原子拿到已有首帧，同时登记观察者
        let opened = hub.subscribe_projected("codex", "child-1").unwrap();
        assert!(opened.live);
        assert_eq!(opened.status, "running");
        assert_eq!(opened.model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(opened.turns.len(), 1);
        assert_eq!(opened.turns[0]["question"], "Inspect auth flow");
        assert_eq!(opened.turns[0]["reply"], "Step 1: ");
        assert_eq!(opened.turns[0]["blocks"].as_array().unwrap().len(), 2);

        // 后续增量只推送给活跃观察者，序号单调递增
        let envs = hub.ingest_delta(
            "codex",
            "child-1",
            Some("t-1"),
            json!({"delta": "done.", "messageId": "m1"}),
        );
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].subscription_id, opened.subscription_id);
        assert_eq!(envs[0].seq, 1);

        let fin = hub.ingest_turn_finished("codex", "child-1", Some("t-1"), false, None, 2000);
        assert_eq!(fin.len(), 1);
        assert_eq!(fin[0].seq, 2);

        // 关闭订阅后不再收到推送
        hub.close(&opened.subscription_id);
        let after = hub.ingest_status("codex", "child-1", "completed", false, None);
        assert!(after.is_empty());
    }

    #[test]
    fn close_and_close_all_invoke_cleanup_callbacks_outside_lock() {
        let hub = SubAgentHub::default();
        let closed_a = Arc::new(AtomicBool::new(false));
        let closed_b = Arc::new(AtomicBool::new(false));

        let flag_a = closed_a.clone();
        let sub_a = hub.register_subscription(
            "zcode-desktop",
            "child-a",
            Some(Box::new(move || flag_a.store(true, Ordering::SeqCst))),
        );
        let flag_b = closed_b.clone();
        let _sub_b = hub.register_subscription(
            "agy",
            "child-b",
            Some(Box::new(move || flag_b.store(true, Ordering::SeqCst))),
        );

        hub.close(&sub_a);
        assert!(closed_a.load(Ordering::SeqCst));
        assert!(!closed_b.load(Ordering::SeqCst));

        hub.close_all();
        assert!(closed_b.load(Ordering::SeqCst));
    }
}
