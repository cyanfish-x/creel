import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { receive, running, type Chat } from "../src/chat";
import {
  collectOverviewTasks,
  countActiveOverviewTasks,
  latestStepPlan,
} from "../src/overview";
import { OverviewPopover } from "../src/OverviewPopover";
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
  // 活跃任务优先，且不收集普通 read 文件操作和旧轮次普通同步命令
  expect(summary.tasks.map((t) => t.id)).toEqual([
    "sub-live",
    "cmd-bg",
    "1:idx-3",
    "old-sub",
  ]);
  expect(summary.tasks.find((t) => t.id === "sub-live")?.locatable).toBe(true);
  expect(summary.tasks.find((t) => t.id === "1:idx-3")?.locatable).toBe(false);

  const filtered = collectOverviewTasks(chat, new Set(["0:old-sub", "1:idx-3"]));
  expect(filtered.tasks.map((t) => t.id)).toEqual(["sub-live", "cmd-bg"]);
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
  expect(html).toContain('class="overviewBadge">1</span>');
  expect(html).toContain(zhCN.overview.triggerActiveAria(1));
  expect(html).toContain(zhCN.overview.terminal);
  expect(html).toContain('class="overviewPopover"');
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
