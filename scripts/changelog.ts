export const repo = "cyanfish-x/creel";
const sections = ["重要提示", "新功能", "体验优化", "功能调整", "问题修复", "功能移除", "安全更新"];

function formatNotes(body: string) {
  const groups = sections.map(() => [] as string[]);
  const seen = new Set<string>();
  let index = -1;
  for (const raw of body.split("\n")) {
    const line = raw.trim();
    if (!line) continue;
    if (line.startsWith("### ")) {
      index = sections.indexOf(line.slice(4));
      if (index < 0) throw new Error("未知更新日志板块：" + line);
      continue;
    }
    const item = line.slice(2).trim();
    if (index < 0 || !line.startsWith("- ") || /^(暂无|无更新|无)[。.]?$/.test(item) || seen.has(item)) {
      throw new Error("更新日志条目格式错误或重复：" + line);
    }
    seen.add(item);
    groups[index].push("- " + item);
  }
  if (!seen.size) throw new Error("更新日志不能为空");
  const render = (markdown: boolean) => groups.flatMap((items, i) => {
    if (!items.length) return [];
    const heading = markdown ? "### " + sections[i] + "\n" : sections[i];
    return [heading + "\n" + items.join("\n")];
  }).join("\n\n");
  return { markdown: render(true), plain: render(false) };
}

function firstEntry(log: string, version: string) {
  const start = log.search(/^## /m);
  if (start < 0 || !log.startsWith("## [" + version + "](", start)) {
    throw new Error("CHANGELOG.md 顶部版本应为 " + version);
  }
  return start;
}

export function prependRelease(log: string, current: string, version: string, draft: string) {
  const start = firstEntry(log, current);
  const date = new Intl.DateTimeFormat("sv-SE", { timeZone: "Asia/Shanghai" }).format(new Date());
  const link = `https://github.com/${repo}/compare/v${current}...v${version}`;
  const entry = `## [${version}](${link}) - ${date}\n\n${formatNotes(draft).markdown}\n\n`;
  return log.slice(0, start) + entry.replaceAll("\n", log.includes("\r\n") ? "\r\n" : "\n") + log.slice(start);
}

export function releaseNotes(log: string, version: string) {
  const entry = log.slice(firstEntry(log, version)).split(/^## /m, 2)[1];
  return formatNotes(entry.split("\n").slice(1).join("\n"));
}
