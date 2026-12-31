import { expect, test } from "bun:test";
import {
  applyManagedSnapshot,
  confirmQueuedRequest,
  mergeRemoteSessions,
  receiveManagedEvent,
  shouldLoadChatHistory,
} from "../src/chat";
import {
  canSendManaged,
  createSyncState,
  deriveManagedChatStatus,
  hasActiveBackgroundTasks,
  hasManagedWork,
  latestControl,
  onEnvelope,
  onRecoverySnapshot,
} from "../src/runtimeControl";
import snapshot from "./runtime-control.json";

test("重新订阅时按绑定恢复后台任务，不接受旧快照或其他会话", () => {
  const { binding } = snapshot;
  const restored = latestControl(binding, undefined, snapshot);
  expect(Object.keys(restored.control.tasks)).toHaveLength(3);
  expect(restored.control.approvals.permission).toEqual({ task: "a" });
  const newer = {
    ...snapshot,
    revision: 12,
    control: { ...snapshot.control, foreground: "auto" },
  };
  expect(latestControl(binding, restored, newer)).toBe(newer);
  expect(latestControl(binding, newer, restored)).toBe(newer);
  expect(latestControl(binding, newer, { ...newer })).toBe(newer);
  for (const other of [
    { ...binding, generation: "new" },
    { ...binding, sessionId: "other" },
  ]) {
    expect(latestControl(other, newer, snapshot)).toBeUndefined();
    const first = { ...snapshot, binding: other, revision: 0 };
    expect(latestControl(other, newer, first)).toBe(first);
    expect(latestControl(other, first, newer)).toBe(first);
  }
});

test("M2b 订阅同步机：先缓冲后快照重放、丢弃重复序号并检测缺口与缓冲溢出", () => {
  const binding = { sessionId: "chat", generation: "inst-1" };
  let sync = createSyncState(true);

  // 同步中先到达 seq=3（旧于快照）、seq=5（快照之后）和跨代噪声。
  sync = onEnvelope(sync, {
    binding,
    seq: 3,
    kind: "turnDelta",
    turnId: "t1",
    payload: { delta: "old" },
  }).state;
  sync = onEnvelope(sync, {
    binding,
    seq: 5,
    kind: "turnDelta",
    turnId: "t1",
    payload: { delta: "after-snap" },
  }).state;
  sync = onEnvelope(sync, {
    binding: { sessionId: "chat", generation: "inst-stale" },
    seq: 5,
    kind: "turnDelta",
    turnId: "t1",
    payload: { delta: "stale" },
  }).state;

  const recovered = onRecoverySnapshot(sync, {
    binding,
    eventSeq: 4,
    control: snapshot,
    agent: "zcode-desktop",
    project: 0,
    turns: [],
  });
  expect(recovered.needsResync).toBe(false);
  expect(recovered.apply).toHaveLength(1);
  expect(recovered.apply[0].seq).toBe(5);
  expect(recovered.state.lastSeq).toBe(5);
  sync = recovered.state;

  // 重复序号和跨代事件被忽略。
  expect(
    onEnvelope(sync, {
      binding,
      seq: 5,
      kind: "turnDelta",
      turnId: "t1",
      payload: { delta: "dup" },
    }).apply,
  ).toHaveLength(0);
  expect(
    onEnvelope(sync, {
      binding: { sessionId: "chat", generation: "inst-old" },
      seq: 6,
      kind: "turnDelta",
      turnId: "t1",
      payload: { delta: "wrong-gen" },
    }).apply,
  ).toHaveLength(0);

  // 序号跳号（5 -> 7）触发 needsResync。
  const gapRes = onEnvelope(sync, {
    binding,
    seq: 7,
    kind: "turnDelta",
    turnId: "t1",
    payload: { delta: "gap" },
  });
  expect(gapRes.needsResync).toBe(true);
  expect(gapRes.apply).toHaveLength(0);

  // 缓冲溢出标记在应用快照后也会请求重同步。
  let overflowSync = createSyncState(true);
  overflowSync = onEnvelope(
    overflowSync,
    { binding, seq: 1, kind: "turnDelta", turnId: "t1", payload: {} },
    1,
  ).state;
  overflowSync = onEnvelope(
    overflowSync,
    { binding, seq: 2, kind: "turnDelta", turnId: "t1", payload: {} },
    1,
  ).state;
  expect(overflowSync.overflowed).toBe(true);
  const afterOverflow = onRecoverySnapshot(overflowSync, {
    binding,
    eventSeq: 1,
    control: snapshot,
    agent: "zcode-desktop",
    project: 0,
    turns: [],
  });
  expect(afterOverflow.needsResync).toBe(true);
});

test("M2b 受管事件归约：主轮结束保留后台任务与跨轮审批、追问回写原轮、自动轮无伪造气泡与迟到终态隔离", () => {
  const binding = { sessionId: "chat-1", generation: "inst-1" };
  const project = { id: 0, path: "D:\\demo\\repo" };
  let chats = applyManagedSnapshot(
    [],
    {
      binding,
      eventSeq: 8,
      control: {
        ...snapshot,
        binding,
      },
      agent: "zcode-desktop",
      project: 0,
      nativeId: "sess-1",
      turns: [
        {
          turnId: "first",
          requestId: "q",
          autoTurn: false,
          question: "派发三个后台审查者",
          reply: "已派发后台审查者。",
          notice: "",
          outcome: "completed",
          started: 100,
          ended: 200,
          blocks: [
            "已派发后台审查者。",
            { id: "a", kind: "subAgent", background: true, status: "in_progress" },
            { id: "b", kind: "subAgent", background: true, status: "in_progress" },
            { id: "c", kind: "subAgent", background: true, status: "in_progress" },
            {
              id: "approval:permission",
              kind: "approval",
              status: "pending",
              taskId: "a",
              approval: {
                id: "permission",
                title: "Write",
                options: [{ id: "allow_once", label: "Allow" }],
              },
            },
          ],
        },
      ],
    },
    new Map([[0, project]]),
    250,
  );

  // T02：WebView 重载恢复后 3 个后台任务保持 running、审批保持 pending、前景空闲允许追问，且不触发冷读历史。
  expect(chats).toHaveLength(1);
  expect(chats[0].status).toBe("");
  expect(canSendManaged(chats[0].runtimeControl.control)).toBe(true);
  expect(hasActiveBackgroundTasks(chats[0].runtimeControl.control)).toBe(true);
  expect(hasManagedWork(chats[0].runtimeControl.control)).toBe(true);
  expect(shouldLoadChatHistory(chats[0], true)).toBe(false);
  expect(chats[0].turns[0].blocks).toHaveLength(5);

  // T04：队列中存在带 requestId 的追问，同时原生自动轮到达（不伪造用户气泡，也不错误弹出未确认追问）。
  chats[0] = {
    ...chats[0],
    queue: [
      {
        requestId: "follow-1",
        text: "请补充性能检查",
        images: [],
        choice: {},
      },
    ],
  };
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 9,
    turnId: "auto-1",
    kind: "turnStarted",
    control: {
      binding,
      revision: 9,
      control: { ...snapshot.control, foreground: "auto-1" },
    },
    payload: { auto: true, started: 300 },
  });
  expect(chats[0].turns).toHaveLength(2);
  expect(chats[0].turns[1].autoTurn).toBe(true);
  expect(chats[0].turns[1].question).toBe("");
  expect(chats[0].queue).toHaveLength(1);
  expect(chats[0].status).toBe("generating");

  // T05：旧轮 first 的迟到 turnFinished 不能结束当前新轮 auto-1。
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 10,
    turnId: "first",
    kind: "turnFinished",
    payload: { ended: 305 },
  });
  expect(chats[0].status).toBe("generating");
  expect(chats[0].turns[1].outcome).toBeUndefined();

  // T03：旧任务 a 完成只回写原轮 first（turns[0]），不污染 auto-1，且重复终态幂等。
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 11,
    turnId: "first",
    taskId: "a",
    kind: "taskUpdated",
    control: {
      binding,
      revision: 10,
      control: {
        ...snapshot.control,
        foreground: "auto-1",
        tasks: {
          ...snapshot.control.tasks,
          a: { turnId: "first", status: "completed" },
        },
        approvals: {},
      },
    },
    payload: {
      activity: {
        id: "a",
        kind: "subAgent",
        background: true,
        status: "completed",
      },
    },
  });
  expect(chats[0].turns[0].blocks[1].status).toBe("completed");
  expect(chats[0].turns[1].blocks).toHaveLength(0);

  // 重复回放旧运行中状态不得覆盖已完结的后台任务 a。
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 12,
    turnId: "first",
    taskId: "a",
    kind: "taskUpdated",
    payload: {
      activity: {
        id: "a",
        kind: "subAgent",
        background: true,
        status: "in_progress",
      },
    },
  });
  expect(chats[0].turns[0].blocks[1].status).toBe("completed");

  // T04：请求受理未知时暂停队列不自动重发，确认 accepted 后按 requestId 精确出队。
  const unknownPaused = confirmQueuedRequest(chats[0], "follow-1", "unknown");
  expect(unknownPaused.queue).toHaveLength(1);
  expect(unknownPaused.queuePaused).toBe(true);
  const acceptedDequeued = confirmQueuedRequest(unknownPaused, "follow-1", "accepted");
  expect(acceptedDequeued.queue).toHaveLength(0);
  expect(acceptedDequeued.queuePaused).toBe(false);

  // T07：异常断连使挂起审批过期、未完成后台任务标为 unknown，并暂停队列。
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 13,
    kind: "control",
    control: {
      binding,
      revision: 11,
      control: {
        foreground: null,
        requests: { q: "accepted" },
        tasks: {
          a: { turnId: "first", status: "completed" },
          b: { turnId: "first", status: "unknown" },
          c: { turnId: "first", status: "unknown" },
        },
        approvals: {},
        disconnected: true,
      },
    },
    payload: {},
  });
  expect(chats[0].status).toBe("");
  expect(deriveManagedChatStatus(chats[0].runtimeControl.control)).toBe("");
  expect(chats[0].turns[0].blocks[1].status).toBe("completed");
  expect(chats[0].turns[0].blocks[2].status).toBe("unknown");
  expect(chats[0].turns[0].blocks[3].status).toBe("unknown");
  expect(chats[0].turns[0].blocks[4].status).toBe("expired");
  expect(chats[0].queuePaused).toBe(true);
});

test("M2b 回归：nativeId 命中保留事件路由、代次切换重同步、unknown 对账恢复、占位轮合并、消息块索引保留与审批恢复状态", () => {
  const gen1 = { sessionId: "chat-uuid-1", generation: "inst-1" };
  const gen2 = { sessionId: "chat-uuid-1", generation: "inst-2" };

  // 1. 重载后 list_sessions 先创建 native: 占位会话，随后快照按 nativeId 命中 -> 后续事件仍能准确送达且不被远端裁剪。
  const remoteOnly = mergeRemoteSessions([], [
    {
      agent: "zcode-desktop",
      nativeId: "sess-99",
      project: 0,
      cwd: "D:\\demo\\repo",
      title: "历史标题",
      updatedAt: 100,
    },
  ]);
  let chats = applyManagedSnapshot(remoteOnly, {
    binding: gen1,
    eventSeq: 2,
    control: {
      binding: gen1,
      revision: 2,
      control: {
        foreground: "t1",
        requests: { "req-1": "accepted" },
        tasks: { "job-1": { turnId: "t1", status: "unknown" } },
        approvals: { p1: { turn: "t1" } },
        disconnected: false,
      },
    },
    agent: "zcode-desktop",
    project: 0,
    cwd: "D:\\demo\\repo",
    nativeId: "sess-99",
    turns: [
      {
        turnId: "t1",
        requestId: "req-1",
        autoTurn: false,
        question: "hello",
        reply: "Hi ",
        notice: "",
        messages: { "m:msg-1": 0 },
        blocks: [
          "Hi ",
          { id: "job-1", kind: "subAgent", background: true, status: "unknown" },
          {
            id: "approval:p1",
            kind: "approval",
            status: "pending",
            approval: { id: "p1", title: "Run", options: [] },
          },
        ],
      },
    ],
  });

  // 后续按 backend sessionId 推送同 messageId 增量 -> 原地拼接到 blocks[0]，不建重复文本块。
  chats = receiveManagedEvent(chats, {
    binding: gen1,
    seq: 3,
    turnId: "t1",
    kind: "turnDelta",
    payload: { messageId: "msg-1", delta: "world!" },
  });
  expect(chats[0].turns[0].blocks).toHaveLength(3);
  expect(chats[0].turns[0].blocks[0]).toBe("Hi world!");

  // 后台任务从 unknown 对账恢复为 completed（不得把 unknown 锁死为终态）。
  chats = receiveManagedEvent(chats, {
    binding: gen1,
    seq: 4,
    turnId: "t1",
    taskId: "job-1",
    kind: "taskUpdated",
    payload: {
      activity: { id: "job-1", background: true, status: "completed" },
    },
  });
  expect(chats[0].turns[0].blocks[1].status).toBe("completed");

  // 审批结算后前台轮次从 waiting_approval 恢复为 generating。
  chats[0] = { ...chats[0], status: "waiting_approval" };
  chats = receiveManagedEvent(chats, {
    binding: gen1,
    seq: 5,
    turnId: "t1",
    approvalId: "p1",
    kind: "approvalResolved",
    control: {
      binding: gen1,
      revision: 3,
      control: {
        foreground: "t1",
        requests: { "req-1": "accepted" },
        tasks: { "job-1": { turnId: "t1", status: "completed" } },
        approvals: {},
        disconnected: false,
      },
    },
    payload: {
      approvalResolved: { id: "p1", outcome: "allowed", label: "Allow" },
    },
  });
  expect(chats[0].status).toBe("generating");

  // 仅剩后台任务（status === ""）时，远端列表刷新尚未包含该 nativeId 也不得裁剪受管会话。
  const bgChat = {
    ...chats[0],
    status: "",
    runtimeControl: {
      binding: gen1,
      revision: 4,
      control: {
        foreground: null,
        requests: {},
        tasks: { "job-2": { turnId: "t1", status: "running" } },
        approvals: {},
        disconnected: false,
      },
    },
  };
  const afterReconcile = mergeRemoteSessions([bgChat], [], {
    reconcileAgent: "zcode-desktop",
  });
  expect(afterReconcile).toHaveLength(1);

  // 占位轮次（仅有 requestId 尚无 turnId）经 applyManagedSnapshot 合并后不产生重复 Turn。
  const withPlaceholder = [
    {
      ...chats[0],
      turns: [
        ...chats[0].turns,
        { requestId: "req-2", question: "next", reply: "", notice: "" },
      ],
    },
  ];
  const mergedSnap = applyManagedSnapshot(withPlaceholder, {
    binding: gen1,
    eventSeq: 6,
    control: chats[0].runtimeControl,
    agent: "zcode-desktop",
    project: 0,
    nativeId: "sess-99",
    turns: [
      {
        turnId: "t2",
        requestId: "req-2",
        autoTurn: false,
        question: "next",
        reply: "ok",
        notice: "",
        blocks: ["ok"],
      },
    ],
  });
  expect(mergedSnap[0].turns).toHaveLength(2);
  expect(mergedSnap[0].turns[1].turnId).toBe("t2");

  // 2. 实例代次从 gen1 切换到 gen2：未见新代次触发 needsResync，完成快照切换后淘汰 gen1 噪声。
  let sync = onRecoverySnapshot(createSyncState(true), {
    binding: gen1,
    eventSeq: 5,
    control: chats[0].runtimeControl,
    agent: "zcode-desktop",
    project: 0,
    turns: [],
  }).state;
  const switchRes = onEnvelope(sync, {
    binding: gen2,
    seq: 1,
    kind: "turnStarted",
    turnId: "t3",
    payload: { question: "after reconnect" },
  });
  expect(switchRes.needsResync).toBe(true);
  sync = onRecoverySnapshot(switchRes.state, {
    binding: gen2,
    eventSeq: 1,
    control: {
      binding: gen2,
      revision: 1,
      control: {
        foreground: "t3",
        requests: {},
        tasks: {},
        approvals: {},
        disconnected: false,
      },
    },
    agent: "zcode-desktop",
    project: 0,
    turns: [],
  }).state;
  expect(sync.binding).toEqual(gen2);
  // 已淘汰的 gen1 迟到事件直接忽略，不再触发 resync 风暴。
  const staleRes = onEnvelope(sync, {
    binding: gen1,
    seq: 6,
    kind: "turnDelta",
    turnId: "t1",
    payload: { delta: "stale" },
  });
  expect(staleRes.needsResync).toBe(false);
  expect(staleRes.apply).toHaveLength(0);
});

test("M4 Codex 托管事件：steerTurnId、turnSteered、plan、stopping 保活与快照恢复", () => {
  const binding = { sessionId: "chat-codex", generation: "inst-codex-1" };
  let chats = [
    {
      id: "chat-codex",
      project: { id: 0, path: "D:/demo/repo" },
      agent: "codex",
      turns: [{ requestId: "req-1", question: "run", reply: "", notice: "" }],
      draft: "",
      status: "connecting",
      historyState: "ready",
      runtimeBinding: binding,
    },
  ];

  // turnStarted 携带 steerTurnId 并合并占位轮次
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 1,
    kind: "turnStarted",
    turnId: "turn-1",
    requestId: "req-1",
    control: {
      binding,
      revision: 1,
      control: {
        foreground: "turn-1",
        requests: { "req-1": "accepted" },
        tasks: {},
        approvals: {},
        disconnected: false,
      },
    },
    payload: { question: "run", steerTurnId: "turn-1", started: 1000 },
  });
  expect(chats[0].turns).toHaveLength(1);
  expect(chats[0].turns[0].steerTurnId).toBe("turn-1");

  // turnSteered 追加 guidance，turnActivity 写入 plan 与 anchorId
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 2,
    kind: "turnSteered",
    turnId: "turn-1",
    payload: { steered: "steer-me" },
  });
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 3,
    kind: "turnActivity",
    turnId: "turn-1",
    payload: {
      plan: {
        explanation: "steps",
        steps: [{ title: "Step A", status: "in_progress" }],
      },
    },
  });
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 4,
    kind: "turnActivity",
    turnId: "turn-1",
    payload: {
      activity: { id: "cmd-1", kind: "commandExecution", status: "in_progress" },
    },
  });
  expect(chats[0].turns[0].guidance).toEqual(["steer-me"]);
  expect(chats[0].turns[0].plan?.steps[0].anchorId).toBe("cmd-1");

  // 用户点击停止后 status="stopping"，后续 delta/activity 不得覆盖 stopping 状态
  chats = [{ ...chats[0], status: "stopping" }];
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 5,
    kind: "turnDelta",
    turnId: "turn-1",
    payload: { delta: "partial", messageId: "m1" },
  });
  expect(chats[0].status).toBe("stopping");

  // turnFinished 收口进行中 plan 步骤并允许 interrupt 队列续发
  chats = [
    {
      ...chats[0],
      queue: [
        {
          text: "jump-now",
          images: [],
          choice: {},
          interrupt: true,
        },
      ],
    },
  ];
  chats = receiveManagedEvent(chats, {
    binding,
    seq: 6,
    kind: "turnFinished",
    turnId: "turn-1",
    control: {
      binding,
      revision: 2,
      control: {
        foreground: null,
        requests: { "req-1": "accepted" },
        tasks: {},
        approvals: {},
        disconnected: false,
      },
    },
    payload: { stopped: true, ended: 2000 },
  });
  expect(chats[0].status).toBe("");
  expect(chats[0].queuePaused).toBe(false);
  expect(chats[0].turns[0].plan?.steps[0].status).toBe("stopped");

  // WebView 重载快照完整恢复 steerTurnId、guidance、plan、memoryReferences 与 contextCompacted
  const restored = applyManagedSnapshot([], {
    binding,
    eventSeq: 6,
    control: chats[0].runtimeControl,
    agent: "codex",
    project: 0,
    cwd: "D:/demo/repo",
    nativeId: "th-codex-1",
    contextUsage: { usedTokens: 1200, compacted: true, updatedAt: 1500 },
    turns: [
      {
        turnId: "turn-1",
        requestId: "req-1",
        autoTurn: false,
        steerTurnId: "turn-1",
        guidance: ["steer-me"],
        question: "run",
        reply: "partial",
        notice: "",
        plan: { steps: [{ title: "Step A", status: "stopped", anchorId: "cmd-1" }] },
        memoryReferences: [{ location: "a.rs:1-2", note: "ref" }],
        blocks: ["partial"],
      },
    ],
  });
  expect(restored[0].turns[0].steerTurnId).toBe("turn-1");
  expect(restored[0].turns[0].guidance).toEqual(["steer-me"]);
  expect(restored[0].turns[0].plan?.steps[0].anchorId).toBe("cmd-1");
  expect(restored[0].turns[0].memoryReferences).toHaveLength(1);
  expect(restored[0].contextUsage?.compacted).toBe(true);

  // waiting_approval 不被后续 delta/activity 覆盖；reasoning 结束且无其他工具运行时回落 generating
  const waitBind = { sessionId: "chat-wait", generation: "inst-codex-1" };
  let waitChats = [
    {
      id: "chat-wait",
      project: { id: 0, path: "D:/demo/repo" },
      agent: "codex",
      turns: [],
      draft: "",
      status: "connecting",
      historyState: "ready",
      runtimeBinding: waitBind,
    },
  ];
  waitChats = receiveManagedEvent(waitChats, {
    binding: waitBind,
    seq: 1,
    kind: "turnStarted",
    turnId: "tw1",
    payload: { question: "q" },
  });
  waitChats = receiveManagedEvent(waitChats, {
    binding: waitBind,
    seq: 2,
    kind: "turnActivity",
    turnId: "tw1",
    payload: { activity: { id: "r1", kind: "reasoning", status: "in_progress" } },
  });
  expect(waitChats[0].status).toBe("thinking");
  waitChats = receiveManagedEvent(waitChats, {
    binding: waitBind,
    seq: 3,
    kind: "turnActivity",
    turnId: "tw1",
    payload: { activity: { id: "r1", kind: "reasoning", status: "completed" } },
  });
  expect(waitChats[0].status).toBe("generating");
  waitChats = receiveManagedEvent(waitChats, {
    binding: waitBind,
    seq: 4,
    kind: "approvalRequested",
    turnId: "tw1",
    approvalId: "a1",
    payload: {
      approval: { id: "a1", title: "Allow cmd", options: [{ id: "accept", label: "Allow" }] },
    },
  });
  expect(waitChats[0].status).toBe("waiting_approval");
  waitChats = receiveManagedEvent(waitChats, {
    binding: waitBind,
    seq: 5,
    kind: "turnDelta",
    turnId: "tw1",
    payload: { delta: "still waiting" },
  });
  expect(waitChats[0].status).toBe("waiting_approval");
});
