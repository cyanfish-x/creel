//! ZCode V4 `v4/conversation/frame` 子会话流解码与投影模块。
//!
//! 仅用于只读观察 ZCode 运行中子 Agent（`topic: "conversation/<childSessionId>"`）：
//! - 支持 `kind: "complete"` 与 `kind: "chunk"`（Base64 分片重组）；
//! - 消费 `snapshot` 与 `delta`（`row.appended` / `row.upserted` / `row.removed` / `row.delta` / `state.updated`）；
//! - 归一化输出 Creel 统一的 `Turn[]` 与 `(live, status, model, effort, notice)` 快照。

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const MAX_PENDING_CHUNKS: usize = 32;

pub(crate) struct V4SnapshotView {
    pub turns: Vec<Value>,
    pub live: bool,
    pub status: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub notice: Option<String>,
}

struct ChunkEntry {
    total: usize,
    parts: Vec<Option<String>>,
}

#[derive(Default)]
pub(crate) struct V4ConversationState {
    rows: BTreeMap<i64, Value>,
    phase: String,
    last_error: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    chunks: HashMap<String, ChunkEntry>,
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in clean {
        if b == b'=' {
            break;
        }
        let v = val(b)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn phase_to_creel(phase: &str) -> (bool, &'static str) {
    match phase {
        "running" | "streaming" | "executing" | "starting" | "queued" | "waitingPermission"
        | "waitingInput" | "retrying" | "in_progress" => (true, "running"),
        "completedFailed" | "failed" | "error" | "errored" => (false, "failed"),
        "completedCancelled" | "cancelled" | "canceled" | "stopped" | "interrupted" => {
            (false, "stopped")
        }
        "completedSuccess" | "completed" | "success" | "idle" => (false, "completed"),
        _ => (false, "completed"),
    }
}

fn row_status_to_creel(status: Option<&str>) -> &'static str {
    match status {
        Some("completed" | "success" | "succeeded" | "completedSuccess") => "completed",
        Some("error" | "failed" | "completedFailed" | "errored") => "failed",
        Some("cancelled" | "canceled" | "stopped" | "completedCancelled" | "interrupted") => {
            "stopped"
        }
        Some("running" | "streaming" | "in_progress" | "inProgress" | "pending" | "executing") => {
            "in_progress"
        }
        _ => "completed",
    }
}

fn extract_error_text(v: &Value) -> Option<String> {
    if v.is_null() {
        return None;
    }
    v.as_str()
        .or_else(|| v["message"].as_str())
        .or_else(|| v["data"]["message"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn extract_model_from_config(cfg: &Value) -> (Option<String>, Option<String>) {
    let cur = &cfg["model"]["current"];
    let model = cur["label"]
        .as_str()
        .or_else(|| cur["modelId"].as_str())
        .or_else(|| cfg["model"]["modelId"].as_str())
        .or_else(|| cfg["modelSelection"]["modelId"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let effort = cfg["thoughtLevel"]["current"]
        .as_str()
        .or_else(|| cfg["reasoningLevel"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    (model, effort)
}

fn append_at_path(target: &mut Value, path: &str, suffix: &str) {
    let parts: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return;
    }
    let mut cur = target;
    for key in &parts[..parts.len() - 1] {
        if !cur.is_object() {
            return;
        }
        cur = cur
            .as_object_mut()
            .unwrap()
            .entry((*key).to_owned())
            .or_insert_with(|| json!({}));
    }
    if let Some(obj) = cur.as_object_mut() {
        let leaf = parts[parts.len() - 1];
        let mut next = obj
            .get(leaf)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        next.push_str(suffix);
        obj.insert(leaf.to_owned(), json!(next));
    }
}

impl V4ConversationState {
    fn extract_logical_frame(&mut self, params: &Value) -> Option<Value> {
        let kind = params["kind"].as_str().unwrap_or("complete");
        if kind == "complete" {
            if params["frame"].is_object() {
                return Some(params["frame"].clone());
            }
            if let Some(b64) = params["dataBase64"].as_str() {
                let bytes = decode_base64(b64)?;
                return serde_json::from_slice(&bytes).ok();
            }
            return None;
        }
        if kind == "chunk" {
            let fid = params["logicalFrameId"].as_str()?.to_owned();
            let total = params["totalChunks"]
                .as_u64()
                .or_else(|| params["chunkCount"].as_u64())? as usize;
            let idx = params["chunkIndex"].as_u64()? as usize;
            let data = params["dataBase64"].as_str()?.to_owned();
            if total == 0 || idx >= total || total > 1024 {
                return None;
            }
            if self.chunks.len() >= MAX_PENDING_CHUNKS && !self.chunks.contains_key(&fid) {
                self.chunks.clear();
            }
            let entry = self.chunks.entry(fid.clone()).or_insert_with(|| ChunkEntry {
                total,
                parts: vec![None; total],
            });
            if entry.total != total {
                return None;
            }
            entry.parts[idx] = Some(data);
            if entry.parts.iter().all(Option::is_some) {
                let done = self.chunks.remove(&fid)?;
                let mut combined = Vec::new();
                for part in done.parts.into_iter().flatten() {
                    combined.extend_from_slice(&decode_base64(&part)?);
                }
                return serde_json::from_slice(&combined).ok();
            }
        }
        None
    }

    fn apply_control_patch(&mut self, control: &Value) {
        if let Some(ph) = control["phase"].as_str().filter(|s| !s.is_empty()) {
            self.phase = ph.to_owned();
        }
        if control.get("lastError").is_some() {
            self.last_error = extract_error_text(&control["lastError"]);
        }
    }

    pub(crate) fn apply_wire_notification(&mut self, params: &Value) -> Option<V4SnapshotView> {
        let frame = self.extract_logical_frame(params)?;
        let payload = frame.get("payload").unwrap_or(&frame);
        let pkind = payload["kind"].as_str().unwrap_or_default();

        match pkind {
            "snapshot" => {
                let snap = &payload["snapshot"];
                self.rows.clear();
                for row in snap["rows"]["window"].as_array().into_iter().flatten() {
                    if let Some(rid) = row["rowId"].as_i64() {
                        self.rows.insert(rid, row.clone());
                    }
                }
                if snap["control"].is_object() {
                    self.apply_control_patch(&snap["control"]);
                }
                if snap["config"].is_object() {
                    let (m, e) = extract_model_from_config(&snap["config"]);
                    if m.is_some() {
                        self.model = m;
                    }
                    if e.is_some() {
                        self.effort = e;
                    }
                }
                Some(self.to_view())
            }
            "delta" => {
                let ops = payload["ops"]
                    .as_array()
                    .or_else(|| payload["deltas"].as_array())?;
                let mut changed = false;
                for op in ops {
                    match op["op"].as_str().unwrap_or_default() {
                        "row.appended" | "row.upserted" => {
                            if let Some(rid) = op["row"]["rowId"].as_i64() {
                                self.rows.insert(rid, op["row"].clone());
                                changed = true;
                            }
                        }
                        "row.removed" => {
                            if let Some(from) = op["fromRowId"].as_i64() {
                                self.rows.split_off(&from);
                                changed = true;
                            }
                        }
                        "row.delta" => {
                            if let (Some(rid), Some(path), Some(append)) = (
                                op["rowId"].as_i64(),
                                op["path"].as_str(),
                                op["append"].as_str(),
                            ) {
                                if let Some(row) = self.rows.get_mut(&rid) {
                                    append_at_path(row, path, append);
                                    changed = true;
                                }
                            }
                        }
                        "state.updated" => {
                            let patch = &op["patch"];
                            if patch["control"].is_object() {
                                self.apply_control_patch(&patch["control"]);
                                changed = true;
                            }
                            if patch["config"].is_object() {
                                let (m, e) = extract_model_from_config(&patch["config"]);
                                if m.is_some() {
                                    self.model = m;
                                    changed = true;
                                }
                                if e.is_some() {
                                    self.effort = e;
                                    changed = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                changed.then(|| self.to_view())
            }
            _ => None,
        }
    }

    pub(crate) fn to_view(&self) -> V4SnapshotView {
        let mut turn_order: Vec<String> = Vec::new();
        let mut turn_map: HashMap<String, Value> = HashMap::new();

        let ensure_turn = |order: &mut Vec<String>, map: &mut HashMap<String, Value>, tid: &str| {
            if !map.contains_key(tid) {
                order.push(tid.to_owned());
                map.insert(
                    tid.to_owned(),
                    json!({
                        "turnId": tid,
                        "question": "",
                        "reply": "",
                        "notice": "",
                        "blocks": [],
                    }),
                );
            }
        };

        for row in self.rows.values() {
            if row["visibility"].as_str() == Some("hidden") {
                continue;
            }
            let tid = row["productTurnId"]
                .as_str()
                .or_else(|| row["turnId"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("turn-1");
            let kind = row["kind"].as_str().unwrap_or_default();
            match kind {
                "turnHeader" => {
                    ensure_turn(&mut turn_order, &mut turn_map, tid);
                    let turn = turn_map.get_mut(tid).unwrap();
                    if let Some(started) = row["startedAt"].as_i64() {
                        turn["started"] = json!(started);
                    }
                    if let Some(ended) = row["endedAt"].as_i64() {
                        turn["ended"] = json!(ended);
                    }
                    if let Some(st) = row["state"].as_str() {
                        let (is_live, norm) = phase_to_creel(st);
                        if !is_live {
                            turn["outcome"] = json!(norm);
                        }
                    }
                }
                "userInput" => {
                    ensure_turn(&mut turn_order, &mut turn_map, tid);
                    if let Some(text) = row["text"].as_str().filter(|s| !s.is_empty()) {
                        let turn = turn_map.get_mut(tid).unwrap();
                        let prev = turn["question"].as_str().unwrap_or_default();
                        turn["question"] = if prev.is_empty() {
                            json!(text)
                        } else {
                            json!(format!("{prev}\n\n{text}"))
                        };
                    }
                }
                "reasoning" => {
                    let text = row["text"].as_str().unwrap_or_default();
                    if text.is_empty() {
                        continue;
                    }
                    ensure_turn(&mut turn_order, &mut turn_map, tid);
                    let turn = turn_map.get_mut(tid).unwrap();
                    let rid = row["entityId"]
                        .as_str()
                        .or_else(|| row["assistantResponseId"].as_str())
                        .map(|s| format!("r:{s}"))
                        .unwrap_or_else(|| format!("r:{}", row["rowId"]));
                    let status = if row["streaming"].as_bool() == Some(true) {
                        "in_progress"
                    } else {
                        "completed"
                    };
                    turn["blocks"].as_array_mut().unwrap().push(json!({
                        "id": rid,
                        "kind": "reasoning",
                        "status": status,
                        "detail": text.chars().take(64_000).collect::<String>(),
                    }));
                }
                "assistantText" => {
                    let text = row["text"].as_str().unwrap_or_default();
                    if text.is_empty() {
                        continue;
                    }
                    ensure_turn(&mut turn_order, &mut turn_map, tid);
                    let turn = turn_map.get_mut(tid).unwrap();
                    turn["blocks"].as_array_mut().unwrap().push(json!(text));
                    let prev = turn["reply"].as_str().unwrap_or_default();
                    turn["reply"] = if prev.is_empty() {
                        json!(text)
                    } else {
                        json!(format!("{prev}\n\n{text}"))
                    };
                }
                "toolCall" => {
                    ensure_turn(&mut turn_order, &mut turn_map, tid);
                    let turn = turn_map.get_mut(tid).unwrap();
                    let call_id = row["toolCallId"]
                        .as_str()
                        .or_else(|| row["entityId"].as_str())
                        .unwrap_or_default();
                    let tool_name = row["toolName"].as_str().unwrap_or("tool");
                    let label = row["title"]
                        .as_str()
                        .or_else(|| row["summary"].as_str())
                        .or_else(|| row["displayTitle"].as_str())
                        .unwrap_or(tool_name);
                    let command = row["input"]["command"]
                        .as_str()
                        .or_else(|| row["command"].as_str());
                    let detail = row["error"]
                        .as_str()
                        .or_else(|| row["output"].as_str())
                        .or_else(|| row["outputPreview"]["text"].as_str())
                        .or_else(|| row["outputPreview"].as_str())
                        .or_else(|| row["streamingOutput"].as_str())
                        .unwrap_or_default();
                    let status = row_status_to_creel(row["status"].as_str());
                    let is_bash = tool_name.eq_ignore_ascii_case("bash")
                        || tool_name.eq_ignore_ascii_case("run_command");
                    let mut act = json!({
                        "id": call_id,
                        "kind": if is_bash { "commandExecution" } else { "tool" },
                        "toolName": tool_name,
                        "label": label,
                        "status": status,
                        "detail": detail.chars().take(64_000).collect::<String>(),
                    });
                    if let Some(cmd) = command {
                        act["command"] = json!(cmd);
                    }
                    if let Some(started) = row["startedAt"].as_i64() {
                        act["start"] = json!(started);
                    }
                    if let Some(dur) = row["durationMs"].as_i64() {
                        act["duration"] = json!(dur);
                    }
                    turn["blocks"].as_array_mut().unwrap().push(act);
                }
                _ => {}
            }
        }

        let (live, status) = if self.phase.is_empty() {
            (false, "completed")
        } else {
            phase_to_creel(&self.phase)
        };
        let mut turns: Vec<Value> = turn_order
            .into_iter()
            .filter_map(|id| turn_map.remove(&id))
            .collect();
        if let (Some(err), Some(last)) = (&self.last_error, turns.last_mut()) {
            if last["notice"].as_str().unwrap_or_default().is_empty() {
                last["notice"] = json!(err);
            }
        }
        V4SnapshotView {
            turns,
            live,
            status: status.to_owned(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            notice: self.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn decodes_v4_snapshot_and_streaming_deltas() {
        let mut state = V4ConversationState::default();
        let snap = json!({
            "kind": "complete",
            "frame": {
                "payload": {
                    "kind": "snapshot",
                    "snapshot": {
                        "control": { "phase": "running", "lastError": null },
                        "config": { "model": { "current": { "modelId": "GLM-5.4" } }, "thoughtLevel": { "current": "high" } },
                        "rows": {
                            "window": [
                                { "rowId": 1, "productTurnId": "t1", "kind": "turnHeader", "startedAt": 1000, "state": "running" },
                                { "rowId": 2, "productTurnId": "t1", "kind": "userInput", "text": "Explore codebase" },
                                { "rowId": 3, "productTurnId": "t1", "kind": "reasoning", "entityId": "r1", "text": "Checking files", "streaming": true },
                                { "rowId": 4, "productTurnId": "t1", "kind": "assistantText", "text": "Found " },
                                { "rowId": 5, "productTurnId": "t1", "kind": "toolCall", "toolCallId": "c1", "toolName": "Bash", "input": { "command": "ls" }, "status": "running" }
                            ]
                        }
                    }
                }
            }
        });
        let view = state.apply_wire_notification(&snap).unwrap();
        assert!(view.live);
        assert_eq!(view.status, "running");
        assert_eq!(view.model.as_deref(), Some("GLM-5.4"));
        assert_eq!(view.effort.as_deref(), Some("high"));
        assert_eq!(view.turns.len(), 1);
        assert_eq!(view.turns[0]["question"], "Explore codebase");
        assert_eq!(view.turns[0]["reply"], "Found ");

        let delta = json!({
            "kind": "complete",
            "frame": {
                "payload": {
                    "kind": "delta",
                    "ops": [
                        { "op": "row.delta", "rowId": 4, "path": "text", "append": "3 modules." },
                        { "op": "row.upserted", "row": { "rowId": 5, "productTurnId": "t1", "kind": "toolCall", "toolCallId": "c1", "toolName": "Bash", "input": { "command": "ls" }, "status": "completed", "output": "a b c" } },
                        { "op": "state.updated", "patch": { "control": { "phase": "completedSuccess", "lastError": null } } }
                    ]
                }
            }
        });
        let view2 = state.apply_wire_notification(&delta).unwrap();
        assert!(!view2.live);
        assert_eq!(view2.status, "completed");
        assert_eq!(view2.turns[0]["reply"], "Found 3 modules.");
        let blocks = view2.turns[0]["blocks"].as_array().unwrap();
        let bash = blocks.iter().find(|b| b["id"] == "c1").unwrap();
        assert_eq!(bash["status"], "completed");
        assert_eq!(bash["detail"], "a b c");
    }

    #[test]
    fn reassembles_chunked_base64_v4_frames() {
        let mut state = V4ConversationState::default();
        let frame_json = serde_json::to_vec(&json!({
            "payload": {
                "kind": "snapshot",
                "snapshot": {
                    "control": { "phase": "completedSuccess", "lastError": null },
                    "rows": { "window": [{ "rowId": 1, "productTurnId": "t1", "kind": "assistantText", "text": "chunked ok" }] }
                }
            }
        }))
        .unwrap();
        let mid = frame_json.len() / 2;
        let p0 = base64::engine::general_purpose::STANDARD.encode(&frame_json[..mid]);
        let p1 = base64::engine::general_purpose::STANDARD.encode(&frame_json[mid..]);
        assert!(state
            .apply_wire_notification(&json!({
                "kind": "chunk",
                "logicalFrameId": "lf-1",
                "chunkIndex": 0,
                "totalChunks": 2,
                "dataBase64": p0
            }))
            .is_none());
        let view = state
            .apply_wire_notification(&json!({
                "kind": "chunk",
                "logicalFrameId": "lf-1",
                "chunkIndex": 1,
                "totalChunks": 2,
                "dataBase64": p1
            }))
            .unwrap();
        assert_eq!(view.turns[0]["reply"], "chunked ok");
    }
}
