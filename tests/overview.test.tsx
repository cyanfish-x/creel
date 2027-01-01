import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { receive, restoredTurns, running, type Chat } from "../src/chat";
import {
  collectOverviewTasks,
  countActiveOverviewTasks,
  latestStepPlan,
  overviewBounds,
} from "../src/overview";
import { OverviewPopover } from "../src/OverviewPopover";
import overviewStyles from "../src/overview.module.css";
import { I18nProvider } from "../src/i18n";
import { zhCN } from "../src/locales/zh-CN";

function baseChat(overrides?: Partial<Chat>): Chat {
  return {
    id: "c1",
    project: { id: 1, path: "D:/demo/creel" },
    agent: "agy",
    turns: [],
    draft: "",
    status: "running",
    ...overrides,
  };
}

test("running 与 receive 正确处理 dispatched 子 Agent 状态并在结束时收口", () => {
  expect(running({ status: "dispatched" })).toBe(true);
  expect(running({ status: "pendingInit" })).toBe(true);

  const init: Chat[] = [
    baseChat({
      turns: [
        {
          question: "spawn",
          reply: "",
          notice: "",
          started: 1000,
          blocks: [],
        },
      ],
    }),
  ];
  const afterDispatch = receive(
    init,
    "c1",
    0,
    {
      activity: {
        id: "tc-sub",
        kind: "subAgent",
        label: "Echo Helper",
        status: "dispatched",
        detail: "Reply SUB-OK",
        subAgent: { role: "Echo Helper", typeName: "research", state: "dispatched" },
      },
    },
    1200,
  );
  expect(afterDispatch[0].status).toBe("running");
  const blk = afterDispatch[0].turns[0].blocks?.[0];
  expect(typeof blk).toBe("object");
  if (typeof blk === "object" && blk) {
    expect(blk.status).toBe("dispatched");
    expect(blk.subAgent?.role).toBe("Echo Helper");
  }

  // 子 Agent 增量更新不丢掉原有 role / typeName 元数据
  const afterUpdate = receive(
    afterDispatch,
    "c1",
    0,
    {
      activity: {
        id: "tc-sub",
        kind: "subAgent",
        status: "in_progress",
        subAgent: { lastMessage: "SUB-OK", state: "running" },
      },
    },
    1500,
  );
  const updatedBlk = afterUpdate[0].turns[0].blocks?.[0];
  if (typeof updatedBlk === "object" && updatedBlk) {
    expect(updatedBlk.subAgent?.role).toBe("Echo Helper");
    expect(updatedBlk.subAgent?.lastMessage).toBe("SUB-OK");
  }

  // 增量 update 缺 background 时应保留首帧标记
  const afterBgStart = receive(
    init,
    "c1",
    0,
    {
      activity: {
        id: "tc-bg",
        kind: "execute",
        toolName: "run_command",
        label: "Dev server",
        status: "in_progress",
        background: true,
      },
    },
    1100,
  );
  const afterBgDone = receive(
    afterBgStart,
    "c1",
    0,
    {
      activity: {
        id: "tc-bg",
        kind: "execute",
        toolName: "run_command",
        status: "completed",
        exit: 0,
      },
    },
    2200,
  );
  const bgBlk = afterBgDone[0].turns[0].blocks?.[0];
  if (typeof bgBlk === "object" && bgBlk) {
    expect(bgBlk.background).toBe(true);
    expect(bgBlk.status).toBe("completed");
  }

  // 主轮次完成后 dispatched 自动收口为 completed
  const afterFinish = receive(afterDispatch, "c1", 0, { finished: true }, 5000);
  const doneBlk = afterFinish[0].turns[0].blocks?.[0];
  if (typeof doneBlk === "object" && doneBlk) {
    expect(doneBlk.status).toBe("completed");
    expect(doneBlk.duration).toBe(3800);
    expect(doneBlk.subAgent?.state).toBe("completed");
  }
});

test("collectOverviewTasks 排序活跃任务、区分分类并支持隐藏集合", () => {
  const chat = baseChat({
    turns: [
      {
        question: "old turn",
        reply: "",
        notice: "",
        blocks: [
          {
            id: "old-cmd",
            kind: "commandExecution",
            label: "Command",
            command: "echo old",
            status: "completed",
            start: 100,
          },
          {
            id: "old-sub",
            kind: "subAgent",
            label: "worker",
            status: "completed",
            start: 200,
            subAgent: { path: "/root/worker", state: "completed" },
          },
          {
            id: "old-bg-done",
            kind: "execute",
            toolName: "run_command",
            label: "Old dev server",
            command: "bun run dev",
            status: "completed",
            background: true,
            start: 150,
          },
        ],
      },
      {
        question: "latest turn",
        reply: "",
        notice: "",
        blocks: [
          {
            id: "cmd-bg",
            kind: "execute",
            toolName: "run_command",
            label: "Background sleep",
            command: "Start-Sleep 5",
            status: "in_progress",
            background: true,
            start: 1000,
          },
          {
            id: "cmd-fg-live",
            kind: "execute",
            toolName: "run_command",
            label: "Run typecheck",
            command: "bun run check",
            status: "in_progress",
            start: 1050,
          },
          {
            id: "cmd-fg-done",
            kind: "commandExecution",
            label: "Command",
            command: "echo ok",
            status: "completed",
            duration: 120,
            exit: 0,
            start: 950,
          },
          {
            id: "collab-list",
            kind: "collabAgentToolCall",
            toolName: "listAgents",
            label: "listAgents",
            status: "in_progress",
            start: 1080,
          },
          {
            id: "collab-wait",
            kind: "collabAgentToolCall",
            toolName: "wait",
            label: "wait",
            status: "completed",
            start: 850,
          },
          {
            id: "sub-live",
            kind: "subAgent",
            label: "Echo Helper",
            status: "dispatched",
            start: 1100,
            subAgent: { role: "Echo Helper", state: "dispatched" },
          },
          {
            id: "read-file",
            kind: "read",
            label: "Read src/main.tsx",
            status: "completed",
          },
          {
            kind: "sleep",
            label: "Sleep",
            duration: 1000,
            status: "completed",
            start: 900,
          },
        ],
      },
    ],
  });

  const summary = collectOverviewTasks(chat);
  expect(summary.activeCount).toBe(2);
  expect(countActiveOverviewTasks(chat)).toBe(2);
  expect(countActiveOverviewTasks(chat, new Set(["1:sub-live"]))).toBe(1);
  // 活跃任务优先；保留历史已结束显式后台命令、wait 与 sleep，排除前台命令及非 wait 的 collabAgentToolCall
  expect(summary.tasks.map((t) => t.id)).toEqual([
    "sub-live",
    "cmd-bg",
    "1:idx-7",
    "collab-wait",
    "old-sub",
    "old-bg-done",
  ]);
  expect(summary.tasks.find((t) => t.id === "collab-wait")?.category).toBe("wait");
  expect(summary.tasks.find((t) => t.id === "sub-live")?.locatable).toBe(true);
  expect(summary.tasks.find((t) => t.id === "1:idx-7")?.locatable).toBe(false);

  const filtered = collectOverviewTasks(
    chat,
    new Set(["0:old-sub", "0:old-bg-done", "1:idx-7", "1:collab-wait"]),
  );
  expect(filtered.tasks.map((t) => t.id)).toEqual(["sub-live", "cmd-bg"]);
});

test("OverviewPopover 仅有前台进行中命令时不显示角标", () => {
  const chat = baseChat({
    turns: [
      {
        question: "q",
        reply: "",
        notice: "",
        blocks: [
          {
            id: "cmd-fg",
            kind: "execute",
            toolName: "run_command",
            label: "Run tests",
            command: "bun test",
            status: "in_progress",
            start: 1000,
          },
        ],
      },
    ],
  });
  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <OverviewPopover
        open={false}
        setOpen={() => {}}
        onToggle={() => {}}
        chat={chat}
        gitStatus={null}
        noProject={false}
        canStopTurn={true}
        onStopTurn={() => {}}
        onOpenGit={() => {}}
        onOpenFiles={() => {}}
        onOpenTerminal={() => {}}
        onLocateActivity={() => {}}
      />
    </I18nProvider>,
  );
  expect(html).not.toContain(`class="${overviewStyles.overviewBadge}"`);
  expect(html).not.toContain(zhCN.overview.triggerActiveAria(1));
});

test("OverviewPopover 触发器显示进行中任务角标并使用本地化文案", () => {
  const chat = baseChat({
    turns: [
      {
        question: "q",
        reply: "",
        notice: "",
        blocks: [
          {
            id: "sub-1",
            kind: "subAgent",
            label: "reply",
            status: "dispatched",
            start: 1000,
          },
        ],
      },
    ],
  });
  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <OverviewPopover
        open={false}
        setOpen={() => {}}
        onToggle={() => {}}
        chat={chat}
        gitStatus={null}
        noProject={false}
        canStopTurn={true}
        onStopTurn={() => {}}
        onOpenGit={() => {}}
        onOpenFiles={() => {}}
        onOpenTerminal={() => {}}
        onLocateActivity={() => {}}
      />
    </I18nProvider>,
  );
  expect(html).toContain(`class="${overviewStyles.overviewBadge}">1</span>`);
  expect(html).toContain(zhCN.overview.triggerActiveAria(1));
  expect(html).toContain(zhCN.overview.terminal);
  expect(html).toContain(overviewStyles.overviewPopover);
  expect(html).toContain('aria-hidden="true"');
});

test("latestStepPlan 返回最新含步骤轮次并在 OverviewPopover 默认展开步骤、默认折叠后台任务", () => {
  const chat = baseChat({
    status: "running",
    turns: [
      {
        question: "old",
        reply: "",
        notice: "",
        plan: { steps: [{ title: "旧步骤", status: "completed" }] },
      },
      {
        question: "current",
        reply: "",
        notice: "",
        plan: {
          explanation: "执行中",
          steps: [
            { title: "第一步", status: "completed" },
            { title: "第二步", status: "in_progress" },
          ],
        },
      },
    ],
  });
  const info = latestStepPlan(chat);
  expect(info?.turnIndex).toBe(1);
  expect(info?.live).toBe(true);
  expect(info?.plan.steps).toHaveLength(2);

  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <OverviewPopover
        open={false}
        setOpen={() => {}}
        onToggle={() => {}}
        chat={chat}
        gitStatus={null}
        noProject={false}
        canStopTurn={true}
        onStopTurn={() => {}}
        onOpenGit={() => {}}
        onOpenFiles={() => {}}
        onOpenTerminal={() => {}}
        onLocateActivity={() => {}}
      />
    </I18nProvider>,
  );
  expect(html).toContain(zhCN.overview.steps);
  expect(html).toContain("1/2");
  expect(html).toContain("执行中");
  expect(html).toContain("第一步");
  expect(html).toContain("第二步");
  // 步骤分区默认展开，后台任务分区默认折叠
  const stepsToggle = html.indexOf(`>${zhCN.overview.steps}<`);
  const tasksToggle = html.indexOf(`>${zhCN.overview.tasks}<`);
  expect(stepsToggle).toBeGreaterThan(-1);
  expect(tasksToggle).toBeGreaterThan(stepsToggle);
  expect(html.slice(Math.max(0, stepsToggle - 120), stepsToggle)).toContain(
    'aria-expanded="true"',
  );
  expect(html.slice(Math.max(0, tasksToggle - 120), tasksToggle)).toContain(
    'aria-expanded="false"',
  );
});

test("OverviewPopover 在多步骤与多后台任务时共用统一滚动主体 overviewBody", () => {
  const steps = Array.from({ length: 8 }, (_, i) => ({
    title: `推进 P${i + 1} 阶段任务与验证门禁`,
    status: (i < 6 ? "completed" : i === 6 ? "in_progress" : "pending") as
      | "completed"
      | "in_progress"
      | "pending",
  }));
  const blocks = Array.from({ length: 10 }, (_, i) => ({
    id: `sub-${i + 1}`,
    kind: "subAgent",
    label: `Worker-${i + 1}`,
    status: i === 0 ? "dispatched" : "completed",
    duration: i === 0 ? undefined : (i + 1) * 60_000,
    start: 1000 + i * 100,
    subAgent: {
      role: `P${i + 1} Sub-Agent Engineer`,
      typeName: "fast-worker",
      state: i === 0 ? "dispatched" : "completed",
    },
  }));
  const chat = baseChat({
    status: "running",
    turns: [
      {
        question: "big task",
        reply: "",
        notice: "",
        plan: { steps },
        blocks,
      },
    ],
  });
  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <OverviewPopover
        open={true}
        setOpen={() => {}}
        onToggle={() => {}}
        chat={chat}
        gitStatus={null}
        noProject={false}
        canStopTurn={true}
        onStopTurn={() => {}}
        onOpenGit={() => {}}
        onOpenFiles={() => {}}
        onOpenTerminal={() => {}}
        onLocateActivity={() => {}}
      />
    </I18nProvider>,
  );
  const bodyIdx = html.indexOf(`class="${overviewStyles.overviewBody} overviewBody"`);
  const navIdx = html.indexOf(overviewStyles.overviewNav);
  const stepsIdx = html.indexOf("推进 P8 阶段任务与验证门禁");
  const tasksIdx = html.indexOf("P10 Sub-Agent Engineer");
  expect(bodyIdx).toBeGreaterThan(-1);
  expect(navIdx).toBeGreaterThan(bodyIdx);
  expect(stepsIdx).toBeGreaterThan(navIdx);
  expect(tasksIdx).toBeGreaterThan(stepsIdx);
});

test("概览按会话可见宽度判断并排、覆盖和极窄窗口", () => {
  expect(overviewBounds(200, 1373).sideBySide).toBe(false);
  expect(overviewBounds(200, 1374).sideBySide).toBe(true);
  expect(overviewBounds(200, 900, 900).width).toBe(700);
  expect(overviewBounds(222, 990, 625)).toEqual({
    edge: 625, width: 403, fits: true, sideBySide: false,
  });
  expect(overviewBounds(210, 990, 474).fits).toBe(true);
  expect(overviewBounds(210, 990, 473).fits).toBe(false);
});

test("历史派发和后台命令没有实时证据时不计活跃，保留终态与原始快照", () => {
  const dispatched = { kind: "subAgent", status: "dispatched", subAgent: { state: "dispatched" } };
  const turns = [
    { question: "audit", reply: "", notice: "", blocks: [
      dispatched, dispatched, "reply",
      { kind: "commandExecution", background: true, status: "in_progress" },
      { kind: "subAgent", status: "failed" },
      { ...dispatched, subAgent: { state: "completed" } },
    ] },
  ];
  const chat = baseChat({ status: "", turns: restoredTurns(turns) });
  expect(chat.turns[0].blocks).toMatchObject([
    { status: "unknown", subAgent: { state: "unknown" } },
    { status: "unknown", subAgent: { state: "unknown" } },
    "reply", { status: "unknown" }, { status: "failed" }, { status: "completed" },
  ]);
  expect(countActiveOverviewTasks(chat)).toBe(0);
  expect(collectOverviewTasks(chat).activeCount).toBe(0);
  expect(dispatched.subAgent.state).toBe("dispatched");
  expect(countActiveOverviewTasks(baseChat({ turns }))).toBeGreaterThanOrEqual(2);
});
