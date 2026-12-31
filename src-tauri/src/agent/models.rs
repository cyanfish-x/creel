use super::{acp_pool, acp_runtime, approval, codex_runtime, skills, write, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, Lines},
    sync::Mutex as AsyncMutex,
    time::timeout,
};

const FRESH_TTL_MS: i64 = 5 * 60 * 1000;
const ACP_COMMANDS_WAIT_MS: u64 = 200;
// agy 1.6.6 在连续探测全部模型档位后，首条 available_commands_update 约在循环结束 330~450ms 后到达；
// 给足 2000ms 兜底窗口且命中当前 sessionId 立即 break，不影响正常返回速度。
pub(super) const AGY_COMMANDS_WAIT_MS: u64 = 2000;
const CACHE_FILE: &str = "models-cache.json";
const CACHE_VERSION: u32 = 2;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub(super) enum ApplyError {
    Rpc(String),
    Other(String),
}

impl ApplyError {
    pub(super) fn into_message(self) -> String {
        match self {
            Self::Rpc(msg) | Self::Other(msg) => msg,
        }
    }
}

async fn request_with_notify_typed(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
    on_notify: &mut impl FnMut(&Value),
) -> std::result::Result<Value, ApplyError> {
    let id = req["id"].clone();
    write(input, req).await.map_err(ApplyError::Other)?;
    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| ApplyError::Other(e.to_string()))?
    {
        let msg: Value = serde_json::from_str(&line)
            .map_err(|_| ApplyError::Other("无效的模型配置响应".into()))?;
        if msg.get("method").is_some() {
            if msg.get("id").is_some() {
                write(input, approval::deny(&msg))
                    .await
                    .map_err(ApplyError::Other)?;
            } else {
                on_notify(&msg);
            }
            continue;
        }
        if msg["id"] == id {
            if let Some(result) = msg.get("result") {
                return Ok(result.clone());
            }
            return Err(ApplyError::Rpc(
                msg["error"]["message"]
                    .as_str()
                    .unwrap_or("读取模型配置失败")
                    .into(),
            ));
        }
    }
    Err(ApplyError::Other("读取模型时 CLI 已断开".into()))
}

async fn request_with_notify(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
    on_notify: &mut impl FnMut(&Value),
) -> Result<Value> {
    request_with_notify_typed(input, lines, req, on_notify)
        .await
        .map_err(ApplyError::into_message)
}

async fn request(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    req: Value,
) -> Result<Value> {
    request_with_notify(input, lines, req, &mut |_| {}).await
}

pub(super) fn extract_agy_commands(msg: &Value) -> Option<Vec<Value>> {
    extract_agy_commands_for_session(msg, None)
}

pub(super) fn extract_agy_commands_for_session(
    msg: &Value,
    expected_session_id: Option<&str>,
) -> Option<Vec<Value>> {
    if msg["method"].as_str() != Some("session/update") {
        return None;
    }
    if let Some(expected) = expected_session_id {
        if let Some(got) = msg["params"]["sessionId"].as_str() {
            if got != expected {
                return None;
            }
        }
    }
    let update = &msg["params"]["update"];
    if update["sessionUpdate"].as_str() != Some("available_commands_update") {
        return None;
    }
    let items = update["availableCommands"].as_array()?;
    Some(
        items
            .iter()
            .filter_map(|item| {
                let name = item["name"].as_str()?.trim();
                if name.is_empty() {
                    return None;
                }
                let description = item["description"].as_str().unwrap_or_default();
                Some(json!({ "name": name, "description": description }))
            })
            .collect(),
    )
}

pub(super) fn extract_codex_skills(result: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for entry in result["data"].as_array().into_iter().flatten() {
        for skill in entry["skills"].as_array().into_iter().flatten() {
            if skill["enabled"].as_bool() == Some(false) {
                continue;
            }
            let Some(name) = skill["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let iface = &skill["interface"];
            let description = iface["shortDescription"]
                .as_str()
                .or_else(|| skill["shortDescription"].as_str())
                .or_else(|| skill["description"].as_str())
                .unwrap_or_default();
            let mut item = json!({
                "name": name,
                "description": description,
                "kind": "skill",
                "source": "protocol",
            });
            if let Some(display_name) = iface["displayName"].as_str().filter(|s| !s.is_empty()) {
                item["displayName"] = json!(display_name);
            }
            if let Some(path) = skill["path"].as_str().filter(|s| !s.is_empty()) {
                item["path"] = json!(path);
            }
            if let Some(scope) = skill["scope"].as_str().filter(|s| !s.is_empty()) {
                item["scope"] = json!(scope);
            }
            out.push(item);
        }
    }
    out
}

fn option(result: &Value, key: &str) -> Value {
    result["configOptions"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["id"] == key))
        .cloned()
        .unwrap_or_default()
}

async fn set_with_id_notify(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    id: u64,
    session: &str,
    key: &str,
    value: &str,
    on_notify: &mut impl FnMut(&Value),
) -> Result<Value> {
    let result = request_with_notify(
        input,
        lines,
        json!({"id":id,"method":"session/set_config_option","params":{"sessionId":session,"configId":key,"value":value}}),
        on_notify,
    )
    .await?;
    if option(&result, key)["currentValue"] != value {
        return Err(format!("CLI did not confirm {key} = {value}"));
    }
    Ok(result)
}

async fn set_with_id(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    id: u64,
    session: &str,
    key: &str,
    value: &str,
) -> Result<Value> {
    set_with_id_notify(input, lines, id, session, key, value, &mut |_| {}).await
}

pub(super) fn has_model_config(result: &Value) -> bool {
    option(result, "model")["options"]
        .as_array()
        .is_some_and(|opts| !opts.is_empty())
}

pub(super) async fn apply_with_ids(
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    session: &str,
    choice: &Value,
    next_id: &mut impl FnMut(&str) -> u64,
) -> std::result::Result<(), ApplyError> {
    for (key, field) in [("model", "model"), ("thought_level", "effort")] {
        if let Some(value) = choice[field].as_str().filter(|s| !s.is_empty()) {
            let id = next_id(key);
            let result = request_with_notify_typed(
                input,
                lines,
                json!({"id":id,"method":"session/set_config_option","params":{"sessionId":session,"configId":key,"value":value}}),
                &mut |_| {},
            )
            .await?;
            if option(&result, key)["currentValue"] != value {
                return Err(ApplyError::Other(format!(
                    "CLI did not confirm {key} = {value}"
                )));
            }
        }
    }
    Ok(())
}

fn level_options(result: &Value) -> (Vec<Value>, Value) {
    let level = option(result, "thought_level");
    let options = level["options"].as_array().cloned().unwrap_or_default();
    let current = level["currentValue"].clone();
    (options, current)
}

fn with_model_levels(base: &Value, levels: Vec<Value>, effort: &Value) -> Value {
    let mut item = base.clone();
    if let Some(obj) = item.as_object_mut() {
        obj.insert("levels".to_owned(), Value::Array(levels));
        if effort.is_string() {
            obj.insert("effort".to_owned(), effort.clone());
        }
    }
    item
}

pub(super) fn apply_cached_model(catalog: &Value, requested: Option<&str>) -> Option<Value> {
    let models = catalog["models"].as_array()?;
    if models.is_empty() {
        return None;
    }
    let Some(id) = requested else {
        return Some(catalog.clone());
    };
    let target = models.iter().find(|m| m["value"].as_str() == Some(id))?;
    let levels = target.get("levels")?.as_array()?;
    let mut out = catalog.clone();
    out["model"] = json!(id);
    out["levels"] = Value::Array(levels.clone());
    let effort = target
        .get("effort")
        .filter(|e| e.as_str().is_some_and(|s| levels.iter().any(|l| l["value"].as_str() == Some(s))))
        .cloned()
        .or_else(|| levels.first().map(|l| l["value"].clone()))
        .unwrap_or(Value::Null);
    out["effort"] = effort;
    Some(out)
}

pub(super) fn is_markdown_skill_path(raw: &str) -> bool {
    let p = Path::new(raw);
    p.is_absolute()
        && p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// 仅将 catalog 中声明为 skill 且指向绝对 `.md` 文件的路径登记进外部只读白名单。
pub(super) fn register_catalog_skill_paths(catalog: &Value) {
    let Some(commands) = catalog["commands"].as_array() else {
        return;
    };
    for cmd in commands {
        if cmd["kind"].as_str() == Some("command") {
            continue;
        }
        let Some(path) = cmd["path"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if is_markdown_skill_path(path) {
            crate::fs::allow_external_file(path);
        }
    }
}

pub(super) fn is_valid_catalog(catalog: &Value) -> bool {
    catalog["models"]
        .as_array()
        .is_some_and(|models| !models.is_empty())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct AcpCatalogOptions {
    pub enrich_agy_skills: bool,
    pub builtin_agy_modes: bool,
    pub require_models: bool,
    /// `None` 时沿用通用 ACP 的短等待（200ms），避免拖慢不推送命令表的第三方 ACP。
    pub commands_wait_ms: Option<u64>,
}

impl AcpCatalogOptions {
    pub(crate) fn agy() -> Self {
        Self {
            enrich_agy_skills: true,
            builtin_agy_modes: true,
            require_models: true,
            commands_wait_ms: Some(AGY_COMMANDS_WAIT_MS),
        }
    }
}

pub(crate) fn is_acp_fully_probed(catalog: &Value) -> bool {
    catalog["models"]
        .as_array()
        .is_some_and(|models| !models.is_empty() && models.iter().all(|m| m["levels"].is_array()))
}

#[cfg(test)]
pub(super) fn is_agy_fully_probed(catalog: &Value) -> bool {
    is_acp_fully_probed(catalog)
}

#[cfg(test)]
pub(super) async fn query_catalog(
    name: &str,
    cwd: &Path,
    requested_model: Option<String>,
    pipes: (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<Value> {
    if name == "codex" {
        query_codex_catalog(cwd, pipes).await
    } else {
        query_acp_catalog(
            cwd,
            requested_model,
            AcpCatalogOptions {
                enrich_agy_skills: name == "agy",
                builtin_agy_modes: name == "agy",
                require_models: false,
                commands_wait_ms: (name == "agy").then_some(AGY_COMMANDS_WAIT_MS),
            },
            pipes,
        )
        .await
    }
}

pub(super) async fn query_acp_catalog(
    cwd: &Path,
    requested_model: Option<String>,
    opts: AcpCatalogOptions,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<Value> {
    let mut lines = BufReader::new(output).lines();
    let mut seq = 1u64;
    let mut alloc_id = || {
        let id = seq;
        seq = if seq == 2 { 10 } else { seq + 1 };
        id
    };
    let (catalog, _) = query_acp_catalog_stream(
        cwd,
        requested_model,
        opts,
        false,
        &mut input,
        &mut lines,
        &mut alloc_id,
    )
    .await?;
    Ok(catalog)
}

async fn query_acp_catalog_stream(
    cwd: &Path,
    requested_model: Option<String>,
    opts: AcpCatalogOptions,
    already_initialized: bool,
    input: &mut (impl AsyncWrite + Unpin),
    lines: &mut Lines<impl AsyncBufRead + Unpin>,
    next_id: &mut impl FnMut() -> u64,
) -> Result<(Value, Option<String>)> {
    if !already_initialized {
        let init_id = next_id();
        let mut init_req = acp_runtime::initialize();
        init_req["id"] = json!(init_id);
        request(input, lines, init_req).await?;
    }
    // 配置预览不修改正在生成的会话。实际发送时在 new/load 后按顺序应用。
    // 单次会话内顺带探测全部模型档位，让后续切换模型零进程启动。
    let mut buffered_commands: Vec<(Option<String>, Vec<Value>)> = Vec::new();
    let mut capture_initial = |msg: &Value| {
        if let Some(list) = extract_agy_commands(msg) {
            let sid = msg["params"]["sessionId"].as_str().map(str::to_owned);
            buffered_commands.push((sid, list));
        }
    };
    let session_req_id = next_id();
    let result = request_with_notify(
        input,
        lines,
        acp_runtime::session_with_id(session_req_id, cwd, None),
        &mut capture_initial,
    )
    .await?;
    let session_id = result["sessionId"].as_str().map(str::to_owned);
    let mut commands: Option<Vec<Value>> = buffered_commands
        .into_iter()
        .rev()
        .find(|(sid, _)| match (sid.as_deref(), session_id.as_deref()) {
            (Some(got), Some(expected)) => got == expected,
            (None, _) => true,
            _ => false,
        })
        .map(|(_, list)| list);
    let m = option(&result, "model");
    let initial_model = m["currentValue"].as_str().map(str::to_owned);
    let (initial_levels, initial_effort) = level_options(&result);
    let raw_options = m["options"].as_array().cloned().unwrap_or_default();
    if opts.require_models && raw_options.is_empty() {
        return Err(acp_runtime::model_config_unavailable("agy"));
    }

    let mut models = Vec::with_capacity(raw_options.len());
    let expected_sid = session_id.clone();
    let mut capture_notify = |msg: &Value| {
        if let Some(list) = extract_agy_commands_for_session(msg, expected_sid.as_deref()) {
            commands = Some(list);
        }
    };
    for opt in &raw_options {
        let opt_id = opt["value"].as_str();
        if opt_id.is_some() && opt_id == initial_model.as_deref() {
            models.push(with_model_levels(opt, initial_levels.clone(), &initial_effort));
            continue;
        }
        if let (Some(sid), Some(target_id)) = (session_id.as_deref(), opt_id) {
            let req_id = next_id();
            if let Ok(sw) = set_with_id_notify(
                input,
                lines,
                req_id,
                sid,
                "model",
                target_id,
                &mut capture_notify,
            )
            .await
            {
                let (levels, effort) = level_options(&sw);
                models.push(with_model_levels(opt, levels, &effort));
                continue;
            }
        }
        models.push(opt.clone());
    }

    drop(capture_notify);
    // 若模型遍历结束仍未收到当前会话的 available_commands_update，按适配器特性短等兜底；
    // 命中首条匹配 sessionId 的通知即提前退出，避免白等满超时。
    if commands.is_none() {
        let wait_ms = opts.commands_wait_ms.unwrap_or(ACP_COMMANDS_WAIT_MS);
        let _ = timeout(Duration::from_millis(wait_ms), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    if msg.get("method").is_some() && msg.get("id").is_some() {
                        let _ = write(input, approval::deny(&msg)).await;
                        continue;
                    }
                    if let Some(list) =
                        extract_agy_commands_for_session(&msg, session_id.as_deref())
                    {
                        commands = Some(list);
                        break;
                    }
                }
            }
        })
        .await;
    }

    let mut out_model = m["currentValue"].clone();
    let mut out_levels = Value::Array(initial_levels);
    let mut out_effort = initial_effort;

    if let Some(target) = requested_model.as_deref() {
        if let Some(found) = models.iter().find(|item| item["value"].as_str() == Some(target)) {
            if let Some(levels) = found["levels"].as_array() {
                out_model = json!(target);
                out_levels = Value::Array(levels.clone());
                out_effort = found.get("effort").cloned().unwrap_or(Value::Null);
            } else if let Some(sid) = session_id.as_deref() {
                let req_id = next_id();
                let sw = set_with_id(input, lines, req_id, sid, "model", target).await?;
                let (levels, effort) = level_options(&sw);
                out_model = json!(target);
                out_levels = Value::Array(levels.clone());
                out_effort = effort.clone();
                if let Some(slot) = models.iter_mut().find(|item| item["value"].as_str() == Some(target)) {
                    *slot = with_model_levels(slot, levels, &effort);
                }
            }
        } else if let Some(sid) = session_id.as_deref() {
            let req_id = next_id();
            let sw = set_with_id(input, lines, req_id, sid, "model", target).await?;
            let (levels, effort) = level_options(&sw);
            out_model = json!(target);
            out_levels = Value::Array(levels);
            out_effort = effort;
        }
    }

    let enriched_commands = if opts.enrich_agy_skills {
        skills::enrich_agy_commands(
            commands.unwrap_or_default(),
            &skills::discover_agy_skills(cwd),
        )
    } else {
        commands
            .unwrap_or_default()
            .into_iter()
            .map(|mut item| {
                item["kind"] = json!("command");
                item["source"] = json!("protocol");
                item
            })
            .collect()
    };
    let modes = if opts.builtin_agy_modes {
        approval::agy_modes()
    } else {
        json!([{"value": "ask"}])
    };

    Ok((
        json!({
            "models": models,
            "model": out_model,
            "levels": out_levels,
            "effort": out_effort,
            "modes": modes,
            "mode": "ask",
            "commands": enriched_commands
        }),
        session_id,
    ))
}

pub(super) async fn query_codex_catalog(
    cwd: &Path,
    (mut input, output): (impl AsyncWrite + Unpin, impl AsyncRead + Unpin),
) -> Result<Value> {
    let mut lines = BufReader::new(output).lines();
    request(&mut input, &mut lines, codex_runtime::initialize()).await?;
    write(&mut input, json!({"method":"initialized"})).await?;
    let mut models = vec![];
    let mut cursor = Value::Null;
    let mut page_id = 2u64;
    loop {
        let list = request(
            &mut input,
            &mut lines,
            json!({"id":page_id,"method":"model/list","params":{"cursor":cursor}}),
        )
        .await?;
        page_id += 1;
        for m in list["data"].as_array().ok_or("Model list unavailable")? {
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
        json!({"id":page_id,"method":"config/read","params":{"cwd":cwd}}),
    )
    .await?;
    let commands = match request(
        &mut input,
        &mut lines,
        json!({"id":page_id + 1,"method":"skills/list","params":{"cwds":[cwd]}}),
    )
    .await
    {
        Ok(res) => extract_codex_skills(&res),
        Err(_) => Vec::new(),
    };
    Ok(json!({
        "models": models,
        "model": config["config"]["model"],
        "effort": config["config"]["model_reasoning_effort"],
        "modes": approval::codex_modes(),
        "mode": "read-only",
        "commands": commands
    }))
}

pub(crate) async fn catalog_agy(
    cwd: &Path,
    model: Option<String>,
    manual_path: Option<&str>,
) -> Result<Value> {
    let opts = AcpCatalogOptions::agy();
    acp_pool::run_with_agy(cwd, None, false, manual_path, |mut worker| {
        let model = model.clone();
        async move {
            let mut req_id = worker.next_id();
            let mut alloc_id = || {
                let id = req_id;
                req_id += 1;
                id
            };
            let outcome = timeout(
                Duration::from_secs(25),
                query_acp_catalog_stream(
                    cwd,
                    model,
                    opts,
                    true,
                    &mut worker.input,
                    &mut worker.lines,
                    &mut alloc_id,
                ),
            )
            .await;
            worker.advance_id_to(req_id);
            let res = match outcome {
                Ok(Ok((catalog, sid))) => Ok(acp_pool::WorkerOk::keep_after_close(catalog, sid)),
                Ok(Err(err)) if err.starts_with(acp_runtime::MODEL_CONFIG_UNAVAILABLE_PREFIX) => {
                    Err(acp_pool::WorkerErr::retryable(err))
                }
                Ok(Err(err)) => Err(acp_pool::WorkerErr::transport(err)),
                Err(_) => Err(acp_pool::WorkerErr::transport("Timed out loading models")),
            };
            (worker, res)
        }
    })
    .await
}

pub(crate) async fn catalog_acp(
    mut child: tokio::process::Child,
    cwd: &Path,
    model: Option<String>,
    opts: AcpCatalogOptions,
) -> Result<Value> {
    let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let outcome = timeout(
        Duration::from_secs(25),
        query_acp_catalog(cwd, model, opts, pipes),
    )
    .await
    .map_err(|_| "Timed out loading models")?;
    let _ = child.kill().await;
    outcome
}

pub(crate) async fn catalog_codex(
    cwd: &Path,
    _model: Option<String>,
    manual_path: Option<&str>,
) -> Result<Value> {
    let mut child = codex_runtime::spawn(cwd, manual_path)?;
    let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let outcome = timeout(Duration::from_secs(25), query_codex_catalog(cwd, pipes))
        .await
        .map_err(|_| "Timed out loading models")?;
    let _ = child.kill().await;
    outcome
}

pub async fn catalog(
    name: &str,
    cwd: &Path,
    model: Option<String>,
    manual_path: Option<&str>,
) -> Result<Value> {
    let adapter = crate::adapters::registry()
        .get(name)
        .ok_or_else(|| "Unknown agent".to_owned())?;
    adapter.query_catalog(cwd, model, manual_path).await
}

#[derive(Clone, Serialize, Deserialize)]
struct CacheEntry {
    catalog: Value,
    fetched_at: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    from_disk: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Default, Serialize, Deserialize)]
struct DiskCache {
    version: u32,
    entries: HashMap<String, CacheEntry>,
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<String, CacheEntry>,
    inflight: HashMap<String, Arc<AsyncMutex<()>>>,
}

#[derive(Clone, Default)]
pub struct ModelCache {
    path: Option<PathBuf>,
    state: Arc<StdMutex<CacheState>>,
    write_lock: Arc<StdMutex<()>>,
}

fn project_key(agent: &str, cwd_key: &str) -> String {
    format!("{agent}:{cwd_key}")
}

fn agent_key(agent: &str) -> String {
    format!("{agent}:*")
}

fn with_stale(mut catalog: Value, stale: bool) -> Value {
    if stale {
        catalog["stale"] = json!(true);
    } else if let Some(obj) = catalog.as_object_mut() {
        obj.remove("stale");
    }
    catalog
}

fn is_entry_stale(agent: &str, entry: &CacheEntry, now: i64) -> bool {
    let missing_command_kind = entry.catalog["commands"]
        .as_array()
        .is_some_and(|cmds| cmds.iter().any(|c| c.get("kind").is_none()));
    let adapter_stale = crate::adapters::registry()
        .get(agent)
        .is_some_and(|a| a.is_catalog_stale(&entry.catalog));
    entry.from_disk
        || now.saturating_sub(entry.fetched_at) >= FRESH_TTL_MS
        || !entry.catalog["commands"].is_array()
        || missing_command_kind
        || adapter_stale
}

impl ModelCache {
    pub fn with_dir(cache_dir: PathBuf) -> Self {
        let file = cache_dir.join(CACHE_FILE);
        let entries = load_disk_cache(&file);
        Self {
            path: Some(file),
            state: Arc::new(StdMutex::new(CacheState {
                entries,
                inflight: HashMap::new(),
            })),
            write_lock: Arc::new(StdMutex::new(())),
        }
    }

    fn lookup(&self, agent: &str, cwd_key: &str, model: Option<&str>, now: i64) -> Option<Value> {
        let state = self.state.lock().unwrap();
        if let Some(entry) = state.entries.get(&project_key(agent, cwd_key)) {
            if is_valid_catalog(&entry.catalog) {
                if let Some(selected) = apply_cached_model(&entry.catalog, model) {
                    register_catalog_skill_paths(&selected);
                    return Some(with_stale(selected, is_entry_stale(agent, entry, now)));
                }
            }
        }
        if let Some(entry) = state.entries.get(&agent_key(agent)) {
            if is_valid_catalog(&entry.catalog) {
                if let Some(mut selected) = apply_cached_model(&entry.catalog, model) {
                    // 跨项目复用仅先返回模型列表；剥离 commands 防止项目专属 Skills 跨项目泄漏。
                    if let Some(obj) = selected.as_object_mut() {
                        obj.remove("commands");
                    }
                    return Some(with_stale(selected, true));
                }
            }
        }
        None
    }

    pub(super) fn store(&self, agent: &str, cwd_key: &str, catalog: &Value, fetched_at: i64) {
        if !is_valid_catalog(catalog) {
            return;
        }
        register_catalog_skill_paths(catalog);
        let clean = with_stale(catalog.clone(), false);
        let entry = CacheEntry {
            catalog: clean,
            fetched_at,
            from_disk: false,
        };
        let save_target = {
            let mut state = self.state.lock().unwrap();
            state
                .entries
                .insert(project_key(agent, cwd_key), entry.clone());
            state.entries.insert(agent_key(agent), entry);
            self.path.clone()
        };
        if let Some(path) = save_target {
            let state = self.state.clone();
            let write_lock = self.write_lock.clone();
            tokio::task::spawn_blocking(move || {
                // 串行化落盘并读取最新快照，避免并发写同一个 .tmp 文件或旧快照覆盖新快照。
                let _guard = write_lock.lock().unwrap();
                let entries = state.lock().unwrap().entries.clone();
                let disk = DiskCache {
                    version: CACHE_VERSION,
                    entries,
                };
                save_disk_cache(&path, &disk);
            });
        }
    }

    fn key_lock(&self, key: &str) -> Arc<AsyncMutex<()>> {
        let mut state = self.state.lock().unwrap();
        state
            .inflight
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub fn filter_allowed_skills(
        &self,
        agent: &str,
        cwd_key: &str,
        skills: &Value,
    ) -> Vec<Value> {
        let Some(requested) = skills.as_array() else {
            return Vec::new();
        };
        let state = self.state.lock().unwrap();
        let Some(entry) = state.entries.get(&project_key(agent, cwd_key)) else {
            return Vec::new();
        };
        let Some(allowed) = entry.catalog["commands"].as_array() else {
            return Vec::new();
        };
        requested
            .iter()
            .filter_map(|req| {
                let name = req["name"].as_str()?;
                let path = req["path"].as_str()?;
                allowed.iter().any(|a| {
                    a["name"].as_str() == Some(name) && a["path"].as_str() == Some(path)
                })
                .then(|| json!({ "name": name, "path": path }))
            })
            .collect()
    }

    pub fn clear_agent(&self, agent: &str) {
        let prefix = format!("{agent}:");
        let save_target = {
            let mut state = self.state.lock().unwrap();
            let before = state.entries.len();
            state.entries.retain(|k, _| !k.starts_with(&prefix));
            if state.entries.len() != before {
                self.path.clone()
            } else {
                None
            }
        };
        if let Some(path) = save_target {
            let state = self.state.clone();
            let write_lock = self.write_lock.clone();
            tokio::task::spawn_blocking(move || {
                let _guard = write_lock.lock().unwrap();
                let entries = state.lock().unwrap().entries.clone();
                let disk = DiskCache {
                    version: CACHE_VERSION,
                    entries,
                };
                save_disk_cache(&path, &disk);
            });
        }
    }

    pub async fn get(
        &self,
        agent: &str,
        cwd: &Path,
        cwd_key: &str,
        model: Option<String>,
        force: bool,
        manual_path: Option<&str>,
    ) -> Result<Value> {
        let now = now_ms();
        if !force {
            if let Some(hit) = self.lookup(agent, cwd_key, model.as_deref(), now) {
                return Ok(hit);
            }
        }
        let key = project_key(agent, cwd_key);
        let request_started = now_ms();
        let lock = self.key_lock(&key);
        let _guard = lock.lock().await;

        let after_lock = now_ms();
        if !force {
            if let Some(hit) = self.lookup(agent, cwd_key, model.as_deref(), after_lock) {
                return Ok(hit);
            }
        } else {
            let state = self.state.lock().unwrap();
            if let Some(entry) = state.entries.get(&key) {
                if !entry.from_disk && entry.fetched_at >= request_started {
                    if let Some(selected) = apply_cached_model(&entry.catalog, model.as_deref()) {
                        return Ok(with_stale(selected, false));
                    }
                }
            }
        }

        // 全量探测不传 model，避免把特定模型写进缓存；返回时再切换到请求模型。
        let fetched = catalog(agent, cwd, None, manual_path).await?;
        let fetched_at = now_ms();
        self.store(agent, cwd_key, &fetched, fetched_at);
        if let Some(req) = model.as_deref() {
            if let Some(selected) = apply_cached_model(&fetched, Some(req)) {
                return Ok(with_stale(selected, false));
            }
            return catalog(agent, cwd, model, manual_path).await;
        }
        Ok(with_stale(fetched, false))
    }
}

fn load_disk_cache(path: &Path) -> HashMap<String, CacheEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(mut disk) = serde_json::from_str::<DiskCache>(&raw) else {
        return HashMap::new();
    };
    if disk.version != CACHE_VERSION {
        return HashMap::new();
    }
    disk.entries.retain(|_, entry| is_valid_catalog(&entry.catalog));
    // 跨重启复用磁盘快照以实现秒开，同时标记 from_disk 触发一次后台静默核验。
    for entry in disk.entries.values_mut() {
        entry.from_disk = true;
    }
    disk.entries
}

fn save_disk_cache(path: &Path, disk: &DiskCache) {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let Ok(json) = serde_json::to_vec(disk) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}
