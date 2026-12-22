use super::*;
use tokio::io::{AsyncBufRead, Lines};

async fn request(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
) -> Result<Value> {
    let id = req["id"].clone();
    write(input, req).await?;
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let msg: Value = serde_json::from_str(&line).map_err(|_| "无效的模型配置响应")?;
        if msg.get("method").is_some() {
            if msg.get("id").is_some() {
                write(input, deny(&msg)).await?;
            }
            continue;
        }
        if msg["id"] == id {
            if let Some(result) = msg.get("result") {
                return Ok(result.clone());
            }
            return Err(msg["error"]["message"]
                .as_str()
                .unwrap_or("读取模型配置失败")
                .into());
        }
    }
    Err("读取模型时 CLI 已断开".into())
}

fn option(result: &Value, key: &str) -> Value {
    result["configOptions"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["id"] == key))
        .cloned()
        .unwrap_or_default()
}

async fn set(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    session: &str,
    key: &str,
    value: &str,
) -> Result<Value> {
    let id = match key {
        "model" => 5,
        "thought_level" => 6,
        _ => 7,
    };
    let result=request(input,lines,json!({"id":id,"method":"session/set_config_option","params":{"sessionId":session,"configId":key,"value":value}})).await?;
    if option(&result, key)["currentValue"] != value {
        return Err(format!("CLI 未确认 {key} = {value}"));
    }
    Ok(result)
}

pub(super) async fn apply(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    session: &str,
    choice: &Value,
) -> Result<()> {
    for (key, field) in [("model", "model"), ("thought_level", "effort")] {
        if let Some(value) = choice[field].as_str() {
            set(input, lines, session, key, value).await?;
        }
    }
    Ok(())
}

pub async fn catalog(name: &str, cwd: &Path, model: Option<String>) -> Result<Value> {
    let mut child = spawn(name, cwd, None, false)?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let agy = name == "agy";
    let query = async {
        request(&mut input, &mut lines, initialize(agy)).await?;
        if agy {
            // 配置预览不修改正在生成的会话。实际发送时在 new/load 后按顺序应用。
            let result = request(&mut input, &mut lines, session(true, cwd, &None, None)).await?;
            let mut result = result;
            if let Some(model) = model {
                let id = result["sessionId"].as_str().ok_or("缺少会话 ID")?;
                result = set(&mut input, &mut lines, id, "model", &model).await?;
            }
            let m = option(&result, "model");
            let level = option(&result, "thought_level");
            Ok(
                json!({"models":m["options"],"model":m["currentValue"],"levels":level["options"],"effort":level["currentValue"],"modes":approval::agy_modes(),"mode":"ask"}),
            )
        } else {
            write(&mut input, json!({"method":"initialized"})).await?;
            let mut models = vec![];
            let mut cursor = Value::Null;
            loop {
                let list = request(
                    &mut input,
                    &mut lines,
                    json!({"id":2,"method":"model/list","params":{"cursor":cursor}}),
                )
                .await?;
                for m in list["data"].as_array().ok_or("模型列表不可用")? {
                    let levels = m["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|l| json!({"value":l["reasoningEffort"]}))
                        .collect::<Vec<_>>();
                    models.push(json!({"value":m["model"],"name":m["displayName"],"levels":levels,"effort":m["defaultReasoningEffort"],"default":m["isDefault"]}));
                }
                cursor = list["nextCursor"].clone();
                if cursor.is_null() {
                    break;
                }
            }
            let config = request(
                &mut input,
                &mut lines,
                json!({"id":3,"method":"config/read","params":{"cwd":cwd}}),
            )
            .await?;
            Ok(
                json!({"models":models,"model":config["config"]["model"],"effort":config["config"]["model_reasoning_effort"],"modes":approval::codex_modes(),"mode":"read-only"}),
            )
        }
    };
    timeout(Duration::from_secs(25), query)
        .await
        .map_err(|_| "读取模型超时")?
}
