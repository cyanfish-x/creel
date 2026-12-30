import { beforeEach, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { MarkdownPreview } from "../src/MarkdownPreview";
import {
  clearMermaidCache,
  defaultMermaidTheme,
  getCachedMermaid,
  isMermaidLanguage,
  renderMermaid,
  scopeMermaidSvgIds,
} from "../src/mermaid";
import { fitMermaidLightboxSize } from "../src/MermaidBlock";
import mermaidStyles from "../src/mermaid.module.css";
import { Reply } from "../src/Reply";

const SCREENSHOT_FLOWCHART = [
  "flowchart TB",
  "    U[用户] --> C[Creel]",
  "    C --> A[Codex]",
  "    C --> B[Antigravity]",
  "    C --> Z[ZCode]",
  "",
  "    A --> M[标准浏览器工具 / MCP]",
  "    B --> M",
  "    Z --> M",
  "",
  "    M --> CH[本机 Chrome]",
  "    U --> CH",
  "    CH -. 页面上下文 .-> C",
].join("\n");

beforeEach(() => {
  clearMermaidCache();
});

test("isMermaidLanguage 忽略大小写与空白且不误判其他语言", () => {
  expect(isMermaidLanguage("mermaid")).toBe(true);
  expect(isMermaidLanguage("MERMAID")).toBe(true);
  expect(isMermaidLanguage(" Mermaid ")).toBe(true);
  expect(isMermaidLanguage("ts")).toBe(false);
  expect(isMermaidLanguage("mermaidjs")).toBe(false);
  expect(isMermaidLanguage(undefined)).toBe(false);
});

test("renderMermaid 渲染高频图型并隔离 XSS 与外部链接", async () => {
  const dark = defaultMermaidTheme("dark");
  const light = defaultMermaidTheme("light");

  const samples = [
    SCREENSHOT_FLOWCHART,
    "sequenceDiagram\n  User->>Creel: Prompt\n  Creel-->>User: Stream",
    "classDiagram\n  Agent <|-- Codex",
    "stateDiagram-v2\n  [*] --> Running\n  Running --> Done",
    "erDiagram\n  PROJECT ||--o{ SESSION : contains",
    "gantt\n  title Plan\n  section Core\n  Mermaid :a1, 2026-01-01, 3d",
    'pie\n  "Flowchart" : 70\n  "Sequence" : 30',
    "mindmap\n  root((Creel))\n    Chat\n    Preview",
    "gitGraph\n  commit\n  branch feat\n  commit",
    "timeline\n  2026 : v0.1",
    "xychart-beta\n  x-axis [a, b]\n  bar [10, 20]",
  ];

  for (const code of samples) {
    const res = await renderMermaid(code, dark);
    expect(res.ok).toBe(true);
    if (res.ok) {
      expect(res.svg).toContain("<svg");
      expect(res.width).toBeGreaterThan(0);
      expect(res.height).toBeGreaterThan(0);
    }
  }

  // 缓存按主题隔离，同主题命中缓存，切浅色重新渲染
  const hitDark = getCachedMermaid(SCREENSHOT_FLOWCHART, dark);
  expect(hitDark).not.toBeNull();
  expect(getCachedMermaid(SCREENSHOT_FLOWCHART, light)).toBeNull();
  const lightRes = await renderMermaid(SCREENSHOT_FLOWCHART, light);
  expect(lightRes.ok).toBe(true);
  if (hitDark && lightRes.ok) {
    expect(lightRes.svg).not.toBe(hitDark.svg);
    const scopedA = scopeMermaidSvgIds(hitDark.svg, "inst-a");
    const scopedB = scopeMermaidSvgIds(hitDark.svg, "inst-b");
    expect(scopedA).toContain("creel-mmd-inst-a");
    expect(scopedB).toContain("creel-mmd-inst-b");
    expect(scopedA).not.toBe(scopedB);
  }

  // 安全收敛：无 script / 事件属性 / 外部 <a> 链接
  const malicious = [
    "flowchart LR",
    '  A["<script>alert(1)</script><img src=x onerror=alert(1)>"] --> B[Link]',
    '  click B "https://example.com" "open"',
    '  click A "javascript:alert(1)" "xss"',
  ].join("\n");
  const safeRes = await renderMermaid(malicious, dark);
  expect(safeRes.ok).toBe(true);
  if (safeRes.ok) {
    expect(safeRes.svg).not.toMatch(/<script/i);
    expect(safeRes.svg).not.toMatch(/<a[\s>]/i);
    expect(safeRes.svg).not.toMatch(/javascript:/i);
    expect(safeRes.svg).not.toMatch(/\sonerror=/i);
  }
});

test("renderMermaid 区分未注册图型、语法错误与空文本", async () => {
  const theme = defaultMermaidTheme("light");

  const unsupported = await renderMermaid("kanban\n  todo\n    task1", theme);
  expect(unsupported.ok).toBe(false);
  if (!unsupported.ok) {
    expect(unsupported.kind).toBe("unsupported");
    expect(unsupported.diagramType).toBe("kanban");
  }

  const badSyntax = await renderMermaid("flowchart TB\n  A --> --> B", theme);
  expect(badSyntax.ok).toBe(false);
  if (!badSyntax.ok) {
    expect(badSyntax.kind).toBe("syntax");
  }

  const empty = await renderMermaid("   \n  ", theme);
  expect(empty.ok).toBe(false);
  if (!empty.ok) {
    expect(empty.kind).toBe("syntax");
  }
});

test("Reply 在流式未闭合时保持代码块，闭合后与 MarkdownPreview 均挂载 MermaidBlock", async () => {
  const liveUnclosed = "说明\n\n```mermaid\nflowchart TB\n  U[用户] --> C[Creel]";
  const liveHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply
        status="replying"
        turn={{ question: "", reply: liveUnclosed, notice: "" }}
      />
    </I18nProvider>,
  );
  expect(liveHtml).toContain("<span>mermaid</span>");
  expect(liveHtml).not.toContain(mermaidStyles.mermaidBlock);

  // 预热默认浅色缓存，验证闭合后在无 ThemeRoot 环境下也能安全渲染 SVG 与切换按钮
  await renderMermaid(SCREENSHOT_FLOWCHART, defaultMermaidTheme("light"));
  const closedMd = `前文\n\n\`\`\`mermaid\n${SCREENSHOT_FLOWCHART}\n\`\`\`\n\n后文`;

  const replyHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={{ question: "", reply: closedMd, notice: "" }} />
    </I18nProvider>,
  );
  expect(replyHtml).toContain(mermaidStyles.mermaidBlock);
  expect(replyHtml).toContain(mermaidStyles.mermaidCanvas);
  expect(replyHtml).toContain("<svg");
  expect(replyHtml).toContain("图表");
  expect(replyHtml).toContain("源码");
  expect(replyHtml).toContain('aria-label="放大图表"');
  expect(replyHtml).toContain('aria-label="复制代码"');

  const previewHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <MarkdownPreview
        content={closedMd}
        projectId={1}
        filePath="docs/arch.md"
        onOpenFile={() => {}}
      />
    </I18nProvider>,
  );
  expect(previewHtml).toContain(mermaidStyles.mermaidBlock);
  expect(previewHtml).toContain(mermaidStyles.mermaidCanvas);
  expect(previewHtml).toContain("<svg");
});

test("fitMermaidLightboxSize 按视口等比适配并保留小图上限", () => {
  const fitted = fitMermaidLightboxSize(775, 487, 1280, 800);
  expect(fitted.width).toBeGreaterThan(775);
  expect(fitted.height).toBeLessThanOrEqual(800 * 0.78 + 2);
  expect(fitted.width % 2).toBe(0);
  expect(fitted.height % 2).toBe(0);

  const tiny = fitMermaidLightboxSize(100, 60, 1280, 800);
  expect(tiny).toEqual({ width: 200, height: 120 });

  const huge = fitMermaidLightboxSize(2400, 1200, 1280, 800);
  expect(huge.width).toBeLessThanOrEqual(1280 * 0.86 + 2);
  expect(huge.height).toBeLessThanOrEqual(800 * 0.78 + 2);

  expect(fitMermaidLightboxSize(0, 100, 1280, 800)).toEqual({ width: 0, height: 0 });
});
