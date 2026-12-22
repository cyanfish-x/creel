export type SlashCommand = {
  name: string;
  description: string;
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

/**
 * 从当前草稿文本中反推仍存在的 `/name` 令牌对应的 Codex Skills（带 path）。
 * 退格删除、撤销或切换会话时不会残留过期 Skill。
 */
export function extractSelectedSkills(
  text: string,
  commands: SlashCommand[] | undefined,
): SelectedSkill[] {
  if (!commands?.length || !text.includes("/")) return [];
  const tokens = new Set(text.split(/\s+/));
  const seen = new Set<string>();
  const out: SelectedSkill[] = [];
  for (const cmd of commands) {
    if (!cmd.path || seen.has(cmd.name)) continue;
    if (tokens.has(`/${cmd.name}`)) {
      seen.add(cmd.name);
      out.push({ name: cmd.name, path: cmd.path });
    }
  }
  return out;
}
