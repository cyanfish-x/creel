use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SkillEntry {
    pub name: String,
    pub path: PathBuf,
    pub scope: &'static str,
}

/// 从 `SKILL.md` 的 YAML frontmatter 解析 `name` 字段；缺失时返回 None。
pub(super) fn parse_frontmatter_name(content: &str) -> Option<String> {
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(content);
    let rest = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))?;
    for line in rest.lines() {
        let line = line.trim_end_matches('\r');
        if line == "---" {
            break;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let unquoted = val
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_owned());
        }
    }
    None
}

fn find_skill_md(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_skill = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"));
        if is_skill {
            return Some(path);
        }
    }
    None
}

fn scan_skills_root(root: &Path, scope: &'static str, seen: &mut HashSet<String>, out: &mut Vec<SkillEntry>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    for entry in dirs {
        let dir = entry.path();
        let Some(skill_md) = find_skill_md(&dir) else {
            continue;
        };
        let fallback_name = entry.file_name().to_string_lossy().trim().to_owned();
        let name = fs::read_to_string(&skill_md)
            .ok()
            .and_then(|text| parse_frontmatter_name(&text))
            .unwrap_or(fallback_name);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        out.push(SkillEntry {
            name,
            path: skill_md,
            scope,
        });
    }
}

fn scan_plugin_skills(plugins_root: &Path, seen: &mut HashSet<String>, out: &mut Vec<SkillEntry>) {
    let Ok(entries) = fs::read_dir(plugins_root) else {
        return;
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    for entry in dirs {
        let skills_dir = entry.path().join("skills");
        if skills_dir.is_dir() {
            scan_skills_root(&skills_dir, "plugin", seen, out);
        }
    }
}

/// 按显式根目录优先级扫描 Skill 清单（项目 -> 插件 -> 用户 -> 内置）。
/// 保持根目录可注入，便于单元测试隔离且不触碰真实用户目录。
pub(super) fn discover_skills_from_roots(roots: &[(&Path, &'static str)], plugin_roots: &[&Path]) -> Vec<SkillEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (root, scope) in roots {
        if *scope == "project" {
            scan_skills_root(root, scope, &mut seen, &mut out);
        }
    }
    for plugin_root in plugin_roots {
        scan_plugin_skills(plugin_root, &mut seen, &mut out);
    }
    for (root, scope) in roots {
        if *scope != "project" {
            scan_skills_root(root, scope, &mut seen, &mut out);
        }
    }
    out
}

fn user_home_dir() -> Option<PathBuf> {
    crate::verify_root().map(PathBuf::into_os_string).or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// 按 Antigravity 约定目录发现本地 Skill 文件（只读）。
pub(super) fn discover_agy_skills(cwd: &Path) -> Vec<SkillEntry> {
    let mut roots: Vec<(PathBuf, &'static str)> = vec![
        (cwd.join(".agents").join("skills"), "project"),
        (cwd.join(".gemini").join("skills"), "project"),
    ];
    let mut plugin_roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = user_home_dir() {
        plugin_roots.push(home.join(".gemini").join("config").join("plugins"));
        roots.push((home.join(".agents").join("skills"), "user"));
        roots.push((home.join(".gemini").join("antigravity-cli").join("skills"), "user"));
        roots.push((home.join(".gemini").join("antigravity").join("skills"), "user"));
        roots.push((home.join(".gemini").join("config").join("skills"), "user"));
        roots.push((
            home.join(".gemini").join("antigravity-cli").join("builtin").join("skills"),
            "builtin",
        ));
        roots.push((
            home.join(".gemini").join("antigravity").join("builtin").join("skills"),
            "builtin",
        ));
    }
    let root_refs: Vec<(&Path, &'static str)> =
        roots.iter().map(|(p, s)| (p.as_path(), *s)).collect();
    let plugin_refs: Vec<&Path> = plugin_roots.iter().map(PathBuf::as_path).collect();
    discover_skills_from_roots(&root_refs, &plugin_refs)
}

fn known_command_icon(name: &str) -> Option<&'static str> {
    match name {
        "goal" => Some("goal"),
        "compact" => Some("compact"),
        "schedule" => Some("schedule"),
        "browser" => Some("browser"),
        "plan" => Some("plan"),
        "review" => Some("review"),
        "learn" => Some("learn"),
        "grill-me" => Some("chat"),
        "teamwork" => Some("subagent"),
        "boost" => Some("spark"),
        _ => None,
    }
}

/// 将 Agy 协议返回的 `availableCommands` 与本地发现的 `SKILL.md` 对齐：
/// - 命中 Skill 的补齐 `path` / `scope` / `kind: "skill"` / `source: "local_scan"`；
/// - 未命中的标为内置命令 `kind: "command"` / `source: "protocol"`，并附加可选图标语义键。
pub(super) fn enrich_agy_commands(commands: Vec<Value>, skills: &[SkillEntry]) -> Vec<Value> {
    commands
        .into_iter()
        .map(|mut item| {
            let name = item["name"].as_str().unwrap_or_default().trim().to_owned();
            if let Some(skill) = skills.iter().find(|s| s.name == name) {
                item["kind"] = json!("skill");
                item["scope"] = json!(skill.scope);
                item["source"] = json!("local_scan");
                item["path"] = json!(skill.path.to_string_lossy());
            } else {
                item["kind"] = json!("command");
                item["source"] = json!("protocol");
                if let Some(icon) = known_command_icon(&name) {
                    item["icon"] = json!(icon);
                }
            }
            item
        })
        .collect()
}
