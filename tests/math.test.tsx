import { beforeEach, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { MarkdownPreview } from "../src/MarkdownPreview";
import mathStyles from "../src/math.module.css";
import {
  clearMathCache,
  getCachedMath,
  isInlineMathClass,
  isMathLanguage,
  loadKatex,
  preprocessMath,
  renderMath,
  renderMathSync,
} from "../src/math";
import { Reply, pieces } from "../src/Reply";

beforeEach(() => {
  clearMathCache();
});

test("isMathLanguage 与 isInlineMathClass 准确区分数学节点与普通代码", () => {
  expect(isMathLanguage("math")).toBe(true);
  expect(isMathLanguage(" MATH ")).toBe(true);
  expect(isMathLanguage("latex")).toBe(false);
  expect(isMathLanguage("tex")).toBe(false);
  expect(isMathLanguage("ts")).toBe(false);
  expect(isMathLanguage(undefined)).toBe(false);

  expect(isInlineMathClass("language-math math-inline")).toBe(true);
  expect(isInlineMathClass("language-math")).toBe(true);
  expect(isInlineMathClass("math-inline")).toBe(true);
  expect(isInlineMathClass("language-ts")).toBe(false);
  expect(isInlineMathClass(undefined)).toBe(false);
});

test("preprocessMath 归一化各类公式分隔符且严格防止代码与价格误判", () => {
  // 行内公式：$...$、中文紧邻、\(...\)、GitHub $`...`$
  expect(preprocessMath("质能方程 $E = mc^2$ 很有名")).toBe(
    "质能方程 $$E = mc^2$$ 很有名",
  );
  expect(preprocessMath("时间复杂度为$O(n \\log n)$极快")).toBe(
    "时间复杂度为$$O(n \\log n)$$极快",
  );
  expect(preprocessMath("行内 \\(a^2 + b^2 = c^2\\) 结束")).toBe(
    "行内 $$a^2 + b^2 = c^2$$ 结束",
  );
  expect(preprocessMath("兼容 $`x_1 + x_2`$ 语法")).toBe(
    "兼容 $$x_1 + x_2$$ 语法",
  );

  // 块级公式：独立行 $$...$$、首行带内容的多行 $$...$$、\[...\]
  expect(preprocessMath("$$E = mc^2$$")).toBe("$$\nE = mc^2\n$$");
  expect(
    preprocessMath("$$\\begin{aligned}\na &= 1 \\\\\nb &= 2\n\\end{aligned}$$"),
  ).toBe("$$\n\\begin{aligned}\na &= 1 \\\\\nb &= 2\n\\end{aligned}\n$$");
  expect(preprocessMath("公式如下：\\[\\sum_{i=1}^n i\\]后文")).toBe(
    "公式如下：\n$$\n\\sum_{i=1}^n i\n$$\n后文",
  );

  // 价格、Shell/PowerShell 变量、模板字符串、正则与标识符零误伤
  const falsePositives = [
    "Price is $5 and $10",
    "Range $5-$10 or $5.00/$10.00",
    "Cost ($5.00, $10.00) today",
    "Spend $5 on coffee$ now",
    "Use $env:Path and $HOME",
    "Path $HOME/$USER or $env:A;$env:B",
    "Template ${foo} + ${bar}",
    "Regex ^foo$ and ^bar$",
    "Identifier foo$bar$baz",
    "Escaped \\$x^2\\$ and \\\\(not math\\\\) and \\\\[not block\\\\]",
  ];
  for (const text of falsePositives) {
    expect(preprocessMath(text)).toBe(text);
  }

  // 行内代码与围栏代码块原样保留
  const codeText = [
    "行内 `$x^2$` 与 `\\(a+b\\)`",
    "",
    "```bash",
    "echo $HOME $USER",
    "echo $$",
    "echo '\\[a\\]'",
    "```",
  ].join("\n");
  expect(preprocessMath(codeText)).toBe(codeText);

  // 未闭合 $$ 或 \[ 不得跨过后续代码块围栏吞掉正文
  const unclosed = "未闭合 $$\nx + y\n\n```ts\nconst a = 1;\n```\n$$";
  expect(preprocessMath(unclosed)).toContain("```ts\nconst a = 1;\n```");
});

test("renderMath 懒加载 KaTeX、支持中文与缓存并阻断 XSS 与宏死循环", async () => {
  const inlineRes = await renderMath("E = mc^2", false);
  expect(inlineRes.ok).toBe(true);
  if (inlineRes.ok) {
    expect(inlineRes.html).toContain('class="katex"');
    expect(inlineRes.html).toContain("<math");
  }

  // 加载完成后支持同步渲染与 LRU 缓存命中
  expect(getCachedMath("E = mc^2", false)).toEqual(inlineRes);
  const displayRes = renderMathSync("\\frac{\\text{中文}}{\\sqrt{x^2 + 1}}", true);
  expect(displayRes?.ok).toBe(true);
  if (displayRes?.ok) {
    expect(displayRes.html).toContain('class="katex-display"');
    expect(displayRes.html).toContain("中文");
  }

  // 安全收敛：trust: false 拒绝危险宏生成链接/事件属性，标签被转义而非原样注入
  const hrefRes = await renderMath("\\href{javascript:alert(1)}{click}", false);
  if (hrefRes.ok) {
    expect(hrefRes.html).not.toMatch(/<a[\s>]/i);
    expect(hrefRes.html).not.toMatch(/\shref=/i);
    expect(hrefRes.html).not.toMatch(/\son\w+=/i);
  }
  const scriptRes = await renderMath("<script>alert(1)</script>", false);
  if (scriptRes.ok) {
    expect(scriptRes.html).not.toMatch(/<script/i);
  }

  // 宏展开 DoS 防护与语法错误回退
  const dosRes = await renderMath("\\def\\a{\\a}\\a", false);
  expect(dosRes.ok).toBe(false);

  const badRes = await renderMath("\\frac{1}{", false);
  expect(badRes.ok).toBe(false);
});

test("Reply 与 MarkdownPreview 均正确渲染行内/块级公式且保留普通文本与代码块", async () => {
  await loadKatex();

  const md = [
    "已知 $a < b$ 且 \\(x_1 + x_2 = 1\\)，GitHub 写法 $`y_1 + y_2`$，价格 $5-$10 与 $HOME/$USER 保持原样。",
    "",
    "$$\\begin{aligned}",
    "a &= 1 \\\\",
    "b &= 2",
    "\\end{aligned}$$",
    "",
    "\\[",
    "\\int_0^1 x^2 \\, dx = \\frac{1}{3}",
    "\\]",
    "",
    "```math",
    "\\sqrt{a^2 + b^2}",
    "```",
    "",
    "```latex",
    "\\documentclass{article}",
    "```",
  ].join("\n");

  const replyHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={{ question: "", reply: md, notice: "" }} />
    </I18nProvider>,
  );

  // 3 处行内公式 + 3 处块级公式均成功渲染为 KaTeX
  expect(replyHtml.match(new RegExp(`class="${mathStyles.mathInline}"`, "g"))).toHaveLength(3);
  expect(replyHtml.match(new RegExp(`class="${mathStyles.mathBlock}"`, "g"))).toHaveLength(3);
  expect(replyHtml).toContain('class="katex-display"');
  expect(replyHtml).toContain('aria-label="复制公式"');
  // 价格与变量保持原文
  expect(replyHtml).toContain("$5-$10");
  expect(replyHtml).toContain("$HOME/$USER");
  // ```latex 保持普通代码块而非公式块
  expect(replyHtml).toContain("<span>latex</span>");
  expect(replyHtml).toContain("\\documentclass{article}");

  const previewHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <MarkdownPreview
        content={md}
        projectId={1}
        filePath="docs/math.md"
        onOpenFile={() => {}}
      />
    </I18nProvider>,
  );
  expect(previewHtml.match(new RegExp(`class="${mathStyles.mathInline}"`, "g"))).toHaveLength(3);
  expect(previewHtml.match(new RegExp(`class="${mathStyles.mathBlock}"`, "g"))).toHaveLength(3);
  expect(previewHtml).toContain('class="katex-display"');
  expect(previewHtml).toContain("$5-$10");
  expect(previewHtml).toContain("$HOME/$USER");
});

test("流式 pieces 不切分多行公式块，未闭合围栏与流式错误静默回退", async () => {
  await loadKatex();

  // 长多行 $$ 块内含空行时不得在流式阶段被拦腰切开
  const longLine = "a + ".repeat(150) + "b";
  const multiLineMath = `$$\n${longLine}\n\n${longLine}\n$$`;
  expect(pieces(multiLineMath)).toEqual([multiLineMath]);

  const multiLineBracket = `\\[\n${longLine}\n\n${longLine}\n\\]`;
  expect(pieces(multiLineBracket)).toEqual([multiLineBracket]);

  // 未闭合 $$ 在流式尾部不强行补全成残缺公式
  const unclosedBlock = "前文\n\n$$\n\\frac{1}{";
  expect(pieces(unclosedBlock)).toEqual([unclosedBlock]);

  // 流式未闭合 ```math 保持代码块
  const liveFence = "示例\n\n```math\n\\frac{1}{2}";
  const liveFenceHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply status="replying" turn={{ question: "", reply: liveFence, notice: "" }} />
    </I18nProvider>,
  );
  expect(liveFenceHtml).toContain("<span>math</span>");
  expect(liveFenceHtml).not.toContain(mathStyles.mathBlock);

  // 语法错误在流式态静默显示原文，终态标记 fallback
  const badFormula = "$$\n\\frac{1}{\n$$";
  const liveBadHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply status="replying" turn={{ question: "", reply: badFormula, notice: "" }} />
    </I18nProvider>,
  );
  expect(liveBadHtml).toContain(mathStyles.mathBlockRaw);
  expect(liveBadHtml).not.toContain(mathStyles.mathBlockFallback);

  const doneBadHtml = renderToStaticMarkup(
    <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
      <Reply turn={{ question: "", reply: badFormula, notice: "" }} />
    </I18nProvider>,
  );
  expect(doneBadHtml).toContain(mathStyles.mathBlockFallback);
});

test("katex-woff2.css 仅引用存在的 woff2 字体，不含 ttf/woff 冗余资产", () => {
  const cssPath = path.resolve(import.meta.dir, "../src/katex-woff2.css");
  const css = fs.readFileSync(cssPath, "utf8");
  expect(css).not.toMatch(/\.(ttf|woff)["')]/i);

  const refs = [...css.matchAll(/url\(["']?([^"')]+)["']?\)/g)].map((m) => m[1]);
  expect(refs.length).toBe(20);
  for (const rel of refs) {
    expect(rel.endsWith(".woff2")).toBe(true);
    const full = path.resolve(path.dirname(cssPath), rel);
    expect(fs.existsSync(full)).toBe(true);
  }
});
