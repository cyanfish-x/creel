import {
  mergeMemoryReferences,
  type Activity,
  type MemoryReference,
  type Turn,
} from "./chat";

const BROWSER_PREFIX = '::browser-complete{title="';
const BROWSER_COMPLETE =
  /^::browser-complete\{title=("(?:[^"\\\r\n]|\\.)*")\}\s*$/;
const BROWSER_PENDING =
  /^::browser-complete\{title="(?:[^"\\\r\n]|\\.)*(?:\\|")?$/;
const CITATION_TAG = "<oai-mem-citation>";
const CITATION_FOOTER =
  /^<oai-mem-citation>\s*<citation_entries>([\s\S]*?)<\/citation_entries>\s*<rollout_ids>[^<]*<\/rollout_ids>\s*<\/oai-mem-citation>\s*$/;
const CITATION_ENTRY = /^(.+:\d+(?:-\d+)?)\|note=\[(.*)\]$/;
const CITATION_PENDING_TAIL = /^\s*(?:<citation_entries>[\s\S]*|[<\w]*)$/;

// 单次扫描判断文本末尾是否处于围栏代码块或未闭合的行内代码中。
// 围栏或行内代码中的协议标记属于正文示例，不应剥离或吞字。
function isInCode(text: string): boolean {
  let fence = "";
  let inlineTick = "";
  for (const line of text.split("\n")) {
    const fenceMatch = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (fenceMatch) {
      if (!fence) {
        fence = fenceMatch[1];
        inlineTick = "";
        continue;
      }
      if (fenceMatch[1].startsWith(fence) && !fenceMatch[2].trim()) {
        fence = "";
        continue;
      }
    }
    if (fence) continue;
    if (!line.trim()) {
      inlineTick = "";
      continue;
    }
    for (let i = 0; i < line.length; i++) {
      if (line[i] === "\\") {
        i++;
        continue;
      }
      if (line[i] !== "`") continue;
      let end = i + 1;
      while (line[end] === "`") end++;
      const run = line.slice(i, end);
      if (!inlineTick) inlineTick = run;
      else if (run === inlineTick) inlineTick = "";
      i = end - 1;
    }
  }
  return Boolean(fence || inlineTick);
}

function parseBrowserComplete(
  text: string,
  pending: boolean,
): Activity | string | null {
  if (!text.startsWith(BROWSER_PREFIX)) {
    return pending && BROWSER_PREFIX.startsWith(text) ? "" : null;
  }
  const match = BROWSER_COMPLETE.exec(text);
  if (match) {
    try {
      return { kind: "browserComplete", label: JSON.parse(match[1]) };
    } catch {
      return null;
    }
  }
  return pending && BROWSER_PENDING.test(text) ? "" : null;
}

function extractCitation(
  text: string,
  pending: boolean,
): { text: string; references?: MemoryReference[] } {
  const start = text.lastIndexOf("<oai-mem-citation");
  if (start >= 0) {
    const body = text.slice(0, start);
    const suffix = text.slice(start);
    if (isInCode(body) || /(?:^|\n)(?: {4}|\t| *> *)$/.test(body)) {
      return { text };
    }
    const match = CITATION_FOOTER.exec(suffix);
    if (match) {
      const lines = match[1]
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean);
      const entries = lines
        .map((line) => CITATION_ENTRY.exec(line))
        .filter((entry): entry is RegExpExecArray => entry !== null);
      if (lines.length > 0 && entries.length === lines.length) {
        const references = entries.map(([, location, note]) => ({
          location,
          note,
        }));
        return { text: body.trimEnd(), references };
      }
    }
    if (
      pending &&
      suffix.startsWith(CITATION_TAG) &&
      !suffix.includes("</oai-mem-citation>") &&
      CITATION_PENDING_TAIL.test(suffix.slice(CITATION_TAG.length))
    ) {
      return { text: body.trimEnd() };
    }
  }
  if (pending) {
    const at = text.lastIndexOf("<");
    if (
      at >= 0 &&
      CITATION_TAG.startsWith(text.slice(at)) &&
      !isInCode(text.slice(0, at))
    ) {
      return { text: text.slice(0, at) };
    }
  }
  return { text };
}

export function displayMessages(turn: Turn, agent?: string, live = false) {
  const source = turn.blocks ?? [turn.reply];
  if (agent !== "codex") {
    return { blocks: source, references: [] as MemoryReference[], changed: false };
  }
  let references: MemoryReference[] = turn.memoryReferences
    ? [...turn.memoryReferences]
    : [];
  let changed = false;
  const blocks = source.map((item, index): string | Activity => {
    if (typeof item !== "string" || !item) return item;
    const pending = live && index === source.length - 1;
    const browser = parseBrowserComplete(item, pending);
    if (browser !== null) {
      if (browser !== item) changed = true;
      return browser;
    }
    const cited = extractCitation(item, pending);
    if (cited.references?.length) {
      references = mergeMemoryReferences(references, cited.references) ?? [];
    }
    if (cited.text !== item) changed = true;
    return cited.text;
  });
  return { blocks, references, changed };
}
