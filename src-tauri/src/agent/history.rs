use super::{
    acp_pool, acp_runtime, activity::parse_activity as activity, approval::deny, codex_runtime, diff,
    write, Result, AGY_APP_DIR, AGY_CLI_DIR,
};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, BufReader, Lines},
    time::timeout,
};

async fn request_with_session_updates(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
    expected_session: Option<&str>,
    mut on_update: impl FnMut(&Value),
) -> Result<Value> {
    let id = req["id"].clone();
    write(input, req).await?;
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let msg: Value = serde_json::from_str(&line).map_err(|_| "CLI returned invalid JSON")?;
        if let Some(method) = msg["method"].as_str() {
            if msg.get("id").is_some() {
                write(input, deny(&msg)).await?;
            } else if method == "session/update" {
                let matches = expected_session.is_none_or(|sid| {
                    msg["params"]["sessionId"]
                        .as_str()
                        .is_none_or(|got| got == sid)
                });
                if matches {
                    on_update(&msg["params"]["update"]);
                }
            }
            continue;
        }
        if msg["id"] == id {
            if let Some(result) = msg.get("result") {
                return Ok(result.clone());
            }
            return Err(msg["error"]["message"]
                .as_str()
                .unwrap_or("Failed to load native session")
                .into());
        }
    }
    Err("CLI disconnected while loading session".into())
}

async fn request_with_updates(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
    on_update: impl FnMut(&Value),
) -> Result<Value> {
    request_with_session_updates(input, lines, req, None, on_update).await
}

/// 将 RFC 3339 / ISO-8601 UTC 时间字符串解析为 Unix 毫秒。
pub(super) fn parse_iso_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 || !s.ends_with('Z') {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: u32 = s.get(5..7)?.parse().ok()?;
    let d: u32 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    // Howard Hinnant days_from_civil 算法，精确处理闰年。
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut ms = (days * 86_400 + hh * 3_600 + mm * 60 + ss) * 1000;
    if let Some(frac) = s.get(20..s.len() - 1) {
        if s.as_bytes().get(19) == Some(&b'.') {
            let digits = &frac[..frac.len().min(3)];
            let mut val: i64 = 0;
            for ch in digits.bytes() {
                if !ch.is_ascii_digit() {
                    return None;
                }
                val = val * 10 + (ch - b'0') as i64;
            }
            for _ in digits.len()..3 {
                val *= 10;
            }
            ms += val;
        }
    }
    Some(ms)
}

fn non_empty(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn single_line_title(raw: &str) -> String {
    let line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line.is_empty() {
        return String::new();
    }
    let mut chars = line.chars();
    let short: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

fn codex_source(originator: Option<&str>) -> &'static str {
    if originator.is_some_and(|o| o.to_ascii_lowercase().contains("desktop")) {
        "codex_desktop"
    } else {
        "codex_cli"
    }
}

fn codex_summary(item: &Value) -> Option<Value> {
    let native_id = non_empty(&item["id"])?;
    let cwd = non_empty(&item["cwd"])?;
    let title = non_empty(&item["name"])
        .or_else(|| non_empty(&item["preview"]))
        .map(single_line_title)
        .unwrap_or_default();
    let ts = item["recencyAt"]
        .as_i64()
        .or_else(|| item["updatedAt"].as_i64())
        .or_else(|| item["createdAt"].as_i64())
        .unwrap_or(0);
    let originator = non_empty(&item["originator"]);
    Some(json!({
        "agent": "codex",
        "source": codex_source(originator),
        "nativeId": native_id,
        "cwd": cwd,
        "title": title,
        "updatedAt": ts.saturating_mul(1000),
        "model": non_empty(&item["model"]),
        "effort": non_empty(&item["reasoningEffort"]),
        "originator": originator,
    }))
}

pub(super) fn parse_codex_list(result: &Value) -> Vec<Value> {
    result["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(codex_summary)
        .collect()
}

pub(super) fn codex_next_cursor(result: &Value) -> Option<String> {
    non_empty(&result["nextCursor"]).map(str::to_owned)
}

pub(super) fn merge_codex_pages(pages: impl IntoIterator<Item = Vec<Value>>) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for page in pages {
        for item in page {
            let Some(id) = non_empty(&item["nativeId"]) else {
                continue;
            };
            if seen.insert(id.to_owned()) {
                out.push(item);
            }
        }
    }
    out.sort_by(|a, b| {
        b["updatedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["updatedAt"].as_i64().unwrap_or(0))
    });
    out
}

fn compact_snippet(raw: &str) -> String {
    super::activity::truncate_single_line(raw, 160)
}

pub(super) fn parse_codex_search(result: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for entry in result["data"].as_array().into_iter().flatten() {
        let Some(mut item) = codex_summary(&entry["thread"]) else {
            continue;
        };
        if let Some(snippet) = non_empty(&entry["snippet"]) {
            item["snippet"] = json!(compact_snippet(snippet));
        }
        out.push(item);
    }
    out
}

pub(super) fn snippet_around(text: &str, query: &str, radius: usize) -> Option<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    let q_chars: Vec<char> = q.chars().collect();
    if q_chars.is_empty() || lower.len() < q_chars.len() {
        return None;
    }
    // 简化按小写字符匹配，并映射回原字符索引，保证中文/多字节安全。
    let pos_lower = lower
        .windows(q_chars.len())
        .position(|w| w == q_chars.as_slice())?;
    let mut orig_start = 0;
    let mut seen = 0;
    for (i, ch) in chars.iter().enumerate() {
        if seen >= pos_lower {
            orig_start = i;
            break;
        }
        seen += ch.to_lowercase().count();
    }
    let start = orig_start.saturating_sub(radius);
    let end = (orig_start + q_chars.len() + radius).min(chars.len());
    let mut slice: String = chars[start..end]
        .iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if start > 0 {
        slice = format!("…{slice}");
    }
    if end < chars.len() {
        slice.push('…');
    }
    Some(slice)
}

pub fn search_agy_cache(
    summaries: &[Value],
    cache: &HashMap<String, String>,
    query: &str,
) -> Vec<Value> {
    search_cached_text(summaries, query, |id| cache.get(id).map(String::as_str))
}

pub(super) fn search_cached_text<'a>(
    summaries: &[Value],
    query: &str,
    lookup: impl Fn(&str) -> Option<&'a str>,
) -> Vec<Value> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for s in summaries {
        let Some(id) = s["nativeId"].as_str() else {
            continue;
        };
        let title_hit = s["title"]
            .as_str()
            .is_some_and(|t| t.to_lowercase().contains(&q));
        let snippet = lookup(id)
            .and_then(|body| snippet_around(body, query, 36));
        if title_hit || snippet.is_some() {
            let mut item = s.clone();
            if let Some(sn) = snippet {
                item["snippet"] = json!(sn);
            }
            out.push(item);
        }
    }
    out
}

pub(super) fn parse_agy_list_with_source(result: &Value, app_data_dir: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for item in result["sessions"].as_array().into_iter().flatten() {
        let Some(native_id) = non_empty(&item["sessionId"]) else {
            continue;
        };
        let Some(cwd) = non_empty(&item["cwd"]) else {
            continue;
        };
        let title = non_empty(&item["title"])
            .map(single_line_title)
            .unwrap_or_default();
        let updated_at = non_empty(&item["updatedAt"]).and_then(parse_iso_ms).unwrap_or(0);
        let source = if app_data_dir == AGY_APP_DIR {
            "agy_desktop"
        } else {
            "agy_cli"
        };
        out.push(json!({
            "agent": "agy",
            "source": source,
            "nativeId": native_id,
            "cwd": cwd,
            "title": title,
            "updatedAt": updated_at,
            "appDataDir": app_data_dir,
        }));
    }
    out
}

#[cfg(test)]
pub(super) fn parse_agy_list(result: &Value) -> Vec<Value> {
    parse_agy_list_with_source(result, AGY_CLI_DIR)
}

pub(super) fn merge_agy_lists(batches: impl IntoIterator<Item = Vec<Value>>) -> Vec<Value> {
    let mut by_id: HashMap<String, Value> = HashMap::new();
    for items in batches {
        for item in items {
            let Some(id) = non_empty(&item["nativeId"]) else {
                continue;
            };
            let ts = item["updatedAt"].as_i64().unwrap_or(0);
            match by_id.get(id) {
                Some(existing) if existing["updatedAt"].as_i64().unwrap_or(0) >= ts => {}
                _ => {
                    by_id.insert(id.to_owned(), item);
                }
            }
        }
    }
    let mut merged: Vec<Value> = by_id.into_values().collect();
    merged.sort_by(|a, b| {
        b["updatedAt"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["updatedAt"].as_i64().unwrap_or(0))
    });
    merged
}

pub(super) fn text_from_content(content: &Value) -> String {
    match content {
        Value::Array(arr) => {
            let mut skills = Vec::new();
            let mut texts = Vec::new();
            for c in arr {
                if c["type"].as_str() == Some("skill") {
                    if let Some(name) = c["name"].as_str().filter(|s| !s.is_empty()) {
                        skills.push(format!("/{name}"));
                    }
                } else if let Some(text) = c["text"].as_str() {
                    texts.push(text.to_owned());
                }
            }
            let body = texts.join("\n");
            let present: std::collections::HashSet<&str> = body.split_whitespace().collect();
            let missing: Vec<String> = skills
                .into_iter()
                .filter(|token| !present.contains(token.as_str()))
                .collect();
            if missing.is_empty() {
                body
            } else if body.trim().is_empty() {
                missing.join(" ")
            } else {
                format!("{} {body}", missing.join(" "))
            }
        }
        Value::Object(_) => content["text"].as_str().unwrap_or_default().to_owned(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

pub(super) fn extract_codex_user_images(content: &Value) -> Vec<String> {
    let Some(arr) = content.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter(|c| c["type"].as_str() == Some("localImage"))
        .filter_map(|c| c["path"].as_str())
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_heartbeat(text: &str) -> Option<(&str, &str, &str)> {
    let (prefix, body) = text.trim_end().strip_suffix("</heartbeat>")?.rsplit_once("<heartbeat>")?;
    let (metadata, message) = body.trim().strip_suffix("</message>")?.split_once("<message>")?;
    let (_, decision) = metadata.trim().strip_suffix("</decision>")?.rsplit_once("<decision>")?;
    let decision = decision.trim();
    if !matches!(decision, "NOTIFY" | "DONT_NOTIFY") || message.trim().is_empty() {
        return None;
    }
    Some((prefix.trim_end(), decision, message.trim()))
}

pub(super) fn parse_codex_thread(result: &Value) -> Value {
    let thread = &result["thread"];
    let mut turns = Vec::new();
    for t in thread["turns"].as_array().into_iter().flatten() {
        let mut decision = None;
        let automation = t["items"].as_array().is_some_and(|items| {
            items.iter().any(|i| i["type"] == "functionCallOutput" && i["name"] == "automation_run")
        });
        let mut question = String::new();
        let mut raw_image_paths: Vec<String> = Vec::new();
        let mut blocks: Vec<Value> = Vec::new();
        let mut reply_parts: Vec<String> = Vec::new();
        let mut references = Vec::new();
        for item in t["items"].as_array().into_iter().flatten() {
            match item["type"].as_str().unwrap_or_default() {
                "userMessage" => {
                    let text = text_from_content(&item["content"]);
                    if !text.is_empty() {
                        if !question.is_empty() {
                            question.push_str("\n\n");
                        }
                        question.push_str(&text);
                    }
                    raw_image_paths.extend(extract_codex_user_images(&item["content"]));
                }
                "agentMessage" => {
                    super::activity::extend_unique_memory_entries(
                        &mut references,
                        super::activity::memory_entries(item),
                    );
                    if let Some(text) = item["text"].as_str() {
                        let mut visible = text.to_owned();
                        if automation {
                            if let Some((prefix, kind, message)) = parse_heartbeat(text) {
                                decision = Some(kind.to_owned());
                                visible = if prefix.is_empty() {
                                    message.to_owned()
                                } else {
                                    format!("{prefix}\n\n{message}")
                                };
                            } else if text.contains("<heartbeat") {
                                // 避免 Markdown 把损坏的协议块当作 HTML 隐藏。
                                visible = text.replace('&', "&amp;").replace('<', "&lt;");
                            }
                        }
                        if !visible.is_empty() {
                            blocks.push(json!(visible));
                            reply_parts.push(visible);
                        }
                    }
                }
                "reasoning" => {
                    if let Some(act) = activity(&json!({"method":"item/completed","params":{"item":item}})) {
                        if let Some(a) = act.get("activity") {
                            let has_detail = a["detail"].as_str().is_some_and(|s| !s.is_empty());
                            if has_detail {
                                if let Some(id) = a["id"].as_str() {
                                    if let Some(existing) = blocks
                                        .iter_mut()
                                        .find(|b| b.is_object() && b["id"].as_str() == Some(id))
                                    {
                                        merge_activity_object(existing, a);
                                        continue;
                                    }
                                }
                                blocks.push(a.clone());
                            }
                        }
                    }
                }
                _ => {
                    if let Some(act) = activity(&json!({"method":"item/completed","params":{"item":item}})) {
                        if let Some(a) = act.get("activity") {
                            if let Some(id) = a["id"].as_str() {
                                if let Some(existing) = blocks
                                    .iter_mut()
                                    .find(|b| b.is_object() && b["id"].as_str() == Some(id))
                                {
                                    merge_activity_object(existing, a);
                                    continue;
                                }
                            }
                            blocks.push(a.clone());
                        }
                    }
                }
            }
        }
        if question.trim().is_empty() && raw_image_paths.is_empty() && blocks.is_empty()
            && !automation && non_empty(&t["error"]["message"]).is_none()
            && !matches!(t["status"].as_str(), Some("failed" | "interrupted"))
        {
            continue;
        }
        let outcome = match t["status"].as_str() {
            Some("completed") => Some("completed"),
            Some("interrupted") => Some("stopped"),
            Some("failed") => Some("failed"),
            Some("inProgress" | "in_progress" | "running") => None,
            _ => Some("completed"),
        };
        let notice = t["error"]["message"].as_str().unwrap_or_default();
        let (started, ended) = extract_codex_turn_times(t);
        let mut turn_obj = json!({
            "nativeTurnId": t["id"],
            "question": question,
            "reply": reply_parts.join("\n\n"),
            "notice": notice,
            "outcome": outcome,
            "blocks": blocks,
            "started": started,
            "ended": ended,
        });
        if automation {
            turn_obj["automation"] = json!(true);
            if let Some(kind) = decision {
                turn_obj["automationDecision"] = json!(kind);
            }
        }
        if !references.is_empty() {
            turn_obj["memoryReferences"] = json!(references);
        }
        if !raw_image_paths.is_empty() {
            turn_obj["rawImagePaths"] = json!(raw_image_paths);
        }
        turns.push(turn_obj);
    }
    json!({
        "turns": turns,
        "model": non_empty(&thread["model"]),
        "effort": non_empty(&thread["reasoningEffort"]),
    })
}

/// 解析 Codex 轮次的起止毫秒时间戳：优先秒级 turn 字段，空值时回退到 item 毫秒范围与 durationMs。
fn extract_codex_turn_times(turn: &Value) -> (Option<i64>, Option<i64>) {
    let mut item_min_start: Option<i64> = None;
    let mut item_max_end: Option<i64> = None;
    for item in turn["items"].as_array().into_iter().flatten() {
        if let Some(ms) = item["startedAtMs"].as_i64().filter(|&v| v > 0) {
            item_min_start = Some(item_min_start.map_or(ms, |cur| cur.min(ms)));
            item_max_end = Some(item_max_end.map_or(ms, |cur| cur.max(ms)));
        }
        if let Some(ms) = item["completedAtMs"].as_i64().filter(|&v| v > 0) {
            item_max_end = Some(item_max_end.map_or(ms, |cur| cur.max(ms)));
        }
    }
    let duration_ms = turn["durationMs"].as_i64().filter(|&v| v >= 0);
    let mut started = turn["startedAt"]
        .as_i64()
        .filter(|&v| v > 0)
        .map(|s| s.saturating_mul(1000))
        .or(item_min_start);
    let mut ended = turn["completedAt"]
        .as_i64()
        .filter(|&v| v > 0)
        .map(|s| s.saturating_mul(1000))
        .or(item_max_end);
    if started.is_none() {
        if let (Some(e), Some(d)) = (ended, duration_ms) {
            started = Some(e.saturating_sub(d));
        }
    }
    if ended.is_none() {
        if let (Some(s), Some(d)) = (started, duration_ms) {
            ended = Some(s.saturating_add(d));
        }
    }
    if let (Some(s), Some(e)) = (started, ended) {
        if e < s {
            ended = Some(s);
        }
    }
    (started, ended)
}

fn merge_activity_object(existing: &mut Value, item: &Value) {
    if let (Some(dst), Some(src)) = (existing.as_object_mut(), item.as_object()) {
        for (k, v) in src {
            if k == "files" {
                if let Some(src_files) = v.as_array() {
                    let dst_files = dst.entry("files").or_insert_with(|| json!([]));
                    if let Some(arr) = dst_files.as_array_mut() {
                        diff::merge_file_arrays(arr, src_files);
                    }
                }
                continue;
            }
            if k == "subAgent" {
                if let Some(src_sub) = v.as_object() {
                    let dst_sub = dst.entry("subAgent").or_insert_with(|| json!({}));
                    if let Some(sub_map) = dst_sub.as_object_mut() {
                        for (sk, sv) in src_sub {
                            if !sv.is_null() && sv.as_str() != Some("") {
                                sub_map.insert(sk.clone(), sv.clone());
                            }
                        }
                    }
                }
                continue;
            }
            if !v.is_null() && v.as_str() != Some("") {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
}

pub(super) struct AgyReplay {
    turns: Vec<Value>,
    current_question: String,
    current_blocks: Vec<Value>,
    current_plan: Option<Value>,
    step_tool_ids: std::collections::HashSet<String>,
    current_has_output: bool,
    thought_seq: u64,
    thought_open: Option<String>,
}

impl AgyReplay {
    pub(super) fn new() -> Self {
        Self {
            turns: Vec::new(),
            current_question: String::new(),
            current_blocks: Vec::new(),
            current_plan: None,
            step_tool_ids: std::collections::HashSet::new(),
            current_has_output: false,
            thought_seq: 0,
            thought_open: None,
        }
    }

    fn close_thought(&mut self) {
        if let Some(tid) = self.thought_open.take() {
            if let Some(existing) = self
                .current_blocks
                .iter_mut()
                .find(|b| b.is_object() && b["id"].as_str() == Some(tid.as_str()))
            {
                existing["status"] = json!("completed");
            }
        }
    }

    fn flush(&mut self) {
        self.close_thought();
        if self.current_question.is_empty()
            && self.current_blocks.is_empty()
            && self.current_plan.is_none()
        {
            return;
        }
        let reply = self
            .current_blocks
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let missing_reply = !self.current_blocks.last().and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty());
        let mut turn = json!({
            "question": std::mem::take(&mut self.current_question),
            "reply": reply,
            "notice": "",
            "blocks": std::mem::take(&mut self.current_blocks),
        });
        if missing_reply {
            turn["noticeCode"] = json!("missing_reply");
        }
        // session/load 只提供过程快照，回放结束不能证明步骤或子代理已完成。
        if let Some(plan) = self.current_plan.take() {
            turn["plan"] = plan;
        }
        self.turns.push(turn);
        self.current_has_output = false;
    }

    pub(super) fn push(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "user_message_chunk" => {
                if self.current_has_output {
                    self.flush();
                }
                let text = text_from_content(&update["content"]);
                if !text.is_empty() {
                    self.current_question.push_str(&text);
                }
            }
            "agent_thought_chunk" => {
                let text = text_from_content(&update["content"]);
                if text.is_empty() {
                    return;
                }
                self.current_has_output = true;
                let tid = self
                    .thought_open
                    .get_or_insert_with(|| {
                        self.thought_seq += 1;
                        format!("thought:{}", self.thought_seq)
                    })
                    .clone();
                if let Some(existing) = self
                    .current_blocks
                    .iter_mut()
                    .find(|b| b.is_object() && b["id"].as_str() == Some(tid.as_str()))
                {
                    let prev = existing["detail"].as_str().unwrap_or_default();
                    existing["detail"] = json!(format!("{prev}{text}"));
                } else {
                    self.current_blocks.push(json!({
                        "id": tid,
                        "kind": "reasoning",
                        "status": "in_progress",
                        "detail": text,
                    }));
                }
            }
            "agent_message_chunk" => {
                self.close_thought();
                let text = text_from_content(&update["content"]);
                if text.is_empty() {
                    return;
                }
                self.current_has_output = true;
                if let Some(Value::String(last)) = self.current_blocks.last_mut() {
                    last.push_str(&text);
                } else {
                    self.current_blocks.push(json!(text));
                }
            }
            "tool_call" | "tool_call_update" => {
                self.close_thought();
                let tcid = update["toolCallId"].as_str().filter(|s| !s.is_empty());
                let is_step_tool = if update["name"].as_str() == Some("update_steps") {
                    if let Some(id) = tcid {
                        self.step_tool_ids.insert(id.to_owned());
                    }
                    true
                } else {
                    tcid.is_some_and(|id| self.step_tool_ids.contains(id))
                };
                if is_step_tool {
                    if let Some(act) = activity(&json!({"method":"session/update","params":{"update":update}})) {
                        if let Some(plan) = act.get("plan") {
                            self.current_has_output = true;
                            let empty = plan["steps"].as_array().is_none_or(|a| a.is_empty());
                            if empty {
                                self.current_plan = None;
                            } else {
                                let mut prev_anchors: HashMap<String, String> = HashMap::new();
                                if let Some(prev_steps) =
                                    self.current_plan.as_ref().and_then(|p| p["steps"].as_array())
                                {
                                    for st in prev_steps {
                                        if let (Some(title), Some(aid)) = (
                                            st["title"].as_str(),
                                            st["anchorId"].as_str(),
                                        ) {
                                            prev_anchors.insert(title.to_owned(), aid.to_owned());
                                        }
                                    }
                                }
                                let mut next_plan = plan.clone();
                                if let Some(steps) = next_plan["steps"].as_array_mut() {
                                    for st in steps.iter_mut() {
                                        if st["anchorId"].is_null() {
                                            if let Some(title) = st["title"].as_str() {
                                                if let Some(aid) = prev_anchors.get(title) {
                                                    st["anchorId"] = json!(aid);
                                                }
                                            }
                                        }
                                    }
                                }
                                self.current_plan = Some(next_plan);
                            }
                        }
                    }
                    return;
                }
                if let Some(act) = activity(&json!({"method":"session/update","params":{"update":update}})) {
                    if let Some(item) = act.get("activity") {
                        self.current_has_output = true;
                        let item_id = item["id"].as_str().filter(|s| !s.is_empty());
                        let item_kind = item["kind"].as_str().unwrap_or_default();
                        if let Some(aid) = item_id {
                            if item_kind != "reasoning" && item_kind != "approval" {
                                if let Some(steps) = self
                                    .current_plan
                                    .as_mut()
                                    .and_then(|p| p["steps"].as_array_mut())
                                {
                                    if let Some(st) = steps.iter_mut().find(|st| {
                                        st["status"].as_str() == Some("in_progress")
                                            && st["anchorId"].is_null()
                                    }) {
                                        st["anchorId"] = json!(aid);
                                    }
                                }
                            }
                        }
                        if let Some(id) = item_id {
                            if let Some(existing) = self
                                .current_blocks
                                .iter_mut()
                                .find(|b| b.is_object() && b["id"].as_str() == Some(id))
                            {
                                merge_activity_object(existing, item);
                                return;
                            }
                        }
                        self.current_blocks.push(item.clone());
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn finish(mut self, result: &Value) -> Value {
        self.flush();
        let model = config_value(result, "model");
        let effort = config_value(result, "thought_level");
        json!({
            "turns": self.turns,
            "model": model,
            "effort": effort,
        })
    }
}

pub(super) fn is_safe_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(serde::Deserialize)]
struct TranscriptStepMeta<'a> {
    #[serde(borrow)]
    created_at: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Option<std::borrow::Cow<'a, str>>,
    #[serde(rename = "type", borrow)]
    kind: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    source: Option<std::borrow::Cow<'a, str>>,
}

#[derive(Default)]
struct TranscriptTimeState {
    out: Vec<(Option<i64>, Option<i64>)>,
    current: Option<(Option<i64>, Option<i64>)>,
}

impl TranscriptTimeState {
    fn push_line_bytes(&mut self, raw: &[u8]) {
        let trimmed = raw.trim_ascii();
        if trimmed.is_empty() {
            return;
        }
        let Ok(meta) = serde_json::from_slice::<TranscriptStepMeta<'_>>(trimmed) else {
            return;
        };
        let ts = meta
            .created_at
            .as_deref()
            .or(meta.timestamp.as_deref())
            .and_then(parse_iso_ms);
        let is_user =
            meta.kind.as_deref() == Some("USER_INPUT") || meta.source.as_deref() == Some("USER_EXPLICIT");
        if is_user {
            if let Some(prev) = self.current.replace((ts, ts)) {
                self.out.push(prev);
            }
        } else if let (Some(cur), Some(t)) = (self.current.as_mut(), ts) {
            cur.1 = Some(cur.1.map_or(t, |prev| prev.max(t)));
        }
    }

    fn finish(mut self) -> Vec<(Option<i64>, Option<i64>)> {
        if let Some(last) = self.current {
            self.out.push(last);
        }
        self.out
    }
}

/// 从 Agy 本地 transcript.jsonl 文本解析每轮 `(started_ms, ended_ms)`。
#[cfg(test)]
pub(super) fn parse_agy_transcript_times(raw: &str) -> Vec<(Option<i64>, Option<i64>)> {
    let mut state = TranscriptTimeState::default();
    for line in raw.lines() {
        state.push_line_bytes(line.as_bytes());
    }
    state.finish()
}

pub(super) fn read_agy_transcript_times(path: &Path) -> std::io::Result<Vec<(Option<i64>, Option<i64>)>> {
    use std::io::BufRead;
    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::new(file);
    let mut buf = Vec::new();
    let mut state = TranscriptTimeState::default();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        state.push_line_bytes(&buf);
    }
    Ok(state.finish())
}

/// 仅在轮次数量严格一致时把 transcript 时间戳回填到 Agy 回放轮次，避免错位。
pub(super) fn apply_agy_transcript_times(
    loaded: &mut Value,
    times: &[(Option<i64>, Option<i64>)],
) {
    let Some(turns) = loaded["turns"].as_array_mut() else {
        return;
    };
    if turns.is_empty() || turns.len() != times.len() {
        return;
    }
    for (turn, &(started, ended)) in turns.iter_mut().zip(times.iter()) {
        if let Some(obj) = turn.as_object_mut() {
            if let Some(s) = started {
                obj.insert("started".into(), json!(s));
            }
            if let Some(e) = ended {
                obj.insert("ended".into(), json!(e));
            }
        }
    }
}

fn load_agy_transcript_times(native_id: &str) -> Vec<(Option<i64>, Option<i64>)> {
    if !is_safe_session_id(native_id) {
        return Vec::new();
    }
    let roots = crate::token_stats::ScanRoots::detect_default();
    for brain in roots.agy_brain_dirs() {
        let path = brain
            .join(native_id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if let Ok(parsed) = read_agy_transcript_times(&path) {
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    Vec::new()
}

fn config_value(result: &Value, key: &str) -> Option<String> {
    result["configOptions"]
        .as_array()?
        .iter()
        .find(|o| o["id"] == key)
        .and_then(|o| non_empty(&o["currentValue"]))
        .map(str::to_owned)
}

async fn list_agy_dir(
    cwd: &Path,
    app_data_dir: &str,
    manual_path: Option<&str>,
) -> Result<Vec<Value>> {
    acp_pool::run_with_agy(cwd, Some(app_data_dir), false, manual_path, |mut worker| async move {
        let req_id = worker.next_id();
        let outcome = timeout(
            Duration::from_secs(20),
            request_with_updates(
                &mut worker.input,
                &mut worker.lines,
                json!({"id":req_id,"method":"session/list","params":{}}),
                |_| {},
            ),
        )
        .await;
        let res = match outcome {
            Ok(Ok(res)) => Ok(acp_pool::WorkerOk::keep(parse_agy_list_with_source(
                &res,
                app_data_dir,
            ))),
            Ok(Err(err)) => Err(acp_pool::WorkerErr::transport(err)),
            Err(_) => Err(acp_pool::WorkerErr::transport("Timed out loading session list")),
        };
        (worker, res)
    })
    .await
}

fn parse_generic_acp_list(agent_name: &str, result: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for item in result["sessions"].as_array().into_iter().flatten() {
        let Some(native_id) = non_empty(&item["sessionId"]) else {
            continue;
        };
        let Some(cwd) = non_empty(&item["cwd"]) else {
            continue;
        };
        let title = non_empty(&item["title"])
            .map(single_line_title)
            .unwrap_or_default();
        let updated_at = non_empty(&item["updatedAt"])
            .and_then(parse_iso_ms)
            .unwrap_or(0);
        out.push(json!({
            "agent": agent_name,
            "source": agent_name,
            "nativeId": native_id,
            "cwd": cwd,
            "title": title,
            "updatedAt": updated_at,
        }));
    }
    out
}

pub(crate) async fn list_agy(cwd: &Path, manual_path: Option<&str>) -> Result<Vec<Value>> {
    let (cli_res, app_res) = tokio::join!(
        list_agy_dir(cwd, AGY_CLI_DIR, manual_path),
        list_agy_dir(cwd, AGY_APP_DIR, manual_path),
    );
    let mut batches = Vec::new();
    let mut first_err = None;
    for res in [cli_res, app_res] {
        match res {
            Ok(items) => batches.push(items),
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    if batches.is_empty() {
        return Err(first_err.unwrap_or_else(|| "Failed to load session list".into()));
    }
    Ok(merge_agy_lists(batches))
}

pub(crate) async fn list_acp(
    name: &str,
    launch: Option<&crate::adapters::CustomLaunch>,
    cwd: &Path,
    manual_path: Option<&str>,
) -> Result<Vec<Value>> {
    let mut child = match launch {
        Some(spec) => acp_runtime::spawn_custom(name, spec, cwd)?,
        None => acp_runtime::spawn_cli(name, cwd, None, false, manual_path)?,
    };
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let query = async {
        request_with_updates(&mut input, &mut lines, acp_runtime::initialize(), |_| {}).await?;
        match request_with_updates(
            &mut input,
            &mut lines,
            json!({"id":2,"method":"session/list","params":{}}),
            |_| {},
        )
        .await
        {
            Ok(res) => Ok(parse_generic_acp_list(name, &res)),
            // 部分极简自定义 ACP Agent 不支持 session/list，优雅降级为空列表。
            Err(_) => Ok(Vec::new()),
        }
    };
    let outcome = timeout(Duration::from_secs(15), query)
        .await
        .map_err(|_| "Timed out loading session list")?;
    let _ = child.kill().await;
    outcome
}

pub(crate) async fn list_codex(cwd: &Path, manual_path: Option<&str>) -> Result<Vec<Value>> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    const CODEX_LIST_MAX_PAGES: usize = 10;
    let query = async {
        request_with_updates(&mut input, &mut lines, codex_runtime::initialize(), |_| {}).await?;
        write(&mut input, json!({"method":"initialized"})).await?;
        let mut pages = Vec::new();
        let mut cursor: Option<String> = None;
        for page_idx in 0..CODEX_LIST_MAX_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = request_with_updates(
                &mut input,
                &mut lines,
                json!({"id": 2 + page_idx as u64, "method": "thread/list", "params": params}),
                |_| {},
            )
            .await?;
            let items = parse_codex_list(&res);
            let next = codex_next_cursor(&res);
            pages.push(items);
            match next {
                Some(c) if cursor.as_deref() != Some(c.as_str()) => cursor = Some(c),
                _ => break,
            }
        }
        Ok(merge_codex_pages(pages))
    };
    let outcome = timeout(Duration::from_secs(25), query)
        .await
        .map_err(|_| "Timed out loading session list")?;
    let _ = child.kill().await;
    outcome
}

pub(crate) async fn load_acp(
    name: &str,
    launch: Option<&crate::adapters::CustomLaunch>,
    cwd: &Path,
    native_id: &str,
    app_data_dir: Option<&str>,
    manual_path: Option<&str>,
    include_agy_transcript_times: bool,
) -> Result<Value> {
    if name == "agy" && launch.is_none() {
        return load_agy_pooled(
            cwd,
            native_id,
            app_data_dir,
            manual_path,
            include_agy_transcript_times,
        )
        .await;
    }
    let mut child = match launch {
        Some(spec) => acp_runtime::spawn_custom(name, spec, cwd)?,
        None => acp_runtime::spawn_cli(name, cwd, app_data_dir, false, manual_path)?,
    };
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let query = async {
        request_with_updates(&mut input, &mut lines, acp_runtime::initialize(), |_| {}).await?;
        let id = native_id.to_owned();
        let times_task = include_agy_transcript_times
            .then(|| tokio::task::spawn_blocking(move || load_agy_transcript_times(&id)));
        let mut replay = AgyReplay::new();
        let res = request_with_session_updates(
            &mut input,
            &mut lines,
            json!({"id":2,"method":"session/load","params":{"sessionId":native_id,"cwd":cwd,"mcpServers":[]}}),
            Some(native_id),
            |u| replay.push(u),
        )
        .await?;
        let mut loaded = replay.finish(&res);
        if let Some(task) = times_task {
            let times = task.await.unwrap_or_default();
            apply_agy_transcript_times(&mut loaded, &times);
        }
        Ok(loaded)
    };
    let outcome = timeout(Duration::from_secs(20), query)
        .await
        .map_err(|_| "加载会话历史超时")?;
    let _ = child.kill().await;
    outcome
}

async fn load_agy_pooled(
    cwd: &Path,
    native_id: &str,
    app_data_dir: Option<&str>,
    manual_path: Option<&str>,
    include_agy_transcript_times: bool,
) -> Result<Value> {
    let id = native_id.to_owned();
    let times_task = include_agy_transcript_times
        .then(|| tokio::task::spawn_blocking(move || load_agy_transcript_times(&id)));
    let mut loaded = acp_pool::run_with_agy(cwd, app_data_dir, false, manual_path, |mut worker| async move {
        let req_id = worker.next_id();
        let mut replay = AgyReplay::new();
        let outcome = timeout(
            Duration::from_secs(20),
            request_with_session_updates(
                &mut worker.input,
                &mut worker.lines,
                json!({"id":req_id,"method":"session/load","params":{"sessionId":native_id,"cwd":cwd,"mcpServers":[]}}),
                Some(native_id),
                |u| replay.push(u),
            ),
        )
        .await;
        let res = match outcome {
            Ok(Ok(res)) => Ok(acp_pool::WorkerOk::keep_after_close(
                replay.finish(&res),
                Some(native_id.to_owned()),
            )),
            Ok(Err(err)) => Err(acp_pool::WorkerErr::transport(err)),
            Err(_) => Err(acp_pool::WorkerErr::transport("加载会话历史超时")),
        };
        (worker, res)
    })
    .await?;
    if let Some(task) = times_task {
        let times = task.await.unwrap_or_default();
        apply_agy_transcript_times(&mut loaded, &times);
    }
    let sid = native_id.to_owned();
    if let Ok(evidence) = tokio::task::spawn_blocking(move || super::agy_subagents::load(&sid, Default::default())).await {
        evidence.replay(&mut loaded);
    }
    Ok(loaded)
}

pub(crate) async fn fork_session(
    agent: &str, cwd: &Path, id: &str, keep: usize, total: usize,
    dir: Option<&str>, path: Option<&str>,
) -> Result<String> {
    if keep == 0 || keep > total || (agent == "agy" && keep != total) {
        return Err("Invalid fork position".into());
    }
    if agent == "agy" {
        return acp_pool::run_with_agy(cwd, dir, false, path, |mut worker| async move {
            if worker.init_result["agentCapabilities"]["sessionCapabilities"]["fork"].is_null() {
                return (
                    worker,
                    Ok(acp_pool::WorkerOk::keep(Err(
                        "ACP session/fork unsupported".to_owned(),
                    ))),
                );
            }
            let req_id = worker.next_id();
            let outcome = timeout(
                Duration::from_secs(30),
                request_with_updates(
                    &mut worker.input,
                    &mut worker.lines,
                    json!({"id":req_id,"method":"session/fork","params":{"sessionId":id,"cwd":cwd,"mcpServers":[]}}),
                    |_| {},
                ),
            )
            .await;
            let res = match outcome {
                Ok(Ok(res)) => {
                    let parsed = res["sessionId"]
                        .as_str()
                        .filter(|s| !s.is_empty() && *s != id)
                        .map(str::to_owned)
                        .ok_or_else(|| "Invalid fork response".to_owned());
                    let close_id = parsed.as_ref().ok().cloned();
                    Ok(acp_pool::WorkerOk::keep_after_close(parsed, close_id))
                }
                Ok(Err(err)) => Err(acp_pool::WorkerErr::transport(err)),
                Err(_) => Err(acp_pool::WorkerErr::transport("Fork timed out")),
            };
            (worker, res)
        })
        .await?;
    }
    if agent != "codex" {
        return Err("Fork unsupported".into());
    }
    let mut child = codex_runtime::spawn(cwd, path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let query = async {
        request_with_updates(&mut input, &mut lines, codex_runtime::initialize(), |_| {}).await?;
        write(&mut input, json!({"method":"initialized"})).await?;
        let read = request_with_updates(&mut input, &mut lines,
            json!({"id":2,"method":"thread/read","params":{"threadId":id,"includeTurns":true}}),
            |_| {}).await?;
        let history = parse_codex_thread(&read);
        let turn = fork_turn(&history, keep, total)?;
        let req = json!({"id":3,"method":"thread/fork","params":{"threadId":id,"lastTurnId":turn}});
        let res = request_with_updates(&mut input, &mut lines, req, |_| {}).await?;
        res["thread"]["id"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != id)
            .map(str::to_owned)
            .ok_or_else(|| "Invalid fork response".to_owned())
    };
    let result = timeout(Duration::from_secs(30), query).await;
    let _ = child.kill().await;
    result.map_err(|_| "Fork timed out")?
}

fn fork_turn(history: &Value, keep: usize, total: usize) -> Result<&str> {
    history["turns"].as_array().filter(|t| t.len() == total)
        .and_then(|t| t.get(keep.checked_sub(1)?))
        .and_then(|t| t["nativeTurnId"].as_str())
        .ok_or_else(|| "Session history changed. Reload before forking.".to_owned())
}

#[test]
fn fork_uses_visible_turn_and_rejects_stale_history() {
    let data = parse_codex_thread(&json!({"thread":{"turns":[
        {"id":"hidden","items":[]},{"id":"first","status":"interrupted"},{"id":"last","status":"failed"}
    ]}}));
    assert_eq!(fork_turn(&data, 1, 2).unwrap(), "first");
    assert!(fork_turn(&data, 1, 1).is_err());
}

#[test]
fn parse_codex_subagent_thread_fills_preview_and_preserves_in_progress() {
    let data = parse_codex_subagent_thread(&json!({
        "thread": {
            "id": "sub-1",
            "preview": "Investigate parser",
            "model": "gpt-6.3-astra",
            "reasoningEffort": "medium",
            "turns": [{
                "id": "turn-1",
                "status": "inProgress",
                "items": [
                    { "type": "agentMessage", "id": "m1", "text": "Scanning files" }
                ]
            }]
        }
    }));
    assert_eq!(data["live"], true);
    assert_eq!(data["status"], "running");
    assert_eq!(data["model"], "gpt-6.3-astra");
    assert_eq!(data["turns"][0]["question"], "Investigate parser");
    assert_eq!(data["turns"][0]["reply"], "Scanning files");
    assert!(data["turns"][0]["outcome"].is_null());
}

pub(super) fn parse_codex_subagent_thread(result: &Value) -> Value {
    let mut parsed = parse_codex_thread(result);
    let thread = &result["thread"];
    let preview = thread["preview"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let (Some(prompt), Some(first)) = (
        preview,
        parsed["turns"].as_array_mut().and_then(|arr| arr.first_mut()),
    ) {
        if first["question"]
            .as_str()
            .is_none_or(|q| q.trim().is_empty())
        {
            first["question"] = json!(prompt);
        }
    }
    let last_status = thread["turns"]
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|t| t["status"].as_str());
    let live = matches!(last_status, Some("inProgress" | "in_progress" | "running"));
    let status = match last_status {
        Some("inProgress" | "in_progress" | "running") => "running",
        Some("interrupted") => "stopped",
        Some("failed") => "failed",
        Some("completed") => "completed",
        _ => "completed",
    };
    parsed["live"] = json!(live);
    parsed["status"] = json!(status);
    parsed
}

pub(crate) async fn load_codex_subagent(
    cwd: &Path,
    native_id: &str,
    manual_path: Option<&str>,
) -> Result<Value> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let query = async {
        request_with_updates(&mut input, &mut lines, codex_runtime::initialize(), |_| {}).await?;
        write(&mut input, json!({"method":"initialized"})).await?;
        let res = request_with_updates(
            &mut input,
            &mut lines,
            json!({"id":2,"method":"thread/read","params":{"threadId":native_id,"includeTurns":true}}),
            |_| {},
        )
        .await?;
        Ok(parse_codex_subagent_thread(&res))
    };
    let outcome = timeout(Duration::from_secs(20), query)
        .await
        .map_err(|_| "加载子 Agent 历史超时")?;
    let _ = child.kill().await;
    outcome
}

pub(crate) async fn load_codex(
    cwd: &Path,
    native_id: &str,
    manual_path: Option<&str>,
) -> Result<Value> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let query = async {
        request_with_updates(&mut input, &mut lines, codex_runtime::initialize(), |_| {}).await?;
        write(&mut input, json!({"method":"initialized"})).await?;
        let res = request_with_updates(
            &mut input,
            &mut lines,
            json!({"id":2,"method":"thread/read","params":{"threadId":native_id,"includeTurns":true}}),
            |_| {},
        )
        .await?;
        Ok(parse_codex_thread(&res))
    };
    let outcome = timeout(Duration::from_secs(20), query)
        .await
        .map_err(|_| "加载会话历史超时")?;
    let _ = child.kill().await;
    outcome
}

pub async fn search_codex(
    cwd: &Path,
    term: &str,
    manual_path: Option<&str>,
) -> Result<Vec<Value>> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let init = json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "creel", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }
    });
    let query = async {
        request_with_updates(&mut input, &mut lines, init, |_| {}).await?;
        write(&mut input, json!({"method":"initialized"})).await?;
        let res = request_with_updates(
            &mut input,
            &mut lines,
            json!({"id":2,"method":"thread/search","params":{"searchTerm":term,"limit":20}}),
            |_| {},
        )
        .await?;
        Ok(parse_codex_search(&res))
    };
    let outcome = timeout(Duration::from_secs(15), query)
        .await
        .map_err(|_| "搜索 Codex 会话超时")?;
    let _ = child.kill().await;
    outcome
}

async fn cache_agy_texts_dir(
    cwd: &Path,
    app_data_dir: &str,
    sessions: &[(String, String)],
    manual_path: Option<&str>,
) -> Result<HashMap<String, String>> {
    if sessions.is_empty() {
        return Ok(HashMap::new());
    }
    acp_pool::run_with_agy(cwd, Some(app_data_dir), false, manual_path, |mut worker| async move {
        let query = async {
            let mut texts = HashMap::new();
            let mut healthy = true;
            for (session_id, session_cwd) in sessions {
                let mut buf = String::new();
                let req_id = worker.next_id();
                let req = json!({
                    "id": req_id,
                    "method": "session/load",
                    "params": {"sessionId": session_id, "cwd": session_cwd, "mcpServers": []}
                });
                let load_res = request_with_session_updates(
                    &mut worker.input,
                    &mut worker.lines,
                    req,
                    Some(session_id),
                    |u| {
                        let kind = u["sessionUpdate"].as_str().unwrap_or_default();
                        if matches!(kind, "user_message_chunk" | "agent_message_chunk") {
                            let text = text_from_content(&u["content"]);
                            if !text.is_empty() {
                                if !buf.is_empty() {
                                    buf.push('\n');
                                }
                                buf.push_str(&text);
                            }
                        }
                    },
                )
                .await;
                if let Err(err) = load_res {
                    if texts.is_empty() && err.contains("disconnected") {
                        return Err(err);
                    }
                    if err.contains("disconnected") {
                        healthy = false;
                        break;
                    }
                } else if !worker.close_session(session_id).await {
                    healthy = false;
                    texts.insert(session_id.clone(), buf);
                    break;
                }
                texts.insert(session_id.clone(), buf);
            }
            Ok((texts, healthy))
        };
        let res = match timeout(Duration::from_secs(20), query).await {
            Ok(Ok((texts, true))) => Ok(acp_pool::WorkerOk::keep(texts)),
            Ok(Ok((texts, false))) => Ok(acp_pool::WorkerOk::discard(texts)),
            Ok(Err(err)) => Err(acp_pool::WorkerErr::transport(err)),
            Err(_) => Err(acp_pool::WorkerErr::transport("缓存 Agy 会话内容超时")),
        };
        (worker, res)
    })
    .await
}

pub async fn cache_agy_texts(
    cwd: &Path,
    sessions: &[(String, String, Option<String>)],
    manual_path: Option<&str>,
) -> Result<HashMap<String, String>> {
    if sessions.is_empty() {
        return Ok(HashMap::new());
    }
    let mut grouped: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for (id, scwd, source) in sessions {
        let dir = source.as_deref().unwrap_or(AGY_CLI_DIR).to_owned();
        grouped
            .entry(dir)
            .or_default()
            .push((id.clone(), scwd.clone()));
    }
    let mut all_texts = HashMap::new();
    let mut first_err = None;
    let mut any_ok = false;
    for (dir, items) in grouped {
        match cache_agy_texts_dir(cwd, &dir, &items, manual_path).await {
            Ok(texts) => {
                any_ok = true;
                all_texts.extend(texts);
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    if !any_ok {
        if let Some(err) = first_err {
            return Err(err);
        }
    }
    Ok(all_texts)
}
