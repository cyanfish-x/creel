import { expect, test } from "bun:test";
import { chatHistory, newChatDraft, receive } from "../src/chat";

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

test("同项目复用空白或已输入的首条草稿，续聊草稿不参与", () => {
  const sent = chat("history");
  const empty = { ...chat("empty"), turns: [], status: "", draft: "" };
  const other = { ...empty, project: { id: 1, path: "other" } };
  const draft = { ...empty, agent: "agy", draft: "第一行\n第二行" };
  expect(newChatDraft([other, sent], sent.project)).toBeUndefined();
  expect(newChatDraft([other, sent, empty], empty.project)).toBe(empty);
  expect(newChatDraft([other, sent, draft], draft.project)).toBe(draft);
  expect(newChatDraft([other, sent, draft], sent.project)).toBe(draft);
});

test("首条发送前不进入历史和搜索，发送后按首条问题检索", () => {
  const draft = { ...chat("new"), turns: [], draft: "Hello" };
  const sent = { ...draft, draft: "", turns: [{ question: "Hello" }] };
  expect(chatHistory([draft], "")).toEqual([]);
  expect(chatHistory([draft], "新建对话")).toEqual([]);
  expect(chatHistory([draft], "hello")).toEqual([]);
  expect(chatHistory([sent], "")).toEqual([sent]);
  expect(chatHistory([sent], "hello")).toEqual([sent]);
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
