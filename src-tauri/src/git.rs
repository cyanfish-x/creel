use super::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

type Result<T> = std::result::Result<T, String>;
const STALE: &str = "[CREEL_ERR:GIT_STALE] Repository changed. Refresh and review again before committing.";
const LIMIT: usize = 8 * 1024 * 1024;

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
}
#[derive(Default, Serialize, Debug)]
struct Status {
    root: String,
    branch: String,
    oid: String,
    upstream: String,
    ahead: usize,
    behind: usize,
    version: String,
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

fn digest(bytes: &[u8]) -> String {
    format!("{:02x?}", Sha256::digest(bytes).as_slice())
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

struct Repo(PathBuf);
impl Repo {
    async fn run(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let diff = args.contains(&"--patch");
        let max = if diff { 512 * 1024 } else { LIMIT };
        let mut cmd = Command::new("git");
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.current_dir(&self.0)
            .args([
                "--no-pager",
                "--no-optional-locks",
                "--literal-pathspecs",
                "-c",
                "color.ui=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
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
                return Err(reason.trim().chars().take(1500).collect());
            }
            if diff {
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            String::from_utf8(out).map_err(|_| "Git output contains unrecognized encoding.".into())
        };
        timeout(Duration::from_secs(120), work)
            .await
            .map_err(|_| "[CREEL_ERR:GIT_TIMEOUT] Git operation timed out. Check repository status and authentication.")?
    }
    async fn git(&self, args: &[&str]) -> Result<String> {
        self.run(args, &[]).await
    }
    async fn open(dir: PathBuf) -> Result<Self> {
        let root = Self(dir).git(&["rev-parse", "--show-toplevel"]).await?;
        Ok(Self(PathBuf::from(root.trim_end_matches(['\r', '\n']))))
    }
    async fn status(&self) -> Result<Status> {
        let mut s = parse_status(
            &self
                .git(&[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "-z",
                    "--untracked-files=all",
                    "--renames",
                ])
                .await?,
        )?;
        s.root = self.0.display().to_string();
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
    async fn history(&self, r: &Request) -> Result<Value> {
        let limit = r.limit.clamp(1, 3000);
        let raw = self
            .git(&[
                "log",
                "--no-show-signature",
                "-z",
                &format!("-{}", limit + 1),
                "--format=%H%x00%an%x00%at%x00%s%x00%D",
            ])
            .await?;
        let mut entries = Vec::new();
        for fields in raw
            .split_terminator('\0')
            .collect::<Vec<_>>()
            .chunks_exact(5)
        {
            entries.push(json!({"hash":fields[0],"author":fields[1],"time":fields[2],"title":fields[3],"refs":fields[4]}))
        }
        let more = entries.len() > limit;
        entries.truncate(limit);
        Ok(json!({"entries":entries,"more":more}))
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
                    .0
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
        let mut files = vec![];
        for row in raw.split_terminator('\0') {
            let mut cols = row.splitn(3, '\t');
            if let (Some(add), Some(del), Some(path)) = (cols.next(), cols.next(), cols.next()) {
                files.push(json!({"add":add,"del":del,"path":path}))
            }
        }
        Ok(json!(files))
    }

    async fn change(&self, r: &Request, s: &Status) -> Result<Value> {
        let unstage = r.op == "unstage";
        let discard = matches!(r.op.as_str(), "discard" | "previewDiscard");
        let selected: Vec<_> = s
            .files
            .iter()
            .filter(|f| {
                (r.path.is_empty() || r.path == f.path)
                    && (if unstage {
                        !f.index.is_empty() && !f.conflict
                    } else {
                        !f.work.is_empty() || f.conflict
                    })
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
                let path = self.0.join(&f.path);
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
            self.git(&[
                "pull",
                "--ff-only",
                "--no-rebase",
                "--no-autostash",
                "--",
                remote,
                target,
            ])
            .await?;
        }
        if r.op != "pull" {
            let next = self.status().await?;
            if next.branch != s.branch || next.upstream != s.upstream {
                return Err(STALE.into());
            }
            if r.op == "sync" && next.ahead == 0 {
                return Ok(());
            }
            if next.oid != s.oid {
                return Err(STALE.into());
            }
            self.git(&["push", "--", remote, &format!("{}:{target}", s.oid)])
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
            "message" if !r.hash.is_empty() => return Ok(json!(self.git(&["show","-s","--format=%B",&r.hash]).await?.trim_end())),
            "files" if !r.hash.is_empty() => return self.files(r).await,
            "diff" => return self.diff(r).await,
            _ => (),
        }
        let s = self.status().await?;
        if s.version != r.version {
            return Err(STALE.into());
        }
        match r.op.as_str() {
            "stage" | "unstage" | "previewDiscard" | "discard" => return self.change(r, &s).await,
            "commit" | "amend" => {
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
                if s.oid.is_empty() || s.files.iter().any(|f| f.conflict) {
                    return Err("No commit to undo, or unresolved conflicts exist.".into());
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
    if matches!(
        request.op.as_str(),
        "status" | "branches" | "history" | "files" | "diff" | "message" | "previewDiscard"
    ) {
        return repo.execute(&request).await;
    }
    static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = WRITE.try_lock().map_err(|_| "Another Git operation is already running.")?;
    repo.execute(&request).await
}

#[cfg(test)]
mod tests;
