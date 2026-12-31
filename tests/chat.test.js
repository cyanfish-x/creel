import { expect, test } from "bun:test";
import {
  applyHistoryError,
  applyLoadedHistory,
  canSteerQueued,
  chatHistory,
  clearQueuedInterrupt,
  mergeRemoteSessions,
  newChatDraft,
  promoteQueuedInterrupt,
  receive,
  removeQueuedItem,
  eventQueue,
  isChatReading,
  isDeliveredEvent,
  taskNotice,
  shouldLoadChatHistory,
} from "../src/chat";

test("终态快照替换重试前的正文并保留审批记录", () => {
  let chats = receive([chat("z")], "z", 1, { delta: "old", messageId: "m" });
  chats = receive(chats, "z", 1, { approval: { id: "a", options: [] } });
  chats = receive(chats, "z", 1, { transcriptBlocks: ["a", { kind: "tool", status: "completed" }, "b"] });
  const turn = chats[0].turns[1];
  expect(turn.reply).toBe("a\n\nb");
  expect(turn.blocks.at(-1).approval.id).toBe("a");
});

function chat(id) {
  return {
    id,
    agent: "codex",
    project: { id: 0, path: "demo" },
    draft: "草稿",
    status: "连接中",
    historyState: "ready",
    turns: [
      { question: "上一轮", reply: "旧答案", notice: "" },
      { question: "本轮", reply: "", notice: "" },
    ],
  };
}

test("同项目复用空白或已输入的首条草稿，续聊草稿不参与", () => {
  const sent = chat("history");
  const empty = { ...chat("empty"), turns: [], status: "", draft: "" };
  const other = { ...empty, project: { id: 1, path: "other" } };
  const draft = { ...empty, agent: "agy", draft: "第一行\n第二行" };
  expect(newChatDraft([other, sent], sent.project)).toBeUndefined();
  expect(newChatDraft([other, sent, empty], empty.project)).toBe(empty);
  expect(newChatDraft([other, sent, draft], draft.project)).toBe(draft);
  expect(newChatDraft([other, sent, draft], sent.project)).toBe(draft);
});

test("首条发送前不进入历史和搜索，发送后按首条问题检索", () => {
  const draft = { ...chat("new"), turns: [], draft: "Hello" };
  const sent = { ...draft, draft: "", turns: [{ question: "Hello" }] };
  expect(chatHistory([draft], "")).toEqual([]);
  expect(chatHistory([draft], "新建对话")).toEqual([]);
  expect(chatHistory([draft], "hello")).toEqual([]);
  expect(chatHistory([sent], "")).toEqual([sent]);
  expect(chatHistory([sent], "hello")).toEqual([sent]);
});

test("同项目同助手交错输出，切换列表顺序后仍按会话和轮次追加", () => {
  const a = chat("a");
  const b = chat("b");
  const first = receive([a, b], "a", 1, { delta: "甲" });
  const second = receive([first[1], first[0]], "b", 1, { delta: "乙" });
  const [other, target] = receive(second, "a", 1, { delta: "二" });
  expect(target.turns.map((t) => t.reply)).toEqual(["旧答案", "甲二"]);
  expect(other.turns.map((t) => t.reply)).toEqual(["旧答案", "乙"]);
  expect(target.draft).toBe("草稿");
  expect(a.turns[1].reply).toBe("");
});

test("生成通知只推进目标会话，不能撤销停止或重启已结束的会话", () => {
  for (const [before, after] of [
    ["connecting", "generating"],
    ["thinking", "generating"],
    ["retrying", "generating"],
    ["stopping", "stopping"],
    ["replying", "replying"],
    ["", ""],
  ]) {
    const [a, b] = receive(
      [{ ...chat("a"), status: before }, { ...chat("b"), status: "connecting" }],
      "a",
      1,
      {
        phase: "generating",
      },
    );
    expect([a.status, b.status]).toEqual([after, "connecting"]);
  }
});

test("拒绝提示与后续正文同时保留", () => {
  const denied = receive([chat("a")], "a", 1, { notice: "未授权" });
  const [a] = receive(denied, "a", 1, { delta: "继续" });
  expect(a.turns[1]).toMatchObject({
    question: "本轮",
    reply: "继续",
    notice: "未授权",
  });
});

test("审批卡片进入等待审批，处理后保留记录且不被完成事件覆盖", () => {
  let chats = receive([chat("a")], "a", 1, {
    approval: {
      id: "a1",
      title: "允许执行命令",
      detail: "git status",
      options: [
        { id: "accept", label: "允许一次", tone: "allow" },
        { id: "decline", label: "拒绝", tone: "deny" },
      ],
    },
  });
  expect(chats[0].status).toBe("waiting_approval");
  chats = receive(chats, "a", 1, {
    approvalResolved: {
      id: "a1",
      outcome: "denied",
      selectedKind: "reject_once",
      label: "Decline",
    },
  });
  expect(chats[0].status).toBe("generating");
  expect(chats[0].turns[1].noticeCode).toBe("approval_denied");
  chats = receive(chats, "a", 1, { finished: true });
  expect(chats[0].status).toBe("");
  expect(chats[0].turns[1].blocks[0].approval).toMatchObject({
    id: "a1",
    outcome: "denied",
    selectedKind: "reject_once",
  });
});
test("停止后保留已有正文，后台终态未读，迟到消息不能重启", () => {
  let chats = [chat("a")];
  for (const e of [
    { phase: "thinking" },
    { delta: "已收到" },
    { activity: { id: "cmd", status: "in_progress" } },
    { finished: true, stopped: true },
    { delta: "迟到" },
  ])
    chats = receive(chats, "a", 1, e, 200, true);
  expect(chats[0]).toMatchObject({ unread: true, status: "", updatedAt: 200 });
  expect(chats[0].turns[1]).toMatchObject({
    outcome: "stopped",
    ended: 200,
    reply: "已收到",
    blocks: ["已收到", { status: "stopped" }],
  });
});

test("大块增量分帧，表情保持完整，结束前按顺序送达", async () => {
  const chunks = [];
  const original = "12345😀".repeat(300);
  await new Promise((resolve) => {
    const enqueue = eventQueue(
      (batch) => {
        chunks.push(...batch);
        if (batch.at(-1).finished) resolve();
      },
      () => false,
    );
    enqueue({ delta: original });
    enqueue({ activity: { id: "a", append: "1" } });
    enqueue({ activity: { id: "a", append: "2" } });
    enqueue({ finished: true });
  });
  const pieces = chunks.slice(0, -2).map((e) => e.delta);
  expect(pieces.length).toBeGreaterThan(1);
  expect(pieces.length).toBeLessThanOrEqual(9);
  expect(pieces.every((s) => s.isWellFormed())).toBe(true);
  expect(pieces.join("")).toBe(original);
  expect(chunks.at(-2).activity.append).toBe("12");
});
test("断流保留部分输出，未确认的工具不能显示完成", () => {
  const pending = receive([chat("a")], "a", 1, {
    activity: { id: "a", status: "pending", detail: "x".repeat(100000) },
  });
  const [failed] = receive(pending, "a", 1, {
    finished: true,
    error: "CLI 已断开",
  });
  expect(failed.turns[1]).toMatchObject({
    outcome: "failed",
    error: "CLI 已断开",
  });
  expect(failed.turns[1].blocks[0].status).toBe("unknown");
  expect(failed.turns[1].blocks[0].truncated).toBe(true);
  expect(failed.turns[1].blocks[0].detail.length).toBeLessThan(65536);
});

test("原生会话合并去重、排序，不作为新对话草稿复用，并支持按标题检索", () => {
  const localDraft = {
    ...chat("draft"),
    turns: [],
    status: "",
    draft: "未发送",
  };
  const merged = mergeRemoteSessions(
    [localDraft],
    [
      {
        agent: "agy",
        nativeId: "a1",
        project: 1,
        cwd: "D:\\other",
        title: "较旧",
        updatedAt: 100,
      },
      {
        agent: "codex",
        nativeId: "c1",
        project: 0,
        cwd: "demo",
        title: "原生任务",
        updatedAt: 200,
      },
    ],
  );
  expect(merged.length).toBe(3);
  expect(merged[1].nativeId).toBe("c1");
  expect(merged[2].nativeId).toBe("a1");
  expect(newChatDraft(merged, localDraft.project)).toBe(localDraft);
  expect(chatHistory(merged, "原生").map((c) => c.nativeId)).toEqual(["c1"]);
  // 重复合并不新增条目，元数据未变时保持引用不变
  const again = mergeRemoteSessions(merged, [
    {
      agent: "codex",
      nativeId: "c1",
      project: 0,
      cwd: "demo",
      title: "原生任务",
      updatedAt: 200,
    },
  ]);
  expect(again).toBe(merged);
  // 远端更新时间戳与标题时原位同步，不丢失本地状态
  const refreshed = mergeRemoteSessions(
    merged.map((c) => (c.nativeId === "c1" ? { ...c, draft: "未发送" } : c)),
    [
      {
        agent: "codex",
        nativeId: "c1",
        project: 0,
        cwd: "demo",
        title: "原生任务（新标题）",
        updatedAt: 350,
      },
    ],
  );
  expect(refreshed.length).toBe(3);
  expect(refreshed[1]).toMatchObject({
    nativeId: "c1",
    title: "原生任务（新标题）",
    updatedAt: 350,
    draft: "未发送",
  });
});

test("mergeRemoteSessions 保留远端会话的 isNoProject 标记", () => {
  const merged = mergeRemoteSessions([], [
    {
      agent: "agy",
      nativeId: "np-1",
      project: 5,
      cwd: "C:\\Users\\demo\\AppData\\Roaming\\creel\\no-project",
      isNoProject: true,
      title: "无项目闲聊",
      updatedAt: 500,
    },
  ]);
  expect(merged).toHaveLength(1);
  expect(merged[0].project).toEqual({
    id: 5,
    path: "C:\\Users\\demo\\AppData\\Roaming\\creel\\no-project",
    isNoProject: true,
  });
});

test("receive 绑定 nativeId 后刷新列表不会重复显示同一会话", () => {
  const local = {
    ...chat("local-1"),
    agent: "agy",
    turns: [{ question: "想给会话加上轮次指示器，这个好做吗", reply: "", notice: "" }],
    status: "connecting",
    updatedAt: 100,
  };
  const bound = receive([local], "local-1", 0, { nativeId: "s-1" });
  expect(bound[0].nativeId).toBe("s-1");
  expect(bound[0].status).toBe("connecting");
  // 已有 nativeId 时不被后续事件覆盖
  const unchanged = receive(bound, "local-1", 0, { nativeId: "s-other" });
  expect(unchanged).toBe(bound);
  // 刷新列表返回摘要标题时原位合并，不新增重复项
  const merged = mergeRemoteSessions(bound, [
    {
      agent: "agy",
      nativeId: "s-1",
      project: 0,
      cwd: "demo",
      title: "添加会话轮次指示器",
      updatedAt: 200,
    },
  ]);
  expect(merged).toHaveLength(1);
  expect(merged[0]).toMatchObject({
    id: "local-1",
    nativeId: "s-1",
    title: "添加会话轮次指示器",
    updatedAt: 200,
  });
});

test("流式分片与工具进度不刷新 updatedAt，仅终态更新且远端同步保留 lastPromptAt", () => {
  const initial = {
    ...chat("stream-1"),
    nativeId: "s-stream",
    lastPromptAt: 1000,
    updatedAt: 1000,
    status: "connecting",
  };
  let list = receive([initial], "stream-1", 1, { phase: "thinking" }, 1200);
  list = receive(list, "stream-1", 1, { delta: "正在回复" }, 1500);
  list = receive(
    list,
    "stream-1",
    1,
    { activity: { id: "cmd-1", status: "in_progress", label: "rg" } },
    1800,
  );
  expect(list[0].updatedAt).toBe(1000);
  expect(list[0].lastPromptAt).toBe(1000);

  // 远端历史同步带来更高的文件 mtime 时，仍保留本地 lastPromptAt
  const synced = mergeRemoteSessions(list, [
    {
      agent: "codex",
      nativeId: "s-stream",
      project: 0,
      cwd: "demo",
      title: "远端标题",
      updatedAt: 2100,
    },
  ]);
  expect(synced[0].lastPromptAt).toBe(1000);

  // 终态到达后才刷新 updatedAt，且仍不改变 lastPromptAt
  const done = receive(synced, "stream-1", 1, { finished: true }, 2500, true);
  expect(done[0].updatedAt).toBe(2500);
  expect(done[0].lastPromptAt).toBe(1000);
  expect(done[0].unread).toBe(true);
});

test("receive 处理步骤清单整表覆盖、清空与终态收口", () => {
  let state = [
    {
      id: "c1",
      project: { id: 1, path: "demo" },
      agent: "codex",
      status: "running",
      draft: "",
      turns: [{ question: "执行", reply: "", notice: "", blocks: [] }],
    },
  ];
  state = receive(state, "c1", 0, {
    plan: {
      explanation: "先读再改",
      steps: [
        { title: "读文件", status: "completed" },
        { title: "改代码", status: "in_progress" },
      ],
    },
  });
  expect(state[0].turns[0].plan?.explanation).toBe("先读再改");
  expect(state[0].turns[0].plan?.steps).toEqual([
    { title: "读文件", status: "completed" },
    { title: "改代码", status: "in_progress" },
  ]);

  // 整表覆盖
  state = receive(state, "c1", 0, {
    plan: {
      steps: [
        { title: "读文件", status: "completed" },
        { title: "改代码", status: "in_progress" },
        { title: "跑测试", status: "pending" },
      ],
    },
  });
  expect(state[0].turns[0].plan?.explanation).toBeUndefined();
  expect(state[0].turns[0].plan?.steps).toHaveLength(3);

  // 停止终态收口 in_progress -> stopped
  state = receive(state, "c1", 0, { finished: true, stopped: true });
  expect(state[0].turns[0].plan?.steps[1].status).toBe("stopped");
  expect(state[0].turns[0].plan?.steps[2].status).toBe("pending");

  // 空 steps 清空清单
  state = [{ ...state[0], status: "running" }];
  state = receive(state, "c1", 0, { plan: { steps: [] } });
  expect(state[0].turns[0].plan).toBeUndefined();
});

test("receive 为进入 in_progress 的步骤自动绑定后续 activity 锚点并跨更新保留", () => {
  let state = [
    {
      id: "c1",
      project: { id: 1, path: "demo" },
      agent: "agy",
      status: "running",
      draft: "",
      turns: [{ question: "执行", reply: "", notice: "", blocks: [] }],
    },
  ];
  state = receive(state, "c1", 0, {
    plan: {
      steps: [
        { title: "第一步", status: "in_progress" },
        { title: "第二步", status: "pending" },
      ],
    },
  });
  // reasoning 块不作为定位锚点
  state = receive(state, "c1", 0, {
    activity: { id: "thought:1", kind: "reasoning", status: "in_progress", detail: "思考" },
  });
  expect(state[0].turns[0].plan?.steps[0].anchorId).toBeUndefined();

  // 紧随的普通工具调用绑定到第一个未绑定的 in_progress 步骤
  state = receive(state, "c1", 0, {
    activity: { id: "call-1", kind: "execute", status: "in_progress", label: "run" },
  });
  expect(state[0].turns[0].plan?.steps[0].anchorId).toBe("call-1");

  // 后续更新计划快照，按 title 保留已绑定 anchorId
  state = receive(state, "c1", 0, {
    plan: {
      steps: [
        { title: "第一步", status: "completed" },
        { title: "第二步", status: "in_progress" },
      ],
    },
  });
  expect(state[0].turns[0].plan?.steps[0].anchorId).toBe("call-1");
  expect(state[0].turns[0].plan?.steps[1].anchorId).toBeUndefined();

  state = receive(state, "c1", 0, {
    activity: { id: "call-2", kind: "read", status: "completed", label: "read" },
  });
  expect(state[0].turns[0].plan?.steps[0].anchorId).toBe("call-1");
  expect(state[0].turns[0].plan?.steps[1].anchorId).toBe("call-2");
});

test("mergeRemoteSessions 归一化四源并透传历史模型与档位", () => {
  const merged = mergeRemoteSessions([], [
    {
      agent: "codex",
      nativeId: "t-desk",
      project: 1,
      cwd: "D:\\creel",
      title: "Codex Desktop Chat",
      updatedAt: 2000,
      originator: "Codex Desktop",
      model: "gpt-6.2-sol",
      effort: "medium",
    },
    {
      agent: "agy",
      nativeId: "a-desk",
      project: 1,
      cwd: "D:\\creel",
      title: "Agy Desktop Chat",
      updatedAt: 3000,
      appDataDir: "antigravity",
    },
    {
      agent: "agy",
      nativeId: "a-cli",
      project: 1,
      cwd: "D:\\creel",
      title: "Agy CLI Chat",
      updatedAt: 1000,
      source: "agy_cli",
    },
  ]);

  expect(merged.map((c) => [c.nativeId, c.source, c.historyModel, c.historyEffort])).toEqual([
    ["a-desk", "agy_desktop", undefined, undefined],
    ["t-desk", "codex_desktop", "gpt-6.2-sol", "medium"],
    ["a-cli", "agy_cli", undefined, undefined],
  ]);
});

test("mergeRemoteSessions 差集同步移除官方已丢弃的非活跃会话，保留活跃与当前会话", () => {
  const initial = [
    {
      id: "native:codex:keep",
      agent: "codex",
      nativeId: "keep",
      project: { id: 1, path: "D:\\creel" },
      turns: [],
      draft: "",
      status: "",
      updatedAt: 3000,
    },
    {
      id: "native:codex:dropped",
      agent: "codex",
      nativeId: "dropped",
      project: { id: 1, path: "D:\\creel" },
      turns: [],
      draft: "",
      status: "",
      updatedAt: 2000,
    },
    {
      id: "native:codex:busy",
      agent: "codex",
      nativeId: "busy",
      project: { id: 1, path: "D:\\creel" },
      turns: [],
      draft: "",
      status: "running",
      updatedAt: 1500,
    },
    {
      id: "native:codex:viewing",
      agent: "codex",
      nativeId: "viewing",
      project: { id: 1, path: "D:\\creel" },
      turns: [],
      draft: "",
      status: "",
      updatedAt: 1200,
    },
    {
      id: "native:agy:other",
      agent: "agy",
      nativeId: "other",
      project: { id: 1, path: "D:\\creel" },
      turns: [],
      draft: "",
      status: "",
      updatedAt: 1000,
    },
  ];

  const synced = mergeRemoteSessions(
    initial,
    [
      {
        agent: "codex",
        nativeId: "keep",
        project: 1,
        cwd: "D:\\creel",
        title: "still here",
        updatedAt: 3000,
      },
    ],
    { reconcileAgent: "codex", keepId: "native:codex:viewing" },
  );

  expect(synced.map((c) => c.id)).toEqual([
    "native:codex:keep",
    "native:codex:busy",
    "native:codex:viewing",
    "native:agy:other",
  ]);
});

test("只有本轮确认的引导进入记录，手动停止和错误暂停队列", () => {
  const c = { ...chat("a"), queue: [{ text: "next" }] };
  const [running] = receive([c], "a", 1, { steerTurnId: "turn-a" });
  expect(running.turns[1].steerTurnId).toBe("turn-a");
  const [guided] = receive([running], "a", 1, { steered: "keep API" });
  expect(guided.turns[1].guidance).toEqual(["keep API"]);
  expect(guided.draft).toBe(c.draft);
  const finish = (extra, event) =>
    receive([{ ...guided, ...extra }], "a", 1, { finished: true, ...event })[0];
  expect(finish({}, {}).queuePaused).toBe(false);
  expect(finish({ queuePaused: true }, {}).queuePaused).toBe(true);
  expect(finish({}, { stopped: true }).queuePaused).toBe(true);
  expect(finish({ status: "stopping" }, {}).queuePaused).toBe(true);
  const interrupt = { status: "stopping", queue: [{ interrupt: true }, ...c.queue] };
  expect(finish(interrupt, { stopped: true }).queuePaused).toBe(false);
  const failed = finish(interrupt, { error: "timeout" });
  expect(failed.queuePaused).toBe(true);
  expect(failed.queue[0].interrupt).toBe(false);
});

test("多条消息的记忆引用在实时流中按内容去重合并，不被后续快照覆盖", () => {
  let chats = [chat("a")];
  chats = receive(chats, "a", 1, {
    messageId: "m1",
    snapshot: "first",
    memoryReferences: [{ location: "A.md:1-2", note: "first" }],
  });
  chats = receive(chats, "a", 1, { boundary: true });
  chats = receive(chats, "a", 1, {
    messageId: "m2",
    snapshot: "second",
    memoryReferences: [
      { location: "A.md:1-2", note: "first" },
      { location: "B.md:3-4", note: "second" },
    ],
  });
  expect(chats[0].turns[1].memoryReferences).toEqual([
    { location: "A.md:1-2", note: "first" },
    { location: "B.md:3-4", note: "second" },
  ]);
});

test("活跃或已就绪会话不触发 history 回放，避免冷读覆盖实时状态", () => {
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "", historyState: "unloaded", turns: [] },
      true,
    ),
  ).toBe(true);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "running", historyState: "unloaded", turns: [] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "stopping", historyState: "unloaded", turns: [] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "", historyState: "ready", turns: [] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "", historyState: "loading", turns: [] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "", historyState: "unloaded", turns: [{ question: "hi", reply: "", notice: "" }] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: undefined, status: "", historyState: "unloaded", turns: [] },
      true,
    ),
  ).toBe(false);
  expect(
    shouldLoadChatHistory(
      { nativeId: "s1", status: "", historyState: "unloaded", turns: [] },
      false,
    ),
  ).toBe(false);
});

test("applyLoadedHistory 仅在空且待水合时写入回放，不覆盖已有实时轮次", () => {
  const remote = {
    ...chat("r"),
    nativeId: "n1",
    status: "",
    historyState: "loading",
    turns: [],
  };
  const loaded = applyLoadedHistory(remote, {
    turns: [{ question: "q1", reply: "a1", notice: "" }],
    model: "m1",
    effort: "high",
  });
  expect(loaded.historyState).toBe("ready");
  expect(loaded.turns).toHaveLength(1);
  expect(loaded.turns[0].reply).toBe("a1");
  expect(loaded.historyModel).toBe("m1");
  expect(loaded.historyEffort).toBe("high");
  expect(loaded.historyError).toBe("");

  // 本地已有轮次（即使 historyState 仍是 loading）不得被回放覆盖，仅补齐缺失元数据。
  const liveTurn = {
    question: "帮我创建文章",
    reply: "",
    notice: "",
    outcome: "stopped",
  };
  const withLive = {
    ...chat("l"),
    nativeId: "n2",
    status: "",
    historyState: "loading",
    turns: [liveTurn],
  };
  const guarded = applyLoadedHistory(withLive, {
    turns: [{ question: "帮我创建文章", reply: "", notice: "", noticeCode: "missing_reply" }],
    model: "m2",
  });
  expect(guarded.turns).toBe(withLive.turns);
  expect(guarded.turns[0].outcome).toBe("stopped");
  expect(guarded.turns[0].noticeCode).toBeUndefined();
  expect(guarded.historyState).toBe("ready");
  expect(guarded.historyModel).toBe("m2");

  // 运行中收到过期回放也不得覆盖，仅结束 loading。
  const runningChat = {
    ...chat("run"),
    nativeId: "n3",
    status: "generating",
    historyState: "loading",
    turns: [],
  };
  const keptRunning = applyLoadedHistory(runningChat, {
    turns: [{ question: "stale", reply: "stale", notice: "" }],
  });
  expect(keptRunning.turns).toBe(runningChat.turns);
  expect(keptRunning.historyState).toBe("ready");

  // 冷读失败：无本地轮次时回到 unloaded 并记录错误；有本地轮次时保持 ready 且不报错。
  const failedEmpty = applyHistoryError(remote, "boom", false);
  expect(failedEmpty.historyState).toBe("unloaded");
  expect(failedEmpty.historyError).toBe("boom");
  const busyEmpty = applyHistoryError(remote, "busy", true);
  expect(busyEmpty.historyState).toBe("unloaded");
  expect(busyEmpty.historyError).toBe("");
  const failedWithLive = applyHistoryError(withLive, "boom", false);
  expect(failedWithLive.historyState).toBe("ready");
  expect(failedWithLive.historyError).toBe("");
});

test("task notifications prefer final status and skip cancelled or resolved requests", () => {
  const request = { approval: { id: "a" } };
  expect(taskNotice([{ delta: "text" }])).toBeNull();
  expect(taskNotice([request])).toBe("approval");
  expect(taskNotice([request, { approvalResolved: { id: "a" } }])).toBeNull();
  expect(taskNotice([request, { finished: true, stopped: true }])).toBeNull();
  expect(taskNotice([request, { finished: true, error: "failed" }])).toBe("failed");
  expect(taskNotice([{ finished: true }])).toBe("completed");
});

test("isChatReading requires foreground window and no blocking overlay", () => {
  const clear = {
    foreground: true,
    settingsOpen: false,
    settingsSuspended: false,
    onboardingOpen: false,
    searchOpen: false,
    showOverview: false,
    previewOpen: false,
    dockCovering: false,
  };
  expect(isChatReading(clear)).toBe(true);
  expect(isChatReading({ ...clear, foreground: false })).toBe(false);
  expect(isChatReading({ ...clear, settingsOpen: true })).toBe(false);
  expect(
    isChatReading({ ...clear, settingsOpen: true, settingsSuspended: true }),
  ).toBe(true);
  for (const key of [
    "onboardingOpen",
    "searchOpen",
    "showOverview",
    "previewOpen",
    "dockCovering",
  ]) {
    expect(isChatReading({ ...clear, [key]: true })).toBe(false);
  }
});

test("分叉结果晚到时只新增一条历史，保留同名跨助手会话及原草稿", () => {
  const source = { ...chat("source"), nativeId: "src", status: "", attachments: [{ id: "img" }] };
  const other = { ...chat("other"), nativeId: "fork", agent: "agy" };
  const summary = {
    agent: "codex", nativeId: "fork", project: 0, cwd: "demo",
    title: "分叉结果", updatedAt: 100,
  };
  const merged = mergeRemoteSessions([source, other], [summary]);
  const refreshed = mergeRemoteSessions(merged, [summary]);
  expect(refreshed).toHaveLength(3);
  expect(refreshed.find(c => c.id === "source")).toEqual(source);
  expect(refreshed.find(c => c.id === "other")).toEqual(other);
  const fork = refreshed.find(c => c.agent === "codex" && c.nativeId === "fork");
  expect(fork.draft).toBe("");
  expect(fork.attachments ?? []).toEqual([]);
});

test("未送达失败时回滚占位轮次并恢复草稿与附件，已送达失败则保留轮次", () => {
  const img1 = { id: "img-1", path: "a.png", mime: "image/png", name: "a.png" };
  const img2 = { id: "img-2", path: "b.png", mime: "image/png", name: "b.png" };

  // 1. 新建会话首轮在连接/配置阶段失败（delivered: false）：清空占位轮次、恢复草稿和附件、记录 sendError，不进侧栏历史。
  const brandNew = {
    ...chat("new-1"),
    status: "connecting",
    draft: "",
    attachments: [],
    turns: [{ question: "帮我排查问题", images: [img1], reply: "", notice: "", started: 100 }],
  };
  const [rolled] = receive(
    [brandNew],
    "new-1",
    0,
    { finished: true, error: "Unknown model ID", delivered: false },
    200,
    true,
  );
  expect(rolled.status).toBe("");
  expect(rolled.turns).toEqual([]);
  expect(rolled.draft).toBe("帮我排查问题");
  expect(rolled.attachments).toEqual([img1]);
  expect(rolled.sendError).toBe("Unknown model ID");
  expect(rolled.unread).toBe(false);
  expect(chatHistory([rolled], "")).toEqual([]);
  expect(newChatDraft([rolled], rolled.project)?.id).toBe("new-1");

  // 2. 连接期间用户已输入新草稿/新附件时，无损合并且附件按 id 去重。
  const typedWhileConnecting = {
    ...brandNew,
    draft: "补充说明",
    attachments: [img1, img2],
  };
  const [merged] = receive(
    [typedWhileConnecting],
    "new-1",
    0,
    { finished: true, error: "network EOF", delivered: false },
    210,
    false,
  );
  expect(merged.draft).toBe("帮我排查问题\n补充说明");
  expect(merged.attachments).toEqual([img1, img2]);

  // 3. 连接阶段用户主动停止且未送达：回滚占位轮次、恢复草稿且不报 sendError。
  const [stoppedBeforeSend] = receive(
    [brandNew],
    "new-1",
    0,
    { finished: true, stopped: true, delivered: false },
    220,
    false,
  );
  expect(stoppedBeforeSend.turns).toEqual([]);
  expect(stoppedBeforeSend.draft).toBe("帮我排查问题");
  expect(stoppedBeforeSend.sendError).toBeUndefined();

  // 4. 已有会话续聊未送达：仅回滚末轮，保留原历史、暂停后续队列并标记后台未读。
  const existing = {
    ...chat("ex-1"),
    nativeId: "sid-1",
    status: "connecting",
    draft: "",
    queue: [{ text: "下一条", images: [], choice: {}, interrupt: true }],
    turns: [
      { question: "首轮", reply: "已完成", notice: "", started: 50, outcome: "completed" },
      { question: "第二轮", reply: "", notice: "", started: 150 },
    ],
  };
  const [existingRolled] = receive(
    [existing],
    "ex-1",
    1,
    { finished: true, error: "config failed", delivered: false },
    250,
    true,
  );
  expect(existingRolled.turns).toHaveLength(1);
  expect(existingRolled.turns[0].question).toBe("首轮");
  expect(existingRolled.draft).toBe("第二轮");
  expect(existingRolled.sendError).toBe("config failed");
  expect(existingRolled.queuePaused).toBe(true);
  expect(existingRolled.queue?.[0].interrupt).toBe(false);
  expect(existingRolled.unread).toBe(true);
  expect(existingRolled.lastPromptAt).toBe(50);

  // 5. 已送达后失败（delivered: true）：保留失败轮次，不覆盖草稿、不设 sendError。
  const [deliveredErr] = receive(
    [brandNew],
    "new-1",
    0,
    { finished: true, error: "stream broken", delivered: true },
    300,
    false,
  );
  expect(deliveredErr.turns).toHaveLength(1);
  expect(deliveredErr.turns[0].outcome).toBe("failed");
  expect(deliveredErr.turns[0].error).toBe("stream broken");
  expect(deliveredErr.draft).toBe("");
  expect(deliveredErr.sendError).toBeUndefined();

  // 6. 存在多个空白新会话时，newChatDraft 优先找回带恢复草稿/sendError 的那一条。
  const emptyBlank = { ...chat("new-empty"), status: "", draft: "", turns: [] };
  expect(newChatDraft([emptyBlank, rolled], rolled.project)?.id).toBe("new-1");

  // 7. isDeliveredEvent 准确区分已送达信号与连接前事件。
  expect(isDeliveredEvent({ phase: "connecting" })).toBe(false);
  expect(isDeliveredEvent({ finished: true, delivered: false, error: "eof" })).toBe(false);
  expect(isDeliveredEvent({ nativeId: "sid-1" })).toBe(true);
  expect(isDeliveredEvent({ phase: "generating" })).toBe(true);
  expect(isDeliveredEvent({ delta: "hi" })).toBe(true);
});

test("排队项操作区分纯文本引导、打断置顶和精确移除边界", () => {
  const plain = { text: "先检查测试", images: [], choice: { model: "m" } };
  const blank = { text: "   ", images: [], choice: {} };
  const withImg = { text: "看图", images: [{ id: "i1", name: "a.png", path: "a.png", mime: "image/png" }], choice: {} };
  const withSkill = { text: "/plan", images: [], choice: { skills: [{ name: "plan", path: "p" }] } };

  expect(canSteerQueued(plain)).toBe(true);
  expect(canSteerQueued(blank)).toBe(false);
  expect(canSteerQueued(withImg)).toBe(false);
  expect(canSteerQueued(withSkill)).toBe(false);

  // 多条排队且处于暂停状态：将第二条置顶打断，保留原 pauseAfter，并清除旧报错。
  const base = {
    ...chat("q-1"),
    queuePaused: true,
    steerError: "old steer err",
    sendError: "old send err",
    queue: [plain, withImg],
  };
  const promoted = promoteQueuedInterrupt(base, withImg);
  expect(promoted.queue?.map((q) => q.text)).toEqual(["看图", "先检查测试"]);
  expect(promoted.queue?.[0].interrupt).toBe(true);
  expect(promoted.queue?.[0].pauseAfter).toBe(true);
  expect(promoted.queue?.[1].interrupt).toBeUndefined();
  expect(promoted.steerError).toBeUndefined();
  expect(promoted.sendError).toBeUndefined();

  // 已有 interrupt 项或目标项已不在队列时，保持原对象不重复置顶。
  expect(promoteQueuedInterrupt(promoted, plain)).toBe(promoted);
  expect(promoteQueuedInterrupt(base, blank)).toBe(base);

  // queuePaused 为 false 时置顶打断，pauseAfter 应为 false。
  const runningBase = { ...base, queuePaused: false };
  const promotedRunning = promoteQueuedInterrupt(runningBase, withImg);
  expect(promotedRunning.queue?.[0].interrupt).toBe(true);
  expect(promotedRunning.queue?.[0].pauseAfter).toBe(false);

  // 停止失败时清除残留的 interrupt / pauseAfter，避免锁死队列按钮。
  const cleared = clearQueuedInterrupt(promoted.queue);
  expect(cleared?.[0].interrupt).toBe(false);
  expect(cleared?.[0].pauseAfter).toBe(false);
  expect(cleared?.[1].interrupt).toBe(false);
  expect(cleared?.[1].pauseAfter).toBe(false);
  expect(clearQueuedInterrupt(cleared)).toBe(cleared);
  expect(clearQueuedInterrupt(undefined)).toBeUndefined();

  // 精确移除：不误删其他项，移空时自动解除 queuePaused。
  const afterRemoveOne = removeQueuedItem(base, plain);
  expect(afterRemoveOne.queue).toEqual([withImg]);
  expect(afterRemoveOne.queuePaused).toBe(true);
  const afterRemoveAll = removeQueuedItem(afterRemoveOne, withImg);
  expect(afterRemoveAll.queue).toEqual([]);
  expect(afterRemoveAll.queuePaused).toBe(false);
  expect(removeQueuedItem(base, blank)).toBe(base);
});
