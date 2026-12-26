import { expect, test } from "bun:test";
import { createRef } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { Turn } from "../src/chat";
import { I18nProvider } from "../src/i18n";
import { zhCN } from "../src/locales/zh-CN";
import {
  TurnIndicator,
  formatTurnTime,
  pickActiveTurnIndex,
  stripMarkdownSummary,
  turnSummaryText,
  turnTitleText,
} from "../src/TurnIndicator";

function makeTurn(overrides?: Partial<Turn>): Turn {
  return {
    question: "问题",
    reply: "",
    notice: "",
    ...overrides,
  };
}

test("stripMarkdownSummary cleans common markdown syntax and truncates", () => {
  const md = [
    "### 发版完成",
    "",
    "已按 **柔和层叠** 完成 [迁移](https://example.com) 与 `TurnIndicator`：",
    "- 项目一",
    "- ![图](a.png) 项目二",
    "```ts",
    "const x = 1;",
    "```",
  ].join("\n");

  const result = stripMarkdownSummary(md);
  expect(result).toContain("发版完成");
  expect(result).toContain("柔和层叠");
  expect(result).toContain("迁移");
  expect(result).toContain("TurnIndicator");
  expect(result).not.toContain("###");
  expect(result).not.toContain("**");
  expect(result).not.toContain("https://example.com");
  expect(result).not.toContain("```");

  const truncated = stripMarkdownSummary("a".repeat(200), 20);
  expect(truncated.length).toBe(21);
  expect(truncated.endsWith("…")).toBe(true);
});

test("turnTitleText and turnSummaryText handle fallbacks", () => {
  expect(turnTitleText(makeTurn({ question: "  继续\n  执行 " }), "图片对话")).toBe(
    "继续 执行",
  );
  expect(
    turnTitleText(
      makeTurn({
        question: "   ",
        images: [{ id: "1", mime: "image/png", size: 10, name: "a.png" }],
      }),
      "图片对话",
    ),
  ).toBe("图片对话");

  expect(
    turnSummaryText(
      makeTurn({
        reply: "**直接回复**",
        blocks: ["块文本"],
      }),
    ),
  ).toBe("直接回复");
  expect(
    turnSummaryText(
      makeTurn({
        reply: "",
        blocks: [{ id: "a1", kind: "command", status: "completed" }, "从块提取"],
      }),
    ),
  ).toBe("从块提取");
  expect(turnSummaryText(makeTurn({ reply: "", error: "失败了" }))).toBe("失败了");
  expect(turnSummaryText(makeTurn({ reply: "", notice: "已拒绝" }))).toBe("已拒绝");
  expect(turnSummaryText(makeTurn({ reply: "" }))).toBe("");
  expect(
    turnSummaryText(
      makeTurn({
        reply: '::browser-complete{title="Preview"}\n\n完成',
        blocks: ['::browser-complete{title="Preview"}', "完成"],
      }),
      180,
      "codex",
    ),
  ).toBe("完成");
  expect(
    turnSummaryText(
      makeTurn({
        reply: '正文\n<oai-mem-citation>\n<citation_entries>',
        blocks: ['正文\n<oai-mem-citation>\n<citation_entries>'],
      }),
      180,
      "codex",
      true,
    ),
  ).toBe("正文");
});

test("formatTurnTime formats localized date-time and respects fallback", () => {
  const ts = new Date(2026, 11, 24, 22, 38).getTime();
  expect(formatTurnTime(ts, "zh-CN")).toBe("2026年12月24日 22:38");
  expect(formatTurnTime(ts, "en")).toBe("Dec 24, 2026, 22:38");
  expect(formatTurnTime(undefined, "zh-CN", "22:38")).toBe("22:38");
  expect(formatTurnTime(0, "en")).toBe("");
});

test("pickActiveTurnIndex selects the turn matching the viewport anchor", () => {
  const bounds = [
    { index: 0, top: -400, bottom: -50 },
    { index: 1, top: -40, bottom: 260 },
    { index: 2, top: 280, bottom: 600 },
  ];

  // Viewport height 500 -> anchor at 150 -> inside turn 1
  expect(pickActiveTurnIndex(bounds, 0, 500, false)).toBe(1);
  // At bottom -> always highlight last turn
  expect(pickActiveTurnIndex(bounds, 0, 500, true)).toBe(2);
  // Gap around anchor -> picks nearest
  expect(
    pickActiveTurnIndex(
      [
        { index: 0, top: 0, bottom: 50 },
        { index: 1, top: 220, bottom: 400 },
      ],
      0,
      500,
      false,
    ),
  ).toBe(1);
  expect(pickActiveTurnIndex([], 0, 500, false)).toBe(0);
});

test("TurnIndicator renders dots only when there are at least 2 turns", () => {
  const ref = createRef<HTMLElement | null>();

  const oneTurnHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <TurnIndicator
        turns={[makeTurn({ question: "第一轮", reply: "回复一" })]}
        scrollRef={ref}
        activeKey="c1"
        onJump={() => {}}
      />
    </I18nProvider>,
  );
  expect(oneTurnHtml).toBe("");

  const multiTurnHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <TurnIndicator
        turns={[
          makeTurn({ question: "第一轮", reply: "回复一" }),
          makeTurn({ question: "第二轮", reply: "回复二" }),
          makeTurn({ question: "第三轮", reply: "回复三" }),
        ]}
        scrollRef={ref}
        activeKey="c1"
        onJump={() => {}}
      />
    </I18nProvider>,
  );
  expect(multiTurnHtml).toContain("turnIndicator");
  expect((multiTurnHtml.match(/class="turnDot(?:\s|")/g) || []).length).toBe(3);
  expect(multiTurnHtml).toContain('aria-current="true"');
  expect(multiTurnHtml).toContain(
    zhCN.turnIndicator.jumpAria(1, 3, "第一轮"),
  );
});
