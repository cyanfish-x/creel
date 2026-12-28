use super::{executable, resolve_custom_command, spawn_with_proxy, Result, RunOutcome, RunRequest};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout},
    time::{timeout, Duration},
};

const ID: &str = "zcode-desktop";
pub(crate) fn assets(exe: &Path) -> Result<(PathBuf, PathBuf)> {
    let root = exe.parent().ok_or("ZCode 安装目录无效")?.join("resources");
    let cli = root.join("glm/zcode.cjs");
    let config = root.join("config/provider/zcode-builtin.json");
    if !cli.is_file() || !config.is_file() {
        return Err("缺少 ZCode 内置 CLI 或模型配置".into());
    }
    Ok((cli, config))
}
pub(crate) fn node() -> Result<PathBuf> {
    resolve_custom_command(if cfg!(windows) { "node.exe" } else { "node" })
        .filter(|p| p.is_absolute())
        .ok_or_else(|| "ZCode 需要 Node.js".into())
}
struct Client {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    seq: u64,
    events: std::collections::VecDeque<Value>,
}
impl Client {
    fn open(cwd: &Path, path: Option<&str>) -> Result<Self> {
        let (cli, config) = assets(&executable(ID, path)?)?;
        let mut child = spawn_with_proxy(
            &node()?,
            &[
                cli.to_str().ok_or("CLI path")?,
                "app-server",
                "--stdio",
                "--surface",
                "desktop",
            ],
            cwd,
            &[(
                "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE",
                config.to_str().ok_or("Provider path")?,
            )],
        )?;
        let lines = BufReader::new(child.stdout.take().ok_or("ZCode stdout")?).lines();
        Ok(Self {
            child,
            lines,
            seq: 0,
            events: Default::default(),
        })
    }
    async fn write(&mut self, msg: Value) -> Result<()> {
        let mut s = msg.to_string();
        s.push('\n');
        self.child
            .stdin
            .as_mut()
            .ok_or("ZCode stdin")?
            .write_all(s.as_bytes())
            .await
            .map_err(|e| e.to_string())
    }
    async fn next(&mut self) -> Result<Value> {
        let s = self
            .lines
            .next_line()
            .await
            .map_err(|e| e.to_string())?
            .ok_or("ZCode 服务已退出")?;
        serde_json::from_str(&s).map_err(|_| "ZCode 消息格式无效".into())
    }
    async fn respond(&mut self, m: &Value) -> Result<()> {
        let id = &m["id"];
        let result = match m["method"].as_str().unwrap_or_default() {
            "session/requestRuntimePreferences" => json!({"nativeSearchEnhancementsEnabled":false}),
            "session/readReplyLanguage" | "interaction/requestOfficialMcpAuthHeaders" => json!({}),
            "interaction/requestPermission" => json!({"optionId":"deny"}),
            _ => return self
                .write(
                    json!({"id":id,"error":{"code":-32601,"message":"Unsupported client request"}}),
                )
                .await,
        };
        self.write(json!({"id":id,"result":result})).await
    }
    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        timeout(Duration::from_secs(35), async {
            self.seq += 1;
            self.write(json!({"id":self.seq,"method":method,"params":params}))
                .await?;
            loop {
                let m = self.next().await?;
                if m.get("method").is_some() {
                    if m.get("id").is_some() {
                        self.respond(&m).await?
                    } else if m["method"] == "session/event" {
                        self.events.push_back(m)
                    }
                } else if m["id"] == self.seq {
                    if let Some(e) = m.get("error") {
                        return Err(format!(
                            "ZCode {method}: {}",
                            e["message"].as_str().unwrap_or("请求失败")
                        ));
                    }
                    return m
                        .get("result")
                        .cloned()
                        .ok_or_else(|| format!("ZCode {method}: 缺少结果"));
                }
            }
        })
        .await
        .map_err(|_| format!("ZCode {method} 超时"))?
    }
    async fn event(&mut self) -> Result<Value> {
        if let Some(m) = self.events.pop_front() {
            Ok(m)
        } else {
            self.next().await
        }
    }
}
pub(crate) async fn list(cwd: &Path, path: Option<&str>) -> Result<Vec<Value>> {
    let mut c = Client::open(cwd, path)?;
    let d = c.call("session/list", json!({"limit":10000})).await?;
    let sessions = d["sessions"].as_array().ok_or("ZCode 会话列表无效")?;
    Ok(sessions
        .iter()
        .filter_map(|x| {
            let id = x["sessionId"].as_str()?;
            let cwd = x["workspace"]["workspacePath"].as_str()?;
            Some(json!({
                "agent": ID, "source": "zcode_desktop", "nativeId": id,
                "cwd": cwd, "title": x["title"].as_str().unwrap_or_default(),
                "updatedAt": x["updatedAt"]
            }))
        })
        .collect())
}
fn replay(messages: &[Value]) -> Value {
    let mut turns = Vec::<Value>::new();
    for m in messages {
        let text = m["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["type"] == "text" && p["synthetic"] != true)
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            continue;
        }
        match m["info"]["role"].as_str() {
            Some("user") => turns.push(json!({"question":text,"reply":"","notice":"","blocks":[]})),
            Some("assistant") => {
                if let Some(t) = turns.last_mut() {
                    let reply = format!("{}{}", t["reply"].as_str().unwrap_or_default(), text);
                    t["reply"] = json!(reply);
                    t["blocks"] = json!([reply]);
                }
            }
            _ => {}
        }
    }
    json!({"turns":turns})
}
pub(crate) async fn load(cwd: &Path, id: &str, path: Option<&str>) -> Result<Value> {
    let mut c = Client::open(cwd, path)?;
    let d = c
        .call(
            "session/messages",
            json!({"sessionId":id,"direction":"forward"}),
        )
        .await?;
    Ok(replay(
        d["messages"].as_array().ok_or("ZCode 消息列表无效")?,
    ))
}
fn model_key(r: &Value) -> Option<String> {
    Some(format!(
        "{}/{}",
        r["providerId"].as_str()?,
        r["modelId"].as_str()?
    ))
}

fn catalog(d: &Value) -> Result<Value> {
    let m = &d["settings"]["model"];
    let current = model_key(&m["current"]).ok_or("ZCode 未设置默认模型")?;
    let mut models = vec![];
    for a in m["available"].as_array().ok_or("ZCode 未提供模型列表")? {
        let Some(key) = model_key(&a["ref"]) else {
            continue;
        };
        let levels = a["reasoning"]["levels"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let selected = key == current;
        let effort = if selected {
            &d["settings"]["thoughtLevel"]["current"]
        } else {
            &a["reasoning"]["defaultLevel"]
        };
        models.push(json!({"value":key,"name":a["label"],"default":selected,"levels":levels,"effort":effort}));
    }
    if models.is_empty() {
        return Err("ZCode 没有可用模型".into());
    }
    Ok(
        json!({"models":models,"model":current,"levels":d["settings"]["thoughtLevel"]["available"],"effort":d["settings"]["thoughtLevel"]["current"],"mode":"guarded","modes":[{"value":"guarded","name":"Guarded"}]}),
    )
}

pub(crate) async fn query_catalog(cwd: &Path, path: Option<&str>) -> Result<Value> {
    let mut c = Client::open(cwd, path)?;
    // 模型及推理档位随会话快照返回，空会话不发消息。
    let d = c
        .call(
            "session/create",
            json!({"workspace":workspace(cwd),"mode":"guarded"}),
        )
        .await?;
    catalog(&d)
}

async fn select_model(c: &mut Client, id: &str, s: &Value, choice: &Value) -> Result<()> {
    let Some(key) = choice["model"].as_str().filter(|k| !k.is_empty()) else {
        return Ok(());
    };
    let entry = s["settings"]["model"]["available"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| model_key(&a["ref"]).as_deref() == Some(key))
        .ok_or("ZCode 所选模型已不可用")?;
    let mut model = entry["ref"].clone();
    let effort = choice["effort"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| entry["reasoning"]["defaultLevel"].as_str());
    if let Some(level) = effort {
        model["options"] = json!({"reasoningLevel":level});
    }
    let state = c
        .call("session/setModel", json!({"sessionId":id,"model":model}))
        .await?;
    if model_key(&state["settings"]["model"]["current"]).as_deref() != Some(key)
        || effort.is_some_and(|v| state["settings"]["thoughtLevel"]["current"] != v)
    {
        return Err("ZCode 模型或推理档位切换未生效".into());
    }
    Ok(())
}

fn workspace(cwd: &Path) -> Value {
    json!({"workspacePath":cwd,"workspaceKey":cwd})
}
fn stream(e: &Value) -> Option<Value> {
    let p = &e["payload"];
    let delta = p["delta"].as_str().filter(|s| !s.is_empty())?;
    match p["kind"].as_str()? {
        "text_delta" => Some(json!({"delta":delta})),
        "reasoning_delta" => Some(
            json!({"activity":{"kind":"reasoning","id":p["partId"].as_str().unwrap_or("thought"),"append":delta,"status":"in_progress"}}),
        ),
        _ => None,
    }
}

fn approval(p: &Value, id: &str) -> Option<Value> {
    let opts = p["options"].as_array()?;
    let mut options = vec![];
    for (key, kind, tone, label) in [
        ("allowOnce", "allow_once", "allow", "Allow once"),
        ("deny", "reject_once", "deny", "Deny"),
    ] {
        if opts.iter().any(|o| o["optionId"] == key) {
            options.push(json!({"id":key,"kind":kind,"tone":tone,"scope":"once","label":label}))
        }
    }
    if options.len() != 2 {
        return None;
    }
    Some(
        json!({"id":id,"kind":"other","title":p["toolName"].as_str().unwrap_or("ZCode"),"detail":p["input"].to_string(),"options":options}),
    )
}
pub(crate) async fn run(mut req: RunRequest<'_>) -> Result<RunOutcome> {
    if !req.images.is_empty() {
        return Err("ZCode 暂不支持图片".into());
    }
    let mut c = Client::open(req.cwd, req.manual_path)?;
    let init = async {
        let s = if let Some(id) = req.native.as_ref() {
            c.call(
                "session/resume",
                json!({"sessionId":id,"workspace":workspace(req.cwd)}),
            )
            .await?
        } else {
            c.call(
                "session/create",
                json!({"workspace":workspace(req.cwd),"mode":"guarded"}),
            )
            .await?
        };
        let id = s["session"]["sessionId"]
            .as_str()
            .ok_or("ZCode 未返回会话 ID")?
            .to_owned();
        if req.native.as_ref().is_some_and(|old| old != &id) {
            return Err("ZCode 会话不匹配".to_string());
        }
        select_model(&mut c, &id, &s, req.prompt.1).await?;
        let mode = c
            .call("session/setMode", json!({"sessionId":id,"mode":"guarded"}))
            .await?;
        if mode["settings"]["permission"]["mode"] != "guarded" {
            return Err("ZCode 未启用 guarded 模式".to_string());
        }
        c.call(
            "session/subscribe",
            json!({"sessionId":id,"deliveryKind":"desktop-continuous"}),
        )
        .await?;
        c.events.clear();
        let ack = c
            .call(
                "session/send",
                json!({"sessionId":id,"content":req.prompt.0}),
            )
            .await?;
        if ack["accepted"] != true {
            return Err("ZCode 未受理请求".into());
        }
        Ok::<_, String>(id)
    };
    let id = tokio::select! {
        _ = &mut req.stop => return Ok(RunOutcome::Stopped),
        result = init => result?,
    };
    *req.native = Some(id.clone());
    (req.on_sent)(&id);
    (req.emit)(json!({"phase":"generating"}))?;
    let mut turn = None;
    let mut pending = std::collections::HashMap::<String, Value>::new();
    let mut seq = 0;
    loop {
        let m = tokio::select! {
            _ = &mut req.stop => {
                let stop = c.call("session/stop", json!({"sessionId":id}));
                let _ = timeout(Duration::from_secs(3), stop).await;
                return Ok(RunOutcome::Stopped)
            },
            Some((aid, opt)) = req.approvals.recv() => {
                if let Some(rid) = pending.remove(&aid) {
                    let (option, outcome, label) = if opt == "allowOnce" {
                        ("allowOnce", "allowed", "Allow once")
                    } else {
                        ("deny", "denied", "Deny")
                    };
                    c.write(json!({"id":rid,"result":{"optionId":option}})).await?;
                    (req.emit)(json!({"approvalResolved":{"id":aid,"outcome":outcome,"label":label}}))?;
                }
                continue
            },
            m = c.event() => m?
        };
        let e = &m["params"];
        if m.get("id").is_some() {
            if m["method"] == "interaction/requestPermission" && e["sessionId"] == id {
                seq += 1;
                let aid = format!("a{seq}");
                if let Some(a) = approval(e, &aid) {
                    pending.insert(aid, m["id"].clone());
                    (req.emit)(json!({"approval":a}))?;
                    continue;
                }
            }
            c.respond(&m).await?;
            continue;
        }
        if m["method"] != "session/event" || e["sessionId"] != id {
            continue;
        }
        if e["type"] == "turn.started" {
            turn = Some(e["turnId"].clone())
        }
        if turn.as_ref().is_none_or(|t| *t != e["turnId"]) {
            continue;
        }
        match e["type"].as_str() {
            Some("model.streaming") => {
                if let Some(event) = stream(e) {
                    (req.emit)(event)?
                }
            }
            Some("turn.completed") => return Ok(RunOutcome::Completed),
            Some("turn.cancelled" | "turn.stopped" | "turn.interrupted") => {
                return Ok(RunOutcome::Stopped)
            }
            Some("turn.failed" | "turn.error") => {
                return Err("ZCode 请求失败，请检查桌面端登录状态与模型配置".into())
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "使用本机 ZCode 默认模型，消耗账户额度并创建原生会话"]
    async fn live_zcode_roundtrip() {
        let folder = tempfile::tempdir().unwrap();
        let cwd = folder.path();
        let choice = query_catalog(cwd, None).await.unwrap();
        let mut native = None;
        let output = std::sync::Mutex::new(String::new());
        let (_stop, stop) = tokio::sync::oneshot::channel();
        let (_approval, approvals) = tokio::sync::mpsc::channel(1);
        let (_steer, steering) = tokio::sync::mpsc::channel(1);
        let req = RunRequest {
            cwd,
            native: &mut native,
            app_data_dir: None,
            manual_path: None,
            prompt: ("Do not use tools. Reply only CREEL-645.", &choice),
            images: &[],
            stop,
            approvals,
            steering,
            on_sent: Box::new(|_| {}),
            emit: Box::new(|v| {
                if let Some(s) = v["delta"].as_str() {
                    output.lock().unwrap().push_str(s);
                }
                Ok(())
            }),
        };
        assert_eq!(
            timeout(Duration::from_secs(120), run(req))
                .await
                .unwrap()
                .unwrap(),
            RunOutcome::Completed
        );
        assert!(output.lock().unwrap().contains("CREEL-645"));
        let id = native.unwrap();
        let history = load(cwd, &id, None).await.unwrap();
        assert!(history["turns"][0]["reply"]
            .as_str()
            .unwrap()
            .contains("CREEL-645"));
        assert!(list(cwd, None)
            .await
            .unwrap()
            .iter()
            .any(|s| s["nativeId"] == id));
    }
    #[test]
    fn replay_merges_text_without_reasoning() {
        let r = replay(&[
            json!({"info":{"role":"user"},"parts":[{"type":"text","text":"hi"}]}),
            json!({"info":{"role":"assistant"},"parts":[{"type":"reasoning","text":"hidden"},{"type":"text","text":"ok"}]}),
        ]);
        assert_eq!(r["turns"][0]["reply"], "ok");
    }
    #[test]
    fn permission_requires_explicit_once_and_deny() {
        assert!(approval(&json!({"options":[{"optionId":"allowAlways"}]}), "1").is_none());
        let a=approval(&json!({"options":[{"optionId":"allowOnce"},{"optionId":"deny"},{"optionId":"allowAlways"}]}),"1").unwrap();
        assert_eq!(a["options"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn stream_preserves_spaces() {
        assert_eq!(
            stream(&json!({"payload":{"kind":"text_delta","delta":" "}})).unwrap()["delta"],
            " "
        );
        assert!(stream(&json!({"payload":{"kind":"tool_input_delta","delta":"x"}})).is_none());
    }
}
