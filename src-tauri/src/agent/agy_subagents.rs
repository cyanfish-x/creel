use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Seek, SeekFrom},
};

type Key = (String, String);

#[derive(Default)]
pub(super) struct Evidence {
    turns: Vec<HashMap<Key, Option<String>>>,
    pending: Option<Key>,
    list: bool,
    offset: u64,
    kill: Vec<String>,
    exited: std::collections::HashSet<String>,
}

fn argument(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    Some(serde_json::from_str::<String>(s).unwrap_or_else(|_| s.to_owned()))
}

impl Evidence {
    fn push(&mut self, step: &Value) {
        if step["type"] == "USER_INPUT" || step["source"] == "USER_EXPLICIT" {
            self.turns.push(HashMap::new());
            self.pending = None;
            self.list = false;
            self.kill.clear();
        }
        let Some(turn) = self.turns.last_mut() else {
            return;
        };
        if step["type"] == "PLANNER_RESPONSE" {
            let calls = step["tool_calls"].as_array().into_iter().flatten();
            let mut creates = calls.clone().filter(|c| c["name"] == "invoke_subagent");
            self.pending = creates.next().and_then(|c| {
                let a = &c["args"];
                Some((argument(&a["Role"])?, argument(&a["Prompt"])?))
            });
            // 同批多个创建结果没有调用 ID，不能按返回顺序猜测归属。
            if creates.next().is_some() {
                self.pending = None;
            }
            self.list = calls.clone().any(|c| {
                c["name"] == "manage_subagents"
                    && argument(&c["args"]["Action"]).as_deref() == Some("list")
            });
            if let Some(key) = &self.pending {
                if let Some(previous) = turn.get_mut(key) {
                    *previous = None;
                }
            }
            let mut kills = calls.filter(|c| {
                c["name"] == "manage_subagents"
                    && argument(&c["args"]["Action"]).as_deref() == Some("kill")
            });
            self.kill = kills
                .next()
                .and_then(|c| serde_json::from_str(c["args"]["ConversationIds"].as_str()?).ok())
                .unwrap_or_default();
            if kills.next().is_some() {
                self.kill.clear();
            }
        }
        if step.get("exit_code").is_some()
            || step["type"] != "GENERIC"
            || step["status"] != "DONE"
            || step["source"] != "MODEL"
        {
            return;
        }
        let Some(body) = step["content"]
            .as_str()
            .and_then(|s| s.strip_prefix("Created At: "))
            .and_then(|s| s.split_once('\n'))
            .and_then(|(_, s)| s.strip_prefix("Completed At: "))
            .and_then(|s| s.split_once('\n'))
            .map(|(_, s)| s.trim())
        else {
            return;
        };
        if let Some(raw) = body.strip_prefix("Created the following subagent:") {
            let Some(key) = self.pending.take() else {
                return;
            };
            let Some(Ok(data)) = serde_json::Deserializer::from_str(raw)
                .into_iter::<Value>()
                .next()
            else {
                return;
            };
            let id = data["conversationId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            turn.entry(key).and_modify(|v| *v = None).or_insert(id);
        } else if body.lines().next()
            == Some(&format!(
                "Successfully killed {} subagent(s) and their descendants.",
                self.kill.len()
            ))
        {
            self.exited.extend(self.kill.drain(..));
        } else if self.list {
            let Some((header, raw)) = body.split_once('\n') else {
                return;
            };
            let Ok(list) = serde_json::from_str::<Vec<Value>>(raw) else {
                return;
            };
            if header != format!("You have {} active subagent(s):", list.len()) {
                return;
            }
            let Some(ids) = list
                .iter()
                .map(|v| v["conversationId"].as_str().filter(|s| !s.is_empty()))
                .collect::<Option<Vec<_>>>()
            else {
                return;
            };
            self.list = false;
            for id in turn.values().flatten() {
                if !ids.contains(&id.as_str()) {
                    self.exited.insert(id.clone());
                }
            }
        }
    }

    fn child_id(&self, index: usize, key: &Key) -> Option<&str> {
        self.turns
            .get(index)
            .and_then(|t| t.get(key))
            .and_then(Option::as_deref)
    }

    fn ended(&self, index: usize, key: &Key) -> bool {
        self.child_id(index, key)
            .is_some_and(|id| self.exited.contains(id))
    }

    pub(super) fn replay(&self, loaded: &mut Value) {
        let Some(turns) = loaded["turns"].as_array_mut() else {
            return;
        };
        if turns.len() != self.turns.len() {
            return;
        }
        for (i, turn) in turns.iter_mut().enumerate() {
            for b in turn["blocks"].as_array_mut().into_iter().flatten() {
                if b["kind"] != "subAgent" {
                    continue;
                }
                if let (Some(role), Some(prompt)) =
                    (b["subAgent"]["role"].as_str(), b["detail"].as_str())
                {
                    let key = (role.to_owned(), prompt.to_owned());
                    if let Some(cid) = self.child_id(i, &key) {
                        if b["subAgent"].is_object()
                            && b["subAgent"]["threadId"]
                                .as_str()
                                .is_none_or(str::is_empty)
                        {
                            b["subAgent"]["threadId"] = json!(cid);
                        }
                    }
                    if b["status"] == "dispatched" && self.ended(i, &key) {
                        b["status"] = json!("stopped");
                        b["subAgent"]["state"] = json!("stopped");
                    }
                }
            }
        }
    }
}

pub(super) fn load(session: &str, mut evidence: Evidence) -> Evidence {
    if !super::history::is_safe_session_id(session) {
        return evidence;
    }
    let roots = crate::token_stats::ScanRoots::detect_default();
    for brain in roots.agy_brain_dirs() {
        let path = brain
            .join(session)
            .join(".system_generated/logs/transcript.jsonl");
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        if reader
            .get_ref()
            .metadata()
            .is_ok_and(|m| m.len() < evidence.offset)
        {
            evidence = Evidence::default();
        }
        if reader.seek(SeekFrom::Start(evidence.offset)).is_err() {
            break;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line).is_err() || line.is_empty() {
                break;
            }
            if let Ok(step) = serde_json::from_slice(&line) {
                evidence.push(&step)
            } else if !line.ends_with(b"\n") {
                break;
            }
            evidence.offset += line.len() as u64;
        }
        break;
    }
    evidence
}

#[derive(Default)]
pub(super) struct Tracker {
    active: HashMap<String, Key>,
    emitted_ids: std::collections::HashSet<String>,
    manage: std::collections::HashSet<String>,
    retry: bool,
    evidence: Evidence,
}

impl Tracker {
    pub(super) async fn update(&mut self, session: &str, u: &Value) -> Vec<Value> {
        let Some(id) = u["toolCallId"].as_str() else {
            return vec![];
        };
        let a = if u["rawInput"]["Role"].is_string() {
            &u["rawInput"]
        } else {
            &u["args"]
        };
        let mut spawned_completed = false;
        if u["name"] == "invoke_subagent" {
            if let (Some(role), Some(prompt)) = (a["Role"].as_str(), a["Prompt"].as_str()) {
                self.active
                    .insert(id.to_owned(), (role.to_owned(), prompt.to_owned()));
            }
            if u["status"] == "completed" {
                spawned_completed = true;
            }
        }
        if u["status"] == "failed" {
            self.active.remove(id);
            self.emitted_ids.remove(id);
        }
        if u["name"] == "manage_subagents" {
            self.manage.insert(id.to_owned());
        }
        let managed_completed = u["status"] == "completed" && self.manage.remove(id);
        let needs_id_lookup = self.active.keys().any(|k| !self.emitted_ids.contains(k));
        if self.active.is_empty()
            || !(managed_completed || spawned_completed || self.retry || needs_id_lookup)
        {
            return vec![];
        }
        // ACP 更新可能先于日志落盘，在下次工具事件再核对一次。
        self.retry = managed_completed || spawned_completed;
        self.refresh(session).await
    }

    pub(super) async fn refresh(&mut self, session: &str) -> Vec<Value> {
        if self.active.is_empty() {
            return vec![];
        }
        let session = session.to_owned();
        let previous = std::mem::take(&mut self.evidence);
        let Ok(ev) = tokio::task::spawn_blocking(move || load(&session, previous)).await else {
            return vec![];
        };
        let mut events = vec![];
        let turn_idx = ev.turns.len().saturating_sub(1);
        for (id, key) in &self.active {
            if !self.emitted_ids.contains(id) {
                if let Some(cid) = ev.child_id(turn_idx, key) {
                    self.emitted_ids.insert(id.clone());
                    events.push(json!({
                        "activity": {
                            "id": id,
                            "kind": "subAgent",
                            "subAgent": { "threadId": cid }
                        }
                    }));
                }
            }
        }
        self.active.retain(|id, key| {
            if !ev.ended(turn_idx, key) {
                return true;
            }
            events.push(json!({"activity":{"id":id,"kind":"subAgent","status":"stopped","subAgent":{"state":"stopped"}}}));
            false
        });
        self.evidence = ev;
        events
    }
}

pub(crate) struct AgyChildTranscriptView {
    pub turns: Vec<Value>,
    pub live: bool,
    pub status: String,
    pub model: Option<String>,
}

/// 按 source 优先级查找本地 Antigravity 子会话的 `transcript.jsonl`。
pub(crate) fn find_child_transcript_path(
    child_id: &str,
    source: Option<&str>,
) -> Option<std::path::PathBuf> {
    if !super::history::is_safe_session_id(child_id) {
        return None;
    }
    let roots = crate::token_stats::ScanRoots::detect_default();
    let mut dirs: Vec<_> = roots.agy_brain_dirs().collect();
    let prefer_desktop = source == Some("agy_desktop");
    dirs.sort_by_key(|p| {
        let s = p.to_string_lossy();
        let is_cli = s.contains("antigravity-cli");
        if prefer_desktop {
            usize::from(is_cli)
        } else {
            usize::from(!is_cli)
        }
    });
    for brain in dirs {
        let path = brain
            .join(child_id)
            .join(".system_generated/logs/transcript.jsonl");
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn parse_rfc3339_ms(raw: Option<&str>) -> Option<i64> {
    let s = raw?.trim();
    // 形如 2027-01-01T06:20:33Z 或带小数秒
    let bytes = s.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    // Howard Hinnant civil-from-days 逆算法
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj.rem_euclid(400);
    let m_adj = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * m_adj + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hh * 3600 + mm * 60 + ss;
    Some(secs * 1000)
}

fn format_tool_label(name: &str, args: &Value) -> (String, String, Option<String>) {
    let cmd = args["CommandLine"]
        .as_str()
        .and_then(|s| serde_json::from_str::<String>(s).ok().or_else(|| Some(s.to_owned())));
    let summary = args["toolSummary"]
        .as_str()
        .and_then(|s| serde_json::from_str::<String>(s).ok().or_else(|| Some(s.to_owned())));
    let path = args["Path"]
        .as_str()
        .or_else(|| args["AbsolutePath"].as_str())
        .or_else(|| args["SearchPath"].as_str())
        .and_then(|s| serde_json::from_str::<String>(s).ok().or_else(|| Some(s.to_owned())));

    let kind = if name == "run_command" {
        "commandExecution"
    } else if name.contains("read") || name.contains("view") || name.contains("list") {
        "read"
    } else if name.contains("search") || name.contains("find") || name.contains("grep") {
        "search"
    } else if name.contains("edit") || name.contains("write") {
        "edit"
    } else {
        "tool"
    };
    let label = summary
        .or(path)
        .unwrap_or_else(|| name.to_owned());
    (kind.to_owned(), label, cmd)
}

fn strip_generic_header(raw: &str) -> &str {
    let trimmed = raw
        .strip_prefix("Created At: ")
        .and_then(|s| s.split_once('\n'))
        .map(|(_, rest)| rest)
        .unwrap_or(raw);
    trimmed
        .strip_prefix("Completed At: ")
        .and_then(|s| s.split_once('\n'))
        .map(|(_, rest)| rest.trim())
        .unwrap_or_else(|| trimmed.trim())
}

/// 将本地 Antigravity 子会话 `transcript.jsonl` 解析为统一 `Turn[]` 视图。
pub(crate) fn parse_child_transcript_str(
    raw: &str,
    parent_busy: bool,
) -> AgyChildTranscriptView {
    let mut turns: Vec<Value> = Vec::new();
    let mut pending_tool_block_indices: std::collections::VecDeque<(usize, usize)> =
        std::collections::VecDeque::new();
    let mut model: Option<String> = None;
    let mut has_incomplete_step = false;
    let mut last_step_type = String::new();

    let ensure_turn = |turns: &mut Vec<Value>, started: Option<i64>| -> usize {
        if turns.is_empty() {
            turns.push(json!({
                "turnId": "agy-sub-1",
                "question": "",
                "reply": "",
                "notice": "",
                "blocks": [],
                "started": started,
            }));
        }
        turns.len() - 1
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(step) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let step_type = step["type"].as_str().unwrap_or_default();
        let status = step["status"].as_str().unwrap_or("DONE");
        let step_idx = step["step_index"].as_u64().unwrap_or(0);
        let ts = parse_rfc3339_ms(step["created_at"].as_str());
        if status != "DONE" {
            has_incomplete_step = true;
        }
        last_step_type = step_type.to_owned();

        match step_type {
            "USER_INPUT" | "SYSTEM_MESSAGE" => {
                let text = step["content"].as_str().unwrap_or_default().trim();
                let should_new_turn =
                    turns.is_empty() || step_type == "USER_INPUT" || step["source"] == "USER_EXPLICIT";
                if should_new_turn {
                    turns.push(json!({
                        "turnId": format!("agy-sub-{}", turns.len() + 1),
                        "question": text,
                        "reply": "",
                        "notice": "",
                        "blocks": [],
                        "started": ts,
                    }));
                } else if !text.is_empty() {
                    let t = turns.last_mut().unwrap();
                    if t["question"].as_str().unwrap_or_default().is_empty() {
                        t["question"] = json!(text);
                    }
                }
            }
            "PLANNER_RESPONSE" => {
                let t_idx = ensure_turn(&mut turns, ts);
                if let Some(m) = step["model"].as_str().filter(|s| !s.is_empty()) {
                    model = Some(m.to_owned());
                }
                let turn = &mut turns[t_idx];
                if let Some(thinking) = step["thinking"].as_str().filter(|s| !s.trim().is_empty()) {
                    turn["blocks"].as_array_mut().unwrap().push(json!({
                        "id": format!("think-{step_idx}"),
                        "kind": "reasoning",
                        "status": if status == "DONE" { "completed" } else { "in_progress" },
                        "detail": thinking.chars().take(64_000).collect::<String>(),
                    }));
                }
                if let Some(calls) = step["tool_calls"].as_array() {
                    for (j, tc) in calls.iter().enumerate() {
                        let name = tc["name"].as_str().unwrap_or("tool");
                        let (kind, label, cmd) = format_tool_label(name, &tc["args"]);
                        let mut act = json!({
                            "id": format!("tc-{step_idx}-{j}"),
                            "kind": kind,
                            "toolName": name,
                            "label": label,
                            "status": if status == "DONE" { "in_progress" } else { "in_progress" },
                            "start": ts,
                        });
                        if let Some(c) = cmd {
                            act["command"] = json!(c);
                        }
                        let blocks = turn["blocks"].as_array_mut().unwrap();
                        let b_idx = blocks.len();
                        blocks.push(act);
                        pending_tool_block_indices.push_back((t_idx, b_idx));
                    }
                }
                if let Some(content) = step["content"].as_str().filter(|s| !s.trim().is_empty()) {
                    turn["blocks"].as_array_mut().unwrap().push(json!(content));
                    let prev = turn["reply"].as_str().unwrap_or_default();
                    turn["reply"] = if prev.is_empty() {
                        json!(content)
                    } else {
                        json!(format!("{prev}\n\n{content}"))
                    };
                }
                if ts.is_some() {
                    turn["ended"] = json!(ts);
                }
            }
            "GENERIC" => {
                if let Some((t_idx, b_idx)) = pending_tool_block_indices.pop_front() {
                    if let Some(block) = turns
                        .get_mut(t_idx)
                        .and_then(|t| t["blocks"].as_array_mut())
                        .and_then(|arr| arr.get_mut(b_idx))
                    {
                        let exit_code = step["exit_code"].as_i64();
                        let failed = exit_code.is_some_and(|c| c != 0) || status == "ERROR";
                        block["status"] = json!(if failed { "failed" } else { "completed" });
                        if let Some(code) = exit_code {
                            block["exit"] = json!(code);
                        }
                        if let Some(raw_out) = step["content"].as_str() {
                            let body = strip_generic_header(raw_out);
                            if !body.is_empty() {
                                block["detail"] = json!(body.chars().take(64_000).collect::<String>());
                            }
                        }
                    }
                    if let Some(t) = turns.get_mut(t_idx) {
                        if ts.is_some() {
                            t["ended"] = json!(ts);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let live = has_incomplete_step
        || (parent_busy
            && (!pending_tool_block_indices.is_empty()
                || last_step_type != "PLANNER_RESPONSE"
                || turns
                    .last()
                    .and_then(|t| t["reply"].as_str())
                    .is_none_or(|r| r.trim().is_empty())));

    if !live {
        for turn in &mut turns {
            turn["outcome"] = json!("completed");
            for b in turn["blocks"].as_array_mut().into_iter().flatten() {
                if b["status"].as_str() == Some("in_progress") {
                    b["status"] = json!("completed");
                }
            }
        }
    }

    AgyChildTranscriptView {
        turns,
        live,
        status: if live { "running".into() } else { "completed".into() },
        model,
    }
}

pub(crate) fn load_child_transcript_file(
    path: &std::path::Path,
    parent_busy: bool,
) -> super::Result<AgyChildTranscriptView> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("读取子会话日志失败: {e}"))?;
    Ok(parse_child_transcript_str(&raw, parent_busy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(text: &str) -> Value {
        json!({"type":"GENERIC","source":"MODEL","status":"DONE",
        "content":format!("Created At: t\nCompleted At: t\n{text}")})
    }

    fn plan(name: &str, args: Value) -> Value {
        json!({"type":"PLANNER_RESPONSE","tool_calls":[{"name":name,"args":args}]})
    }

    fn created() -> Evidence {
        let mut ev = Evidence::default();
        ev.push(&json!({"type":"USER_INPUT"}));
        ev.push(&plan(
            "invoke_subagent",
            json!({"Role":"\"review\"","Prompt":"\"check\""}),
        ));
        ev.push(&result(
            "Created the following subagent:\n{\"conversationId\":\"child\"}\nMore text",
        ));
        ev
    }

    #[test]
    fn kill_requires_receipt_and_replay_preserves_other_tasks() {
        let mut ev = created();
        let key = ("review".into(), "check".into());
        ev.push(&plan(
            "manage_subagents",
            json!({"Action":"\"kill\"","ConversationIds":"[\"child\"]"}),
        ));
        ev.push(&result("Failed to kill"));
        assert!(!ev.ended(0, &key));
        ev.push(&plan(
            "manage_subagents",
            json!({"Action":"kill","ConversationIds":"[\"child\"]"}),
        ));
        ev.push(&result(
            "Successfully killed 1 subagent(s) and their descendants.\nKilled roles: review",
        ));
        let mut loaded = json!({"turns":[{"blocks":[
            {"kind":"subAgent","status":"dispatched","subAgent":{"role":"review"},"detail":"check"},
            {"kind":"subAgent","status":"dispatched","subAgent":{"role":"review"},"detail":"other"}
        ]}]});
        ev.replay(&mut loaded);
        let blocks = &loaded["turns"][0]["blocks"];
        assert_eq!(blocks[0]["status"], "stopped");
        assert_eq!(blocks[0]["subAgent"]["state"], "stopped");
        assert_eq!(blocks[1]["status"], "dispatched");
    }

    #[test]
    fn only_complete_management_snapshots_confirm_exit() {
        let mut ev = created();
        let key = ("review".into(), "check".into());
        let list = plan("manage_subagents", json!({"Action":"list"}));
        let empty = result("You have 0 active subagent(s):\n[]");
        ev.push(&empty);
        ev.push(&list);
        ev.push(&result("You have 1 active subagent(s):\n[]"));
        ev.push(&result(
            "You have 1 active subagent(s):\n[{\"conversationId\":\"child\"}]",
        ));
        assert!(!ev.ended(0, &key));
        ev.push(&list);
        ev.push(&empty);
        assert!(ev.ended(0, &key));
        ev.push(&plan(
            "invoke_subagent",
            json!({"Role":"review","Prompt":"check"}),
        ));
        assert!(!ev.ended(0, &key));
    }

    #[test]
    fn replay_injects_correlated_child_conversation_id_into_subagent_block() {
        let ev = created();
        let mut loaded = json!({"turns":[{"blocks":[
            {"kind":"subAgent","status":"completed","subAgent":{"role":"review"},"detail":"check"}
        ]}]});
        ev.replay(&mut loaded);
        assert_eq!(
            loaded["turns"][0]["blocks"][0]["subAgent"]["threadId"],
            "child"
        );
    }

    #[test]
    fn parses_child_transcript_steps_for_live_and_completed_states() {
        let sample = [
            json!({"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","status":"DONE","created_at":"2027-01-01T06:20:33Z","content":"Inspect codebase"}),
            json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2027-01-01T06:20:34Z","model":"gemini-4-hydrogen-tiered-high","thinking":"Need to run rg","tool_calls":[{"name":"run_command","args":{"CommandLine":"\"rg foo\"","toolSummary":"\"Search foo\""}}]}),
            json!({"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","exit_code":0,"created_at":"2027-01-01T06:20:35Z","content":"Created At: t\nCompleted At: t\nsrc/a.rs:1:foo"}),
            json!({"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2027-01-01T06:20:36Z","model":"gemini-4-hydrogen-tiered-high","content":"Found foo in src/a.rs"}),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");

        let done = parse_child_transcript_str(&sample, false);
        assert!(!done.live);
        assert_eq!(done.status, "completed");
        assert_eq!(done.model.as_deref(), Some("gemini-4-hydrogen-tiered-high"));
        assert_eq!(done.turns.len(), 1);
        assert_eq!(done.turns[0]["question"], "Inspect codebase");
        assert_eq!(done.turns[0]["reply"], "Found foo in src/a.rs");
        let blocks = done.turns[0]["blocks"].as_array().unwrap();
        assert_eq!(blocks[0]["kind"], "reasoning");
        assert_eq!(blocks[1]["kind"], "commandExecution");
        assert_eq!(blocks[1]["status"], "completed");
        assert_eq!(blocks[1]["detail"], "src/a.rs:1:foo");

        // 仍在运行且工具输出未齐时保持 live=true
        let partial = [
            json!({"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","status":"DONE","content":"Inspect"}),
            json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"read_file","args":{"Path":"\"a.rs\""}}]}),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let live = parse_child_transcript_str(&partial, true);
        assert!(live.live);
        assert_eq!(live.status, "running");
    }
}
