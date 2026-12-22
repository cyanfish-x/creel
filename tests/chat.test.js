import { expect, test } from "bun:test";
import { newChatDraft, receive } from "../src/chat";

function chat(id) {
  return {
    id,
    agent: "codex",
    project: { id: 0, path: "demo" },
    draft: "草稿",
    status: "连接中",
    turns: [
      { question: "上一轮", reply: "旧答案", notice: "" },
      { question: "本轮", reply: "", notice: "" },
    ],
  };
}

test("新建入口找回本项目最新的首条草稿，已在该草稿时允许另开对话", () => {
  const current = chat("history");
  const draft = { ...chat("draft"), agent: "agy", turns: [], status: "", draft: "第一行\n第二行" };
  const chats = [
    { ...draft, id: "other", project: { id: 1, path: "other" } },
    { ...draft, id: "empty", draft: "" },
    current,
    draft,
    { ...draft, id: "older" },
  ];
  expect(newChatDraft(chats, current)).toBe(draft);
  expect(newChatDraft(chats, chats[4])).toBe(draft);
  expect(newChatDraft(chats, draft)).toBeUndefined();
  expect(newChatDraft(chats.slice(0, 3), current)).toBeUndefined();
});

test("同项目同助手交错输出，切换列表顺序后仍按会话和轮次追加", () => {
  const a = chat("a");
  const b = chat("b");
  const first = receive([a, b], "a", 1, { delta: "甲" });
  const second = receive([first[1], first[0]], "b", 1, { delta: "乙" });
  const [other, target] = receive(second, "a", 1, { delta: "二" });
  expect(target.turns.map((t) => t.reply)).toEqual(["旧答案", "甲二"]);
  expect(other.turns.map((t) => t.reply)).toEqual(["旧答案", "乙"]);
  expect(target.draft).toBe("草稿");
  expect(a.turns[1].reply).toBe("");
});

test("生成通知只推进目标会话，不能撤销停止或重启已结束的会话", () => {
  for (const [before, after] of [["连接中", "生成中"], ["停止中", "停止中"], ["", ""]]) {
    const [a, b] = receive([{ ...chat("a"), status: before }, chat("b")], "a", 1, {
      notice: "生成中",
    });
    expect([a.status, b.status]).toEqual([after, "连接中"]);
  }
});

test("拒绝提示与后续正文同时保留", () => {
  const denied = receive([chat("a")], "a", 1, { notice: "未授权" });
  const [a] = receive(denied, "a", 1, { delta: "继续" });
  expect(a.turns[1]).toMatchObject({ question: "本轮", reply: "继续", notice: "未授权" });
});
