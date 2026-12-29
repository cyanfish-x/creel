use super::*;
use std::{fs, sync::Mutex};

#[test]
fn only_full_access_is_marked_dangerous() {
    let modes = permission_modes();
    assert_eq!(modes.len(), 3);
    for mode in modes {
        let expected = match mode.value.as_str() {
            "build" | "guarded" => None,
            "yolo" => Some("danger"),
            other => panic!("unexpected mode: {other}"),
        };
        assert_eq!(mode.tone.as_deref(), expected, "{}", mode.value);
    }
}

#[test]
fn manual_installation_with_unicode_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("中文安装");
    fs::create_dir_all(root.join("resources/glm")).unwrap();
    fs::create_dir_all(root.join("resources/config/provider")).unwrap();
    let exe = root.join("ZCode.exe");
    fs::write(&exe, "").unwrap();
    assert!(super::super::resolve_manual_selection(ID, &exe).is_err());
    fs::write(
        root.join("resources/config/provider/zcode-builtin.json"),
        "{}",
    )
    .unwrap();
    fs::write(root.join("resources/glm/zcode.cjs"), "").unwrap();
    assert_eq!(
        super::super::resolve_manual_selection(ID, &exe).unwrap(),
        exe
    );
}

async fn exchange(scenario: &str) -> (Result<RunOutcome>, String, Vec<Value>, Option<String>) {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = tokio::io::duplex(8192);
    let (output, input) = tokio::io::split(a);
    let client = Client::from_pipes(None, input, output);
    let native = (scenario == "yolo").then(|| "s".to_owned());
    let committed = Mutex::new(native.clone());
    let (cancel, stop) = tokio::sync::oneshot::channel();
    let (approve, approvals) = tokio::sync::mpsc::channel(1);
    let (_tx, steering) = tokio::sync::mpsc::channel(1);
    let events = Mutex::new(Vec::new());
    let choice = if scenario == "effort" {
        json!({"model":"p/m","effort":"high"})
    } else if matches!(scenario, "build" | "yolo" | "invalid") {
        json!({"mode":scenario})
    } else {
        json!({})
    };
    let image = [super::super::PreparedImage {
        path: "demo.png".into(),
        mime: "image/png".into(),
        base64: None,
    }];
    let req = RunRequest {
        cwd: dir.path(),
        native: native.as_deref(),
        manual_path: None,
        app_data_dir: None,
        images: if scenario.starts_with("image-") {
            &image
        } else {
            &[]
        },
        prompt: ("test", &choice),
        stop,
        approvals,
        steering,
        on_sent: Box::new(|id| {
            *committed.lock().unwrap() = Some(id.to_owned());
        }),
        emit: Box::new(|e| {
            if let Some(id) = e["approval"]["id"].as_str() {
                let option = match scenario {
                    "build" | "yolo" | "image-ok" => "deny",
                    _ => scenario,
                };
                approve.try_send((id.into(), option.into())).unwrap()
            }
            events.lock().unwrap().push(e);
            Ok(())
        }),
    };
    let mut trace = String::new();
    let server = async {
        let (rd, mut wr) = tokio::io::split(b);
        let mut lines = BufReader::new(rd).lines();
        let mut cancel = Some(cancel);
        let event = |ty: &str, payload: Value| json!({"method":"session/event","params":{"type":ty,"sessionId":"s","turnId":"t","payload":payload}});
        while let Some(line) = lines.next_line().await.unwrap() {
            let m: Value = serde_json::from_str(&line).unwrap();
            let method = m["method"]
                .as_str()
                .or_else(|| m["result"]["decision"].as_str())
                .unwrap();
            let expected = match scenario {
                "build" | "yolo" => scenario,
                _ => "guarded",
            };
            if matches!(method, "session/create" | "session/setMode") {
                assert_eq!(m["params"]["mode"], expected);
            }
            if method == "session/send" && scenario == "image-ok" {
                assert_eq!(m["params"]["attachments"][0]["localPath"], "demo.png");
            }
            trace.push_str(method);
            trace.push('\n');
            let ok = |result: Value| json!({"id":m["id"],"result":result});
            let replies = match method {
                "session/create" | "session/resume" => vec![ok(
                    json!({"session":{"sessionId":"s"},"settings":{"model":{"current":{"providerId":"p","modelId":"m"},"available":[{"ref":{"providerId":"p","modelId":"m"},"properties":{"inputFormat":if scenario=="image-missing"{json!({})}else{json!({"supportsImage":scenario=="image-ok"})}}}]}}}),
                )],
                "session/setMode" => vec![ok(
                    json!({"settings":{"permission":{"mode":if scenario=="unsafe"{"build"}else{expected}}}}),
                )],
                "session/setModel" => vec![ok(
                    json!({"settings":{"model":{"current":m["params"]["model"]},"thoughtLevel":{"current":"low"}}}),
                )],
                "session/send" if scenario == "stop" => {
                    cancel.take().unwrap().send(()).unwrap();
                    continue;
                }
                "session/send" if scenario == "exit" => break,
                "session/send" => vec![
                    ok(json!({"accepted":true})),
                    event("turn.started", json!({"messageId":"q"})),
                    json!({"method":"session/event","params":{"type":"turn.completed","sessionId":"s","turnId":"other"}}),
                    event(
                        "model.streaming",
                        json!({"kind":"reasoning_delta","delta":"think"}),
                    ),
                    event("tool.updated", json!({"toolCallId":"c","toolName":"read"})),
                    json!({"method":"interaction/requestPermission","id":77,"params":{"sessionId":"s","turnId":"t","options":[{"kind":"allow_once","optionId":"allow_once"},{"kind":"deny","optionId":"deny"}]}}),
                ],
                "allow" | "deny" => vec![
                    event("model.streaming", json!({"kind":"text_delta","delta":"hi"})),
                    event("turn.completed", json!({})),
                ],
                "session/messages" => vec![ok(
                    json!({"messages":[{"info":{"role":"assistant"},"parts":[{"type":"text","text":"corrected"}]}]}),
                )],
                _ => vec![ok(json!({}))],
            };
            for reply in replies {
                wr.write_all(format!("{reply}\n").as_bytes()).await.unwrap()
            }
        }
    };
    let (result, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(run_client(client, req), server)
    })
    .await
    .unwrap();
    (
        result,
        trace,
        events.into_inner().unwrap(),
        committed.into_inner().unwrap(),
    )
}
#[tokio::test]
async fn applies_requested_mode_before_send() {
    for scenario in ["build", "yolo"] {
        let (result, trace, _, _) = exchange(scenario).await;
        assert!(result.is_ok(), "{trace}");
        assert!(trace.contains("session/setMode\nsession/subscribe\nsession/send"));
    }
    let (result, trace, _, _) = exchange("invalid").await;
    assert!(result.is_err() && trace.is_empty());
}

#[tokio::test]
async fn refuses_unsafe_mode_and_wrong_effort() {
    for s in ["unsafe", "effort"] {
        let (result, trace, _, _) = exchange(s).await;
        assert!(result.is_err());
        assert!(trace.contains(if s == "unsafe" {
            "session/setMode"
        } else {
            "session/setModel"
        }));
        assert!(!trace.contains("session/send"));
    }
}
#[tokio::test]
async fn cancel_before_ack_stops_bound_session() {
    let (r, t, _, id) = exchange("stop").await;
    assert_eq!(r.unwrap(), RunOutcome::Stopped);
    assert_eq!(id.as_deref(), Some("s"));
    assert!(t.ends_with("session/stop\n"))
}
#[tokio::test]
async fn child_exit_is_an_error() {
    assert!(exchange("exit").await.0.is_err())
}
#[tokio::test]
async fn approval_and_stream_replay() {
    for (s, decision) in [("allow_once", "allow"), ("deny", "deny")] {
        let (r, t, events, _) = exchange(s).await;
        assert_eq!(r.unwrap(), RunOutcome::Completed);
        assert!(t.lines().any(|l| l == decision));
        assert!(events
            .iter()
            .any(|v| v["activity"]["status"] == "completed"));
        assert!(events.iter().any(|v| v["activity"]["id"] == "c"));
        assert!(events.iter().any(|v| v["delta"] == "hi"));
        assert_eq!(events.last().unwrap()["transcriptBlocks"][0], "corrected");
    }
}
#[test]
fn history_preserves_structure() {
    let result = replay(&[
        json!({"info":{"role":"user","time":{"created":10}},"parts":[{"type":"text","text":"q"}]}),
        json!({"info":{"role":"assistant"},"parts":[{"type":"reasoning","text":"idea"},{"type":"text","text":"a"},{"type":"tool","callId":"c","state":{"status":"completed","output":"done"}}]}),
        json!({"info":{"role":"assistant","error":{"message":"oops"},"time":{"completed":30}},"parts":[{"type":"text","text":"b"}]}),
    ]);
    let t = &result["turns"][0];
    assert_eq!(t["reply"], "a\n\nb");
    assert_eq!(t["blocks"][2]["detail"], "done");
    assert_eq!(t["outcome"], "failed");
    assert_eq!(t["notice"], "oops");
    assert_eq!(t["ended"], 30);
}

#[tokio::test]
async fn image_input_requires_explicit_model_support() {
    for scenario in ["image-no", "image-missing"] {
        let (result, trace, _, _) = exchange(scenario).await;
        assert!(result.is_err());
        assert!(!trace.contains("session/send"));
    }
    let (result, trace, _, _) = exchange("image-ok").await;
    assert_eq!(result.unwrap(), RunOutcome::Completed);
    assert!(trace.contains("session/send"));
}
