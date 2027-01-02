use super::{activity::subagent_stream_event, *};
use std::{collections::HashMap, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};
#[test]
fn codex_memory_references_match_live_and_history() {
    let item = json!({"type":"agentMessage","id":"a","text":"answer",
        "memoryCitation":{"entries":[
            {"path":"MEMORY.md","lineStart":3,"lineEnd":5,"note":"context"},
            {"path":"MEMORY.md","lineStart":3,"lineEnd":5,"note":"context"},
            {"path":"   ","lineStart":1,"lineEnd":2,"note":"blank path"},
            {"path":"MISSING.md","lineStart":1,"note":"no end"}
        ]}});
    let second = json!({"type":"agentMessage","id":"b","text":"more",
        "memoryCitation":{"entries":[
            {"path":"MEMORY.md","lineStart":3,"lineEnd":5,"note":"context"},
            {"path":"NOTES.md","lineStart":7,"lineEnd":9}
        ]}});
    let live = activity(&json!({"method":"item/completed","params":{"item":item}})).unwrap();
    let history = history::parse_codex_thread(&json!({"thread":{"turns":[{"items":[item, second]}]}}));
    assert_eq!(live["memoryReferences"], json!([{"location":"MEMORY.md:3-5","note":"context"}]));
    assert_eq!(
        history["turns"][0]["memoryReferences"],
        json!([
            {"location":"MEMORY.md:3-5","note":"context"},
            {"location":"NOTES.md:7-9","note":""}
        ])
    );
}
#[test]
fn replay_and_delta_types() {
    assert_eq!(
        delta(
            &json!({"method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"text":"private"}}}})
        ),
        None
    );
    assert_eq!(
        delta(&json!({"method":"item/agentMessage/delta","params":{"delta":"中文"}})),
        Some("中文")
    );
}
#[test]
fn native_ids_and_permissions() {
    let cwd = Path::new("demo");
    assert_eq!(
        session(true, cwd, &Some("x".into()), None)["method"],
        "session/load"
    );
    assert_eq!(session(false, cwd, &None, None)["params"]["sandbox"], "read-only");
    assert_eq!(
        session(false, cwd, &None, Some("on-request"))["params"]["sandbox"],
        "workspace-write"
    );
    assert_eq!(
        session(false, cwd, &None, Some("auto"))["params"]["approvalsReviewer"],
        "auto_review"
    );
    assert_eq!(
        session(false, cwd, &None, Some("full"))["params"]["sandbox"],
        "danger-full-access"
    );
    assert_eq!(
        deny(&json!({"id":7,"method":"session/request_permission"}))["result"]["outcome"]
            ["outcome"],
        "cancelled"
    );
    assert!(deny(&json!({"id":8,"method":"unknown"}))
        .get("error")
        .is_some());
}

use std::cell::RefCell;
use tokio::io::duplex;

#[test]
fn invalidating_one_session_preserves_other_agents_and_replays() {
    let cache = HistoryCache::default();
    for (agent, id) in [("codex", "s"), ("agy", "s"), ("codex", "other")] {
        cache.put_replay(agent, id, 1, json!([agent, id]));
    }
    cache.put_codex_search("query", vec![json!({"id":"s"})]);
    cache.invalidate_session("codex", "s");
    assert!(cache.get_replay("codex", "s", 1).is_none());
    assert!(cache.get_codex_search("query").is_none());
    for (agent, id) in [("agy", "s"), ("codex", "other")] {
        assert_eq!(cache.get_replay(agent, id, 1), Some(json!([agent, id])));
    }
}

#[tokio::test]
async fn unsupported_fork_positions_fail_before_launch() {
    for (agent, keep) in [("agy", 1), ("codex", 0), ("codex", 3)] {
        let result = history::fork_session(agent, Path::new("demo"), "s", keep, 2,
            None, Some("nonexistent-test-cli")).await;
        assert_eq!(result.unwrap_err(), "Invalid fork position");
    }
}

#[tokio::test]
async fn agy_disconnect_during_resume_never_submits_prompt() {
    let mut output = Vec::new();
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let mut native = Some("saved".to_owned());
    let input = br#"{"id":1,"result":{}}
"#;
    let error = exchange(
        "agy", Path::new("demo"), &mut native, ("继续", &Value::Null), rx, arx,
        |_| Ok(()), (&mut output, &input[..]),
    ).await.unwrap_err();
    assert!(error.contains("CLI_DISCONNECTED"), "{error}");
    let requests = String::from_utf8(output).unwrap();
    assert!(requests.contains("session/load"));
    assert!(!requests.contains("session/prompt"));
    assert_eq!(native.as_deref(), Some("saved"));
}

#[tokio::test]
async fn agy_resume_filters_history_and_refuses_permission() {
    let frames = [
        json!({"id":1,"result":{}}),
        json!({"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"旧答案"}}}}),
        json!({"id":2,"result":{"sessionId":"saved"}}),
        json!({"id":"perm","method":"session/request_permission"}),
        json!({"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"新答案"}}}}),
        json!({"id":3,"result":{"stopReason":"end_turn"}}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let events = RefCell::new(Vec::new());
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let mut native = Some("saved".to_string());
    exchange(
        "agy",
        Path::new("demo"),
        &mut native,
        ("继续", &Value::Null),
        rx,
        arx,
        |event| {
            events.borrow_mut().push(event);
            Ok(())
        },
        (&mut output, input.as_bytes()),
    )
    .await
    .unwrap();
    let requests: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0]["method"], "initialize");
    assert_eq!(requests[1]["method"], "session/load");
    assert_eq!(requests[1]["params"]["sessionId"], "saved");
    assert_eq!(requests[2]["method"], "session/prompt");
    assert_eq!(
        requests[2]["params"],
        json!({"sessionId":"saved","prompt":[{"type":"text","text":"继续"}]})
    );
    assert_eq!(
        requests[3],
        json!({"jsonrpc":"2.0","id":"perm","result":{"outcome":{"outcome":"cancelled"}}})
    );
    assert_eq!(
        events.into_inner(),
        [
            json!({"phase":"generating"}),
            json!({"activity":{"kind":"approval_denied","label":"Permission request denied","detail":"session/request_permission"}}),
            json!({"delta":"新答案"}),
        ]
    );
}

#[tokio::test]
async fn codex_stop_waits_for_started() {
    let (client, server) = duplex(4096);
    let (reader, writer) = tokio::io::split(client);
    let (incoming, mut outgoing) = tokio::io::split(server);
    let mut lines = BufReader::new(incoming).lines();
    let (tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let mut native = None;
    let choice = json!({"model":"demo-model","effort":"low"});
    let task = exchange(
        "codex",
        Path::new("demo"),
        &mut native,
        ("hello", &choice),
        rx,
        arx,
        |_| Ok(()),
        (writer, reader),
    );
    tokio::pin!(task);
    // 每步先让协议循环消费全部就绪输入，直到等待下一帧。无需休眠或依赖调度速度。
    macro_rules! drain {
        () => {
            tokio::select! {
                biased;
                result = &mut task => panic!("协议提前结束 {result:?}"),
                _ = std::future::ready(()) => {}
            }
        };
    }
    macro_rules! request {
        () => {{
            let line = tokio::select! {
                biased;
                line = lines.next_line() => line.unwrap().expect("管道提前关闭"),
                _ = std::future::ready(()) => panic!("缺少请求"),
            };
            serde_json::from_str::<Value>(&line).unwrap()
        }};
    }
    write(&mut outgoing, json!({"id":1,"result":{}}))
        .await
        .unwrap();
    write(
        &mut outgoing,
        json!({"id":2,"result":{"thread":{"id":"thread-A"},"sandbox":{"type":"readOnly"},"approvalPolicy":"on-request","approvalsReviewer":"user"}}),
    )
    .await
    .unwrap();
    write(
        &mut outgoing,
        json!({"id":3,"result":{"turn":{"id":"early"}}}),
    )
    .await
    .unwrap();
    drain!();
    assert_eq!(request!()["method"], "initialize");
    assert_eq!(request!()["method"], "initialized");
    assert_eq!(request!()["method"], "thread/start");
    let turn = request!();
    assert_eq!(turn["method"], "turn/start");
    assert_eq!(turn["params"]["sandboxPolicy"]["type"], "readOnly");
    assert_eq!(turn["params"]["model"], "demo-model");
    assert_eq!(turn["params"]["effort"], "low");
    tx.send(()).unwrap();
    drain!();
    tokio::select! {
        biased;
        line = lines.next_line() => panic!("过早中断 {line:?}"),
        _ = std::future::ready(()) => {}
    }
    write(
        &mut outgoing,
        json!({"method":"turn/started","params":{"turn":{"id":"turn-B"}}}),
    )
    .await
    .unwrap();
    drain!();
    assert_eq!(
        request!(),
        json!({"jsonrpc":"2.0","id":4,"method":"turn/interrupt","params":{"threadId":"thread-A","turnId":"turn-B"}})
    );
    write(&mut outgoing, json!({"id":4,"result":{}}))
        .await
        .unwrap();
    write(
        &mut outgoing,
        json!({"method":"turn/completed","params":{"turn":{"id":"turn-B","status":"interrupted"}}}),
    )
    .await
    .unwrap();
    outgoing.shutdown().await.unwrap();
    assert_eq!(task.await.unwrap(), RunOutcome::Stopped);
    assert_eq!(lines.next_line().await.unwrap(), None);
}

#[tokio::test]
async fn broken_stream_never_reports_success() {
    for (input, expected) in [
        (
            "",
            "[CREEL_ERR:CLI_DISCONNECTED:codex] codex disconnected. Check your CLI version and sign-in status.",
        ),
        ("bad json", "CLI returned invalid JSON"),
        (r#"{"id":2,"result":{}}"#, "Missing native session ID"),
        (
            r#"{"id":2,"error":{"message":"resume failed"}}"#,
            "resume failed",
        ),
    ] {
        let (_tx, rx) = oneshot::channel();
        let (_atx, arx) = mpsc::channel(4);
        let mut native = Some("original".to_string());
        let error = exchange(
            "codex",
            Path::new("demo"),
            &mut native,
            ("hello", &Value::Null),
            rx,
            arx,
            |event| panic!("意外事件 {event}"),
            (Vec::new(), input.as_bytes()),
        )
        .await
        .unwrap_err();
        assert_eq!(error, expected, "输入 {input:?}");
        assert_eq!(native.as_deref(), Some("original"));
    }
}

#[test]
fn codex_refuses_commands_and_file_changes() {
    for method in [
        "item/commandExecution/requestApproval",
        "item/fileChange/requestApproval",
    ] {
        assert_eq!(
            deny(&json!({"id":42,"method":method})),
            json!({"id":42,"result":{"decision":"decline"}})
        );
    }
}

#[tokio::test]
async fn agy_applies_model_before_effort_and_requires_confirmation() {
    for confirmed in [true, false] {
        let effort = if confirmed { "low" } else { "high" };
        let frames = [
            json!({"id":1,"result":{}}),
            json!({"id":2,"result":{"sessionId":"demo"}}),
            json!({"id":5,"result":{"configOptions":[{"id":"model","currentValue":"next"}]}}),
            json!({"id":6,"result":{"configOptions":[{"id":"thought_level","currentValue":effort}]}}),
            json!({"id":3,"result":{"stopReason":"end_turn"}}),
        ];
        let input = frames
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let mut output = Vec::new();
        let (_tx, rx) = oneshot::channel();
        let (_atx, arx) = mpsc::channel(4);
        let result = exchange(
            "agy",
            Path::new("demo"),
            &mut None,
            ("q", &json!({"model":"next","effort":"low"})),
            rx,
            arx,
            |_| Ok(()),
            (&mut output, input.as_bytes()),
        )
        .await;
        let calls: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(
            calls[2]["params"],
            json!({"configId":"model","sessionId":"demo","value":"next"})
        );
        assert_eq!(
            calls[3]["params"],
            json!({"configId":"thought_level","sessionId":"demo","value":"low"})
        );
        if confirmed {
            result.unwrap();
            assert_eq!(calls[4]["method"], "session/prompt");
        } else {
            assert!(result.unwrap_err().contains("did not confirm"));
            assert_eq!(calls.len(), 4);
        }
    }
}

#[test]
fn command_details_are_separate_from_text() {
    let event = json!({"method":"item/completed","params":{"item":{"type":"commandExecution","command":"echo hello","aggregatedOutput":"hello","status":"completed"}}});
    assert!(delta(&event).is_none());
    assert_eq!(activity(&event).unwrap()["activity"]["detail"], "hello");
    assert_eq!(
        activity(&json!({"method":"item/started","params":{"item":{"type":"agentMessage"}}})),
        Some(json!({"boundary":true}))
    );
}
#[test]
fn progress_is_separate_from_the_answer() {
    for e in [
        json!({"method":"item/started","params":{"item":{"type":"reasoning"}}}),
        json!({"method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"text":"private"}}}}),
    ] {
        assert_eq!(activity(&e), Some(json!({"phase":"thinking"})));
        assert!(delta(&e).is_none());
    }
    assert_eq!(
        activity(&json!({"method":"item/started","params":{"item":{"id":"r1","type":"reasoning"}}})),
        Some(json!({"activity":{"id":"r1","kind":"reasoning","status":"in_progress"}}))
    );
    assert_eq!(
        activity(&json!({"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r1","summaryIndex":0,"delta":"先检查"}})),
        Some(json!({"activity":{"id":"r1","kind":"reasoning","status":"in_progress","append":"先检查"}}))
    );
    assert_eq!(
        activity(&json!({"method":"item/reasoning/summaryPartAdded","params":{"itemId":"r1","summaryIndex":1}})),
        Some(json!({"activity":{"id":"r1","kind":"reasoning","status":"in_progress","append":"\n\n"}}))
    );
    assert_eq!(
        activity(&json!({"method":"item/reasoning/textDelta","params":{"itemId":"r1","contentIndex":0,"delta":"raw"}})),
        Some(json!({"phase":"thinking"}))
    );
    assert_eq!(
        activity(&json!({"method":"item/completed","params":{"item":{"id":"r1","type":"reasoning","summary":["摘要一","摘要二"],"content":["原始正文"]}}})),
        Some(json!({"activity":{"id":"r1","kind":"reasoning","status":"completed","detail":"摘要一\n\n摘要二"}}))
    );
    assert_eq!(
        activity(&json!({"method":"item/completed","params":{"item":{"id":"r2","type":"reasoning","summary":[],"content":["兜底正文"]}}})),
        Some(json!({"activity":{"id":"r2","kind":"reasoning","status":"completed","detail":"兜底正文"}}))
    );
    assert_eq!(
        activity(
            &json!({"method":"item/commandExecution/outputDelta","params":{"itemId":"a","delta":"ok"}})
        ),
        Some(json!({"activity":{"id":"a","append":"ok"}}))
    );
}

#[test]
fn history_list_normalization() {
    assert_eq!(
        history::parse_iso_ms("2026-12-22T03:05:21Z"),
        Some(1_797_908_721_000)
    );
    assert_eq!(
        history::parse_iso_ms("2026-12-22T03:05:21.45Z"),
        Some(1_797_908_721_450)
    );
    assert_eq!(history::parse_iso_ms("invalid"), None);

    let codex = history::parse_codex_list(&json!({
        "data": [
            {
                "id": "t1",
                "cwd": "D:\\demo",
                "name": "命名会话",
                "preview": "第一行\n第二行",
                "recencyAt": 1700000002,
                "updatedAt": 1700000001,
                "model": "gpt-6",
                "reasoningEffort": "medium",
                "originator": "Codex Desktop"
            },
            {
                "id": "t2",
                "cwd": "D:\\demo",
                "name": null,
                "preview": "回退标题\n第二行",
                "updatedAt": 1700000000
            }
        ]
    }));
    assert_eq!(codex.len(), 2);
    assert_eq!(codex[0]["title"], "命名会话");
    assert_eq!(codex[0]["updatedAt"], 1_700_000_002_000i64);
    assert_eq!(codex[1]["title"], "回退标题");
    assert_eq!(codex[1]["updatedAt"], 1_700_000_000_000i64);

    let agy = history::parse_agy_list(&json!({
        "sessions": [
            {
                "sessionId": "s1",
                "cwd": "D:\\demo",
                "title": "Agy 对话",
                "updatedAt": "2026-12-22T03:05:21Z"
            }
        ]
    }));
    assert_eq!(agy.len(), 1);
    assert_eq!(agy[0]["agent"], "agy");
    assert_eq!(agy[0]["nativeId"], "s1");
    assert_eq!(agy[0]["updatedAt"], 1_797_908_721_000i64);
}

#[test]
fn history_load_codex_and_agy_replay() {
    let codex = history::parse_codex_thread(&json!({
        "thread": {
            "model": "gpt-6",
            "reasoningEffort": "high",
            "turns": [
                {
                    "status": "interrupted",
                    "startedAt": 100,
                    "completedAt": 105,
                    "items": [
                        {"type": "userMessage", "content": [{"text": "问题一"}]},
                        {"type": "reasoning", "id": "r1", "summary": ["内部思考"]},
                        {"type": "commandExecution", "id": "c1", "command": "echo hi", "aggregatedOutput": "hi", "status": "completed"},
                        {"type": "agentMessage", "text": "部分答复"}
                    ]
                }
            ]
        }
    }));
    assert_eq!(codex["model"], "gpt-6");
    assert_eq!(codex["turns"][0]["question"], "问题一");
    assert_eq!(codex["turns"][0]["outcome"], "stopped");
    assert_eq!(codex["turns"][0]["reply"], "部分答复");
    assert_eq!(codex["turns"][0]["blocks"].as_array().unwrap().len(), 3);
    assert_eq!(codex["turns"][0]["blocks"][0]["kind"], "reasoning");
    assert_eq!(codex["turns"][0]["blocks"][0]["detail"], "内部思考");

    let mut replay = history::AgyReplay::new();
    for u in [
        json!({"sessionUpdate":"user_message_chunk","content":{"text":"第一问"}}),
        json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"读文件","status":"completed","rawOutput":"ok"}),
        json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"思考A"}}),
        json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"思考B"}}),
        json!({"sessionUpdate":"agent_message_chunk","content":{"text":"你好"}}),
        json!({"sessionUpdate":"agent_message_chunk","content":{"text":"世界"}}),
        json!({"sessionUpdate":"user_message_chunk","content":{"text":"第二问"}}),
        json!({"sessionUpdate":"agent_message_chunk","content":{"text":"收到"}}),
    ] {
        replay.push(&u);
    }
    let agy = replay.finish(&json!({
        "configOptions": [
            {"id": "model", "currentValue": "gemini-4-neon"},
            {"id": "thought_level", "currentValue": "medium"}
        ]
    }));
    assert_eq!(agy["model"], "gemini-4-neon");
    assert_eq!(agy["turns"][0]["blocks"][1]["kind"], "reasoning");
    assert_eq!(agy["turns"][0]["blocks"][1]["status"], "completed");
    assert_eq!(agy["turns"][0]["blocks"][1]["detail"], "思考A思考B");
    assert_eq!(agy["effort"], "medium");
    assert_eq!(agy["turns"].as_array().unwrap().len(), 2);
    assert_eq!(agy["turns"][0]["question"], "第一问");
    assert_eq!(agy["turns"][0]["reply"], "你好世界");
    assert_eq!(agy["turns"][0]["blocks"][0]["label"], "读文件");
    assert_eq!(agy["turns"][1]["question"], "第二问");
    assert_eq!(agy["turns"][1]["reply"], "收到");
}

#[test]
fn history_turn_timestamps_codex_fallback_and_agy_transcript() {
    let codex = history::parse_codex_thread(&json!({
        "thread": {
            "turns": [
                {
                    "status": "completed",
                    "startedAt": null,
                    "completedAt": null,
                    "items": [
                        {"type": "userMessage", "content": [{"text": "q1"}], "startedAtMs": 1_700_000_001_000i64, "completedAtMs": 1_700_000_001_100i64},
                        {"type": "agentMessage", "text": "a1", "startedAtMs": 1_700_000_002_000i64, "completedAtMs": 1_700_000_005_500i64}
                    ]
                },
                {
                    "status": "completed",
                    "startedAt": 1_700_000_010i64,
                    "durationMs": 4_200i64,
                    "items": [
                        {"type": "userMessage", "content": [{"text": "q2"}]},
                        {"type": "agentMessage", "text": "a2"}
                    ]
                },
                {
                    "status": "completed",
                    "completedAt": 1_700_000_020i64,
                    "durationMs": 3_500i64,
                    "items": [
                        {"type": "userMessage", "content": [{"text": "q3"}]},
                        {"type": "agentMessage", "text": "a3"}
                    ]
                },
                {
                    "status": "completed",
                    "startedAt": 1_700_000_050i64,
                    "completedAt": 1_700_000_040i64,
                    "items": [
                        {"type": "userMessage", "content": [{"text": "q4"}]},
                        {"type": "agentMessage", "text": "a4"}
                    ]
                }
            ]
        }
    }));
    assert_eq!(codex["turns"][0]["started"], 1_700_000_001_000i64);
    assert_eq!(codex["turns"][0]["ended"], 1_700_000_005_500i64);
    assert_eq!(codex["turns"][1]["started"], 1_700_000_010_000i64);
    assert_eq!(codex["turns"][1]["ended"], 1_700_000_014_200i64);
    assert_eq!(codex["turns"][2]["started"], 1_700_000_016_500i64);
    assert_eq!(codex["turns"][2]["ended"], 1_700_000_020_000i64);
    assert_eq!(codex["turns"][3]["started"], 1_700_000_050_000i64);
    assert_eq!(codex["turns"][3]["ended"], 1_700_000_050_000i64);

    assert!(history::is_safe_session_id("2b24751a-45f7-4126-b460-cb1b05730eb2"));
    assert!(!history::is_safe_session_id(""));
    assert!(!history::is_safe_session_id("../secret"));
    assert!(!history::is_safe_session_id("a/b"));
    assert!(!history::is_safe_session_id(r"a\b"));

    let transcript = [
        r#"{"step_index":0,"source":"SYSTEM","type":"INIT","created_at":"2026-11-25T02:50:00Z"}"#,
        "not json",
        r#"{"step_index":1,"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-11-25T02:50:38Z"}"#,
        r#"{"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-11-25T02:54:32Z"}"#,
        r#"{"step_index":3,"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-11-25T03:00:00Z"}"#,
        r#"{"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-11-25T03:00:15Z"}"#,
    ]
    .join("\n");
    let times = history::parse_agy_transcript_times(&transcript);
    assert_eq!(times.len(), 2);
    assert_eq!(times[0], (Some(1_795_575_038_000), Some(1_795_575_272_000)));
    assert_eq!(times[1], (Some(1_795_575_600_000), Some(1_795_575_615_000)));

    // 验证 BufReader 文件流式读取遇到非法 UTF-8 行时不会截断后续轮次。
    let tmp_path = std::env::temp_dir().join(format!(
        "creel_transcript_test_{}.jsonl",
        std::process::id()
    ));
    let mut bytes = Vec::new();
    bytes.extend_from_slice(
        br#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-11-25T02:50:38Z","content":"hi"}"#,
    );
    bytes.extend_from_slice(b"\n");
    bytes.extend_from_slice(&[0xff, 0xfe, b'{', b'\n']);
    bytes.extend_from_slice(
        br#"{"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-11-25T02:54:32Z","content":"done"}"#,
    );
    bytes.extend_from_slice(b"\n");
    bytes.extend_from_slice(
        br#"{"step_index":3,"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-11-25T03:00:00Z"}"#,
    );
    bytes.extend_from_slice(b"\n");
    bytes.extend_from_slice(
        br#"{"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-11-25T03:00:15Z"}"#,
    );
    std::fs::write(&tmp_path, &bytes).unwrap();
    let file_times = history::read_agy_transcript_times(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(file_times.unwrap(), times);

    let mut matched = json!({
        "turns": [
            {"question": "q1", "reply": "a1"},
            {"question": "q2", "reply": "a2"}
        ]
    });
    history::apply_agy_transcript_times(&mut matched, &times);
    assert_eq!(matched["turns"][0]["started"], 1_795_575_038_000i64);
    assert_eq!(matched["turns"][0]["ended"], 1_795_575_272_000i64);
    assert_eq!(matched["turns"][1]["started"], 1_795_575_600_000i64);
    assert_eq!(matched["turns"][1]["ended"], 1_795_575_615_000i64);

    let mut mismatched = json!({
        "turns": [{"question": "only one", "reply": "a1"}]
    });
    history::apply_agy_transcript_times(&mut mismatched, &times);
    assert!(mismatched["turns"][0].get("started").is_none());
    assert!(mismatched["turns"][0].get("ended").is_none());
}

#[tokio::test]
async fn codex_active_writer_error_is_localized() {
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let mut native = Some("locked".to_string());
    let err = exchange(
        "codex",
        Path::new("demo"),
        &mut native,
        ("hello", &Value::Null),
        rx,
        arx,
        |_| Ok(()),
        (
            Vec::new(),
            r#"{"id":2,"error":{"code":-32600,"message":"thread locked already has an active writer"}}"#.as_bytes(),
        ),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("[CREEL_ERR:SESSION_IN_USE]"), "实际错误: {err}");
}

#[test]
fn history_search_codex_and_agy_cache() {
    let codex = history::parse_codex_search(&json!({
        "data": [
            {
                "thread": {
                    "id": "t9",
                    "cwd": "D:\\creel",
                    "name": "顶栏改造",
                    "updatedAt": 1700000100
                },
                "snippet": "把  顶栏\n改成紧凑统一"
            }
        ]
    }));
    assert_eq!(codex.len(), 1);
    assert_eq!(codex[0]["nativeId"], "t9");
    assert_eq!(codex[0]["snippet"], "把 顶栏 改成紧凑统一");

    assert_eq!(
        history::snippet_around("前面很多中文字符然后出现关键词Rust搜索后面也有很多文字", "rust", 4),
        Some("…现关键词Rust搜索后面…".to_owned())
    );

    let mut cache = std::collections::HashMap::new();
    cache.insert("a1".to_owned(), "第一轮讨论了自绘顶栏和滚动条样式".to_owned());
    let hits = history::search_agy_cache(
        &[json!({"agent":"agy","nativeId":"a1","cwd":"D:\\creel","title":"界面调整","updatedAt":2000})],
        &cache,
        "顶栏",
    );
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["snippet"].as_str().unwrap().contains("顶栏"));
}

#[test]
fn agy_dual_directory_spawn_and_merge() {
    assert_eq!(spawn_args(true, None, false), vec!["acp"]);
    assert_eq!(
        spawn_args(true, Some(AGY_APP_DIR), false),
        vec!["acp", "--app-data-dir", "antigravity"]
    );
    assert_eq!(
        spawn_args(true, Some(AGY_CLI_DIR), true),
        vec![
            "acp",
            "--app-data-dir",
            "antigravity-cli",
            "--dangerously-skip-permissions"
        ]
    );
    assert_eq!(
        spawn_args(false, Some(AGY_APP_DIR), true),
        vec!["app-server", "--stdio"]
    );
    assert!(!approval::agy_skip_permissions(None));
    assert!(!approval::agy_skip_permissions(Some("ask")));
    assert!(approval::agy_skip_permissions(Some("turbo")));

    let cli = history::parse_agy_list_with_source(
        &json!({
            "sessions": [
                {"sessionId": "shared", "cwd": "D:\\creel", "title": "旧版", "updatedAt": "2026-12-20T00:00:00Z"},
                {"sessionId": "cli-only", "cwd": "D:\\creel", "title": "CLI 会话", "updatedAt": "2026-12-21T00:00:00Z"}
            ]
        }),
        AGY_CLI_DIR,
    );
    let app = history::parse_agy_list_with_source(
        &json!({
            "sessions": [
                {"sessionId": "shared", "cwd": "d:\\creel", "title": "新版", "updatedAt": "2026-12-22T01:00:00Z"},
                {"sessionId": "app-only", "cwd": "d:\\creel", "title": "App 会话", "updatedAt": "2026-12-22T02:00:00Z"}
            ]
        }),
        AGY_APP_DIR,
    );
    let merged = history::merge_agy_lists([cli, app]);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0]["nativeId"], "app-only");
    assert_eq!(merged[0]["appDataDir"], AGY_APP_DIR);
    assert_eq!(merged[1]["nativeId"], "shared");
    assert_eq!(merged[1]["title"], "新版");
    assert_eq!(merged[1]["appDataDir"], AGY_APP_DIR);
    assert_eq!(merged[2]["nativeId"], "cli-only");
    assert_eq!(merged[2]["appDataDir"], AGY_CLI_DIR);
}

#[test]
fn approval_parsing_and_whitelist() {
    let agy_req = json!({
        "id": "p1",
        "method": "session/request_permission",
        "params": {
            "toolCall": {
                "title": "运行 git status",
                "kind": "execute",
                "rawInput": {"CommandLine": "git status"}
            },
            "options": [
                {"optionId": "allow_once_id", "name": "Allow once", "kind": "allow_once"},
                {"optionId": "reject_once_id", "name": "Reject", "kind": "reject_once"}
            ]
        }
    });
    let (ui, entry) = approval::parse_request(&agy_req, "a1").unwrap();
    assert_eq!(ui["id"], "a1");
    assert_eq!(ui["title"], "运行 git status");
    assert_eq!(ui["detail"], "git status");
    assert!(entry.build_reply("forged").is_none());
    let (reply, outcome, selected_kind, label) = entry.build_reply("allow_once_id").unwrap();
    assert_eq!(outcome, "allowed");
    assert_eq!(selected_kind, "allow_once");
    assert_eq!(label, "Allow once");
    assert_eq!(
        reply,
        json!({"id":"p1","result":{"outcome":{"outcome":"selected","optionId":"allow_once_id"}}})
    );

    let codex_req = json!({
        "id": 99,
        "method": "item/commandExecution/requestApproval",
        "params": {"command": "git diff --stat", "cwd": "D:\\creel"}
    });
    let (ui, entry) = approval::parse_request(&codex_req, "a2").unwrap();
    assert_eq!(ui["detail"], "git diff --stat");
    assert_eq!(ui["titleKey"], "command");
    let (reply, outcome, selected_kind, _) = entry.build_reply("decline").unwrap();
    assert_eq!(outcome, "denied");
    assert_eq!(selected_kind, "reject_once");
    assert_eq!(reply, json!({"id":99,"result":{"decision":"decline"}}));
    assert!(approval::parse_request(&json!({"id": 1, "method": "unknown"}), "a3").is_none());
}

#[tokio::test]
async fn interactive_approvals_are_non_blocking_and_resolve_out_of_order() {
    let (client, server) = duplex(8192);
    let (reader, writer) = tokio::io::split(client);
    let (incoming, mut outgoing) = tokio::io::split(server);
    let mut lines = BufReader::new(incoming).lines();
    let (_tx, rx) = oneshot::channel();
    let (atx, arx) = mpsc::channel(8);
    let events = RefCell::new(Vec::new());
    let mut native = None;
    let choice = json!({"mode": "on-request"});
    let task = exchange(
        "codex",
        Path::new("demo"),
        &mut native,
        ("check", &choice),
        rx,
        arx,
        |event| {
            events.borrow_mut().push(event);
            Ok(())
        },
        (writer, reader),
    );
    tokio::pin!(task);
    macro_rules! drain {
        () => {
            tokio::select! {
                biased;
                result = &mut task => panic!("协议提前结束 {result:?}"),
                _ = std::future::ready(()) => {}
            }
        };
    }
    macro_rules! read_req {
        () => {{
            let line = tokio::select! {
                biased;
                line = lines.next_line() => line.unwrap().expect("管道提前关闭"),
                _ = std::future::ready(()) => panic!("缺少请求"),
            };
            serde_json::from_str::<Value>(&line).unwrap()
        }};
    }
    write(&mut outgoing, json!({"id":1,"result":{}})).await.unwrap();
    write(&mut outgoing, json!({"id":2,"result":{"thread":{"id":"t1"},"sandbox":{"type":"workspaceWrite"},"approvalPolicy":"on-request","approvalsReviewer":"user"}})).await.unwrap();
    drain!();
    assert_eq!(read_req!()["method"], "initialize");
    assert_eq!(read_req!()["method"], "initialized");
    let start = read_req!();
    assert_eq!(start["params"]["sandbox"], "workspace-write");
    assert_eq!(read_req!()["method"], "turn/start");

    write(&mut outgoing, json!({"method":"turn/started","params":{"turn":{"id":"u1"}}})).await.unwrap();
    write(&mut outgoing, json!({"id":10,"method":"item/commandExecution/requestApproval","params":{"command":"cmd1"}})).await.unwrap();
    write(&mut outgoing, json!({"id":11,"method":"item/commandExecution/requestApproval","params":{"command":"cmd2"}})).await.unwrap();
    drain!();

    // 乱序回复：先拒绝第二个，再接受第一个；同时伪造 option_id 必须被忽略。
    atx.send(("a2".into(), "forged".into())).await.unwrap();
    atx.send(("a2".into(), "decline".into())).await.unwrap();
    atx.send(("a1".into(), "accept".into())).await.unwrap();
    drain!();
    assert_eq!(read_req!(), json!({"jsonrpc":"2.0","id":11,"result":{"decision":"decline"}}));
    assert_eq!(read_req!(), json!({"jsonrpc":"2.0","id":10,"result":{"decision":"accept"}}));

    write(&mut outgoing, json!({"method":"turn/completed","params":{"turn":{"id":"u1","status":"completed"}}})).await.unwrap();
    outgoing.shutdown().await.unwrap();
    task.await.unwrap();

    let evs = events.borrow().clone();
    assert!(evs.iter().any(|e| e["approval"]["id"] == "a1"));
    assert!(evs.iter().any(|e| e["approval"]["id"] == "a2"));
    assert!(evs.iter().any(|e| e["approvalResolved"]["id"] == "a2" && e["approvalResolved"]["outcome"] == "denied"));
    assert!(evs.iter().any(|e| e["approvalResolved"]["id"] == "a1" && e["approvalResolved"]["outcome"] == "allowed"));
}

#[tokio::test]
async fn agy_query_catalog_probes_all_model_levels_in_one_session() {
    let frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{
            "sessionId":"s1",
            "configOptions":[
                {"id":"model","currentValue":"m1","options":[{"value":"m1","name":"Model 1"},{"value":"m2","name":"Model 2"}]},
                {"id":"thought_level","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}
            ]
        }}),
        json!({"id":10,"result":{
            "configOptions":[
                {"id":"model","currentValue":"m2","options":[{"value":"m1","name":"Model 1"},{"value":"m2","name":"Model 2"}]},
                {"id":"thought_level","currentValue":"medium","options":[{"value":"low"},{"value":"medium"}]}
            ]
        }}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let result = models::query_catalog(
        "agy",
        Path::new("demo"),
        Some("m2".into()),
        (&mut output, input.as_bytes()),
    )
    .await
    .unwrap();
    let requests: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0]["method"], "initialize");
    assert_eq!(requests[1]["method"], "session/new");
    assert_eq!(requests[2]["method"], "session/set_config_option");
    assert_eq!(requests[2]["params"]["value"], "m2");
    assert_eq!(result["model"], "m2");
    assert_eq!(result["effort"], "medium");
    assert!(models::is_agy_fully_probed(&result));
    assert_eq!(result["models"][0]["levels"], json!([{"value":"low"},{"value":"high"}]));
    assert_eq!(result["models"][1]["levels"], json!([{"value":"low"},{"value":"medium"}]));
}

#[tokio::test]
async fn model_cache_persists_disk_marks_stale_and_switches_locally() {
    let dir = tempfile::tempdir().unwrap();
    let cache = models::ModelCache::with_dir(dir.path().to_path_buf());
    let sample = json!({
        "models": [
            {"value": "m1", "name": "M1", "levels": [{"value": "high"}], "effort": "high"},
            {"value": "m2", "name": "M2", "levels": [{"value": "low"}, {"value": "medium"}], "effort": "medium"}
        ],
        "model": "m1",
        "levels": [{"value": "high"}],
        "effort": "high"
    });
    cache.store("agy", "proj-a", &sample, 1000);
    // 等待异步落盘完成。
    tokio::time::sleep(Duration::from_millis(80)).await;

    let reloaded = models::ModelCache::with_dir(dir.path().to_path_buf());
    let hit = reloaded
        .get("agy", Path::new("proj-a"), "proj-a", Some("m2".into()), false, None)
        .await
        .unwrap();
    assert_eq!(hit["stale"], true);
    assert_eq!(hit["model"], "m2");
    assert_eq!(hit["effort"], "medium");
    assert_eq!(hit["levels"], json!([{"value":"low"},{"value":"medium"}]));

    // 跨项目复用兜底快照同样返回 stale: true。
    let fallback = reloaded
        .get("agy", Path::new("proj-b"), "proj-b", None, false, None)
        .await
        .unwrap();
    assert_eq!(fallback["stale"], true);
    assert_eq!(fallback["model"], "m1");
}

#[tokio::test]
async fn history_cache_persists_lists_and_incremental_agy_texts() {
    let dir = tempfile::tempdir().unwrap();
    let cache = history_cache::HistoryCache::with_dir(dir.path().to_path_buf());
    let summaries = vec![
        json!({"nativeId": "a1", "cwd": "demo", "updatedAt": 100}),
        json!({"nativeId": "a2", "cwd": "demo", "updatedAt": 200}),
    ];
    cache.store_list("agy", summaries.clone());

    let mut fetched = HashMap::new();
    fetched.insert("a1".to_owned(), "hello one".to_owned());
    let mut updated_map = HashMap::new();
    updated_map.insert("a1".to_owned(), 100);
    let valid_ids: std::collections::HashSet<String> =
        ["a1", "a2"].into_iter().map(str::to_owned).collect();
    cache.store_agy_texts(fetched, &updated_map, &valid_ids);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let reloaded = history_cache::HistoryCache::with_dir(dir.path().to_path_buf());
    assert_eq!(reloaded.cached_list("agy").unwrap().len(), 2);
    assert_eq!(reloaded.agy_text_map().get("a1").map(String::as_str), Some("hello one"));

    // a1 未变动跳过，a2 缺失以及 a1 时间戳变化会触发重新索引。
    let stale = reloaded.stale_agy_sessions(&summaries, |_| None);
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].0, "a2");

    let changed = vec![json!({"nativeId": "a1", "cwd": "demo", "updatedAt": 150})];
    let stale_after = reloaded.stale_agy_sessions(&changed, |_| None);
    assert_eq!(stale_after.len(), 1);
    assert_eq!(stale_after[0].0, "a1");
}

#[test]
fn history_cache_replay_lru_caps_at_ten_and_checks_updated_at() {
    let cache = history_cache::HistoryCache::default();
    for i in 0..12 {
        cache.put_replay("agy", &format!("s{i}"), i, json!({"turns": [i]}));
    }
    assert_eq!(cache.replay_len(), history_cache::MAX_REPLAY_CACHE);
    // 最早的 s0、s1 已被淘汰。
    assert!(cache.get_replay("agy", "s0", 0).is_none());
    assert!(cache.get_replay("agy", "s1", 1).is_none());
    // 命中 s2 后将其移到队尾，再写入 s12 时应淘汰 s3 而非 s2。
    assert_eq!(cache.get_replay("agy", "s2", 2).unwrap()["turns"][0], 2);
    cache.put_replay("agy", "s12", 12, json!({"turns": [12]}));
    assert!(cache.get_replay("agy", "s3", 3).is_none());
    assert!(cache.get_replay("agy", "s2", 2).is_some());
    // updated_at 变化视为过期并自动剔除。
    assert!(cache.get_replay("agy", "s2", 999).is_none());
    assert!(cache.get_replay("agy", "s2", 2).is_none());
    // codex 搜索缓存大小写不敏感。
    cache.put_codex_search("Hello", vec![json!({"id": "c1"})]);
    assert_eq!(cache.get_codex_search("hello").unwrap().len(), 1);
}

#[test]
fn codex_and_agy_commands_parse_and_build_user_input() {
    let agy_msg = json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": [
                    {"name": "compact", "description": "Compact"},
                    {"name": "api-review", "description": "API review"},
                    {"name": "   ", "description": "ignored"}
                ]
            }
        }
    });
    let agy_cmds = models::extract_agy_commands(&agy_msg).unwrap();
    assert_eq!(agy_cmds.len(), 2);
    assert_eq!(agy_cmds[0]["name"], "compact");
    assert_eq!(agy_cmds[1]["name"], "api-review");

    let codex_res = json!({
        "data": [{
            "cwd": "D:\\repo",
            "skills": [
                {
                    "name": "api-review",
                    "description": "long desc",
                    "interface": { "displayName": "API 设计审查", "shortDescription": "short" },
                    "path": "D:\\skills\\api-review\\SKILL.md",
                    "scope": "user",
                    "enabled": true
                },
                {
                    "name": "disabled-skill",
                    "description": "nope",
                    "path": "D:\\skills\\disabled\\SKILL.md",
                    "scope": "user",
                    "enabled": false
                }
            ]
        }]
    });
    let codex_cmds = models::extract_codex_skills(&codex_res);
    assert_eq!(codex_cmds.len(), 1);
    assert_eq!(codex_cmds[0]["displayName"], "API 设计审查");
    assert_eq!(codex_cmds[0]["description"], "short");
    assert_eq!(codex_cmds[0]["path"], "D:\\skills\\api-review\\SKILL.md");
    assert_eq!(codex_cmds[0]["kind"], "skill");
    assert_eq!(codex_cmds[0]["source"], "protocol");

    // 纯解析函数不受白名单约束，只有显式校验函数控制允许的外部路径类型。
    assert!(models::is_markdown_skill_path("D:\\skills\\api-review\\SKILL.md"));
    assert!(models::is_markdown_skill_path("D:\\skills\\api-review\\skill.MD"));
    assert!(!models::is_markdown_skill_path("D:\\skills\\api-review\\config.json"));
    assert!(!models::is_markdown_skill_path("relative\\SKILL.md"));

    // Codex 发送携带原生 SkillUserInput；Agy 仅发纯文本。
    let choice = json!({
        "skills": [{"name": "api-review", "path": "D:\\skills\\api-review\\SKILL.md"}]
    });
    let codex_input = build_user_input(false, "/api-review 帮我看看", &choice);
    assert_eq!(codex_input[0]["type"], "skill");
    assert_eq!(codex_input[0]["name"], "api-review");
    assert_eq!(codex_input[0]["path"], "D:\\skills\\api-review\\SKILL.md");
    assert_eq!(codex_input[1]["type"], "text");

    let agy_input = build_user_input(true, "/api-review 帮我看看", &choice);
    assert_eq!(agy_input.as_array().unwrap().len(), 1);
    assert_eq!(agy_input[0]["type"], "text");

    // thread/read 回放包含 skill 元素时不丢失、也不与文本前导 /name 重复。
    let replayed = history::text_from_content(&codex_input);
    assert_eq!(replayed, "/api-review 帮我看看");

    let skill_only_prefix = json!([
        {"type": "skill", "name": "api-review", "path": "D:\\skills\\api-review\\SKILL.md"},
        {"type": "text", "text": "帮我看看"}
    ]);
    assert_eq!(history::text_from_content(&skill_only_prefix), "/api-review 帮我看看");

    // 多 Skill 与句中 Skill 同样不重复。
    let multi_and_mid = json!([
        {"type": "skill", "name": "api-review", "path": "D:\\skills\\api-review\\SKILL.md"},
        {"type": "skill", "name": "plan-review", "path": "D:\\skills\\plan-review\\SKILL.md"},
        {"type": "text", "text": "请用 /api-review 和 /plan-review 一起看看"}
    ]);
    assert_eq!(
        history::text_from_content(&multi_and_mid),
        "请用 /api-review 和 /plan-review 一起看看"
    );
}

#[tokio::test]
async fn model_cache_filters_skills_by_whitelist_and_strips_on_fallback() {
    let cache = models::ModelCache::default();
    let catalog = json!({
        "models": [{"value": "m1", "levels": [{"value": "low"}]}],
        "model": "m1",
        "levels": [{"value": "low"}],
        "effort": "low",
        "commands": [{"name": "repo-only", "description": "only in proj-a", "scope": "repo", "path": "D:\\a\\SKILL.md"}]
    });
    cache.store("codex", "proj-a", &catalog, 1_000_000);

    let hit_a = cache
        .get("codex", Path::new("proj-a"), "proj-a", None, false, None)
        .await
        .unwrap();
    assert_eq!(hit_a["commands"].as_array().unwrap().len(), 1);

    let allowed = cache.filter_allowed_skills(
        "codex",
        "proj-a",
        &json!([
            {"name": "repo-only", "path": "D:\\a\\SKILL.md"},
            {"name": "repo-only", "path": "D:\\evil\\secret.txt"},
            {"name": "other", "path": "D:\\a\\SKILL.md"}
        ]),
    );
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0]["path"], "D:\\a\\SKILL.md");
    assert!(cache
        .filter_allowed_skills(
            "codex",
            "proj-b",
            &json!([{"name": "repo-only", "path": "D:\\a\\SKILL.md"}])
        )
        .is_empty());

    let fallback_b = cache
        .get("codex", Path::new("proj-b"), "proj-b", None, false, None)
        .await
        .unwrap();
    assert_eq!(fallback_b["stale"], true);
    assert!(fallback_b.get("commands").is_none());
    assert_eq!(fallback_b["model"], "m1");
}

#[test]
fn resolve_executable_manual_priority_no_fallback_and_cmd_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let auto_dir = dir.path().join("auto");
    let manual_dir = dir.path().join("manual");
    std::fs::create_dir_all(&auto_dir).unwrap();
    std::fs::create_dir_all(&manual_dir).unwrap();

    let exe_name = format!("codex{}", std_env::consts::EXE_SUFFIX);
    let auto_exe = auto_dir.join(&exe_name);
    let manual_exe = manual_dir.join(&exe_name);
    std::fs::write(&auto_exe, b"auto").unwrap();
    std::fs::write(&manual_exe, b"manual").unwrap();

    // 自动探测命中 PATH
    let auto_res = resolve_executable_with("codex", None, Some(auto_dir.as_os_str()), None).unwrap();
    assert_eq!(auto_res.source, CliSource::Auto);
    assert_eq!(auto_res.path, auto_exe);

    // 手动路径优先于 PATH
    let manual_res = resolve_executable_with(
        "codex",
        Some(manual_exe.to_str().unwrap()),
        Some(auto_dir.as_os_str()),
        None,
    )
    .unwrap();
    assert_eq!(manual_res.source, CliSource::Manual);
    assert_eq!(manual_res.path, manual_exe);

    // 手动路径失效时必须返回 InvalidPath，绝不静默回退到 auto_dir
    let missing_manual = manual_dir.join("missing.exe");
    let missing_err = resolve_executable_with(
        "codex",
        Some(missing_manual.to_str().unwrap()),
        Some(auto_dir.as_os_str()),
        None,
    )
    .unwrap_err();
    assert!(matches!(missing_err, ResolveError::InvalidPath { .. }));

    // PATH 为空时返回 NotFound
    let not_found_err = resolve_executable_with("codex", None, Some(OsStr::new("")), None).unwrap_err();
    assert!(matches!(not_found_err, ResolveError::NotFound { .. }));

    // codex.cmd 存在同级 vendor codex.exe 时自动映射；否则拒绝保存
    let npm_dir = dir.path().join("npm");
    std::fs::create_dir_all(&npm_dir).unwrap();
    let cmd_file = npm_dir.join("codex.cmd");
    std::fs::write(&cmd_file, b"@echo off").unwrap();
    assert!(resolve_manual_selection("codex", &cmd_file).is_err());

    let vendor_exe = codex_npm_vendor_path(&npm_dir);
    std::fs::create_dir_all(vendor_exe.parent().unwrap()).unwrap();
    std::fs::write(&vendor_exe, b"vendor").unwrap();
    let mapped = resolve_manual_selection("codex", &cmd_file).unwrap();
    assert_eq!(mapped, vendor_exe);
    #[cfg(windows)]
    assert!(!mapped.display().to_string().contains('/'));

    // 非 codex 的 .cmd / .bat / .ps1 直接拒绝
    let agy_cmd = npm_dir.join("agy.cmd");
    std::fs::write(&agy_cmd, b"@echo off").unwrap();
    assert!(resolve_manual_selection("agy", &agy_cmd).is_err());
}

#[test]
fn clear_agent_only_clears_target_agent_caches() {
    let model_cache = models::ModelCache::default();
    let sample = json!({
        "models": [{"value": "m1", "levels": [{"value": "low"}]}],
        "model": "m1",
        "levels": [{"value": "low"}],
        "effort": "low",
        "commands": []
    });
    model_cache.store("codex", "p1", &sample, 100);
    model_cache.store("agy", "p1", &sample, 100);
    model_cache.clear_agent("codex");
    assert!(model_cache.filter_allowed_skills("codex", "p1", &json!([])).is_empty());
    // agy 仍在，codex 已被清理
    let history_cache = history_cache::HistoryCache::default();
    history_cache.store_list("codex", vec![json!({"nativeId": "c1", "updatedAt": 1})]);
    history_cache.store_list("agy", vec![json!({"nativeId": "a1", "updatedAt": 1})]);
    history_cache.put_replay("codex", "c1", 1, json!({"turns": []}));
    history_cache.put_replay("agy", "a1", 1, json!({"turns": []}));
    history_cache.clear_agent("codex");
    assert!(history_cache.cached_list("codex").is_none());
    assert!(history_cache.cached_list("agy").is_some());
    assert!(history_cache.get_replay("codex", "c1", 1).is_none());
    assert!(history_cache.get_replay("agy", "a1", 1).is_some());

    let usage_cache = usage::UsageCache::default();
    usage_cache.store("codex", json!({"groups": []}));
    usage_cache.store("agy", json!({"groups": []}));
    usage_cache.store_context("codex", "c1", json!({"usedTokens": 10}));
    usage_cache.store_context("agy", "a1", json!({"usedTokens": 20}));
    usage_cache.clear_agent("codex");
    assert!(usage_cache.cached("codex").is_none());
    assert!(usage_cache.get_context("codex", "c1").is_none());
    assert!(usage_cache.cached("agy").is_some());
    assert!(usage_cache.get_context("agy", "a1").is_some());
}

#[test]
fn builds_image_inputs_and_preserves_image_only_codex_turns() {
    let codex_img = PreparedImage {
        path: "C:\\data\\attachments\\abc.png".into(),
        mime: "image/png".into(),
        base64: None,
    };
    let codex_only = build_user_input_with_images(false, "", &json!({}), &[codex_img.clone()]);
    assert_eq!(codex_only, json!([{"type": "localImage", "path": "C:\\data\\attachments\\abc.png"}]));

    let codex_mixed = build_user_input_with_images(false, "这是什么", &json!({}), &[codex_img]);
    assert_eq!(codex_mixed.as_array().unwrap().len(), 2);
    assert_eq!(codex_mixed[0]["type"], "localImage");
    assert_eq!(codex_mixed[1], json!({"type": "text", "text": "这是什么"}));

    let agy_img = PreparedImage {
        path: "C:\\data\\attachments\\abc.png".into(),
        mime: "image/png".into(),
        base64: Some("AAAA".into()),
    };
    let agy_only = build_user_input_with_images(true, "   ", &json!({}), &[agy_img]);
    assert_eq!(agy_only, json!([{"type": "image", "mimeType": "image/png", "data": "AAAA"}]));

    // parse_codex_thread 保留纯图轮次，同时 text_from_content 仍保持纯文本语义
    let thread_res = json!({
        "thread": {
            "turns": [{
                "status": "completed",
                "items": [{
                    "type": "userMessage",
                    "content": [{"type": "localImage", "path": "C:\\data\\attachments\\abc.png"}]
                }]
            }]
        }
    });
    assert_eq!(history::text_from_content(&thread_res["thread"]["turns"][0]["items"][0]["content"]), "");
    let parsed = history::parse_codex_thread(&thread_res);
    let turns = parsed["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["rawImagePaths"], json!(["C:\\data\\attachments\\abc.png"]));
}

#[test]
fn file_activities_extract_compact_diff_and_drop_full_text_detail() {
    // 1. ACP edit: 多行文件中仅改中间两行，生成紧凑 diff 且 detail 置空
    let old_lines: Vec<String> = (1..=30).map(|i| format!("line-{i}")).collect();
    let mut new_lines = old_lines.clone();
    new_lines[14] = "line-15-updated".into();
    new_lines.insert(15, "line-15b-added".into());
    let old_text = old_lines.join("\n");
    let new_text = new_lines.join("\n");

    let acp_edit = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-1",
                "kind": "edit",
                "title": "File /d:/dev_work/creel/src/style.css",
                "status": "completed",
                "content": [{
                    "type": "diff",
                    "path": "/d:/dev_work/creel/src/style.css",
                    "oldText": old_text,
                    "newText": new_text
                }]
            }
        }
    }))
    .expect("acp edit should emit activity");
    let act = &acp_edit["activity"];
    assert_eq!(act["detail"], "");
    let files = act["files"].as_array().expect("files array");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "d:/dev_work/creel/src/style.css");
    assert_eq!(files[0]["additions"], 2);
    assert_eq!(files[0]["deletions"], 1);
    assert_eq!(files[0]["line"], 15);
    let patch = files[0]["diff"].as_str().unwrap();
    assert!(patch.contains("-line-15\n+line-15-updated\n+line-15b-added\n"));
    // 紧凑上下文：远离修改点的第 1 行和第 30 行不应出现在 diff 中
    assert!(!patch.contains("line-1\n"));
    assert!(!patch.contains("line-30"));

    // 2. ACP read: 仅提取文件位置，不把正文塞进 detail
    let acp_read = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-2",
                "kind": "read",
                "title": "Read /d:/dev_work/creel/src/main.tsx",
                "status": "completed",
                "locations": [{"path": "/d:/dev_work/creel/src/main.tsx", "line": 42}],
                "content": [{"type": "content", "content": {"type": "text", "text": "HUGE FILE CONTENT"}}]
            }
        }
    }))
    .unwrap();
    assert_eq!(acp_read["activity"]["detail"], "");
    assert_eq!(
        acp_read["activity"]["files"],
        json!([{"path": "d:/dev_work/creel/src/main.tsx", "line": 42}])
    );

    // 3. ACP edit 失败时保留错误 detail
    let acp_fail = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-3",
                "kind": "edit",
                "title": "File /d:/dev_work/creel/src/style.css",
                "status": "failed",
                "content": [{"type": "content", "content": {"type": "text", "text": "permission denied"}}]
            }
        }
    }))
    .unwrap();
    assert_eq!(acp_fail["activity"]["detail"], "permission denied");
    assert_eq!(
        acp_fail["activity"]["files"],
        json!([{"path": "d:/dev_work/creel/src/style.css"}])
    );

    // 4. Codex fileChange: 解析 changes 里的 unified diff 并清空原始 JSON detail
    let codex_edit = activity(&json!({
        "method": "item/completed",
        "params": {
            "item": {
                "id": "fc-1",
                "type": "fileChange",
                "status": "completed",
                "changes": [{
                    "path": "src/dock.ts",
                    "kind": "update",
                    "diff": "@@ -10,3 +10,4 @@\n ctx\n-old\n+new1\n+new2\n end\n"
                }]
            }
        }
    }))
    .unwrap();
    let cact = &codex_edit["activity"];
    assert_eq!(cact["detail"], "");
    assert_eq!(cact["files"][0]["path"], "src/dock.ts");
    assert_eq!(cact["files"][0]["additions"], 2);
    assert_eq!(cact["files"][0]["deletions"], 1);
    assert_eq!(cact["files"][0]["line"], 11);
    assert!(cact["files"][0]["diff"].as_str().unwrap().contains("--- a/src/dock.ts"));

    // 5. AgyReplay 合并同一 toolCallId 的 tool_call (locations) 与 tool_call_update (diff)
    let mut replay = history::AgyReplay::new();
    replay.push(&json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "改样式"}
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "tc-merge",
        "kind": "edit",
        "title": "File /d:/dev_work/creel/src/style.css",
        "locations": [{"path": "/d:/dev_work/creel/src/style.css", "line": 8}]
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "tc-merge",
        "kind": "edit",
        "status": "completed",
        "content": [{
            "type": "diff",
            "path": "/d:/dev_work/creel/src/style.css",
            "oldText": "a\nb\n",
            "newText": "a\nc\n"
        }]
    }));
    let loaded = replay.finish(&json!({}));
    let blocks = loaded["turns"][0]["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["files"][0]["path"], "d:/dev_work/creel/src/style.css");
    assert_eq!(blocks[0]["files"][0]["line"], 8);
    assert_eq!(blocks[0]["files"][0]["additions"], 1);
    assert_eq!(blocks[0]["files"][0]["deletions"], 1);
    assert!(blocks[0]["files"][0]["diff"].as_str().unwrap().contains("+c\n"));

    // 5b. 实时两帧路径写法差异（rawInput 反斜杠 vs locations/content 带前导斜杠）应合并为 1 条
    let mut live_replay = history::AgyReplay::new();
    live_replay.push(&json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "更新文案并读样式"}
    }));
    live_replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "tc-win-read",
        "kind": "read",
        "title": "Read style.css",
        "rawInput": {"Path": "D:\\dev_work\\creel\\src\\style.css"}
    }));
    live_replay.push(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "tc-win-read",
        "kind": "read",
        "status": "completed",
        "locations": [{"path": "/D:/dev_work/creel/src/style.css", "line": 1}]
    }));
    live_replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "tc-win-edit",
        "kind": "edit",
        "title": "Edit en.ts",
        "rawInput": {"Path": "D:\\dev_work\\creel\\src\\locales\\en.ts"}
    }));
    live_replay.push(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "tc-win-edit",
        "kind": "edit",
        "status": "completed",
        "locations": [{"path": "/D:/dev_work/creel/src/locales/en.ts"}],
        "content": [{
            "type": "diff",
            "path": "/D:/dev_work/creel/src/locales/en.ts",
            "oldText": "a\n",
            "newText": "a\nb\n"
        }]
    }));
    let live_loaded = live_replay.finish(&json!({}));
    let live_blocks = live_loaded["turns"][0]["blocks"].as_array().unwrap();
    assert_eq!(live_blocks.len(), 2);
    let read_files = live_blocks[0]["files"].as_array().unwrap();
    assert_eq!(read_files.len(), 1);
    assert_eq!(read_files[0]["path"], "D:/dev_work/creel/src/style.css");
    assert_eq!(read_files[0]["line"], 1);
    let edit_files = live_blocks[1]["files"].as_array().unwrap();
    assert_eq!(edit_files.len(), 1);
    assert_eq!(edit_files[0]["path"], "D:/dev_work/creel/src/locales/en.ts");
    assert_eq!(edit_files[0]["additions"], 1);
    assert_eq!(edit_files[0]["deletions"], 0);
    assert!(edit_files[0]["diff"].as_str().unwrap().contains("+b\n"));

    // 6. 大 diff 超过行数上限时显式标记 truncated: true
    let huge_new = (0..1700).map(|i| format!("row-{i}")).collect::<Vec<_>>().join("\n");
    let huge_computed = diff::compute_unified_diff("src/huge.txt", None, &huge_new);
    assert!(huge_computed.truncated);
    assert_eq!(huge_computed.additions, 1700);
    assert_eq!(huge_computed.deletions, 0);
}

#[test]
fn joins_registry_path_segments_cleanly() {
    let joined = super::join_path_segments(vec![
        "  C:\\Users\\张三\\bin;  ".into(),
        "   ".into(),
        ";C:\\Program Files\\Tool\\bin;".into(),
    ]);
    assert_eq!(
        joined.as_deref(),
        Some("C:\\Users\\张三\\bin;C:\\Program Files\\Tool\\bin")
    );
    assert_eq!(super::join_path_segments(vec!["  ".into(), ";".into()]), None);
}

#[test]
fn parses_subagent_sleep_and_agy_background_activities() {
    // 1. Codex subAgentActivity started -> completed 使用同一 sub:{threadId}
    let started = activity(&json!({
        "method": "item/started",
        "params": {
            "item": {
                "type": "subAgentActivity",
                "id": "call-sub-1",
                "kind": "started",
                "agentThreadId": "sub-thread-1",
                "agentPath": "/root/reply",
                "model": "gpt-6.3-astra",
                "reasoningEffort": "high"
            }
        }
    }))
    .unwrap();
    assert_eq!(started["activity"]["id"], "sub:sub-thread-1");
    assert_eq!(started["activity"]["kind"], "subAgent");
    assert_eq!(started["activity"]["label"], "reply");
    assert_eq!(started["activity"]["status"], "in_progress");
    assert_eq!(started["activity"]["subAgent"]["state"], "running");
    assert_eq!(started["activity"]["subAgent"]["model"], "gpt-6.3-astra");

    let completed = activity(&json!({
        "method": "item/completed",
        "params": {
            "item": {
                "type": "subAgentActivity",
                "id": "subagent-completed-1",
                "kind": "completed",
                "agentThreadId": "sub-thread-1",
                "agentPath": "/root/reply"
            }
        }
    }))
    .unwrap();
    assert_eq!(completed["activity"]["id"], "sub:sub-thread-1");
    assert_eq!(completed["activity"]["status"], "completed");
    assert_eq!(completed["activity"]["subAgent"]["state"], "completed");

    // 2. Codex collabAgentToolCall(wait) 空 agentsStates 不再吐 "{}"
    let wait_ev = activity(&json!({
        "method": "item/started",
        "params": {
            "item": {
                "type": "collabAgentToolCall",
                "id": "call-wait",
                "tool": "wait",
                "status": "inProgress",
                "receiverThreadIds": [],
                "agentsStates": {}
            }
        }
    }))
    .unwrap();
    assert_eq!(wait_ev["activity"]["toolName"], "wait");
    assert_eq!(wait_ev["activity"]["detail"], "");
    assert_eq!(wait_ev["activity"]["background"], true);

    // 3. Codex sleep
    let sleep_ev = activity(&json!({
        "method": "item/started",
        "params": {
            "item": {
                "type": "sleep",
                "id": "sleep-1",
                "durationMs": 4000
            }
        }
    }))
    .unwrap();
    assert_eq!(sleep_ev["activity"]["kind"], "sleep");
    assert_eq!(sleep_ev["activity"]["duration"], 4000);
    assert_eq!(sleep_ev["activity"]["background"], true);

    // 4. Agy invoke_subagent: completed 映射为 dispatched，提取 Role/TypeName/Prompt
    let agy_sub = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-sub",
                "name": "invoke_subagent",
                "kind": "other",
                "title": "Run invoke_subagent",
                "status": "completed",
                "rawInput": {
                    "Role": "Echo Helper",
                    "TypeName": "research",
                    "Prompt": "Reply SUB-OK"
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(agy_sub["activity"]["kind"], "subAgent");
    assert_eq!(agy_sub["activity"]["status"], "dispatched");
    assert_eq!(agy_sub["activity"]["label"], "Echo Helper");
    assert_eq!(agy_sub["activity"]["detail"], "Reply SUB-OK");
    assert_eq!(agy_sub["activity"]["subAgent"]["typeName"], "research");

    // 5. Agy run_command: 提取 toolSummary / CommandLine / exit_code，不因 WaitMsBeforeAsync 误标 background
    let agy_cmd = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-cmd",
                "name": "run_command",
                "kind": "execute",
                "title": "Start-Sleep -Seconds 5; Write-Output 'BG-OK'",
                "status": "completed",
                "rawInput": {
                    "CommandLine": "Start-Sleep -Seconds 5; Write-Output 'BG-OK'",
                    "WaitMsBeforeAsync": 500,
                    "NotificationTimeoutSeconds": 15,
                    "toolSummary": "Background sleep and output"
                },
                "rawOutput": {
                    "output": "BG-OK\r\n",
                    "exit_code": 0
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(agy_cmd["activity"]["label"], "Background sleep and output");
    assert_eq!(agy_cmd["activity"]["exit"], 0);
    assert!(agy_cmd["activity"].get("background").is_none());
    assert_eq!(
        agy_cmd["activity"]["command"],
        "Start-Sleep -Seconds 5; Write-Output 'BG-OK'"
    );

    // 5a. Agy IsDaemon=true 与通用 ACP run_in_background=true 标记为 background
    let agy_daemon = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-daemon",
                "name": "run_command",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": {
                    "CommandLine": "bun run dev",
                    "IsDaemon": true,
                    "WaitMsBeforeAsync": 500,
                    "toolSummary": "Start dev server"
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(agy_daemon["activity"]["background"], true);

    let acp_bg = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-bg",
                "name": "bash",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": {
                    "command": "npm run watch",
                    "run_in_background": true
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(acp_bg["activity"]["background"], true);

    // 5a-extra. background: true 字段、args 兜底（含 rawInput: {}）与负面布尔/非布尔值
    let acp_bg_flag = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-bg-flag",
                "name": "bash",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": {
                    "command": "sleep 5",
                    "background": true
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(acp_bg_flag["activity"]["background"], true);

    let agy_args_fallback = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-args-fb",
                "name": "run_command",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": {},
                "args": {
                    "CommandLine": "bun run dev",
                    "IsDaemon": true,
                    "toolSummary": "Dev server"
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(agy_args_fallback["activity"]["background"], true);
    assert_eq!(agy_args_fallback["activity"]["command"], "bun run dev");

    for bad_input in [
        json!({ "CommandLine": "echo no", "IsDaemon": false }),
        json!({ "command": "echo no", "run_in_background": false }),
        json!({ "command": "echo no", "background": false }),
        json!({ "CommandLine": "echo no", "IsDaemon": "true" }),
    ] {
        let ev = activity(&json!({
            "method": "session/update",
            "params": {
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-bad-bg",
                    "name": "run_command",
                    "kind": "execute",
                    "status": "in_progress",
                    "rawInput": bad_input
                }
            }
        }))
        .unwrap();
        assert!(ev["activity"].get("background").is_none());
    }

    // 5a-codex. Codex unifiedExecStartup（无论进行中还是已完成）不标后台，unifiedExecInteraction 标后台
    let codex_fg_live = activity(&json!({
        "method": "item/started",
        "params": {
            "item": {
                "type": "commandExecution",
                "id": "exec-fg-live",
                "command": "echo FG-CODEX-OK",
                "source": "unifiedExecStartup",
                "processId": "64981",
                "status": "inProgress"
            }
        }
    }))
    .unwrap();
    assert!(codex_fg_live["activity"].get("background").is_none());

    let codex_fg = activity(&json!({
        "method": "item/completed",
        "params": {
            "item": {
                "type": "commandExecution",
                "id": "exec-fg",
                "command": "echo FG-CODEX-OK",
                "source": "unifiedExecStartup",
                "processId": "64981",
                "status": "completed",
                "exitCode": 0,
                "durationMs": 7
            }
        }
    }))
    .unwrap();
    assert!(codex_fg["activity"].get("background").is_none());

    let codex_interact = activity(&json!({
        "method": "item/started",
        "params": {
            "item": {
                "type": "commandExecution",
                "id": "exec-int",
                "command": "poll",
                "source": "unifiedExecInteraction",
                "processId": "64981",
                "status": "inProgress"
            }
        }
    }))
    .unwrap();
    assert_eq!(codex_interact["activity"]["background"], true);

    // 5b. Agy invoke_subagent 增量 update 缺 rawInput 时不覆盖首帧角色名
    let agy_sub_update = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-sub",
                "name": "invoke_subagent",
                "kind": "other",
                "title": "Run invoke_subagent",
                "status": "completed"
            }
        }
    }))
    .unwrap();
    assert_eq!(agy_sub_update["activity"]["status"], "dispatched");
    assert!(agy_sub_update["activity"]["label"].is_null());

    // 6. Codex 历史回放合并同一 sub:{threadId} 的 started/completed
    let thread = history::parse_codex_thread(&json!({
        "thread": {
            "turns": [{
                "status": "completed",
                "items": [
                    {"type": "userMessage", "content": [{"type": "text", "text": "run"}]},
                    {"type": "subAgentActivity", "id": "s1", "kind": "started", "agentThreadId": "t-sub", "agentPath": "/root/worker", "model": "gpt-6.3-astra"},
                    {"type": "subAgentActivity", "id": "s2", "kind": "completed", "agentThreadId": "t-sub", "agentPath": "/root/worker"}
                ]
            }]
        }
    }));
    let blocks = thread["turns"][0]["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["status"], "completed");
    assert_eq!(blocks[0]["subAgent"]["model"], "gpt-6.3-astra");

    // 7. AgyReplay 保留最后一次派发状态
    let mut replay = history::AgyReplay::new();
    replay.push(&json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "spawn"}
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "tc-sub-replay",
        "name": "invoke_subagent",
        "kind": "other",
        "status": "completed",
        "rawInput": {"Role": "Helper", "Prompt": "Hi"}
    }));
    let loaded = replay.finish(&json!({}));
    assert_eq!(loaded["turns"][0]["blocks"][0]["status"], "dispatched");
    assert_eq!(loaded["turns"][0]["blocks"][0]["subAgent"]["state"], "dispatched");
    assert_eq!(loaded["turns"][0]["noticeCode"], "missing_reply");
}

#[tokio::test]
async fn codex_subagent_stream_routes_without_completing_parent_turn() {
    let (mut outgoing, server_read) = tokio::io::duplex(16384);
    let (server_write, incoming) = tokio::io::duplex(16384);
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let seen = events.clone();

    let server = tokio::spawn(async move {
        let mut lines = BufReader::new(incoming).lines();
        let _init = lines.next_line().await.unwrap().unwrap();
        write(&mut outgoing, json!({"id": 1, "result": {}})).await.unwrap();
        let _initialized = lines.next_line().await.unwrap().unwrap();
        let _start = lines.next_line().await.unwrap().unwrap();
        write(&mut outgoing, json!({"id": 2, "result": {"thread": {"id": "main-t"},"sandbox":{"type":"readOnly"},"approvalPolicy":"on-request","approvalsReviewer":"user"}})).await.unwrap();
        let _turn = lines.next_line().await.unwrap().unwrap();
        write(&mut outgoing, json!({"id": 3, "result": {"turn": {"id": "turn-main"}}})).await.unwrap();
        write(&mut outgoing, json!({"method": "turn/started", "params": {"threadId": "main-t", "turn": {"id": "turn-main"}}})).await.unwrap();
        write(&mut outgoing, json!({
            "method": "item/started",
            "params": {
                "threadId": "main-t",
                "turnId": "turn-main",
                "item": {
                    "type": "subAgentActivity",
                    "id": "call-sub",
                    "kind": "started",
                    "agentThreadId": "child-t",
                    "agentPath": "/root/reply",
                    "model": "gpt-6.3-astra"
                }
            }
        })).await.unwrap();
        // 子线程的消息与 turn/completed 不得结束主轮次或混入主回复
        write(&mut outgoing, json!({
            "method": "item/completed",
            "params": {
                "threadId": "child-t",
                "turnId": "turn-child",
                "item": {
                    "type": "agentMessage",
                    "id": "msg-child",
                    "text": "SUB-OK"
                }
            }
        })).await.unwrap();
        write(&mut outgoing, json!({
            "method": "turn/completed",
            "params": {
                "threadId": "child-t",
                "turn": {"id": "turn-child", "status": "completed"}
            }
        })).await.unwrap();
        // 主线程继续输出并真正完成
        write(&mut outgoing, json!({"method": "item/agentMessage/delta", "params": {"threadId": "main-t", "turnId": "turn-main", "itemId": "msg-main", "delta": "PARENT-OK"}})).await.unwrap();
        write(&mut outgoing, json!({
            "method": "turn/completed",
            "params": {
                "threadId": "main-t",
                "turn": {"id": "turn-main", "status": "completed"}
            }
        })).await.unwrap();
    });

    let mut native = None;
    let (_stop_tx, stop_rx) = oneshot::channel();
    let (_app_tx, app_rx) = mpsc::channel(4);
    let choice = json!({"mode": "read-only"});
    let res = exchange(
        "codex",
        Path::new("."),
        &mut native,
        ("spawn", &choice),
        stop_rx,
        app_rx,
        |ev| {
            seen.lock().unwrap().push(ev);
            Ok(())
        },
        (server_write, server_read),
    )
    .await
    .unwrap();
    server.await.unwrap();

    assert_eq!(res, RunOutcome::Completed);
    let list = events.lock().unwrap();
    assert!(list.iter().any(|e| e["delta"] == "PARENT-OK"));
    assert!(!list.iter().any(|e| e["delta"] == "SUB-OK"));
    assert!(list.iter().any(|e| {
        e["activity"]["id"] == "sub:child-t"
            && e["activity"]["subAgent"]["lastMessage"] == "SUB-OK"
    }));

    // 子线程工具进度与二次唤醒（turn/started 清空上一轮 lastMessage、failed 正确映射）
    let mut last_msgs = HashMap::new();
    last_msgs.insert("child-t".to_owned(), "STALE-MSG".to_owned());
    let restarted = subagent_stream_event(
        &json!({"method": "turn/started", "params": {"threadId": "child-t", "turn": {"id": "t2"}}}),
        "child-t",
        "/root/reply",
        &mut last_msgs,
    )
    .unwrap();
    assert_eq!(restarted["activity"]["status"], "in_progress");
    assert!(!last_msgs.contains_key("child-t"));

    let cmd_ev = subagent_stream_event(
        &json!({
            "method": "item/started",
            "params": {
                "threadId": "child-t",
                "item": {"type": "commandExecution", "command": "cargo test"}
            }
        }),
        "child-t",
        "/root/reply",
        &mut last_msgs,
    )
    .unwrap();
    assert_eq!(cmd_ev["activity"]["subAgent"]["lastActivity"], "cargo test");

    let failed_ev = subagent_stream_event(
        &json!({"method": "turn/completed", "params": {"threadId": "child-t", "turn": {"status": "failed"}}}),
        "child-t",
        "/root/reply",
        &mut last_msgs,
    )
    .unwrap();
    assert_eq!(failed_ev["activity"]["status"], "failed");
    assert_eq!(failed_ev["activity"]["subAgent"]["state"], "errored");
    assert!(failed_ev["activity"]["subAgent"].get("lastMessage").is_none());
}

#[test]
fn parses_codex_and_agy_step_plans_and_replays_latest_snapshot() {
    let codex_ev = activity(&json!({
        "method": "turn/plan/updated",
        "params": {
            "threadId": "t1",
            "turnId": "u1",
            "explanation": "按顺序排查",
            "plan": [
                {"step": "检查配置", "status": "completed"},
                {"step": "运行测试", "status": "inProgress"},
                {"step": "   ", "status": "pending"},
                {"step": "汇报结果", "status": "pending"}
            ]
        }
    }))
    .expect("codex plan event");
    assert_eq!(
        codex_ev,
        json!({
            "plan": {
                "explanation": "按顺序排查",
                "steps": [
                    {"title": "检查配置", "status": "completed"},
                    {"title": "运行测试", "status": "in_progress"},
                    {"title": "汇报结果", "status": "pending"}
                ]
            }
        })
    );

    let agy_ev = activity(&json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "call_step_1",
                "name": "update_steps",
                "rawInput": {
                    "steps": [
                        {"title": "读协议", "status": "completed"},
                        {"title": "补测试", "status": "skipped"},
                        {"title": "构建", "status": "failed"}
                    ]
                }
            }
        }
    }))
    .expect("agy update_steps event");
    assert_eq!(
        agy_ev,
        json!({
            "plan": {
                "steps": [
                    {"title": "读协议", "status": "completed"},
                    {"title": "补测试", "status": "skipped"},
                    {"title": "构建", "status": "failed"}
                ]
            }
        })
    );

    let mut replay = history::AgyReplay::new();
    replay.push(&json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "执行步骤"}
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_step_1",
        "name": "update_steps",
        "rawInput": {"steps": [{"title": "第一步", "status": "in_progress"}]}
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_work_1",
        "name": "run_command",
        "kind": "execute",
        "title": "Run step 1",
        "status": "completed"
    }));
    // 后续无 name/steps 的 tool_call_update 不得污染 blocks 或清空 plan
    replay.push(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_step_1",
        "status": "completed"
    }));
    replay.push(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_step_2",
        "name": "update_steps",
        "rawInput": {"steps": [
            {"title": "第一步", "status": "completed"},
            {"title": "第二步", "status": "in_progress"}
        ]}
    }));
    replay.push(&json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "完成"}
    }));
    let loaded = replay.finish(&json!({}));
    let turns = loaded["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["blocks"].as_array().unwrap().len(), 2);
    assert_eq!(turns[0]["blocks"][0]["id"], "call_work_1");
    assert_eq!(turns[0]["blocks"][1], "完成");
    assert_eq!(
        turns[0]["plan"],
        json!({
            "steps": [
                {"title": "第一步", "status": "completed", "anchorId": "call_work_1"},
                {"title": "第二步", "status": "in_progress"}
            ]
        })
    );
}

#[test]
fn agy_skill_discovery_and_enrichment_respects_priority() {
    assert_eq!(
        skills::parse_frontmatter_name("---\nname: \"plan-review\"\ndescription: test\n---\n# body"),
        Some("plan-review".to_owned())
    );
    assert_eq!(
        skills::parse_frontmatter_name("---\r\nname: 'api-review'\r\n---\r\n"),
        Some("api-review".to_owned())
    );
    assert_eq!(skills::parse_frontmatter_name("# no frontmatter"), None);

    let root = std::env::temp_dir().join(format!("creel-agy-skills-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj_root = root.join("proj-skills");
    let plugin_root = root.join("plugins");
    let user_root = root.join("user-skills");
    let builtin_root = root.join("builtin-skills");

    std::fs::create_dir_all(proj_root.join("shared")).unwrap();
    std::fs::write(
        proj_root.join("shared").join("SKILL.md"),
        "---\nname: shared-skill\n---\nproject version",
    )
    .unwrap();

    std::fs::create_dir_all(plugin_root.join("my-plugin").join("skills").join("plug")).unwrap();
    std::fs::write(
        plugin_root.join("my-plugin").join("skills").join("plug").join("SKILL.md"),
        "---\nname: plugin-skill\n---\nplugin version",
    )
    .unwrap();

    std::fs::create_dir_all(user_root.join("shared")).unwrap();
    std::fs::write(
        user_root.join("shared").join("SKILL.md"),
        "---\nname: shared-skill\n---\nuser version",
    )
    .unwrap();
    std::fs::create_dir_all(user_root.join("fallback-dir")).unwrap();
    std::fs::write(
        user_root.join("fallback-dir").join("SKILL.md"),
        "# no name frontmatter",
    )
    .unwrap();

    std::fs::create_dir_all(builtin_root.join("b1")).unwrap();
    std::fs::write(
        builtin_root.join("b1").join("SKILL.md"),
        "---\nname: builtin-skill\n---\nbuiltin",
    )
    .unwrap();

    let found = skills::discover_skills_from_roots(
        &[
            (proj_root.as_path(), "project"),
            (user_root.as_path(), "user"),
            (builtin_root.as_path(), "builtin"),
        ],
        &[plugin_root.as_path()],
    );
    assert_eq!(found.len(), 4);

    let raw_cmds = vec![
        json!({"name": "shared-skill", "description": "s"}),
        json!({"name": "plugin-skill", "description": "p"}),
        json!({"name": "fallback-dir", "description": "u"}),
        json!({"name": "builtin-skill", "description": "b"}),
        json!({"name": "compact", "description": "builtin command"}),
    ];
    let enriched = skills::enrich_agy_commands(raw_cmds, &found);

    assert_eq!(enriched[0]["kind"], "skill");
    assert_eq!(enriched[0]["scope"], "project");
    assert_eq!(enriched[0]["source"], "local_scan");
    assert!(enriched[0]["path"].as_str().unwrap().contains("proj-skills"));

    assert_eq!(enriched[1]["kind"], "skill");
    assert_eq!(enriched[1]["scope"], "plugin");

    assert_eq!(enriched[2]["kind"], "skill");
    assert_eq!(enriched[2]["scope"], "user");

    assert_eq!(enriched[3]["kind"], "skill");
    assert_eq!(enriched[3]["scope"], "builtin");

    assert_eq!(enriched[4]["kind"], "command");
    assert_eq!(enriched[4]["source"], "protocol");
    assert_eq!(enriched[4]["icon"], "compact");
    assert!(enriched[4].get("path").is_none());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn session_sources_codex_pagination_and_desktop_fallback() {
    assert_eq!(agy_dir_for_source(Some("agy_desktop")), Some(AGY_APP_DIR));
    assert_eq!(agy_dir_for_source(Some("agy_app")), Some(AGY_APP_DIR));
    assert_eq!(agy_dir_for_source(Some("agy_cli")), Some(AGY_CLI_DIR));
    assert_eq!(agy_dir_for_source(Some("codex_desktop")), None);
    assert_eq!(agy_dir_for_source(None), None);

    let page1 = json!({
        "data": [
            {"id": "t1", "cwd": "D:\\creel", "name": "Desktop thread", "updatedAt": 200, "originator": "Codex Desktop"},
            {"id": "t2", "cwd": "D:\\creel", "name": "CLI thread", "updatedAt": 150, "originator": "codex_cli_rs"}
        ],
        "nextCursor": "cur-2"
    });
    let page2 = json!({
        "data": [
            {"id": "t2", "cwd": "D:\\creel", "name": "CLI thread dup", "updatedAt": 150, "originator": "codex_cli_rs"},
            {"id": "t3", "cwd": "D:\\creel", "name": "Older thread", "updatedAt": 100}
        ],
        "nextCursor": null
    });
    assert_eq!(history::codex_next_cursor(&page1).as_deref(), Some("cur-2"));
    assert_eq!(history::codex_next_cursor(&page2), None);

    let p1 = history::parse_codex_list(&page1);
    let p2 = history::parse_codex_list(&page2);
    assert_eq!(p1[0]["source"], "codex_desktop");
    assert_eq!(p1[1]["source"], "codex_cli");
    assert_eq!(p2[1]["source"], "codex_cli");

    let merged = history::merge_codex_pages([p1, p2]);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0]["nativeId"], "t1");
    assert_eq!(merged[1]["nativeId"], "t2");
    assert_eq!(merged[2]["nativeId"], "t3");

    let agy_cli = history::parse_agy_list_with_source(
        &json!({"sessions": [{"sessionId": "a1", "cwd": "D:\\creel", "title": "CLI", "updatedAt": "2026-12-26T00:00:00Z"}]}),
        AGY_CLI_DIR,
    );
    let agy_app = history::parse_agy_list_with_source(
        &json!({"sessions": [{"sessionId": "a2", "cwd": "D:\\creel", "title": "App", "updatedAt": "2026-12-26T01:00:00Z"}]}),
        AGY_APP_DIR,
    );
    assert_eq!(agy_cli[0]["source"], "agy_cli");
    assert_eq!(agy_app[0]["source"], "agy_desktop");

    let root = std::env::temp_dir().join(format!("creel-codex-desktop-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin_dir = root.join("OpenAI").join("Codex").join("bin").join("hash123");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let exe_name = format!("codex{}", std::env::consts::EXE_SUFFIX);
    let exe_path = bin_dir.join(&exe_name);
    let mut header = [0; 4096];
    header[..2].copy_from_slice(b"MZ");
    header[60] = 128;
    header[128..130].copy_from_slice(b"PE");
    header[134] = 1;
    std::fs::write(&exe_path, header).unwrap();

    let resolved = resolve_executable_with("codex", None, None, Some(root.as_os_str())).unwrap();
    let old = bin_dir.parent().unwrap().join("old").join(&exe_name);
    let manual = old.to_str().unwrap();
    let followed = resolve_executable_with("codex", Some(manual), None, Some(root.as_os_str())).unwrap();
    assert_eq!(followed.path, exe_path);
    assert!(resolve_executable_with("codex", Some(&format!("fixed:{manual}")), None, Some(root.as_os_str())).is_err());
    assert_eq!(resolved.path, exe_path);
    assert_eq!(resolved.source, CliSource::Auto);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn steer_targets_active_turn_and_rejection_keeps_stream_alive() {
    let (client, server) = duplex(8192);
    let (reader, writer) = tokio::io::split(client);
    let (incoming, mut outgoing) = tokio::io::split(server);
    let mut lines = BufReader::new(incoming).lines();
    let (_stop, rx) = oneshot::channel();
    let (_approval, arx) = mpsc::channel(1);
    let (tx, srx) = mpsc::channel(1);
    let task = tokio::spawn(async move {
        exchange_with_images(
            "codex", Path::new("demo"), None, ("hello", &json!({})),
            &[], rx, arx, srx, |_| {}, |_| Ok(()), (writer, reader),
        ).await
    });
    for frame in [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"thread":{"id":"th"},"sandbox":{"type":"readOnly"},"approvalPolicy":"on-request","approvalsReviewer":"user"}}),
        json!({"method":"turn/started","params":{"turn":{"id":"t"}}}),
        json!({"id":99,"method":"unknown","params":{}}),
    ] {
        write(&mut outgoing, frame).await.unwrap();
    }
    // 等未知请求的拒绝响应，确保已处理 turn/started。
    for _ in 0..5 {
        lines.next_line().await.unwrap().unwrap();
    }
    for accepted in [false, true] {
        let (ack, result) = oneshot::channel();
        tx.send(Steer { turn_id: "t".into(), text: "keep API".into(), ack }).await.unwrap();
        let req: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(req["method"], "turn/steer");
        assert_eq!(req["params"]["expectedTurnId"], "t");
        assert_eq!(req["params"]["threadId"], "th");
        let response = if accepted { json!({"id":"steer","result":{"turnId":"t"}}) }
            else { json!({"id":"steer","error":{"message":"rejected"}}) };
        write(&mut outgoing, response).await.unwrap();
        assert_eq!(result.await.unwrap().is_ok(), accepted);
    }
    write(&mut outgoing, json!({"method":"turn/completed","params":{"turn":{"status":"completed"}}})).await.unwrap();
    assert!(matches!(task.await.unwrap(), Ok(RunOutcome::Completed)));
}

#[test]
fn history_distinguishes_scheduled_messages_and_missing_replies() {
    let msg = json!({"type":"agentMessage","text":"<heartbeat><decision>NOTIFY</decision><message>hello</message></heartbeat>"});
    let data = history::parse_codex_thread(&json!({"thread":{"turns":[
        {"items":[{"type":"functionCallOutput","name":"automation_run"},msg]},
        {"items":[msg]}, {"items":[]}, {"items":[],"status":"failed","error":{"message":"oops"}}
    ]}}));
    let turns = &data["turns"];
    assert_eq!(turns[0]["automation"], true);
    assert_eq!(turns[0]["blocks"], json!(["hello"]));
    assert_eq!(turns[0]["reply"], "hello");
    assert_eq!(turns[1]["reply"], msg["text"]);
    assert_eq!(turns[2]["notice"], "oops");

    let mut replay = history::AgyReplay::new();
    replay.push(&json!({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"test"}}));
    let history = replay.finish(&json!({}));
    assert_eq!(history["turns"][0]["noticeCode"], "missing_reply");
    assert!(history["turns"][0].get("outcome").is_none());
}

#[test]
fn heartbeat_preserves_prefix_decision_and_invalid_input() {
    let marker = json!({"type":"functionCallOutput","name":"automation_run"});
    let data = history::parse_codex_thread(&json!({"thread":{"turns":[
        {"items":[marker,{"type":"agentMessage","text":"Update\n<heartbeat><decision>NOTIFY</decision><message>hello</message></heartbeat>"}]},
        {"items":[marker,{"type":"agentMessage","text":"<heartbeat><decision>DONT_NOTIFY</decision><message>quiet</message></heartbeat>"}]},
        {"items":[marker,{"type":"agentMessage","text":"<heartbeat>broken"}]}
    ]}}));
    let turns = &data["turns"];
    assert_eq!(turns[0]["reply"], "Update\n\nhello");
    assert_eq!(turns[0]["automationDecision"], "NOTIFY");
    assert_eq!(turns[1]["automationDecision"], "DONT_NOTIFY");
    assert_eq!(turns[1]["reply"], "quiet");
    assert_eq!(turns[2]["reply"], "&lt;heartbeat>broken");
}

#[test]
fn replay_process_without_final_text_preserves_snapshot() {
    for update in [
        json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"thinking"}}),
        json!({"sessionUpdate":"tool_call","toolCallId":"p","name":"update_steps",
            "rawInput":{"steps":[{"title":"work","status":"in_progress"}]}}),
    ] {
        let mut replay = history::AgyReplay::new();
        replay.push(&update);
        let loaded = replay.finish(&json!({}));
        let turn = &loaded["turns"][0];
        assert_eq!(turn["noticeCode"], "missing_reply");
        assert!(turn.get("outcome").is_none());
        if update["name"] == "update_steps" {
            assert_eq!(turn["plan"]["steps"][0]["status"], "in_progress");
        }
    }
}

#[test]
fn codex_rejects_stale_or_unconfirmed_permissions() {
    use super::codex_runtime::confirmed_policy;
    let full = json!({"sandbox":{"type":"dangerFullAccess"},"approvalPolicy":"never","approvalsReviewer":"user"});
    assert!(confirmed_policy(&full, Some("read-only")).is_err());
    assert!(confirmed_policy(&json!({}), Some("full")).is_err());
    assert_eq!(confirmed_policy(&full, Some("full")).unwrap()["approvalPolicy"], "never");
    let auto = json!({"sandbox":{"type":"workspaceWrite","writableRoots":["demo"]},"approvalPolicy":"on-request","approvalsReviewer":"auto_review"});
    assert!(confirmed_policy(&auto, Some("on-request")).is_err());
    assert_eq!(confirmed_policy(&auto, Some("auto")).unwrap()["sandboxPolicy"], auto["sandbox"]);
}

#[tokio::test]
async fn codex_permission_mismatch_blocks_turn_before_dispatch() {
    for (field, wrong) in [
        ("sandbox", json!({"type":"dangerFullAccess"})),
        ("approvalPolicy", json!("never")),
        ("approvalsReviewer", json!("auto_review")),
    ] {
        for original in [None, Some("existing".to_owned())] {
            let mut native = original.clone();
            let mut result = json!({
                "thread": {"id": "unexpected"},
                "sandbox": {"type": "readOnly"},
                "approvalPolicy": "on-request",
                "approvalsReviewer": "user",
            });
            result[field] = wrong.clone();
            let input = format!("{}\n{}\n", json!({"id":1,"result":{}}), json!({"id":2,"result":result}));
            let mut output = Vec::new();
            let (_stop, rx) = oneshot::channel();
            let (_approval, arx) = mpsc::channel(1);
            let error = exchange(
                "codex",
                Path::new("demo"),
                &mut native,
                ("hello", &json!({"mode":"read-only"})),
                rx,
                arx,
                |event| panic!("unexpected event for {field}: {event}"),
                (&mut output, input.as_bytes()),
            ).await.unwrap_err();
            assert!(error.starts_with("[CREEL_ERR:PERMISSION_MISMATCH]"), "{field}: {error}");
            assert_eq!(native, original);
            let session = if original.is_some() { "thread/resume" } else { "thread/start" };
            let methods: Vec<_> = String::from_utf8(output).unwrap().lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap()["method"].clone())
                .collect();
            assert_eq!(methods, ["initialize", "initialized", session], "{field}");
        }
    }
}

#[test]
fn acp_ask_question_formats_questions_and_preserves_output() {
    let input_only = json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "ask-1",
        "name": "ask_question",
        "kind": "other",
        "status": "failed",
        "title": "Run ask_question",
        "rawInput": {
            "questions": [
                {
                    "question": "目标目录？",
                    "options": ["posts/2026/", "drafts/"]
                },
                {
                    "question": "文章标题？",
                    "options": ["导论"]
                }
            ]
        }
    });
    let mut replay = history::AgyReplay::new();
    replay.push(&json!({
        "sessionUpdate": "user_message_chunk",
        "content": {"type": "text", "text": "创建文章"}
    }));
    replay.push(&input_only);
    let loaded = replay.finish(&json!({}));
    let block = &loaded["turns"][0]["blocks"][0];
    assert_eq!(
        block["detail"].as_str().unwrap(),
        "1. 目标目录？\n  - posts/2026/\n  - drafts/\n\n2. 文章标题？\n  - 导论"
    );

    let with_output = json!({
        "method": "session/update",
        "params": {
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "ask-2",
                "name": "ask_question",
                "kind": "other",
                "status": "completed",
                "title": "Run ask_question",
                "rawInput": {
                    "questions": [{ "question": "继续吗？", "options": ["是", "否"] }]
                },
                "rawOutput": "是"
            }
        }
    });
    let ev = activity(&with_output).unwrap();
    assert_eq!(
        ev["activity"]["detail"].as_str().unwrap(),
        "1. 继续吗？\n  - 是\n  - 否\n\n\"是\""
    );
}

#[tokio::test]
async fn agy_missing_model_config_returns_coded_error_and_leaves_native_unbound() {
    let frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"sessionId":"empty-sess"}}),
        json!({"id":5,"error":{"code":-32602,"message":"Unknown model ID: gemini-helium"}}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let mut native = None;
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let err = exchange(
        "agy",
        Path::new("demo"),
        &mut native,
        ("hello", &json!({"model":"gemini-helium","effort":"high"})),
        rx,
        arx,
        |_| Ok(()),
        (&mut output, input.as_bytes()),
    )
    .await
    .unwrap_err();
    assert!(
        err.starts_with("[CREEL_ERR:CLI_MODEL_CONFIG_UNAVAILABLE:agy]"),
        "unexpected err: {err}"
    );
    assert_eq!(native, None, "must not bind orphan session when config fails");
}

#[tokio::test]
async fn agy_present_model_config_preserves_rpc_error_and_leaves_native_unbound() {
    let frames = [
        json!({"id":1,"result":{}}),
        json!({
            "id":2,
            "result":{
                "sessionId":"demo",
                "configOptions":[
                    {"id":"model","currentValue":"gemini-4-neon","options":[{"value":"gemini-4-neon"}]}
                ]
            }
        }),
        json!({"id":5,"error":{"code":-32602,"message":"Unknown model ID: retired-model"}}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let mut native = None;
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let err = exchange(
        "agy",
        Path::new("demo"),
        &mut native,
        ("hello", &json!({"model":"retired-model"})),
        rx,
        arx,
        |_| Ok(()),
        (&mut output, input.as_bytes()),
    )
    .await
    .unwrap_err();
    assert_eq!(err, "Unknown model ID: retired-model");
    assert_eq!(native, None);
}

#[tokio::test]
async fn agy_reused_stream_skips_initialize_and_ignores_stale_frames() {
    let frames = [
        // 延迟到达的旧会话通知与旧响应应被安全忽略。
        json!({"method":"session/update","params":{"sessionId":"old-sid","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"stale"}}}}),
        json!({"id":9,"result":{}}),
        json!({
            "id":10,
            "result":{
                "sessionId":"fresh-sid",
                "configOptions":[
                    {"id":"model","currentValue":"gemini-4-neon","options":[{"value":"gemini-4-neon"},{"value":"gemini-helium"}]},
                    {"id":"thought_level","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}
                ]
            }
        }),
        json!({"id":11,"result":{"configOptions":[{"id":"model","currentValue":"gemini-helium"}]}}),
        json!({"id":12,"result":{"configOptions":[{"id":"thought_level","currentValue":"low"}]}}),
        json!({"method":"session/update","params":{"sessionId":"old-sid","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"should-ignore"}}}}),
        json!({"method":"session/update","params":{"sessionId":"fresh-sid","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"real-reply"}}}}),
        json!({"id":13,"result":{"stopReason":"end_turn"}}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let mut native = None;
    let events = std::sync::Mutex::new(Vec::<Value>::new());
    let (res, sent, next_seq) = acp_runtime::exchange_reused_for_test(
        "agy",
        Path::new("demo"),
        &mut native,
        ("hi", &json!({"model":"gemini-helium","effort":"low"})),
        10,
        |ev| {
            events.lock().unwrap().push(ev);
            Ok(())
        },
        (&mut output, input.as_bytes()),
    )
    .await;
    assert_eq!(res.unwrap(), RunOutcome::Completed);
    assert!(sent);
    assert_eq!(next_seq, 14);
    assert_eq!(native.as_deref(), Some("fresh-sid"));
    let calls: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0]["id"], 10);
    assert_eq!(calls[0]["method"], "session/new");
    assert_eq!(calls[1]["id"], 11);
    assert_eq!(calls[1]["method"], "session/set_config_option");
    assert_eq!(calls[2]["id"], 12);
    assert_eq!(calls[2]["method"], "session/set_config_option");
    assert_eq!(calls[3]["id"], 13);
    assert_eq!(calls[3]["method"], "session/prompt");
    let deltas: Vec<String> = events
        .into_inner()
        .unwrap()
        .into_iter()
        .filter_map(|e| e["delta"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(deltas, vec!["real-reply"]);
}

#[tokio::test]
async fn acp_catalog_filters_stale_session_commands_and_requires_models_when_configured() {
    // 1. require_models = true 且 session/new 缺少 configOptions 时应返回编码错误，不静默返回空模型列表。
    let empty_frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"sessionId":"s-empty"}}),
    ];
    let empty_in = empty_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    let err = models::query_acp_catalog(
        Path::new("demo"),
        None,
        models::AcpCatalogOptions {
            enrich_agy_skills: false,
            builtin_agy_modes: true,
            require_models: true,
            commands_wait_ms: None,
        },
        (&mut out, empty_in.as_bytes()),
    )
    .await
    .unwrap_err();
    assert!(
        err.starts_with("[CREEL_ERR:CLI_MODEL_CONFIG_UNAVAILABLE:agy]"),
        "unexpected err: {err}"
    );

    // 2. 来自旧会话的 available_commands_update 不应混入当前会话的命令列表。
    let cmd_frames = [
        json!({"id":1,"result":{}}),
        json!({"method":"session/update","params":{"sessionId":"old-sid","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"stale-cmd","description":"from old"}]}}}),
        json!({
            "id":2,
            "result":{
                "sessionId":"cur-sid",
                "configOptions":[
                    {"id":"model","currentValue":"m1","options":[{"value":"m1","name":"M1"}]},
                    {"id":"thought_level","currentValue":"low","options":[{"value":"low"}]}
                ]
            }
        }),
        json!({"method":"session/update","params":{"sessionId":"cur-sid","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"fresh-cmd","description":"from cur"}]}}}),
    ];
    let cmd_in = cmd_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut out2 = Vec::new();
    let catalog = models::query_acp_catalog(
        Path::new("demo"),
        None,
        models::AcpCatalogOptions {
            enrich_agy_skills: false,
            builtin_agy_modes: true,
            require_models: true,
            commands_wait_ms: None,
        },
        (&mut out2, cmd_in.as_bytes()),
    )
    .await
    .unwrap();
    let names: Vec<&str> = catalog["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, vec!["fresh-cmd"]);
}

#[tokio::test]
async fn codex_ignores_empty_model_and_effort_strings() {
    let frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"thread":{"id":"t1"},"sandbox":{"type":"readOnly"},"approvalPolicy":"on-request","approvalsReviewer":"user"}}),
        json!({"id":3,"result":{"turn":{"id":"turn-1"}}}),
        json!({"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn-1","status":"completed"}}}),
    ];
    let input = frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    let mut native = None;
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let outcome = exchange(
        "codex",
        Path::new("demo"),
        &mut native,
        ("hello", &json!({"model":"","effort":"","mode":"read-only"})),
        rx,
        arx,
        |_| Ok(()),
        (&mut output, input.as_bytes()),
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    let calls: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let turn_start = calls.iter().find(|c| c["method"] == "turn/start").unwrap();
    assert!(turn_start["params"].get("model").is_none());
    assert!(turn_start["params"].get("effort").is_none());
}

#[tokio::test]
async fn pre_prompt_failure_does_not_commit_empty_native_session() {
    // 1. ACP 新建会话：session/new 成功但 set_config_option 失败，不得触发 on_sent 也不得提交空 sessionId。
    let acp_frames = [
        json!({"id":1,"result":{}}),
        json!({
            "id":2,
            "result":{
                "sessionId":"empty-acp-sid",
                "configOptions":[{"id":"model","currentValue":"gemini-4-neon","options":[{"value":"gemini-4-neon"}]}]
            }
        }),
        json!({"id":5,"error":{"message":"Unknown model ID: gemini-helium"}}),
    ];
    let acp_in = acp_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut acp_out = Vec::new();
    let mut acp_native = None;
    let (_tx, rx) = oneshot::channel();
    let (_atx, arx) = mpsc::channel(4);
    let err = exchange(
        "agy",
        Path::new("demo"),
        &mut acp_native,
        ("hello", &json!({"model":"gemini-helium"})),
        rx,
        arx,
        |_| Ok(()),
        (&mut acp_out, acp_in.as_bytes()),
    )
    .await
    .unwrap_err();
    assert!(err.contains("Unknown model ID: gemini-helium"), "unexpected: {err}");
    assert!(acp_native.is_none());
    assert!(!String::from_utf8(acp_out).unwrap().contains("session/prompt"));

    // 2. ACP 续聊失败：保留已有 nativeId，不触发 on_sent。
    let existing = Some("existing-acp-sid".to_owned());
    let mut on_sent_called = false;
    let mut resume_out = Vec::new();
    let (_tx2, rx2) = oneshot::channel();
    let (_atx2, arx2) = mpsc::channel(4);
    let (_stx2, srx2) = mpsc::channel(1);
    let resume_err = exchange_with_images(
        "agy",
        Path::new("demo"),
        existing.as_deref(),
        ("follow up", &json!({"model":"gemini-helium"})),
        &[],
        rx2,
        arx2,
        srx2,
        |_| {
            on_sent_called = true;
        },
        |_| Ok(()),
        (&mut resume_out, acp_in.as_bytes()),
    )
    .await
    .unwrap_err();
    assert!(resume_err.contains("Unknown model ID: gemini-helium"));
    assert!(!on_sent_called);
    assert_eq!(existing.as_deref(), Some("existing-acp-sid"));

    // 3. Codex 新建线程：策略校验在 turn/start 前失败，不得提交空 threadId。
    let codex_frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"thread":{"id":"empty-codex-tid"},"sandbox":{"type":"dangerFullAccess"},"approvalPolicy":"never","approvalsReviewer":"user"}}),
    ];
    let codex_in = codex_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut codex_out = Vec::new();
    let mut codex_native = None;
    let (_tx3, rx3) = oneshot::channel();
    let (_atx3, arx3) = mpsc::channel(4);
    let codex_err = exchange(
        "codex",
        Path::new("demo"),
        &mut codex_native,
        ("hello", &json!({"mode":"read-only"})),
        rx3,
        arx3,
        |_| Ok(()),
        (&mut codex_out, codex_in.as_bytes()),
    )
    .await
    .unwrap_err();
    assert!(!codex_err.is_empty());
    assert!(codex_native.is_none());
    assert!(!String::from_utf8(codex_out).unwrap().contains("turn/start"));
}

#[tokio::test]
async fn agy_pooled_retry_recovers_from_missing_config_even_without_choice_model() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    // choice 不指定 model/effort 时，若 attempt 0 的 session/new 缺少 configOptions（冷启动中毒），
    // 也必须立即识别为 CLI_MODEL_CONFIG_UNAVAILABLE、跳过 prompt、丢弃中毒进程并在 attempt 1 自动恢复。
    let attempt0_frames = [json!({"id":2,"result":{"sessionId":"poisoned-sid"}})];
    let attempt1_frames = [
        json!({
            "id":2,
            "result":{
                "sessionId":"healthy-sid",
                "configOptions":[{"id":"model","currentValue":"gemini-4-neon","options":[{"value":"gemini-4-neon"}]}]
            }
        }),
        json!({"method":"session/update","params":{"sessionId":"healthy-sid","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"recovered"}}}}),
        json!({"id":3,"result":{"stopReason":"end_turn"}}),
    ];
    let in0 = attempt0_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let in1 = attempt1_frames
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_clone = attempts.clone();
    let (_tx, rx) = oneshot::channel();
    let events = std::sync::Mutex::new(Vec::<Value>::new());

    let (res, committed, released) = acp_runtime::run_pooled_retry_for_test(
        "agy",
        Path::new("demo"),
        None,
        ("hello", &json!({})),
        rx,
        |ev| {
            events.lock().unwrap().push(ev);
            Ok(())
        },
        move |attempt| {
            let attempts = attempts_clone.clone();
            let payload = if attempt == 0 {
                in0.clone()
            } else {
                in1.clone()
            };
            async move {
                attempts.fetch_add(1, Ordering::SeqCst);
                Ok((
                    Vec::<u8>::new(),
                    std::io::Cursor::new(payload.into_bytes()),
                    2u64,
                    false,
                ))
            }
        },
    )
    .await;

    assert_eq!(res.unwrap(), RunOutcome::Completed);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(committed.as_deref(), Some("healthy-sid"));
    assert_eq!(released, vec![(4, Some("healthy-sid".to_owned()))]);
    let deltas: Vec<String> = events
        .into_inner()
        .unwrap()
        .into_iter()
        .filter_map(|e| e["delta"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(deltas, vec!["recovered"]);
}

#[tokio::test]
async fn agy_pooled_retry_honors_stop_during_acquire_and_on_error() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    // 1. acquire 等待期间收到停止信号，应立即返回 Stopped 而不阻塞。
    let (tx1, rx1) = oneshot::channel();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let _ = tx1.send(());
    });
    let (res1, committed1, released1) = tokio::time::timeout(
        Duration::from_secs(2),
        acp_runtime::run_pooled_retry_for_test(
            "agy",
            Path::new("demo"),
            None,
            ("hello", &json!({})),
            rx1,
            |_| Ok(()),
            |_attempt| async move {
                std::future::pending::<
                    Result<(Vec<u8>, std::io::Cursor<Vec<u8>>, u64, bool)>,
                >()
                .await
            },
        ),
    )
    .await
    .expect("stop during acquire must not hang");
    assert_eq!(res1.unwrap(), RunOutcome::Stopped);
    assert!(committed1.is_none());
    assert!(released1.is_empty());

    // 2. attempt 0 断连的同时已有停止信号，应直接返回 Stopped 且不再发起 attempt 1 重试。
    let (tx2, rx2) = oneshot::channel();
    let tx2 = Arc::new(std::sync::Mutex::new(Some(tx2)));
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_clone = attempts.clone();
    let (res2, committed2, released2) = acp_runtime::run_pooled_retry_for_test(
        "agy",
        Path::new("demo"),
        None,
        ("hello", &json!({})),
        rx2,
        |_| Ok(()),
        move |_attempt| {
            let tx2 = tx2.clone();
            let attempts = attempts_clone.clone();
            async move {
                attempts.fetch_add(1, Ordering::SeqCst);
                // 模拟借出旧进程后立刻遇到 EOF，同时用户点了停止。
                if let Some(sender) = tx2.lock().unwrap().take() {
                    let _ = sender.send(());
                }
                Ok((
                    Vec::<u8>::new(),
                    std::io::Cursor::new(Vec::<u8>::new()),
                    2u64,
                    true,
                ))
            }
        },
    )
    .await;
    assert_eq!(res2.unwrap(), RunOutcome::Stopped);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert!(committed2.is_none());
    assert!(released2.is_empty());
}

#[tokio::test]
async fn agy_catalog_waits_for_delayed_available_commands_update() {
    use tokio::io::AsyncWriteExt;

    let (client_write, server_read) = tokio::io::duplex(4096);
    let (mut server_write, client_read) = tokio::io::duplex(4096);

    let server = tokio::spawn(async move {
        let mut lines = BufReader::new(server_read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let req: Value = serde_json::from_str(&line).unwrap();
            let id = req["id"].clone();
            match req["method"].as_str() {
                Some("initialize") => {
                    let resp = json!({"id": id, "result": {}}).to_string() + "\n";
                    server_write.write_all(resp.as_bytes()).await.unwrap();
                }
                Some("session/new") => {
                    let resp = json!({
                        "id": id,
                        "result": {
                            "sessionId": "cur-sid",
                            "configOptions": [
                                {
                                    "id": "model",
                                    "currentValue": "m1",
                                    "options": [
                                        {"value": "m1", "name": "Model 1"},
                                        {"value": "m2", "name": "Model 2"}
                                    ]
                                },
                                {
                                    "id": "thought_level",
                                    "currentValue": "high",
                                    "options": [{"value": "low"}, {"value": "high"}]
                                }
                            ]
                        }
                    })
                    .to_string()
                        + "\n";
                    server_write.write_all(resp.as_bytes()).await.unwrap();
                }
                Some("session/set_config_option") => {
                    let resp = json!({
                        "id": id,
                        "result": {
                            "configOptions": [
                                {
                                    "id": "model",
                                    "currentValue": "m2",
                                    "options": [
                                        {"value": "m1", "name": "Model 1"},
                                        {"value": "m2", "name": "Model 2"}
                                    ]
                                },
                                {
                                    "id": "thought_level",
                                    "currentValue": "medium",
                                    "options": [{"value": "low"}, {"value": "medium"}]
                                }
                            ]
                        }
                    })
                    .to_string()
                        + "\n";
                    server_write.write_all(resp.as_bytes()).await.unwrap();

                    // 模拟 agy 1.6.6：set_config_option 循环结束 350ms 后才到达，
                    // 且先混入一条旧会话的迟到通知，再送达当前会话的命令列表。
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    let stale_notify = json!({
                        "method": "session/update",
                        "params": {
                            "sessionId": "old-sid",
                            "update": {
                                "sessionUpdate": "available_commands_update",
                                "availableCommands": [{"name": "stale-cmd", "description": "old"}]
                            }
                        }
                    })
                    .to_string()
                        + "\n";
                    let fresh_notify = json!({
                        "method": "session/update",
                        "params": {
                            "sessionId": "cur-sid",
                            "update": {
                                "sessionUpdate": "available_commands_update",
                                "availableCommands": [
                                    {"name": "plan", "description": "Plan first"},
                                    {"name": "code-review", "description": "Review code"}
                                ]
                            }
                        }
                    })
                    .to_string()
                        + "\n";
                    let _ = server_write.write_all(stale_notify.as_bytes()).await;
                    let _ = server_write.write_all(fresh_notify.as_bytes()).await;
                    // 故意保持管道打开一小段时间，确认客户端命中后立即 break 而非等满 2000ms。
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    break;
                }
                _ => {}
            }
        }
    });

    let started = std::time::Instant::now();
    let catalog = models::query_acp_catalog(
        Path::new("demo"),
        None,
        models::AcpCatalogOptions {
            enrich_agy_skills: false,
            builtin_agy_modes: true,
            require_models: true,
            commands_wait_ms: Some(models::AGY_COMMANDS_WAIT_MS),
        },
        (client_write, client_read),
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    server.abort();

    let names: Vec<&str> = catalog["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, vec!["plan", "code-review"]);
    assert!(
        elapsed < Duration::from_millis(1500),
        "expected early break once commands arrived, took {elapsed:?}"
    );
}

#[tokio::test]
async fn custom_acp_catalog_keeps_short_commands_wait_window() {
    use tokio::io::AsyncWriteExt;

    let (client_write, server_read) = tokio::io::duplex(4096);
    let (mut server_write, client_read) = tokio::io::duplex(4096);

    let server = tokio::spawn(async move {
        let mut lines = BufReader::new(server_read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let req: Value = serde_json::from_str(&line).unwrap();
            let id = req["id"].clone();
            match req["method"].as_str() {
                Some("initialize") => {
                    let resp = json!({"id": id, "result": {}}).to_string() + "\n";
                    server_write.write_all(resp.as_bytes()).await.unwrap();
                }
                Some("session/new") => {
                    let resp = json!({
                        "id": id,
                        "result": {
                            "sessionId": "ext-sid",
                            "configOptions": [
                                {
                                    "id": "model",
                                    "currentValue": "m1",
                                    "options": [{"value": "m1", "name": "Model 1"}]
                                }
                            ]
                        }
                    })
                    .to_string()
                        + "\n";
                    server_write.write_all(resp.as_bytes()).await.unwrap();
                    // 模拟不推送（或极晚推送）available_commands_update 的外部 ACP：保持管道开启。
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    break;
                }
                _ => {}
            }
        }
    });

    let started = std::time::Instant::now();
    let catalog = models::query_acp_catalog(
        Path::new("demo"),
        None,
        models::AcpCatalogOptions::default(),
        (client_write, client_read),
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    server.abort();

    assert!(catalog["commands"].as_array().unwrap().is_empty());
    assert!(
        elapsed < Duration::from_millis(800),
        "custom ACP must keep short wait window, took {elapsed:?}"
    );
}

#[tokio::test]
async fn agy_catalog_empty_commands_marked_stale_and_nonempty_is_fresh() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let cache = models::ModelCache::default();
    let empty_cmds = json!({
        "models": [{"value": "m1", "name": "M1", "levels": [{"value": "high"}], "effort": "high"}],
        "model": "m1",
        "levels": [{"value": "high"}],
        "effort": "high",
        "commands": []
    });
    cache.store("agy", "proj-a", &empty_cmds, now);
    let stale_hit = cache
        .get("agy", Path::new("proj-a"), "proj-a", None, false, None)
        .await
        .unwrap();
    assert_eq!(stale_hit["stale"], true);

    // 非 Agy 适配器（如 codex 在无本地 Skill 时）允许 commands 为空，不应被判为过期。
    cache.store("codex", "proj-a", &empty_cmds, now);
    let codex_hit = cache
        .get("codex", Path::new("proj-a"), "proj-a", None, false, None)
        .await
        .unwrap();
    assert!(codex_hit.get("stale").is_none());

    let populated = json!({
        "models": [{"value": "m1", "name": "M1", "levels": [{"value": "high"}], "effort": "high"}],
        "model": "m1",
        "levels": [{"value": "high"}],
        "effort": "high",
        "commands": [{"name": "plan", "description": "Plan", "kind": "command", "source": "protocol"}]
    });
    cache.store("agy", "proj-a", &populated, now);
    let fresh_hit = cache
        .get("agy", Path::new("proj-a"), "proj-a", None, false, None)
        .await
        .unwrap();
    assert!(fresh_hit.get("stale").is_none());
    assert_eq!(fresh_hit["commands"].as_array().unwrap().len(), 1);
}

#[test]
fn codex_image_generation_allowlists_saved_path_on_live_and_replay() {
    let dir = std::env::temp_dir().join(format!(
        "creel-img-allowlist-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let allowed_live = dir.join("live.png");
    let allowed_replay = dir.join("replay.png");
    let blocked = dir.join("blocked.png");
    let png = [
        0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H',
        b'D', b'R',
    ];
    std::fs::write(&allowed_live, png).unwrap();
    std::fs::write(&allowed_replay, png).unwrap();
    std::fs::write(&blocked, png).unwrap();

    // 未登记路径必须仍被拒绝。
    let err = crate::fs::read_image_external(&blocked.to_string_lossy()).unwrap_err();
    assert!(err.contains("not allowed"), "unexpected err: {err}");

    // 实时 item/completed 登记 savedPath 并产出不含 base64 result 的 imageGeneration activity。
    let live_ev = json!({
        "method": "item/completed",
        "params": {
            "item": {
                "type": "imageGeneration",
                "id": "exec-live",
                "status": "completed",
                "savedPath": allowed_live.to_string_lossy(),
                "result": "base64-should-not-leak",
                "startedAtMs": 1000,
                "completedAtMs": 5500
            }
        }
    });
    let live_act = activity(&live_ev).expect("imageGeneration should emit activity");
    assert_eq!(live_act["activity"]["kind"], "imageGeneration");
    assert_eq!(live_act["activity"]["duration"], 4500);
    assert_eq!(
        live_act["activity"]["imagePath"],
        allowed_live.to_string_lossy().as_ref()
    );
    assert!(!live_act.to_string().contains("base64-should-not-leak"));
    let read_live = crate::fs::read_image_external(&allowed_live.to_string_lossy()).unwrap();
    assert_eq!(read_live["mime"], "image/png");

    // 历史回放 thread/read 也必须登记 savedPath 并保留 imagePath。
    let thread = json!({
        "thread": {
            "turns": [{
                "id": "t1",
                "status": "completed",
                "items": [{
                    "type": "imageGeneration",
                    "id": "exec-replay",
                    "status": "completed",
                    "savedPath": allowed_replay.to_string_lossy(),
                    "result": "base64-should-not-leak",
                    "startedAtMs": 2000,
                    "completedAtMs": 4000
                }]
            }]
        }
    });
    let replayed = history::parse_codex_thread(&thread);
    let block = &replayed["turns"][0]["blocks"][0];
    assert_eq!(block["kind"], "imageGeneration");
    assert_eq!(block["duration"], 2000);
    assert_eq!(
        block["imagePath"],
        allowed_replay.to_string_lossy().as_ref()
    );
    assert!(!replayed.to_string().contains("base64-should-not-leak"));
    let read_replay = crate::fs::read_image_external(&allowed_replay.to_string_lossy()).unwrap();
    assert_eq!(read_replay["mime"], "image/png");

    // 再次确认无关文件仍被拦截。
    assert!(crate::fs::read_image_external(&blocked.to_string_lossy()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
