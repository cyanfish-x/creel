use serde_json::{json, Value};

fn tool(id: &Value, name: &Value, state: &Value, meta: &Value) -> Value {
    let status = match state["status"].as_str() {
        Some("completed" | "success" | "succeeded") => "completed",
        Some("error" | "failed") => "failed",
        Some("cancelled" | "stopped") => "stopped",
        _ => "in_progress",
    };
    let detail = state["error"]
        .as_str()
        .or_else(|| state["output"].as_str())
        .unwrap_or_default();
    let duration = state["completedAt"]
        .as_i64()
        .zip(state["startedAt"].as_i64())
        .map(|(b, a)| b.saturating_sub(a));
    let input = &state["input"];
    // completed 只确认启动调用返回，后台任务的终态由 session.updated 提供。
    let agent = name == "Agent"
        && (meta["background"] == true || detail.starts_with("Async agent launched successfully."));
    let bash = name == "Bash"
        && (input["run_in_background"] == true
            || detail.starts_with("Command running in background with ID:"));
    if agent || bash {
        let mut a = json!({"id":id,"kind":if agent {"subAgent"} else {"commandExecution"},
            "toolName":name,"background":true,"start":state["startedAt"],"label":input["description"],
            "status":if status=="completed" {"in_progress"} else {status}});
        if agent {
            a["subAgent"] = json!({"threadId":meta["childSessionId"],"role":input["description"],"typeName":input["subagent_type"]});
        } else {
            a["command"] = input["command"].clone();
        }
        if !detail.is_empty() {
            a["detail"] = json!(detail.chars().take(64000).collect::<String>());
        }
        return a;
    }
    json!({"id":id,"kind":"tool","toolName":name,"label":state["title"].as_str().or_else(||name.as_str()),
 "command":state["input"]["command"],"status":status,"detail":detail.chars().take(64000).collect::<String>(),
 "start":state["startedAt"],"duration":duration})
}
fn part(p: &Value) -> Option<Value> {
    match p["type"].as_str()? {
        "text" if p["synthetic"] != true => {
            Some(json!(p["text"].as_str().filter(|s| !s.is_empty())?))
        }
        "reasoning" => Some(
            json!({"id":p["partId"],"kind":"reasoning","status":"completed","detail":p["text"].as_str()?}),
        ),
        "tool" => Some(tool(&p["callId"], &p["tool"], &p["state"], &p["metadata"])),
        "file" | "attachment" => Some(
            json!({"kind":"file","label":p["filename"].as_str().or_else(||p["name"].as_str()).unwrap_or("Attachment")}),
        ),
        _ => None,
    }
}
fn message_blocks(info: &Value, parts: &[Value]) -> Vec<Value> {
    // ZCode 在 step-finish 后追加浏览器收尾记录。将其归入执行过程，
    // 保留工具详情，同时让 Reply 的折叠边界停在最终正文之前。
    let split = if info["role"] == "assistant" && info["finish"] == "stop" {
        parts
            .iter()
            .rposition(|p| {
                p["type"] != "tool" || p["state"]["input"]["source"] != "browser_turn_end"
            })
            .filter(|&i| parts[i]["type"] == "step-finish")
            .map_or(parts.len(), |i| i + 1)
    } else {
        parts.len()
    };
    let mut blocks: Vec<_> = parts[..split].iter().filter_map(part).collect();
    if split < parts.len() {
        let at = blocks
            .iter()
            .rposition(|b| !b.is_string())
            .map_or(0, |i| i + 1);
        blocks.splice(at..at, parts[split..].iter().filter_map(part));
    }
    blocks
}

pub(super) fn replay(messages: &[Value]) -> Value {
    let mut visible_user_ids = std::collections::HashSet::<String>::new();
    let mut turns = Vec::<Value>::new();
    let mut turn_parents = Vec::<Option<String>>::new();
    for m in messages {
        let info = &m["info"];
        let blocks = message_blocks(info, m["parts"].as_array().map_or(&[], Vec::as_slice));
        let text = blocks
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n\n");
        match info["role"].as_str() {
            Some("user") if text == "[Request interrupted by user]" => {
                if let Some(t) = turns.last_mut() {
                    t["outcome"] = json!("stopped")
                }
            }
            Some("user") if !blocks.is_empty() => {
                let files: Vec<_> = blocks.into_iter().filter(Value::is_object).collect();
                let msg_id = info["messageId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if let Some(ref id) = msg_id {
                    visible_user_ids.insert(id.clone());
                }
                turns.push(json!({"question":text,"reply":"","notice":"","started":info["time"]["created"],"blocks":files}));
                turn_parents.push(msg_id);
            }
            Some("assistant") => {
                // 自动汇总轮的 parentMessageId 指向非可见用户消息（或 synthetic 系统消息）且不同于上一轮父消息；
                // 仅在已有可见用户轮次之后才拆分为独立的 autoTurn，避免把分页缺失的前导消息误判为自动轮。
                let parent_id = info["parentMessageId"]
                    .as_str()
                    .filter(|s| !s.is_empty());
                let starts_auto_turn = match (parent_id, turn_parents.last()) {
                    (Some(pid), Some(Some(prev_pid)))
                        if pid != prev_pid.as_str() && !visible_user_ids.contains(pid) =>
                    {
                        true
                    }
                    _ => false,
                };
                if starts_auto_turn {
                    turns.push(json!({
                        "autoTurn": true,
                        "question": "",
                        "reply": "",
                        "notice": "",
                        "started": info["time"]["created"],
                        "blocks": []
                    }));
                    turn_parents.push(parent_id.map(str::to_owned));
                }
                if let Some(t) = turns.last_mut() {
                    if !text.is_empty() {
                        let s = t["reply"].as_str().unwrap_or_default();
                        t["reply"] = if s.is_empty() {
                            json!(text)
                        } else {
                            json!(format!("{s}\n\n{text}"))
                        };
                    }
                    t["blocks"].as_array_mut().unwrap().extend(blocks);
                    t["ended"] = info["time"]["completed"].clone();
                    let err = &info["error"];
                    if !err.is_null() {
                        let stopped = err["data"]["code"] == "model_request_cancelled";
                        t["outcome"] = json!(if stopped { "stopped" } else { "failed" });
                        t["notice"] = json!(err["data"]["message"]
                            .as_str()
                            .or_else(|| err["message"].as_str())
                            .unwrap_or("ZCode"));
                    } else if !info["time"]["completed"].is_null() {
                        t["outcome"] = json!("completed")
                    }
                }
            }
            _ => {}
        }
    }
    for t in &mut turns {
        if t["reply"] == "" && t["outcome"].is_null() {
            t["noticeCode"] = json!("missing_reply")
        }
    }
    json!({"turns":turns})
}

#[derive(Default)]
pub(super) struct Stream {
    thought: Option<String>,
    jobs: std::collections::HashMap<String, Value>,
}
impl Stream {
    pub fn job(&mut self, p: &Value) -> Option<Value> {
        let (id, name) = if p["background"] == true
            && p["agentId"].is_string()
            && p["childSessionId"].is_string()
        {
            (p["parentToolCallId"].as_str()?, "Agent")
        } else {
            let name = p["toolName"].as_str()?;
            if !matches!(name, "Agent" | "Bash") || !p["taskId"].is_string() {
                return None;
            }
            (p["toolCallId"].as_str()?, name)
        };
        let mut a = json!({"id":id,"toolName":name,"background":true,
            "kind":if name=="Agent" {"subAgent"} else {"commandExecution"},
            "command":p["command"],"label":p["description"],"start":p["startedAt"]});
        if name == "Agent" {
            a["subAgent"] = json!({"threadId":p["childSessionId"]});
        }
        if p["status"].is_null() && p["background"] == true && p["parentToolCallId"].is_string() {
            a["status"] = json!("in_progress");
        } else {
            settle(&mut a, p)?;
        }
        if self
            .jobs
            .get(id)
            .is_some_and(|v| v["status"] != "in_progress")
        {
            return None;
        }
        self.jobs.insert(id.into(), a.clone());
        Some(json!({"activity":a}))
    }
    // 迟到的启动记录和轮末快照不能覆盖已收到的任务终态。
    pub fn reconcile(&self, blocks: &mut [Value]) {
        for a in blocks {
            if let Some(job) = a["id"].as_str().and_then(|id| self.jobs.get(id)) {
                if a["toolName"] == job["toolName"] {
                    for (key, v) in job.as_object().unwrap() {
                        if !v.is_null() && (key != "subAgent" || a[key].is_null()) {
                            a[key] = v.clone();
                        }
                    }
                    a["duration"] = job["duration"].clone();
                }
            }
        }
    }
    pub fn close(&mut self) -> Option<Value> {
        self.thought
            .take()
            .map(|id| json!({"activity":{"kind":"reasoning","id":id,"status":"completed"}}))
    }

    pub fn reset_turn(&mut self) {
        self.thought = None;
    }
    pub fn update(&mut self, e: &Value) -> Vec<Value> {
        let mut out = vec![];
        let p = &e["payload"];
        let ty = e["type"].as_str().unwrap_or_default();
        let kind = p["kind"].as_str().unwrap_or_default();
        if ty == "model.streaming" && kind == "reasoning_delta" {
            let id = p["partId"]
                .as_str()
                .or_else(|| p["assistantMessageId"].as_str())
                .unwrap_or("thought");
            if self.thought.as_deref() != Some(id) {
                out.extend(self.close());
                self.thought = Some(id.into());
            }
            out.push(json!({"activity":{"kind":"reasoning","id":id,"append":p["delta"],"status":"in_progress"}}));
            return out;
        }
        if ty == "tool.updated"
            || ty == "model.streaming"
                && matches!(kind, "reasoning_end" | "text_delta" | "text_end")
        {
            out.extend(self.close())
        }
        match ty {
            "model.streaming" if kind == "text_delta" => {
                out.push(json!({"messageId":p["assistantMessageId"],"delta":p["delta"]}))
            }
            "tool.updated" if p["toolCallId"].is_string() => {
                if self.jobs.contains_key(p["toolCallId"].as_str().unwrap()) {
                    return out;
                }
                let state = if p["state"].is_object() {
                    &p["state"]
                } else {
                    p
                };
                out.push(
                    json!({"activity":tool(&p["toolCallId"],&p["toolName"],state,&p["metadata"])}),
                )
            }
            "part.upserted" => {
                if let Some(mut a) = part(&p["part"]).filter(Value::is_object) {
                    self.reconcile(std::slice::from_mut(&mut a));
                    out.push(json!({"activity":a}))
                }
            }
            _ => {}
        }
        out
    }
}
pub(super) fn final_blocks(messages: &[Value]) -> Option<Value> {
    let mut blocks = Vec::new();
    for m in messages {
        let parts = m["parts"].as_array()?;
        if m["info"]["role"] == "user" {
            if parts.iter().any(|v| v["synthetic"] != true) {
                return None;
            }
            continue;
        }
        if m["info"]["role"] == "assistant" {
            blocks.extend(message_blocks(&m["info"], parts))
        }
    }
    (!blocks.is_empty()).then(|| json!({"transcriptBlocks":blocks}))
}

fn settle(a: &mut Value, job: &Value) -> Option<()> {
    let status = match job["status"].as_str()? {
        "running" | "pending" => "in_progress",
        "completed" | "success" | "succeeded" => "completed",
        "error" | "failed" => "failed",
        "cancelled" | "canceled" | "stopped" => "stopped",
        "lost" | "unknown" => "unknown",
        _ => return None,
    };
    a["status"] = json!(status);
    if job["totalDurationMs"].is_u64() {
        a["duration"] = job["totalDurationMs"].clone();
    }
    if let (Some(start), Some(end)) = (
        job["startedAt"].as_i64(),
        job["completedAt"]
            .as_i64()
            .or_else(|| job["endedAt"].as_i64()),
    ) {
        a["duration"] = json!(end.saturating_sub(start).max(0));
    }
    Some(())
}

pub(super) fn agents(history: &mut Value) -> impl Iterator<Item = &mut Value> {
    history["turns"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .flat_map(|t| t["blocks"].as_array_mut().into_iter().flatten())
        .filter(|a| a["kind"] == "subAgent")
}

pub(super) fn restore_agents(history: &mut Value, data: &Value) {
    for a in agents(history) {
        if let Some(job) = data["ended"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|j| {
                j["toolCallId"].is_string()
                    && j["toolCallId"] == a["id"]
                    && (a["subAgent"]["threadId"].is_null()
                        || a["subAgent"]["threadId"] == j["childSessionId"])
            })
        {
            settle(a, job);
        }
    }
}
