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
    kind: &'static str,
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
    pub(super) fn build_reply(
        &self,
        option_id: &str,
    ) -> Option<(Value, &'static str, &'static str, String)> {
        let opt = self.options.iter().find(|o| o.id == option_id)?;
        let msg = json!({"id": self.request_id, "result": opt.reply_result});
        Some((msg, opt.outcome, opt.kind, opt.label.clone()))
    }

    pub(super) fn build_cancel(&self) -> Value {
        deny(&json!({"id": self.request_id, "method": self.method}))
    }
}

pub(super) fn matches_request_id(a: &Value, b: &Value) -> bool {
    a == b && !a.is_null()
}

fn acp_option_meta(
    kind: &str,
    name: &str,
) -> (&'static str, &'static str, &'static str, &'static str, String) {
    match kind {
        "allow_once" => ("allow", "once", "allowed", "allow_once", "Allow once".to_owned()),
        "allow_always" => (
            "allow",
            "session",
            "allowed",
            "allow_always",
            "Always allow".to_owned(),
        ),
        "reject_once" => ("deny", "once", "denied", "reject_once", "Decline".to_owned()),
        "reject_always" => (
            "deny",
            "session",
            "denied",
            "reject_always",
            "Always decline".to_owned(),
        ),
        _ => ("deny", "once", "denied", "reject_once", name.to_owned()),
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
        "interaction/requestPermission" => {
            let raw = p["options"].as_array()?;
            let mut allowed = Vec::new();
            let mut ui = Vec::new();
            for (kind, norm, tone, outcome, label) in [
                ("allow_once","allow_once","allow","allowed","Allow once"),
                ("deny","reject_once","deny","denied","Deny")
            ] {
                let mut matches = raw.iter().filter(|v| v["kind"] == kind);
                let opt = matches.next()?;
                let id = opt["optionId"].as_str().filter(|s| !s.is_empty())?;
                if matches.next().is_some() || raw.iter().filter(|v|v["optionId"]==id).count()!=1 {return None}
                ui.push(json!({"id":id,"kind":norm,"tone":tone,"scope":"once","label":label}));
                allowed.push(AllowedOption{id:id.to_owned(),kind:norm,label:label.into(),outcome,
                    reply_result:json!({"decision":if kind == "allow_once" { "allow" } else { "deny" }})});
            }
            let event=json!({"id":approval_id,"kind":"other","title":p["toolName"].as_str().unwrap_or("ZCode"),
                "detail":p["input"].to_string(),"options":ui});
            Some((event,PendingApproval{request_id,method:method.into(),options:allowed}))
        }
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
                let (tone, scope, outcome, norm_kind, label) = acp_option_meta(kind, name);
                allowed.push(AllowedOption {
                    id: opt_id.to_owned(),
                    kind: norm_kind,
                    label: label.clone(),
                    outcome,
                    reply_result: json!({"outcome": {"outcome": "selected", "optionId": opt_id}}),
                });
                ui_opts.push(json!({
                    "id": opt_id,
                    "kind": norm_kind,
                    "label": label,
                    "scope": scope,
                    "tone": tone,
                }));
            }
            if allowed.is_empty() {
                return None;
            }
            let tc = &p["toolCall"];
            let raw_title = tc["title"].as_str().filter(|s| !s.is_empty());
            let title = raw_title.unwrap_or("Permission requested");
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
            let mut event = json!({
                "id": approval_id,
                "kind": tc["kind"].as_str().unwrap_or("other"),
                "title": title,
                "detail": detail,
                "options": ui_opts,
            });
            if raw_title.is_none() {
                event["titleKey"] = json!("operation");
            }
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
                    kind: "allow_once",
                    label: "Allow once".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "accept"}),
                },
                AllowedOption {
                    id: "acceptForSession".into(),
                    kind: "allow_session",
                    label: "Allow for session".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "acceptForSession"}),
                },
                AllowedOption {
                    id: "decline".into(),
                    kind: "reject_once",
                    label: "Decline".into(),
                    outcome: "denied",
                    reply_result: json!({"decision": "decline"}),
                },
            ];
            let ui_opts = vec![
                json!({"id": "accept", "kind": "allow_once", "label": "Allow once", "scope": "once", "tone": "allow"}),
                json!({"id": "acceptForSession", "kind": "allow_session", "label": "Allow for session", "scope": "session", "tone": "allow"}),
                json!({"id": "decline", "kind": "reject_once", "label": "Decline", "scope": "once", "tone": "deny"}),
            ];
            let event = json!({
                "id": approval_id,
                "kind": "command",
                "titleKey": "command",
                "title": "Allow command execution",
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
                .map(str::to_owned);
            let grant_root = p["grantRoot"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let allowed = vec![
                AllowedOption {
                    id: "accept".into(),
                    kind: "allow_once",
                    label: "Allow once".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "accept"}),
                },
                AllowedOption {
                    id: "acceptForSession".into(),
                    kind: "allow_session",
                    label: "Allow for session".into(),
                    outcome: "allowed",
                    reply_result: json!({"decision": "acceptForSession"}),
                },
                AllowedOption {
                    id: "decline".into(),
                    kind: "reject_once",
                    label: "Decline".into(),
                    outcome: "denied",
                    reply_result: json!({"decision": "decline"}),
                },
            ];
            let ui_opts = vec![
                json!({"id": "accept", "kind": "allow_once", "label": "Allow once", "scope": "once", "tone": "allow"}),
                json!({"id": "acceptForSession", "kind": "allow_session", "label": "Allow for session", "scope": "session", "tone": "allow"}),
                json!({"id": "decline", "kind": "reject_once", "label": "Decline", "scope": "once", "tone": "deny"}),
            ];
            let mut event = json!({
                "id": approval_id,
                "kind": "file_change",
                "titleKey": "file_change",
                "title": "Allow file changes",
                "detail": detail,
                "options": ui_opts,
            });
            if let Some(root) = grant_root {
                event["grantRoot"] = json!(root);
            }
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
            "name": "Read-only",
            "description": "Read-only access; asks before running commands or editing files"
        },
        {
            "value": "on-request",
            "name": "Ask for approval",
            "description": "Writable inside workspace; asks before out-of-bounds actions or network access"
        },
        {
            "value": "auto",
            "name": "Auto-approve",
            "description": "Only asks for approval on detected risky operations"
        },
        {
            "value": "full",
            "name": "Full access",
            "description": "Unrestricted access to network and local files",
            "tone": "danger"
        }
    ])
}

pub(super) fn agy_modes() -> Value {
    json!([
        {
            "value": "ask",
            "name": "Ask for approval",
            "description": "Requires your approval before executing commands"
        },
        {
            "value": "turbo",
            "name": "Full access",
            "description": "Automatically approves all commands and tools without restriction",
            "tone": "danger"
        }
    ])
}

pub(crate) fn agy_skip_permissions(mode: Option<&str>) -> bool {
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
