import { test, expect } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { MessageActions, formatReplyTime } from "../src/MessageActions";
import { Reply, partitionReplyBlocks, pieces } from "../src/Reply";
import mentionStyles from "../src/mention.module.css";
import { turnSummaryText } from "../src/TurnIndicator";
import { DiffTab } from "../src/DiffTab";
import { BranchPicker } from "../src/BranchPicker";
import { ModelPicker } from "../src/ModelPicker";
import { resolveMode, selectModel, trySelectModel } from "../src/models";
import { DEFAULT_SETTINGS, loadSettings, saveSettings } from "../src/settings";
import { I18nProvider } from "../src/i18n";
import { en } from "../src/locales/en";
import { SettingsDialog } from "../src/SettingsDialog";
import { settingsStyles } from "../src/settingsStyles";
import { dockStyles } from "../src/dockStyles";
import { receive, type Chat, type Event } from "../src/chat";

test("Codex 浏览器指令按消息识别，流式、历史、摘要与复制一致", () => {
  const marker = '::browser-complete{title="Found preview"}';
  for (let i = 1; i < marker.length; i++) {
    const turn = stream([{ delta: marker.slice(0, i) }]);
    expect(partitionReplyBlocks(turn, "codex", true).copyText).toBe("");
    expect(partitionReplyBlocks(turn, "codex").copyText).toBe(marker.slice(0, i));
  }
  const escaped = '::browser-complete{title="a\\"}b"}';
  for (let i = 1; i < escaped.length; i++) {
    const turn = stream([{ delta: escaped.slice(0, i) }]);
    expect(partitionReplyBlocks(turn, "codex", true).copyText).toBe("");
  }
  expect(
    renderToStaticMarkup(<Reply agent="codex" turn={stream([{ delta: escaped }])} />),
  ).toContain("a&quot;}b");

  const emptyTitle = '::browser-complete{title=""}';
  const emptyTitleHtml = renderToStaticMarkup(
    <Reply agent="codex" turn={stream([{ delta: emptyTitle }])} />,
  );
  expect(emptyTitleHtml).toContain("browserComplete");
  expect(emptyTitleHtml).not.toContain("::browser-complete");

  const dupTurn = stream([{ delta: marker }, { boundary: true }, { delta: marker }]);
  const dupHtml = renderToStaticMarkup(<Reply agent="codex" turn={dupTurn} />);
  expect(dupHtml).not.toContain('class="group"');
  expect(dupHtml).not.toContain("M3 4h18v16H3z");

  const turn = stream([{ delta: marker }, { boundary: true }, { delta: "正文" }]);
  expect(partitionReplyBlocks(turn, "codex").copyText).toBe("正文");
  expect(turnSummaryText(turn, 180, "codex")).toBe("正文");
  expect(partitionReplyBlocks(turn, "agy").copyText).toContain(marker);
  const html = renderToStaticMarkup(<Reply agent="codex" turn={turn} />);
  expect(html).toContain("Found preview");
  expect(html).not.toContain("::browser-complete");
});

test("Codex 记忆引用合并去重，正文示例、空行与未知指令边界稳定", () => {
  const footer = "<oai-mem-citation>\n<citation_entries>\nMEMORY.md:1-2|note=[demo]\n</citation_entries>\n<rollout_ids>\n</rollout_ids>\n</oai-mem-citation>";
  const memoryReferences = [{ location: "MEMORY.md:1-2", note: "demo" }];
  const turn = stream([{ snapshot: "正文", memoryReferences }]);
  expect(partitionReplyBlocks(turn, "codex").references).toEqual(memoryReferences);
  expect(renderToStaticMarkup(<Reply agent="codex" turn={turn} />)).toContain("memoryReferences");
  for (const prefix of ["正文", "正文\n\n"]) {
    for (let i = 1; i <= footer.length; i++) {
      const partial = stream([{ delta: prefix + footer.slice(0, i) }]);
      expect(partitionReplyBlocks(partial, "codex", true).copyText.trim()).toBe("正文");
    }
    const result = partitionReplyBlocks(stream([{ delta: prefix + footer }]), "codex");
    expect(result.references).toEqual(memoryReferences);
    expect(result.copyText).toBe("正文");
  }

  const withEmptyLineAndRollout =
    "正文\n<oai-mem-citation>\n<citation_entries>\nMEMORY.md:1-2|note=[demo]\n\nNOTES.md:4-5|note=[extra]\n</citation_entries>\n<rollout_ids>\nrollout_1\n</rollout_ids>\n</oai-mem-citation>";
  const parsedExtra = partitionReplyBlocks(
    stream([{ delta: withEmptyLineAndRollout }]),
    "codex",
  );
  expect(parsedExtra.copyText).toBe("正文");
  expect(parsedExtra.references).toEqual([
    { location: "MEMORY.md:1-2", note: "demo" },
    { location: "NOTES.md:4-5", note: "extra" },
  ]);

  const mixed = stream([
    { messageId: "m1", snapshot: "第一段", memoryReferences },
    { boundary: true },
    {
      messageId: "m2",
      delta:
        "第二段\n<oai-mem-citation>\n<citation_entries>\nMEMORY.md:1-2|note=[demo]\nNOTES.md:3-4|note=[text]\n</citation_entries>\n<rollout_ids>\n</rollout_ids>\n</oai-mem-citation>",
    },
  ]);
  const mixedResult = partitionReplyBlocks(mixed, "codex");
  expect(mixedResult.copyText).toBe("第一段\n\n第二段");
  expect(mixedResult.references).toEqual([
    { location: "MEMORY.md:1-2", note: "demo" },
    { location: "NOTES.md:3-4", note: "text" },
  ]);

  for (const liveText of [
    "示例 `<oai-mem-citation>\n<citation_entries>",
    "```ts\nconst x = a <o",
  ]) {
    expect(
      partitionReplyBlocks(stream([{ delta: liveText }]), "codex", true).copyText,
    ).toBe(liveText);
  }

  for (const text of ["~~~xml\n" + footer + "\n~~~", "`" + footer + "`", footer + "\n后文", "::unknown{}", "~~~\n" + footer]) {
    expect(partitionReplyBlocks(stream([{ delta: text }]), "codex").copyText).toBe(text);
  }
});

test("消息代码块独立复制，流式围栏保留语言，行内代码不显示按钮", () => {
  for (const status of ["生成中", ""]) {
    const delta = "行内 `x`\n\n~~~\nfirst\n~~~\n\n~~~ts meta\n  second" + (status ? "" : "\n~~~");
    const html = renderToStaticMarkup(<Reply status={status} turn={stream([{ delta }])} />);
    expect(html.match(/aria-label="Copy code"/g)).toHaveLength(2);
    expect(html).toContain("<span>ts</span>");
    expect(html).toContain("  second");
  }
});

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
    { locale: "zh-CN", defaultPermissions: { codex: "auto", agy: "turbo" } },
    storage,
  );
  expect(loadSettings(storage)).toEqual({
    locale: "zh-CN",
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
  expect(html).toContain(en.reply.groupCount(2, en.reply.groupNouns.commandExecution));
  expect(html).toContain("echo OK\nOK");
  expect(html).toContain(en.reply.exitCode(0));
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
  expect(detachedHtml).toContain(en.branchPicker.busyDisabled);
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
      projectPath={"D:\\dev_work\\creel"}
      onOpenFile={() => {}}
    />,
  );
  expect(html).toContain(`class="${mentionStyles.fileRefLink}"`);
  expect(html).toContain(`class="${mentionStyles.inlineFileCode}"`);
  expect(html).toContain(mentionStyles.mentionPill);
  expect(html).toContain("<code>G:\\下载</code>");
  expect(html).toContain("<code>src/inside-fence.ts\n</code>");
  expect(html).not.toContain(`${mentionStyles.inlineFileCode}">src/inside-fence.ts`);
});

test("Reply 解码中文相对路径和 file:// 链接为可点击文件按钮", () => {
  const turn = stream([
    {
      delta:
        "[学习路线](drafts/89-青花鱼的AI学习笔记-学习路线V3.0.md#L5) 与 [绝对链接](file:///D:/dev_work/creel/docs/中文%20文档.md#L9) 与 [外链](javascript:alert(1))",
    },
  ]);
  const html = renderToStaticMarkup(
    <Reply
      turn={turn}
      projectPath={"D:\\dev_work\\creel"}
      onOpenFile={() => {}}
    />,
  );
  expect(html).toContain(
    en.markdown.clickToPreview("drafts/89-青花鱼的AI学习笔记-学习路线V3.0.md:5"),
  );
  expect(html).toContain(
    en.markdown.clickToPreview("docs/中文 文档.md:9"),
  );
  expect(html).not.toContain("%E9%9D%92");
  expect(html).toContain("<span>外链</span>");
  expect(html).not.toContain("javascript:");
});

test("Reply 渲染项目外尖括号 file:// 图片链接和 https 链接，并保持 javascript: 无效", () => {
  const turn = stream([
    {
      delta:
        "[高清原图](<file:///C:/Users/Spring/.codex/generated_images/t1/exec-1.png>) 与 [文档](https://example.com/guide) 与 [危险](javascript:alert(1))",
    },
  ]);
  const htmlWithBrowser = renderToStaticMarkup(
    <Reply
      turn={turn}
      projectPath={"D:\\dev_work\\creel"}
      onOpenFile={() => {}}
      onOpenUrl={() => {}}
    />,
  );
  expect(htmlWithBrowser).toContain(
    en.markdown.clickToPreview(
      "C:/Users/Spring/.codex/generated_images/t1/exec-1.png",
    ),
  );
  expect(htmlWithBrowser).toContain('title="https://example.com/guide"');
  expect(htmlWithBrowser).toContain("<span>危险</span>");
  expect(htmlWithBrowser).not.toContain("javascript:");

  const htmlDefault = renderToStaticMarkup(
    <Reply
      turn={turn}
      projectPath={"D:\\dev_work\\creel"}
      onOpenFile={() => {}}
    />,
  );
  expect(htmlDefault).toContain('href="https://example.com/guide"');
  expect(htmlDefault).toContain('target="_blank"');
});

test("Reply 将已完成的 imageGeneration 卡片提升到折叠过程之外并保留运行态在过程内", () => {
  const doneTurn = {
    question: "画一张图",
    reply: "画好了",
    blocks: [
      { id: "c1", kind: "commandExecution", label: "Command", status: "completed" },
      {
        id: "img-1",
        kind: "imageGeneration",
        label: "Image generation",
        status: "completed",
        duration: 43391,
        imagePath: "C:\\Users\\demo\\.codex\\generated_images\\t1\\exec-1.png",
      },
      { id: "c2", kind: "commandExecution", label: "Command", status: "completed" },
      "画好了",
    ],
  };
  const part = partitionReplyBlocks(doneTurn, "codex");
  expect(part.hasProcessFold).toBe(true);
  expect(part.outerBlocks.map((b) => b.id)).toEqual(["img-1"]);
  expect(part.processBlocks.every((b) => typeof b === "string" || b.id !== "img-1")).toBe(true);
  expect(part.copyText).toBe("画好了");

  const html = renderToStaticMarkup(
    <Reply turn={doneTurn} agent="codex" onOpenFile={() => {}} />,
  );
  expect(html).toContain('class="genImgCard"');
  expect(html).toContain("exec-1.png");
  expect(html).toContain(en.reply.generatedImageOpenTab);

  const runningTurn = {
    question: "画一张图",
    reply: "",
    blocks: [
      {
        id: "img-run",
        kind: "imageGeneration",
        label: "Image generation",
        status: "in_progress",
      },
    ],
  };
  const runPart = partitionReplyBlocks(runningTurn, "codex", true);
  expect(runPart.outerBlocks).toEqual([]);
  const runHtml = renderToStaticMarkup(
    <Reply turn={runningTurn} agent="codex" status="generating" />,
  );
  expect(runHtml).toContain(en.activityKinds.imageGeneration);
  expect(runHtml).not.toContain('class="genImgCard"');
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

test("ModelPicker 模型列表将返回按钮置于滚动容器之外", () => {
  const html = renderToStaticMarkup(
    <ModelPicker
      chat={{
        id: "m2",
        agent: "codex",
        project: { id: 1, path: "demo" },
        draft: "",
        status: "",
        turns: [],
        catalog: {
          model: "gpt-a",
          models: [
            { value: "gpt-a", name: "GPT A", levels: [{ value: "medium" }] },
            { value: "gpt-b", name: "GPT B", levels: [{ value: "low" }] },
          ],
          levels: [{ value: "medium" }],
          effort: "medium",
        },
      }}
      native={true}
      menu="models"
      setMenu={() => {}}
      loadModels={() => {}}
      changeLevel={() => {}}
    />,
  );
  expect(html).toContain('data-view="models"');
  expect(html).toMatch(
    /<button id="back"[\s\S]*?<\/button><div class="modelList"><button data-model="gpt-a"/,
  );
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
  expect(safeHtml).toContain(en.permissionModes["read-only"].description);
  expect(safeHtml).toContain(en.permissionModes.ask.description);
  expect(safeHtml).not.toContain(settingsStyles["settings-risky-note"]);
  expect(safeHtml).not.toContain(`${settingsStyles["settings-hint"]} ${settingsStyles.risky}`);

  const riskyHtml = renderToStaticMarkup(
    <SettingsDialog
      open={true}
      initialSection="permissions"
      onClose={() => {}}
      settings={{ locale: "en", defaultPermissions: { codex: "full", agy: "turbo" } }}
      onChange={() => {}}
    />,
  );
  expect(riskyHtml).toContain(`${settingsStyles["settings-hint"]} ${settingsStyles.risky}`);
  expect(riskyHtml).toContain(en.permissionModes.full.description);
  expect(riskyHtml).toContain(en.permissionModes.turbo.description);
  expect(riskyHtml).not.toContain(settingsStyles["settings-risky-note"]);
});

test("文件读写与编辑活动渲染为文件/Diff 动作行，不再内联展开全文，失败时保留错误详情", () => {
  const diffText =
    "--- a/src/style.css\n+++ b/src/style.css\n@@ -1,2 +1,3 @@\n body {}\n-old\n+new1\n+new2\n";
  const turn = stream([
    {
      activity: {
        id: "e1",
        kind: "edit",
        label: "File /d:/dev_work/creel/src/style.css",
        status: "in_progress",
        files: [{ path: "/d:/dev_work/creel/src/style.css", line: 2 }],
      },
    },
    {
      activity: {
        id: "e1",
        kind: "edit",
        status: "completed",
        files: [
          {
            path: "/d:/dev_work/creel/src/style.css",
            additions: 2,
            deletions: 1,
            diff: diffText,
          },
        ],
      },
    },
    {
      activity: {
        id: "e2",
        kind: "fileChange",
        status: "completed",
        files: [
          {
            path: "src/dock.ts",
            additions: 5,
            deletions: 0,
            diff: "--- a/src/dock.ts\n+++ b/src/dock.ts\n@@ -1,1 +1,2 @@\n a\n+b\n",
          },
        ],
      },
    },
    {
      activity: {
        id: "r1",
        kind: "read",
        status: "completed",
        files: [{ path: "/d:/dev_work/creel/src/main.tsx", line: 42 }],
      },
    },
    {
      activity: {
        id: "e3",
        kind: "edit",
        status: "failed",
        detail: "EACCES: permission denied",
        files: [{ path: "src/locked.ts" }],
      },
    },
  ]);

  // 合并后应保留首次 line 并补齐 diff 统计
  const firstAct = turn.blocks?.[0];
  expect(typeof firstAct !== "string" && firstAct?.files?.[0]?.line).toBe(2);
  expect(typeof firstAct !== "string" && firstAct?.files?.[0]?.additions).toBe(2);

  const html = renderToStaticMarkup(
    <Reply
      turn={turn}
      projectPath="D:\\dev_work\\creel"
      onOpenFile={() => {}}
      onOpenDiff={() => {}}
    />,
  );
  // 连续的 edit + fileChange 合并为 2 项编辑，并展示可点击文件名与 +N -M Diff 按钮
  expect(html).toContain(en.reply.groupCount(2, en.reply.groupNouns.edit));
  expect(html).toContain('class="fileOpFile"');
  expect(html).toContain("style.css");
  expect(html).toContain('class="fileOpDiff"');
  expect(html).toContain("+2");
  expect(html).toContain("-1");
  expect(html).toContain(en.reply.fileVerbs.readDone);
  expect(html).toContain("main.tsx");
  // 不应把 diff 正文直接内联在对话流里
  expect(html).not.toContain("+new2");
  // 失败项应保留错误详情折叠
  expect(html).toContain(en.reply.viewErrorDetails);
  expect(html).toContain("EACCES: permission denied");

  // DiffTab 渲染 unified diff、统计与打开文件按钮
  const diffHtml = renderToStaticMarkup(
    <DiffTab
      projectLabel="creel"
      payload={{
        key: "e1:0:src/style.css",
        path: "src/style.css",
        projectId: 1,
        diff: diffText,
        additions: 2,
        deletions: 1,
        line: 2,
        inProject: true,
      }}
      onOpenFile={() => {}}
    />,
  );
  expect(diffHtml).toContain(`class="${dockStyles.dvPatch}"`);
  expect(diffHtml).toContain(`class="${dockStyles.dvLine} ${dockStyles.insert}"`);
  expect(diffHtml).toContain(`class="${dockStyles.dvLine} ${dockStyles.delete}"`);
  expect(diffHtml).toContain("src");
  expect(diffHtml).toContain("style.css");
  expect(diffHtml).toContain(en.diffTab.openFileBtn);
  expect(diffHtml).toContain("new2");
  expect(diffHtml).toContain("@@ -1,2 +1,3 @@");
  expect(diffHtml).not.toContain(dockStyles.dvTruncated);

  // 截断时展示提示，且项目外相对路径不渲染无效的打开文件按钮
  const truncHtml = renderToStaticMarkup(
    <DiffTab
      projectLabel="creel"
      payload={{
        key: "e2:0:huge.txt",
        path: "huge.txt",
        projectId: 1,
        diff: diffText,
        inProject: false,
        truncated: true,
      }}
      onOpenFile={() => {}}
    />,
  );
  expect(truncHtml).toContain(en.diffTab.truncatedHint);
  expect(truncHtml).not.toContain(dockStyles.dvOpenBtn);
});

test("Reply 操作栏独立成行并展示完成时间（回退开始时间与文本时间）", () => {
  const now = new Date(2026, 11, 24, 16, 26, 0).getTime();
  const sameYearTs = new Date(2026, 9, 10, 18, 7, 5).getTime();
  const prevYearTs = new Date(2025, 9, 10, 0, 5, 9).getTime();

  expect(formatReplyTime(sameYearTs, "zh-CN", undefined, now)).toBe(
    "10月10日 18:07",
  );
  expect(formatReplyTime(prevYearTs, "zh-CN", undefined, now)).toBe(
    "2025年10月10日 00:05",
  );
  expect(formatReplyTime(sameYearTs, "en", undefined, now)).toBe(
    "Oct 10, 18:07",
  );
  expect(formatReplyTime(undefined, "zh-CN", "18:07", now)).toBe("18:07");
  expect(formatReplyTime(0, "zh-CN", "18:07", now)).toBe("18:07");
  expect(formatReplyTime(-1, "zh-CN", undefined, now)).toBe("");
  expect(formatReplyTime(Number.NaN, "zh-CN", undefined, now)).toBe("");
  expect(formatReplyTime(Number.POSITIVE_INFINITY, "zh-CN", "18:07", now)).toBe(
    "18:07",
  );

  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        turn={{
          question: "hi",
          reply: "已完成部署",
          notice: "",
          outcome: "completed",
          started: sameYearTs - 10_000,
          ended: sameYearTs,
        }}
      />
    </I18nProvider>,
  );
  const progressIdx = html.indexOf('class="progress ');
  const actionsIdx = html.indexOf('class="replyActions"');
  expect(progressIdx).toBeGreaterThan(-1);
  expect(actionsIdx).toBeGreaterThan(progressIdx);
  expect(html).toContain("用时 10 秒");
  expect(html).toContain("</small><div class=\"replyActions\">");
  expect(html).toContain('class="copy"');
  expect(html).toContain('class="replyTime"');
  expect(html).toContain("10月10日 18:07");
  expect(html).toContain(`dateTime="${new Date(sameYearTs).toISOString()}"`);

  const processHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        turn={{
          question: "hi",
          reply: "最终结论",
          notice: "",
          outcome: "completed",
          started: 0,
          ended: 3_723_000,
          blocks: [
            { id: "r1", kind: "reasoning", status: "completed", detail: "先排查配置" },
            { id: "c1", kind: "commandExecution", status: "completed", command: "echo ok" },
            "最终结论",
          ],
        }}
      />
    </I18nProvider>,
  );
  const foldIdx = processHtml.indexOf("turnProcess");
  const finalIdx = processHtml.indexOf("最终结论");
  expect(foldIdx).toBeGreaterThan(-1);
  expect(finalIdx).toBeGreaterThan(foldIdx);
  expect(processHtml).toContain("用时 1 小时 2 分 3 秒");
  expect(processHtml).toContain("先排查配置");
  expect(processHtml).not.toContain('class="progress ');

  const hourOnlyHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        turn={{
          question: "hi",
          reply: "完成",
          notice: "",
          outcome: "completed",
          started: 0,
          ended: 3_600_000,
          blocks: [{ id: "r-empty", kind: "reasoning", status: "completed" }, "完成"],
        }}
      />
    </I18nProvider>,
  );
  expect(hourOnlyHtml).not.toContain("turnProcess");
  expect(hourOnlyHtml).toContain("用时 1 小时");

  const userHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <MessageActions
        text="帮我部署测试环境"
        ts={sameYearTs - 10_000}
        label="复制消息"
        align="right"
      />
    </I18nProvider>,
  );
  expect(userHtml).toContain('class="replyActions right"');
  expect(userHtml).toContain('class="copy"');
  expect(userHtml).toContain('class="replyTime"');
  expect(userHtml).toContain("10月10日 18:06");

  const imgOnlyHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <MessageActions ts={sameYearTs} label="复制消息" align="right" />
    </I18nProvider>,
  );
  expect(imgOnlyHtml).toContain('class="replyTime"');
  expect(imgOnlyHtml).not.toContain('class="copy"');
});

test("Reply 结构化渲染子 Agent、协作等待与 sleep 卡片", () => {
  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        turn={{
          question: "spawn",
          reply: "",
          notice: "",
          blocks: [
            {
              id: "sub:t1",
              kind: "subAgent",
              label: "reply",
              status: "in_progress",
              subAgent: {
                threadId: "t1",
                path: "/root/reply",
                model: "gpt-6.3-astra",
                state: "running",
                lastMessage: "SUB-OK",
              },
            },
            {
              id: "wait-1",
              kind: "collabAgentToolCall",
              toolName: "wait",
              label: "wait",
              status: "completed",
            },
            {
              id: "sleep-1",
              kind: "sleep",
              label: "Sleep",
              duration: 4000,
              status: "completed",
            },
          ],
        }}
      />
    </I18nProvider>,
  );
  expect(html).toContain('data-activity-id="sub:t1"');
  expect(html).toContain("子 Agent · reply");
  expect(html).toContain("gpt-6.3-astra");
  expect(html).toContain("回报摘要: SUB-OK");
  expect(html).toContain("等待子 Agent");
  expect(html).toContain("等待");
  expect(html).toContain("4 秒");
});

test("Reply 不再内嵌步骤清单卡片", () => {
  const html = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        status="running"
        turn={{
          question: "重构",
          reply: "",
          notice: "",
          plan: {
            explanation: "先核对再修改",
            steps: [
              { title: "检查协议", status: "completed" },
              { title: "更新适配器", status: "in_progress" },
            ],
          },
          blocks: [
            { id: "c1", kind: "commandExecution", status: "completed", command: "echo ok" },
          ],
        }}
      />
    </I18nProvider>,
  );
  expect(html).not.toContain("stepPlan");
  expect(html).toContain("turnProcess");
});

test("live turnProcess places .live class on summary rather than details", () => {
  const html = renderToStaticMarkup(
    <I18nProvider locale="zh-CN">
      <Reply
        status="running"
        turn={{
          id: "t-live-dot",
          question: "测试",
          reply: "",
          notice: "",
          started: Date.now() - 1000,
          blocks: [
            { id: "c1", kind: "commandExecution", status: "in_progress", command: "echo hi" },
          ],
        }}
      />
    </I18nProvider>,
  );
  expect(html).toContain('<details class="turnProcess" open="">');
  expect(html).toContain('<summary class="live">');
});

test("Reply 执行中隐藏操作栏，结束后仅针对最终正文展示操作栏且排除过程过渡语", () => {
  const started = new Date(2026, 11, 26, 16, 26, 0).getTime();
  const ended = new Date(2026, 11, 26, 16, 28, 0).getTime();

  // 1. 执行中：即使已有过程文本与流式正文，也不渲染复制与时间
  const liveProcessTurn = {
    question: "帮我修一下",
    reply: "先查下文件\n\n正在输出结论",
    notice: "",
    started,
    blocks: [
      "先查下文件",
      { id: "r1", kind: "read", status: "in_progress", files: [{ path: "src/Reply.tsx" }] },
      "正在输出结论",
    ],
  };
  const liveHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={liveProcessTurn} status="replying" />
    </I18nProvider>,
  );
  expect(liveHtml).not.toContain('class="replyActions"');
  expect(liveHtml).not.toContain('class="copy"');
  expect(liveHtml).not.toContain('class="replyTime"');

  // 2. 结束后有过程折叠与最终正文：只复制折叠区之后的最终正文，并展示完成时间
  const doneWithFoldTurn = {
    question: "帮我修一下",
    reply: "先查下文件\n\n已修复并验证通过。\n\n改动见 Reply.tsx。",
    notice: "",
    outcome: "completed",
    started,
    ended,
    blocks: [
      "先查下文件",
      { id: "r1", kind: "read", status: "completed", files: [{ path: "src/Reply.tsx" }] },
      "已修复并验证通过。",
      "改动见 Reply.tsx。",
    ],
  };
  expect(partitionReplyBlocks(doneWithFoldTurn).copyText).toBe(
    "已修复并验证通过。\n\n改动见 Reply.tsx。",
  );
  const doneHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={doneWithFoldTurn} />
    </I18nProvider>,
  );
  expect(doneHtml).toContain('class="replyActions"');
  expect(doneHtml).toContain('class="copy"');
  expect(doneHtml).toContain('class="replyTime"');
  expect(doneHtml).toContain("12月26日 16:28");

  // 3. 结束后只有过程过渡语、没有最终正文（如中途停止或纯工具结束）：不显示操作栏
  const stoppedNoTailTurn = {
    question: "帮我修一下",
    reply: "先查下文件",
    notice: "",
    outcome: "stopped",
    started,
    ended,
    blocks: [
      "先查下文件",
      { id: "r1", kind: "read", status: "stopped", files: [{ path: "src/Reply.tsx" }] },
    ],
  };
  expect(partitionReplyBlocks(stoppedNoTailTurn).copyText).toBe("");
  const stoppedHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={stoppedNoTailTurn} />
    </I18nProvider>,
  );
  expect(stoppedHtml).not.toContain('class="replyActions"');
  expect(stoppedHtml).not.toContain('class="copy"');

  // 4. 纯对话（无过程折叠）与历史回放（无 blocks）：保留完整回复正文
  expect(
    partitionReplyBlocks({
      question: "hi",
      reply: "第一段\n\n第二段",
      notice: "",
    }).copyText,
  ).toBe("第一段\n\n第二段");
});

test("运行态状态文案应用 statusShimmer，完成与失败态移除扫光", () => {
  const started = Date.now() - 3000;
  const liveHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        status="thinking"
        turn={{
          question: "测试",
          reply: "",
          notice: "",
          started,
          blocks: [
            { id: "r1", kind: "reasoning", status: "in_progress", detail: "分析中" },
            { id: "f1", kind: "other", status: "in_progress", files: [{ path: "src/a.ts" }] },
            { id: "c1", kind: "commandExecution", status: "in_progress", command: "bun test" },
            { id: "c2", kind: "commandExecution", status: "completed", command: "echo ok" },
          ],
        }}
      />
    </I18nProvider>,
  );
  // 过程标题圆点仍保留在 summary.live，扫光仅作用在文字 span 上
  expect(liveHtml).toContain('<summary class="live"><span class="turnProcessLabel"><span class="statusShimmer">思考中</span>');
  expect(liveHtml).toContain('<span class="clip statusShimmer" title="思考中">思考中</span>');
  expect(liveHtml).toContain('<span class="fileOpVerb statusShimmer">正在处理</span>');
  expect(liveHtml).toContain('<span class="statusShimmer">1 项进行中</span>');
  expect(liveHtml).toContain('<span class="clip statusShimmer" title="命令">命令</span>');
  expect(liveHtml).toContain('<span class="clip" title="命令">命令</span><span>已完成</span>');

  // 无过程折叠的 progress.live 也只给阶段文字加扫光
  const liveProgressHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        status="thinking"
        turn={{ question: "测试", reply: "输出", notice: "", started }}
      />
    </I18nProvider>,
  );
  expect(liveProgressHtml).toContain('<small class="progress live"><span class="statusShimmer">思考中</span>');

  // 等待审批与子 Agent 已出错（即使外层仍为 in_progress）不扫光
  const waitingHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        status="waiting_approval"
        turn={{
          question: "测试",
          reply: "",
          notice: "",
          started,
          blocks: [
            {
              id: "sa-err",
              kind: "subAgent",
              status: "in_progress",
              subAgent: { role: "helper", state: "errored" },
            },
          ],
        }}
      />
    </I18nProvider>,
  );
  expect(waitingHtml).toContain('<summary class="live"><span class="turnProcessLabel">等待审批');
  expect(waitingHtml).not.toContain("statusShimmer");

  // 已完成或失败态不应用扫光
  const doneHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        turn={{
          question: "测试",
          reply: "完成",
          notice: "",
          outcome: "completed",
          started,
          ended: started + 2000,
          blocks: [
            { id: "r1", kind: "reasoning", status: "completed", detail: "分析完毕" },
            { id: "f1", kind: "read", status: "failed", files: [{ path: "src/a.ts" }] },
            { id: "f2", kind: "edit", status: "completed", files: [{ path: "src/b.ts" }] },
          ],
        }}
      />
    </I18nProvider>,
  );
  expect(doneHtml).not.toContain("statusShimmer");
  expect(doneHtml).toContain('title="已思考"');
});

test("scheduled history folds quiet details and preserves malformed text", () => {
  const render = (reply: string, quiet = false) => renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply agent="codex" turn={{
        question: "", notice: "", automation: true, reply, blocks: [reply],
        automationDecision: quiet ? "DONT_NOTIFY" : undefined,
      }} />
    </I18nProvider>,
  );
  const silent = render("no change", true);
  expect(silent).toMatch(/<details[^>]*><summary>.*静默执行.*<\/summary>.*no change.*<\/details>/);
  expect(silent).not.toContain(" open=");
  expect(render("&lt;heartbeat>broken")).toContain("&lt;heartbeat&gt;broken");
});

test("model refresh reports empty and obsolete selections without throwing during render", () => {
  const data = { models: [], levels: [], model: "" };
  expect(trySelectModel(data).error).toContain("MODEL_NONE_AVAILABLE");
  const available = { ...data, models: [{ value: "a" }], model: "a" };
  expect(trySelectModel(available, "missing").error).toContain("MODEL_UNAVAILABLE");
  expect(trySelectModel(available).catalog?.model).toBe("a");
});
