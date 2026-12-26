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
    assert!(err.contains("outside project folder"));
    let err = list_dir(dir.path(), "..").unwrap_err();
    assert!(err.contains("outside project folder"));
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

#[test]
fn encode_base64_matches_rfc_vectors() {
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"f"), "Zg==");
    assert_eq!(encode_base64(b"fo"), "Zm8=");
    assert_eq!(encode_base64(b"foo"), "Zm9v");
    assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
    assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
    assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn read_image_handles_supported_unsupported_escape_and_size_limit() {
    let dir = tempdir().unwrap();
    let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    stdfs::write(dir.path().join("logo.png"), png_bytes).unwrap();
    let ok = read_image(dir.path(), "logo.png").unwrap();
    assert_eq!(ok["mime"], "image/png");
    assert_eq!(ok["truncated"], false);
    assert_eq!(ok["size"], png_bytes.len() as u64);
    assert_eq!(
        ok["dataUrl"],
        format!("data:image/png;base64,{}", encode_base64(png_bytes))
    );

    stdfs::write(dir.path().join("note.txt"), "hello").unwrap();
    let err = read_image(dir.path(), "note.txt").unwrap_err();
    assert!(err.starts_with("[CREEL_ERR:FS_UNSUPPORTED_IMAGE]"));

    let err = read_image(dir.path(), "../outside.png").unwrap_err();
    assert!(err.contains("outside project folder"));

    stdfs::write(
        dir.path().join("huge.png"),
        vec![0u8; (MAX_IMAGE_BYTES as usize) + 1],
    )
    .unwrap();
    let huge = read_image(dir.path(), "huge.png").unwrap();
    assert_eq!(huge["truncated"], true);
    assert!(huge["dataUrl"].is_null());
}

#[test]
fn read_external_handles_absolute_and_rejects_relative() {
    let dir = tempdir().unwrap();
    let txt_path = dir.path().join("outside.mjs");
    stdfs::write(&txt_path, "console.log('hi');").unwrap();

    // 未在会话工具调用中登记过的外部文件必须被拒绝
    let deny_err = read_file_external(txt_path.to_str().unwrap()).unwrap_err();
    assert!(deny_err.contains("external paths"));

    allow_external_file(txt_path.to_str().unwrap());
    let ok = read_file_external(txt_path.to_str().unwrap()).unwrap();
    assert_eq!(ok["content"], "console.log('hi');");
    assert_eq!(ok["binary"], false);

    let png_path = dir.path().join("outside.png");
    let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    stdfs::write(&png_path, png_bytes).unwrap();
    allow_external_file(png_path.to_str().unwrap());
    let img = read_image_external(png_path.to_str().unwrap()).unwrap();
    assert_eq!(img["mime"], "image/png");
    assert_eq!(img["truncated"], false);

    let rel_err = read_file_external("relative/path.ts").unwrap_err();
    assert!(rel_err.contains("absolute"));
}

#[test]
fn reveal_command_opens_directory_directly_and_selects_files() {
    let dir = tempdir().unwrap();
    let root = stdfs::canonicalize(dir.path()).unwrap();
    let file = root.join("hello.txt");
    stdfs::write(&file, "hi").unwrap();

    let (_, resolved_root) = resolve_inside(&root, "").unwrap();
    assert_eq!(resolved_root, root);

    let (dir_cmd, dir_args, _) = reveal_command_args(&resolved_root);
    let (file_cmd, file_args, _) = reveal_command_args(&file);

    #[cfg(windows)]
    {
        assert_eq!(dir_cmd, "explorer");
        assert_eq!(dir_args, vec![clean_display_path(&resolved_root)]);
        assert_eq!(file_cmd, "explorer");
        assert_eq!(file_args, vec![format!("/select,{}", clean_display_path(&file))]);
    }
    #[cfg(target_os = "macos")]
    {
        assert_eq!(dir_cmd, "open");
        assert_eq!(dir_args, vec![clean_display_path(&resolved_root)]);
        assert_eq!(file_cmd, "open");
        assert_eq!(file_args, vec!["-R".to_owned(), clean_display_path(&file)]);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        assert_eq!(dir_cmd, "xdg-open");
        assert_eq!(dir_args, vec![clean_display_path(&resolved_root)]);
        assert_eq!(file_cmd, "xdg-open");
        assert_eq!(file_args, vec![clean_display_path(&resolved_root)]);
    }
}
