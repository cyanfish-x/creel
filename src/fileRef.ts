export type FileRef = {
  path: string;
  line?: number;
};

export type ActiveMention = {
  from: number;
  to: number;
  query: string;
};

const KNOWN_BARE_FILES = new Set([
  "makefile",
  "dockerfile",
  "agents.md",
  "readme.md",
  "claude.md",
  "gemini.md",
  "changelog.md",
  "license",
  "cargo.toml",
  "cargo.lock",
  "package.json",
  "bun.lock",
  "tsconfig.json",
  "vite.config.ts",
  "vite.config.js",
  "tauri.conf.json",
]);

const KNOWN_EXT_RE =
  /\.(?:[cm]?[jt]sx?|rs|py|go|java|kt|c|h|cc|cpp|hpp|cs|rb|php|swift|scala|sh|ps1|bat|cmd|sql|jsonc?|ya?ml|toml|ini|cfg|conf|env|xml|svg|html?|css|scss|sass|less|md|mdx|txt|csv|lock|log|vue|svelte|astro|graphql|gql|proto|wgsl|glsl|hlsl)$/i;

const LINE_SUFFIX_RE = /^(.*?)(?::(\d+)(?::\d+)?|#L(\d+)(?:C\d+)?(?:-L?\d+)?)$/i;

function safeDecode(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function toPosixSlashes(p: string): string {
  return p.replace(/\\/g, "/");
}

function isWindowsAbs(p: string): boolean {
  return /^[a-zA-Z]:\//.test(p);
}

function hasParentEscape(rel: string): boolean {
  return rel.split("/").some((seg) => seg === "..");
}

/**
 * 将 file:// URI 或带前导斜杠的 Windows 绝对路径归一化为标准 POSIX 绝对路径。
 * 不是本地绝对路径时返回 null。
 */
export function normalizeAbsoluteFilePath(raw: string): string | null {
  let cleaned = raw.trim().replace(/^["']|["']$/g, "");
  if (!cleaned) return null;
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(cleaned)) {
    if (cleaned.toLowerCase().startsWith("file://")) {
      cleaned = safeDecode(cleaned.replace(/^file:\/+/i, ""));
      if (!/^[a-zA-Z]:\//.test(cleaned)) {
        cleaned = "/" + cleaned;
      }
    } else if (!isWindowsAbs(toPosixSlashes(cleaned))) {
      return null;
    }
  }
  const normalized = toPosixSlashes(cleaned).replace(
    /^\/+([a-zA-Z]:\/)/,
    "$1",
  );
  if (isWindowsAbs(normalized) || normalized.startsWith("/")) {
    return normalized;
  }
  return null;
}

/**
 * 将相对路径、项目内绝对路径或 file:// URI 归一化为项目内 POSIX 相对路径。
 * 无法映射到当前项目内时返回 null。
 */
export function normalizeProjectRelPath(
  raw: string,
  projectPath?: string,
): string | null {
  let cleaned = raw.trim().replace(/^["']|["']$/g, "");
  if (!cleaned) return null;

  // 排除网络链接与非 file 协议
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(cleaned)) {
    if (cleaned.toLowerCase().startsWith("file://")) {
      cleaned = safeDecode(cleaned.replace(/^file:\/+/i, ""));
      // Windows: file:///D:/foo -> D:/foo；Unix: file:///home/foo -> /home/foo
      if (!/^[a-zA-Z]:\//.test(cleaned)) {
        cleaned = "/" + cleaned;
      }
    } else if (!isWindowsAbs(toPosixSlashes(cleaned))) {
      return null;
    }
  }

  let normalized = toPosixSlashes(cleaned).replace(
    /^\/+([a-zA-Z]:\/)/,
    "$1",
  );

  if (projectPath) {
    const rootNorm = toPosixSlashes(projectPath).replace(/\/+$/, "");
    const winLike = isWindowsAbs(rootNorm) || isWindowsAbs(normalized);
    const cmpPath = winLike ? normalized.toLowerCase() : normalized;
    const cmpRoot = winLike ? rootNorm.toLowerCase() : rootNorm;
    if (cmpPath === cmpRoot) return null;
    if (cmpPath.startsWith(cmpRoot + "/")) {
      normalized = normalized.slice(rootNorm.length + 1);
    } else if (normalized.startsWith("/") || isWindowsAbs(normalized)) {
      return null;
    }
  } else if (normalized.startsWith("/") || isWindowsAbs(normalized)) {
    return null;
  }

  normalized = normalized.replace(/^(?:\.\/)+/, "").replace(/^\/+/, "");
  if (!normalized || normalized.endsWith("/")) return null;
  if (hasParentEscape(normalized)) return null;
  return normalized;
}

/**
 * 将本地绝对路径或 file:// URI（含可选 :line / #Lline 后缀）解析为 FileRef。
 * 相对路径与非 file 协议链接返回 null。
 */
export function parseAbsoluteFileRef(
  raw: string,
  opts?: { decode?: boolean },
): FileRef | null {
  let body = raw.trim();
  if (!body) return null;
  if (
    (body.startsWith('"') && body.endsWith('"')) ||
    (body.startsWith("'") && body.endsWith("'"))
  ) {
    body = body.slice(1, -1);
  }
  if (!body) return null;

  let pathPart = body;
  let line: number | undefined;
  const m = LINE_SUFFIX_RE.exec(body);
  if (m && m[1]) {
    pathPart = m[1];
    const parsedLine = Number(m[2] ?? m[3]);
    if (Number.isInteger(parsedLine) && parsedLine > 0) {
      line = parsedLine;
    }
  }

  // file:// 会在 normalizeAbsoluteFilePath 中解码一次，避免 %2520 等字面百分号被二次解码。
  if (opts?.decode && !/^file:\/\//i.test(pathPart.trimStart())) {
    pathPart = safeDecode(pathPart);
  }

  const absPath = normalizeAbsoluteFilePath(pathPart);
  if (!absPath) return null;
  return line ? { path: absPath, line } : { path: absPath };
}

/**
 * 解析带可选行号的文件引用，例如：
 * - `@src/main.tsx`
 * - `@src/main.tsx:42`
 * - `src/main.tsx#L42`
 * - `file:///d:/repo/src/main.tsx#L42`
 * - `@"dir/my file.ts"`
 */
export function parseFileRef(
  raw: string,
  projectPath?: string,
  opts?: { decode?: boolean },
): FileRef | null {
  let body = raw.trim();
  if (!body) return null;
  if (body.startsWith("@")) body = body.slice(1);
  if (
    (body.startsWith('"') && body.endsWith('"')) ||
    (body.startsWith("'") && body.endsWith("'"))
  ) {
    body = body.slice(1, -1);
  }
  if (!body) return null;

  let pathPart = body;
  let line: number | undefined;

  const m = raw.trim().startsWith('@"') ? null : LINE_SUFFIX_RE.exec(body);
  if (m && m[1]) {
    pathPart = m[1];
    const parsedLine = Number(m[2] ?? m[3]);
    if (Number.isInteger(parsedLine) && parsedLine > 0) {
      line = parsedLine;
    }
  }

  // file:// 会在 normalizeProjectRelPath 中解码一次，避免 %2520 等字面百分号被二次解码。
  if (opts?.decode && !/^file:\/\//i.test(pathPart.trimStart())) {
    pathPart = safeDecode(pathPart);
  }

  const relPath = normalizeProjectRelPath(pathPart, projectPath);
  if (!relPath) return null;
  return line ? { path: relPath, line } : { path: relPath };
}

/**
 * 轻量判断行内代码 token 是否看起来像项目文件路径（纯正则，零 IPC 开销）。
 */
export function isLikelyFilePath(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 260) return false;
  if (/[\s<>{}|*?`]/.test(trimmed)) return false;
  if (/^(https?|mailto|ftp|data|javascript):/i.test(trimmed)) return false;
  if (trimmed.startsWith("-")) return false;
  if (trimmed.includes("@") && !trimmed.startsWith("@")) return false;

  const body = trimmed.startsWith("@") ? trimmed.slice(1) : trimmed;
  const m = LINE_SUFFIX_RE.exec(body);
  const pathOnly = m && m[1] ? m[1] : body;
  if (!pathOnly || pathOnly.endsWith("/")) return false;
  if (/^\.[a-z0-9]+$/i.test(pathOnly)) return false;

  const posix = toPosixSlashes(pathOnly);
  const hasSlash = posix.includes("/");
  const base = posix.slice(posix.lastIndexOf("/") + 1);
  if (!base) return false;

  if (hasSlash) {
    if (KNOWN_EXT_RE.test(base) || KNOWN_BARE_FILES.has(base.toLowerCase())) {
      return true;
    }
    return false;
  }

  // 无斜杠时只认常见配置文件或明确带扩展名的文件名（避免误伤对象属性访问如 foo.bar）
  if (KNOWN_BARE_FILES.has(base.toLowerCase())) return true;
  if (KNOWN_EXT_RE.test(base) && !base.startsWith(".")) return true;
  return false;
}

/**
 * 解析 Markdown 链接 href 或行内代码文本为可预览的 FileRef。
 */
export function resolveInlineFileRef(
  raw: string,
  projectPath?: string,
  opts?: { strict?: boolean; decode?: boolean },
): FileRef | null {
  const strict = opts?.strict ?? true;
  if (strict && !isLikelyFilePath(raw)) return null;
  return parseFileRef(raw, projectPath, { decode: opts?.decode });
}

/**
 * 用于编辑器内和消息中匹配 `@path`（支持带引号空格路径、可选 :line / #Lline）。
 */
export const MENTION_TOKEN_RE =
  /(^|[\s([{"'，。：；、])(@(?:"[^"\r\n]+"|[^\s@`"'\])},;，。：；、]+))/g;

export type MentionPart = string | { raw: string; ref: FileRef };

/**
 * 将纯文本切分为普通文本与可点击的 `@file` 引用片段。
 */
export function splitMentions(
  text: string,
  projectPath?: string,
): MentionPart[] {
  if (!text.includes("@")) return [text];
  const parts: MentionPart[] = [];
  let lastIndex = 0;
  MENTION_TOKEN_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = MENTION_TOKEN_RE.exec(text)) !== null) {
    const prefix = match[1];
    const rawToken = match[2];
    const token = rawToken.startsWith('@"')
      ? rawToken
      : rawToken.replace(/[.:]+$/, "");
    const tokenStart = match.index + prefix.length;
    const tokenEnd = tokenStart + token.length;
    const quoted = token.startsWith('@"');
    const ref = parseFileRef(token, projectPath);
    if (!ref || (!quoted && !token.includes("/") && !token.includes("\\") && !KNOWN_EXT_RE.test(ref.path) && !KNOWN_BARE_FILES.has(ref.path.toLowerCase()))) {
      continue;
    }
    if (tokenStart > lastIndex) {
      parts.push(text.slice(lastIndex, tokenStart));
    }
    parts.push({ raw: token, ref });
    lastIndex = tokenEnd;
  }
  if (lastIndex < text.length) {
    parts.push(text.slice(lastIndex));
  }
  return parts.length ? parts : [text];
}

/**
 * 格式化插入到输入框中的 `@相对路径` 文本。
 */
export function formatMentionToken(relPath: string): string {
  const clean = toPosixSlashes(relPath).replace(/^\/+/, "");
  const plain = `@${clean}`;
  const parts = splitMentions(plain);
  const first = parts[0];
  if (parts.length === 1 && typeof first !== "string" && first.ref.path === clean) return plain;
  return `@"${clean}"`;
}

/**
 * 检测光标位置前是否处于 `@查询词` 补全触发态。
 */
export function findActiveMention(
  text: string,
  cursor: number,
): ActiveMention | null {
  const before = text.slice(0, cursor);
  const match = /(?:^|[\s([{"'，。：；、])(@([^\s@`"'\r\n]*))$/.exec(before);
  if (!match) return null;
  const fullToken = match[1];
  const query = match[2];
  return {
    from: cursor - fullToken.length,
    to: cursor,
    query,
  };
}

export function highlightText(
  text: string,
  query: string,
): (string | { match: string })[] {
  const q = query.trim();
  if (!q) return [text];
  const lower = text.toLowerCase();
  const qLower = q.toLowerCase();
  const idx = lower.indexOf(qLower);
  if (idx < 0) return [text];
  const out: (string | { match: string })[] = [];
  if (idx > 0) out.push(text.slice(0, idx));
  out.push({ match: text.slice(idx, idx + q.length) });
  if (idx + q.length < text.length) out.push(text.slice(idx + q.length));
  return out;
}
