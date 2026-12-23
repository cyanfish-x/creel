import { test, expect } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { Reply, pieces } from "../src/Reply";
import { BranchPicker } from "../src/BranchPicker";
import { ModelPicker } from "../src/ModelPicker";
import { resolveMode, selectModel } from "../src/models";
import { DEFAULT_SETTINGS, loadSettings, saveSettings } from "../src/settings";
import { SettingsDialog } from "../src/SettingsDialog";
import { receive, type Chat, type Event } from "../src/chat";

function stream(events: Event[]) {
  let chats: Chat[] = [
    {
      agent: "codex",
      id: "a",
      project: { id: 1, path: "demo" },
      draft: "",
      status: "生成中",
      turns: [{ question: "", reply: "", notice: "" }],
    },
  ];
  for (const e of events) chats = receive(chats, "a", 0, e, 100);
  return chats[0].turns[0];
}

test("流式 Markdown 保留段落、表格对齐、路径、加粗与围栏，不执行 HTML 或远程图片", () => {
  const turn = stream([
    { delta: "检查 `G:\\下载`\n\n|类别|数量|\n|---|---:|\n|**合" },
    {
      delta:
        "计**|41|\n\n```ts\n1 < 2\n```\n\n<script>alert(1)</script>\n\n![图](https://invalid.example/test)",
    },
  ]);
  const html = renderToStaticMarkup(<Reply turn={turn} />);
  for (const expected of [
    "<table>",
    "<strong>合计</strong>",
    "text-align:right",
    "<code>G:\\下载</code>",
    "1 &lt; 2",
  ])
    expect(html).toContain(expected);
  expect(html).not.toMatch(/<script|<img/);
});
test("工具增量按 ID 原位更新，不能拼接前后两条正文", () => {
  const turn = stream([
    { delta: "开始" },
    { activity: { id: "a", label: "分析", status: "pending" } },
    { delta: "之后" },
    { activity: { id: "a", status: "completed", detail: "结果" } },
    { boundary: true },
    { delta: "完成" },
  ]);
  expect(turn.blocks).toEqual([
    "开始",
    {
      id: "a",
      label: "分析",
      start: 100,
      duration: 0,
      status: "completed",
      detail: "结果",
    },
    "之后",
    "完成",
  ]);
  expect(turn.reply).toBe("开始\n\n之后\n\n完成");
});
test("切换模型时不沿用不支持的档位，无档位时不传 effort", () => {
  const data = {
    model: "a",
    models: [
      { value: "a", levels: [{ value: "high" }] },
      { value: "b", levels: [{ value: "low" }] },
      { value: "c", levels: [], effort: "low" },
    ],
    levels: [],
    effort: "high",
  };
  expect(selectModel(data, "b").effort).toBe("low");
  expect(selectModel(data, "c").effort).toBeUndefined();
  expect(() => selectModel(data, "missing")).toThrow();
  expect(data.effort).toBe("high");
});
test("切换模型或 Agent 时保留权限意图，跨端映射等价档位", () => {
  const agy = [{ value: "ask" }, { value: "turbo" }];
  const codex = [
    { value: "read-only" },
    { value: "on-request" },
    { value: "auto" },
    { value: "full" },
  ];
  expect(resolveMode(agy, "turbo", "ask")).toBe("turbo");
  expect(resolveMode(codex, "turbo", "read-only")).toBe("full");
  expect(resolveMode(agy, "full", "ask")).toBe("turbo");
  expect(resolveMode(agy, "on-request", "ask")).toBe("ask");
  expect(resolveMode(codex, "ask", "read-only")).toBe("on-request");
  expect(resolveMode(codex, "auto", "read-only")).toBe("auto");
});
test("设置持久化默认权限，异常值回退到保守默认值", () => {
  const map = new Map<string, string>();
  const storage = {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
  } as Storage;
  expect(loadSettings(storage)).toEqual(DEFAULT_SETTINGS);
  saveSettings(
    { defaultPermissions: { codex: "auto", agy: "turbo" } },
    storage,
  );
  expect(loadSettings(storage)).toEqual({
    defaultPermissions: { codex: "auto", agy: "turbo" },
    defaultModels: {},
  });
  storage.setItem(
    "creel.settings.v1",
    JSON.stringify({ defaultPermissions: { codex: "invalid", agy: "bad" } }),
  );
  expect(loadSettings(storage)).toEqual(DEFAULT_SETTINGS);
});
test("快照原位修正正文，命令输出增量由结果覆盖，同类连续归并", () => {
  const turn = stream([
    { delta: "旧", messageId: "a" },
    {
      activity: {
        kind: "commandExecution",
        id: "1",
        status: "in_progress",
        command: "echo OK",
      },
    },
    { activity: { id: "1", append: "O" } },
    { snapshot: "新", messageId: "a" },
    { activity: { id: "1", detail: "OK", status: "completed", exit: 0 } },
    { activity: { kind: "commandExecution", id: "2", status: "failed" } },
    { delta: "尾", messageId: "b" },
  ]);
  expect(turn.reply).toBe("新\n\n尾");
  const html = renderToStaticMarkup(<Reply turn={turn} />);
  expect(html).toContain("2 项命令");
  expect(html).toContain("echo OK\nOK");
  expect(html).toContain("退出码 0");
});
test("流式补全只用于展示，围栏内不切段，表头等待分隔行", () => {
  const raw = "前言\n\n**未完";
  const turn = stream([{ delta: raw }]);
  expect(renderToStaticMarkup(<Reply turn={turn} status="回复中" />)).toContain(
    "<strong>未完</strong>",
  );
  expect(turn.reply).toBe(raw);
  expect(pieces("|标题|值|\n|--")).toEqual([""]);
  const code = "```js\n" + "x".repeat(800) + "\n\ny\n```\n\n";
  expect(pieces(code + "正文")).toEqual([code, "正文"]);
});
test("BranchPicker 非仓库不渲染，正常分支与游离 HEAD 显示正确且生成中禁用", () => {
  const noop = () => {};
  const base = {
    project: 1,
    projectLabel: "creel",
    busy: false,
    open: false,
    toggle: noop,
    close: noop,
    onStatus: noop,
    onChanged: noop,
  };
  expect(
    renderToStaticMarkup(<BranchPicker {...base} status={null} />),
  ).toBe("");
  const mainHtml = renderToStaticMarkup(
    <BranchPicker
      {...base}
      status={{
        root: "/repo",
        branch: "main",
        oid: "1234567890",
        upstream: "",
        ahead: 0,
        behind: 0,
        version: "1",
        files: [],
      }}
    />,
  );
  expect(mainHtml).toContain("main");
  expect(mainHtml).not.toContain("disabled=");
  const detachedHtml = renderToStaticMarkup(
    <BranchPicker
      {...base}
      busy
      status={{
        root: "/repo",
        branch: "",
        oid: "abcdef123456",
        upstream: "",
        ahead: 0,
        behind: 0,
        version: "1",
        files: [],
      }}
    />,
  );
  expect(detachedHtml).toContain("HEAD · abcdef1");
  expect(detachedHtml).toContain("disabled=");
  expect(detachedHtml).toContain("生成中暂不可切换分支");
});

test("Reply 将项目内文件链接、@路径 和路径型行内代码渲染为可点击按钮", () => {
  const turn = stream([
    {
      delta:
        "见 [main.tsx](src/main.tsx#L12)、`src/dock.ts:30`、@package.json 和 `G:\\下载`\n\n```\nsrc/inside-fence.ts\n```",
    },
  ]);
  const html = renderToStaticMarkup(
    <Reply
      turn={turn}
      projectPath="D:\\dev_work\\creel"
      onOpenFile={() => {}}
    />,
  );
  expect(html).toContain('class="fileRefLink"');
  expect(html).toContain('class="inlineFileCode"');
  expect(html).toContain('class="mentionPill"');
  expect(html).toContain("<code>G:\\下载</code>");
  expect(html).toContain("<code>src/inside-fence.ts\n</code>");
  expect(html).not.toContain("inlineFileCode\">src/inside-fence.ts");
});

test("ModelPicker 在模型名前渲染当前助手图标", () => {
  const html = renderToStaticMarkup(
    <ModelPicker
      chat={{
        id: "m1",
        agent: "codex",
        project: { id: 1, path: "demo" },
        draft: "",
        status: "",
        turns: [],
        catalog: {
          model: "gpt-test",
          models: [
            { value: "gpt-test", name: "GPT Test", levels: [{ value: "medium" }] },
          ],
          levels: [{ value: "medium" }],
          effort: "medium",
        },
      }}
      native={true}
      menu=""
      setMenu={() => {}}
      loadModels={() => {}}
      changeLevel={() => {}}
    />,
  );
  expect(html).toMatch(/<button[^>]*id="effort"[^>]*><svg[^>]*>[\s\S]*?<\/svg><span>GPT Test<\/span>/);
});

test("权限设置页以图标悬停气泡展示说明，高风险权限标记警示态", () => {
  const safeHtml = renderToStaticMarkup(
    <SettingsDialog
      open={true}
      initialSection="permissions"
      onClose={() => {}}
      settings={DEFAULT_SETTINGS}
      onChange={() => {}}
    />,
  );
  expect(safeHtml).toContain('role="tooltip"');
  expect(safeHtml).toContain('aria-describedby="settings-perm-tip-codex"');
  expect(safeHtml).toContain('aria-describedby="settings-perm-tip-agy"');
  expect(safeHtml).toContain("仅允许读取，执行命令或修改前询问");
  expect(safeHtml).toContain("执行命令前需要你审批");
  expect(safeHtml).not.toContain("settings-risky-note");
  expect(safeHtml).not.toContain("settings-hint risky");

  const riskyHtml = renderToStaticMarkup(
    <SettingsDialog
      open={true}
      initialSection="permissions"
      onClose={() => {}}
      settings={{ defaultPermissions: { codex: "full", agy: "turbo" } }}
      onChange={() => {}}
    />,
  );
  expect(riskyHtml).toContain("settings-hint risky");
  expect(riskyHtml).toContain("可不受限制地访问网络和本机文件");
  expect(riskyHtml).toContain("自动批准所有命令与工具，不受限制");
  expect(riskyHtml).not.toContain("settings-risky-note");
});
