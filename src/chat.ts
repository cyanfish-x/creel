export type Agent = "codex" | "agy";
export type Project = { id: number; path: string };
export type Turn = { question: string; reply: string; notice: string };
export type Chat = {
  id: string;
  project: Project;
  agent: Agent;
  turns: Turn[];
  draft: string;
  status: string;
};
export type Event = { delta?: string; notice?: string };

export function changeTurn(
  chats: Chat[],
  id: string,
  index: number,
  update: (turn: Turn) => Turn,
): Chat[] {
  return chats.map((chat) =>
    chat.id === id
      ? { ...chat, turns: chat.turns.map((t, i) => (i === index ? update(t) : t)) }
      : chat,
  );
}

export function receive(chats: Chat[], id: string, index: number, event: Event): Chat[] {
  if (event.notice === "生成中") {
    return chats.map((chat) =>
      chat.id === id && chat.status === "连接中"
        ? { ...chat, status: "生成中" }
        : chat,
    );
  }
  return changeTurn(chats, id, index, (t) => ({
    ...t,
    reply: t.reply + (event.delta ?? ""),
    notice: event.notice ?? t.notice,
  }));
}
