use super::*;
use std::{fs, sync::Mutex};

#[test]
fn browser_cleanup_preserves_final_text_in_history_and_snapshot() {
    let user = json!({"info":{"role":"user"},"parts":[{"type":"text","text":"q"}]});
    let mut answer = json!({"info":{"role":"assistant","finish":"stop"},"parts":[
        {"type":"reasoning","text":"idea"},
        {"type":"text","text":"a"},{"type":"text","text":"b"},{"type":"step-finish"},
        {"type":"tool","tool":"mcp__node_repl__js","callId":"end",
         "state":{"input":{"source":"browser_turn_end"},"status":"completed","output":"done"}}
    ]});
    let history = replay(&[user, answer.clone()]);
    let blocks = &history["turns"][0]["blocks"];
    assert_eq!(blocks[0]["kind"], "reasoning");
    assert_eq!(blocks[1]["detail"], "done");
    assert_eq!(blocks[2], "a");
    assert_eq!(blocks[3], "b");
    assert_eq!(history["turns"][0]["reply"], "a\n\nb");
    let snapshot = |m| transcript::final_blocks(&[m]).unwrap();
    assert_eq!(&snapshot(answer.clone())["transcriptBlocks"], blocks);
    answer["parts"][4]["state"]["input"] = json!({});
    assert_eq!(snapshot(answer)["transcriptBlocks"][3]["id"], "end");
}

#[test]
fn only_browser_cleanup_after_a_finished_step_moves_before_the_answer() {
    let cleanup = |id: &str| json!({
        "type":"tool","callId":id,"state":{"input":{"source":"browser_turn_end"}}
    });
    let blocks = |finish: &str, parts: Value| {
        let message = json!({"info":{"role":"assistant","finish":finish},"parts":parts});
        transcript::final_blocks(&[message]).unwrap()["transcriptBlocks"].take()
    };
    let tool = json!({"type":"tool","callId":"real"});
    let text = json!({"type":"text","text":"answer"});
    let end = json!({"type":"step-finish"});
    let parts = json!([tool, text, end, cleanup("one"), cleanup("two")]);
    let result = blocks("stop", parts.clone());
    assert_eq!(result[0]["id"], "real");
    assert_eq!(result[1]["id"], "one");
    assert_eq!(result[2]["id"], "two");
    assert_eq!(result[3], "answer");

    let unfinished = blocks("tool-calls", parts);
    assert_eq!(unfinished[1], "answer");
    assert_eq!(unfinished[3]["id"], "two");
    let no_boundary = blocks("stop", json!([text, cleanup("one")]));
    assert_eq!(no_boundary[0], "answer");
    assert_eq!(no_boundary[1]["id"], "one");
    let no_answer = blocks("stop", json!([tool, end, cleanup("one")]));
    assert_eq!(no_answer.as_array().unwrap().len(), 2);
    assert_eq!(no_answer[0]["id"], "real");
    assert_eq!(no_answer[1]["id"], "one");
}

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

#[tokio::test]
async fn permission_reannounce_dedupes_and_ignores_stale_retries() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = tokio::io::duplex(8192);
    let (output, input) = tokio::io::split(a);
    let client = Client::from_pipes(None, input, output);
    let (_cancel, stop) = tokio::sync::oneshot::channel();
    let (approve, approvals) = tokio::sync::mpsc::channel(4);
    let (_tx, steering) = tokio::sync::mpsc::channel(1);
    let events = Mutex::new(Vec::new());
    let choice = json!({});
    let approval_ids = Mutex::new(Vec::<String>::new());
    let req = RunRequest {
        cwd: dir.path(),
        native: None,
        manual_path: None,
        app_data_dir: None,
        images: &[],
        prompt: ("test", &choice),
        stop,
        approvals,
        steering,
        on_sent: Box::new(|_| {}),
        emit: Box::new(|e| {
            if let Some(id) = e["approval"]["id"].as_str() {
                approval_ids.lock().unwrap().push(id.to_owned());
            }
            if e["approvalResolved"]["id"] == "a2" && e["approvalResolved"]["outcome"] == "expired"
            {
                // 确保 server-1/server-2/server-3 与 permission.resolved 全部处理完再答复 a1。
                approve.try_send(("a1".into(), "allow_once".into())).unwrap();
            }
            events.lock().unwrap().push(e);
            Ok(())
        }),
    };
    let perm_msg = |rpc_id: &str, rid: &str| {
        json!({
            "method": "interaction/requestPermission",
            "id": rpc_id,
            "params": {
                "sessionId": "s",
                "turnId": "t",
                "requestId": rid,
                "toolName": "Bash",
                "input": {"command": "echo hi"},
                "options": [
                    {"kind": "allow_once", "optionId": "allow_once"},
                    {"kind": "deny", "optionId": "deny"}
                ]
            }
        })
    };
    let server = async {
        let (rd, mut wr) = tokio::io::split(b);
        let mut lines = BufReader::new(rd).lines();
        let event = |ty: &str, payload: Value| {
            json!({"method":"session/event","params":{"type":ty,"sessionId":"s","turnId":"t","payload":payload}})
        };
        let mut replied_ids = Vec::<Value>::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            let m: Value = serde_json::from_str(&line).unwrap();
            let method = m["method"].as_str().unwrap_or_default();
            let ok = |result: Value| json!({"id":m["id"],"result":result});
            match method {
                "session/create" => {
                    wr.write_all(
                        format!("{}\n", ok(json!({"session":{"sessionId":"s"}}))).as_bytes(),
                    )
                    .await
                    .unwrap();
                }
                "session/setMode" => {
                    wr.write_all(
                        format!(
                            "{}\n",
                            ok(json!({"settings":{"permission":{"mode":"guarded"}}}))
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
                }
                "session/subscribe" => {
                    wr.write_all(format!("{}\n", ok(json!({}))).as_bytes())
                        .await
                        .unwrap();
                }
                "session/send" => {
                    for reply in [
                        ok(json!({"accepted":true})),
                        event("turn.started", json!({"messageId":"q"})),
                        perm_msg("server-1", "req-1"),
                        perm_msg("server-2", "req-1"),
                        perm_msg("server-3", "req-2"),
                        event("permission.resolved", json!({"requestId":"req-2"})),
                        perm_msg("server-4", "req-2"),
                    ] {
                        wr.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                    }
                }
                "" => {
                    replied_ids.push(m["id"].clone());
                    assert_eq!(m["result"]["decision"], "allow");
                    // 答复后模拟滞留在管道中的同 requestId 重发，不应再弹新卡也不应回包 deny。
                    wr.write_all(format!("{}\n", perm_msg("server-5", "req-1")).as_bytes())
                        .await
                        .unwrap();
                    wr.write_all(
                        format!("{}\n", event("turn.completed", json!({}))).as_bytes(),
                    )
                    .await
                    .unwrap();
                }
                "session/messages" => {
                    wr.write_all(format!("{}\n", ok(json!({"messages":[]}))).as_bytes())
                        .await
                        .unwrap();
                }
                _ => {
                    wr.write_all(format!("{}\n", ok(json!({}))).as_bytes())
                        .await
                        .unwrap();
                }
            }
        }
        replied_ids
    };
    let (result, replied_ids) = timeout(Duration::from_secs(5), async {
        tokio::join!(run_client(client, req), server)
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap(), RunOutcome::Completed);
    // req-1 与 req-2 各只产生一次卡片，答复使用 req-1 最新的 server-2。
    assert_eq!(*approval_ids.lock().unwrap(), vec!["a1", "a2"]);
    assert_eq!(replied_ids, vec![json!("server-2")]);
    let events = events.into_inner().unwrap();
    assert!(events.iter().any(|e| {
        e["approvalResolved"]["id"] == "a2" && e["approvalResolved"]["outcome"] == "expired"
    }));
    assert!(events.iter().any(|e| {
        e["approvalResolved"]["id"] == "a1" && e["approvalResolved"]["outcome"] == "allowed"
    }));
}

#[test]
fn background_launch_is_not_completion() {
    let mut stream = Stream::default();
    let bash = json!({"type":"tool","tool":"Bash","callId":"b","state":{"status":"completed","input":{"command":"check","run_in_background":true},"output":"Command running in background with ID: exec_1"}});
    let event = json!({"type":"part.upserted","payload":{"part":bash}});
    let a = &stream.update(&event)[0]["activity"];
    assert_eq!(a["kind"], "commandExecution");
    assert_eq!(a["background"], true);
    assert_eq!(a["status"], "in_progress");
    assert!(a["detail"].as_str().unwrap().contains("exec_1"));
    let running = json!({"taskId":"exec_1","toolCallId":"b","toolName":"Bash","status":"running"});
    assert!(stream.job(&running).is_some());
    let mut done = running.clone();
    done["status"] = json!("failed");
    assert_eq!(stream.job(&done).unwrap()["activity"]["status"], "failed");
    assert!(stream.job(&running).is_none());
    assert_eq!(stream.update(&event)[0]["activity"]["status"], "failed");
    let answer = json!({"info":{"role":"assistant"},"parts":[bash,{"type":"tool","tool":"Bash","callId":"fg","state":{"status":"completed","input":{"command":"echo"}}}]});
    let mut snapshot = transcript::final_blocks(&[answer]).unwrap();
    let blocks = snapshot["transcriptBlocks"].as_array_mut().unwrap();
    stream.reconcile(blocks);
    assert_eq!(blocks[0]["status"], "failed");
    assert_eq!(blocks[1]["kind"], "tool");
}

#[test]
fn background_agent_lifecycle_and_history() {
    let mut stream = Stream::default();
    let mut job =
        json!({"agentId":"a","background":true,"parentToolCallId":"c","childSessionId":"child"});
    assert_eq!(
        stream.job(&job).unwrap()["activity"]["status"],
        "in_progress"
    );
    job["status"] = json!("completed");
    assert_eq!(stream.job(&job).unwrap()["activity"]["status"], "completed");
    let mut history = replay(&[
        json!({"info":{"role":"user"},"parts":[{"type":"text","text":"review"}]}),
        json!({"info":{"role":"assistant"},"parts":[{"type":"tool","tool":"Agent","callId":"c","metadata":{"background":true,"childSessionId":"child"},"state":{"status":"completed","input":{"description":"inspect"}}}]}),
    ]);
    let agent = &history["turns"][0]["blocks"][0];
    assert_eq!(agent["kind"], "subAgent");
    assert_eq!(agent["subAgent"]["role"], "inspect");
    transcript::restore_agents(
        &mut history,
        &json!({"ended":{"items":[{"toolCallId":"c","childSessionId":"other","status":"completed"},{"toolCallId":"c","childSessionId":"child","status":"lost"}]}}),
    );
    assert_eq!(history["turns"][0]["blocks"][0]["status"], "unknown");
}
