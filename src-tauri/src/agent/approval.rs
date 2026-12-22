use serde_json::{json, Value};

/// 未知或不支持的权限请求统一拒绝，不自行扩大授权。
pub(super) fn deny(msg: &Value) -> Value {
    let id = &msg["id"];
    match msg["method"].as_str().unwrap_or_default() {
        "session/request_permission" => {
            json!({"id":id,"result":{"outcome":{"outcome":"cancelled"}}})
        }
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({"id":id,"result":{"decision":"decline"}})
        }
        _ => json!({"id":id,"error":{"code":-32601,"message":"Unsupported client request"}}),
    }
}

#[derive(Clone, Debug)]
struct AllowedOption {
    id: String,
    label: String,
    outcome: &'static str,
    reply_result: Value,
}

#[derive(Clone, Debug)]
pub(super) struct PendingApproval {
    pub(super) request_id: Value,
    method: String,
    options: Vec<AllowedOption>,
}

impl PendingApproval {
    pub(super) fn build_reply(&self, option_id: &str) -> Option<(Value, &'static str, String)> {
        let opt = self.options.iter().find(|o| o.id == option_id)?;
        let msg = json!({"id": self.request_id, "result": opt.reply_result});
        Some((msg, opt.outcome, opt.label.clone()))
    }

    pub(super) fn build_cancel(&self) -> Value {
        deny(&json!({"id": self.request_id, "method": self.method}))
    }
}

pub(super) fn matches_request_id(a: &Value, b: &Value) -> bool {
    a == b && !a.is_null()
}

fn acp_option_meta(kind: &str, name: &str) -> (&'static str, &'static str, &'static str, String) {
    match kind {
        "allow_once" => ("allow", "once", "allowed", "允许一次".to_owned()),
        "allow_always" => ("allow", "session", "allowed", "始终允许".to_owned()),
        "reject_once" => ("deny", "once", "denied", "拒绝".to_owned()),
        "reject_always" => ("deny", "session", "denied", "始终拒绝".to_owned()),
        _ => ("deny", "once", "denied", name.to_owned()),
    }
}

pub(super) fn parse_request(msg: &Value, approval_id: &str) -> Option<(Value, PendingApproval)> {
    let request_id = msg.get("id")?.clone();
    if request_id.is_null() {
        return None;
    }
    let method = msg["method"].as_str()?;
    let p = &msg["params"];

    match method {
        "session/request_permission" => {
            let raw_opts = p["options"].as_array()?;
            let mut ui_opts = Vec::new();
            let mut allowed = Vec::new();
            for raw in raw_opts {
                let opt_id = raw["optionId"].as_str()?.trim();
                if opt_id.is_empty() {
                    continue;
                }
                let kind = raw["kind"].as_str().unwrap_or_default();
                let name = raw["name"].as_str().unwrap_or(opt_id);
                let (tone, scope, outcome, label) = acp_option_meta(kind, name);
                allowed.push(AllowedOption {
                    id: opt_id.to_owned(),
                    label: label.clone(),
                    outcome,
                    reply_result: json!({"outcome": {"outcome": "selected", "optionId": opt_id}}),
                });
                ui_opts.push(json!({
                    "id": opt_id,
                    "label": label,
                    "scope": scope,
                    "tone": tone,
                }));
            }
            if allowed.is_empty() {
                return None;
            }
            let tc = &p["toolCall"];
            let title = tc["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("请求执行操作");
            let detail = tc["rawInput"]["command"]
                .as_str()
                .or_else(|| tc["rawInput"]["CommandLine"].as_str())
                .map(str::to_owned)
                .or_else(|| {
                    tc["locations"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|l| l["path"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .filter(|s| !s.is_empty())
                });
            let event = json!({
                "id": approval_id,
                "kind": tc["kind"].as_str().unwrap_or("other"),
                "title": title,
                "detail": detail,
                "options": ui_opts,
            });
            Some((
                event,
                PendingApproval {
                    request_id,
                    method: method.to_owned(),
                    options: allowed,
                },
            ))
        }
        "item/commandExecution/requestApproval" => {
            let cmd = p["command"].as_str().unwrap_or_default();
            let reason = p["reason"].as_str();
            let detail = match (cmd.is_empty(), reason) {
                (false, Some(r)) if !r.is_empty() => Some(format!("{cmd}\n{r}")),
                (false, _) => Some(cmd.to_owned()),
                (true, Some(r)) if !r.is_empty() => Some(r.to_owned()),
                _ => None,
            };
            let allowed = vec![
                AllowedOption {
                    id: "accept".into(),
                    label: "允许一次".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "accept"}),
                },
                AllowedOption {
                    id: "acceptForSession".into(),
                    label: "本会话允许".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "acceptForSession"}),
                },
                AllowedOption {
                    id: "decline".into(),
                    label: "拒绝".into(),
                    outcome: "denied",
                    reply_result: json!({"decision": "decline"}),
                },
            ];
            let ui_opts = vec![
                json!({"id": "accept", "label": "允许一次", "scope": "once", "tone": "allow"}),
                json!({"id": "acceptForSession", "label": "本会话允许", "scope": "session", "tone": "allow"}),
                json!({"id": "decline", "label": "拒绝", "scope": "once", "tone": "deny"}),
            ];
            let event = json!({
                "id": approval_id,
                "kind": "command",
                "title": "允许执行命令",
                "detail": detail,
                "cwd": p["cwd"],
                "options": ui_opts,
            });
            Some((
                event,
                PendingApproval {
                    request_id,
                    method: method.to_owned(),
                    options: allowed,
                },
            ))
        }
        "item/fileChange/requestApproval" => {
            let detail = p["reason"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    p["grantRoot"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|r| format!("请求写入目录：{r}"))
                });
            let allowed = vec![
                AllowedOption {
                    id: "accept".into(),
                    label: "允许一次".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "accept"}),
                },
                AllowedOption {
                    id: "acceptForSession".into(),
                    label: "本会话允许".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "acceptForSession"}),
                },
                AllowedOption {
                    id: "decline".into(),
                    label: "拒绝".into(),
                    outcome: "denied",
                    reply_result: json!({"decision": "decline"}),
                },
            ];
            let ui_opts = vec![
                json!({"id": "accept", "label": "允许一次", "scope": "once", "tone": "allow"}),
                json!({"id": "acceptForSession", "label": "本会话允许", "scope": "session", "tone": "allow"}),
                json!({"id": "decline", "label": "拒绝", "scope": "once", "tone": "deny"}),
            ];
            let event = json!({
                "id": approval_id,
                "kind": "file_change",
                "title": "允许修改文件",
                "detail": detail,
                "options": ui_opts,
            });
            Some((
                event,
                PendingApproval {
                    request_id,
                    method: method.to_owned(),
                    options: allowed,
                },
            ))
        }
        _ => None,
    }
}

pub(super) fn codex_modes() -> Value {
    json!([
        {
            "value": "read-only",
            "name": "只读",
            "description": "仅允许读取，执行命令或修改前询问"
        },
        {
            "value": "on-request",
            "name": "请求批准",
            "description": "工作区内可写，越界操作或联网时询问"
        },
        {
            "value": "auto",
            "name": "帮我批准",
            "description": "仅对检测到的风险操作请求批准"
        },
        {
            "value": "full",
            "name": "完全访问权限",
            "description": "可不受限制地访问网络和本机文件",
            "tone": "danger"
        }
    ])
}

pub(super) fn agy_modes() -> Value {
    json!([
        {
            "value": "ask",
            "name": "请求批准",
            "description": "执行命令前需要你审批"
        },
        {
            "value": "turbo",
            "name": "完全访问权限",
            "description": "自动批准所有命令与工具，不受限制",
            "tone": "danger"
        }
    ])
}

pub(super) fn agy_skip_permissions(mode: Option<&str>) -> bool {
    matches!(mode, Some("turbo"))
}

pub(super) fn codex_mode_params(mode: Option<&str>) -> (&'static str, &'static str, &'static str) {
    match mode.unwrap_or("read-only") {
        "on-request" => ("workspace-write", "on-request", "user"),
        "auto" => ("workspace-write", "on-request", "auto_review"),
        "full" => ("danger-full-access", "never", "user"),
        _ => ("read-only", "on-request", "user"),
    }
}
