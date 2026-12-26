use super::{digest, Change, Repo, Request, Result, Status, STALE};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MAX_CONFLICT_BYTES: u64 = 2 * 1024 * 1024;
const CONTEXT_LINES: usize = 2;

#[derive(Debug, Clone)]
struct RawBlock {
    open_idx: usize,
    close_idx: usize,
    current_label: String,
    current_start: usize,
    current_end: usize,
    base_label: Option<String>,
    base_start: usize,
    base_end: usize,
    incoming_label: String,
    incoming_start: usize,
    incoming_end: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictBlockView {
    pub index: usize,
    pub current_label: String,
    pub incoming_label: String,
    pub base_label: Option<String>,
    pub before_context: Vec<String>,
    pub current_lines: Vec<String>,
    pub base_lines: Option<Vec<String>>,
    pub incoming_lines: Vec<String>,
    pub after_context: Vec<String>,
}

fn split_lines_keep_eol(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split_inclusive('\n').collect()
    }
}

fn strip_eol(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn detect_eol(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn match_marker(
    line: &str,
    ch: char,
    min_len: usize,
    exact_len: Option<usize>,
) -> Option<(usize, String)> {
    let content = strip_eol(line);
    let count = content.bytes().take_while(|&b| b == ch as u8).count();
    if let Some(exact) = exact_len {
        if count != exact {
            return None;
        }
    } else if count < min_len {
        return None;
    }
    let rest = &content[count..];
    if ch == '=' {
        return rest.is_empty().then(|| (count, String::new()));
    }
    (rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t'))
        .then(|| (count, rest.trim().to_string()))
}

fn parse_blocks(lines: &[&str]) -> std::result::Result<Vec<RawBlock>, ()> {
    enum Phase {
        Current,
        Base,
        Incoming,
    }
    struct OpenBlock {
        phase: Phase,
        open_idx: usize,
        marker_len: usize,
        current_label: String,
        current_start: usize,
        current_end: usize,
        base_label: Option<String>,
        base_start: usize,
        base_end: usize,
        incoming_start: usize,
    }

    let mut cur: Option<OpenBlock> = None;
    let mut blocks = Vec::new();

    for (idx, &line) in lines.iter().enumerate() {
        let Some(open) = cur.as_mut() else {
            if let Some((marker_len, current_label)) = match_marker(line, '<', 7, None) {
                cur = Some(OpenBlock {
                    phase: Phase::Current,
                    open_idx: idx,
                    marker_len,
                    current_label,
                    current_start: idx + 1,
                    current_end: 0,
                    base_label: None,
                    base_start: 0,
                    base_end: 0,
                    incoming_start: 0,
                });
            }
            continue;
        };

        if match_marker(line, '<', 7, None).is_some() {
            return Err(());
        }
        let n = open.marker_len;
        match open.phase {
            Phase::Current => {
                if let Some((_, label)) = match_marker(line, '|', n, Some(n)) {
                    open.current_end = idx;
                    open.base_label = Some(label);
                    open.base_start = idx + 1;
                    open.phase = Phase::Base;
                } else if match_marker(line, '=', n, Some(n)).is_some() {
                    open.current_end = idx;
                    open.incoming_start = idx + 1;
                    open.phase = Phase::Incoming;
                }
            }
            Phase::Base => {
                if match_marker(line, '=', n, Some(n)).is_some() {
                    open.base_end = idx;
                    open.incoming_start = idx + 1;
                    open.phase = Phase::Incoming;
                }
            }
            Phase::Incoming => {
                if let Some((_, incoming_label)) = match_marker(line, '>', n, Some(n)) {
                    let done = cur.take().unwrap();
                    blocks.push(RawBlock {
                        open_idx: done.open_idx,
                        close_idx: idx,
                        current_label: done.current_label,
                        current_start: done.current_start,
                        current_end: done.current_end,
                        base_label: done.base_label,
                        base_start: done.base_start,
                        base_end: done.base_end,
                        incoming_label,
                        incoming_start: done.incoming_start,
                        incoming_end: idx,
                    });
                }
            }
        }
    }

    if cur.is_some() {
        return Err(());
    }
    Ok(blocks)
}

fn to_view_blocks(lines: &[&str], blocks: &[RawBlock]) -> Vec<ConflictBlockView> {
    blocks
        .iter()
        .enumerate()
        .map(|(index, b)| {
            let prev_limit = if index == 0 {
                0
            } else {
                blocks[index - 1].close_idx + 1
            };
            let before_start = b.open_idx.saturating_sub(CONTEXT_LINES).max(prev_limit);
            let next_limit = if index + 1 == blocks.len() {
                lines.len()
            } else {
                blocks[index + 1].open_idx
            };
            let after_end = (b.close_idx + 1 + CONTEXT_LINES).min(next_limit);
            ConflictBlockView {
                index,
                current_label: b.current_label.clone(),
                incoming_label: b.incoming_label.clone(),
                base_label: b.base_label.clone(),
                before_context: lines[before_start..b.open_idx]
                    .iter()
                    .map(|l| strip_eol(l).to_string())
                    .collect(),
                current_lines: lines[b.current_start..b.current_end]
                    .iter()
                    .map(|l| strip_eol(l).to_string())
                    .collect(),
                base_lines: b.base_label.as_ref().map(|_| {
                    lines[b.base_start..b.base_end]
                        .iter()
                        .map(|l| strip_eol(l).to_string())
                        .collect()
                }),
                incoming_lines: lines[b.incoming_start..b.incoming_end]
                    .iter()
                    .map(|l| strip_eol(l).to_string())
                    .collect(),
                after_context: lines[b.close_idx + 1..after_end]
                    .iter()
                    .map(|l| strip_eol(l).to_string())
                    .collect(),
            }
        })
        .collect()
}

fn apply_block_choice(raw_text: &str, block_index: usize, choice: &str) -> Result<String> {
    let (bom, body) = match raw_text.strip_prefix('\u{FEFF}') {
        Some(rest) => ("\u{FEFF}", rest),
        None => ("", raw_text),
    };
    let lines = split_lines_keep_eol(body);
    let blocks = parse_blocks(&lines)
        .map_err(|_| "Conflict markers are nested or malformed. Edit the file manually.")?;
    let block = blocks
        .get(block_index)
        .ok_or("Conflict block not found. Refresh and try again.")?;

    let current = &lines[block.current_start..block.current_end];
    let incoming = &lines[block.incoming_start..block.incoming_end];
    let fallback_eol = detect_eol(lines[block.open_idx]);
    let closing_has_eol = lines[block.close_idx].ends_with('\n');

    let mut replacement = String::new();
    let push_slice = |out: &mut String, slice: &[&str], need_eol_after: bool| {
        for part in slice {
            out.push_str(part);
        }
        if need_eol_after && !slice.is_empty() && !out.ends_with('\n') {
            out.push_str(fallback_eol);
        }
    };

    match choice {
        "current" => push_slice(&mut replacement, current, false),
        "incoming" => push_slice(&mut replacement, incoming, false),
        "both" => {
            push_slice(&mut replacement, current, !incoming.is_empty());
            push_slice(&mut replacement, incoming, false);
        }
        _ => return Err("Unknown conflict resolution choice.".into()),
    }

    if !closing_has_eol {
        if let Some(stripped) = replacement.strip_suffix("\r\n") {
            replacement.truncate(stripped.len());
        } else if let Some(stripped) = replacement.strip_suffix('\n') {
            replacement.truncate(stripped.len());
        }
    }

    let mut result = String::with_capacity(raw_text.len());
    result.push_str(bom);
    for part in &lines[..block.open_idx] {
        result.push_str(part);
    }
    result.push_str(&replacement);
    for part in &lines[block.close_idx + 1..] {
        result.push_str(part);
    }
    Ok(result)
}

fn is_binary(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(8192);
    bytes[..check_len].contains(&0)
}

pub(super) fn resolve_contained_file(root: &Path, rel: &str) -> std::result::Result<PathBuf, &'static str> {
    use std::path::Component;
    let rel_path = Path::new(rel);
    if rel_path.as_os_str().is_empty()
        || rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("unsupported");
    }
    let target = root.join(rel_path);
    let meta = match target.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("missing"),
        Err(_) => return Err("unsupported"),
    };
    if !meta.is_file() {
        return Err("unsupported");
    }
    let root_canon = std::fs::canonicalize(root).map_err(|_| "unsupported")?;
    let canon = std::fs::canonicalize(&target).map_err(|_| "unsupported")?;
    if !canon.starts_with(&root_canon) {
        return Err("unsupported");
    }
    Ok(canon)
}

fn read_text_file(root: &Path, rel: &str) -> std::result::Result<(PathBuf, String, Vec<u8>), &'static str> {
    let path = resolve_contained_file(root, rel)?;
    let meta = std::fs::metadata(&path).map_err(|_| "unsupported")?;
    if meta.len() > MAX_CONFLICT_BYTES {
        return Err("too_large");
    }
    let bytes = std::fs::read(&path).map_err(|_| "unsupported")?;
    if is_binary(&bytes) {
        return Err("binary");
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "binary")?.to_string();
    Ok((path, text, bytes))
}

impl Repo {
    pub(super) async fn unmerged_sides(&self, path: &str) -> (bool, bool) {
        let raw = self
            .git(&["ls-files", "-u", "-z", "--", path])
            .await
            .unwrap_or_default();
        let (mut ours, mut theirs) = (false, false);
        for rec in raw.split_terminator('\0') {
            let Some((meta, _)) = rec.split_once('\t') else {
                continue;
            };
            match meta.split_whitespace().nth(2) {
                Some("2") => ours = true,
                Some("3") => theirs = true,
                _ => (),
            }
        }
        (ours, theirs)
    }

    pub(super) async fn inspect_conflict(&self, path: &str) -> Result<Value> {
        let s = self.status().await?;
        let file = s
            .files
            .iter()
            .find(|f| f.path == path && f.conflict)
            .ok_or(STALE)?;
        let code = format!("{}{}", file.index, file.work);
        let (has_ours, has_theirs) = self.unmerged_sides(path).await;
        let base_json = |kind: &str, proof: &str, blocks: Vec<ConflictBlockView>| {
            json!({
                "kind": kind,
                "path": path,
                "code": code,
                "operation": s.operation,
                "hasOurs": has_ours,
                "hasTheirs": has_theirs,
                "proof": proof,
                "blocks": blocks,
            })
        };

        if file.submodule || path.ends_with('/') {
            return Ok(base_json("submodule", "", Vec::new()));
        }

        let root = self.root.clone();
        let rel = path.to_string();
        let outcome = tokio::task::spawn_blocking(move || match read_text_file(&root, &rel) {
            Err(kind) => (kind, String::new(), Vec::new()),
            Ok((_, text, bytes)) => {
                let proof = digest(&bytes);
                let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
                let lines = split_lines_keep_eol(body);
                match parse_blocks(&lines) {
                    Err(()) => ("malformed", proof, Vec::new()),
                    Ok(raw) if raw.is_empty() => ("no_markers", proof, Vec::new()),
                    Ok(raw) => ("text", proof, to_view_blocks(&lines, &raw)),
                }
            }
        })
        .await
        .map_err(|e| e.to_string())?;

        Ok(base_json(outcome.0, &outcome.1, outcome.2))
    }

    pub(super) async fn resolve_conflict(&self, r: &Request, s: &Status) -> Result<Value> {
        let file: &Change = s
            .files
            .iter()
            .find(|f| f.path == r.path && f.conflict)
            .ok_or(STALE)?;
        if file.submodule || file.path.ends_with('/') {
            return Err("Handle conflicted submodules or nested repositories manually.".into());
        }
        match r.mode.as_str() {
            "block" => {
                let block_idx = r.index.ok_or("Missing conflict block index.")?;
                let root = self.root.clone();
                let rel = file.path.clone();
                let expected_proof = r.proof.clone();
                let choice = r.choice.clone();
                tokio::task::spawn_blocking(move || -> Result<()> {
                    let (target, text, bytes) = read_text_file(&root, &rel)
                        .map_err(|_| "Cannot edit this conflicted file inline. Open it manually.")?;
                    if expected_proof != digest(&bytes) {
                        return Err(STALE.into());
                    }
                    let updated = apply_block_choice(&text, block_idx, &choice)?;
                    std::fs::write(&target, updated.as_bytes()).map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())??;
            }
            "ours" | "theirs" => {
                let (has_ours, has_theirs) = self.unmerged_sides(&file.path).await;
                let has_side = if r.mode == "ours" { has_ours } else { has_theirs };
                if has_side {
                    let flag = if r.mode == "ours" { "--ours" } else { "--theirs" };
                    self.git(&["checkout", flag, "--", &file.path]).await?;
                    self.git(&["add", "--", &file.path]).await?;
                } else {
                    self.git(&["rm", "-f", "--", &file.path]).await?;
                }
            }
            "delete" => {
                self.git(&["rm", "-f", "--", &file.path]).await?;
            }
            "mark" => {
                let target = self.root.join(&file.path);
                if target.symlink_metadata().is_ok() {
                    let mut pathspec = file.path.clone();
                    pathspec.push('\0');
                    self.run(
                        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
                        pathspec.as_bytes(),
                    )
                    .await?;
                } else {
                    self.git(&["rm", "--cached", "-f", "--", &file.path]).await?;
                }
            }
            _ => return Err("Unknown conflict resolution action.".into()),
        }
        Ok(Value::Null)
    }

    pub(super) async fn finish_operation(&self, op: &str, s: &Status) -> Result<Value> {
        let git_op = match s.operation.as_str() {
            "merge" => "merge",
            "rebase" => "rebase",
            "cherry-pick" => "cherry-pick",
            "revert" => "revert",
            _ => return Err(STALE.into()),
        };
        if op == "abort" {
            self.git(&[git_op, "--abort"]).await?;
            return Ok(Value::Null);
        }
        if op == "continue" {
            if s.files.iter().any(|f| f.conflict) {
                return Err("Resolve all conflicts before continuing.".into());
            }
            let res = self.git(&[git_op, "--continue"]).await;
            if let Err(err) = res {
                let next = self.status().await?;
                if next.files.iter().any(|f| f.conflict) {
                    return Err("[CREEL_ERR:GIT_CONFLICT] Next step produced new conflicts. Resolve them in Merge Changes.".into());
                }
                return Err(err);
            }
            return Ok(Value::Null);
        }
        Err("Unknown Git operation.".into())
    }
}

#[cfg(test)]
pub(super) mod tests_support {
    use super::*;

    pub fn parse_and_view(text: &str) -> std::result::Result<Vec<ConflictBlockView>, ()> {
        let body = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let lines = split_lines_keep_eol(body);
        let raw = parse_blocks(&lines)?;
        Ok(to_view_blocks(&lines, &raw))
    }

    pub fn apply(text: &str, idx: usize, choice: &str) -> Result<String> {
        apply_block_choice(text, idx, choice)
    }

    pub fn check_contained(root: &Path, rel: &str) -> std::result::Result<PathBuf, &'static str> {
        resolve_contained_file(root, rel)
    }
}
