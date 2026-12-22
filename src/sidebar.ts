import type { Agent, Chat } from "./chat";

export type GroupMode = "project" | "none";
export type SortOrder = "desc" | "asc";
export type AgentFilter = "all" | Agent;
export type TimeFilter = "all" | "today" | "7d" | "30d";

export type ListPrefs = {
  group: GroupMode;
  order: SortOrder;
  agent: AgentFilter;
  time: TimeFilter;
};

export type ReadState = {
  /** 首次初始化或上次全部已读时的水位时间戳（毫秒）；早于它的会话默认视为已读。 */
  baseline: number;
  /** 仅记录晚于 baseline 阅读过的会话（key -> 最后阅读毫秒时间戳）。 */
  readAt: Record<string, number>;
};

const PREFS_KEY = "creel.listPrefs.v1";
const READ_KEY = "creel.readState.v1";

const DAY_MS = 24 * 60 * 60 * 1000;

export function defaultListPrefs(): ListPrefs {
  return {
    group: "project",
    order: "desc",
    agent: "all",
    time: "all",
  };
}

export function hasActiveFilters(prefs: ListPrefs): boolean {
  return (
    prefs.group !== "project" ||
    prefs.order !== "desc" ||
    prefs.agent !== "all" ||
    prefs.time !== "all"
  );
}

export function chatKey(c: Pick<Chat, "id" | "agent" | "nativeId">): string {
  return c.nativeId ? `${c.agent}:${c.nativeId}` : c.id;
}

export function chatUpdatedAt(
  c: Pick<Chat, "updatedAt" | "turns">,
): number {
  return c.updatedAt ?? c.turns.at(-1)?.ended ?? c.turns.at(-1)?.started ?? 0;
}

function startOfToday(now: number): number {
  const d = new Date(now);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

export function filterAndSortChats(
  chats: Chat[],
  prefs: ListPrefs,
  now = Date.now(),
): Chat[] {
  const cutoff =
    prefs.time === "today"
      ? startOfToday(now)
      : prefs.time === "7d"
        ? now - 7 * DAY_MS
        : prefs.time === "30d"
          ? now - 30 * DAY_MS
          : 0;

  const filtered = chats.filter((c) => {
    if (prefs.agent !== "all" && c.agent !== prefs.agent) return false;
    if (cutoff > 0 && chatUpdatedAt(c) < cutoff) return false;
    return true;
  });

  const dir = prefs.order === "asc" ? 1 : -1;
  return [...filtered].sort((a, b) => {
    const diff = chatUpdatedAt(a) - chatUpdatedAt(b);
    if (diff !== 0) return diff * dir;
    return a.id.localeCompare(b.id) * dir;
  });
}

export function orderProjects<P extends { id: number }>(
  projects: P[],
  orderedChats: Chat[],
  includeEmpty: boolean,
): P[] {
  const byId = new Map(projects.map((p) => [p.id, p]));
  const result: P[] = [];
  const seen = new Set<number>();
  for (const c of orderedChats) {
    const id = c.project.id;
    if (seen.has(id)) continue;
    const project = byId.get(id);
    if (project) {
      seen.add(id);
      result.push(project);
    }
  }
  if (includeEmpty) {
    for (const p of projects) {
      if (!seen.has(p.id)) result.push(p);
    }
  }
  return result;
}

export function isChatUnread(
  c: Pick<Chat, "id" | "agent" | "nativeId" | "unread" | "updatedAt" | "turns">,
  state: ReadState,
  activeId?: string,
): boolean {
  if (activeId && c.id === activeId) return false;
  if (c.unread) return true;
  const updated = chatUpdatedAt(c);
  if (updated <= 0) return false;
  const lastRead = Math.max(state.baseline, state.readAt[chatKey(c)] ?? 0);
  return updated > lastRead;
}

function pruneReadState(state: ReadState): ReadState {
  const readAt: Record<string, number> = {};
  for (const [k, ts] of Object.entries(state.readAt)) {
    if (typeof ts === "number" && Number.isFinite(ts) && ts > state.baseline) {
      readAt[k] = ts;
    }
  }
  return { baseline: state.baseline, readAt };
}

export function markChatRead(
  state: ReadState,
  c: Pick<Chat, "id" | "agent" | "nativeId" | "updatedAt" | "turns">,
  now = Date.now(),
): ReadState {
  const ts = Math.max(now, chatUpdatedAt(c));
  if (ts <= state.baseline) return state;
  const key = chatKey(c);
  if ((state.readAt[key] ?? 0) >= ts) return state;
  return {
    baseline: state.baseline,
    readAt: { ...state.readAt, [key]: ts },
  };
}

export function markAllRead(
  state: ReadState,
  chats: Pick<Chat, "updatedAt" | "turns">[],
  now = Date.now(),
): ReadState {
  let baseline = Math.max(state.baseline, now);
  for (const c of chats) {
    const ts = chatUpdatedAt(c);
    if (ts > baseline) baseline = ts;
  }
  return { baseline, readAt: {} };
}

export function loadListPrefs(): ListPrefs {
  const fallback = defaultListPrefs();
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<ListPrefs>;
    return {
      group: parsed.group === "none" ? "none" : "project",
      order: parsed.order === "asc" ? "asc" : "desc",
      agent:
        parsed.agent === "codex" || parsed.agent === "agy"
          ? parsed.agent
          : "all",
      time:
        parsed.time === "today" ||
        parsed.time === "7d" ||
        parsed.time === "30d"
          ? parsed.time
          : "all",
    };
  } catch {
    return fallback;
  }
}

export function saveListPrefs(prefs: ListPrefs): void {
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // 忽略受限环境下的存储写入失败
  }
}

export function loadReadState(now = Date.now()): ReadState {
  try {
    const raw = localStorage.getItem(READ_KEY);
    if (!raw) {
      const initial = { baseline: now, readAt: {} };
      saveReadState(initial);
      return initial;
    }
    const parsed = JSON.parse(raw) as Partial<ReadState>;
    const baseline =
      typeof parsed.baseline === "number" && Number.isFinite(parsed.baseline)
        ? parsed.baseline
        : now;
    const readAt =
      parsed.readAt && typeof parsed.readAt === "object" ? parsed.readAt : {};
    return pruneReadState({ baseline, readAt });
  } catch {
    return { baseline: now, readAt: {} };
  }
}

export function saveReadState(state: ReadState): void {
  try {
    localStorage.setItem(READ_KEY, JSON.stringify(pruneReadState(state)));
  } catch {
    // 忽略受限环境下的存储写入失败
  }
}
