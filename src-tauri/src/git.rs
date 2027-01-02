mod conflicts;
mod stash;
pub mod watcher;

use super::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::timeout,
};

type Result<T> = std::result::Result<T, String>;
const STALE: &str = "[CREEL_ERR:GIT_STALE] Repository changed. Refresh and review again before committing.";
const LIMIT: usize = 8 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(120);
const AUTO_FETCH_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Default)]
struct RemoteCoordinator {
    manual_active: HashMap<PathBuf, usize>,
    auto_cancel: HashMap<PathBuf, watch::Sender<bool>>,
}

fn remote_coordinator() -> &'static Mutex<RemoteCoordinator> {
    static COORD: OnceLock<Mutex<RemoteCoordinator>> = OnceLock::new();
    COORD.get_or_init(|| Mutex::new(RemoteCoordinator::default()))
}

fn lock_coordinator() -> std::sync::MutexGuard<'static, RemoteCoordinator> {
    remote_coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

struct AutoFetchGuard {
    key: PathBuf,
    tx: watch::Sender<bool>,
}

impl Drop for AutoFetchGuard {
    fn drop(&mut self) {
        let mut coord = lock_coordinator();
        if coord
            .auto_cancel
            .get(&self.key)
            .is_some_and(|cur| cur.same_channel(&self.tx))
        {
            coord.auto_cancel.remove(&self.key);
        }
    }
}

struct ManualRemoteGuard {
    key: PathBuf,
}

impl ManualRemoteGuard {
    async fn acquire(root: &Path) -> Self {
        let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let tx = {
            let mut coord = lock_coordinator();
            *coord.manual_active.entry(key.clone()).or_insert(0) += 1;
            coord.auto_cancel.remove(&key)
        };
        if let Some(cancel) = tx {
            let _ = cancel.send(true);
            // 等待后台子进程被 drop/回收，避免并发争抢远端 ref 锁
            let _ = timeout(Duration::from_secs(2), cancel.closed()).await;
        }
        Self { key }
    }
}

impl Drop for ManualRemoteGuard {
    fn drop(&mut self) {
        let mut coord = lock_coordinator();
        if let Some(count) = coord.manual_active.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                coord.manual_active.remove(&self.key);
            }
        }
    }
}

fn try_begin_auto_fetch(root: &Path) -> Option<(AutoFetchGuard, watch::Receiver<bool>)> {
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut coord = lock_coordinator();
    if coord.manual_active.contains_key(&key) || coord.auto_cancel.contains_key(&key) {
        return None;
    }
    let (tx, rx) = watch::channel(false);
    coord.auto_cancel.insert(key.clone(), tx.clone());
    Some((AutoFetchGuard { key, tx }, rx))
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Request {
    op: String,
    version: String,
    path: String,
    staged: bool,
    hash: String,
    message: String,
    name: String,
    remote: String,
    limit: usize,
    proof: String,
    mode: String,
    index: Option<usize>,
    choice: String,
    query: String,
    author: String,
}
#[derive(Default, Serialize, Debug)]
struct Stash {
    hash: String,
    title: String,
    time: String,
    untracked: Option<String>,
}
#[derive(Default, Serialize, Debug)]
struct Status {
    stashes: Vec<Stash>,
    root: String,
    branch: String,
    oid: String,
    upstream: String,
    ahead: usize,
    behind: usize,
    version: String,
    operation: String,
    #[serde(rename = "mergeMessage", skip_serializing_if = "String::is_empty")]
    merge_message: String,
    files: Vec<Change>,
}
#[derive(Serialize, Debug)]
struct Change {
    path: String,
    original: Option<String>,
    index: String,
    work: String,
    conflict: bool,
    submodule: bool,
}

fn escape_posix_ere(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn is_hex_prefix(raw: &str) -> bool {
    (4..=64).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_numstat(raw: &str, untracked: Option<bool>) -> Vec<Value> {
    let mut files = vec![];
    for row in raw.split_terminator('\0') {
        let mut cols = row.splitn(3, '\t');
        if let (Some(add), Some(del), Some(path)) = (cols.next(), cols.next(), cols.next()) {
            let mut item = json!({"add": add, "del": del, "path": path});
            if let Some(flag) = untracked {
                item["untracked"] = json!(flag);
            }
            files.push(item);
        }
    }
    files
}

fn redact_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some((_, host)) = authority.rsplit_once('@') {
            return format!("{scheme}://{host}{tail}");
        }
    }
    url.to_string()
}

fn sanitize_git_error(raw: &str, proxy_url: Option<&str>) -> String {
    let trimmed = raw.trim();
    let cleaned = if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let redacted = redact_url(proxy);
        if redacted != proxy && trimmed.contains(proxy) {
            std::borrow::Cow::Owned(trimmed.replace(proxy, &redacted))
        } else {
            std::borrow::Cow::Borrowed(trimmed)
        }
    } else {
        std::borrow::Cow::Borrowed(trimmed)
    };
    cleaned.chars().take(1500).collect()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:02x?}", Sha256::digest(bytes).as_slice())
}
fn parse_merge_message(raw: &str) -> String {
    raw.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn parse_status(raw: &str) -> Result<Status> {
    let mut s = Status {
        version: digest(raw.as_bytes()),
        ..Default::default()
    };
    let mut records = raw.split_terminator('\0');
    while let Some(row) = records.next() {
        if let Some(header) = row.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').ok_or("Incomplete Git branch header")?;
            match key {
                "branch.head" if value != "(detached)" => s.branch = value.into(),
                "branch.oid" if value != "(initial)" => s.oid = value.into(),
                "branch.upstream" => s.upstream = value.into(),
                "branch.ab" => {
                    let (a, b) = value.split_once(" -").ok_or("Invalid upstream status")?;
                    s.ahead = a.parse().unwrap_or_default();
                    s.behind = b.parse().unwrap_or_default();
                }
                _ => (),
            }
            continue;
        }
        let n = match row.as_bytes().first() {
            Some(b'1') => 9,
            Some(b'2') => 10,
            Some(b'u') => 11,
            Some(b'?') => 2,
            _ => return Err("Unrecognized Git status".into()),
        };
        let fields: Vec<_> = row.splitn(n, ' ').collect();
        if fields.len() != n {
            return Err("Incomplete Git status".into());
        }
        let (index, work) = if n == 2 {
            ("", "?")
        } else {
            let xy = fields[1];
            (
                xy.get(..1).ok_or("Invalid status")?,
                xy.get(1..2).ok_or("Invalid status")?,
            )
        };
        let original = if n == 10 {
            Some(records.next().ok_or("Missing original path")?.into())
        } else {
            None
        };
        s.files.push(Change {
            path: fields[n - 1].into(),
            original,
            index: index.replace('.', ""),
            work: work.replace('.', ""),
            conflict: n == 11,
            submodule: n != 2 && fields[2].starts_with('S'),
        });
    }
    Ok(s)
}

struct Repo {
    root: PathBuf,
    git_dir: PathBuf,
}
impl Repo {
    fn from_dir(dir: PathBuf) -> Self {
        let git_dir = dir.join(".git");
        Self { root: dir, git_dir }
    }
    async fn run(&self, args: &[&str], input: &[u8]) -> Result<String> {
        self.run_git(args, input, false, GIT_TIMEOUT).await
    }
    fn build_git_command(
        root: &Path,
        args: &[&str],
        background: bool,
        proxy_url: Option<&str>,
    ) -> Command {
        let mut cmd = Command::new("git");
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut global_args = vec![
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "color.ui=false",
        ];
        // git stash push --include-untracked 内部调用 clean 时不兼容全局 --literal-pathspecs（Git 2.40 会残留未跟踪文件）
        if args.first() != Some(&"stash") {
            global_args.insert(2, "--literal-pathspecs");
        }
        crate::config::apply_proxy_env(&mut cmd, proxy_url);
        if background {
            global_args.extend(["-c", "credential.interactive=false", "-c", "core.askPass="]);
            cmd.env("GCM_INTERACTIVE", "never")
                .env("GIT_ASKPASS", "")
                .env("SSH_ASKPASS_REQUIRE", "never")
                .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        cmd.current_dir(root)
            .args(global_args)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cmd
    }
    async fn run_git(
        &self,
        args: &[&str],
        input: &[u8],
        background: bool,
        limit_duration: Duration,
    ) -> Result<String> {
        let diff = args.contains(&"--patch");
        let max = if diff { 512 * 1024 } else { LIMIT };
        let proxy = crate::config::current_effective_proxy();
        let mut cmd = Self::build_git_command(&self.root, args, background, proxy.as_deref());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Git. Check installation and PATH. {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap().take((max + 1) as u64);
        let mut stderr = child.stderr.take().unwrap().take(65537);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let work = async {
            let send = async move {
                let _ = stdin.write_all(input).await;
                drop(stdin);
            };
            let read = async {
                stdout
                    .read_to_end(&mut out)
                    .await
                    .map_err(|e| e.to_string())?;
                if out.len() > max {
                    return Err(if diff {
                        "[CREEL_ERR:GIT_DIFF_TOO_LARGE] Diff exceeds 512 KiB. Open the file in an editor to inspect."
                    } else {
                        "Git output too large. Please narrow the scope."
                    }
                    .to_string());
                }
                Ok(())
            };
            let errors = async {
                stderr
                    .read_to_end(&mut err)
                    .await
                    .map_err(|e| e.to_string())?;
                if err.len() > 65536 {
                    return Err("Git error output too long.".to_string());
                }
                Ok(())
            };
            let wait = async { child.wait().await.map_err(|e| e.to_string()) };
            let (_, _, _, status) = tokio::try_join!(
                async {
                    send.await;
                    Ok(())
                },
                read,
                errors,
                wait
            )?;
            if !status.success() && !(args.contains(&"--no-index") && status.code() == Some(1)) {
                let msg = String::from_utf8_lossy(&err);
                let reason = if msg.trim().is_empty() {
                    String::from_utf8_lossy(&out)
                } else {
                    msg
                };
                return Err(sanitize_git_error(&reason, proxy.as_deref()));
            }
            if diff {
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            String::from_utf8(out).map_err(|_| "Git output contains unrecognized encoding.".into())
        };
        timeout(limit_duration, work)
            .await
            .map_err(|_| "[CREEL_ERR:GIT_TIMEOUT] Git operation timed out. Check repository status and authentication.")?
    }
    async fn upstream_remote(&self, branch: &str) -> Result<Option<String>> {
        if branch.is_empty() {
            return Ok(None);
        }
        let local = format!("refs/heads/{branch}");
        let raw = self
            .git(&["for-each-ref", "--format=%(upstream:remotename)", &local])
            .await?;
        let remote = raw.trim();
        if remote.is_empty() {
            Ok(None)
        } else {
            Ok(Some(remote.to_string()))
        }
    }
    async fn auto_fetch(&self, mode: &str) -> Result<Value> {
        let Some((_guard, mut cancel_rx)) = try_begin_auto_fetch(&self.root) else {
            return Ok(json!({"fetched": false, "skipped": true}));
        };
        let fetch_all = mode == "all";
        let remote = if fetch_all {
            None
        } else {
            let branch = self
                .git(&["rev-parse", "--abbrev-ref", "HEAD"])
                .await
                .unwrap_or_default();
            let branch = branch.trim();
            if branch == "HEAD" || branch.is_empty() {
                return Ok(json!({"fetched": false, "skipped": true}));
            }
            match self.upstream_remote(branch).await? {
                Some(name) => Some(name),
                None => return Ok(json!({"fetched": false, "skipped": true})),
            }
        };
        let args: Vec<&str> = if let Some(ref r) = remote {
            vec![
                "fetch",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--no-prune",
                "--quiet",
                "--",
                r.as_str(),
            ]
        } else {
            vec![
                "fetch",
                "--all",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--no-prune",
                "--quiet",
            ]
        };
        let cancelled = async {
            while !*cancel_rx.borrow() {
                if cancel_rx.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        };
        tokio::select! {
            biased;
            _ = cancelled => Ok(json!({"fetched": false, "skipped": true})),
            res = self.run_git(&args, &[], true, AUTO_FETCH_TIMEOUT) => {
                res?;
                Ok(json!({"fetched": true, "skipped": false}))
            }
        }
    }
    async fn git(&self, args: &[&str]) -> Result<String> {
        self.run(args, &[]).await
    }
    async fn open(dir: PathBuf) -> Result<Self> {
        let raw = Self::from_dir(dir)
            .git(&["rev-parse", "--show-toplevel", "--absolute-git-dir"])
            .await?;
        let mut lines = raw.lines();
        let root = lines
            .next()
            .ok_or("Unable to determine Git repository root.")?
            .trim_end_matches('\r');
        let git_dir = lines
            .next()
            .ok_or("Unable to determine Git metadata directory.")?
            .trim_end_matches('\r');
        Ok(Self {
            root: PathBuf::from(root),
            git_dir: PathBuf::from(git_dir),
        })
    }
    fn reveal_path(&self, rel: &str) -> Result<Value> {
        use std::path::Component;
        let rel_path = std::path::Path::new(rel);
        if rel_path.as_os_str().is_empty() || rel_path.is_absolute() {
            return Err("Invalid repository path.".into());
        }
        if rel_path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err("Invalid repository path.".into());
        }
        let root_canon = std::fs::canonicalize(&self.root).map_err(|e| e.to_string())?;
        let mut candidate = self.root.join(rel_path);
        while candidate.symlink_metadata().is_err() {
            match candidate.parent() {
                Some(parent) if parent.starts_with(&self.root) => candidate = parent.to_path_buf(),
                _ => {
                    candidate = self.root.clone();
                    break;
                }
            }
        }
        let canon = std::fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
        if !canon.starts_with(&root_canon) {
            return Err("Path escapes repository root.".into());
        }
        crate::fs::reveal_at(&canon)
    }
    fn operation(&self) -> String {
        if self.git_dir.join("rebase-merge").is_dir() || self.git_dir.join("rebase-apply").is_dir() {
            "rebase".into()
        } else if self.git_dir.join("MERGE_HEAD").is_file() {
            "merge".into()
        } else if self.git_dir.join("CHERRY_PICK_HEAD").is_file() {
            "cherry-pick".into()
        } else if self.git_dir.join("REVERT_HEAD").is_file() {
            "revert".into()
        } else {
            String::new()
        }
    }
    fn read_merge_message(&self) -> String {
        std::fs::read_to_string(self.git_dir.join("MERGE_MSG"))
            .ok()
            .map(|raw| parse_merge_message(&raw))
            .unwrap_or_default()
    }
    async fn status(&self) -> Result<Status> {
        let raw = self
            .git(&[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=all",
                "--renames",
            ])
            .await?;
        let mut s = parse_status(&raw)?;
        let (list, stashes) = self.stashes().await?;
        s.stashes = stashes;
        s.operation = self.operation();
        if s.operation == "merge" {
            s.merge_message = self.read_merge_message();
        }
        if !s.operation.is_empty() || !list.is_empty() {
            let combined = format!("{}\n# op {}\n# stash {}", raw, s.operation, list);
            s.version = digest(combined.as_bytes());
        }
        s.root = self.root.display().to_string();
        Ok(s)
    }
    async fn branches(&self) -> Result<Value> {
        let refs = self
            .git(&[
                "for-each-ref",
                "--format=%(refname)%00%(symref)%00%(objectname)",
                "refs/heads",
                "refs/remotes",
            ])
            .await?;
        let mut local = vec![];
        let mut remote = vec![];
        for line in refs.lines() {
            let fields: Vec<_> = line.split('\0').collect();
            if fields.len() != 3 || !fields[1].is_empty() {
                continue;
            }
            if let Some(name) = fields[0].strip_prefix("refs/heads/") {
                local.push(json!({"name":name,"oid":fields[2]}));
            } else if let Some(name) = fields[0].strip_prefix("refs/remotes/") {
                remote.push(name)
            }
        }
        let remotes = self.git(&["remote"]).await?;
        let remote_names: Vec<_> = remotes.lines().filter(|n| !n.is_empty()).collect();
        let verbose = self.git(&["remote", "-v"]).await.unwrap_or_default();
        let mut remote_urls: std::collections::BTreeMap<String, (String, String)> =
            std::collections::BTreeMap::new();
        for line in verbose.lines() {
            let Some((name, rest)) = line.split_once('\t') else {
                continue;
            };
            let (url, kind) = if let Some(u) = rest.strip_suffix(" (fetch)") {
                (u, "fetch")
            } else if let Some(u) = rest.strip_suffix(" (push)") {
                (u, "push")
            } else {
                continue;
            };
            let clean = redact_url(url.trim());
            let entry = remote_urls.entry(name.to_string()).or_default();
            if kind == "fetch" && entry.0.is_empty() {
                entry.0 = clean;
            } else if kind == "push" && entry.1.is_empty() {
                entry.1 = clean;
            }
        }
        let urls: serde_json::Map<String, Value> = remote_urls
            .into_iter()
            .map(|(name, (fetch, push))| (name, json!({"fetch":fetch,"push":push})))
            .collect();
        Ok(json!({"local":local,"remote":remote,"remotes":remote_names,"remoteUrls":urls}))
    }
    async fn unpushed_oids(&self) -> Option<std::collections::HashSet<String>> {
        let raw = self
            .git(&["rev-list", "--max-count=3001", "@{u}..HEAD"])
            .await
            .ok()?;
        Some(
            raw.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect(),
        )
    }
    async fn authors(&self) -> Result<Value> {
        let raw = match self
            .git(&["-c", "log.mailmap=false", "shortlog", "-sn", "HEAD"])
            .await
        {
            Ok(out) => out,
            Err(err) => {
                // 未诞生仓库（无任何提交）返回空列表
                if self.git(&["rev-parse", "--verify", "--quiet", "HEAD"]).await.is_err() {
                    return Ok(json!([]));
                }
                return Err(err);
            }
        };
        let mut authors = Vec::new();
        for line in raw.lines() {
            let Some((count_raw, name)) = line.split_once('\t') else {
                continue;
            };
            let name = name.trim_end_matches('\r');
            if name.is_empty() {
                continue;
            }
            let count = count_raw.trim().parse::<usize>().unwrap_or(0);
            authors.push(json!({"name": name, "count": count}));
        }
        Ok(json!(authors))
    }
    async fn history(&self, r: &Request) -> Result<Value> {
        let limit = r.limit.clamp(1, 3000);
        let query = r.query.trim();
        let author = r.author.trim();
        let limit_arg = format!("-{}", limit + 1);
        let mut owned_args: Vec<String> = vec![
            "log".into(),
            "--no-show-signature".into(),
            "-z".into(),
            limit_arg,
            "--format=%H%x00%an%x00%at%x00%s%x00%D".into(),
        ];
        if !query.is_empty() || !author.is_empty() {
            owned_args.push("--extended-regexp".into());
            owned_args.push("--regexp-ignore-case".into());
        }
        if !query.is_empty() {
            owned_args.push(format!("--grep={}", escape_posix_ere(query)));
        }
        if !author.is_empty() {
            owned_args.push(format!("--author=^{} <", escape_posix_ere(author)));
        }
        let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
        let raw = self.git(&arg_refs).await?;
        let unpushed = self.unpushed_oids().await;
        let is_outgoing = |hash: &str| match &unpushed {
            Some(set) => set.contains(hash),
            None => true,
        };
        let mut entries = Vec::new();
        for fields in raw
            .split_terminator('\0')
            .collect::<Vec<_>>()
            .chunks_exact(5)
        {
            entries.push(json!({
                "hash": fields[0],
                "author": fields[1],
                "time": fields[2],
                "title": fields[3],
                "refs": fields[4],
                "outgoing": is_outgoing(fields[0]),
            }));
        }
        // 支持按提交哈希前缀搜索（4~64 位十六进制且必须是当前 HEAD 的祖先提交）
        if is_hex_prefix(query) {
            let rev = format!("{query}^{{commit}}");
            if let Ok(resolved) = self.git(&["rev-parse", "--verify", "--quiet", &rev]).await {
                let oid = resolved.trim();
                let already_present = entries
                    .iter()
                    .any(|item| item["hash"].as_str() == Some(oid));
                if !oid.is_empty()
                    && !already_present
                    && self
                        .git(&["merge-base", "--is-ancestor", oid, "HEAD"])
                        .await
                        .is_ok()
                {
                    if let Ok(single) = self
                        .git(&[
                            "log",
                            "--no-show-signature",
                            "-z",
                            "-n",
                            "1",
                            "--format=%H%x00%an%x00%at%x00%s%x00%D",
                            oid,
                        ])
                        .await
                    {
                        if let Some(fields) = single
                            .split_terminator('\0')
                            .collect::<Vec<_>>()
                            .chunks_exact(5)
                            .next()
                        {
                            let author_matches = author.is_empty()
                                || fields[1].eq_ignore_ascii_case(author);
                            if author_matches {
                                entries.insert(
                                    0,
                                    json!({
                                        "hash": fields[0],
                                        "author": fields[1],
                                        "time": fields[2],
                                        "title": fields[3],
                                        "refs": fields[4],
                                        "outgoing": is_outgoing(fields[0]),
                                    }),
                                );
                            }
                        }
                    }
                }
            }
        }
        let more = entries.len() > limit;
        entries.truncate(limit);
        Ok(json!({"entries": entries, "more": more}))
    }
    async fn diff(&self, r: &Request) -> Result<Value> {
        let s;
        let mut args = vec![
            "diff",
            "--patch",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=2",
            "--no-renames",
        ];
        if !r.hash.is_empty() {
            args[0] = "show";
            args.extend([
                "--format=",
                "--diff-merges=first-parent",
                &r.hash,
                "--",
                &r.path,
            ]);
        } else {
            s = self.status().await?;
            let file = s.files.iter().find(|f| f.path == r.path).ok_or(STALE)?;
            if file.work == "?" {
                if !self
                    .root
                    .join(&r.path)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file())
                {
                    return Err("[CREEL_ERR:GIT_UNSUPPORTED_PREVIEW] Cannot preview this file type.".into());
                }
                args.extend(["--no-index", "--", "/dev/null", &r.path]);
            } else {
                if r.staged {
                    args.push("--cached")
                }
                if let Some(original) = &file.original {
                    if r.staged {
                        args.extend(["--find-renames", "--", original, &r.path])
                    } else {
                        args.extend(["--", &r.path])
                    }
                } else {
                    args.extend(["--", &r.path])
                }
            }
        }
        Ok(json!(self.git(&args).await?))
    }
    async fn files(&self, r: &Request) -> Result<Value> {
        let raw = self
            .git(&[
                "show",
                "--format=",
                "--diff-merges=first-parent",
                "--no-renames",
                "--numstat",
                "-z",
                &r.hash,
            ])
            .await?;
        Ok(json!(parse_numstat(&raw, None)))
    }

    async fn change(&self, r: &Request, s: &Status) -> Result<Value> {
        let unstage = r.op == "unstage";
        let discard = matches!(r.op.as_str(), "discard" | "previewDiscard");
        let selected: Vec<_> = s
            .files
            .iter()
            .filter(|f| {
                if r.path.is_empty() {
                    if f.conflict {
                        return false;
                    }
                } else if r.path != f.path {
                    return false;
                }
                if unstage {
                    !f.index.is_empty() && !f.conflict
                } else {
                    !f.work.is_empty() || f.conflict
                }
            })
            .collect();
        if selected.is_empty() {
            return Err(STALE.into());
        }
        let mut paths = String::new();
        let mut untracked = vec![];
        let mut inspect = vec![];
        for f in selected {
            if f.submodule || f.path.ends_with('/') || f.conflict {
                return Err("Resolve conflicts, nested repositories, or submodules first.".into());
            }
            if discard {
                let path = self.root.join(&f.path);
                inspect.push(path.clone());
                if f.work == "?" {
                    untracked.push(path);
                    continue;
                }
            }
            paths.push_str(&f.path);
            paths.push('\0');
            if unstage {
                if let Some(old) = &f.original {
                    paths.push_str(old);
                    paths.push('\0')
                }
            }
        }
        if discard {
            let proof = tokio::task::spawn_blocking(move || fingerprint(inspect))
                .await
                .map_err(|e| e.to_string())??;
            if r.op == "previewDiscard" {
                return Ok(json!(proof));
            }
            if r.proof != proof || self.status().await?.version != s.version {
                return Err(STALE.into());
            }
            if !untracked.is_empty() {
                tokio::task::spawn_blocking(move || trash::delete_all(&untracked))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            }
        }
        if !paths.is_empty() {
            let mut args = if discard {
                vec!["restore", "--worktree"]
            } else if unstage {
                if s.oid.is_empty() {
                    vec!["rm", "--cached", "-f"]
                } else {
                    vec!["restore", "--staged"]
                }
            } else {
                vec!["add", "-A"]
            };
            args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
            self.run(&args, paths.as_bytes()).await?;
        }
        Ok(Value::Null)
    }
    async fn resolve_pull_args<'a>(
        &self,
        mode: &str,
        branch: &str,
        remote: &'a str,
        target: &'a str,
    ) -> Vec<&'a str> {
        match mode {
            "rebase" => return vec!["pull", "--rebase", "--no-autostash", "--", remote, target],
            "merge" => {
                return vec![
                    "pull",
                    "--no-rebase",
                    "--no-edit",
                    "--no-autostash",
                    "--",
                    remote,
                    target,
                ];
            }
            _ => (),
        }
        let raw = self
            .git(&[
                "config",
                "--null",
                "--get-regexp",
                r"^(pull\.(rebase|ff)|branch\..+\.rebase)$",
            ])
            .await
            .unwrap_or_default();
        let branch_key = format!("branch.{branch}.rebase");
        let (mut branch_rebase, mut pull_rebase, mut pull_ff) =
            (String::new(), String::new(), String::new());
        for entry in raw.split_terminator('\0') {
            let Some((key, val)) = entry.split_once('\n') else {
                continue;
            };
            let v = val.trim().to_ascii_lowercase();
            if key == branch_key {
                branch_rebase = v;
            } else if key == "pull.rebase" {
                pull_rebase = v;
            } else if key == "pull.ff" {
                pull_ff = v;
            }
        }
        let effective_rebase = if !branch_rebase.is_empty() {
            branch_rebase
        } else {
            pull_rebase
        };
        if pull_ff == "only" {
            vec!["pull", "--ff-only", "--no-autostash", "--", remote, target]
        } else if matches!(
            effective_rebase.as_str(),
            "true" | "merges" | "interactive" | "preserve"
        ) {
            vec!["pull", "--no-autostash", "--", remote, target]
        } else {
            vec![
                "pull",
                "--no-rebase",
                "--no-edit",
                "--no-autostash",
                "--",
                remote,
                target,
            ]
        }
    }
    async fn network(&self, r: &Request, s: &Status) -> Result<()> {
        if r.op == "fetch" {
            self.git(&["fetch", "--all"]).await?;
            return Ok(());
        }
        if s.branch.is_empty() || s.oid.is_empty() {
            return Err("Switch to a local branch with commits first.".into());
        }
        let local = format!("refs/heads/{}", s.branch);
        if r.op == "publish" {
            if !s.upstream.is_empty()
                || !self.git(&["remote"]).await?.lines().any(|n| n == r.remote)
            {
                return Err(STALE.into());
            }
            self.git(&[
                "push",
                "--set-upstream",
                "--",
                &r.remote,
                &format!("{local}:{local}"),
            ])
            .await?;
            return Ok(());
        }
        if s.upstream.is_empty() {
            return Err("Publish the current branch and set an upstream first.".into());
        }
        let info = self
            .git(&[
                "for-each-ref",
                "--format=%(upstream:remotename)%00%(upstream:remoteref)",
                &local,
            ])
            .await?;
        let (remote, target) = info.trim_end().split_once('\0').ok_or("Unable to determine upstream branch")?;
        if !target.starts_with("refs/heads/") || remote.is_empty() {
            return Err("Upstream is not a remote branch.".into());
        }
        if r.op != "push" {
            let pull_args = self
                .resolve_pull_args(&r.mode, &s.branch, remote, target)
                .await;
            if let Err(err) = self.git(&pull_args).await {
                if let Ok(next) = self.status().await {
                    if next.files.iter().any(|f| f.conflict) {
                        return Err("[CREEL_ERR:GIT_CONFLICT] Pull resulted in merge conflicts. Resolve them in Merge Changes.".into());
                    }
                }
                return Err(err);
            }
        }
        if r.op != "pull" {
            let next = self.status().await?;
            if next.branch != s.branch || next.upstream != s.upstream {
                return Err(STALE.into());
            }
            if r.op == "sync" && next.ahead == 0 {
                return Ok(());
            }
            let allow_moved_head = r.op == "sync";
            if !allow_moved_head && next.oid != s.oid {
                return Err(STALE.into());
            }
            if allow_moved_head && (!next.operation.is_empty() || next.files.iter().any(|f| f.conflict)) {
                return Err("[CREEL_ERR:GIT_CONFLICT] Pull resulted in merge conflicts. Resolve them in Merge Changes.".into());
            }
            let push_oid = if allow_moved_head { &next.oid } else { &s.oid };
            self.git(&["push", "--", remote, &format!("{push_oid}:{target}")])
                .await?;
        }
        Ok(())
    }
    async fn execute(&self, r: &Request) -> Result<Value> {
        if !r.hash.is_empty()
            && (!matches!(r.hash.len(), 40 | 64) || !r.hash.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Invalid commit ID.".into());
        }
        match r.op.as_str() {
            "status" => return Ok(json!(self.status().await?)),
            "branches" => return self.branches().await,
            "history" => return self.history(r).await,
            "authors" => return self.authors().await,
            "message" if !r.hash.is_empty() => return Ok(json!(self.git(&["show","-s","--format=%B",&r.hash]).await?.trim_end())),
            "files" if !r.hash.is_empty() => return self.files(r).await,
            "stashFiles" if !r.hash.is_empty() => return self.stash_files(r).await,
            "stashDiff" if !r.hash.is_empty() && !r.path.is_empty() => return self.stash_diff(r).await,
            "diff" => return self.diff(r).await,
            "conflicts" if !r.path.is_empty() => return self.inspect_conflict(&r.path).await,
            "reveal" if !r.path.is_empty() => return self.reveal_path(&r.path),
            _ => (),
        }
        let s = self.status().await?;
        if s.version != r.version {
            return Err(STALE.into());
        }
        match r.op.as_str() {
            "stage" | "unstage" | "previewDiscard" | "discard" => return self.change(r, &s).await,
            "stash" | "stashPop" | "stashApply" | "stashDrop" => return self.execute_stash(r, &s).await,
            "resolve" => return self.resolve_conflict(r, &s).await,
            "continue" | "abort" => return self.finish_operation(&r.op, &s).await,
            "commit" | "amend" => {
                if r.op == "amend" && !s.operation.is_empty() {
                    return Err("Finish or abort the in-progress operation before amending.".into());
                }
                if r.op == "commit" && s.operation == "rebase" {
                    return Err("Use Continue to finish the in-progress rebase.".into());
                }
                if r.message.trim().is_empty() || s.files.iter().any(|f| f.conflict) {
                    return Err("Enter a commit message and resolve any conflicts.".into());
                }
                let mut args = vec!["commit", "--file=-"];
                if r.op == "amend" {
                    args.push("--amend")
                }
                self.run(&args, r.message.as_bytes()).await?;
            }
            "undo" => {
                if !s.operation.is_empty() || s.oid.is_empty() || s.files.iter().any(|f| f.conflict) {
                    return Err("No commit to undo, or an operation/conflict is in progress.".into());
                }
                if !r.hash.is_empty() && r.hash != s.oid {
                    return Err(STALE.into());
                }
                let parents = self
                    .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
                    .await?;
                if parents.split_whitespace().count() > 1 {
                    self.git(&["reset", "--soft", "HEAD~1"]).await?;
                } else {
                    self.git(&["update-ref", "-d", "HEAD"]).await?;
                }
            }
            "create" | "switch" | "checkout" | "delete" => {
                let name = r.name.as_str();
                if name.is_empty() || name.starts_with('-') || name == "HEAD" {
                    return Err("Invalid branch name.".into());
                }
                self.git(&["check-ref-format", &format!("refs/heads/{name}")])
                    .await?;
                match r.op.as_str() {
                    "create" => self.git(&["switch", "-c", name]).await?,
                    "checkout" => {
                        let full = format!("refs/remotes/{name}");
                        self.git(&["show-ref", "--verify", "--quiet", &full])
                            .await?;
                        self.git(&["switch", "--track", &full]).await?
                    }
                    "delete" => {
                        let full = format!("refs/heads/{name}");
                        if self.git(&["rev-parse", "--verify", &full]).await?.trim() != r.hash {
                            return Err(STALE.into());
                        }
                        self.git(&["merge-base", "--is-ancestor", &full, "HEAD"])
                            .await
                            .map_err(|_| "This branch is not merged into the current branch.")?;
                        self.git(&["branch", "-d", "--", name]).await?
                    }
                    _ => self.git(&["switch", "--no-guess", "--", name]).await?,
                };
            }
            "fetch" | "pull" | "push" | "sync" | "publish" => self.network(r, &s).await?,
            _ => return Err("Unknown Git action.".into()),
        }
        Ok(Value::Null)
    }
}

fn fingerprint(paths: Vec<PathBuf>) -> Result<String> {
    let mut digest = Sha256::new();
    for path in paths {
        let meta = match path.symlink_metadata() {
            Ok(m) if m.is_file() => m,
            Ok(_) => return Err("Handle directories, symlinks, or special files manually.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                digest.update([0]);
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        digest.update([1]);
        digest.update(meta.len().to_le_bytes());
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut buf = [0; 65536];
        loop {
            let n = std::io::Read::read(&mut file, &mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
    }
    Ok(format!("{:02x?}", digest.finalize().as_slice()))
}

#[tauri::command]
pub async fn git(
    state: tauri::State<'_, Shared>,
    project: usize,
    request: Request,
) -> Result<Value> {
    let dir = state
        .lock()
        .unwrap()
        .folders
        .get(project)
        .ok_or("Project not found")?
        .clone();
    let repo = Repo::open(dir).await?;
    if request.op == "autoFetch" {
        return repo.auto_fetch(&request.mode).await;
    }
    if matches!(
        request.op.as_str(),
        "status" | "branches" | "history" | "authors" | "files" | "stashFiles" | "stashDiff" | "diff" | "message" | "previewDiscard" | "conflicts" | "reveal"
    ) {
        return repo.execute(&request).await;
    }
    static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = WRITE.try_lock().map_err(|_| "Another Git operation is already running.")?;
    let _remote_guard = if matches!(
        request.op.as_str(),
        "fetch" | "pull" | "push" | "sync" | "publish"
    ) {
        Some(ManualRemoteGuard::acquire(&repo.root).await)
    } else {
        None
    };
    repo.execute(&request).await
}

#[cfg(test)]
mod tests;
