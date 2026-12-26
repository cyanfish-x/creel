use super::*;
use std::fs;

async fn init() -> (tempfile::TempDir, Repo) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::from_dir(tmp.path().to_owned());
    repo.git(&["init", "-b", "main"]).await.unwrap();
    for (k, v) in [
        ("user.name", "Creel Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgSign", "false"),
        ("core.hooksPath", "disabled-hooks"),
        ("core.autocrlf", "false"),
    ] {
        repo.git(&["config", k, v]).await.unwrap();
    }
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

#[tokio::test]
async fn delete_modify_conflict_and_diverged_sync() {
    let (_tmp, repo) = init().await;
    let bare = tempfile::tempdir().unwrap();
    repo.git(&["init", "--bare", "-b", "main", bare.path().to_str().unwrap()])
        .await
        .unwrap();
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()])
        .await
        .unwrap();

    let f_a = repo.root.join("a.txt");
    let f_b = repo.root.join("b.txt");
    fs::write(&f_a, "base\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    let mut publish = req(&repo, "publish").await;
    publish.remote = "origin".into();
    repo.execute(&publish).await.unwrap();

    // Create diverged commit on remote via second clone
    let clone_dir = tempfile::tempdir().unwrap();
    repo.git(&[
        "clone",
        bare.path().to_str().unwrap(),
        clone_dir.path().to_str().unwrap(),
    ])
    .await
    .unwrap();
    let other_repo = Repo::from_dir(clone_dir.path().to_owned());
    for (k, v) in [
        ("user.name", "Other"),
        ("user.email", "other@example.invalid"),
        ("commit.gpgSign", "false"),
        ("core.autocrlf", "false"),
    ] {
        other_repo.git(&["config", k, v]).await.unwrap();
    }
    fs::write(other_repo.root.join("remote.txt"), "r1\n").unwrap();
    run(&other_repo, "stage").await;
    run(&other_repo, "commit").await;
    run(&other_repo, "push").await;

    // Local non-overlapping commit
    fs::write(&f_b, "local\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    // Default sync automatically merges and pushes when pull.rebase is unset/false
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
    run(&other_repo, "pull").await;
    fs::write(other_repo.root.join("remote2.txt"), "r2\n").unwrap();
    run(&other_repo, "stage").await;
    run(&other_repo, "commit").await;
    run(&other_repo, "push").await;

    fs::write(repo.root.join("local2.txt"), "l2\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
    repo.git(&["config", "pull.rebase", "true"]).await.unwrap();
    run(&repo, "sync").await;
    let rebase_parents = repo
        .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
        .await
        .unwrap();
    assert_eq!(rebase_parents.split_whitespace().count(), 2); // linear single parent
    repo.git(&["config", "pull.rebase", "false"]).await.unwrap();

    // Diverged conflicting sync returns GIT_CONFLICT, stops in merge state, and does NOT push
    run(&other_repo, "pull").await;
    fs::write(other_repo.root.join("a.txt"), "remote-conflict\n").unwrap();
    run(&other_repo, "stage").await;
    run(&other_repo, "commit").await;
    run(&other_repo, "push").await;

    fs::write(&f_a, "local-conflict\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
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

    // Explicit pull(mode="rebase") works even when pull.rebase=false
    run(&other_repo, "pull").await;
    fs::write(other_repo.root.join("remote3.txt"), "r3\n").unwrap();
    run(&other_repo, "stage").await;
    run(&other_repo, "commit").await;
    run(&other_repo, "push").await;
    fs::write(repo.root.join("local3.txt"), "l3\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;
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

    // Now test delete/modify conflict resolution with "ours" (delete)
    let mut br = req(&repo, "create").await;
    br.name = "del-branch".into();
    repo.execute(&br).await.unwrap();
    fs::write(&f_a, "modified\n").unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

    let mut sw = req(&repo, "switch").await;
    sw.name = "main".into();
    repo.execute(&sw).await.unwrap();
    fs::remove_file(&f_a).unwrap();
    run(&repo, "stage").await;
    run(&repo, "commit").await;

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
