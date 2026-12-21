use serde_json::{json, Value};
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    sync::oneshot,
    time::timeout,
};

type Result<T> = std::result::Result<T, String>;

fn executable(name: &str) -> Result<PathBuf> {
    let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    if name == "agy" {
        if let Some(root) = env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(root).join("agy/bin"));
        }
    }
    for dir in dirs {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if name == "codex" {
            let npm=dir.join("node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe");
            if npm.is_file() {
                return Ok(npm);
            }
        }
        let path = dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(format!("找不到 {name}，请检查 CLI 安装路径"))
}

async fn write(stdin: &mut ChildStdin, mut msg: Value) -> Result<()> {
    msg["jsonrpc"] = json!("2.0");
    let mut bytes = msg.to_string().into_bytes();
    bytes.push(b'\n');
    stdin.write_all(&bytes).await.map_err(|e| e.to_string())
}

fn session(agy: bool, cwd: &Path, old: &Option<String>) -> Value {
    let (method, mut params) = if agy {
        (
            if old.is_some() {
                "session/load"
            } else {
                "session/new"
            },
            json!({"cwd":cwd,"mcpServers":[]}),
        )
    } else {
        (
            if old.is_some() {
                "thread/resume"
            } else {
                "thread/start"
            },
            json!({"cwd":cwd,"sandbox":"read-only","approvalPolicy":"on-request"}),
        )
    };
    if let Some(id) = old {
        params[if agy { "sessionId" } else { "threadId" }] = json!(id);
    }
    json!({"id":2,"method":method,"params":params})
}

fn deny(msg: &Value) -> Value {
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

fn delta(msg: &Value) -> Option<&str> {
    match msg["method"].as_str()? {
        "item/agentMessage/delta" => msg["params"]["delta"].as_str(),
        "session/update" if msg["params"]["update"]["sessionUpdate"] == "agent_message_chunk" => {
            msg["params"]["update"]["content"]["text"].as_str()
        }
        _ => None,
    }
}

pub async fn run(
    name: &str,
    cwd: &Path,
    native: &mut Option<String>,
    text: &str,
    stop: oneshot::Receiver<()>,
    emit: impl Fn(Value) -> Result<()>,
) -> Result<()> {
    let agy = match name {
        "agy" => true,
        "codex" => false,
        _ => return Err("未知助手".into()),
    };
    let mut cmd = Command::new(executable(name)?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .args(if agy {
            &["acp"][..]
        } else {
            &["app-server", "--stdio"][..]
        })
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let info = json!({"name":"creel","version":env!("CARGO_PKG_VERSION")});
    let init = if agy {
        json!({"protocolVersion":1,"clientInfo":info,"clientCapabilities":{}})
    } else {
        json!({"clientInfo":info})
    };
    write(
        &mut input,
        json!({"id":1,"method":"initialize","params":init}),
    )
    .await?;
    let mut sent = false;
    let mut turn = None;
    let mut stopping = false;
    let mut stop = stop;
    let mut interrupted = false;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let outcome = loop {
        let next = tokio::select! {
            _=&mut stop,if !stopping=>{
                stopping=true;
                if !sent{break Err("已停止".into())}
                deadline=tokio::time::Instant::now()+Duration::from_secs(12);
                None
            }
            _=tokio::time::sleep_until(deadline),if !sent||stopping=>{
                break Err(if stopping{"未确认停止，请检查原生会话"}else{"连接超时，请检查 CLI 登录状态"}.into())
            }
            line=lines.next_line()=>Some(line),
        };
        if let Some(line) = next {
            let Some(line) = line.map_err(|e| e.to_string())? else {
                break Err(format!("{name} 已断开，请检查 CLI 版本和登录状态"));
            };
            let msg: Value = serde_json::from_str(&line).map_err(|_| "CLI 返回无效 JSON")?;
            let method = msg["method"].as_str().unwrap_or_default();
            if !method.is_empty() && msg.get("id").is_some() {
                write(&mut input, deny(&msg)).await?;
                emit(json!({"notice":format!("未授权，已拒绝 {method}")}))?;
                continue;
            }
            if let Some(e) = msg["error"]["message"].as_str() {
                break Err(e.to_owned());
            }
            let result = &msg["result"];
            match msg["id"].as_u64() {
                Some(1) => {
                    if !agy {
                        write(&mut input, json!({"method":"initialized"})).await?;
                    }
                    write(&mut input, session(agy, cwd, native)).await?;
                }
                Some(2) => {
                    let id = if agy {
                        &result["sessionId"]
                    } else {
                        &result["thread"]["id"]
                    };
                    *native = Some(id.as_str().ok_or("缺少原生会话 ID")?.to_owned());
                    let part = json!([{"type":"text","text":text}]);
                    let req = if agy {
                        json!({"id":3,"method":"session/prompt","params":{"sessionId":id,"prompt":part}})
                    } else {
                        json!({"id":3,"method":"turn/start","params":{"threadId":id,"input":part}})
                    };
                    write(&mut input, req).await?;
                    sent = true;
                    emit(json!({"notice":"生成中"}))?;
                }
                Some(3) if agy => {
                    break match result["stopReason"].as_str() {
                        Some("end_turn") => Ok(()),
                        Some("cancelled") => Err("已停止".into()),
                        _ => Err(format!("生成结束 · {}", result["stopReason"])),
                    }
                }
                _ if sent => {
                    if let Some(s) = delta(&msg) {
                        emit(json!({"delta":s}))?;
                    }
                    match method {
                        "turn/started" => {
                            turn = msg["params"]["turn"]["id"].as_str().map(str::to_owned)
                        }
                        "turn/completed" => {
                            let t = &msg["params"]["turn"];
                            break match t["status"].as_str() {
                                Some("completed") => Ok(()),
                                Some("interrupted") => Err("已停止".into()),
                                _ => Err(t["error"]["message"]
                                    .as_str()
                                    .unwrap_or("生成失败")
                                    .to_owned()),
                            };
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        // Codex 在 turn/started 前可能拒绝中断，先记住用户意图。
        if stopping && !interrupted && (agy || turn.is_some()) {
            let cancel = if agy {
                json!({"method":"session/cancel","params":{"sessionId":native}})
            } else {
                json!({"id":4,"method":"turn/interrupt","params":{"threadId":native,"turnId":turn}})
            };
            write(&mut input, cancel).await?;
            interrupted = true;
        }
    };
    drop(input);
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_and_delta_types() {
        assert_eq!(
            delta(
                &json!({"method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"text":"private"}}}})
            ),
            None
        );
        assert_eq!(
            delta(&json!({"method":"item/agentMessage/delta","params":{"delta":"中文"}})),
            Some("中文")
        );
    }
    #[test]
    fn native_ids_and_permissions() {
        let cwd = Path::new("demo");
        assert_eq!(
            session(true, cwd, &Some("x".into()))["method"],
            "session/load"
        );
        assert_eq!(session(false, cwd, &None)["params"]["sandbox"], "read-only");
        assert_eq!(
            deny(&json!({"id":7,"method":"session/request_permission"}))["result"]["outcome"]
                ["outcome"],
            "cancelled"
        );
        assert!(deny(&json!({"id":8,"method":"unknown"}))
            .get("error")
            .is_some());
    }
}
