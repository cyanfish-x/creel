//! M2b 会话事件总线与恢复快照中心（SessionEventHub）。
//!
//! 职责：
//! - 为受管会话分配会话内单调递增事件序号 `seq`；
//! - 维护活跃轮次、正文消息块索引、后台任务与待审批卡片的权威投影，供 WebView 重载（T02）和序号缺口重同步读取；
//! - 按 `(session_id, generation, approval_id)` 精确路由权限审批答复，过期、断连、代次不匹配或通道满时明确报错；
//! - 仅由受管运行时路径投递事件（Tauri `"runtime-session-event"`），与未迁移适配器的旧 `Channel` 路径严格隔离，绝不重复投递。
#![allow(dead_code)]
use crate::runtime_contract::Binding;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot};

pub(crate) const RUNTIME_SESSION_EVENT: &str = "runtime-session-event";

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SessionEventKind {
    Control,
    TurnStarted,
    TurnSteered,
    TurnDelta,
    TurnActivity,
    TurnBlocksSnapshot,
    TurnFinished,
    TaskUpdated,
    ApprovalRequested,
    ApprovalResolved,
    ContextUsage,
    RateLimits,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionEventEnvelope {
    pub binding: Binding,
    pub seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    pub kind: SessionEventKind,
    pub payload: Value,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedTurnSnapshot {
    pub turn_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub auto_turn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steer_turn_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<String>,
    pub question: String,
    pub reply: String,
    pub notice: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub memory_references: Vec<Value>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub messages: HashMap<String, usize>,
    pub blocks: Vec<Value>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionRecoverySnapshot {
    pub binding: Binding,
    pub event_seq: u64,
    pub control: Value,
    pub agent: String,
    pub project: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_no_project: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<Value>,
    pub turns: Vec<ManagedTurnSnapshot>,
}

/// 审批答复投递给对应运行时适配器的请求。
pub(crate) struct ApprovalDelivery {
    pub session_id: String,
    pub approval_id: String,
    pub option_id: String,
    pub ack: oneshot::Sender<Result<(), String>>,
}

#[derive(Clone)]
pub(crate) struct SessionMetadata {
    pub agent: String,
    pub project: usize,
    pub cwd: String,
    pub is_no_project: bool,
    pub native_id: Option<String>,
    pub source: Option<String>,
}

struct ProjectedSession {
    binding: Binding,
    event_seq: u64,
    control: Value,
    meta: SessionMetadata,
    context_usage: Option<Value>,
    turns: Vec<ManagedTurnSnapshot>,
    turn_index: HashMap<String, usize>,
}

impl ProjectedSession {
    fn new(binding: Binding, control: Value, meta: SessionMetadata) -> Self {
        Self {
            binding,
            event_seq: 0,
            control,
            meta,
            context_usage: None,
            turns: Vec::new(),
            turn_index: HashMap::new(),
        }
    }

    fn update_control_monotonic(&mut self, incoming: &Value) {
        let same_binding = incoming["binding"]["sessionId"].as_str()
            == Some(self.binding.session_id.as_str())
            && incoming["binding"]["generation"].as_str()
                == Some(self.binding.generation.as_str());
        if !same_binding {
            return;
        }
        let incoming_rev = incoming["revision"].as_u64();
        let current_rev = self.control["revision"].as_u64();
        let current_same = self.control["binding"]["sessionId"].as_str()
            == Some(self.binding.session_id.as_str())
            && self.control["binding"]["generation"].as_str()
                == Some(self.binding.generation.as_str());
        if !current_same || incoming_rev > current_rev {
            self.control = incoming.clone();
        }
    }

    fn apply_event(&mut self, env: &SessionEventEnvelope) {
        if let Some(ref ctrl) = env.control {
            self.update_control_monotonic(ctrl);
        }
        match env.kind {
            SessionEventKind::Control => {
                if env.payload.get("nativeId").and_then(Value::as_str).is_some() {
                    self.meta.native_id = env.payload["nativeId"].as_str().map(str::to_owned);
                }
                if self.control["control"]["disconnected"] == true {
                    for turn in &mut self.turns {
                        for block in &mut turn.blocks {
                            let Some(obj) = block.as_object_mut() else {
                                continue;
                            };
                            let status = obj
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if !is_running_status(status) {
                                continue;
                            }
                            if obj.get("kind").and_then(Value::as_str) == Some("approval") {
                                obj.insert("status".into(), json!("expired"));
                                if let Some(ap) =
                                    obj.get_mut("approval").and_then(Value::as_object_mut)
                                {
                                    ap.insert("outcome".into(), json!("expired"));
                                }
                            } else {
                                obj.insert("status".into(), json!("unknown"));
                                if let Some(sa) =
                                    obj.get_mut("subAgent").and_then(Value::as_object_mut)
                                {
                                    sa.insert("state".into(), json!("unknown"));
                                }
                            }
                        }
                    }
                }
            }
            SessionEventKind::TurnStarted => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                if self.turn_index.contains_key(turn_id) {
                    return;
                }
                let auto_turn = env.payload["auto"].as_bool().unwrap_or(false);
                let question = if auto_turn {
                    String::new()
                } else {
                    env.payload["question"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                };
                let started = env.payload["started"].as_i64();
                let steer_turn_id = env.payload["steerTurnId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let idx = self.turns.len();
                self.turns.push(ManagedTurnSnapshot {
                    turn_id: turn_id.to_owned(),
                    request_id: env.request_id.clone(),
                    auto_turn,
                    steer_turn_id,
                    guidance: Vec::new(),
                    question,
                    reply: String::new(),
                    notice: String::new(),
                    notice_code: None,
                    error: None,
                    outcome: None,
                    started,
                    ended: None,
                    plan: None,
                    memory_references: Vec::new(),
                    messages: HashMap::new(),
                    blocks: Vec::new(),
                });
                self.turn_index.insert(turn_id.to_owned(), idx);
            }
            SessionEventKind::TurnSteered => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(text) = env.payload["steered"].as_str().filter(|s| !s.is_empty()) else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                self.turns[t_idx].guidance.push(text.to_owned());
            }
            SessionEventKind::TurnDelta => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                let turn = &mut self.turns[t_idx];
                if env.payload["boundary"].as_bool() == Some(true) {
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
                if let Some(refs) = env.payload["memoryReferences"].as_array() {
                    for entry in refs {
                        if !turn.memory_references.iter().any(|existing| {
                            existing["location"] == entry["location"]
                                && existing["note"] == entry["note"]
                        }) {
                            turn.memory_references.push(entry.clone());
                        }
                    }
                }
                let msg_key = env.payload["messageId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|id| format!("m:{id}"));
                let delta = env.payload["delta"].as_str();
                let snapshot = env.payload["snapshot"].as_str();
                if delta.is_none() && snapshot.is_none() {
                    return;
                }
                let existing_idx = msg_key
                    .as_ref()
                    .and_then(|k| turn.messages.get(k).copied());
                let idx = match existing_idx {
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
                let prev = turn.blocks[idx].as_str().unwrap_or_default().to_owned();
                let next = match snapshot {
                    Some(s) => s.to_owned(),
                    None => format!("{prev}{}", delta.unwrap_or_default()),
                };
                turn.blocks[idx] = json!(next);
                turn.reply = join_reply_blocks(&turn.blocks);
            }
            SessionEventKind::TurnActivity | SessionEventKind::TaskUpdated => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                let turn = &mut self.turns[t_idx];
                if let Some(plan) = env.payload.get("plan").filter(|v| v.is_object()) {
                    let steps = plan["steps"].as_array().cloned().unwrap_or_default();
                    if steps.is_empty() {
                        turn.plan = None;
                    } else {
                        let prev_anchors: HashMap<String, String> = turn
                            .plan
                            .as_ref()
                            .and_then(|p| p["steps"].as_array())
                            .into_iter()
                            .flatten()
                            .filter_map(|st| {
                                Some((
                                    st["title"].as_str()?.to_owned(),
                                    st["anchorId"].as_str()?.to_owned(),
                                ))
                            })
                            .collect();
                        let next_steps: Vec<Value> = steps
                            .into_iter()
                            .map(|mut st| {
                                if st.get("anchorId").is_none() {
                                    if let Some(title) = st["title"].as_str() {
                                        if let Some(anchor) = prev_anchors.get(title) {
                                            st["anchorId"] = json!(anchor);
                                        }
                                    }
                                }
                                st
                            })
                            .collect();
                        let mut next_plan = json!({ "steps": next_steps });
                        if let Some(exp) = plan["explanation"].as_str().filter(|s| !s.is_empty()) {
                            next_plan["explanation"] = json!(exp);
                        }
                        turn.plan = Some(next_plan);
                    }
                }
                if let Some(notice) = env.payload["notice"].as_str().filter(|s| !s.is_empty()) {
                    if env.payload["phase"].as_str() != Some("retrying") {
                        turn.notice = notice.to_owned();
                    }
                }
                if let Some(activity) = env.payload.get("activity").filter(|v| v.is_object()) {
                    upsert_activity(&mut turn.blocks, activity);
                    let act_id = activity["id"].as_str().filter(|s| !s.is_empty());
                    let act_kind = activity["kind"].as_str().unwrap_or_default();
                    if let Some(id) = act_id {
                        if act_kind != "reasoning" && act_kind != "approval" {
                            if let Some(steps) = turn
                                .plan
                                .as_mut()
                                .and_then(|p| p["steps"].as_array_mut())
                            {
                                for st in steps {
                                    if st["status"] == "in_progress"
                                        && st.get("anchorId").is_none()
                                    {
                                        st["anchorId"] = json!(id);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            SessionEventKind::TurnBlocksSnapshot => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(incoming) = env.payload["transcriptBlocks"].as_array() else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                let turn = &mut self.turns[t_idx];
                let approvals: Vec<Value> = turn
                    .blocks
                    .iter()
                    .filter(|b| b.is_object() && b.get("approval").is_some())
                    .cloned()
                    .collect();
                // 仅保护已确认终态的后台任务，不把 unknown 当作终态覆盖新快照。
                let settled_bg: HashMap<String, Value> = turn
                    .blocks
                    .iter()
                    .filter(|b| {
                        b["background"] == true
                            && b["status"]
                                .as_str()
                                .is_some_and(is_terminal_task_status)
                    })
                    .filter_map(|b| Some((b["id"].as_str()?.to_owned(), b.clone())))
                    .collect();
                let mut next: Vec<Value> = incoming.clone();
                for block in &mut next {
                    if let Some(id) = block["id"].as_str() {
                        if let Some(settled) = settled_bg.get(id) {
                            *block = settled.clone();
                        }
                    }
                }
                next.extend(approvals);
                turn.blocks = next;
                turn.reply = join_reply_blocks(&turn.blocks);
                turn.messages.clear();
            }
            SessionEventKind::TurnFinished => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                let turn = &mut self.turns[t_idx];
                if turn.outcome.is_some() {
                    return;
                }
                let stopped = env.payload["stopped"].as_bool().unwrap_or(false);
                let error = env.payload["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let outcome = if stopped {
                    "stopped"
                } else if error.is_some() {
                    "failed"
                } else {
                    "completed"
                };
                turn.outcome = Some(outcome.into());
                turn.error = error;
                turn.ended = env.payload["ended"].as_i64();

                if let Some(steps) = turn
                    .plan
                    .as_mut()
                    .and_then(|p| p["steps"].as_array_mut())
                {
                    let next_step_status = match outcome {
                        "stopped" => "stopped",
                        "failed" => "failed",
                        _ => "completed",
                    };
                    for st in steps {
                        if st["status"] == "in_progress" {
                            st["status"] = json!(next_step_status);
                        }
                    }
                }

                // 仅收口非后台的前台块和轮次级审批；后台任务与任务级审批跨轮存活。
                for block in &mut turn.blocks {
                    let Some(obj) = block.as_object_mut() else {
                        continue;
                    };
                    if obj.get("background").and_then(Value::as_bool) == Some(true) {
                        continue;
                    }
                    let status = obj
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !is_running_status(status) {
                        continue;
                    }
                    if obj.get("kind").and_then(Value::as_str) == Some("approval") {
                        if obj.get("taskId").and_then(Value::as_str).is_some() {
                            continue;
                        }
                        let final_ap = if outcome == "stopped" {
                            "cancelled"
                        } else {
                            "expired"
                        };
                        obj.insert("status".into(), json!(final_ap));
                        if let Some(ap) = obj.get_mut("approval").and_then(Value::as_object_mut) {
                            ap.insert("outcome".into(), json!(final_ap));
                        }
                    } else {
                        let final_st = if outcome == "stopped" {
                            "stopped"
                        } else {
                            "unknown"
                        };
                        obj.insert("status".into(), json!(final_st));
                    }
                }
            }
            SessionEventKind::ApprovalRequested => {
                let Some(turn_id) = env.turn_id.as_deref() else {
                    return;
                };
                let Some(ap) = env.payload.get("approval").filter(|v| v.is_object()) else {
                    return;
                };
                let Some(aid) = ap["id"].as_str().filter(|s| !s.is_empty()) else {
                    return;
                };
                let Some(&t_idx) = self.turn_index.get(turn_id) else {
                    return;
                };
                let turn = &mut self.turns[t_idx];
                let block_id = format!("approval:{aid}");
                if turn
                    .blocks
                    .iter()
                    .any(|b| b.get("id").and_then(Value::as_str) == Some(block_id.as_str()))
                {
                    return;
                }
                let mut block = json!({
                    "id": block_id,
                    "kind": "approval",
                    "label": ap["title"],
                    "detail": ap["detail"],
                    "status": "pending",
                    "approval": ap,
                });
                if let Some(ref tid) = env.task_id {
                    block["taskId"] = json!(tid);
                }
                turn.blocks.push(block);
            }
            SessionEventKind::ApprovalResolved => {
                let Some(resolved) = env
                    .payload
                    .get("approvalResolved")
                    .filter(|v| v.is_object())
                else {
                    return;
                };
                let Some(aid) = resolved["id"].as_str().filter(|s| !s.is_empty()) else {
                    return;
                };
                let block_id = format!("approval:{aid}");
                let outcome = resolved["outcome"].as_str().unwrap_or("expired");
                let label = resolved["label"].as_str().unwrap_or_default();
                let selected_kind = resolved["selectedKind"].as_str();

                let apply_to = |turn: &mut ManagedTurnSnapshot| -> bool {
                    let Some(block) = turn
                        .blocks
                        .iter_mut()
                        .find(|b| b.get("id").and_then(Value::as_str) == Some(block_id.as_str()))
                    else {
                        return false;
                    };
                    if let Some(obj) = block.as_object_mut() {
                        obj.insert("status".into(), json!(outcome));
                        if let Some(ap) = obj.get_mut("approval").and_then(Value::as_object_mut) {
                            ap.insert("outcome".into(), json!(outcome));
                            ap.insert("selectedLabel".into(), json!(label));
                            if let Some(k) = selected_kind {
                                ap.insert("selectedKind".into(), json!(k));
                            }
                        }
                    }
                    if turn.notice.is_empty()
                        && turn.notice_code.is_none()
                        && outcome == "denied"
                    {
                        turn.notice_code = Some("approval_denied".into());
                    }
                    true
                };

                if let Some(tid) = env.turn_id.as_deref() {
                    if let Some(&t_idx) = self.turn_index.get(tid) {
                        if apply_to(&mut self.turns[t_idx]) {
                            return;
                        }
                    }
                }
                for turn in &mut self.turns {
                    if apply_to(turn) {
                        break;
                    }
                }
            }
            SessionEventKind::ContextUsage => {
                let compacted = env.payload["contextCompacted"].as_bool() == Some(true)
                    || self
                        .context_usage
                        .as_ref()
                        .and_then(|c| c["compacted"].as_bool())
                        == Some(true);
                let prev_used = self
                    .context_usage
                    .as_ref()
                    .and_then(|c| c["usedTokens"].as_u64())
                    .unwrap_or(0);
                if let Some(cu) = env.payload.get("contextUsage").filter(|v| v.is_object()) {
                    let is_zero_placeholder = cu["usedTokens"].as_u64() == Some(0)
                        && cu.get("breakdown").is_none_or(Value::is_null)
                        && prev_used > 0;
                    if !is_zero_placeholder {
                        let mut next = cu.clone();
                        if compacted {
                            next["compacted"] = json!(true);
                        }
                        self.context_usage = Some(next);
                        return;
                    }
                }
                if compacted {
                    if let Some(prev) = self.context_usage.as_mut() {
                        prev["compacted"] = json!(true);
                    } else {
                        self.context_usage = Some(json!({
                            "usedTokens": 0,
                            "compacted": true,
                        }));
                    }
                }
            }
            SessionEventKind::RateLimits => {}
        }
    }

    fn to_recovery_snapshot(&self) -> SessionRecoverySnapshot {
        SessionRecoverySnapshot {
            binding: self.binding.clone(),
            event_seq: self.event_seq,
            control: self.control.clone(),
            agent: self.meta.agent.clone(),
            project: self.meta.project,
            cwd: self.meta.cwd.clone(),
            is_no_project: self.meta.is_no_project,
            native_id: self.meta.native_id.clone(),
            source: self.meta.source.clone(),
            context_usage: self.context_usage.clone(),
            turns: self.turns.clone(),
        }
    }
}

fn is_running_status(status: &str) -> bool {
    matches!(
        status,
        "in_progress" | "pending" | "pendingInit" | "running" | "dispatched"
    )
}

/// 仅明确终态视为已结算；`"unknown"` 允许对账恢复为运行中或真实终态。
fn is_terminal_task_status(status: &str) -> bool {
    matches!(
        status,
        "completed" | "failed" | "stopped" | "cancelled" | "canceled" | "error"
    )
}

pub(crate) fn join_reply_blocks(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(crate) fn upsert_activity(blocks: &mut Vec<Value>, incoming: &Value) {
    let id = incoming.get("id").and_then(Value::as_str);
    let idx = id.and_then(|target| {
        blocks
            .iter()
            .position(|b| b.get("id").and_then(Value::as_str) == Some(target))
    });
    if let Some(i) = idx {
        // 仅锁定已确认终态的后台任务，允许 unknown 对账恢复。
        if blocks[i]["background"] == true
            && blocks[i]["status"]
                .as_str()
                .is_some_and(is_terminal_task_status)
        {
            return;
        }
        if let (Some(prev), Some(inc)) = (blocks[i].as_object_mut(), incoming.as_object()) {
            let append = inc.get("append").and_then(Value::as_str);
            for (k, v) in inc {
                if k == "append" || v.is_null() || v.as_str() == Some("") {
                    continue;
                }
                if k == "subAgent" && v.is_object() {
                    let entry = prev.entry("subAgent".to_owned()).or_insert_with(|| json!({}));
                    if let (Some(eo), Some(io)) = (entry.as_object_mut(), v.as_object()) {
                        for (sk, sv) in io {
                            if !sv.is_null() && sv.as_str() != Some("") {
                                eo.insert(sk.clone(), sv.clone());
                            }
                        }
                    }
                    continue;
                }
                prev.insert(k.clone(), v.clone());
            }
            if let Some(extra) = append {
                let mut cur = prev
                    .get("detail")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                cur.push_str(extra);
                if cur.chars().count() > 65_536 {
                    let keep_from = cur
                        .char_indices()
                        .rev()
                        .nth(63_999)
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    cur = cur[keep_from..].to_owned();
                    prev.insert("truncated".into(), json!(true));
                }
                prev.insert("detail".into(), json!(cur));
            }
        }
    } else {
        let mut created = incoming.clone();
        if let Some(obj) = created.as_object_mut() {
            if let Some(extra) = obj.remove("append").and_then(|v| v.as_str().map(str::to_owned)) {
                obj.insert("detail".into(), json!(extra));
            }
        }
        blocks.push(created);
    }
}

/// 审批路由表键：严格校验会话、实例代次与审批 ID 三元组，防止旧代次审批误投递。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ApprovalKey {
    session_id: String,
    generation: String,
    approval_id: String,
}

#[derive(Default)]
struct HubState {
    sessions: HashMap<String, ProjectedSession>,
    approvals: HashMap<ApprovalKey, mpsc::Sender<ApprovalDelivery>>,
}

#[derive(Clone, Default)]
pub(crate) struct SessionEventHub {
    inner: Arc<Mutex<HubState>>,
}

impl SessionEventHub {
    /// 登记或重绑定受管会话的投影状态；切换代次时自动清除旧代次的审批路由。
    pub(crate) fn register_session(
        &self,
        binding: Binding,
        control: Value,
        meta: SessionMetadata,
    ) {
        let mut state = self.inner.lock().unwrap();
        state
            .approvals
            .retain(|k, _| k.session_id != binding.session_id || k.generation == binding.generation);
        let session_id = binding.session_id.clone();
        let entry = state
            .sessions
            .entry(session_id)
            .or_insert_with(|| ProjectedSession::new(binding.clone(), control.clone(), meta.clone()));
        if entry.binding != binding {
            entry.binding = binding;
            entry.event_seq = 0;
            entry.control = control;
        } else {
            entry.update_control_monotonic(&control);
        }
        entry.meta = meta;
    }

    /// 原子推进会话事件序号、更新恢复投影并返回带序号的事件信封。
    /// 若 `binding` 与当前绑定不匹配则拒绝发布（返回 `None`），防止旧代次污染新实例。
    pub(crate) fn publish(
        &self,
        binding: &Binding,
        kind: SessionEventKind,
        control: Option<Value>,
        turn_id: Option<String>,
        request_id: Option<String>,
        task_id: Option<String>,
        approval_id: Option<String>,
        payload: Value,
    ) -> Option<SessionEventEnvelope> {
        let mut state = self.inner.lock().unwrap();
        let session = state.sessions.get_mut(&binding.session_id)?;
        if &session.binding != binding {
            return None;
        }
        session.event_seq = session.event_seq.saturating_add(1);
        let env = SessionEventEnvelope {
            binding: binding.clone(),
            seq: session.event_seq,
            control,
            turn_id,
            request_id,
            task_id,
            approval_id,
            kind,
            payload,
        };
        session.apply_event(&env);
        if env.kind == SessionEventKind::Control
            && session.control["control"]["disconnected"] == true
        {
            state
                .approvals
                .retain(|k, _| k.session_id != binding.session_id || k.generation != binding.generation);
        }
        Some(env)
    }

    /// 登记一条待审批项的答复通道，按 `(session_id, generation, approval_id)` 隔离。
    pub(crate) fn register_approval(
        &self,
        binding: &Binding,
        approval_id: &str,
        tx: mpsc::Sender<ApprovalDelivery>,
    ) {
        let mut state = self.inner.lock().unwrap();
        state.approvals.insert(
            ApprovalKey {
                session_id: binding.session_id.clone(),
                generation: binding.generation.clone(),
                approval_id: approval_id.to_owned(),
            },
            tx,
        );
    }

    pub(crate) fn unregister_approval(&self, binding: &Binding, approval_id: &str) {
        let mut state = self.inner.lock().unwrap();
        state.approvals.remove(&ApprovalKey {
            session_id: binding.session_id.clone(),
            generation: binding.generation.clone(),
            approval_id: approval_id.to_owned(),
        });
    }

    pub(crate) fn clear_generation_approvals(&self, generation: &str) {
        let mut state = self.inner.lock().unwrap();
        state.approvals.retain(|k, _| k.generation != generation);
    }

    /// 将前端审批答复投递至对应受管实例；若已过期、断连、代次不匹配或通道不可用，明确返回错误。
    pub(crate) async fn respond_permission(
        &self,
        session_id: &str,
        generation: &str,
        approval_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        let key = ApprovalKey {
            session_id: session_id.to_owned(),
            generation: generation.to_owned(),
            approval_id: approval_id.to_owned(),
        };
        let sender = {
            let state = self.inner.lock().unwrap();
            let Some(session) = state.sessions.get(session_id) else {
                return Err("Approval session is no longer active".into());
            };
            if session.binding.generation != generation
                || session.control["control"]["disconnected"] == true
            {
                return Err("Approval expired because the runtime connection changed".into());
            }
            state
                .approvals
                .get(&key)
                .cloned()
                .ok_or_else(|| "Approval request has already been resolved or expired".to_owned())?
        };
        let (ack_tx, ack_rx) = oneshot::channel();
        sender
            .try_send(ApprovalDelivery {
                session_id: session_id.to_owned(),
                approval_id: approval_id.to_owned(),
                option_id: option_id.to_owned(),
                ack: ack_tx,
            })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => "Approval queue is full".to_owned(),
                mpsc::error::TrySendError::Closed(_) => {
                    "Approval channel closed before delivery".to_owned()
                }
            })?;
        ack_rx
            .await
            .map_err(|_| "Approval handler dropped before confirming delivery".to_owned())?
    }

    /// 返回指定会话所属项目目录名（无项目或未注册返回 `None`，避免克隆完整快照）。
    pub(crate) fn session_project_name(&self, session_id: &str) -> Option<String> {
        let state = self.inner.lock().unwrap();
        let meta = &state.sessions.get(session_id)?.meta;
        crate::notify::project_name_from_cwd(&meta.cwd, meta.is_no_project)
    }

    /// 返回指定会话的权威恢复快照（用于序号缺口或缓冲溢出时重同步）。
    pub(crate) fn snapshot_session(&self, session_id: &str) -> Option<SessionRecoverySnapshot> {
        let state = self.inner.lock().unwrap();
        state
            .sessions
            .get(session_id)
            .map(ProjectedSession::to_recovery_snapshot)
    }

    /// 返回全部活跃受管会话的恢复快照（用于 WebView 重载后恢复后台任务与审批）。
    pub(crate) fn all_snapshots(&self) -> Vec<SessionRecoverySnapshot> {
        let state = self.inner.lock().unwrap();
        state
            .sessions
            .values()
            .map(ProjectedSession::to_recovery_snapshot)
            .collect()
    }

    pub(crate) fn remove_session(&self, session_id: &str) {
        let mut state = self.inner.lock().unwrap();
        state.sessions.remove(session_id);
        state.approvals.retain(|k, _| k.session_id != session_id);
    }

    #[cfg(test)]
    pub(crate) fn task_status_label(status: crate::runtime_contract::TaskStatus) -> &'static str {
        use crate::runtime_contract::TaskStatus;
        match status {
            TaskStatus::Running => "in_progress",
            TaskStatus::Completed => "completed",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "stopped",
            TaskStatus::Unknown => "unknown",
        }
    }

    pub(crate) fn active_session_ids(&self) -> HashSet<String> {
        let state = self.inner.lock().unwrap();
        state.sessions.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{JsonRpcTransport, RuntimeKey, RuntimeManager, TransportConfig};
    use crate::runtime_contract::{Change, Owner, TaskStatus};
    use tokio::io::duplex;

    fn test_key(agent: &str) -> RuntimeKey {
        RuntimeKey {
            agent: agent.into(),
            workspace: "proj-1".into(),
            profile: None,
            policy_scope: Some("build".into()),
            manual_path: None,
            proxy: None,
        }
    }

    #[tokio::test]
    async fn controlled_runtime_cross_turn_recovery_approval_routing_and_disconnect() {
        let mgr = RuntimeManager::default();
        let hub = SessionEventHub::default();

        let (ci, _sr) = duplex(4096);
        let (_sw, co) = duplex(4096);
        let (transport, _streams) = JsonRpcTransport::spawn(ci, co, TransportConfig::default());
        let gen1 = mgr
            .register_instance(test_key("zcode-desktop"), transport, None)
            .unwrap();
        let binding = mgr.bind_session("chat-1", &gen1, None).unwrap();

        hub.register_session(
            binding.clone(),
            mgr.session_snapshot("chat-1").unwrap(),
            SessionMetadata {
                agent: "zcode-desktop".into(),
                project: 0,
                cwd: r"D:\demo\repo".into(),
                is_no_project: false,
                native_id: Some("sess-native-1".into()),
                source: Some("zcode_desktop".into()),
            },
        );

        let _ = mgr.apply_change(&binding, Change::Submit("req-1"));
        let (ctrl_start, _) = mgr.apply_change(&binding, Change::Start("turn-1", Some("req-1")));
        let env1 = hub
            .publish(
                &binding,
                SessionEventKind::TurnStarted,
                ctrl_start.clone(),
                Some("turn-1".into()),
                Some("req-1".into()),
                None,
                None,
                json!({"question": "Review PR", "auto": false, "started": 100}),
            )
            .unwrap();
        assert_eq!(env1.seq, 1);

        // 带 messageId 的增量之后插入工具，恢复快照应保留 messages 映射防止后续增量重复建块。
        hub.publish(
            &binding,
            SessionEventKind::TurnDelta,
            None,
            Some("turn-1".into()),
            None,
            None,
            None,
            json!({"messageId": "m1", "delta": "Hello "}),
        )
        .unwrap();

        for job in ["job-a", "job-b", "job-c"] {
            let (ctrl, _) =
                mgr.apply_change(&binding, Change::Task(job, "turn-1", TaskStatus::Running));
            hub.publish(
                &binding,
                SessionEventKind::TaskUpdated,
                ctrl,
                Some("turn-1".into()),
                None,
                Some(job.into()),
                None,
                json!({"activity": {"id": job, "kind": "subAgent", "background": true, "status": "in_progress"}}),
            )
            .unwrap();
        }

        // 模拟后台任务 job-a 先进入 unknown 再对账恢复为 in_progress（不得把 unknown 锁成终态）。
        let (ctrl, _) =
            mgr.apply_change(&binding, Change::Task("job-a", "turn-1", TaskStatus::Unknown));
        hub.publish(
            &binding,
            SessionEventKind::TaskUpdated,
            ctrl,
            Some("turn-1".into()),
            None,
            Some("job-a".into()),
            None,
            json!({"activity": {"id": "job-a", "background": true, "status": "unknown"}}),
        )
        .unwrap();
        let (ctrl, _) =
            mgr.apply_change(&binding, Change::Task("job-a", "turn-1", TaskStatus::Running));
        hub.publish(
            &binding,
            SessionEventKind::TaskUpdated,
            ctrl,
            Some("turn-1".into()),
            None,
            Some("job-a".into()),
            None,
            json!({"activity": {"id": "job-a", "background": true, "status": "in_progress"}}),
        )
        .unwrap();

        let (ctrl, _) = mgr.apply_change(&binding, Change::Finish("turn-1"));
        hub.publish(
            &binding,
            SessionEventKind::TurnFinished,
            ctrl,
            Some("turn-1".into()),
            None,
            None,
            None,
            json!({"ended": 200}),
        )
        .unwrap();

        // 迟到的旧 revision 控制快照不得倒退 hub 中已更新的控制面版本。
        let rev_before = hub.snapshot_session("chat-1").unwrap().control["revision"]
            .as_u64()
            .unwrap();
        hub.publish(
            &binding,
            SessionEventKind::Control,
            ctrl_start,
            None,
            None,
            None,
            None,
            json!({}),
        )
        .unwrap();
        assert_eq!(
            hub.snapshot_session("chat-1").unwrap().control["revision"].as_u64(),
            Some(rev_before)
        );

        // 主轮结束后收到归属于后台任务 job-a 的跨轮审批（T01/T02）。
        let (ctrl, _) =
            mgr.apply_change(&binding, Change::Ask("perm-1", Owner::Task("job-a".into())));
        let (ap_tx, mut ap_rx) = mpsc::channel::<ApprovalDelivery>(4);
        hub.register_approval(&binding, "perm-1", ap_tx);
        hub.publish(
            &binding,
            SessionEventKind::ApprovalRequested,
            ctrl,
            Some("turn-1".into()),
            None,
            Some("job-a".into()),
            Some("perm-1".into()),
            json!({"approval": {"id": "perm-1", "title": "Write", "options": [{"id": "allow_once", "label": "Allow"}]}}),
        )
        .unwrap();

        let snap = hub.snapshot_session("chat-1").unwrap();
        assert_eq!(snap.cwd, r"D:\demo\repo");
        assert_eq!(snap.turns.len(), 1);
        assert_eq!(snap.turns[0].messages.get("m:m1"), Some(&0));
        assert_eq!(snap.turns[0].outcome.as_deref(), Some("completed"));
        assert_eq!(snap.turns[0].blocks[1]["status"], "in_progress");
        assert_eq!(snap.turns[0].blocks[4]["status"], "pending");

        // 旧代次审批被拒绝，正确代次审批成功投递并确认（T01）。
        assert!(hub
            .respond_permission("chat-1", "inst-stale", "perm-1", "allow_once")
            .await
            .is_err());

        let respond_task = tokio::spawn({
            let hub = hub.clone();
            let gen1 = gen1.clone();
            async move {
                hub.respond_permission("chat-1", &gen1, "perm-1", "allow_once")
                    .await
            }
        });
        let delivery = ap_rx.recv().await.unwrap();
        assert_eq!(delivery.approval_id, "perm-1");
        assert_eq!(delivery.option_id, "allow_once");
        delivery.ack.send(Ok(())).unwrap();
        respond_task.await.unwrap().unwrap();
        hub.unregister_approval(&binding, "perm-1");

        // 用户追问开启 turn-2，随后旧任务 job-a 完成，只更新原 turn-1 而不污染 turn-2（T03）。
        let _ = mgr.apply_change(&binding, Change::Submit("req-2"));
        let (ctrl, _) = mgr.apply_change(&binding, Change::Start("turn-2", Some("req-2")));
        hub.publish(
            &binding,
            SessionEventKind::TurnStarted,
            ctrl,
            Some("turn-2".into()),
            Some("req-2".into()),
            None,
            None,
            json!({"question": "Follow up", "auto": false, "started": 300}),
        )
        .unwrap();

        let (ctrl, _) = mgr.apply_change(
            &binding,
            Change::Task("job-a", "turn-1", TaskStatus::Completed),
        );
        hub.publish(
            &binding,
            SessionEventKind::TaskUpdated,
            ctrl,
            Some("turn-1".into()),
            None,
            Some("job-a".into()),
            None,
            json!({"activity": {"id": "job-a", "background": true, "status": SessionEventHub::task_status_label(TaskStatus::Completed)}}),
        )
        .unwrap();

        let snap2 = hub.snapshot_session("chat-1").unwrap();
        assert_eq!(snap2.turns.len(), 2);
        assert_eq!(snap2.turns[0].blocks[1]["status"], "completed");
        assert!(snap2.turns[1].blocks.is_empty());

        // 异常断连：未完成后台任务 job-b/job-c 标为 unknown，挂起审批不可再响应（T07）。
        let (_, updates) = mgr.handle_disconnect(&gen1);
        assert_eq!(updates.len(), 1);
        hub.publish(
            &binding,
            SessionEventKind::Control,
            Some(updates[0].1.clone()),
            None,
            None,
            None,
            None,
            json!({}),
        )
        .unwrap();
        let snap_after = hub.snapshot_session("chat-1").unwrap();
        assert_eq!(snap_after.control["control"]["disconnected"], true);
        assert_eq!(snap_after.turns[0].blocks[1]["status"], "completed");
        assert_eq!(snap_after.turns[0].blocks[2]["status"], "unknown");
        assert_eq!(snap_after.turns[0].blocks[3]["status"], "unknown");
        assert!(hub
            .respond_permission("chat-1", &gen1, "perm-1", "allow_once")
            .await
            .is_err());
    }
}
