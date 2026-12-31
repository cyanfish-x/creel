use crate::agent::usage::now_ms;
use reqwest::{redirect::Policy, Client};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

const NO_ACCOUNT: &str = "ZCode Desktop 未配置可读取的官方套餐，请检查登录状态或 API Key";
const FAILED: &str = "无法读取 ZCode 额度，请检查网络和套餐状态";
const BALANCE: &str = "https://zcode.z.ai/api/v1/zcode-plan/billing/balance?app_version=4.2.1";

#[derive(PartialEq)]
struct Source {
    name: &'static str,
    url: &'static str,
    auth: String,
}

fn sources(config: &Value, credentials: &Value) -> Vec<Source> {
    let mut result = Vec::new();
    for (family, name, host, url) in [
        (
            "zai",
            "Z.ai · GLM Coding Plan",
            "api.z.ai",
            "https://api.z.ai/api/monitor/usage/quota/limit",
        ),
        (
            "bigmodel",
            "BigModel · GLM Coding Plan",
            "open.bigmodel.cn",
            "https://bigmodel.cn/api/monitor/usage/quota/limit",
        ),
    ] {
        for id in [
            format!("account:{family}-individual-coding-plan"),
            format!("builtin:{family}-coding-plan"),
            format!("builtin:{family}"),
        ] {
            let p = &config["provider"][&id];
            if p["enabled"] == false || (id == format!("builtin:{family}") && p["enabled"] != true)
            {
                continue;
            }
            let options = &p["options"];
            if let Some(base) = options["baseURL"].as_str() {
                if !base.starts_with(&format!("https://{host}/")) {
                    continue;
                }
            }
            let Some(key) = options["apiKey"].as_str().map(str::trim) else {
                continue;
            };
            if key.starts_with("enc:") || !key.contains('.') || key.contains(['$', '{']) {
                continue;
            }
            result.push(Source {
                name,
                url,
                auth: key.to_owned(),
            });
            break;
        }
    }
    if let Some(token) = credentials["zcodejwttoken"].as_str() {
        let token = token.strip_prefix("Bearer ").unwrap_or(token);
        if !token.starts_with("enc:") && token.split('.').count() == 3 {
            result.push(Source {
                name: "ZCode",
                url: BALANCE,
                auth: format!("Bearer {token}"),
            });
        }
    }
    result
}

async fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()
}

async fn data_dir(home: &Path) -> Result<std::path::PathBuf, String> {
    let bytes = match tokio::fs::read(home.join("setting.json")).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(home.to_owned()),
        Err(_) => return Err(NO_ACCOUNT.into()),
    };
    let settings: Value = serde_json::from_slice(&bytes).map_err(|_| NO_ACCOUNT)?;
    match settings.as_object().ok_or(NO_ACCOUNT)?.get("dataBaseDir") {
        None | Some(Value::Null) => Ok(home.to_owned()),
        Some(Value::String(v)) if v.is_empty() => Ok(home.to_owned()),
        Some(Value::String(v)) if Path::new(v).is_absolute() => Ok(Path::new(v).join(".zcode/v2")),
        _ => Err(NO_ACCOUNT.into()),
    }
}

async fn accounts() -> Result<Vec<Source>, String> {
    let home = std::env::home_dir().ok_or(NO_ACCOUNT)?.join(".zcode/v2");
    let dir = data_dir(&home).await?;
    let config = read(&dir.join("config.json")).await.unwrap_or_default();
    let credentials = read(&dir.join("credentials.json"))
        .await
        .unwrap_or_default();
    Ok(sources(&config, &credentials))
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn bucket(id: usize, window: &str, label: &str, left: f64, reset: Option<i64>) -> Value {
    let mut b = json!({"id":id.to_string(),"window":window,"label":label,"remainingPercent":left.clamp(0.,100.).round() as i64});
    if let Some(t) = reset.filter(|t| *t > 0) {
        b["resetsAt"] = json!(t);
    }
    b
}

fn coding(data: &Value) -> Vec<Value> {
    data["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, l)| {
            let n = l["number"].as_u64().unwrap_or(1).max(1);
            let window = match (l["type"].as_str()?, l["unit"].as_u64()?) {
                ("TIME_LIMIT", 5) => "mcp-monthly".to_owned(),
                ("TOKENS_LIMIT", 3) => format!("{n}h"),
                ("TOKENS_LIMIT", 6) if n == 1 => "weekly".to_owned(),
                ("TOKENS_LIMIT", 4) => format!("{n}d"),
                ("TOKENS_LIMIT", 1) => format!("{n}m"),
                _ => return None,
            };
            let left = match (number(&l["usage"]), number(&l["remaining"])) {
                (Some(total), Some(rem)) if total > 0. => 100. * rem / total,
                (Some(0.), _) => return None,
                _ => 100. - number(&l["percentage"])?,
            };
            Some(bucket(
                i,
                &window,
                &window,
                left,
                l["nextResetTime"].as_i64().map(|t| t / 1000),
            ))
        })
        .collect()
}

fn gifts(data: &Value) -> Vec<Value> {
    let now = data["server_time"]
        .as_i64()
        .unwrap_or_else(|| now_ms() / 1000);
    data["balances"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, b)| {
            let plan = data["plans"].as_array()?.iter().find(|p| {
                let field = if b["user_plan_id"].as_str().is_some_and(|s| !s.is_empty()) {
                    "user_plan_id"
                } else {
                    "plan_id"
                };
                b[field].as_str().is_some_and(|s| !s.is_empty()) && b[field] == p[field]
            })?;
            if plan["status"] != "active"
                || number(&plan["ends_at"]).is_some_and(|t| t > 0. && t <= now as f64)
                || number(&plan["starts_at"]).is_some_and(|t| t > now as f64)
            {
                return None;
            }
            let total = number(&b["total_units"])?;
            if total <= 0. {
                return None;
            }
            let left = number(&b["remaining_units"])
                .or_else(|| Some(total - number(&b["used_units"])?))?;
            let label = b["show_name"]
                .as_str()
                .or_else(|| plan["name"].as_str())
                .unwrap_or("Credits");
            Some(bucket(i, "credits", label, 100. * left / total, None))
        })
        .collect()
}

async fn query(client: &Client, s: &Source) -> Option<Value> {
    let mut auth = reqwest::header::HeaderValue::from_str(&s.auth).ok()?;
    auth.set_sensitive(true);
    let mut request = client
        .get(s.url)
        .header(reqwest::header::AUTHORIZATION, auth);
    if s.url == BALANCE {
        // 赠送额度接口要求设备标识，仅在本进程内复用。
        static DEVICE: std::sync::OnceLock<uuid::Uuid> = std::sync::OnceLock::new();
        request = request.header(
            "X-Device-Mid",
            DEVICE.get_or_init(uuid::Uuid::new_v4).to_string(),
        );
    }
    let response = request.send().await.ok()?.error_for_status().ok()?;
    let body = response.json::<Value>().await.ok()?;
    let data = &body["data"];
    let buckets = if s.url == BALANCE {
        gifts(data)
    } else {
        coding(data)
    };
    (!buckets.is_empty()).then(|| json!({"name":s.name,"buckets":buckets}))
}

pub(super) async fn fetch() -> Result<Value, String> {
    let before = accounts().await?;
    if before.is_empty() {
        return Err(NO_ACCOUNT.into());
    }
    // 与更新器共用 ring，首次打开面板可能早于更新检查。
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| FAILED)?;
    let mut groups = Vec::new();
    for source in &before {
        if let Some(group) = query(&client, source).await {
            groups.push(group);
        }
    }
    if before != accounts().await? {
        return Err("ZCode 账号已变化，请刷新用量".into());
    }
    if groups.is_empty() {
        return Err(FAILED.into());
    }
    Ok(json!({"agent":super::ID,"fetchedAt":now_ms(),"groups":groups}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn invalid_settings_never_select_old_account() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("setting.json");
        assert_eq!(data_dir(home.path()).await.unwrap(), home.path());
        for bad in ["{", "[]", r#"{"dataBaseDir":"relative"}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(data_dir(home.path()).await.is_err());
        }
    }

    #[test]
    fn official_sources_only_and_account_changes() {
        let mut cfg = json!({"provider":{
            "builtin:zai":{"enabled":true,"options":{"apiKey":"one.test","baseURL":"https://api.z.ai/api/anthropic"}},
            "builtin:bigmodel":{"enabled":true,"options":{"apiKey":"other.test","baseURL":"https://example.com/"}},
            "builtin:zai-coding-plan":{"enabled":false,"options":{"apiKey":"old.test"}},
            "custom":{"enabled":true,"options":{"apiKey":"ignored.test"}}
        }});
        let first = sources(&cfg, &Value::Null);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].auth, "one.test");
        cfg["provider"]["builtin:zai"]["options"]["apiKey"] = json!("two.test");
        assert!(first != sources(&cfg, &Value::Null));
        cfg["provider"]["builtin:zai"]["enabled"] = json!(false);
        assert!(sources(&cfg, &json!({"zcodejwttoken":"enc:v2:os:sample"})).is_empty());
    }

    #[test]
    fn windows_use_seconds_and_remaining_percent() {
        let buckets = coding(&json!({"limits":[
            {"type":"TIME_LIMIT","unit":5,"number":1,"percentage":0,"usage":1000,"remaining":810},
            {"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":1,"nextResetTime":1800000000123_i64},
            {"type":"TOKENS_LIMIT","unit":6,"number":1,"percentage":39},
            {"type":"TOKENS_LIMIT","unit":3,"number":5}
        ]}));
        assert_eq!(buckets.len(), 3);
        assert_eq!(buckets[0]["remainingPercent"], 81);
        assert_eq!(buckets[1]["window"], "5h");
        assert_eq!(buckets[1]["resetsAt"], 1800000000);
        assert_eq!(buckets[2]["window"], "weekly");
        assert_eq!(buckets[2]["remainingPercent"], 61);
    }

    #[test]
    fn gift_balances_require_active_plan() {
        let buckets = gifts(&json!({"server_time":100,"plans":[
            {"user_plan_id":"old","status":"active","ends_at":99},
            {"user_plan_id":"new","status":"active","ends_at":101}
        ],"balances":[
            {"user_plan_id":"old","total_units":100,"remaining_units":30},
            {"user_plan_id":"new","total_units":"200","used_units":"50"}
        ]}));
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0]["remainingPercent"], 75);
    }
}
