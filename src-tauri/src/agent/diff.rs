use serde_json::{json, Value};

const CONTEXT_LINES: usize = 3;
const MAX_MYERS_D: usize = 1200;
const MAX_MYERS_TOTAL: usize = 20_000;
const MAX_DIFF_LINES: usize = 1500;
const MAX_DIFF_BYTES: usize = 48 * 1024;
const MAX_ERROR_DETAIL_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ComputedDiff {
    pub additions: usize,
    pub deletions: usize,
    pub first_line: Option<usize>,
    pub diff: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn myers_ops(a: &[&str], b: &[&str]) -> Option<Vec<EditOp>> {
    let n = a.len();
    let m = b.len();
    let max_d = (n + m).min(MAX_MYERS_D);
    if n + m > MAX_MYERS_TOTAL {
        return None;
    }
    let offset = max_d as isize;
    let mut v = vec![0usize; 2 * max_d + 1];
    let mut trace: Vec<Vec<usize>> = Vec::new();

    for d in 0..=max_d {
        let d_i = d as isize;
        for k in (-d_i..=d_i).step_by(2) {
            let idx = (k + offset) as usize;
            let mut x = if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = (x as isize - k) as usize;
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                let lo = (offset - d_i) as usize;
                let hi = (offset + d_i) as usize;
                trace.push(v[lo..=hi].to_vec());
                return Some(backtrack_myers(&trace, n, m));
            }
        }
        let lo = (offset - d_i) as usize;
        let hi = (offset + d_i) as usize;
        trace.push(v[lo..=hi].to_vec());
    }
    None
}

fn backtrack_myers(trace: &[Vec<usize>], mut x: usize, mut y: usize) -> Vec<EditOp> {
    let mut ops = Vec::new();
    for d in (1..trace.len()).rev() {
        let prev = &trace[d - 1];
        let prev_offset = (d - 1) as isize;
        let d_i = d as isize;
        let k = x as isize - y as isize;
        let prev_k = if k == -d_i
            || (k != d_i
                && prev[(k - 1 + prev_offset) as usize] < prev[(k + 1 + prev_offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = prev[(prev_k + prev_offset) as usize];
        let prev_y = (prev_x as isize - prev_k) as usize;

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops.push(EditOp::Equal(x, y));
        }
        if x == prev_x {
            y -= 1;
            ops.push(EditOp::Insert(y));
        } else {
            x -= 1;
            ops.push(EditOp::Delete(x));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        ops.push(EditOp::Equal(x, y));
    }
    ops.reverse();
    ops
}

fn build_ops(old_lines: &[&str], new_lines: &[&str]) -> Vec<EditOp> {
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];

    let mut ops = Vec::with_capacity(old_lines.len() + new_lines.len());
    for i in 0..prefix {
        ops.push(EditOp::Equal(i, i));
    }

    if !old_mid.is_empty() || !new_mid.is_empty() {
        if let Some(mid_ops) = myers_ops(old_mid, new_mid) {
            for op in mid_ops {
                match op {
                    EditOp::Equal(i, j) => ops.push(EditOp::Equal(i + prefix, j + prefix)),
                    EditOp::Delete(i) => ops.push(EditOp::Delete(i + prefix)),
                    EditOp::Insert(j) => ops.push(EditOp::Insert(j + prefix)),
                }
            }
        } else {
            for i in 0..old_mid.len() {
                ops.push(EditOp::Delete(i + prefix));
            }
            for j in 0..new_mid.len() {
                ops.push(EditOp::Insert(j + prefix));
            }
        }
    }

    let old_tail = old_lines.len() - suffix;
    let new_tail = new_lines.len() - suffix;
    for k in 0..suffix {
        ops.push(EditOp::Equal(old_tail + k, new_tail + k));
    }
    ops
}

/// 根据变更前后的文本生成紧凑 unified diff（含 3 行上下文、精确增删行数与首个变更行号）。
pub(super) fn compute_unified_diff(
    path: &str,
    old_text: Option<&str>,
    new_text: &str,
) -> ComputedDiff {
    let old_lines = old_text.map(split_lines).unwrap_or_default();
    let new_lines = split_lines(new_text);
    let ops = build_ops(&old_lines, &new_lines);

    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut first_line: Option<usize> = None;
    let mut changed_indices = Vec::new();
    let mut cur_new = 0usize;

    for (idx, op) in ops.iter().enumerate() {
        match *op {
            EditOp::Equal(_, j) => {
                cur_new = j + 1;
            }
            EditOp::Delete(_) => {
                deletions += 1;
                changed_indices.push(idx);
                if first_line.is_none() {
                    first_line = Some(cur_new + 1);
                }
            }
            EditOp::Insert(j) => {
                additions += 1;
                changed_indices.push(idx);
                cur_new = j + 1;
                if first_line.is_none() {
                    first_line = Some(j + 1);
                }
            }
        }
    }

    if changed_indices.is_empty() {
        return ComputedDiff {
            additions: 0,
            deletions: 0,
            first_line: None,
            diff: String::new(),
            truncated: false,
        };
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for idx in changed_indices {
        let start = idx.saturating_sub(CONTEXT_LINES);
        let end = (idx + CONTEXT_LINES + 1).min(ops.len());
        if let Some(last) = ranges.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }

    let clean_path = crate::fs::normalize_external_path(path);
    let clean_path = clean_path.trim_start_matches('/');
    let mut out = String::new();
    out.push_str(&format!("diff --git a/{clean_path} b/{clean_path}\n"));
    if old_text.is_none() {
        out.push_str("--- /dev/null\n");
    } else {
        out.push_str(&format!("--- a/{clean_path}\n"));
    }
    out.push_str(&format!("+++ b/{clean_path}\n"));

    let mut emitted_lines = 3usize;
    let mut truncated = false;

    for (start, end) in ranges {
        if truncated {
            break;
        }
        let slice = &ops[start..end];
        let old_count = slice
            .iter()
            .filter(|op| matches!(op, EditOp::Equal(_, _) | EditOp::Delete(_)))
            .count();
        let new_count = slice
            .iter()
            .filter(|op| matches!(op, EditOp::Equal(_, _) | EditOp::Insert(_)))
            .count();

        let old_start = if old_count == 0 {
            slice
                .iter()
                .find_map(|op| match *op {
                    EditOp::Equal(i, _) | EditOp::Delete(i) => Some(i),
                    EditOp::Insert(_) => None,
                })
                .unwrap_or_else(|| {
                    ops[..start]
                        .iter()
                        .rev()
                        .find_map(|op| match *op {
                            EditOp::Equal(i, _) | EditOp::Delete(i) => Some(i + 1),
                            EditOp::Insert(_) => None,
                        })
                        .unwrap_or(0)
                })
        } else {
            slice
                .iter()
                .find_map(|op| match *op {
                    EditOp::Equal(i, _) | EditOp::Delete(i) => Some(i + 1),
                    EditOp::Insert(_) => None,
                })
                .unwrap_or(1)
        };

        let new_start = if new_count == 0 {
            ops[..start]
                .iter()
                .rev()
                .find_map(|op| match *op {
                    EditOp::Equal(_, j) | EditOp::Insert(j) => Some(j + 1),
                    EditOp::Delete(_) => None,
                })
                .unwrap_or(0)
        } else {
            slice
                .iter()
                .find_map(|op| match *op {
                    EditOp::Equal(_, j) | EditOp::Insert(j) => Some(j + 1),
                    EditOp::Delete(_) => None,
                })
                .unwrap_or(1)
        };

        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        emitted_lines += 1;

        for op in slice {
            let line = match *op {
                EditOp::Equal(i, _) => format!(" {}\n", old_lines[i]),
                EditOp::Delete(i) => format!("-{}\n", old_lines[i]),
                EditOp::Insert(j) => format!("+{}\n", new_lines[j]),
            };
            if emitted_lines >= MAX_DIFF_LINES || out.len() + line.len() > MAX_DIFF_BYTES {
                truncated = true;
                break;
            }
            out.push_str(&line);
            emitted_lines += 1;
        }
    }

    ComputedDiff {
        additions,
        deletions,
        first_line,
        diff: out,
        truncated,
    }
}

/// 统计标准 unified diff 的新增/删除行数及首个新文件变更行号。
pub(super) fn parse_unified_diff_stats(diff: &str) -> (usize, usize, Option<usize>) {
    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut first_line: Option<usize> = None;
    let mut cur_new: Option<usize> = None;

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            if let Some(plus_part) = rest.split_whitespace().find(|s| s.starts_with('+')) {
                let start_str = plus_part
                    .trim_start_matches('+')
                    .split(',')
                    .next()
                    .unwrap_or("");
                if let Ok(n) = start_str.parse::<usize>() {
                    cur_new = Some(n);
                }
            }
            continue;
        }
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            continue;
        }
        if let Some(n) = cur_new {
            if line.starts_with('+') {
                additions += 1;
                if first_line.is_none() {
                    first_line = Some(n.max(1));
                }
                cur_new = Some(n + 1);
            } else if line.starts_with('-') {
                deletions += 1;
                if first_line.is_none() {
                    first_line = Some(n.max(1));
                }
            } else if line.starts_with(' ') {
                cur_new = Some(n + 1);
            }
        }
    }

    (additions, deletions, first_line)
}

/// 若 unified diff 缺少 `diff --git` 或 `---/+++` 文件头，补齐标准头以便 gitdiff-parser 消费。
/// 返回 `(规范化 diff, 是否发生截断)`。
pub(super) fn ensure_unified_headers(path: &str, diff: &str) -> (String, bool) {
    let trimmed = diff.trim_start_matches('\n');
    if trimmed.is_empty() {
        return (String::new(), false);
    }
    let clean = crate::fs::normalize_external_path(path);
    let clean = clean.trim_start_matches('/');
    let mut out = if trimmed.starts_with("diff --git ") {
        String::new()
    } else if trimmed.starts_with("--- ") {
        format!("diff --git a/{clean} b/{clean}\n")
    } else {
        format!("diff --git a/{clean} b/{clean}\n--- a/{clean}\n+++ b/{clean}\n")
    };
    let mut truncated = false;
    for (idx, line) in trimmed.lines().enumerate() {
        if idx >= MAX_DIFF_LINES || out.len() + line.len() + 1 > MAX_DIFF_BYTES {
            truncated = true;
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, truncated)
}

fn apply_computed_diff(item: &mut Value, computed: ComputedDiff, fallback_line: Option<usize>) {
    if let Some(line) = computed.first_line.or(fallback_line) {
        item["line"] = json!(line);
    }
    if !computed.diff.is_empty() || computed.additions > 0 || computed.deletions > 0 {
        item["additions"] = json!(computed.additions);
        item["deletions"] = json!(computed.deletions);
        item["diff"] = json!(computed.diff);
    }
    if computed.truncated {
        item["truncated"] = json!(true);
    }
}

pub(super) fn truncate_detail(text: &str) -> String {
    if text.len() <= MAX_ERROR_DETAIL_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_ERROR_DETAIL_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

fn split_path_and_line(raw: &str) -> (String, Option<usize>) {
    let s = raw.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`');
    if s.is_empty() {
        return (String::new(), None);
    }
    // 处理 #L12 或 #L12-L20
    if let Some(idx) = s.rfind("#L").or_else(|| s.rfind("#l")) {
        let line_part = &s[idx + 2..];
        let digits: String = line_part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(line) = digits.parse::<usize>() {
            if line > 0 {
                return (s[..idx].to_owned(), Some(line));
            }
        }
    }
    // 处理 :12 或 :12-30 或 :12:4（注意避免误伤 Windows 盘符 C:\）
    if let Some(colon) = s.rfind(':') {
        if colon > 2 {
            let tail = &s[colon + 1..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            let rest = &tail[digits.len()..];
            let valid_suffix = rest.is_empty()
                || rest.starts_with('-')
                || rest.starts_with(':');
            if !digits.is_empty() && valid_suffix {
                if let Ok(line) = digits.parse::<usize>() {
                    if line > 0 {
                        return (s[..colon].to_owned(), Some(line));
                    }
                }
            }
        }
    }
    (s.to_owned(), None)
}

pub(super) fn extract_path_from_title(title: &str) -> Option<(String, Option<usize>)> {
    let mut s = title.trim();
    if s.is_empty() {
        return None;
    }
    const PREFIXES: &[&str] = &[
        "file",
        "read",
        "reading",
        "edit",
        "edited",
        "editing",
        "write",
        "wrote",
        "writing",
        "update",
        "updated",
        "create",
        "created",
        "delete",
        "deleted",
        "view",
        "viewed",
        "analyze",
        "analyzed",
        "modify",
        "modified",
        "patch",
        "open",
        "读取",
        "编辑",
        "修改",
        "写入",
        "新建",
        "删除",
        "查看",
    ];
    let lower = s.to_lowercase();
    for p in PREFIXES {
        if lower.starts_with(p) {
            let rest = &s[p.len()..];
            if rest.is_empty()
                || rest.starts_with(' ')
                || rest.starts_with(':')
                || rest.starts_with('：')
            {
                s = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：');
                break;
            }
        }
    }
    if s.is_empty() {
        return None;
    }
    let (path, line) = split_path_and_line(s);
    if path.is_empty() {
        return None;
    }
    let looks_like_path = path.contains('/')
        || path.contains('\\')
        || path.starts_with("file://")
        || path.rsplit('.').next().is_some_and(|ext| {
            !ext.is_empty()
                && ext.len() <= 10
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && path.contains('.')
        });
    if looks_like_path {
        Some((path, line))
    } else {
        None
    }
}

fn extract_path_from_raw_input(raw: &Value) -> Option<(String, Option<usize>)> {
    let obj = raw.as_object()?;
    let path = [
        "path",
        "Path",
        "filePath",
        "file_path",
        "target_file",
        "TargetFile",
        "AbsolutePath",
        "file",
        "uri",
    ]
    .iter()
    .find_map(|k| obj.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))?;
    let line = ["line", "startLine", "start_line", "StartLine"]
        .iter()
        .find_map(|k| obj.get(*k).and_then(Value::as_u64))
        .map(|n| n as usize)
        .filter(|&n| n > 0);
    let (clean, parsed_line) = split_path_and_line(path);
    if clean.is_empty() {
        None
    } else {
        Some((clean, line.or(parsed_line)))
    }
}

fn file_path_key(normalized: &str) -> String {
    let b = normalized.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        normalized.to_lowercase()
    } else {
        normalized.to_owned()
    }
}

fn push_or_merge_file(out: &mut Vec<Value>, mut entry: Value) {
    let Some(raw_path) = entry["path"].as_str().filter(|s| !s.is_empty()) else {
        return;
    };
    let normalized = crate::fs::normalize_external_path(raw_path);
    if normalized.is_empty() {
        return;
    }
    if let Some(obj) = entry.as_object_mut() {
        obj.insert("path".into(), json!(normalized));
    }
    crate::fs::allow_external_file(&normalized);
    let key = file_path_key(&normalized);
    if let Some(existing) = out
        .iter_mut()
        .find(|item| item["path"].as_str().is_some_and(|p| file_path_key(p) == key))
    {
        if let (Some(dst), Some(src)) = (existing.as_object_mut(), entry.as_object()) {
            for (k, v) in src {
                if v.is_null() || v.as_str() == Some("") {
                    continue;
                }
                if k == "line" && dst.contains_key("line") {
                    continue;
                }
                dst.insert(k.clone(), v.clone());
            }
        }
        return;
    }
    out.push(entry);
}

pub(super) fn merge_file_arrays(dst: &mut Vec<Value>, src: &[Value]) {
    for entry in src {
        push_or_merge_file(dst, entry.clone());
    }
}

/// 从 ACP `tool_call` / `tool_call_update` 中提取结构化文件操作项（路径、行号与紧凑 Diff）。
pub(super) fn extract_acp_files(u: &Value) -> Vec<Value> {
    let mut files = Vec::new();
    let kind = u["kind"].as_str().unwrap_or_default();
    let title_path = u["title"].as_str().and_then(extract_path_from_title);
    let raw_input_path = extract_path_from_raw_input(&u["rawInput"]);
    let loc_first = u["locations"].as_array().and_then(|arr| {
        arr.iter().find_map(|loc| {
            let p = loc["path"].as_str().filter(|s| !s.is_empty())?;
            let line = loc["line"].as_u64().map(|n| n as usize).filter(|&n| n > 0);
            Some((p.to_owned(), line))
        })
    });

    if let Some(content) = u["content"].as_array() {
        for c in content {
            let is_diff = c["type"].as_str() == Some("diff")
                || c.get("newText").and_then(Value::as_str).is_some()
                || c.get("oldText").and_then(Value::as_str).is_some();
            if !is_diff {
                continue;
            }
            let path = c["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| loc_first.as_ref().map(|(p, _)| p.clone()))
                .or_else(|| raw_input_path.as_ref().map(|(p, _)| p.clone()))
                .or_else(|| title_path.as_ref().map(|(p, _)| p.clone()));
            let Some(path) = path else {
                continue;
            };
            let old_text = c["oldText"].as_str();
            let new_text = c["newText"].as_str().unwrap_or_default();
            let computed = compute_unified_diff(&path, old_text, new_text);
            let mut item = json!({ "path": path });
            apply_computed_diff(&mut item, computed, loc_first.as_ref().and_then(|(_, l)| *l));
            push_or_merge_file(&mut files, item);
        }
    }

    if let Some(locations) = u["locations"].as_array() {
        for loc in locations {
            let Some(path) = loc["path"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let mut item = json!({ "path": path });
            if let Some(line) = loc["line"].as_u64().filter(|&n| n > 0) {
                item["line"] = json!(line);
            }
            push_or_merge_file(&mut files, item);
        }
    }

    let is_file_kind = matches!(kind, "read" | "edit" | "delete" | "move");
    if files.is_empty() && is_file_kind {
        if let Some((path, line)) = raw_input_path.or(title_path) {
            let mut item = json!({ "path": path });
            if let Some(l) = line {
                item["line"] = json!(l);
            }
            push_or_merge_file(&mut files, item);
        }
    }

    files
}

/// 从 Codex `fileChange` 的 `changes` 字段提取结构化文件变更项。
pub(super) fn extract_codex_file_changes(changes: &Value) -> Vec<Value> {
    let mut files = Vec::new();
    let entries: Vec<(Option<String>, &Value)> = if let Some(arr) = changes.as_array() {
        arr.iter().map(|v| (None, v)).collect()
    } else if let Some(map) = changes.as_object() {
        map.iter().map(|(k, v)| (Some(k.clone()), v)).collect()
    } else {
        return files;
    };

    for (key_path, entry) in entries {
        let Some(path) = entry["path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or(key_path)
        else {
            continue;
        };
        let mut item = json!({ "path": path });
        if let Some(raw_diff) = entry["diff"].as_str().filter(|s| !s.trim().is_empty()) {
            let (normalized, truncated) = ensure_unified_headers(&path, raw_diff);
            let (additions, deletions, first_line) = parse_unified_diff_stats(&normalized);
            item["diff"] = json!(normalized);
            item["additions"] = json!(additions);
            item["deletions"] = json!(deletions);
            if truncated {
                item["truncated"] = json!(true);
            }
            if let Some(line) = first_line {
                item["line"] = json!(line);
            }
        } else if let Some(new_text) = entry["newText"].as_str().or_else(|| entry["content"].as_str()) {
            let computed = compute_unified_diff(&path, entry["oldText"].as_str(), new_text);
            apply_computed_diff(&mut item, computed, None);
        }
        push_or_merge_file(&mut files, item);
    }

    files
}
