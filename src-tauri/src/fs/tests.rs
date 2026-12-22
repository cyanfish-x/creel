use super::*;
use tempfile::tempdir;

#[test]
fn list_dir_sorts_dirs_before_files() {
    let dir = tempdir().unwrap();
    stdfs::create_dir(dir.path().join("src")).unwrap();
    stdfs::write(dir.path().join("b.txt"), "b").unwrap();
    stdfs::write(dir.path().join("a.txt"), "a").unwrap();

    let res = list_dir(dir.path(), "").unwrap();
    let entries = res["entries"].as_array().unwrap();
    let names: Vec<_> = entries.iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["src", "a.txt", "b.txt"]);
    assert_eq!(entries[0]["isDir"], true);
    assert_eq!(entries[1]["isDir"], false);
}

#[test]
fn reject_parent_dir_escape() {
    let dir = tempdir().unwrap();
    let err = read_file(dir.path(), "../secret.txt").unwrap_err();
    assert!(err.contains("不允许访问项目目录之外的路径"));
    let err = list_dir(dir.path(), "..").unwrap_err();
    assert!(err.contains("不允许访问项目目录之外的路径"));
}

#[test]
fn read_file_handles_text_binary_and_size_limit() {
    let dir = tempdir().unwrap();
    stdfs::write(dir.path().join("hello.ts"), "export const x = 1;\n").unwrap();
    let ok = read_file(dir.path(), "hello.ts").unwrap();
    assert_eq!(ok["binary"], false);
    assert_eq!(ok["truncated"], false);
    assert_eq!(ok["content"], "export const x = 1;\n");

    stdfs::write(dir.path().join("bin.dat"), b"\x00\x01\x02\x03").unwrap();
    let bin = read_file(dir.path(), "bin.dat").unwrap();
    assert_eq!(bin["binary"], true);
    assert!(bin["content"].is_null());

    stdfs::write(dir.path().join("big.log"), vec![b'a'; (MAX_READ_BYTES as usize) + 1]).unwrap();
    let big = read_file(dir.path(), "big.log").unwrap();
    assert_eq!(big["truncated"], true);
    assert!(big["content"].is_null());
}

#[test]
fn search_files_skips_ignored_dirs_and_ranks_filename_hits() {
    let dir = tempdir().unwrap();
    stdfs::create_dir_all(dir.path().join("src/nested")).unwrap();
    stdfs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
    stdfs::create_dir_all(dir.path().join("target/debug")).unwrap();
    stdfs::write(dir.path().join("src/chat.ts"), "").unwrap();
    stdfs::write(dir.path().join("src/nested/my-chat-helper.ts"), "").unwrap();
    stdfs::write(dir.path().join("node_modules/pkg/chat.ts"), "").unwrap();
    stdfs::write(dir.path().join("target/debug/chat.rs"), "").unwrap();

    let res = search_files(dir.path(), "chat", 20).unwrap();
    let files: Vec<_> = res["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(files, vec!["src/chat.ts", "src/nested/my-chat-helper.ts"]);
}
