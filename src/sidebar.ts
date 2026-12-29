import { getAgentDescriptor, getValidSourceFilters } from "./agents";
import {
  resolveChatSource,
  type Agent,
  type Chat,
  type SessionSource,
} from "./chat";
import { en, type Strings } from "./locales/en";

export type GroupMode = "project" | "none";
export type SortOrder = "desc" | "asc";
export type SourceFilter = "all" | Agent | SessionSource;
export type AgentFilter = SourceFilter;
export type TimeFilter = "all" | "today" | "7d" | "30d";

export type ListPrefs = {
  group: GroupMode;
  order: SortOrder;
  agent: AgentFilter;
  time: TimeFilter;
  archived?: boolean;
};

export type ReadState = {
  /** 首次初始化或上次全部已读时的水位时间戳（毫秒）；早于它的会话默认视为已读。 */
  baseline: number;
  /** 仅记录晚于 baseline 阅读过的会话（key -> 最后阅读毫秒时间戳）。 */
  readAt: Record<string, number>;
  /** 用户手动标记为未读的会话 key 列表。 */
  unreadKeys?: string[];
};

const PREFS_KEY = "creel.listPrefs.v1";
const READ_KEY = "creel.readState.v1";
const PINNED_KEY = "creel.pinnedChats.v1";
const ARCHIVED_KEY = "creel.archivedChats.v1";
const PINNED_PROJECTS_KEY = "creel.pinnedProjects.v1";
const HIDDEN_PROJECTS_KEY = "creel.hiddenProjects.v1";

const HOUR_MS = 60 * 60 * 1000;
const DAY_MS = 24 * HOUR_MS;

export const SIDEBAR_WIDTH_KEY = "creel.sideWidth.v1";
export const SIDEBAR_MIN_WIDTH = 200;
export const SIDEBAR_MAX_WIDTH = 420;
const SIDEBAR_MAIN_MIN_WIDTH = 360;

export function shortTime(ts?: number, now = Date.now()): string {
  if (!ts) return "";
  const d = new Date(ts);
  const ref = new Date(now);
  if (d.toDateString() === ref.toDateString()) {
    return d.toTimeString().slice(0, 5);
  }
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

export function formatSessionTime(
  ts?: number,
  now = Date.now(),
  fallback?: string,
  strings: Strings = en,
): string {
  if (ts && ts > 0) {
    const diff = now - ts;
    if (diff >= 0 && diff < HOUR_MS) {
      const mins = Math.floor(diff / 60_000);
      return mins < 1 ? strings.sidebar.justNow : `${mins}m`;
    }
    return fallback || shortTime(ts, now);
  }
  return fallback || "";
}

export function formatFullTime(
  ts?: number,
  now = Date.now(),
  fallback?: string,
): string {
  if (!ts || ts <= 0) return fallback || "";
  const d = new Date(ts);
  const ref = new Date(now);
  const hm = d.toTimeString().slice(0, 5);
  if (d.toDateString() === ref.toDateString()) {
    return hm;
  }
  const md = `${d.getMonth() + 1}/${d.getDate()} ${hm}`;
  if (d.getFullYear() === ref.getFullYear()) {
    return md;
  }
  return `${d.getFullYear()}/${md}`;
}

export function clampSidebarWidth(
  width: number,
  viewportWidth?: number,
): number {
  const maxByViewport =
    viewportWidth && Number.isFinite(viewportWidth)
      ? Math.max(SIDEBAR_MIN_WIDTH, viewportWidth - SIDEBAR_MAIN_MIN_WIDTH)
      : SIDEBAR_MAX_WIDTH;
  const max = Math.min(SIDEBAR_MAX_WIDTH, maxByViewport);
  if (!Number.isFinite(width)) return SIDEBAR_MIN_WIDTH;
  return Math.round(Math.min(max, Math.max(SIDEBAR_MIN_WIDTH, width)));
}

export function loadSidebarWidth(): number | null {
  try {
    const raw = localStorage.getItem(SIDEBAR_WIDTH_KEY);
    if (!raw) return null;
    const parsed = Number(raw);
    if (!Number.isFinite(parsed)) return null;
    return clampSidebarWidth(parsed);
  } catch {
    return null;
  }
}

export function saveSidebarWidth(width: number | null): void {
  try {
    if (width === null) localStorage.removeItem(SIDEBAR_WIDTH_KEY);
    else localStorage.setItem(SIDEBAR_WIDTH_KEY, String(clampSidebarWidth(width)));
  } catch {
    // 忽略受限环境下的存储写入失败
  }
}

export function defaultListPrefs(): ListPrefs {
  return {
    group: "project",
    order: "desc",
    agent: "all",
    time: "all",
    archived: false,
  };
}

export function hasActiveFilters(prefs: ListPrefs): boolean {
  return (
    prefs.group !== "project" ||
    prefs.order !== "desc" ||
    prefs.agent !== "all" ||
    prefs.time !== "all" ||
    Boolean(prefs.archived)
  );
}

export function matchesSourceFilter(
  c: Pick<Chat, "agent" | "source">,
  filter: SourceFilter,
): boolean {
  if (filter === "all") return true;
  if (getAgentDescriptor(filter)) return c.agent === filter;
  return resolveChatSource(c) === filter;
}

export function isActiveChat(c: Pick<Chat, "status">): boolean {
  return Boolean(c.status);
}

export function chatKey(c: Pick<Chat, "id" | "agent" | "nativeId">): string {
  return c.nativeId ? `${c.agent}:${c.nativeId}` : c.id;
}

export function chatUpdatedAt(
  c: Pick<Chat, "updatedAt" | "turns">,
): number {
  return c.updatedAt ?? c.turns.at(-1)?.ended ?? c.turns.at(-1)?.started ?? 0;
}

/** 侧栏排序基准时间：优先取最后一次用户发起提问的时间（Last Prompt），历史会话无此记录时回退到更新时间。 */
export function chatSortAt(
  c: Pick<Chat, "lastPromptAt" | "updatedAt" | "turns">,
): number {
  return (
    c.lastPromptAt ??
    c.turns.at(-1)?.started ??
    c.updatedAt ??
    c.turns.at(-1)?.ended ??
    0
  );
}

export type ThreadIndicatorKind =
  | "waiting"
  | "running"
  | "unread_failed"
  | "unread"
  | "idle";

export function threadIndicatorKind(
  c: Pick<
    Chat,
    "id" | "agent" | "nativeId" | "status" | "unread" | "updatedAt" | "turns" | "sendError"
  >,
  state: ReadState,
  activeId?: string,
): ThreadIndicatorKind {
  if (c.status === "waiting_approval") return "waiting";
  if (isActiveChat(c)) return "running";
  if (isChatUnread(c, state, activeId)) {
    return c.sendError || c.turns.at(-1)?.outcome === "failed"
      ? "unread_failed"
      : "unread";
  }
  return "idle";
}

export type FolderIndicatorKind = "waiting" | "running" | "unread" | "none";

export function projectPreview(
  chats: Chat[], state: ReadState, activeId: string | undefined, pinned: string[],
) {
  if (chats.length <= 6) return chats;
  const rows = chats.filter((c, i) =>
    i < 5 || c.id === activeId || isActiveChat(c) ||
    isChatUnread(c, state, activeId) || isChatPinned(pinned, c),
  );
  // 只隐藏一条时，展开按钮会占用同样的空间。
  return chats.length - rows.length > 1 ? rows : chats;
}

export function folderIndicatorKind(
  chats: Pick<
    Chat,
    "id" | "agent" | "nativeId" | "status" | "unread" | "updatedAt" | "turns"
  >[],
  state: ReadState,
  activeId: string | undefined,
  folded: boolean,
): FolderIndicatorKind {
  if (folded) {
    if (chats.some((c) => c.status === "waiting_approval")) return "waiting";
    if (chats.some((c) => isActiveChat(c))) return "running";
  }
  if (hasUnreadChats(chats, state, activeId)) return "unread";
  return "none";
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
  archivedKeys?: readonly string[],
): Chat[] {
  const cutoff =
    prefs.time === "today"
      ? startOfToday(now)
      : prefs.time === "7d"
        ? now - 7 * DAY_MS
        : prefs.time === "30d"
          ? now - 30 * DAY_MS
          : 0;
  const archivedSet = archivedKeys?.length ? new Set(archivedKeys) : undefined;
  const wantArchived = Boolean(prefs.archived);

  const filtered = chats.filter((c) => {
    const isArchived = archivedSet ? archivedSet.has(chatKey(c)) : false;
    if (wantArchived ? !isArchived : isArchived) return false;
    if (!matchesSourceFilter(c, prefs.agent)) return false;
    if (cutoff > 0 && Math.max(chatSortAt(c), chatUpdatedAt(c)) < cutoff) {
      return false;
    }
    return true;
  });

  const dir = prefs.order === "asc" ? 1 : -1;
  return [...filtered].sort((a, b) => {
    const diff = chatSortAt(a) - chatSortAt(b);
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
  const key = chatKey(c);
  if (state.unreadKeys?.includes(key)) return true;
  if (activeId && c.id === activeId) return false;
  if (c.unread) return true;
  const updated = chatUpdatedAt(c);
  if (updated <= 0) return false;
  const lastRead = Math.max(state.baseline, state.readAt[key] ?? 0);
  return updated > lastRead;
}

export function hasUnreadChats(
  chats: Pick<
    Chat,
    "id" | "agent" | "nativeId" | "unread" | "updatedAt" | "turns"
  >[],
  state: ReadState,
  activeId?: string,
): boolean {
  return chats.some((c) => isChatUnread(c, state, activeId));
}

function pruneReadState(state: ReadState): ReadState {
  const readAt: Record<string, number> = {};
  for (const [k, ts] of Object.entries(state.readAt)) {
    if (typeof ts === "number" && Number.isFinite(ts) && ts > state.baseline) {
      readAt[k] = ts;
    }
  }
  const unreadKeys = Array.isArray(state.unreadKeys)
    ? Array.from(
        new Set(
          state.unreadKeys.filter(
            (k): k is string => typeof k === "string" && k.length > 0,
          ),
        ),
      )
    : [];
  return unreadKeys.length
    ? { baseline: state.baseline, readAt, unreadKeys }
    : { baseline: state.baseline, readAt };
}

export function markChatRead(
  state: ReadState,
  c: Pick<Chat, "id" | "agent" | "nativeId" | "updatedAt" | "turns">,
  now = Date.now(),
): ReadState {
  const key = chatKey(c);
  const hasManual = Boolean(state.unreadKeys?.includes(key));
  const nextUnread = hasManual
    ? state.unreadKeys!.filter((k) => k !== key)
    : state.unreadKeys;
  const ts = Math.max(now, chatUpdatedAt(c));
  const needsReadAt = ts > state.baseline && (state.readAt[key] ?? 0) < ts;
  if (!hasManual && !needsReadAt) return state;
  const next: ReadState = {
    baseline: state.baseline,
    readAt: needsReadAt ? { ...state.readAt, [key]: ts } : state.readAt,
  };
  if (nextUnread?.length) next.unreadKeys = nextUnread;
  return next;
}

export function markChatUnread(
  state: ReadState,
  c: Pick<Chat, "id" | "agent" | "nativeId" | "updatedAt" | "turns">,
): ReadState {
  const key = chatKey(c);
  if (state.unreadKeys?.includes(key)) return state;
  const unreadKeys = [...(state.unreadKeys ?? []), key];
  return {
    baseline: state.baseline,
    readAt: state.readAt,
    unreadKeys,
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

export function isChatPinned(
  pinnedKeys: readonly string[],
  c: Pick<Chat, "id" | "agent" | "nativeId">,
): boolean {
  return pinnedKeys.includes(chatKey(c));
}

export function togglePinnedChat(
  pinnedKeys: readonly string[],
  c: Pick<Chat, "id" | "agent" | "nativeId">,
): string[] {
  return togglePinnedKey(pinnedKeys, chatKey(c));
}

export function loadPinnedChats(): string[] {
  return loadStringList(PINNED_KEY);
}

export function savePinnedChats(keys: readonly string[]): void {
  saveStringList(PINNED_KEY, keys);
}

export function isChatArchived(
  archivedKeys: readonly string[],
  c: Pick<Chat, "id" | "agent" | "nativeId">,
): boolean {
  return archivedKeys.includes(chatKey(c));
}

export function toggleArchivedChat(
  archivedKeys: readonly string[],
  c: Pick<Chat, "id" | "agent" | "nativeId">,
): string[] {
  return togglePinnedKey(archivedKeys, chatKey(c));
}

export function loadArchivedChats(): string[] {
  return loadStringList(ARCHIVED_KEY);
}

export function saveArchivedChats(keys: readonly string[]): void {
  saveStringList(ARCHIVED_KEY, keys);
}

export function isProjectPinned(
  pinnedKeys: readonly string[],
  key: string,
): boolean {
  return pinnedKeys.includes(key);
}

export function togglePinnedKey(
  keys: readonly string[],
  key: string,
): string[] {
  if (!key) return [...keys];
  if (keys.includes(key)) {
    return keys.filter((k) => k !== key);
  }
  return [key, ...keys];
}

export function orderPinnedProjects<P>(
  projects: P[],
  pinnedKeys: readonly string[],
  getKey: (p: P) => string,
): P[] {
  if (!pinnedKeys.length) return projects;
  const pinnedOrder = new Map(pinnedKeys.map((k, i) => [k, i]));
  const pinned: P[] = [];
  const rest: P[] = [];
  for (const p of projects) {
    if (pinnedOrder.has(getKey(p))) pinned.push(p);
    else rest.push(p);
  }
  pinned.sort(
    (a, b) =>
      (pinnedOrder.get(getKey(a)) ?? 0) - (pinnedOrder.get(getKey(b)) ?? 0),
  );
  return [...pinned, ...rest];
}

export function partitionPinnedSidebar<P extends { id: number }>(params: {
  projects: P[];
  filteredChats: Chat[];
  pinnedChatKeys: readonly string[];
  pinnedProjectKeys: readonly string[];
  getProjectKey: (p: P) => string;
  isNoProject: (c: Chat) => boolean;
  group: GroupMode;
  includeEmptyProjects: boolean;
  disablePinned?: boolean;
}): {
  pinnedProjects: P[];
  unpinnedProjects: P[];
  pinnedFlatChats: Chat[];
  pinnedProjectChats: Map<number, Chat[]>;
  unpinnedProjectChats: Map<number, Chat[]>;
  standaloneChats: Chat[];
  flatUnpinnedChats: Chat[];
} {
  const {
    projects,
    filteredChats,
    pinnedChatKeys,
    pinnedProjectKeys,
    getProjectKey,
    isNoProject,
    group,
    includeEmptyProjects,
    disablePinned,
  } = params;

  const pinnedProjectOrder = new Map<string, number>();
  if (!disablePinned && group === "project") {
    pinnedProjectKeys.forEach((k, i) => pinnedProjectOrder.set(k, i));
  }
  const pinnedChatOrder = new Map<string, number>();
  if (!disablePinned) {
    pinnedChatKeys.forEach((k, i) => pinnedChatOrder.set(k, i));
  }

  const pinnedProjectIdSet = new Set<number>();
  const pinnedProjectRaw: P[] = [];
  const unpinnedProjectRaw: P[] = [];
  for (const p of projects) {
    if (pinnedProjectOrder.has(getProjectKey(p))) {
      pinnedProjectIdSet.add(p.id);
      pinnedProjectRaw.push(p);
    } else {
      unpinnedProjectRaw.push(p);
    }
  }

  const pinnedProjectChats = new Map<number, Chat[]>();
  const unpinnedProjectChats = new Map<number, Chat[]>();
  const pinnedFlatRaw: { order: number; chat: Chat }[] = [];
  const standaloneChats: Chat[] = [];
  const flatUnpinnedChats: Chat[] = [];
  const unpinnedProjectOrderedChats: Chat[] = [];
  const pinnedProjectOrderedChats: Chat[] = [];

  for (const c of filteredChats) {
    const key = chatKey(c);
    const chatPinIdx = pinnedChatOrder.get(key);
    const inPinnedProject =
      group === "project" && !isNoProject(c) && pinnedProjectIdSet.has(c.project.id);

    if (inPinnedProject) {
      let bucket = pinnedProjectChats.get(c.project.id);
      if (!bucket) {
        bucket = [];
        pinnedProjectChats.set(c.project.id, bucket);
      }
      bucket.push(c);
      pinnedProjectOrderedChats.push(c);
      continue;
    }

    if (chatPinIdx !== undefined) {
      pinnedFlatRaw.push({ order: chatPinIdx, chat: c });
      continue;
    }

    flatUnpinnedChats.push(c);
    if (isNoProject(c)) {
      standaloneChats.push(c);
    } else {
      let bucket = unpinnedProjectChats.get(c.project.id);
      if (!bucket) {
        bucket = [];
        unpinnedProjectChats.set(c.project.id, bucket);
      }
      bucket.push(c);
      unpinnedProjectOrderedChats.push(c);
    }
  }

  // 已置顶项目内部：若子会话也被置顶，排到该项目文件夹最前，其余保持原有排序。
  for (const [pid, list] of pinnedProjectChats) {
    if (list.length > 1 && pinnedChatOrder.size > 0) {
      const pinnedInside: { order: number; chat: Chat }[] = [];
      const restInside: Chat[] = [];
      for (const c of list) {
        const idx = pinnedChatOrder.get(chatKey(c));
        if (idx !== undefined) pinnedInside.push({ order: idx, chat: c });
        else restInside.push(c);
      }
      if (pinnedInside.length > 0) {
        pinnedInside.sort((a, b) => a.order - b.order);
        pinnedProjectChats.set(pid, [
          ...pinnedInside.map((x) => x.chat),
          ...restInside,
        ]);
      }
    }
  }

  pinnedFlatRaw.sort((a, b) => a.order - b.order);
  const pinnedFlatChats = pinnedFlatRaw.map((x) => x.chat);

  const orderedPinnedCandidates = orderProjects(
    pinnedProjectRaw,
    pinnedProjectOrderedChats,
    includeEmptyProjects,
  );
  const pinnedProjects = orderPinnedProjects(
    orderedPinnedCandidates,
    pinnedProjectKeys,
    getProjectKey,
  );
  const unpinnedProjects = orderProjects(
    unpinnedProjectRaw,
    unpinnedProjectOrderedChats,
    includeEmptyProjects,
  );

  return {
    pinnedProjects,
    unpinnedProjects,
    pinnedFlatChats,
    pinnedProjectChats,
    unpinnedProjectChats,
    standaloneChats,
    flatUnpinnedChats,
  };
}

function loadStringList(key: string): string[] {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return Array.from(
      new Set(
        parsed.filter(
          (k): k is string => typeof k === "string" && k.length > 0,
        ),
      ),
    );
  } catch {
    return [];
  }
}

function saveStringList(key: string, values: readonly string[]): void {
  try {
    localStorage.setItem(key, JSON.stringify(Array.from(new Set(values))));
  } catch {
    // 忽略受限环境下的存储写入失败
  }
}

export function loadPinnedProjects(): string[] {
  return loadStringList(PINNED_PROJECTS_KEY);
}

export function savePinnedProjects(keys: readonly string[]): void {
  saveStringList(PINNED_PROJECTS_KEY, keys);
}

export function loadHiddenProjects(): string[] {
  return loadStringList(HIDDEN_PROJECTS_KEY);
}

export function saveHiddenProjects(keys: readonly string[]): void {
  saveStringList(HIDDEN_PROJECTS_KEY, keys);
}

export function loadListPrefs(): ListPrefs {
  const fallback = defaultListPrefs();
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<ListPrefs>;
    const validFilters = getValidSourceFilters();
    return {
      group: parsed.group === "none" ? "none" : "project",
      order: parsed.order === "asc" ? "asc" : "desc",
      agent:
        typeof parsed.agent === "string" && validFilters.has(parsed.agent)
          ? (parsed.agent as SourceFilter)
          : "all",
      time:
        parsed.time === "today" ||
        parsed.time === "7d" ||
        parsed.time === "30d"
          ? parsed.time
          : "all",
      archived: Boolean(parsed.archived),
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
    const unreadKeys = Array.isArray(parsed.unreadKeys)
      ? parsed.unreadKeys
      : undefined;
    return pruneReadState({ baseline, readAt, unreadKeys });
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
