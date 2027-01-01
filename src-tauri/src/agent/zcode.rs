pub(crate) mod index;
pub(crate) mod managed;
#[cfg(test)]
#[path = "zcode/tests.rs"]
mod protocol_tests;
pub(super) mod transcript;
pub(crate) mod v4_subagent;
use super::{locate_cli, resolve_custom_command, spawn_with_proxy, Result, RunOutcome, RunRequest};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::Child,
    time::{timeout, Duration},
};
use transcript::{replay, Stream};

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
    _process: Option<Child>,
    input: Box<dyn tokio::io::AsyncWrite + Send + Unpin>,
    lines: Lines<BufReader<Box<dyn tokio::io::AsyncRead + Send + Unpin>>>,
    seq: u64,
}
impl Client {
    async fn open(cwd: &Path, path: Option<&str>) -> Result<Self> {
        let resolved = locate_cli(ID, path)
            .await
            .map_err(|e| e.message().to_owned())?;
        let (cli, config) = assets(&resolved.path)?;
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
        let input = child.stdin.take().ok_or("ZCode stdin")?;
        let output = child.stdout.take().ok_or("ZCode stdout")?;
        Ok(Self::from_pipes(Some(child), input, output))
    }
    fn from_pipes(
        process: Option<Child>,
        input: impl tokio::io::AsyncWrite + Send + Unpin + 'static,
        output: impl tokio::io::AsyncRead + Send + Unpin + 'static,
    ) -> Self {
        let reader: Box<dyn tokio::io::AsyncRead + Send + Unpin> = Box::new(output);
        Self {
            _process: process,
            input: Box::new(input),
            lines: BufReader::new(reader).lines(),
            seq: 0,
        }
    }
    async fn write(&mut self, msg: Value) -> Result<()> {
        let mut s = msg.to_string();
        s.push('\n');
        self.input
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
            "interaction/requestPermission" => json!({"decision":"deny"}),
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
}
pub(crate) async fn list(cwd: &Path, path: Option<&str>) -> Result<Vec<Value>> {
    let mut c = Client::open(cwd, path).await?;
    // 0.18.4 只有 limit，没有游标；逐步扩大窗口，不能静默截断。
    let mut limit = 512;
    let d = loop {
        let data = c.call("session/list", json!({"limit":limit})).await?;
        if data["sessions"].as_array().is_none_or(|s| s.len() < limit) {
            break data;
        }
        if limit >= 65536 {
            return Err("ZCode 历史超过 65535 条，当前协议无法分页读取完整列表".into());
        }
        limit *= 2;
    };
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
pub(crate) async fn load_subagent(
    cwd: &Path,
    child_id: &str,
    path: Option<&str>,
) -> Result<Value> {
    let mut c = Client::open(cwd, path).await?;
    let d = c
        .call(
            "session/messages",
            json!({"sessionId": child_id, "direction": "forward"}),
        )
        .await?;
    let history = replay(d["messages"].as_array().ok_or("ZCode 子会话消息列表无效")?);
    Ok(history)
}

pub(crate) async fn load(cwd: &Path, id: &str, path: Option<&str>) -> Result<Value> {
    let mut c = Client::open(cwd, path).await?;
    let d = c
        .call(
            "session/messages",
            json!({"sessionId":id,"direction":"forward"}),
        )
        .await?;
    let mut history = replay(d["messages"].as_array().ok_or("ZCode 消息列表无效")?);
    if transcript::agents(&mut history).next().is_some() {
        if let Ok(Ok(data)) = timeout(
            Duration::from_secs(3),
            c.call("session/subagents", json!({"sessionId":id})),
        )
        .await
        {
            transcript::restore_agents(&mut history, &data);
        }
    }
    Ok(history)
}
pub(super) fn model_key(r: &Value) -> Option<String> {
    Some(format!(
        "{}/{}",
        r["providerId"].as_str()?,
        r["modelId"].as_str()?
    ))
}

pub(crate) const DEFAULT_MODE: &str = "guarded";
pub(super) const MODES: [&str; 3] = ["build", DEFAULT_MODE, "yolo"];

pub(crate) fn permission_modes() -> Vec<crate::adapters::PermissionModeDescriptor> {
    MODES
        .into_iter()
        .map(|value| crate::adapters::PermissionModeDescriptor {
            value: value.into(),
            tone: (value == "yolo").then(|| "danger".into()),
        })
        .collect()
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
        json!({"models":models,"model":current,"levels":d["settings"]["thoughtLevel"]["available"],"effort":d["settings"]["thoughtLevel"]["current"],"mode":DEFAULT_MODE,"modes":permission_modes()}),
    )
}

pub(crate) async fn query_catalog(cwd: &Path, path: Option<&str>) -> Result<Value> {
    let mut c = Client::open(cwd, path).await?;
    // 模型及推理档位随会话快照返回，空会话不发消息。
    let d = c
        .call(
            "session/create",
            json!({"workspace":workspace(cwd),"mode":DEFAULT_MODE}),
        )
        .await?;
    let mut result = catalog(&d)?;
    if let Ok(data) = c
        .call(
            "skills/referenceCatalog",
            json!({"workspace":workspace(cwd)}),
        )
        .await
    {
        result["commands"] = json!(skill_commands(&data));
    }
    Ok(result)
}

fn skill_commands(data: &Value) -> Vec<Value> {
    data["skills"].as_array().into_iter().flatten()
        .filter(|s| s["enabled"] == true)
        .filter_map(|s| {
            let name = s["name"].as_str()?.trim();
            let path = s["path"].as_str()?;
            if name.is_empty() || !super::models::is_markdown_skill_path(path) { return None; }
            Some(json!({"name":name,"path":path,"description":s["description"].as_str().unwrap_or_default(),
                "scope":s["scope"],"kind":"skill","source":"protocol"}))
        }).collect()
}

pub(super) fn send_params(id: &str, text: &str, images: &[super::PreparedImage]) -> Value {
    let mut params = json!({"sessionId":id,"content":text});
    if !images.is_empty() {
        params["attachments"] = Value::Array(
            images
                .iter()
                .map(|img| json!({"kind":"image","localPath":img.path,"mimeType":img.mime}))
                .collect(),
        );
    }
    params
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

pub(super) fn workspace(cwd: &Path) -> Value {
    json!({"workspacePath":cwd,"workspaceKey":cwd})
}
pub(crate) async fn run(req: RunRequest<'_>) -> Result<RunOutcome> {
    let client = Client::open(req.cwd, req.manual_path).await?;
    run_client(client, req).await
}
async fn run_client(mut c: Client, mut req: RunRequest<'_>) -> Result<RunOutcome> {
    let requested = match req.prompt.1.get("mode") {
        None | Some(Value::Null) => DEFAULT_MODE,
        Some(Value::String(mode)) if MODES.contains(&mode.as_str()) => mode.as_str(),
        _ => return Err("ZCode 不支持该权限模式".into()),
    };
    let init = async {
        let s = if let Some(id) = req.native {
            c.call(
                "session/resume",
                json!({"sessionId":id,"workspace":workspace(req.cwd)}),
            )
            .await?
        } else {
            c.call(
                "session/create",
                json!({"workspace":workspace(req.cwd),"mode":requested}),
            )
            .await?
        };
        let id = s["session"]["sessionId"]
            .as_str()
            .ok_or("ZCode 未返回会话 ID")?
            .to_owned();
        if req.native.is_some_and(|old| old != id) {
            return Err("ZCode 会话不匹配".to_string());
        }
        if !req.images.is_empty() {
            let selected = req.prompt.1["model"]
                .as_str()
                .filter(|k| !k.is_empty())
                .map(str::to_owned)
                .or_else(|| model_key(&s["settings"]["model"]["current"]));
            let available = &s["settings"]["model"]["available"];
            if !available.as_array().into_iter().flatten().any(|m| {
                selected.is_some()
                    && model_key(&m["ref"]) == selected
                    && m["properties"]["inputFormat"]["supportsImage"] == true
            }) {
                return Err("ZCode 当前模型不支持图片输入".into());
            }
        }
        select_model(&mut c, &id, &s, req.prompt.1).await?;
        let mode = c
            .call("session/setMode", json!({"sessionId":id,"mode":requested}))
            .await?;
        if mode["settings"]["permission"]["mode"] != requested {
            return Err(format!("ZCode 未启用 {requested} 模式"));
        }
        c.call(
            "session/subscribe",
            json!({"sessionId":id,"deliveryKind":"desktop-continuous"}),
        )
        .await?;
        Ok::<_, String>(id)
    };
    let id = tokio::select! {
        biased;
        _=&mut req.stop=>return Ok(RunOutcome::Stopped),
        r=init=>r?,
    };
    // 完整写入一行后再响应取消，避免截断 JSON 或丢掉已受理的会话。
    c.seq += 1;
    let send_id = c.seq;
    let send = json!({
        "id": send_id, "method": "session/send",
        "params": send_params(&id, req.prompt.0, req.images)
    });
    timeout(Duration::from_secs(10), c.write(send))
        .await
        .map_err(|_| "ZCode 写入超时")??;
    let mut callback = Some(req.on_sent);
    let mut bind = || {
        if let Some(cb) = callback.take() {
            cb(&id);
        }
    };
    let mut awaiting_ack = true;
    let deadline = tokio::time::sleep(Duration::from_secs(35));
    tokio::pin!(deadline);
    let mut turn: Option<String> = None;
    let mut pending =
        std::collections::HashMap::<String, (String, super::approval::PendingApproval)>::new();
    let mut resolved_requests = std::collections::HashSet::<String>::new();
    let mut stream = Stream::default();
    let mut seq = 0;
    let mut started_message = None;
    loop {
        let m = tokio::select! {
            biased;
            _ = &mut req.stop => {
                bind();
                for (aid, _) in pending.drain() {
                    let _ = (req.emit)(json!({"approvalResolved":{"id":aid,"outcome":"cancelled","label":"Cancelled"}}));
                }
                let stop = c.call("session/stop", json!({"sessionId":id}));
                timeout(Duration::from_secs(5),stop).await.map_err(|_|"ZCode 未确认停止")??;
                return Ok(RunOutcome::Stopped)
            },
            _ = &mut deadline, if awaiting_ack => {
                bind();
                let stop = c.call("session/stop", json!({"sessionId":id}));
                let _ = timeout(Duration::from_secs(5),stop).await;
                return Err("ZCode 未确认发送".into())
            },
            Some((aid,opt)) = req.approvals.recv() => {
                if let Some((rid,entry)) = pending.remove(&aid) {
                    let (msg,outcome,kind,label) = entry.build_reply(&opt).ok_or("无效的审批选项")?;
                    if !rid.is_empty() {
                        resolved_requests.insert(rid);
                    }
                    c.write(msg).await?;
                    (req.emit)(json!({"approvalResolved":{
                        "id":aid,"outcome":outcome,"selectedKind":kind,"label":label
                    }}))?;
                }
                continue
            },
            m = c.next() => m?
        };
        if m.get("method").is_none() {
            if m["id"] == send_id && awaiting_ack {
                if m["result"]["accepted"] != true {
                    return Err(m["error"]["message"]
                        .as_str()
                        .unwrap_or("ZCode 未受理请求")
                        .into());
                }
                bind();
                awaiting_ack = false;
                (req.emit)(json!({"phase":"generating"}))?;
            }
            continue;
        }
        let e = &m["params"];
        if m.get("id").is_some() {
            if m["method"] == "interaction/requestPermission"
                && e["sessionId"] == id
                && turn.as_deref().is_none_or(|t| e["turnId"] == t)
            {
                let rid = e["requestId"].as_str().unwrap_or_default();
                if !rid.is_empty() && resolved_requests.contains(rid) {
                    // 忽略已答复或已结算请求在管道中滞留的 reannounce，避免覆盖原决策或重新弹窗。
                    continue;
                }
                let existing = (!rid.is_empty())
                    .then(|| {
                        pending
                            .iter()
                            .find(|(_, (r, _))| r == rid)
                            .map(|(a, _)| a.clone())
                    })
                    .flatten();
                if let Some(aid) = existing {
                    if let Some((_, entry)) = super::approval::parse_request(&m, &aid) {
                        if let Some(slot) = pending.get_mut(&aid) {
                            slot.1 = entry;
                        }
                        continue;
                    }
                } else {
                    seq += 1;
                    let aid = format!("a{seq}");
                    if let Some((event, entry)) = super::approval::parse_request(&m, &aid) {
                        pending.insert(aid, (rid.into(), entry));
                        (req.emit)(json!({"approval":event}))?;
                        continue;
                    }
                }
            }
            c.respond(&m).await?;
            continue;
        }
        if m["method"] != "session/event" || e["sessionId"] != id {
            continue;
        }
        if e["type"] == "turn.started" && turn.is_none() && e["turnId"].is_string() {
            turn = e["turnId"].as_str().map(str::to_owned);
            started_message = e["payload"]["messageId"].as_str().map(str::to_owned);
            bind();
            awaiting_ack = false;
        }
        if e["type"] == "session.updated"
            && turn
                .as_deref()
                .is_some_and(|t| e["turnId"].is_null() || e["turnId"] == t)
        {
            if let Some(event) = stream.job(&e["payload"]) {
                (req.emit)(event)?;
            }
        }
        if turn.as_deref().is_none_or(|t| e["turnId"] != t) {
            continue;
        }
        for event in stream.update(e) {
            (req.emit)(event)?
        }
        match e["type"].as_str() {
            Some("permission.resolved") => {
                if let Some(rid) = e["payload"]["requestId"].as_str().filter(|s| !s.is_empty()) {
                    resolved_requests.insert(rid.to_owned());
                    let matched: Vec<String> = pending
                        .iter()
                        .filter(|(_, (r, _))| r == rid)
                        .map(|(a, _)| a.clone())
                        .collect();
                    for aid in matched {
                        pending.remove(&aid);
                        (req.emit)(json!({"approvalResolved":{"id":aid,"outcome":"expired","label":"Expired"}}))?;
                    }
                }
            }
            Some("turn.completed" | "turn.failed") => {
                if let Some(event) = stream.close() {
                    (req.emit)(event)?
                }
                // 快照覆盖增量，包含工具结果、恢复后替换或撤回的正文。只采用本轮消息。
                if let Some(mid) = started_message {
                    let result = timeout(
                        Duration::from_secs(5),
                        c.call(
                            "session/messages",
                            json!({"sessionId":id,"direction":"forward","afterMessageId":mid}),
                        ),
                    )
                    .await;
                    if let Ok(Ok(d)) = result {
                        if let Some(ms) = d["messages"].as_array() {
                            if let Some(mut snapshot) = transcript::final_blocks(ms) {
                                if let Some(blocks) = snapshot["transcriptBlocks"].as_array_mut() {
                                    stream.reconcile(blocks);
                                }
                                (req.emit)(snapshot)?;
                            }
                        }
                    }
                }
                if e["type"] == "turn.failed" {
                    return Err(e["payload"]["error"]["message"]
                        .as_str()
                        .unwrap_or("ZCode 请求失败")
                        .into());
                }
                return Ok(RunOutcome::Completed);
            }
            Some("turn.cancelled" | "turn.stopped" | "turn.interrupted") => {
                return Ok(RunOutcome::Stopped)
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
        let native = std::sync::Mutex::new(None::<String>);
        let output = std::sync::Mutex::new(String::new());
        let snapshot = std::sync::Mutex::new(String::new());
        let (_stop, stop) = tokio::sync::oneshot::channel();
        let (_approval, approvals) = tokio::sync::mpsc::channel(1);
        let (_steer, steering) = tokio::sync::mpsc::channel(1);
        let req = RunRequest {
            cwd,
            native: None,
            app_data_dir: None,
            manual_path: None,
            prompt: ("Do not use tools. Reply only CREEL-645.", &choice),
            images: &[],
            stop,
            approvals,
            steering,
            on_sent: Box::new(|id| {
                *native.lock().unwrap() = Some(id.to_owned());
            }),
            emit: Box::new(|v| {
                if let Some(s) = v["delta"].as_str() {
                    output.lock().unwrap().push_str(s);
                }
                if let Some(blocks) = v["transcriptBlocks"].as_array() {
                    *snapshot.lock().unwrap() = blocks.iter().filter_map(Value::as_str).collect();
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
        assert!(snapshot.lock().unwrap().contains("CREEL-645"));
        let id = native.into_inner().unwrap().unwrap();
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
    fn attachments_and_enabled_skills() {
        let path = std::env::temp_dir().join("SKILL.md");
        let items = skill_commands(
            &json!({"skills":[{"enabled":true,"name":"demo","path":path},{"enabled":false,"name":"off","path":path}]}),
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["name"], "demo");
        assert!(send_params("a", "text", &[]).get("attachments").is_none());
        let p = send_params(
            "a",
            "",
            &[super::super::PreparedImage {
                path: "a.png".into(),
                mime: "image/png".into(),
                base64: None,
            }],
        );
        assert_eq!(p["attachments"][0]["localPath"], "a.png");
    }
    #[test]
    fn permissions_preserve_runtime_ids() {
        let mut m = json!({"id":42,"method":"interaction/requestPermission","params":{"options":[{"kind":"allow_once","optionId":"allow_once"},{"kind":"allow_always","optionId":"allow_project"},{"kind":"deny","optionId":"deny"}]}});
        let (a, p) = super::super::approval::parse_request(&m, "1").unwrap();
        assert_eq!(a["options"].as_array().unwrap().len(), 2);
        assert!(p.build_reply("allow_project").is_none());
        for (id, decision) in [("allow_once", "allow"), ("deny", "deny")] {
            assert_eq!(
                p.build_reply(id).unwrap().0["result"],
                json!({"decision":decision})
            )
        }
        m["params"]["options"][0]["kind"] = json!("allow_always");
        assert!(super::super::approval::parse_request(&m, "1").is_none());
    }
    #[test]
    fn stream_preserves_spaces() {
        let mut s = Stream::default();
        assert_eq!(
            s.update(
                &json!({"type":"model.streaming","payload":{"kind":"text_delta","delta":" "}})
            )[0]["delta"],
            " "
        );
        assert!(s
            .update(
                &json!({"type":"model.streaming","payload":{"kind":"tool_input_delta","delta":"x"}})
            )
            .is_empty());
    }
}
