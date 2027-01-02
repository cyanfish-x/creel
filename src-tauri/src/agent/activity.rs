use super::diff;
use serde_json::{json, Value};
use std::collections::HashMap;

pub(super) fn extend_unique_memory_entries(target: &mut Vec<Value>, incoming: Vec<Value>) {
    for entry in incoming {
        if !target.iter().any(|existing| {
            existing["location"] == entry["location"] && existing["note"] == entry["note"]
        }) {
            target.push(entry);
        }
    }
}

pub(super) fn memory_entries(item: &Value) -> Vec<Value> {
    let mut entries = Vec::new();
    let parsed = item["memoryCitation"]["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let path = entry["path"].as_str()?.trim();
            if path.is_empty() {
                return None;
            }
            let start = entry["lineStart"].as_u64()?;
            let end = entry["lineEnd"].as_u64()?;
            Some(json!({
                "location": format!("{path}:{start}-{end}"),
                "note": entry["note"].as_str().unwrap_or_default()
            }))
        })
        .collect();
    extend_unique_memory_entries(&mut entries, parsed);
    entries
}

/// 折叠空白并按 Unicode 字符数截断为单行摘要。
pub(super) fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let single = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let short: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

fn short_agent_path(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

fn format_agents_states(states: &Value) -> String {
    let Some(map) = states.as_object() else {
        return String::new();
    };
    if map.is_empty() {
        return String::new();
    }
    map.iter()
        .map(|(k, v)| {
            let st = v["status"].as_str().unwrap_or("");
            let msg = v["message"].as_str().unwrap_or("");
            if msg.is_empty() {
                format!("{k}: {st}")
            } else {
                format!("{k}: {st} — {}", truncate_single_line(msg, 120))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 将 Codex 同一 stdio 管道内已知子线程的通知流分流为对应子 Agent 卡片更新，
/// 避免子线程的 `turn/completed` 提前结束主轮次或混入主回复正文。
pub(super) fn subagent_stream_event(
    msg: &Value,
    thread_id: &str,
    path: &str,
    last_msgs: &mut HashMap<String, String>,
) -> Option<Value> {
    let method = msg["method"].as_str()?;
    let p = &msg["params"];
    let label = short_agent_path(path);
    match method {
        "turn/started" => {
            last_msgs.remove(thread_id);
            Some(json!({
                "activity": {
                    "id": format!("sub:{thread_id}"),
                    "kind": "subAgent",
                    "label": label,
                    "status": "in_progress",
                    "subAgent": {
                        "threadId": thread_id,
                        "path": path,
                        "state": "running",
                    }
                }
            }))
        }
        "item/started" | "item/completed" => {
            let item = &p["item"];
            let kind = item["type"].as_str()?;
            let done = method == "item/completed";
            match kind {
                "agentMessage" if done => {
                    let text = item["text"].as_str()?.trim();
                    if text.is_empty() {
                        return None;
                    }
                    let summary = truncate_single_line(text, 240);
                    last_msgs.insert(thread_id.to_owned(), summary.clone());
                    Some(json!({
                        "activity": {
                            "id": format!("sub:{thread_id}"),
                            "kind": "subAgent",
                            "label": label,
                            "status": "in_progress",
                            "subAgent": {
                                "threadId": thread_id,
                                "path": path,
                                "state": "running",
                                "lastMessage": summary,
                            }
                        }
                    }))
                }
                "imageGeneration" => {
                    if method == "item/completed" {
                        if let Some(saved_path) = item["savedPath"].as_str().filter(|s| !s.is_empty()) {
                            crate::fs::allow_external_file(saved_path);
                        }
                    }
                    None
                }
                "commandExecution" | "fileChange" | "webSearch" | "mcpToolCall"
                | "dynamicToolCall" => {
                    let brief = match kind {
                        "commandExecution" => item["command"]
                            .as_str()
                            .map(|c| truncate_single_line(c, 80))
                            .unwrap_or_else(|| "Command".into()),
                        "fileChange" => "File changes".into(),
                        "webSearch" => item["query"]
                            .as_str()
                            .map(|q| truncate_single_line(q, 80))
                            .unwrap_or_else(|| "Web search".into()),
                        _ => item["tool"].as_str().unwrap_or(kind).to_owned(),
                    };
                    Some(json!({
                        "activity": {
                            "id": format!("sub:{thread_id}"),
                            "kind": "subAgent",
                            "label": label,
                            "status": "in_progress",
                            "subAgent": {
                                "threadId": thread_id,
                                "path": path,
                                "state": "running",
                                "lastActivity": brief,
                            }
                        }
                    }))
                }
                _ => None,
            }
        }
        "turn/completed" => {
            let status = p["turn"]["status"].as_str().unwrap_or("completed");
            let (act_status, state) = match status {
                "interrupted" => ("stopped", "interrupted"),
                "failed" => ("failed", "errored"),
                _ => ("completed", "completed"),
            };
            let mut sub = json!({
                "threadId": thread_id,
                "path": path,
                "state": state,
            });
            if let Some(m) = last_msgs.get(thread_id) {
                sub["lastMessage"] = json!(m);
            }
            Some(json!({
                "activity": {
                    "id": format!("sub:{thread_id}"),
                    "kind": "subAgent",
                    "label": label,
                    "status": act_status,
                    "subAgent": sub,
                }
            }))
        }
        _ => None,
    }
}

fn join_non_empty_strings(v: &Value) -> String {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
}

fn reasoning_text(item: &Value) -> String {
    let summary = join_non_empty_strings(&item["summary"]);
    if !summary.is_empty() {
        return summary;
    }
    let content = join_non_empty_strings(&item["content"]);
    if !content.is_empty() {
        return content;
    }
    item["text"].as_str().unwrap_or_default().to_owned()
}

fn parse_codex_item(method: &str, item: &Value) -> Option<Value> {
    let start = method == "item/started";
    let kind = item["type"].as_str()?;
    let status = item["status"]
        .as_str()
        .unwrap_or(if start { "in_progress" } else { "completed" });
    let norm_status = if status == "inProgress" {
        "in_progress"
    } else {
        status
    };

    let mut files: Vec<Value> = Vec::new();
    let mut extra_sub_agent: Option<Value> = None;
    let mut tool_name: Option<String> = None;
    let mut background = false;
    let duration = item["durationMs"].clone();

    let (id_val, label, detail, out_status) = match kind {
        "agentMessage" if start => return Some(json!({"boundary": true})),
        "agentMessage" => {
            let mut snapshot = json!({"messageId": item["id"], "snapshot": item["text"].as_str()?});
            let entries = memory_entries(item);
            if !entries.is_empty() {
                snapshot["memoryReferences"] = json!(entries);
            }
            return Some(snapshot);
        }
        "reasoning" => {
            let id = item["id"].as_str().filter(|s| !s.is_empty());
            let Some(id) = id else {
                return Some(json!({"phase": if start { "thinking" } else { "generating" }}));
            };
            let text = reasoning_text(item);
            let mut a = json!({
                "id": id,
                "kind": "reasoning",
                "status": if start { "in_progress" } else { "completed" },
            });
            if !text.is_empty() {
                a["detail"] = json!(text);
            }
            if !duration.is_null() {
                a["duration"] = duration;
            }
            return Some(json!({"activity": a}));
        }
        "commandExecution" => {
            // Codex 0.179.0 实测即使是 7ms 前台短命令也会带 source: "unifiedExecStartup" 和 processId；
            // 仅将持续交互/轮询既有 PTY 会话的 unifiedExecInteraction 标记为后台命令。
            if item["source"].as_str() == Some("unifiedExecInteraction") {
                background = true;
            }
            (
                item["id"].clone(),
                "Command".to_owned(),
                item["aggregatedOutput"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                norm_status,
            )
        }
        "fileChange" => {
            files = diff::extract_codex_file_changes(&item["changes"]);
            let err_detail = if files.is_empty() || matches!(norm_status, "failed" | "declined") {
                item["error"]
                    .as_str()
                    .map(diff::truncate_detail)
                    .or_else(|| {
                        if files.is_empty() && !item["changes"].is_null() {
                            Some(diff::truncate_detail(&item["changes"].to_string()))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            (
                item["id"].clone(),
                "File changes".to_owned(),
                err_detail,
                norm_status,
            )
        }
        "webSearch" => (
            item["id"].clone(),
            "Web search".to_owned(),
            item["query"].as_str().unwrap_or_default().to_owned(),
            norm_status,
        ),
        "subAgentActivity" => {
            let tid = item["agentThreadId"].as_str().unwrap_or_default();
            let path = item["agentPath"].as_str().unwrap_or_default();
            let act_kind = item["kind"].as_str().unwrap_or_default();
            let (st, state) = match act_kind {
                "started" => ("in_progress", "running"),
                "completed" => ("completed", "completed"),
                "interrupted" => ("stopped", "interrupted"),
                "errored" | "failed" => ("failed", "errored"),
                "shutdown" => ("completed", "shutdown"),
                _ => (norm_status, act_kind),
            };
            let mut sub = json!({
                "threadId": tid,
                "path": path,
                "state": state,
            });
            if let Some(m) = item["model"].as_str().filter(|s| !s.is_empty()) {
                sub["model"] = json!(m);
            }
            if let Some(e) = item["reasoningEffort"].as_str().filter(|s| !s.is_empty()) {
                sub["effort"] = json!(e);
            }
            extra_sub_agent = Some(sub);
            let id = if !tid.is_empty() {
                json!(format!("sub:{tid}"))
            } else {
                item["id"].clone()
            };
            let lbl = if !path.is_empty() {
                short_agent_path(path).to_owned()
            } else {
                "Sub-agent".to_owned()
            };
            (id, lbl, String::new(), st)
        }
        "sleep" => {
            background = true;
            (item["id"].clone(), "Sleep".to_owned(), String::new(), norm_status)
        }
        "collabAgentToolCall" => {
            let tool = item["tool"].as_str().unwrap_or_default();
            tool_name = if tool.is_empty() {
                None
            } else {
                Some(tool.to_owned())
            };
            if tool == "wait" {
                background = true;
            }
            let mut parts = Vec::new();
            if let Some(prompt) = item["prompt"].as_str().filter(|s| !s.is_empty()) {
                parts.push(prompt.to_owned());
            }
            let states = format_agents_states(&item["agentsStates"]);
            if !states.is_empty() {
                parts.push(states);
            }
            if item["model"].is_string() || item["reasoningEffort"].is_string() {
                let mut sub = json!({});
                if let Some(m) = item["model"].as_str().filter(|s| !s.is_empty()) {
                    sub["model"] = json!(m);
                }
                if let Some(e) = item["reasoningEffort"].as_str().filter(|s| !s.is_empty()) {
                    sub["effort"] = json!(e);
                }
                extra_sub_agent = Some(sub);
            }
            (item["id"].clone(), tool.to_owned(), parts.join("\n"), norm_status)
        }
        "imageGeneration" => {
            let saved_path = item["savedPath"].as_str().filter(|s| !s.is_empty());
            if !start {
                if let Some(p) = saved_path {
                    crate::fs::allow_external_file(p);
                }
            }
            let computed_duration = if duration.is_null() {
                match (
                    item["startedAtMs"].as_i64(),
                    item["completedAtMs"].as_i64(),
                ) {
                    (Some(s_ms), Some(e_ms)) if e_ms >= s_ms => json!(e_ms - s_ms),
                    _ => duration,
                }
            } else {
                duration
            };
            let err_detail = if norm_status == "failed" {
                item["failure"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| (!item["failure"].is_null()).then(|| item["failure"].to_string()))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            // 不透传 item["result"] 的 base64 大图，仅记录耗时与 savedPath 供前端按需读取。
            let mut a = json!({
                "id": item["id"],
                "kind": "imageGeneration",
                "label": "Image generation",
                "detail": err_detail,
                "duration": computed_duration,
                "status": norm_status,
            });
            if let Some(p) = saved_path {
                a["imagePath"] = json!(p);
            }
            return Some(json!({"activity": a}));
        }
        "mcpToolCall" | "dynamicToolCall" => {
            let tool = item["tool"].as_str().unwrap_or("");
            if !tool.is_empty() {
                tool_name = Some(tool.to_owned());
            }
            let d = ["arguments", "result", "error", "contentItems"]
                .iter()
                .filter_map(|k| item.get(*k).filter(|v| !v.is_null()).map(Value::to_string))
                .collect::<Vec<_>>()
                .join("\n");
            (item["id"].clone(), tool.to_owned(), d, norm_status)
        }
        _ => return None,
    };

    let mut a = json!({
        "id": id_val,
        "kind": if kind == "subAgentActivity" { "subAgent" } else { kind },
        "label": label,
        "detail": detail,
        "command": item["command"],
        "exit": item["exitCode"],
        "duration": duration,
        "status": out_status
    });
    if let Some(pid) = item["processId"].as_str().filter(|s| !s.is_empty()) {
        a["processId"] = json!(pid);
    }
    if background {
        a["background"] = json!(true);
    }
    if let Some(tn) = tool_name {
        a["toolName"] = json!(tn);
    }
    if let Some(sub) = extra_sub_agent {
        a["subAgent"] = sub;
    }
    if !files.is_empty() {
        a["files"] = json!(files);
    }
    Some(json!({"activity": a}))
}

fn format_ask_questions(input: &Value) -> Option<String> {
    let questions = input["questions"].as_array()?;
    let mut blocks = Vec::new();
    for (idx, q) in questions.iter().enumerate() {
        let Some(text) = q["question"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut lines = vec![format!("{}. {text}", idx + 1)];
        for opt in q["options"].as_array().into_iter().flatten() {
            if let Some(opt_text) = opt.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(format!("  - {opt_text}"));
            }
        }
        blocks.push(lines.join("\n"));
    }
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

fn parse_acp_tool_call(u: &Value) -> Value {
    let files = diff::extract_acp_files(u);
    let kind_str = u["kind"].as_str().unwrap_or_default();
    let status_str = u["status"].as_str().unwrap_or_default();
    let tool_name = u["name"].as_str().unwrap_or_default();
    let is_initial = u["sessionUpdate"] == "tool_call";
    let input = if u["rawInput"].is_null()
        || u["rawInput"].as_object().is_some_and(|m| m.is_empty())
    {
        &u["args"]
    } else {
        &u["rawInput"]
    };
    let is_subagent = tool_name == "invoke_subagent";
    let is_command = tool_name == "run_command" || kind_str == "execute";
    let is_file_op = !is_subagent
        && !is_command
        && (matches!(kind_str, "read" | "edit" | "delete" | "move") || !files.is_empty());

    let detail = if is_subagent {
        input["Prompt"]
            .as_str()
            .or_else(|| input["prompt"].as_str())
            .unwrap_or_default()
            .to_owned()
    } else if is_file_op {
        if matches!(status_str, "failed" | "declined") {
            let err_text = u["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["content"]["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !err_text.is_empty() {
                diff::truncate_detail(&err_text)
            } else if !u["rawOutput"].is_null() {
                diff::truncate_detail(&u["rawOutput"].to_string())
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        let raw = u["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["content"]["text"].as_str().or(c["newText"].as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        let output = if raw.is_empty() && !u["rawOutput"].is_null() {
            u["rawOutput"].to_string()
        } else {
            raw
        };
        if tool_name == "ask_question" {
            match (format_ask_questions(input), output.is_empty()) {
                (Some(questions), true) => questions,
                (Some(questions), false) => format!("{questions}\n\n{output}"),
                (None, _) => output,
            }
        } else {
            output
        }
    };

    let effective_kind = if is_subagent {
        json!("subAgent")
    } else if is_command && kind_str.is_empty() {
        json!("execute")
    } else {
        u["kind"].clone()
    };

    let effective_status = if is_subagent {
        match status_str {
            "completed" => json!("dispatched"),
            "" if is_initial => json!("pending"),
            "" => Value::Null,
            other => json!(other),
        }
    } else if is_initial && u["status"].is_null() {
        json!("pending")
    } else {
        u["status"].clone()
    };

    // 增量 tool_call_update 缺 rawInput 时不覆盖首帧已确定的子 Agent 角色标题。
    let label = if is_subagent {
        input["Role"]
            .as_str()
            .or_else(|| input["TypeName"].as_str())
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .unwrap_or_else(|| {
                if is_initial {
                    u["title"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| json!(s))
                        .unwrap_or_else(|| json!("Sub-agent"))
                } else {
                    Value::Null
                }
            })
    } else if is_command {
        input["toolSummary"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .unwrap_or_else(|| u["title"].clone())
    } else {
        u["title"].clone()
    };

    let mut a = json!({
        "id": u["toolCallId"],
        "kind": effective_kind,
        "label": label,
        "status": effective_status,
        "detail": detail,
    });
    if !tool_name.is_empty() {
        a["toolName"] = json!(tool_name);
    }
    if is_subagent {
        let mut sub = json!({});
        if let Some(role) = input["Role"].as_str().filter(|s| !s.is_empty()) {
            sub["role"] = json!(role);
        }
        if let Some(tn) = input["TypeName"].as_str().filter(|s| !s.is_empty()) {
            sub["typeName"] = json!(tn);
        }
        if let Some(m) = input["Model"].as_str().filter(|s| !s.is_empty()) {
            sub["model"] = json!(m);
        }
        if let Some(st) = effective_status.as_str() {
            sub["state"] = json!(st);
        }
        a["subAgent"] = sub;
    }
    if is_command {
        if let Some(cmd) = input["CommandLine"]
            .as_str()
            .or_else(|| input["command"].as_str())
            .filter(|s| !s.is_empty())
        {
            a["command"] = json!(cmd);
        }
        if let Some(exit_code) = u["rawOutput"]["exit_code"]
            .as_i64()
            .or_else(|| u["rawOutput"]["exitCode"].as_i64())
        {
            a["exit"] = json!(exit_code);
        }
        let is_bg = input["IsDaemon"].as_bool() == Some(true)
            || input["run_in_background"].as_bool() == Some(true)
            || input["background"].as_bool() == Some(true);
        if is_bg {
            a["background"] = json!(true);
        }
    }
    if !files.is_empty() {
        a["files"] = json!(files);
    }
    json!({"activity": a})
}

fn normalize_step_status(raw: &str) -> &'static str {
    match raw {
        "inProgress" | "in_progress" | "running" => "in_progress",
        "completed" | "done" => "completed",
        "failed" | "error" | "errored" => "failed",
        "skipped" | "cancelled" => "skipped",
        "stopped" | "interrupted" => "stopped",
        _ => "pending",
    }
}

fn parse_codex_turn_plan(params: &Value) -> Option<Value> {
    let raw_steps = params["plan"].as_array()?;
    let steps: Vec<Value> = raw_steps
        .iter()
        .filter_map(|item| {
            let title = item["step"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let status = normalize_step_status(item["status"].as_str().unwrap_or("pending"));
            Some(json!({ "title": title, "status": status }))
        })
        .collect();
    let mut plan = json!({ "steps": steps });
    if let Some(exp) = params["explanation"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        plan["explanation"] = json!(exp);
    }
    Some(json!({ "plan": plan }))
}

fn parse_acp_update_steps(u: &Value) -> Option<Value> {
    let input = if u["rawInput"].is_null()
        || u["rawInput"].as_object().is_some_and(|m| m.is_empty())
    {
        &u["args"]
    } else {
        &u["rawInput"]
    };
    let raw_steps = input["steps"].as_array()?;
    let steps: Vec<Value> = raw_steps
        .iter()
        .filter_map(|item| {
            let title = item["title"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let status = normalize_step_status(item["status"].as_str().unwrap_or("pending"));
            Some(json!({ "title": title, "status": status }))
        })
        .collect();
    Some(json!({ "plan": { "steps": steps } }))
}

pub(super) fn parse_activity(msg: &Value) -> Option<Value> {
    let p = &msg["params"];
    let u = &p["update"];
    let method = msg["method"].as_str()?;
    match method {
        "error" => Some(json!({
            "phase": if p["willRetry"] == true { "retrying" } else { "error" },
            "notice": p["error"]["message"]
        })),
        "turn/plan/updated" => parse_codex_turn_plan(p),
        "item/reasoning/summaryPartAdded" => {
            if p["summaryIndex"].as_i64().unwrap_or(0) > 0 {
                if let Some(id) = p["itemId"].as_str().filter(|s| !s.is_empty()) {
                    return Some(json!({
                        "activity": {
                            "id": id,
                            "kind": "reasoning",
                            "status": "in_progress",
                            "append": "\n\n"
                        }
                    }));
                }
            }
            Some(json!({"phase": "thinking"}))
        }
        "item/reasoning/summaryTextDelta" => {
            if let (Some(id), Some(delta)) = (
                p["itemId"].as_str().filter(|s| !s.is_empty()),
                p["delta"].as_str().filter(|s| !s.is_empty()),
            ) {
                Some(json!({
                    "activity": {
                        "id": id,
                        "kind": "reasoning",
                        "status": "in_progress",
                        "append": delta
                    }
                }))
            } else {
                Some(json!({"phase": "thinking"}))
            }
        }
        "item/reasoning/textDelta" => {
            // 避免与 summaryTextDelta 混拼进同一 detail；仅维持 thinking 状态，完成帧按 summary 优先 / content 兜底覆盖。
            Some(json!({"phase": "thinking"}))
        }
        "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
            Some(json!({"activity": {"id": p["itemId"], "append": p["delta"]}}))
        }
        "item/mcpToolCall/progress" => Some(json!({
            "activity": {"id": p["itemId"], "append": format!("{}\n", p["message"].as_str()?)}
        })),
        "item/started" | "item/completed" => parse_codex_item(method, &p["item"]),
        "session/update" if u["sessionUpdate"] == "agent_thought_chunk" => {
            Some(json!({"phase": "thinking"}))
        }
        "session/update"
            if matches!(
                u["sessionUpdate"].as_str(),
                Some("tool_call" | "tool_call_update")
            ) =>
        {
            if u["name"].as_str() == Some("update_steps") {
                parse_acp_update_steps(u)
            } else {
                Some(parse_acp_tool_call(u))
            }
        }
        _ => None,
    }
}
