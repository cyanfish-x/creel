use super::*;
use std::fs;

#[tokio::test]
async fn stash_roundtrip_files_diff_and_conflict() {
    let (tmp, repo) = init().await;
    let path = tmp.path().join("tracked");
    fs::write(&path, "base\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let clean_version = repo.status().await.unwrap().version;
    fs::write(&path, "staged\n").unwrap();
    run(&repo, "stage").await;
    fs::write(&path, "work\n").unwrap();
    fs::write(tmp.path().join("new"), "extra\n").unwrap();
    run(&repo, "stash").await;
    let s = repo.status().await.unwrap();
    assert!(s.files.is_empty());
    assert_ne!(s.version, clean_version);
    assert!(s.stashes[0].untracked.is_some());

    // 查看储藏文件列表与差异（含未跟踪文件）
    let mut files_req = req(&repo, "stashFiles").await;
    files_req.hash = s.stashes[0].hash.clone();
    let files = repo.execute(&files_req).await.unwrap();
    let arr = files.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert!(arr
        .iter()
        .any(|f| f["path"] == "tracked" && f["untracked"] == false));
    assert!(arr
        .iter()
        .any(|f| f["path"] == "new" && f["untracked"] == true));

    let mut diff_req = req(&repo, "stashDiff").await;
    diff_req.hash = s.stashes[0].hash.clone();
    diff_req.path = "tracked".into();
    let tracked_diff = repo.execute(&diff_req).await.unwrap();
    assert!(tracked_diff.as_str().unwrap().contains("+work"));

    diff_req.path = "new".into();
    diff_req.mode = "untracked".into();
    let untracked_diff = repo.execute(&diff_req).await.unwrap();
    assert!(untracked_diff.as_str().unwrap().contains("+extra"));

    // hash 不匹配应拒绝
    let mut r = req(&repo, "stashApply").await;
    r.index = Some(0);
    assert!(repo.execute(&r).await.is_err());

    // 应用后保留记录与暂存态
    r.hash = s.stashes[0].hash.clone();
    repo.execute(&r).await.unwrap();
    assert_eq!(repo.git(&["show", ":tracked"]).await.unwrap(), "staged\n");
    assert_eq!(fs::read_to_string(path.clone()).unwrap(), "work\n");
    assert!(tmp.path().join("new").exists());
    assert_eq!(repo.status().await.unwrap().stashes.len(), 1);

    // 删除后分别验证：索引冲突安全拒绝保留储藏；工作区冲突映射为 GIT_CONFLICT
    r.op = "stashDrop".into();
    r.version = repo.status().await.unwrap().version;
    repo.execute(&r).await.unwrap();
    assert!(repo.status().await.unwrap().stashes.is_empty());

    // 1. 索引冲突（储藏中含冲突的已暂存修改）
    run(&repo, "stash").await;
    fs::write(&path, "different\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    r.op = "stashPop".into();
    let s = repo.status().await.unwrap();
    r.version = s.version;
    r.hash = s.stashes[0].hash.clone();
    let index_err = repo.execute(&r).await.unwrap_err();
    assert!(
        index_err.contains("index") || index_err.contains("GIT_CONFLICT"),
        "unexpected index error: {index_err}"
    );
    assert_eq!(repo.status().await.unwrap().stashes[0].hash, r.hash);

    // 2. 工作区冲突（未暂存修改与当前 HEAD 冲突）-> 映射为 GIT_CONFLICT 且保留储藏
    r.op = "stashDrop".into();
    r.version = repo.status().await.unwrap().version;
    repo.execute(&r).await.unwrap();
    fs::write(&path, "wt-change\n").unwrap();
    run(&repo, "stash").await;
    fs::write(&path, "head-change\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    r.op = "stashPop".into();
    let s = repo.status().await.unwrap();
    r.version = s.version;
    r.hash = s.stashes[0].hash.clone();
    let wt_err = repo.execute(&r).await.unwrap_err();
    assert!(
        wt_err.contains("GIT_CONFLICT"),
        "unexpected worktree conflict error: {wt_err}"
    );
    let after = repo.status().await.unwrap();
    assert_eq!(after.stashes[0].hash, r.hash);
    assert!(after.files.iter().any(|f| f.conflict));
}

#[tokio::test]
async fn stash_edge_cases_and_non_zero_index() {
    // 1. 无提交仓库（unborn repo）不能储藏
    let (empty_tmp, empty_repo) = init().await;
    fs::write(empty_tmp.path().join("draft.txt"), "hi\n").unwrap();
    assert!(empty_repo
        .execute(&req(&empty_repo, "stash").await)
        .await
        .is_err());

    // 2. 初始化提交后，测试仅含未跟踪文件的储藏 + 仅含已跟踪修改的储藏（无 untracked 父提交）
    let (tmp, repo) = init().await;
    let tracked = tmp.path().join("a.txt");
    fs::write(&tracked, "v1\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let head_oid = repo.status().await.unwrap().oid;

    // 储藏 1（仅已跟踪修改，用普通 git stash 创建以覆盖无第 3 父提交的 2-parent 储藏）
    fs::write(&tracked, "v2\n").unwrap();
    repo.git(&["stash", "push"]).await.unwrap();
    let s1 = repo.status().await.unwrap();
    assert_eq!(s1.stashes.len(), 1);
    assert!(s1.stashes[0].untracked.is_none());

    // 也验证由 Creel stash (-u) 创建但无未跟踪文件时，stashFiles 仍只返回已跟踪文件
    fs::write(&tracked, "v3\n").unwrap();
    run(&repo, "stash").await;
    let s1_u = repo.status().await.unwrap();
    let mut only_tracked_req = req(&repo, "stashFiles").await;
    only_tracked_req.hash = s1_u.stashes[0].hash.clone();
    let only_tracked = repo.execute(&only_tracked_req).await.unwrap();
    assert_eq!(only_tracked.as_array().unwrap().len(), 1);
    assert_eq!(only_tracked[0]["path"], "a.txt");
    assert_eq!(only_tracked[0]["untracked"], false);
    repo.git(&["stash", "drop", "stash@{0}"]).await.unwrap();

    // 非储藏提交哈希必须被 stashFiles / stashDiff 拒绝
    let mut bad_files = req(&repo, "stashFiles").await;
    bad_files.hash = head_oid.clone();
    assert!(repo
        .execute(&bad_files)
        .await
        .unwrap_err()
        .contains("GIT_STALE"));
    let mut bad_diff = req(&repo, "stashDiff").await;
    bad_diff.hash = head_oid;
    bad_diff.path = "a.txt".into();
    assert!(repo
        .execute(&bad_diff)
        .await
        .unwrap_err()
        .contains("GIT_STALE"));

    // 无 untracked 父提交时请求 mode=untracked 必须拒绝；未知 mode 也必须拒绝
    let mut no_u = req(&repo, "stashDiff").await;
    no_u.hash = s1.stashes[0].hash.clone();
    no_u.path = "a.txt".into();
    no_u.mode = "untracked".into();
    assert!(repo.execute(&no_u).await.unwrap_err().contains("GIT_STALE"));
    no_u.mode = "unknown".into();
    assert!(repo.execute(&no_u).await.unwrap_err().contains("GIT_STALE"));

    // 储藏 2（仅未跟踪文件 -> 成为 stash@{0}，原储藏变为 stash@{1}）
    fs::write(tmp.path().join("only_new.txt"), "new\n").unwrap();
    run(&repo, "stash").await;
    let s2 = repo.status().await.unwrap();
    assert_eq!(s2.stashes.len(), 2);
    assert!(s2.files.is_empty());
    let top_hash = s2.stashes[0].hash.clone();
    let older_hash = s2.stashes[1].hash.clone();

    // 索引与哈希不匹配必须拒绝
    let mut mismatch = req(&repo, "stashDrop").await;
    mismatch.index = Some(0);
    mismatch.hash = older_hash.clone();
    assert!(repo
        .execute(&mismatch)
        .await
        .unwrap_err()
        .contains("GIT_STALE"));

    // 弹出 stash@{1} 不应影响 stash@{0}
    let mut pop_older = req(&repo, "stashPop").await;
    pop_older.index = Some(1);
    pop_older.hash = older_hash;
    repo.execute(&pop_older).await.unwrap();
    assert_eq!(fs::read_to_string(&tracked).unwrap(), "v2\n");
    let after_pop = repo.status().await.unwrap();
    assert_eq!(after_pop.stashes.len(), 1);
    assert_eq!(after_pop.stashes[0].hash, top_hash);

    // 外部删除储藏会让先前获取的 version 失效
    let stale_req = req(&repo, "stash").await;
    repo.git(&["stash", "drop", "stash@{0}"]).await.unwrap();
    assert!(repo
        .execute(&stale_req)
        .await
        .unwrap_err()
        .contains("GIT_STALE"));
}

fn configure_test_repo(repo: &Repo, name: &str, email: &str) {
    let config_path = repo.git_dir.join("config");
    let mut raw = fs::read_to_string(&config_path).unwrap();
    raw.push_str(&format!(
        "\n[user]\n\tname = {name}\n\temail = {email}\n[commit]\n\tgpgSign = false\n[core]\n\thooksPath = disabled-hooks\n\tautocrlf = false\n"
    ));
    fs::write(config_path, raw).unwrap();
}

async fn init() -> (tempfile::TempDir, Repo) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::from_dir(tmp.path().to_owned());
    repo.git(&["init", "-b", "main"]).await.unwrap();
    configure_test_repo(&repo, "Creel Test", "test@example.invalid");
    (tmp, repo)
}
async fn req(repo: &Repo, op: &str) -> Request {
    Request {
        op: op.into(),
        version: repo.status().await.unwrap().version,
        message: "测试提交".into(),
        ..Default::default()
    }
}
async fn run(repo: &Repo, op: &str) {
    repo.execute(&req(repo, op).await).await.unwrap();
}
#[tokio::test]
async fn index_worktree_and_stale_discard() {
    let (_tmp, repo) = init().await;
    let path = "测试 [a].txt";
    let file = repo.root.join(path);
    fs::write(&file, "one\n").unwrap();
    let mut diff = req(&repo, "diff").await;
    diff.path = path.into();
    assert!(repo
        .execute(&diff)
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .contains("+one"));
    run(&repo, "stage").await;
    run(&repo, "unstage").await;
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    fs::write(&file, "two\n").unwrap();
    run(&repo, "stage").await;
    let stale = req(&repo, "commit").await;
    fs::write(&file, "three\n").unwrap();
    assert!(repo.execute(&stale).await.is_err());
    let s = repo.status().await.unwrap();
    assert_eq!(s.files[0].index, "M");
    assert_eq!(s.files[0].work, "M");
    diff.staged = true;
    assert!(repo
        .execute(&diff)
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .contains("+two"));
    let mut discard = req(&repo, "previewDiscard").await;
    discard.proof = repo
        .execute(&discard)
        .await
        .unwrap()
        .as_str()
        .unwrap()
        .into();
    discard.op = "discard".into();
    fs::write(&file, "four\n").unwrap();
    assert!(repo.execute(&discard).await.is_err());
    fs::write(&file, "three\n").unwrap();
    repo.execute(&discard).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "two\n");
    run(&repo, "unstage").await;
    let mut log = req(&repo, "history").await;
    log.limit = 30;
    let entries = repo.execute(&log).await.unwrap();
    assert_eq!(entries["entries"][0]["title"], "测试提交");
    log.op = "files".into();
    log.hash = s.oid;
    assert_eq!(repo.execute(&log).await.unwrap()[0]["path"], path);
}
#[tokio::test]
async fn local_remote_roundtrip() {
    let (_tmp, repo) = init().await;
    let bare = tempfile::tempdir().unwrap();
    repo.git(&["init", "--bare", "-b", "main", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    let branches = repo.execute(&req(&repo, "branches").await).await.unwrap();
    assert_eq!(
        branches["remoteUrls"]["origin"]["fetch"],
        bare.path().to_str().unwrap()
    );
    assert_eq!(
        redact_url("https://user:secret@github.com/org/repo.git"),
        "https://github.com/org/repo.git"
    );
    fs::write(repo.root.join("a"), "1").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let mut publish = req(&repo, "publish").await;
    publish.remote = "origin".into();
    repo.execute(&publish).await.unwrap();
    let mut branch = req(&repo, "create").await;
    branch.name = "feat/test".into();
    repo.execute(&branch).await.unwrap();
    let mut switch = req(&repo, "switch").await;
    switch.name = "main".into();
    repo.execute(&switch).await.unwrap();
    let mut delete = req(&repo, "delete").await;
    delete.name = branch.name;
    delete.hash = repo.status().await.unwrap().oid;
    repo.execute(&delete).await.unwrap();
    fs::write(repo.root.join("a"), "2").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    assert_eq!(repo.status().await.unwrap().ahead, 1);
    run(&repo, "sync").await;
    assert_eq!(repo.status().await.unwrap().ahead, 0);
    repo.git(&["reset", "--hard", "HEAD~1"]).await.unwrap();
    run(&repo, "fetch").await;
    assert_eq!(repo.status().await.unwrap().behind, 1);
    run(&repo, "pull").await;
    assert_eq!(repo.status().await.unwrap().behind, 0);
    repo.git(&["push", "origin", "HEAD:refs/heads/feature"])
        .await
        .unwrap();
    let mut checkout = req(&repo, "checkout").await;
    checkout.name = "origin/feature".into();
    repo.execute(&checkout).await.unwrap();
    assert_eq!(repo.status().await.unwrap().branch, "feature");
}
#[tokio::test]
async fn undo_last_commit_keeps_changes_staged() {
    let (_tmp, repo) = init().await;
    let file = repo.root.join("a.txt");
    fs::write(&file, "v1\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let first = repo.status().await.unwrap().oid;
    fs::write(&file, "v2\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let second = repo.status().await.unwrap().oid;
    let mut stale = req(&repo, "undo").await;
    stale.hash = first.clone();
    assert!(repo.execute(&stale).await.is_err());
    let mut undo = req(&repo, "undo").await;
    undo.hash = second;
    repo.execute(&undo).await.unwrap();
    let s = repo.status().await.unwrap();
    assert_eq!(s.oid, first);
    assert_eq!(s.files[0].index, "M");
    let mut undo_root = req(&repo, "undo").await;
    undo_root.hash = first;
    repo.execute(&undo_root).await.unwrap();
    let root = repo.status().await.unwrap();
    assert!(root.oid.is_empty());
    assert_eq!(root.files[0].index, "A");
}

#[test]
fn conflict_parser_handles_diff3_crlf_bom_and_edge_cases() {
    use super::conflicts::tests_support::{apply, parse_and_view};

    // diff3 + CRLF + BOM + EOF without trailing newline
    let text = "\u{FEFF}header\r\n<<<<<<< HEAD\r\nours line\r\n||||||| base\r\nbase line\r\n=======\r\ntheirs line\r\n>>>>>>> feature";
    let blocks = parse_and_view(text).unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].current_label, "HEAD");
    assert_eq!(blocks[0].base_label.as_deref(), Some("base"));
    assert_eq!(blocks[0].incoming_label, "feature");
    assert_eq!(blocks[0].current_lines, vec!["ours line"]);
    assert_eq!(blocks[0].base_lines.as_deref(), Some(&["base line".to_string()][..]));
    assert_eq!(blocks[0].incoming_lines, vec!["theirs line"]);

    assert_eq!(
        apply(text, 0, "current").unwrap(),
        "\u{FEFF}header\r\nours line"
    );
    assert_eq!(
        apply(text, 0, "incoming").unwrap(),
        "\u{FEFF}header\r\ntheirs line"
    );
    assert_eq!(
        apply(text, 0, "both").unwrap(),
        "\u{FEFF}header\r\nours line\r\ntheirs line"
    );

    // Custom 9-char marker length
    let custom = "<<<<<<<<< ours\na\n=========\nb\n>>>>>>>>> theirs\n";
    let custom_blocks = parse_and_view(custom).unwrap();
    assert_eq!(custom_blocks.len(), 1);
    assert_eq!(apply(custom, 0, "incoming").unwrap(), "b\n");

    // Multiple consecutive blocks
    let multi = "<<<<<<< HEAD\n1\n=======\n2\n>>>>>>> b\nmid\n<<<<<<< HEAD\n3\n=======\n4\n>>>>>>> b\n";
    assert_eq!(parse_and_view(multi).unwrap().len(), 2);
    let after_first = apply(multi, 0, "current").unwrap();
    assert_eq!(after_first, "1\nmid\n<<<<<<< HEAD\n3\n=======\n4\n>>>>>>> b\n");
    assert_eq!(apply(&after_first, 0, "both").unwrap(), "1\nmid\n3\n4\n");

    // Standalone markdown setext underline outside a conflict is ignored
    let md = "Title\n=======\nbody\n";
    assert_eq!(parse_and_view(md).unwrap().len(), 0);

    // Nested or unclosed conflict markers return Err
    let nested = "<<<<<<< HEAD\n<<<<<<< inner\na\n=======\nb\n>>>>>>> x\n=======\nc\n>>>>>>> y\n";
    assert!(parse_and_view(nested).is_err());
    let unclosed = "<<<<<<< HEAD\na\n=======\nb\n";
    assert!(parse_and_view(unclosed).is_err());
}

#[tokio::test]
async fn merge_conflict_block_resolve_continue_abort_and_batch_stage() {
    let (_tmp, repo) = init().await;
    let file = repo.root.join("a.txt");
    let other = repo.root.join("other.txt");
    fs::write(&file, "line1\nline2\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    let mut branch = req(&repo, "create").await;
    branch.name = "topic".into();
    repo.execute(&branch).await.unwrap();
    fs::write(&file, "line1\ntopic\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    let mut sw = req(&repo, "switch").await;
    sw.name = "main".into();
    repo.execute(&sw).await.unwrap();
    fs::write(&file, "line1\nmain\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    // Trigger merge conflict
    let merge_res = repo.git(&["merge", "topic"]).await;
    assert!(merge_res.is_err());
    let s = repo.status().await.unwrap();
    assert_eq!(s.operation, "merge");
    assert!(s.files.iter().any(|f| f.path == "a.txt" && f.conflict));

    // Batch stage skips conflicted file cleanly
    fs::write(&other, "clean\n").unwrap();
    run(&repo, "stage").await;
    let s = repo.status().await.unwrap();
    assert!(s.files.iter().any(|f| f.path == "other.txt" && f.index == "A"));
    assert!(s.files.iter().any(|f| f.path == "a.txt" && f.conflict));

    // Inspect conflict
    let mut inspect = req(&repo, "conflicts").await;
    inspect.path = "a.txt".into();
    let info = repo.execute(&inspect).await.unwrap();
    assert_eq!(info["kind"], "text");
    assert_eq!(info["operation"], "merge");
    assert_eq!(info["blocks"].as_array().unwrap().len(), 1);
    let proof = info["proof"].as_str().unwrap().to_string();

    // Stale proof rejected
    let mut bad_resolve = req(&repo, "resolve").await;
    bad_resolve.path = "a.txt".into();
    bad_resolve.mode = "block".into();
    bad_resolve.index = Some(0);
    bad_resolve.choice = "current".into();
    bad_resolve.proof = "stale".into();
    assert!(repo.execute(&bad_resolve).await.is_err());

    // Resolve block with "both"
    let mut resolve = req(&repo, "resolve").await;
    resolve.path = "a.txt".into();
    resolve.mode = "block".into();
    resolve.index = Some(0);
    resolve.choice = "both".into();
    resolve.proof = proof;
    repo.execute(&resolve).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "line1\nmain\ntopic\n");

    let info_after = repo.execute(&inspect).await.unwrap();
    assert_eq!(info_after["kind"], "no_markers");

    // Continue before marking resolved must fail
    assert!(repo.execute(&req(&repo, "continue").await).await.is_err());

    // Mark resolved; amend must still be rejected during merge, then continue completes merge
    let mut mark = req(&repo, "resolve").await;
    mark.path = "a.txt".into();
    mark.mode = "mark".into();
    repo.execute(&mark).await.unwrap();
    assert!(repo.execute(&req(&repo, "amend").await).await.is_err());

    run(&repo, "continue").await;
    let done = repo.status().await.unwrap();
    assert_eq!(done.operation, "");
    assert!(done.files.is_empty());

    // Abort flow check
    repo.git(&["reset", "--hard", "HEAD~1"]).await.unwrap();
    assert!(repo.git(&["merge", "topic"]).await.is_err());
    assert_eq!(repo.status().await.unwrap().operation, "merge");
    run(&repo, "abort").await;
    assert_eq!(repo.status().await.unwrap().operation, "");
}

async fn init_with_remote() -> (tempfile::TempDir, Repo, tempfile::TempDir) {
    let (tmp, repo) = init().await;
    let bare = tempfile::tempdir().unwrap();
    repo.git(&["init", "--bare", "-b", "main", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    fs::write(repo.root.join("a.txt"), "base\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let mut publish = req(&repo, "publish").await;
    publish.remote = "origin".into();
    repo.execute(&publish).await.unwrap();
    (tmp, repo, bare)
}

async fn clone_other(repo: &Repo, bare: &tempfile::TempDir) -> (tempfile::TempDir, Repo) {
    let clone_dir = tempfile::tempdir().unwrap();
    repo.git(&[
        "clone",
        bare.path().to_str().unwrap(),
        clone_dir.path().to_str().unwrap(),
    ])
    .await
    .unwrap();
    let other_repo = Repo::from_dir(clone_dir.path().to_owned());
    configure_test_repo(&other_repo, "Other", "other@example.invalid");
    (clone_dir, other_repo)
}

async fn commit_remote_file(other_repo: &Repo, name: &str, content: &str) {
    fs::write(other_repo.root.join(name), content).unwrap();
    other_repo.git(&["add", "--", name]).await.unwrap();
    other_repo.git(&["commit", "-m", "remote commit"]).await.unwrap();
    other_repo.git(&["push"]).await.unwrap();
}

async fn commit_local_file(repo: &Repo, name: &str, content: &str) {
    fs::write(repo.root.join(name), content).unwrap();
    repo.git(&["add", "--", name]).await.unwrap();
    repo.git(&["commit", "-m", "local commit"]).await.unwrap();
}

#[tokio::test]
async fn sync_merges_and_respects_pull_rebase() {
    let (_tmp, repo, bare) = init_with_remote().await;
    let (_clone_dir, other_repo) = clone_other(&repo, &bare).await;

    // Default sync automatically merges and pushes when pull.rebase is unset/false
    commit_remote_file(&other_repo, "remote.txt", "r1\n").await;
    commit_local_file(&repo, "b.txt", "local\n").await;
    run(&repo, "sync").await;
    let s = repo.status().await.unwrap();
    assert_eq!(s.ahead, 0);
    assert_eq!(s.behind, 0);
    assert!(repo.root.join("remote.txt").exists());
    let merge_parents = repo
        .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
        .await
        .unwrap();
    assert_eq!(merge_parents.split_whitespace().count(), 3); // HEAD + 2 parents

    // Respect pull.rebase = true on default sync (linear history)
    other_repo.git(&["pull"]).await.unwrap();
    commit_remote_file(&other_repo, "remote2.txt", "r2\n").await;
    commit_local_file(&repo, "local2.txt", "l2\n").await;
    repo.git(&["config", "pull.rebase", "true"]).await.unwrap();
    run(&repo, "sync").await;
    let rebase_parents = repo
        .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
        .await
        .unwrap();
    assert_eq!(rebase_parents.split_whitespace().count(), 2); // linear single parent
}

#[tokio::test]
async fn sync_conflict_stops_in_merge_without_pushing() {
    let (_tmp, repo, bare) = init_with_remote().await;
    let (_clone_dir, other_repo) = clone_other(&repo, &bare).await;

    commit_remote_file(&other_repo, "a.txt", "remote-conflict\n").await;
    commit_local_file(&repo, "a.txt", "local-conflict\n").await;
    let err = repo.execute(&req(&repo, "sync").await).await.unwrap_err();
    assert!(err.contains("GIT_CONFLICT"), "unexpected error: {err}");
    let conflict_state = repo.status().await.unwrap();
    assert_eq!(conflict_state.operation, "merge");
    assert!(conflict_state.files.iter().any(|f| f.path == "a.txt" && f.conflict));
    let mut keep_local = req(&repo, "resolve").await;
    keep_local.path = "a.txt".into();
    keep_local.mode = "ours".into();
    repo.execute(&keep_local).await.unwrap();
    run(&repo, "continue").await;
    // Continue completes merge locally without auto-pushing
    let after_continue = repo.status().await.unwrap();
    assert_eq!(after_continue.operation, "");
    assert!(after_continue.ahead > 0);
    run(&repo, "push").await;
    assert_eq!(repo.status().await.unwrap().ahead, 0);
}

#[tokio::test]
async fn pull_ff_only_and_explicit_rebase() {
    let (_tmp, repo, bare) = init_with_remote().await;
    let (_clone_dir, other_repo) = clone_other(&repo, &bare).await;

    commit_remote_file(&other_repo, "remote3.txt", "r3\n").await;
    commit_local_file(&repo, "local3.txt", "l3\n").await;
    // Explicit pull.ff=only must reject diverged default pull rather than auto-merging
    repo.git(&["config", "pull.ff", "only"]).await.unwrap();
    assert!(repo.execute(&req(&repo, "pull").await).await.is_err());
    repo.git(&["config", "--unset", "pull.ff"]).await.unwrap();

    let mut pull_rebase = req(&repo, "pull").await;
    pull_rebase.mode = "rebase".into();
    repo.execute(&pull_rebase).await.unwrap();
    let explicit_rebase_parents = repo
        .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
        .await
        .unwrap();
    assert_eq!(explicit_rebase_parents.split_whitespace().count(), 2);
    run(&repo, "push").await;
}

#[tokio::test]
async fn delete_modify_conflict_resolves_ours() {
    let (_tmp, repo) = init().await;
    let f_a = repo.root.join("a.txt");
    commit_local_file(&repo, "a.txt", "base\n").await;

    let mut br = req(&repo, "create").await;
    br.name = "del-branch".into();
    repo.execute(&br).await.unwrap();
    commit_local_file(&repo, "a.txt", "modified\n").await;

    let mut sw = req(&repo, "switch").await;
    sw.name = "main".into();
    repo.execute(&sw).await.unwrap();
    fs::remove_file(&f_a).unwrap();
    repo.git(&["rm", "--", "a.txt"]).await.unwrap();
    repo.git(&["commit", "-m", "delete a"]).await.unwrap();

    assert!(repo.git(&["merge", "del-branch"]).await.is_err());
    let mut inspect = req(&repo, "conflicts").await;
    inspect.path = "a.txt".into();
    let info = repo.execute(&inspect).await.unwrap();
    assert_eq!(info["kind"], "no_markers"); // git leaves modified file on DU/UD without markers!
    assert_eq!(info["hasOurs"], false);
    assert_eq!(info["hasTheirs"], true);

    let mut keep_ours = req(&repo, "resolve").await;
    keep_ours.path = "a.txt".into();
    keep_ours.mode = "ours".into();
    repo.execute(&keep_ours).await.unwrap();
    assert!(!f_a.exists());
    run(&repo, "continue").await;
    assert_eq!(repo.status().await.unwrap().operation, "");
}

#[test]
fn has_stash_ref_checks_loose_packed_and_commondir() {
    let tmp = tempfile::tempdir().unwrap();
    let git_dir = tmp.path().join(".git");
    fs::create_dir_all(git_dir.join("refs")).unwrap();
    let repo = Repo::from_dir(tmp.path().to_owned());
    assert!(!repo.has_stash_ref());

    // 注释行与普通分支不能误判为存在 stash
    fs::write(
        git_dir.join("packed-refs"),
        "# pack-refs\n# refs/stash\n0000000000000000000000000000000000000000 refs/heads/main\n",
    )
    .unwrap();
    assert!(!repo.has_stash_ref());

    fs::write(
        git_dir.join("packed-refs"),
        "# pack-refs\n0000000000000000000000000000000000000000 refs/stash\n",
    )
    .unwrap();
    assert!(repo.has_stash_ref());

    // 非 UTF-8 packed-refs 必须保守回退到 git stash list
    fs::write(git_dir.join("packed-refs"), [0xff, 0xfe]).unwrap();
    assert!(repo.has_stash_ref());

    fs::remove_file(git_dir.join("packed-refs")).unwrap();
    fs::write(git_dir.join("refs/stash"), "0000000000000000000000000000000000000000\n").unwrap();
    assert!(repo.has_stash_ref());

    // 相对路径 commondir（worktree 常见写法）
    let wt_dir = tmp.path().join("wt-git");
    fs::create_dir_all(&wt_dir).unwrap();
    fs::write(wt_dir.join("commondir"), "../.git\n").unwrap();
    let wt_repo = Repo { root: tmp.path().to_owned(), git_dir: wt_dir.clone() };
    assert!(wt_repo.has_stash_ref());

    // 非 UTF-8 commondir 必须保守回退到 git stash list
    fs::remove_file(git_dir.join("refs/stash")).unwrap();
    fs::write(wt_dir.join("commondir"), [0xff, 0xfe]).unwrap();
    assert!(wt_repo.has_stash_ref());
}

#[tokio::test]
async fn rebase_conflict_and_reveal_rejects_escape() {
    let (_tmp, repo) = init().await;
    let file = repo.root.join("r.txt");
    fs::write(&file, "v0\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    let mut br = req(&repo, "create").await;
    br.name = "feat".into();
    repo.execute(&br).await.unwrap();
    fs::write(&file, "feat\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    let mut sw = req(&repo, "switch").await;
    sw.name = "main".into();
    repo.execute(&sw).await.unwrap();
    fs::write(&file, "main\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    sw.name = "feat".into();
    sw.version = repo.status().await.unwrap().version;
    repo.execute(&sw).await.unwrap();

    assert!(repo.git(&["rebase", "main"]).await.is_err());
    let s = repo.status().await.unwrap();
    assert_eq!(s.operation, "rebase");

    let mut inspect = req(&repo, "conflicts").await;
    inspect.path = "r.txt".into();
    let info = repo.execute(&inspect).await.unwrap();
    assert_eq!(info["operation"], "rebase");
    assert_eq!(info["kind"], "text");
    let proof = info["proof"].as_str().unwrap().to_string();

    let mut resolve = req(&repo, "resolve").await;
    resolve.path = "r.txt".into();
    resolve.mode = "block".into();
    resolve.index = Some(0);
    resolve.choice = "incoming".into();
    resolve.proof = proof;
    repo.execute(&resolve).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "feat\n");

    let mut mark = req(&repo, "resolve").await;
    mark.path = "r.txt".into();
    mark.mode = "mark".into();
    repo.execute(&mark).await.unwrap();

    // During rebase, both commit and amend must be rejected; use continue instead
    assert!(repo.execute(&req(&repo, "commit").await).await.is_err());
    assert!(repo.execute(&req(&repo, "amend").await).await.is_err());

    run(&repo, "continue").await;
    assert_eq!(repo.status().await.unwrap().operation, "");

    // Reveal and conflict path containment refuse parent-dir traversal and external paths
    let mut esc = req(&repo, "reveal").await;
    esc.path = "../outside.txt".into();
    assert!(repo.execute(&esc).await.is_err());
    assert!(conflicts::tests_support::check_contained(&repo.root, "../outside.txt").is_err());
    assert!(conflicts::tests_support::check_contained(&repo.root, "/abs/path.txt").is_err());
    // Also verify Repo::open resolves root & git_dir together (single rev-parse)
    let opened = Repo::open(repo.root.clone()).await.unwrap();
    assert_eq!(
        std::fs::canonicalize(&opened.root).unwrap(),
        std::fs::canonicalize(&repo.root).unwrap()
    );
    assert!(opened.git_dir.is_dir());
}

#[tokio::test]
async fn merge_message_strips_comments_and_commit_finishes_merge() {
    assert_eq!(
        parse_merge_message(
            "Merge branch 'feat' into main\n\nBody line\n\n# Conflicts:\n#\tconflict.txt\n"
        ),
        "Merge branch 'feat' into main\n\nBody line"
    );
    assert_eq!(parse_merge_message("# only comment\n"), "");

    let (tmp, repo) = init().await;
    let file = tmp.path().join("m.txt");
    fs::write(&file, "base\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    repo.git(&["checkout", "-q", "-b", "feat"]).await.unwrap();
    fs::write(&file, "feat\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    repo.git(&["checkout", "-q", "main"]).await.unwrap();
    fs::write(&file, "main\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    assert!(repo.git(&["merge", "feat"]).await.is_err());
    let conflicted = repo.status().await.unwrap();
    assert_eq!(conflicted.operation, "merge");
    assert!(conflicted.files.iter().any(|f| f.conflict));
    assert!(conflicted.merge_message.contains("Merge branch 'feat'"));
    assert!(!conflicted.merge_message.contains("# Conflicts:"));

    fs::write(&file, "resolved\n").unwrap();
    let mut mark = req(&repo, "resolve").await;
    mark.path = "m.txt".into();
    mark.mode = "mark".into();
    repo.execute(&mark).await.unwrap();
    let ready = repo.status().await.unwrap();
    assert_eq!(ready.operation, "merge");
    assert!(!ready.files.iter().any(|f| f.conflict));
    assert!(ready.merge_message.contains("Merge branch 'feat'"));

    let mut commit = req(&repo, "commit").await;
    commit.message = ready.merge_message.clone();
    repo.execute(&commit).await.unwrap();

    let done = repo.status().await.unwrap();
    assert_eq!(done.operation, "");
    assert_eq!(done.merge_message, "");
    let parents = repo
        .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
        .await
        .unwrap();
    assert_eq!(parents.split_whitespace().count(), 3);
}

#[test]
fn git_command_applies_proxy_env_and_keeps_background_flags() {
    let collect_envs = |cmd: &Command| -> std::collections::HashMap<String, Option<String>> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().to_ascii_lowercase(),
                    v.map(|x| x.to_string_lossy().into_owned()),
                )
            })
            .collect()
    };
    let root = PathBuf::from(".");
    let cmd = Repo::build_git_command(
        &root,
        &["fetch", "--all"],
        true,
        Some("http://127.0.0.1:7890"),
    );
    let envs = collect_envs(&cmd);
    for key in ["http_proxy", "https_proxy", "all_proxy"] {
        assert_eq!(
            envs.get(key).and_then(|v| v.as_deref()),
            Some("http://127.0.0.1:7890"),
            "missing proxy env {key}"
        );
    }
    if std::env::var_os("NO_PROXY").is_none() && std::env::var_os("no_proxy").is_none() {
        assert_eq!(
            envs.get("no_proxy").and_then(|v| v.as_deref()),
            Some("localhost,127.0.0.1,::1")
        );
    }
    assert_eq!(
        envs.get("gcm_interactive").and_then(|v| v.as_deref()),
        Some("never")
    );
    assert_eq!(
        envs.get("git_terminal_prompt").and_then(|v| v.as_deref()),
        Some("0")
    );

    let direct = Repo::build_git_command(&root, &["status"], false, None);
    let direct_envs = collect_envs(&direct);
    for key in ["http_proxy", "https_proxy", "all_proxy"] {
        assert!(!direct_envs.contains_key(key));
    }
}

#[test]
fn sanitize_git_error_redacts_proxy_credentials_before_truncation() {
    let proxy = "http://user:supersecret@127.0.0.1:7890";
    let raw = format!("fatal: unable to access proxy {proxy}: 407 Proxy Authentication Required");
    let cleaned = sanitize_git_error(&raw, Some(proxy));
    assert!(!cleaned.contains("supersecret"));
    assert!(!cleaned.contains("user:"));
    assert!(cleaned.contains("http://127.0.0.1:7890"));

    // 即便凭据 URL 接近 1500 字符截断边界，也必须在截断前完成脱敏
    let pad = "x".repeat(1480);
    let near_limit = format!("{pad} {proxy}");
    let cleaned_limit = sanitize_git_error(&near_limit, Some(proxy));
    assert!(!cleaned_limit.contains("supersecret"));
    assert!(!cleaned_limit.contains("user:"));

    // 无凭据代理或未配置代理时保持原样
    let plain = "fatal: repository not found";
    assert_eq!(sanitize_git_error(plain, Some("http://127.0.0.1:7890")), plain);
    assert_eq!(sanitize_git_error(plain, None), plain);
}

#[tokio::test]
async fn auto_fetch_respects_upstream_mode_and_manual_guard() {
    let (_tmp, repo) = init().await;
    fs::write(repo.root.join("a.txt"), "one\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    // 无上游时 upstream 模式直接跳过
    let skipped = repo.auto_fetch("upstream").await.unwrap();
    assert_eq!(skipped["fetched"], false);
    assert_eq!(skipped["skipped"], true);

    // 建两个本地裸远端，验证 upstream 模式只拉当前上游，all 模式拉全部
    let r1 = tempfile::tempdir().unwrap();
    let r2 = tempfile::tempdir().unwrap();
    let init_bare = |dir: &std::path::Path| {
        let out = std::process::Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success());
    };
    init_bare(r1.path());
    init_bare(r2.path());

    repo.git(&["remote", "add", "origin", r1.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["remote", "add", "backup", r2.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["push", "-u", "origin", "main"]).await.unwrap();
    repo.git(&["push", "backup", "main"]).await.unwrap();

    // 在两个远端分别新增提交
    let push_new = |bare: &std::path::Path, file: &str| {
        let work = tempfile::tempdir().unwrap();
        let status = std::process::Command::new("git")
            .args(["clone", "-q", bare.to_str().unwrap(), work.path().to_str().unwrap()])
            .status()
            .unwrap();
        assert!(status.success());
        for args in [
            vec!["config", "user.name", "Test"],
            vec!["config", "user.email", "t@example.com"],
        ] {
            assert!(std::process::Command::new("git").args(args).current_dir(work.path()).status().unwrap().success());
        }
        fs::write(work.path().join(file), "x\n").unwrap();
        for args in [
            vec!["add", "."],
            vec!["commit", "-qm", file],
            vec!["push", "-q", "origin", "main"],
        ] {
            assert!(std::process::Command::new("git").args(args).current_dir(work.path()).status().unwrap().success());
        }
    };
    push_new(r1.path(), "from_origin.txt");
    push_new(r2.path(), "from_backup.txt");

    let before_origin = repo.git(&["rev-parse", "refs/remotes/origin/main"]).await.unwrap();
    let before_backup = repo.git(&["rev-parse", "refs/remotes/backup/main"]).await.unwrap();

    // 手动远端锁持有时，后台 auto_fetch 直接跳过
    let guard = ManualRemoteGuard::acquire(&repo.root).await;
    let busy = repo.auto_fetch("upstream").await.unwrap();
    assert_eq!(busy["skipped"], true);
    drop(guard);

    // upstream 模式仅更新 origin
    let res = repo.auto_fetch("upstream").await.unwrap();
    assert_eq!(res["fetched"], true);
    assert_ne!(
        repo.git(&["rev-parse", "refs/remotes/origin/main"]).await.unwrap(),
        before_origin
    );
    assert_eq!(
        repo.git(&["rev-parse", "refs/remotes/backup/main"]).await.unwrap(),
        before_backup
    );

    // all 模式更新 backup
    let res_all = repo.auto_fetch("all").await.unwrap();
    assert_eq!(res_all["fetched"], true);
    assert_ne!(
        repo.git(&["rev-parse", "refs/remotes/backup/main"]).await.unwrap(),
        before_backup
    );

    // 验证手动远端锁会主动取消在飞的后台 auto_fetch 并清理协调器状态
    let (auto_guard, mut cancel_rx) = try_begin_auto_fetch(&repo.root).expect("acquire auto");
    let cancel_task = tokio::spawn(async move {
        cancel_rx.changed().await.unwrap();
        let signalled = *cancel_rx.borrow();
        drop(cancel_rx);
        drop(auto_guard);
        signalled
    });
    let manual_guard = ManualRemoteGuard::acquire(&repo.root).await;
    assert!(cancel_task.await.unwrap());
    let key = std::fs::canonicalize(&repo.root).unwrap();
    {
        let coord = lock_coordinator();
        assert!(!coord.auto_cancel.contains_key(&key));
        assert_eq!(coord.manual_active.get(&key).copied(), Some(1));
    }
    drop(manual_guard);
    assert!(!lock_coordinator().manual_active.contains_key(&key));
}

#[tokio::test]
async fn history_search_author_filter_hash_prefix_and_outgoing() {
    let (_tmp, repo) = init().await;

    // 未诞生仓库返回空作者列表
    let empty_authors = repo
        .execute(&Request {
            op: "authors".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(empty_authors.as_array().unwrap().len(), 0);

    let commit_as = |repo: &Repo, file: &str, content: &str, author: &str, msg: &str| {
        let file_path = repo.root.join(file);
        fs::write(&file_path, content).unwrap();
        let add = std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(&repo.root)
            .status()
            .unwrap();
        assert!(add.success());
        let commit = std::process::Command::new("git")
            .args(["commit", "-q", "-m", msg])
            .env("GIT_AUTHOR_NAME", author)
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .current_dir(&repo.root)
            .status()
            .unwrap();
        assert!(commit.success());
        let out = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo.root)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };

    let c1 = commit_as(
        &repo,
        "a.txt",
        "1\n",
        "Alice",
        "feat: initial [core]+(alpha)? setup",
    );
    let c2 = commit_as(
        &repo,
        "b.txt",
        "2\n",
        "Alice (Bot)",
        "chore: sync deps",
    );
    let c3 = commit_as(
        &repo,
        "c.txt",
        "3\n",
        "Spring的个人台式机",
        "fix(ui): 历史搜索支持中文",
    );
    let _c4 = commit_as(
        &repo,
        "d.txt",
        "4\n",
        "Alice",
        "docs: update readme",
    );

    // 另一条未合并分支的提交不应被哈希前缀搜索泄漏
    repo.git(&["switch", "-c", "other-branch"]).await.unwrap();
    let other_oid = commit_as(&repo, "other.txt", "x\n", "Alice", "other branch commit");
    repo.git(&["switch", "main"]).await.unwrap();

    // 建立远端并推送 c1..c4，再在本地新增一条未推送提交 c5
    let bare = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "--bare", "-q", "-b", "main"])
        .current_dir(bare.path())
        .status()
        .unwrap()
        .success());
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["push", "-u", "origin", "main"]).await.unwrap();
    let c5 = commit_as(
        &repo,
        "e.txt",
        "5\n",
        "Spring的个人台式机",
        "feat: unpushed work",
    );

    // authors 按提交数降序，返回全部作者
    let authors = repo
        .execute(&Request {
            op: "authors".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let list = authors.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[2]["name"], "Alice (Bot)");
    assert_eq!(list[2]["count"], 1);
    let counts: std::collections::HashMap<_, _> = list
        .iter()
        .map(|a| (a["name"].as_str().unwrap(), a["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(counts.get("Alice"), Some(&2));
    assert_eq!(counts.get("Spring的个人台式机"), Some(&2));
    assert_eq!(counts.get("Alice (Bot)"), Some(&1));

    // 关键词搜索：大小写不敏感且正确转义正则元字符
    let by_query = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            query: "INITIAL [CORE]+(ALPHA)?".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let q_entries = by_query["entries"].as_array().unwrap();
    assert_eq!(q_entries.len(), 1);
    assert_eq!(q_entries[0]["hash"], c1);
    assert_eq!(q_entries[0]["outgoing"], false);

    // 作者精确过滤：Alice 不应匹配 Alice (Bot)
    let by_alice = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            author: "Alice".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let alice_entries = by_alice["entries"].as_array().unwrap();
    assert_eq!(alice_entries.len(), 2);
    assert!(alice_entries.iter().all(|e| e["author"] == "Alice"));

    // 作者含正则元字符（括号）也能精确匹配
    let by_bot = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            author: "Alice (Bot)".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let bot_entries = by_bot["entries"].as_array().unwrap();
    assert_eq!(bot_entries.len(), 1);
    assert_eq!(bot_entries[0]["hash"], c2);

    // 过滤结果仍准确标记未推送（outgoing）状态
    let by_spring = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            author: "Spring的个人台式机".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let spring_entries = by_spring["entries"].as_array().unwrap();
    assert_eq!(spring_entries.len(), 2);
    assert_eq!(spring_entries[0]["hash"], c5);
    assert_eq!(spring_entries[0]["outgoing"], true);
    assert_eq!(spring_entries[1]["hash"], c3);
    assert_eq!(spring_entries[1]["outgoing"], false);

    // 哈希前缀搜索：匹配当前分支提交，且遵守作者过滤、不泄漏其他分支提交
    let by_hash = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            query: c3[..7].to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let hash_entries = by_hash["entries"].as_array().unwrap();
    assert_eq!(hash_entries.len(), 1);
    assert_eq!(hash_entries[0]["hash"], c3);

    let hash_wrong_author = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            query: c3[..7].to_string(),
            author: "Alice".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(hash_wrong_author["entries"].as_array().unwrap().is_empty());

    let hash_other_branch = repo
        .execute(&Request {
            op: "history".into(),
            limit: 30,
            query: other_oid[..7].to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(hash_other_branch["entries"].as_array().unwrap().is_empty());
}
