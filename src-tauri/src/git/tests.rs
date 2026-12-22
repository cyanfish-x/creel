use super::*;
use std::fs;

async fn init() -> (tempfile::TempDir, Repo) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo(tmp.path().to_owned());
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
    let file = repo.0.join(path);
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
    repo.git(&["init", "--bare", bare.path().to_str().unwrap()])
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
    fs::write(repo.0.join("a"), "1").unwrap();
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
    fs::write(repo.0.join("a"), "2").unwrap();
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
    let file = repo.0.join("a.txt");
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
