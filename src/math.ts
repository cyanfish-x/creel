import type KatexModule from "katex";

export type MathRenderSuccess = {
  ok: true;
  html: string;
};

export type MathRenderFailure = {
  ok: false;
  message: string;
};

export type MathRenderResult = MathRenderSuccess | MathRenderFailure;

const MAX_CACHE_ENTRIES = 300;
const MAX_INPUT_LENGTH = 20_000;

type KatexApi = Pick<typeof KatexModule, "renderToString">;

let loadedKatex: KatexApi | null = null;
let katexPromise: Promise<KatexApi> | null = null;
const renderCache = new Map<string, MathRenderResult>();

export function isMathLanguage(language?: string): boolean {
  return language?.trim().toLowerCase() === "math";
}

export function isInlineMathClass(className?: string): boolean {
  if (!className) return false;
  const classes = className.split(/\s+/);
  return classes.includes("language-math") || classes.includes("math-inline");
}

function cacheKey(code: string, displayMode: boolean): string {
  return `${displayMode ? "D" : "I"}\0${code}`;
}

function setCached(key: string, value: MathRenderResult): void {
  if (renderCache.has(key)) renderCache.delete(key);
  renderCache.set(key, value);
  if (renderCache.size > MAX_CACHE_ENTRIES) {
    const oldest = renderCache.keys().next().value;
    if (oldest !== undefined) renderCache.delete(oldest);
  }
}

export function getCachedMath(
  code: string,
  displayMode: boolean,
): MathRenderResult | null {
  const key = cacheKey(code.trim(), displayMode);
  const hit = renderCache.get(key);
  if (!hit) return null;
  renderCache.delete(key);
  renderCache.set(key, hit);
  return hit;
}

export function clearMathCache(): void {
  renderCache.clear();
}

export function isKatexLoaded(): boolean {
  return loadedKatex !== null;
}

export async function loadKatex(): Promise<KatexApi> {
  if (loadedKatex) return loadedKatex;
  if (!katexPromise) {
    katexPromise = import("katex")
      .then((mod) => {
        const api: KatexApi =
          (mod as { default?: KatexApi }).default ?? (mod as unknown as KatexApi);
        loadedKatex = api;
        return api;
      })
      .catch((err) => {
        katexPromise = null;
        throw err;
      });
  }
  return katexPromise;
}

function renderWithApi(
  api: KatexApi,
  rawCode: string,
  displayMode: boolean,
): MathRenderResult {
  const code = rawCode.trim();
  if (!code) {
    return { ok: false, message: "Empty math expression" };
  }
  if (code.length > MAX_INPUT_LENGTH) {
    return { ok: false, message: "Formula exceeds maximum length" };
  }
  const key = cacheKey(code, displayMode);
  const cached = renderCache.get(key);
  if (cached) {
    renderCache.delete(key);
    renderCache.set(key, cached);
    return cached;
  }
  try {
    const html = api.renderToString(code, {
      displayMode,
      output: "htmlAndMathml",
      throwOnError: true,
      strict: "ignore",
      trust: false,
      maxSize: 500,
      maxExpand: 1000,
    });
    const res: MathRenderResult = { ok: true, html };
    setCached(key, res);
    return res;
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    const res: MathRenderResult = { ok: false, message };
    setCached(key, res);
    return res;
  }
}

export function renderMathSync(
  code: string,
  displayMode: boolean,
): MathRenderResult | null {
  if (!loadedKatex) return null;
  return renderWithApi(loadedKatex, code, displayMode);
}

export async function renderMath(
  code: string,
  displayMode: boolean,
): Promise<MathRenderResult> {
  const api = await loadKatex();
  return renderWithApi(api, code, displayMode);
}

function isEscaped(text: string, index: number): boolean {
  let backslashes = 0;
  for (let i = index - 1; i >= 0 && text[i] === "\\"; i--) {
    backslashes++;
  }
  return backslashes % 2 === 1;
}

function isAsciiWordChar(ch: string | undefined): boolean {
  return ch !== undefined && /[A-Za-z0-9_]/.test(ch);
}

function isHorizontalSpace(ch: string | undefined): boolean {
  return ch === " " || ch === "\t";
}

function normalizeInlineBody(raw: string): string {
  const collapsed = raw.replace(/\r?\n/g, " ");
  let body = collapsed;
  if (body.startsWith("$")) body = ` ${body}`;
  if (body.endsWith("$")) body = `${body} `;
  return body;
}

function extractBlockquotePrefix(text: string, lineStart: number): string {
  const lineEnd = text.indexOf("\n", lineStart);
  const line = lineEnd === -1 ? text.slice(lineStart) : text.slice(lineStart, lineEnd);
  const m = /^(?: {0,3}>[ \t]?)+/.exec(line);
  return m ? m[0] : "";
}

function formatDisplayBlock(
  body: string,
  blockquotePrefix: string,
  needsLeadingNewline: boolean,
  hasTrailingContentOnLine: boolean,
): string {
  const trimmed = body.replace(/^\r?\n+|\r?\n+$/g, "");
  const lines = trimmed.split(/\r?\n/);
  const prefixedBody = blockquotePrefix
    ? lines
        .map((line) =>
          line.startsWith(blockquotePrefix)
            ? line
            : `${blockquotePrefix}${line.replace(/^(?: {0,3}>[ \t]?)+/, "")}`,
        )
        .join("\n")
    : lines.join("\n");
  const lead = needsLeadingNewline ? `\n${blockquotePrefix}` : "";
  const trail = hasTrailingContentOnLine ? `\n${blockquotePrefix}` : "";
  return `${lead}$$\n${prefixedBody}\n${blockquotePrefix}$$${trail}`;
}

function isFenceBoundaryLine(text: string, lineStart: number): boolean {
  const lineEnd = text.indexOf("\n", lineStart);
  const line = (lineEnd === -1 ? text.slice(lineStart) : text.slice(lineStart, lineEnd)).replace(/\r$/, "");
  return /^(?: {0,3}>[ \t]?)* {0,3}(`{3,}|~{3,})/.test(line);
}

function findClosingDoubleDollar(text: string, from: number): number {
  for (let i = from; i < text.length - 1; i++) {
    if (text[i] === "\n" && isFenceBoundaryLine(text, i + 1)) {
      return -1;
    }
    if (text[i] === "$" && text[i + 1] === "$" && !isEscaped(text, i)) {
      return i;
    }
  }
  return -1;
}

function findClosingBracketMath(text: string, from: number): number {
  for (let i = from; i < text.length - 1; i++) {
    if (text[i] === "\n" && isFenceBoundaryLine(text, i + 1)) {
      return -1;
    }
    if (text[i] === "\\" && text[i + 1] === "]" && !isEscaped(text, i)) {
      return i;
    }
  }
  return -1;
}

function findClosingParenMath(text: string, from: number): number {
  for (let i = from; i < text.length - 1; i++) {
    if (text[i] === "\n" && text[i + 1] === "\n") return -1;
    if (text[i] === "\r" && text[i + 1] === "\n" && text[i + 2] === "\r" && text[i + 3] === "\n") {
      return -1;
    }
    if (text[i] === "\\" && text[i + 1] === ")" && !isEscaped(text, i)) {
      return i;
    }
  }
  return -1;
}

function findClosingBacktickMath(text: string, from: number): number {
  for (let i = from; i < text.length - 1; i++) {
    if (text[i] === "\n" && text[i + 1] === "\n") return -1;
    if (text[i] === "`" && text[i + 1] === "$" && !isEscaped(text, i)) {
      return i;
    }
  }
  return -1;
}

function looksLikeCurrencyProse(body: string): boolean {
  // 避开如 "$5 on coffee$"、"5.00 USD" 等无数学运算符的货币短语
  if (/[\\^_=+<>*\/(){}\[\]|]/.test(body)) return false;
  return /^\d[\d,.]*\s+[A-Za-z]{2,}/.test(body);
}

function findClosingSingleDollar(text: string, openIdx: number): number {
  const prev = openIdx > 0 ? text[openIdx - 1] : undefined;
  const next = text[openIdx + 1];

  // 不允许紧接在 ASCII 标识符/数字之后（如 foo$bar$ 或 ^foo$），但允许中文与标点（如 复杂度为$O(n)$）
  if (isAsciiWordChar(prev) || prev === "$") return -1;
  // 开头的 $ 后不能是空白、$、换行或模板插值 {
  if (!next || next === "$" || next === "{" || next === "\n" || next === "\r" || isHorizontalSpace(next)) {
    return -1;
  }

  for (let i = openIdx + 1; i < text.length; i++) {
    const ch = text[i];
    if (ch === "\n" || ch === "\r") return -1;
    if (ch === "$" && !isEscaped(text, i)) {
      // 碰到 $$ 时放弃匹配，避免吞掉块级分隔符的一半
      if (text[i + 1] === "$") return -1;
      const beforeClose = text[i - 1];
      const afterClose = text[i + 1];
      if (isHorizontalSpace(beforeClose)) return -1;
      // 闭合 $ 后不能紧跟 ASCII 字母/数字/下划线或 $（防 $5-$10、$HOME/$USER、$env:A;$env:B）
      if (isAsciiWordChar(afterClose) || afterClose === "$") return -1;
      const body = text.slice(openIdx + 1, i);
      if (!body.trim() || looksLikeCurrencyProse(body)) return -1;
      return i;
    }
  }
  return -1;
}

/**
 * 在进入 remark-math（singleDollarTextMath: false）前做代码块感知的公式分隔符归一化：
 * - 完整保留围栏代码块与行内代码中的原始内容；
 * - 块级公式：\[ ... \]、独立行 $$ ... $$、含首行内容的多行 $$...$$ 统一规整为标准多行 $$ 块；
 * - 行内公式：\( ... \)、GitHub $`...`$、以及通过严格边界校验的单 $ ... $ 规整为单行 $$...$$；
 * - 价格（$5-$10）、Shell/PowerShell 变量（$HOME、$env:Path、${foo}）原样保留，零误伤。
 */
export function preprocessMath(input: string): string {
  if (
    !input.includes("$") &&
    !input.includes("\\(") &&
    !input.includes("\\[")
  ) {
    return input;
  }

  let out = "";
  let i = 0;
  let lineStart = 0;
  let atLineStart = true;
  let fenceChar = "";
  let fenceLen = 0;

  while (i < input.length) {
    if (atLineStart) {
      lineStart = i;
      const lineEndIdx = input.indexOf("\n", i);
      const rawLineEnd = lineEndIdx === -1 ? input.length : lineEndIdx;
      const line = input.slice(i, rawLineEnd).replace(/\r$/, "");
      const lineWithNl = lineEndIdx === -1 ? input.slice(i) : input.slice(i, lineEndIdx + 1);

      // 围栏代码块状态切换（支持引用块前缀如 `> ```ts`）
      const fenceMatch = /^((?: {0,3}>[ \t]?)*) {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
      if (fenceMatch) {
        const marker = fenceMatch[2];
        const rest = fenceMatch[3];
        if (!fenceChar) {
          if (!(marker[0] === "`" && rest.includes("`"))) {
            fenceChar = marker[0];
            fenceLen = marker.length;
            out += lineWithNl;
            i = lineEndIdx === -1 ? input.length : lineEndIdx + 1;
            continue;
          }
        } else if (
          marker[0] === fenceChar &&
          marker.length >= fenceLen &&
          rest.trim() === ""
        ) {
          fenceChar = "";
          fenceLen = 0;
          out += lineWithNl;
          i = lineEndIdx === -1 ? input.length : lineEndIdx + 1;
          continue;
        }
      }

      if (fenceChar) {
        out += lineWithNl;
        i = lineEndIdx === -1 ? input.length : lineEndIdx + 1;
        continue;
      }

      // 行首块级 $$ 检测（兼容 `> $$` 引用前缀、列表缩进与首行带内容的 `$$\begin{aligned}`）
      const blockOpenMatch = /^((?: {0,3}>[ \t]?)*[ \t]*)\$\$(?!\$)/.exec(line);
      if (blockOpenMatch) {
        const prefix = blockOpenMatch[1];
        const openEnd = i + blockOpenMatch[0].length;
        const closeIdx = findClosingDoubleDollar(input, openEnd);
        if (closeIdx !== -1) {
          const inner = input.slice(openEnd, closeIdx);
          const afterClosePos = closeIdx + 2;
          const closeLineEndIdx = input.indexOf("\n", afterClosePos);
          const closeLineTail =
            closeLineEndIdx === -1
              ? input.slice(afterClosePos)
              : input.slice(afterClosePos, closeLineEndIdx);
          const isSameLine = closeIdx < rawLineEnd;
          const onlySpaceAfterClose = closeLineTail.replace(/\r$/, "").trim() === "";

          if (!isSameLine || onlySpaceAfterClose) {
            if (inner.trim().length > 0) {
              out += prefix + formatDisplayBlock(
                inner,
                prefix,
                false,
                !onlySpaceAfterClose,
              );
              if (onlySpaceAfterClose) {
                if (closeLineEndIdx === -1) {
                  i = input.length;
                } else {
                  out += "\n";
                  i = closeLineEndIdx + 1;
                  atLineStart = true;
                }
              } else {
                i = afterClosePos;
                atLineStart = false;
              }
              continue;
            }
          }
        }
      }

      atLineStart = false;
    }

    const ch = input[i];

    if (ch === "\n") {
      out += ch;
      i++;
      atLineStart = true;
      continue;
    }

    // 行内代码跨度原样保留（按 CommonMark 等长反引号匹配）
    if (ch === "`") {
      let ticks = 1;
      while (input[i + ticks] === "`") ticks++;
      let j = i + ticks;
      let matched = -1;
      while (j < input.length) {
        if (input[j] === "`") {
          let run = 1;
          while (input[j + run] === "`") run++;
          if (run === ticks) {
            matched = j + run;
            break;
          }
          j += run;
        } else {
          j++;
        }
      }
      if (matched !== -1) {
        const span = input.slice(i, matched);
        out += span;
        const lastNl = span.lastIndexOf("\n");
        if (lastNl !== -1) lineStart = i + lastNl + 1;
        i = matched;
        continue;
      }
      out += input.slice(i, i + ticks);
      i += ticks;
      continue;
    }

    // 块级 \[ ... \]
    if (ch === "\\" && input[i + 1] === "[" && !isEscaped(input, i)) {
      const closeIdx = findClosingBracketMath(input, i + 2);
      if (closeIdx !== -1) {
        const inner = input.slice(i + 2, closeIdx);
        if (inner.trim().length > 0) {
          const blockquotePrefix = extractBlockquotePrefix(input, lineStart);
          const beforeOnLine = input.slice(lineStart, i);
          const needsLeadingNewline =
            beforeOnLine.slice(blockquotePrefix.length).trim().length > 0;
          const afterPos = closeIdx + 2;
          const nextNl = input.indexOf("\n", afterPos);
          const trailingOnLine =
            nextNl === -1 ? input.slice(afterPos) : input.slice(afterPos, nextNl);
          const hasTrailingContent = trailingOnLine.replace(/\r$/, "").trim().length > 0;

          out += formatDisplayBlock(
            inner,
            blockquotePrefix,
            needsLeadingNewline,
            hasTrailingContent,
          );
          if (!hasTrailingContent && nextNl !== -1) {
            out += "\n";
            i = nextNl + 1;
            atLineStart = true;
          } else if (!hasTrailingContent) {
            i = input.length;
          } else {
            i = afterPos;
            atLineStart = false;
          }
          continue;
        }
      }
    }

    // 行内 \( ... \)
    if (ch === "\\" && input[i + 1] === "(" && !isEscaped(input, i)) {
      const closeIdx = findClosingParenMath(input, i + 2);
      if (closeIdx !== -1) {
        const inner = input.slice(i + 2, closeIdx);
        if (inner.trim().length > 0) {
          out += `$$${normalizeInlineBody(inner)}$$`;
          i = closeIdx + 2;
          continue;
        }
      }
    }

    // 美元符号处理：$`...`$、行中 $$...$$、严格单 $...$
    if (ch === "$" && !isEscaped(input, i)) {
      // 1. GitHub 风格行内公式 $`...`$
      if (input[i + 1] === "`" && input[i - 1] !== "$") {
        const closeIdx = findClosingBacktickMath(input, i + 2);
        if (closeIdx !== -1) {
          const inner = input.slice(i + 2, closeIdx);
          if (inner.trim().length > 0) {
            out += `$$${normalizeInlineBody(inner)}$$`;
            i = closeIdx + 2;
            continue;
          }
        }
      }

      // 2. 非行首的 $$...$$
      if (input[i + 1] === "$" && input[i + 2] !== "$") {
        const closeIdx = findClosingDoubleDollar(input, i + 2);
        if (closeIdx !== -1) {
          const inner = input.slice(i + 2, closeIdx);
          if (inner.includes("\n")) {
            const blockquotePrefix = extractBlockquotePrefix(input, lineStart);
            const afterPos = closeIdx + 2;
            const nextNl = input.indexOf("\n", afterPos);
            const trailingOnLine =
              nextNl === -1 ? input.slice(afterPos) : input.slice(afterPos, nextNl);
            const hasTrailingContent = trailingOnLine.replace(/\r$/, "").trim().length > 0;
            out += formatDisplayBlock(
              inner,
              blockquotePrefix,
              true,
              hasTrailingContent,
            );
            if (!hasTrailingContent && nextNl !== -1) {
              out += "\n";
              i = nextNl + 1;
              atLineStart = true;
            } else if (!hasTrailingContent) {
              i = input.length;
            } else {
              i = afterPos;
            }
          } else {
            out += input.slice(i, closeIdx + 2);
            i = closeIdx + 2;
          }
          continue;
        }
        out += "$$";
        i += 2;
        continue;
      }

      // 3. 严格边界校验的单 $...$
      const closeIdx = findClosingSingleDollar(input, i);
      if (closeIdx !== -1) {
        const inner = input.slice(i + 1, closeIdx);
        out += `$$${normalizeInlineBody(inner)}$$`;
        i = closeIdx + 1;
        continue;
      }
    }

    out += ch;
    i++;
  }

  return out;
}
