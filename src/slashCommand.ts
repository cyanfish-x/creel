export type SlashCommandKind = "skill" | "command";

export type SlashCommand = {
  name: string;
  description: string;
  kind?: SlashCommandKind;
  source?: "protocol" | "local_scan";
  icon?: string;
  displayName?: string;
  path?: string;
  scope?: string;
};

export type ActiveSlash = {
  from: number;
  to: number;
  query: string;
};

export type SelectedSkill = {
  name: string;
  path: string;
};

export type SlashPart =
  | string
  | {
      raw: string;
      command: SlashCommand;
    };

/**
 * 判断条目是否为 Skill（可对应 SKILL.md 文件）。
 * 兼容尚未带 `kind` 的旧缓存：有 `path` 视为 skill，否则视为 command。
 */
export function isSkillCommand(cmd: SlashCommand): boolean {
  if (cmd.kind === "skill") return true;
  if (cmd.kind === "command") return false;
  return Boolean(cmd.path);
}

/**
 * 为斜杠条目解析图标名：Skill 统一为 `skill`，内置命令优先使用协议/适配层给出的语义图标，
 * 其余兜底为通用 `command` 图标。
 */
export function commandIconName(cmd: SlashCommand): string {
  if (isSkillCommand(cmd)) return "skill";
  return cmd.icon || "command";
}

/**
 * 仅在行首或空白符后输入 `/` 时触发命令补全，
 * 避免路径（src/foo.ts）、URL（https://）和数字分数（1/2）误触发。
 */
export function findActiveSlash(text: string, caret: number): ActiveSlash | null {
  if (caret <= 0 || caret > text.length) return null;
  let i = caret - 1;
  while (i >= 0) {
    const ch = text[i];
    if (ch === "/") {
      const prev = i === 0 ? "" : text[i - 1];
      if (prev && !/\s/.test(prev)) return null;
      const query = text.slice(i + 1, caret);
      if (/\s/.test(query)) return null;
      return { from: i, to: caret, query };
    }
    if (/\s/.test(ch)) return null;
    i--;
  }
  return null;
}

export function filterSlashCommands(
  commands: SlashCommand[],
  query: string,
): SlashCommand[] {
  const q = query.trim().toLowerCase();
  if (!q) return commands;
  const prefix: SlashCommand[] = [];
  const other: SlashCommand[] = [];
  for (const cmd of commands) {
    const name = cmd.name.toLowerCase();
    const display = (cmd.displayName ?? "").toLowerCase();
    const desc = cmd.description.toLowerCase();
    if (name.startsWith(q) || display.startsWith(q)) {
      prefix.push(cmd);
    } else if (name.includes(q) || display.includes(q) || desc.includes(q)) {
      other.push(cmd);
    }
  }
  return [...prefix, ...other];
}

function buildCommandMap(commands: SlashCommand[] | undefined): Map<string, SlashCommand> {
  const map = new Map<string, SlashCommand>();
  if (!commands?.length) return map;
  for (const cmd of commands) {
    const key = `/${cmd.name}`;
    if (!map.has(key)) {
      map.set(key, cmd);
    }
  }
  return map;
}

/**
 * 与 `extractSelectedSkills` 共用同一套按空白符切分的精确令牌边界规则，
 * 避免“UI 显示胶囊但发送未附带 skill”或前缀截断（如 `/foo-bar` 误匹配 `/foo`）。
 * 兼容含 `:` 等特殊字符的 skill 名称。
 */
export function splitSlashCommands(
  text: string,
  commands: SlashCommand[] | undefined,
): SlashPart[] {
  if (!text) return [];
  const map = buildCommandMap(commands);
  if (map.size === 0 || !text.includes("/")) return [text];

  const parts: SlashPart[] = [];
  const re = /\S+/g;
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = re.exec(text)) !== null) {
    const token = match[0];
    const cmd = map.get(token);
    if (!cmd) continue;
    if (match.index > last) {
      parts.push(text.slice(last, match.index));
    }
    parts.push({ raw: token, command: cmd });
    last = match.index + token.length;
  }
  if (last < text.length) {
    parts.push(text.slice(last));
  }
  return parts;
}

/**
 * 从当前草稿文本中反推仍存在的 `/name` 令牌对应的 Skills（带 path 且非内置命令）。
 * 退格删除、撤销或切换会话时不会残留过期 Skill。
 */
export function extractSelectedSkills(
  text: string,
  commands: SlashCommand[] | undefined,
): SelectedSkill[] {
  if (!commands?.length || !text.includes("/")) return [];
  const seen = new Set<string>();
  const out: SelectedSkill[] = [];
  for (const part of splitSlashCommands(text, commands)) {
    if (typeof part === "string") continue;
    const cmd = part.command;
    if (!isSkillCommand(cmd) || !cmd.path || seen.has(cmd.name)) continue;
    seen.add(cmd.name);
    out.push({ name: cmd.name, path: cmd.path });
  }
  return out;
}
