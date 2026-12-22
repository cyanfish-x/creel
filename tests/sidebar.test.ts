import { expect, test } from "bun:test";
import type { Chat } from "../src/chat";
import {
  defaultListPrefs,
  filterAndSortChats,
  hasActiveFilters,
  isChatUnread,
  markAllRead,
  markChatRead,
  orderProjects,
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
