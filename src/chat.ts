export type Agent = "codex" | "agy";
export type Project = { id: number; path: string };
export type Activity = {
  id?: string;
  label?: string;
  detail?: string;
  status?: string;
};
export type Turn = {
  question: string;
  reply: string;
  notice: string;
  time?: string;
  blocks?: (string | Activity)[];
};
export type Chat = {
  id: string;
  project: Project;
  agent: Agent;
  turns: Turn[];
  draft: string;
  status: string;
  catalog?: import("./models").Catalog;
  loading?: string;
  retryModel?: string;
  problem?: string;
};
export type Event = {
  delta?: string;
  notice?: string;
  activity?: Activity;
  boundary?: boolean;
};

export function newChatDraft(chats: Chat[], project: Project) {
  return chats.find((c) => c.project.id === project.id && !c.turns.length);
}

export function chatHistory(chats: Chat[], search: string) {
  const query = search.toLowerCase();
  return chats.filter((c) =>
    c.turns[0]?.question.toLowerCase().includes(query),
  );
}

export function changeTurn(
  chats: Chat[],
  id: string,
  index: number,
  update: (turn: Turn) => Turn,
): Chat[] {
  return chats.map((chat) =>
    chat.id === id
      ? {
          ...chat,
          turns: chat.turns.map((t, i) => (i === index ? update(t) : t)),
        }
      : chat,
  );
}

export function receive(
  chats: Chat[],
  id: string,
  index: number,
  event: Event,
): Chat[] {
  if (event.notice === "生成中") {
    return chats.map((chat) =>
      chat.id === id &&
      index === chat.turns.length - 1 &&
      chat.status === "连接中"
        ? { ...chat, status: "生成中" }
        : chat,
    );
  }
  return changeTurn(chats, id, index, (t) => {
    const blocks = [...(t.blocks ?? [])];
    const last = blocks.at(-1);
    const item = event.activity;
    if (item) {
      const i = item.id
        ? blocks.findIndex((b) => typeof b !== "string" && b.id === item.id)
        : -1;
      if (i < 0) blocks.push(item);
      else {
        const prev = blocks[i] as Activity;
        blocks[i] = {
          ...prev,
          label: item.label || prev.label,
          status: item.status || prev.status,
          detail: item.detail || prev.detail,
        };
      }
    } else if (event.boundary) {
      if (typeof last === "string" && last) blocks.push("");
    } else if (event.delta) {
      if (typeof last === "string")
        blocks[blocks.length - 1] = last + event.delta;
      else blocks.push(event.delta);
    }
    return {
      ...t,
      blocks,
      reply: blocks.filter((b) => typeof b === "string").join("\n\n"),
      notice: event.notice ?? t.notice,
    };
  });
}
