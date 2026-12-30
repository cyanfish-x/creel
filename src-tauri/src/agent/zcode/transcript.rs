use serde_json::{json, Value};

fn tool(id: &Value, name: &Value, state: &Value) -> Value {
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
        "tool" => Some(tool(&p["callId"], &p["tool"], &p["state"])),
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
    let mut turns = Vec::<Value>::new();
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
                turns.push(json!({"question":text,"reply":"","notice":"","started":info["time"]["created"],"blocks":files}))
            }
            Some("assistant") => {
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
}
impl Stream {
    pub fn close(&mut self) -> Option<Value> {
        self.thought
            .take()
            .map(|id| json!({"activity":{"kind":"reasoning","id":id,"status":"completed"}}))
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
                let state = if p["state"].is_object() {
                    &p["state"]
                } else {
                    p
                };
                out.push(json!({"activity":tool(&p["toolCallId"],&p["toolName"],state)}))
            }
            "part.upserted" => {
                if let Some(a) = part(&p["part"]).filter(Value::is_object) {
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
