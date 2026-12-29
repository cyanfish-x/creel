import { expect, test } from "bun:test";
import type { Chat } from "../src/chat";
import { en } from "../src/locales/en";
import {
  SIDEBAR_MAX_WIDTH,
  SIDEBAR_MIN_WIDTH,
  chatSortAt,
  clampSidebarWidth,
  defaultListPrefs,
  filterAndSortChats,
  projectPreview,
  folderIndicatorKind,
  formatFullTime,
  formatSessionTime,
  hasActiveFilters,
  hasUnreadChats,
  isActiveChat,
  isChatArchived,
  isChatPinned,
  isChatUnread,
  isProjectPinned,
  markAllRead,
  markChatRead,
  markChatUnread,
  matchesSourceFilter,
  orderPinnedProjects,
  orderProjects,
  partitionPinnedSidebar,
  shortTime,
  threadIndicatorKind,
  toggleArchivedChat,
  togglePinnedChat,
  togglePinnedKey,
  type ReadState,
} from "../src/sidebar";

function makeChat(
  id: string,
  agent: "codex" | "agy",
  updatedAt: number,
  projectId = 1,
  overrides: Partial<Chat> = {},
): Chat {
  return {
    id,
    agent,
    project: { id: projectId, path: `D:\\proj-${projectId}` },
    turns: [{ question: `q-${id}`, reply: "ok", notice: "" }],
    draft: "",
    status: "",
    nativeId: `n-${id}`,
    updatedAt,
    ...overrides,
  };
}

test("默认按更新时间倒序混排双 Agent，支持切回正序", () => {
  const chats = [
    makeChat("c1", "codex", 1000),
    makeChat("a2", "agy", 3000),
    makeChat("c2", "codex", 2000),
    makeChat("a1", "agy", 500),
  ];

  const desc = filterAndSortChats(chats, defaultListPrefs(), 5000);
  expect(desc.map((c) => c.id)).toEqual(["a2", "c2", "c1", "a1"]);

  const asc = filterAndSortChats(
    chats,
    { ...defaultListPrefs(), order: "asc" },
    5000,
  );
  expect(asc.map((c) => c.id)).toEqual(["a1", "c1", "c2", "a2"]);
});

test("按 Agent 与时间范围过滤，并正确反映激活态", () => {
  const now = new Date("2026-12-22T15:00:00+08:00").getTime();
  const day = 24 * 60 * 60 * 1000;
  const chats = [
    makeChat("today-c", "codex", now - 60_000),
    makeChat("today-a", "agy", now - 120_000),
    makeChat("week-c", "codex", now - 3 * day),
    makeChat("month-a", "agy", now - 15 * day),
    makeChat("old-c", "codex", now - 45 * day),
  ];

  expect(hasActiveFilters(defaultListPrefs())).toBe(false);
  expect(
    hasActiveFilters({ ...defaultListPrefs(), order: "asc" }),
  ).toBe(true);

  expect(
    filterAndSortChats(chats, { ...defaultListPrefs(), agent: "agy" }, now).map(
      (c) => c.id,
    ),
  ).toEqual(["today-a", "month-a"]);

  expect(
    filterAndSortChats(chats, { ...defaultListPrefs(), time: "today" }, now).map(
      (c) => c.id,
    ),
  ).toEqual(["today-c", "today-a"]);

  expect(
    filterAndSortChats(chats, { ...defaultListPrefs(), time: "7d" }, now).map(
      (c) => c.id,
    ),
  ).toEqual(["today-c", "today-a", "week-c"]);

  expect(
    filterAndSortChats(
      chats,
      { ...defaultListPrefs(), agent: "codex", time: "30d" },
      now,
    ).map((c) => c.id),
  ).toEqual(["today-c", "week-c"]);
});

test("项目顺序跟随可见会话排序，过滤时隐藏空项目", () => {
  const p1 = { id: 1, path: "one" };
  const p2 = { id: 2, path: "two" };
  const p3 = { id: 3, path: "three" };
  const chats = [
    makeChat("old", "codex", 100, 1),
    makeChat("new", "agy", 300, 2),
  ];
  const ordered = filterAndSortChats(chats, defaultListPrefs(), 500);
  expect(orderProjects([p1, p2, p3], ordered, true).map((p) => p.id)).toEqual([
    2, 1, 3,
  ]);
  expect(orderProjects([p1, p2, p3], ordered, false).map((p) => p.id)).toEqual([
    2, 1,
  ]);
});

test("已读水位：首启不误报，新更新触发未读，已读和全部已读按水位收敛", () => {
  const baseline = 1000;
  let state: ReadState = { baseline, readAt: {} };
  const oldChat = makeChat("old", "codex", 900);
  const newChat = makeChat("new", "agy", 1500);

  // 早于首启水位默认已读
  expect(isChatUnread(oldChat, state)).toBe(false);
  // 晚于首启水位未读，但当前正在查看的会话不显示未读
  expect(isChatUnread(newChat, state)).toBe(true);
  expect(isChatUnread(newChat, state, newChat.id)).toBe(false);

  // 打开会话后写入 readAt，清除未读
  state = markChatRead(state, newChat, 1600);
  expect(isChatUnread(newChat, state)).toBe(false);

  // 若外部 CLI 再次更新该会话（updatedAt > readAt），重新变为未读
  const updatedAgain = { ...newChat, updatedAt: 2000 };
  expect(isChatUnread(updatedAgain, state)).toBe(true);

  // 运行时显式 unread 标志同样优先显示未读
  const runtimeUnread = makeChat("rt", "codex", 800, 1, { unread: true });
  expect(isChatUnread(runtimeUnread, state)).toBe(true);

  // 全部标为已读：推进 baseline（含未来时间戳容错）并清空 readAt
  const futureChat = makeChat("future", "agy", 5000);
  state = markAllRead(state, [updatedAgain, futureChat], 2500);
  expect(state.baseline).toBe(5000);
  expect(state.readAt).toEqual({});
  expect(isChatUnread(updatedAgain, state)).toBe(false);
  expect(isChatUnread(futureChat, state)).toBe(false);
});

test("项目级未读聚合：任一非当前会话未读时返回 true", () => {
  const state: ReadState = { baseline: 1000, readAt: {} };
  const readChat = makeChat("read", "codex", 900);
  const unreadChat = makeChat("unread", "agy", 1500);
  const runtimeUnread = makeChat("rt", "codex", 800, 1, { unread: true });

  expect(hasUnreadChats([], state)).toBe(false);
  expect(hasUnreadChats([readChat], state)).toBe(false);
  expect(hasUnreadChats([readChat, unreadChat], state)).toBe(true);
  expect(hasUnreadChats([readChat, unreadChat], state, unreadChat.id)).toBe(
    false,
  );
  expect(hasUnreadChats([readChat, runtimeUnread], state)).toBe(true);
  expect(hasUnreadChats([readChat, runtimeUnread], state, runtimeUnread.id)).toBe(
    false,
  );
});

test("会话列表时间：1小时内显示相对时间，超过1小时回退到绝对时间", () => {
  const now = new Date("2026-12-22T22:30:00+08:00").getTime();
  const min = 60_000;

  expect(formatSessionTime(now - 20_000, now)).toBe(en.sidebar.justNow);
  expect(formatSessionTime(now - 1 * min, now)).toBe("1m");
  expect(formatSessionTime(now - 59 * min - 59_000, now)).toBe("59m");
  expect(formatSessionTime(now - 60 * min, now)).toBe(
    shortTime(now - 60 * min, now),
  );
  expect(formatSessionTime(now - 3 * 60 * min, now, "19:30")).toBe("19:30");
  expect(formatSessionTime(now - 2 * 24 * 60 * min, now)).toBe("12/20");
  // 无有效时间戳或未来时间戳时不误报为“刚刚”
  expect(formatSessionTime(undefined, now, "18:00")).toBe("18:00");
  expect(formatSessionTime(0, now)).toBe("");
  expect(formatSessionTime(now + 10 * min, now, "22:40")).toBe("22:40");

  // 悬停卡片完整时间：当天显示 HH:MM，同年显示 M/D HH:MM，跨年带年份
  const localNow = new Date(2026, 11, 22, 22, 30).getTime();
  expect(formatFullTime(localNow - 30 * min, localNow)).toBe("22:00");
  const earlierThisYear = new Date(2026, 11, 20, 18, 35).getTime();
  expect(formatFullTime(earlierThisYear, localNow)).toBe("12/20 18:35");
  const lastYear = new Date(2025, 10, 5, 9, 8).getTime();
  expect(formatFullTime(lastYear, localNow)).toBe("2025/11/5 09:08");
  expect(formatFullTime(undefined, localNow, "18:00")).toBe("18:00");
  expect(formatFullTime(0, localNow)).toBe("");
});

test("左侧边栏宽度限制在最小与最大值之间，并兼顾视口余量", () => {
  expect(clampSidebarWidth(120, 1280)).toBe(SIDEBAR_MIN_WIDTH);
  expect(clampSidebarWidth(280.6, 1280)).toBe(281);
  expect(clampSidebarWidth(600, 1280)).toBe(SIDEBAR_MAX_WIDTH);
  // 窄视口时预留右侧主区域最小宽度
  expect(clampSidebarWidth(420, 700)).toBe(340);
  expect(clampSidebarWidth(420, 500)).toBe(SIDEBAR_MIN_WIDTH);
  expect(clampSidebarWidth(Number.NaN, 1280)).toBe(SIDEBAR_MIN_WIDTH);
});

test("手动标记未读优先于水位与当前激活态，已读与全部已读会清除", () => {
  const oldChat = makeChat("old", "codex", 900);
  let state: ReadState = { baseline: 1000, readAt: {} };
  expect(isChatUnread(oldChat, state, oldChat.id)).toBe(false);

  state = markChatUnread(state, oldChat);
  expect(isChatUnread(oldChat, state, oldChat.id)).toBe(true);
  expect(hasUnreadChats([oldChat], state, oldChat.id)).toBe(true);

  // 即使更新时间戳早于 baseline，显式标为已读仍应清除手动未读
  state = markChatRead(state, oldChat, 950);
  expect(isChatUnread(oldChat, state)).toBe(false);
  expect(state.unreadKeys).toBeUndefined();

  // 全部已读同样清空手动未读
  state = markChatUnread(state, oldChat);
  state = markAllRead(state, [oldChat], 1200);
  expect(isChatUnread(oldChat, state)).toBe(false);
  expect(state.unreadKeys).toBeUndefined();
});

test("会话置顶按 chatKey 切换，新置顶排在前面", () => {
  const c1 = makeChat("c1", "codex", 1000);
  const c2 = makeChat("c2", "agy", 2000);
  let pinned: string[] = [];

  expect(isChatPinned(pinned, c1)).toBe(false);
  pinned = togglePinnedChat(pinned, c1);
  pinned = togglePinnedChat(pinned, c2);
  expect(pinned).toEqual(["agy:n-c2", "codex:n-c1"]);
  expect(isChatPinned(pinned, c1)).toBe(true);

  pinned = togglePinnedChat(pinned, c1);
  expect(pinned).toEqual(["agy:n-c2"]);
  expect(isChatPinned(pinned, c1)).toBe(false);
});

test("项目置顶按置顶顺序提前，且保留未置顶项目的原有顺序", () => {
  const items = [
    { key: "p1" },
    { key: "p2" },
    { key: "p3" },
    { key: "p4" },
  ];
  let pinned: string[] = [];
  pinned = togglePinnedKey(pinned, "p3");
  pinned = togglePinnedKey(pinned, "p2");
  expect(isProjectPinned(pinned, "p2")).toBe(true);
  expect(isProjectPinned(pinned, "p1")).toBe(false);

  expect(orderPinnedProjects(items, pinned, (p) => p.key).map((p) => p.key)).toEqual([
    "p2",
    "p3",
    "p1",
    "p4",
  ]);

  pinned = togglePinnedKey(pinned, "p2");
  expect(orderPinnedProjects(items, pinned, (p) => p.key).map((p) => p.key)).toEqual([
    "p3",
    "p1",
    "p2",
    "p4",
  ]);
});

test("四源筛选、单条归档过滤、活跃态判定与工作区目录拆分", () => {
  const cCli = makeChat("c-cli", "codex", 4000, 1, { source: "codex_cli" });
  const cDesk = makeChat("c-desk", "codex", 3000, 2, {
    source: "codex_desktop",
    status: "running",
  });
  const aCli = makeChat("a-cli", "agy", 2000, 1, { source: "agy_cli" });
  const aDesk = makeChat("a-desk", "agy", 1000, 3, { source: "agy_desktop" });
  const all = [cCli, cDesk, aCli, aDesk];

  expect(matchesSourceFilter(cDesk, "codex")).toBe(true);
  expect(matchesSourceFilter(cDesk, "codex_desktop")).toBe(true);
  expect(matchesSourceFilter(cDesk, "codex_cli")).toBe(false);
  expect(matchesSourceFilter(aDesk, "agy_desktop")).toBe(true);
  expect(matchesSourceFilter(aCli, "agy_desktop")).toBe(false);

  expect(isActiveChat(cDesk)).toBe(true);
  expect(isActiveChat(cCli)).toBe(false);

  expect(
    filterAndSortChats(all, { ...defaultListPrefs(), agent: "agy_desktop" }, 5000).map(
      (c) => c.id,
    ),
  ).toEqual(["a-desk"]);

  let archived: string[] = [];
  archived = toggleArchivedChat(archived, aCli);
  expect(isChatArchived(archived, aCli)).toBe(true);

  expect(
    filterAndSortChats(all, defaultListPrefs(), 5000, archived).map((c) => c.id),
  ).toEqual(["c-cli", "c-desk", "a-desk"]);

  expect(
    filterAndSortChats(
      all,
      { ...defaultListPrefs(), archived: true },
      5000,
      archived,
    ).map((c) => c.id),
  ).toEqual(["a-cli"]);
  expect(hasActiveFilters({ ...defaultListPrefs(), archived: true })).toBe(true);
});

test("方案B置顶分区：整项目移入置顶区，子会话叠加排项目最前，单条与无项目会话根目录平铺", () => {
  const pCreel = { id: 1, path: "D:\\creel" };
  const pTellux = { id: 2, path: "D:\\tellux" };
  const c1 = makeChat("c1", "codex", 1000, 1);
  const c2 = makeChat("c2", "agy", 3000, 1);
  const t1 = makeChat("t1", "codex", 2500, 2);
  const t2 = makeChat("t2", "agy", 1500, 2);
  const s1 = makeChat("s1", "codex", 2000, 99, {
    project: { id: 99, path: "no-project", isNoProject: true },
  });
  const s2 = makeChat("s2", "agy", 500, 99, {
    project: { id: 99, path: "no-project", isNoProject: true },
  });

  const filtered = filterAndSortChats(
    [c1, c2, t1, t2, s1, s2],
    defaultListPrefs(),
    5000,
  );

  // 场景：整项目置顶 creel，同时置顶 creel 下的 c1、tellux 下的 t2、无项目 s1
  const part = partitionPinnedSidebar({
    projects: [pCreel, pTellux],
    filteredChats: filtered,
    pinnedChatKeys: ["codex:n-s1", "codex:n-c1", "agy:n-t2"],
    pinnedProjectKeys: ["d:\\creel"],
    getProjectKey: (p) => p.path.toLowerCase(),
    isNoProject: (c) => Boolean(c.project.isNoProject),
    group: "project",
    includeEmptyProjects: true,
  });

  // creel 移入置顶区，tellux 留在项目区，互不重复
  expect(part.pinnedProjects.map((p) => p.id)).toEqual([1]);
  expect(part.unpinnedProjects.map((p) => p.id)).toEqual([2]);

  // 已置顶项目 creel 内：被置顶的 c1 排在更新更晚的 c2 前面，且不重复出现在根目录
  expect(part.pinnedProjectChats.get(1)?.map((c) => c.id)).toEqual(["c1", "c2"]);

  // 置顶区根目录平铺：无项目 s1 与未置顶项目下的 t2（按置顶顺序）
  expect(part.pinnedFlatChats.map((c) => c.id)).toEqual(["s1", "t2"]);

  // 下方 tellux 只剩未置顶的 t1；下方对话区只剩未置顶的 s2
  expect(part.unpinnedProjectChats.get(2)?.map((c) => c.id)).toEqual(["t1"]);
  expect(part.standaloneChats.map((c) => c.id)).toEqual(["s2"]);

  // 扁平模式下不拆项目，全部置顶会话进入 pinnedFlatChats
  const flatPart = partitionPinnedSidebar({
    projects: [pCreel, pTellux],
    filteredChats: filtered,
    pinnedChatKeys: ["codex:n-s1", "codex:n-c1", "agy:n-t2"],
    pinnedProjectKeys: ["d:\\creel"],
    getProjectKey: (p) => p.path.toLowerCase(),
    isNoProject: (c) => Boolean(c.project.isNoProject),
    group: "none",
    includeEmptyProjects: true,
  });
  expect(flatPart.pinnedProjects).toEqual([]);
  expect(flatPart.pinnedFlatChats.map((c) => c.id)).toEqual(["s1", "c1", "t2"]);
  expect(flatPart.flatUnpinnedChats.map((c) => c.id)).toEqual(["c2", "t1", "s2"]);
});

test("按最后提问时间（Last Prompt）排序：并行执行与后台完成不导致项目或会话跳动", () => {
  const pA = { id: 1, path: "D:\\proj-a" };
  const pB = { id: 2, path: "D:\\proj-b" };
  // A 先发起（1000），B 后发起（2000）
  const chatA = makeChat("a", "codex", 1000, 1, {
    lastPromptAt: 1000,
    status: "generating",
    turns: [{ started: 1000, question: "q-a", reply: "", notice: "" }],
  });
  const chatB = makeChat("b", "agy", 2000, 2, {
    lastPromptAt: 2000,
    status: "running",
    turns: [{ started: 2000, question: "q-b", reply: "", notice: "" }],
  });
  const historyOnly = makeChat("h", "codex", 1500, 3);

  expect(chatSortAt(chatA)).toBe(1000);
  expect(chatSortAt(historyOnly)).toBe(1500);

  // 即使 A 后台远端同步或先完成把 updatedAt 推高到 6000，顺序依然保持 [b, h, a]
  const chatAUpdated = {
    ...chatA,
    status: "",
    updatedAt: 6000,
    turns: [{ started: 1000, ended: 6000, question: "q-a", reply: "done", notice: "" }],
  };
  const ordered = filterAndSortChats(
    [chatAUpdated, chatB, historyOnly],
    defaultListPrefs(),
    7000,
  );
  expect(ordered.map((c) => c.id)).toEqual(["b", "h", "a"]);
  expect(orderProjects([pA, pB], ordered, true).map((p) => p.id)).toEqual([2, 1]);

  // 只有用户在 A 中再次发起提问，A 和项目 A 才会排到 B 前面
  const chatAPromptedAgain = {
    ...chatAUpdated,
    lastPromptAt: 8000,
    updatedAt: 8000,
    status: "connecting",
  };
  const reordered = filterAndSortChats(
    [chatAPromptedAgain, chatB, historyOnly],
    defaultListPrefs(),
    9000,
  );
  expect(reordered.map((c) => c.id)).toEqual(["a", "b", "h"]);
  expect(orderProjects([pA, pB], reordered, true).map((p) => p.id)).toEqual([1, 2]);
});

test("侧栏状态收敛：会话与折叠项目按克制图形优先级分类", () => {
  const readState: ReadState = { baseline: 1000, readAt: {} };
  const waiting = makeChat("w", "codex", 1200, 1, { status: "waiting_approval" });
  const running = makeChat("r", "agy", 1200, 1, { status: "generating" });
  const stopping = makeChat("s", "codex", 1200, 1, { status: "stopping" });
  const unreadFailed = makeChat("uf", "codex", 1500, 1, {
    unread: true,
    turns: [{ question: "q", reply: "", notice: "", outcome: "failed" }],
  });
  const unreadSendFailed = makeChat("usf", "agy", 1500, 1, {
    unread: true,
    sendError: "network EOF",
    turns: [{ question: "q", reply: "ok", notice: "", outcome: "completed" }],
  });
  const unreadDone = makeChat("ud", "agy", 1500, 1, {
    unread: true,
    turns: [{ question: "q", reply: "ok", notice: "", outcome: "completed" }],
  });
  const idle = makeChat("i", "codex", 900, 1);

  expect(threadIndicatorKind(waiting, readState)).toBe("waiting");
  expect(threadIndicatorKind(running, readState)).toBe("running");
  expect(threadIndicatorKind(stopping, readState)).toBe("running");
  expect(threadIndicatorKind(unreadFailed, readState)).toBe("unread_failed");
  expect(threadIndicatorKind(unreadSendFailed, readState)).toBe("unread_failed");
  expect(threadIndicatorKind(unreadDone, readState)).toBe("unread");
  expect(threadIndicatorKind(unreadDone, readState, unreadDone.id)).toBe("idle");
  expect(threadIndicatorKind(idle, readState)).toBe("idle");

  // 折叠文件夹按 等待审批 > 运行中 > 未读 > 无 聚合
  expect(folderIndicatorKind([idle, unreadDone, running, waiting], readState, undefined, true)).toBe("waiting");
  expect(folderIndicatorKind([idle, unreadDone, running], readState, undefined, true)).toBe("running");
  expect(folderIndicatorKind([idle, unreadDone], readState, undefined, true)).toBe("unread");
  expect(folderIndicatorKind([idle], readState, undefined, true)).toBe("none");

  // 展开文件夹不重复显示转圈或等待审批，仅保留未读聚合点
  expect(folderIndicatorKind([idle, running, waiting], readState, undefined, false)).toBe("unread");
  expect(folderIndicatorKind([idle, { ...running, updatedAt: 900 }], readState, undefined, false)).toBe("none");
});

test("项目预览只在能节省空间时收起，并保留选中、运行、审批、未读和置顶项", () => {
  const rows = Array.from({ length: 12 }, (_, i) => makeChat(String(i), "codex", 900 - i));
  const state = { baseline: 1000, readAt: {} };
  const preview = (n: number) => projectPreview(rows.slice(0, n), state, undefined, []);
  expect(preview(6)).toHaveLength(6);
  expect(preview(7)).toEqual(rows.slice(0, 5));
  rows[6].status = "running";
  rows[7].status = "waiting_approval";
  rows[8].unread = true;
  expect(preview(9)).toHaveLength(9);
  const pins = togglePinnedChat([], rows[9]);
  expect(projectPreview(rows, state, "11", pins).map((c) => c.id))
    .toEqual(["0", "1", "2", "3", "4", "6", "7", "8", "9", "11"]);
});

test("纯对话先分离置顶项，再折叠历史并保留当前会话", () => {
  const chats = Array.from({ length: 9 }, (_, i) =>
    makeChat(String(i), "codex", 900 - i, 99, {
      project: { id: 99, path: "no-project", isNoProject: true },
    }),
  );
  const pins = togglePinnedChat([], chats[0]);
  const { standaloneChats } = partitionPinnedSidebar({
    projects: [],
    filteredChats: chats,
    pinnedChatKeys: pins,
    pinnedProjectKeys: [],
    getProjectKey: (p) => p.path,
    isNoProject: (c) => Boolean(c.project.isNoProject),
    group: "project",
    includeEmptyProjects: true,
  });
  expect(standaloneChats).toHaveLength(8);
  const preview = projectPreview(standaloneChats, { baseline: 1000, readAt: {} }, "8", pins);
  expect(preview.map((c) => c.id)).toEqual(["1", "2", "3", "4", "5", "8"]);
});
