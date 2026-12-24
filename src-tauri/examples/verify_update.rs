//! 发版前使用与 Tauri updater 相同的验签库，拒绝错误密钥或版本。
use base64::{prelude::BASE64_STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{env, error::Error, fs};

fn decode(value: &str) -> Result<String, Box<dyn Error>> {
    Ok(String::from_utf8(BASE64_STANDARD.decode(value.trim())?)?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let installer = env::args().nth(1).ok_or("缺少安装包路径")?;
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))?;
    let key = config["plugins"]["updater"]["pubkey"]
        .as_str()
        .ok_or("缺少公钥")?;
    let signature = Signature::decode(&decode(&fs::read_to_string(format!("{installer}.sig"))?)?)?;
    PublicKey::decode(&decode(key)?)?.verify(&fs::read(installer)?, &signature, true)?;
    let version = signature
        .trusted_comment()
        .split('\t')
        .find_map(|v| v.strip_prefix("version:"));
    if version != Some(env!("CARGO_PKG_VERSION")) {
        return Err("签名中的版本与 Cargo 版本不一致".into());
    }
    Ok(())
}
