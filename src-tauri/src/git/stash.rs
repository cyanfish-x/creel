use super::{parse_numstat, Repo, Request, Result, Stash, Status, STALE};
use serde_json::{json, Value};

impl Repo {
    pub(super) fn has_stash_ref(&self) -> bool {
        let common = match std::fs::read_to_string(self.git_dir.join("commondir")) {
            Ok(raw) => {
                let path = std::path::PathBuf::from(raw.trim());
                if path.is_absolute() {
                    path
                } else {
                    self.git_dir.join(path)
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => self.git_dir.clone(),
            // commondir 存在但不可读或非 UTF-8 时，保守回退到 git stash list。
            Err(_) => return true,
        };
        // 元数据目录不可直读或使用 reftable 后端时，保守回退到 git stash list。
        if !common.is_dir() || common.join("reftable").is_dir() {
            return true;
        }
        if common.join("refs/stash").exists() || common.join("logs/refs/stash").exists() {
            return true;
        }
        match std::fs::read_to_string(common.join("packed-refs")) {
            Ok(raw) => raw.lines().any(|line| {
                !line.starts_with('#') && line.split_whitespace().nth(1) == Some("refs/stash")
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            // packed-refs 存在但不可读或非 UTF-8 时，保守回退到 git stash list。
            Err(_) => true,
        }
    }

    pub(super) async fn stashes(&self) -> Result<(String, Vec<Stash>)> {
        if !self.has_stash_ref() {
            return Ok((String::new(), vec![]));
        }
        let list = self
            .git(&["stash", "list", "--format=%H %ct %P%x09%gs"])
            .await?;
        let mut stashes = vec![];
        for line in list.lines() {
            let (meta, title) = line.split_once('\t').ok_or(STALE)?;
            let mut fields = meta.split_whitespace();
            stashes.push(Stash {
                hash: fields.next().ok_or(STALE)?.into(),
                time: fields.next().ok_or(STALE)?.into(),
                // stash -u 会将未跟踪文件存放在第 3 个父提交中
                untracked: fields.nth(2).map(String::from),
                title: title.into(),
            });
        }
        Ok((list, stashes))
    }

    pub(super) async fn stash_files(&self, r: &Request) -> Result<Value> {
        let (_, stashes) = self.stashes().await?;
        let entry = stashes.iter().find(|item| item.hash == r.hash).ok_or(STALE)?;
        let raw = self
            .git(&[
                "show",
                "--format=",
                "--diff-merges=first-parent",
                "--no-renames",
                "--numstat",
                "-z",
                &entry.hash,
            ])
            .await?;
        let mut files = parse_numstat(&raw, Some(false));
        if let Some(untracked) = &entry.untracked {
            let extra = self
                .git(&[
                    "show",
                    "--format=",
                    "--no-renames",
                    "--numstat",
                    "-z",
                    untracked,
                ])
                .await?;
            files.extend(parse_numstat(&extra, Some(true)));
        }
        Ok(json!(files))
    }

    pub(super) async fn stash_diff(&self, r: &Request) -> Result<Value> {
        let (_, stashes) = self.stashes().await?;
        let entry = stashes.iter().find(|item| item.hash == r.hash).ok_or(STALE)?;
        let mut args = vec![
            "show",
            "--patch",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=2",
            "--no-renames",
            "--format=",
        ];
        let target = match r.mode.as_str() {
            "" => {
                args.push("--diff-merges=first-parent");
                entry.hash.as_str()
            }
            "untracked" => entry.untracked.as_deref().ok_or(STALE)?,
            _ => return Err(STALE.into()),
        };
        args.extend([target, "--", &r.path]);
        Ok(json!(self.git(&args).await?))
    }

    pub(super) async fn execute_stash(&self, r: &Request, s: &Status) -> Result<Value> {
        if !s.operation.is_empty() || s.files.iter().any(|f| f.conflict) {
            return Err(STALE.into());
        }
        if r.op == "stash" {
            if s.oid.is_empty() || s.files.is_empty() {
                return Err(STALE.into());
            }
            self.git(&["stash", "push", "--include-untracked"]).await?;
            return Ok(json!(true));
        }
        let index = r.index.ok_or(STALE)?;
        if s.stashes.get(index).is_none_or(|entry| entry.hash != r.hash) {
            return Err(STALE.into());
        }
        let name = format!("stash@{{{index}}}");
        if r.op == "stashDrop" {
            self.git(&["stash", "drop", &name]).await?;
            return Ok(json!(true));
        }
        let (args, conflict_msg) = if r.op == "stashApply" {
            (
                ["stash", "apply", "--index", r.hash.as_str()],
                "[CREEL_ERR:GIT_CONFLICT] Applying stash resulted in conflicts. Resolve them in Merge Changes.",
            )
        } else {
            (
                ["stash", "pop", "--index", name.as_str()],
                "[CREEL_ERR:GIT_CONFLICT] Popping stash resulted in conflicts. Resolve them in Merge Changes.",
            )
        };
        if let Err(err) = self.git(&args).await {
            if self
                .status()
                .await
                .is_ok_and(|next| next.files.iter().any(|f| f.conflict))
            {
                return Err(conflict_msg.into());
            }
            return Err(err);
        }
        Ok(json!(true))
    }
}
