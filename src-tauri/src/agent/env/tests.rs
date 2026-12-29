use super::stream::{read_progress_lines, run_capture_with_timeout, run_cli_process, OutputStream};
use super::*;
use std::path::Path;
use tokio::sync::mpsc;

    #[test]
    fn redacts_emails_without_touching_urls_or_versions() {
        assert_eq!(
            redact_sensitive("Signed in as alice.smith@example.com (Google OAuth)."),
            "Signed in as [redacted-email] (Google OAuth)."
        );
        assert_eq!(
            redact_sensitive("Open https://auth.example.com/oauth?user=a@b.com now"),
            "Open https://auth.example.com/oauth?user=a@b.com now"
        );
        assert_eq!(redact_sensitive("0.179.0"), "0.179.0");
    }

    #[test]
    fn parses_versions_and_auth_summaries() {
        assert_eq!(
            parse_version_output("codex", "codex-cli 0.179.0\n", ""),
            Some("0.179.0".into())
        );
        assert_eq!(
            parse_version_output("agy", "1.6.3\r\n", ""),
            Some("1.6.3".into())
        );

        let codex_ok = parse_auth_status("codex", true, "Logged in using ChatGPT\n", "");
        assert_eq!(
            codex_ok,
            (
                true,
                Some("chatgpt".into()),
                Some("Signed in (ChatGPT)".into()),
                None
            )
        );

        let codex_api = parse_auth_status("codex", true, "Logged in using API key", "");
        assert_eq!(
            codex_api,
            (
                true,
                Some("api_key".into()),
                Some("Signed in (API Key)".into()),
                None
            )
        );

        let codex_no = parse_auth_status("codex", false, "", "Not logged in");
        assert_eq!(codex_no, (false, None, Some("Not signed in".into()), None));

        let agy_ok = parse_auth_status(
            "agy",
            true,
            "Signed in as someone@gmail.com (Google OAuth).\n",
            "",
        );
        assert_eq!(
            agy_ok,
            (
                true,
                Some("google_oauth".into()),
                Some("Signed in (Google OAuth)".into()),
                None
            )
        );
        assert!(!format!("{agy_ok:?}").contains("someone@gmail.com"));

        let agy_no = parse_auth_status("agy", false, "Not signed in", "");
        assert_eq!(agy_no, (false, None, Some("Not signed in".into()), None));
    }

    #[test]
    fn detects_unsupported_agy_login_subcommand() {
        assert!(is_unsupported_login_subcommand(
            "agy",
            "",
            "Error: unexpected argument \"login\".\nPrompts are read only from -p/--print"
        ));
        assert!(is_unsupported_login_subcommand(
            "agy",
            "unknown command 'login'",
            ""
        ));
        assert!(!is_unsupported_login_subcommand(
            "agy",
            "Not signed in",
            ""
        ));
        assert!(!is_unsupported_login_subcommand(
            "codex",
            "",
            "Error: unexpected argument \"login\"."
        ));
        assert!(can_self_update("agy"));
        assert!(!can_self_update("codex"));
        assert_eq!(
            install_script("codex"),
            Some("irm https://chatgpt.com/codex/install.ps1 | iex")
        );
        assert_eq!(
            install_script("agy"),
            Some("irm https://antigravity.google/cli/install.ps1 | iex")
        );
        assert_eq!(install_script("other"), None);
    }

    #[test]
    fn strips_ansi_escape_sequences() {
        assert_eq!(
            strip_ansi("\x1b[32mDownloading\x1b[0m 50%\x1b]0;title\x07!"),
            "Downloading 50%!"
        );
        assert_eq!(strip_ansi("plain\ttext"), "plain\ttext");
    }

    #[tokio::test]
    async fn read_progress_lines_handles_cr_overwrite_and_crlf() {
        let data = b"Downloading 10%\rDownloading 20%\rDone!\r\nInstalled.\r\n";
        let (tx, mut rx) = mpsc::channel(16);
        read_progress_lines(&data[..], OutputStream::Stdout, tx).await;
        let mut items = Vec::new();
        while let Some(item) = rx.recv().await {
            items.push((item.text, item.replace_prev));
        }
        assert_eq!(
            items,
            vec![
                ("Downloading 10%".into(), false),
                ("Downloading 20%".into(), true),
                ("Done!".into(), true),
                ("Installed.".into(), false),
            ]
        );
    }

    #[test]
    fn extracts_auth_url_cleanly() {
        assert_eq!(
            extract_auth_url("Please visit https://auth.openai.com/authorize?state=abc)."),
            Some("https://auth.openai.com/authorize?state=abc".into())
        );
        assert_eq!(
            extract_auth_url("no link here"),
            None
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn probes_missing_manual_path_as_invalid_without_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.exe");
        let status = probe_agent("codex", Some(&missing.display().to_string()), None).await;
        assert_eq!(status.status, "invalid_path");
        assert_eq!(status.source, CliSource::Manual);
        assert_eq!(status.path, Some(missing.display().to_string()));
        assert!(status.version.is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn probes_single_agent_timeout_isolated() {
        let ps = Path::new("powershell.exe");
        let res = run_capture_with_timeout(
            ps,
            &["-NoProfile", "-Command", "Start-Sleep -Seconds 5"],
            Duration::from_millis(250),
            None,
        )
        .await;
        assert!(res.is_err());
        assert!(res.unwrap_err().to_lowercase().contains("timed out"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cli_process_extracts_url_preserves_indent_and_supports_cancel() {
        let ps = Path::new("powershell.exe");
        let mut urls = Vec::new();
        let mut lines = Vec::new();
        let (_tx, rx) = oneshot::channel();
        let args = vec![
            "-NoProfile".into(),
            "-Command".into(),
            "Write-Output '  indented line'; Write-Output 'Open https://example.com/oauth?code=123'; exit 0".into(),
        ];
        let outcome = run_cli_process(
            ps,
            &args,
            Duration::from_secs(5),
            None,
            rx,
            |u| urls.push(u),
            |line, replace| lines.push((line, replace)),
        )
        .await;
        assert_eq!(
            outcome,
            CliProcessOutcome::Completed {
                auth_url: Some("https://example.com/oauth?code=123".into())
            }
        );
        assert_eq!(urls, vec!["https://example.com/oauth?code=123"]);
        assert_eq!(lines[0], ("  indented line".into(), false));

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let sleep_args = vec![
            "-NoProfile".into(),
            "-Command".into(),
            "Start-Sleep -Seconds 10".into(),
        ];
        let cancel_handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let _ = cancel_tx.send(());
        });
        let cancelled = run_cli_process(
            ps,
            &sleep_args,
            Duration::from_secs(5),
            None,
            cancel_rx,
            |_| {},
            |_, _| {},
        )
        .await;
        let _ = cancel_handle.await;
        assert_eq!(cancelled, CliProcessOutcome::Cancelled);
    }

    #[test]
    fn cancellation_is_scoped_by_agent_and_task_kind() {
        let registry = CliTaskRegistry::default();
        let (id, mut first) = registry.begin("agy", CliTaskKind::Update).unwrap();
        let (_, mut other) = registry.begin("codex", CliTaskKind::Update).unwrap();
        assert!(!registry.cancel("agy", Some(CliTaskKind::Install)));
        assert!(registry.cancel("agy", Some(CliTaskKind::Update)));
        assert!(first.try_recv().is_ok());
        registry.finish("agy", id);
        assert!(!registry.updating("agy"));
        assert!(registry.updating("codex"));
        registry.cancel_all();
        assert!(other.try_recv().is_ok());
    }

    #[test]
    fn registry_waits_for_cancelled_task_and_ignores_stale_finish() {
        let registry = CliTaskRegistry::default();
        let (id1, mut rx1) = registry.begin("agy", CliTaskKind::Update).unwrap();
        assert!(registry.updating("agy"));
        assert!(registry.begin("agy", CliTaskKind::Update).is_err());
        assert!(registry.cancel("agy", Some(CliTaskKind::Update)));
        assert!(rx1.try_recv().is_ok());

        assert!(registry.begin("agy", CliTaskKind::Install).is_err());
        registry.finish("agy", id1);
        let (id2, mut rx2) = registry.begin("agy", CliTaskKind::Install).unwrap();
        assert_ne!(id1, id2);
        registry.finish("agy", id1);
        assert!(rx2.try_recv().is_err());
        assert!(registry.cancel("agy", Some(CliTaskKind::Install)));
        assert!(rx2.try_recv().is_ok());
    }

    #[test]
    fn maps_multiline_unsupported_login_and_task_specific_timeout_labels() {
        let (code, msg, _) = map_process_failure(
            CliTaskKind::Login,
            CliTaskKind::Login.codes(),
            CliProcessOutcome::Exited {
                code: Some(2),
                last_line: Some("Prompts are read only from -p/--print".into()),
                auth_url: None,
            },
            Some(r#"Error: unexpected argument "login"."#.into()),
        );
        assert_eq!(code, "login_unsupported");
        assert_eq!(msg, r#"Error: unexpected argument "login"."#);

        let (upd_code, upd_msg, _) = map_process_failure(
            CliTaskKind::Update,
            CliTaskKind::Update.codes(),
            CliProcessOutcome::TimedOut {
                minutes: 3,
                auth_url: None,
            },
            None,
        );
        assert_eq!(upd_code, "update_timeout");
        assert!(upd_msg.starts_with("Update timed out"));

        let (inst_code, inst_msg, _) = map_process_failure(
            CliTaskKind::Install,
            CliTaskKind::Install.codes(),
            CliProcessOutcome::TimedOut {
                minutes: 5,
                auth_url: None,
            },
            None,
        );
        assert_eq!(inst_code, "install_timeout");
        assert!(inst_msg.starts_with("Installation timed out"));
    }

    #[tokio::test]
    async fn read_progress_lines_handles_split_crlf_across_chunks() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(16);
        let read_task = tokio::spawn(read_progress_lines(reader, OutputStream::Stdout, tx));
        writer.write_all(b"Step 1\r").await.unwrap();
        writer.flush().await.unwrap();
        writer.write_all(b"\nStep 2\rStep 2b\r\n").await.unwrap();
        drop(writer);
        read_task.await.unwrap();

        let mut items = Vec::new();
        while let Some(item) = rx.recv().await {
            items.push((item.text, item.replace_prev));
        }
        assert_eq!(
            items,
            vec![
                ("Step 1".into(), false),
                ("Step 2".into(), false),
                ("Step 2b".into(), true),
            ]
        );
    }

    #[test]
    fn installation_channels_follow_the_selected_executable() {
        use InstallChannel::*;
        let local = std::path::Path::new("Local");
        let channel = |agent, name: &str| runtime_policy(agent, &local.join(name), Some(local)).0;
        assert_eq!(channel("codex", "OpenAI/Codex/bin/old/Codex.exe"), Desktop);
        assert_eq!(channel("codex", "Programs/OpenAI/Codex/bin/codex.exe"), Standalone);
        assert_eq!(channel("codex", "Other/OpenAI/Codex/bin/hash/codex.exe"), External);
        assert_eq!(channel("codex", "OpenAI/Codex/bin/codex.exe"), External);
        assert_eq!(channel("agy", "agy.exe"), Standalone);
        assert_eq!(channel("zcode-desktop", "ZCode.exe"), Desktop);
    }

    #[test]
    fn npm_update_pins_package_and_prefix() {
        let root = std::path::Path::new("Node installation");
        let (node, args) = npm_update(root, "0.180.0").unwrap();
        assert_eq!(node, root.join("node.exe"));
        assert_eq!(&args[3..], ["--prefix", "Node installation", "@openai/codex@0.180.0"]);
        assert!(npm_update(root, "latest").is_err());
        assert!(codex_npm_root(&root.join("codex.exe")).is_none());
    }

    #[test]
    fn update_requires_the_selected_binary_and_version() {
        let mut env: CliEnvStatus = serde_json::from_value(json!({
            "agent": "codex", "status": "ready", "source": "auto", "path": "selected",
            "version": "1.2.3", "checkedAt": 1
        })).unwrap();
        let target = ("selected".to_owned(), Some("1.2.3".to_owned()));
        let verified_update = |env: &CliEnvStatus, target: Option<&(String, Option<String>)>|
            verification_error(CliTaskKind::Update, env, target).is_none();
        assert!(verified_update(&env, Some(&target)));
        env.version = Some("1.2.4".into());
        assert_eq!(verification_error(CliTaskKind::Update, &env, Some(&target)), Some("update_version_mismatch"));
        env.agent = "agy".into();
        assert!(verified_update(&env, Some(&target)));
        env.agent = "codex".into();
        env.version = Some("1.2.2".into());
        assert!(!verified_update(&env, Some(&target)));
        env.version = Some("1.2.3".into());
        env.path = Some("other".into());
        assert!(!verified_update(&env, Some(&target)));
        env.status = "error".into();
        assert!(!verified_update(&env, None));
        assert_eq!(verification_error(CliTaskKind::Install, &env, None), Some("install_unverified"));
        env.status = "not_logged_in".into();
        assert_eq!(verification_error(CliTaskKind::Install, &env, None), None);
        assert_eq!(verification_error(CliTaskKind::Update, &env, Some(&target)), Some("update_path_changed"));
        let unknown = ("selected".into(), None);
        assert_eq!(verification_error(CliTaskKind::Update, &env, Some(&unknown)), Some("update_path_changed"));
        env.path = Some("selected".into());
        assert_eq!(verification_error(CliTaskKind::Update, &env, Some(&unknown)), None);
        env.version = None;
        assert_eq!(verification_error(CliTaskKind::Update, &env, None), Some("update_unverified"));
    }
