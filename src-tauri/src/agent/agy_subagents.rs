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

    fn ended(&self, index: usize, key: &Key) -> bool {
        self.turns
            .get(index)
            .and_then(|t| t.get(key))
            .and_then(Option::as_ref)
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
                if b["kind"] != "subAgent" || b["status"] != "dispatched" {
                    continue;
                }
                if let (Some(role), Some(prompt)) =
                    (b["subAgent"]["role"].as_str(), b["detail"].as_str())
                {
                    if self.ended(i, &(role.to_owned(), prompt.to_owned())) {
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
        if u["name"] == "invoke_subagent" {
            if let (Some(role), Some(prompt)) = (a["Role"].as_str(), a["Prompt"].as_str()) {
                self.active
                    .insert(id.to_owned(), (role.to_owned(), prompt.to_owned()));
            }
        }
        if u["status"] == "failed" {
            self.active.remove(id);
        }
        if u["name"] == "manage_subagents" {
            self.manage.insert(id.to_owned());
        }
        let completed = u["status"] == "completed" && self.manage.remove(id);
        if self.active.is_empty() || !(completed || self.retry) {
            return vec![];
        }
        // ACP 更新可能先于日志落盘，在下次工具事件再核对一次。
        self.retry = completed;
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
        self.active.retain(|id,key| {
            if !ev.ended(ev.turns.len().saturating_sub(1),key) {return true}
            events.push(json!({"activity":{"id":id,"kind":"subAgent","status":"stopped","subAgent":{"state":"stopped"}}}));
            false
        });
        self.evidence = ev;
        events
    }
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
}
