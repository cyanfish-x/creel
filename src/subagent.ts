import { restoredTurns, running, type Activity, type StepPlan, type Turn } from "./chat";

export type SubAgentOpenResult = {
  subscriptionId: string;
  live: boolean;
  status: string;
  model?: string;
  effort?: string;
  turns: Turn[];
  seq: number;
  notice?: string;
};

export type SubAgentEventKind = "snapshot" | "event" | "status";

export type SubAgentEventEnvelope = {
  subscriptionId: string;
  seq: number;
  kind: SubAgentEventKind;
  payload: Record<string, unknown>;
};

export type SubAgentViewState = {
  loading: boolean;
  error: string;
  subscriptionId: string | null;
  seq: number;
  live: boolean;
  status: string;
  model?: string;
  effort?: string;
  notice?: string;
  turns: Turn[];
};

const INSPECTABLE_AGENTS = new Set(["codex", "zcode-desktop", "agy"]);

export function canInspectSubAgent(agent?: string, childId?: string): boolean {
  return Boolean(agent && INSPECTABLE_AGENTS.has(agent) && childId?.trim());
}

export function initialSubAgentViewState(): SubAgentViewState {
  return {
    loading: true,
    error: "",
    subscriptionId: null,
    seq: 0,
    live: false,
    status: "running",
    turns: [],
  };
}

function normalizeTurns(raw: unknown): Turn[] {
  if (!Array.isArray(raw)) return [];
  const normalized = restoredTurns(raw as Parameters<typeof restoredTurns>[0]);
  return normalized.map((turn, idx) => {
    const src = raw[idx] as Record<string, unknown> | undefined;
    const tid =
      typeof src?.turnId === "string" && src.turnId
        ? src.turnId
        : typeof src?.nativeTurnId === "string" && src.nativeTurnId
          ? src.nativeTurnId
          : turn.turnId;
    return tid ? { ...turn, turnId: tid } : turn;
  });
}

export function applySubAgentOpen(result: SubAgentOpenResult): SubAgentViewState {
  return {
    loading: false,
    error: "",
    subscriptionId: result.subscriptionId || null,
    seq: result.seq ?? 0,
    live: Boolean(result.live),
    status: result.status || (result.live ? "running" : "completed"),
    ...(result.model ? { model: result.model } : {}),
    ...(result.effort ? { effort: result.effort } : {}),
    ...(result.notice ? { notice: result.notice } : {}),
    turns: normalizeTurns(result.turns),
  };
}

function joinReplyBlocks(blocks: (string | Activity)[]): string {
  return blocks
    .filter((b): b is string => typeof b === "string" && b.length > 0)
    .join("\n\n");
}

function upsertActivityBlock(blocks: (string | Activity)[], incoming: Activity): (string | Activity)[] {
  const next = blocks.slice();
  const id = incoming.id;
  const idx = id
    ? next.findIndex((b) => typeof b !== "string" && b.id === id)
    : -1;
  if (idx >= 0) {
    const prev = next[idx] as Activity;
    const merged: Activity = { ...prev };
    for (const [k, v] of Object.entries(incoming)) {
      if (k === "append" || v === undefined || v === null || v === "") continue;
      if (k === "subAgent" && typeof v === "object") {
        merged.subAgent = { ...(prev.subAgent ?? {}), ...(v as Activity["subAgent"]) };
        continue;
      }
      (merged as Record<string, unknown>)[k] = v;
    }
    if (incoming.append) {
      let cur = (merged.detail ?? "") + incoming.append;
      if (cur.length > 65_536) {
        cur = cur.slice(-64_000);
        merged.truncated = true;
      }
      merged.detail = cur;
    }
    next[idx] = merged;
  } else {
    const created: Activity = { ...incoming };
    if (created.append) {
      created.detail = created.append;
      delete created.append;
    }
    next.push(created);
  }
  return next;
}

function findOrAppendTurn(
  turns: Turn[],
  turnId?: string,
  createWith?: Partial<Turn>,
): { nextTurns: Turn[]; index: number } {
  if (turnId) {
    const existing = turns.findIndex((t) => t.turnId === turnId);
    if (existing >= 0) {
      return { nextTurns: turns.slice(), index: existing };
    }
  } else if (turns.length > 0) {
    return { nextTurns: turns.slice(), index: turns.length - 1 };
  }
  const created: Turn = {
    ...(turnId ? { turnId } : {}),
    question: "",
    reply: "",
    notice: "",
    blocks: [],
    messages: {},
    ...createWith,
  };
  return { nextTurns: [...turns, created], index: turns.length };
}

export function applySubAgentEnvelope(
  prev: SubAgentViewState,
  env: SubAgentEventEnvelope,
): SubAgentViewState {
  if (!prev.subscriptionId || env.subscriptionId !== prev.subscriptionId) {
    return prev;
  }
  if (env.seq <= prev.seq) {
    return prev;
  }

  if (env.kind === "snapshot") {
    const p = env.payload;
    const live = typeof p.live === "boolean" ? p.live : prev.live;
    const status = typeof p.status === "string" ? p.status : prev.status;
    return {
      ...prev,
      loading: false,
      error: "",
      seq: env.seq,
      live,
      status,
      ...(typeof p.model === "string" && p.model ? { model: p.model } : {}),
      ...(typeof p.effort === "string" && p.effort ? { effort: p.effort } : {}),
      notice: typeof p.notice === "string" ? p.notice : prev.notice,
      turns: normalizeTurns(p.turns),
    };
  }

  if (env.kind === "status") {
    const p = env.payload;
    return {
      ...prev,
      seq: env.seq,
      live: typeof p.live === "boolean" ? p.live : prev.live,
      status: typeof p.status === "string" ? p.status : prev.status,
      ...(typeof p.notice === "string" ? { notice: p.notice } : {}),
    };
  }

  // kind === "event"
  const turnId = typeof env.payload.turnId === "string" ? env.payload.turnId : undefined;
  const eventKind = typeof env.payload.eventKind === "string" ? env.payload.eventKind : "";
  const p =
    env.payload.payload && typeof env.payload.payload === "object"
      ? (env.payload.payload as Record<string, unknown>)
      : {};

  if (eventKind === "turnStarted") {
    const started = typeof p.started === "number" ? p.started : Date.now();
    const question = typeof p.question === "string" ? p.question : "";
    const { nextTurns, index } = findOrAppendTurn(prev.turns, turnId, {
      question,
      started,
    });
    const cur = nextTurns[index];
    nextTurns[index] = {
      ...cur,
      ...(question && !cur.question ? { question } : {}),
      started: cur.started ?? started,
      outcome: undefined,
      ended: undefined,
    };
    return {
      ...prev,
      loading: false,
      seq: env.seq,
      live: true,
      status: "running",
      turns: nextTurns,
    };
  }

  if (eventKind === "turnDelta") {
    const { nextTurns, index } = findOrAppendTurn(prev.turns, turnId, {
      started: Date.now(),
    });
    const cur = nextTurns[index];
    const blocks = (cur.blocks ?? []).slice();
    const messages = { ...(cur.messages ?? {}) };
    let memoryReferences = cur.memoryReferences ? cur.memoryReferences.slice() : undefined;

    if (p.boundary === true) {
      const last = blocks[blocks.length - 1];
      if (typeof last === "string" && last.length > 0) {
        blocks.push("");
      }
      nextTurns[index] = { ...cur, blocks, messages };
      return { ...prev, seq: env.seq, live: true, status: "running", turns: nextTurns };
    }

    if (Array.isArray(p.memoryReferences)) {
      const existing = memoryReferences ?? [];
      for (const entry of p.memoryReferences) {
        if (!entry || typeof entry !== "object") continue;
        const loc = (entry as { location?: string }).location;
        const note = (entry as { note?: string }).note ?? "";
        if (loc && !existing.some((r) => r.location === loc && r.note === note)) {
          existing.push({ location: loc, note });
        }
      }
      if (existing.length > 0) memoryReferences = existing;
    }

    const delta = typeof p.delta === "string" ? p.delta : undefined;
    const snapshot = typeof p.snapshot === "string" ? p.snapshot : undefined;
    if (delta !== undefined || snapshot !== undefined) {
      const msgKey =
        typeof p.messageId === "string" && p.messageId ? `m:${p.messageId}` : undefined;
      let blockIdx = msgKey !== undefined ? messages[msgKey] : undefined;
      if (blockIdx === undefined || blockIdx >= blocks.length) {
        const last = blocks[blocks.length - 1];
        if (typeof last === "string" && (msgKey === undefined || last.length === 0)) {
          blockIdx = blocks.length - 1;
        } else {
          blocks.push("");
          blockIdx = blocks.length - 1;
        }
        if (msgKey !== undefined) messages[msgKey] = blockIdx;
      }
      const oldText = typeof blocks[blockIdx] === "string" ? (blocks[blockIdx] as string) : "";
      blocks[blockIdx] = snapshot !== undefined ? snapshot : oldText + (delta ?? "");
    }

    nextTurns[index] = {
      ...cur,
      blocks,
      messages,
      reply: joinReplyBlocks(blocks),
      ...(memoryReferences ? { memoryReferences } : {}),
    };
    return {
      ...prev,
      loading: false,
      seq: env.seq,
      live: true,
      status: "running",
      turns: nextTurns,
    };
  }

  if (eventKind === "turnActivity") {
    const { nextTurns, index } = findOrAppendTurn(prev.turns, turnId, {
      started: Date.now(),
    });
    const cur = nextTurns[index];
    let blocks = cur.blocks ?? [];
    let plan: StepPlan | undefined = cur.plan;
    let notice = cur.notice;

    if (p.plan && typeof p.plan === "object") {
      const steps = Array.isArray((p.plan as StepPlan).steps)
        ? (p.plan as StepPlan).steps
        : [];
      plan = steps.length > 0 ? { ...(p.plan as StepPlan), steps } : undefined;
    }
    if (typeof p.notice === "string" && p.notice && p.phase !== "retrying") {
      notice = p.notice;
    }
    if (p.activity && typeof p.activity === "object") {
      blocks = upsertActivityBlock(blocks, p.activity as Activity);
    }

    nextTurns[index] = {
      ...cur,
      blocks,
      notice,
      ...(plan ? { plan } : { plan: undefined }),
    };
    return {
      ...prev,
      loading: false,
      seq: env.seq,
      live: true,
      status: "running",
      turns: nextTurns,
    };
  }

  if (eventKind === "turnFinished") {
    const stopped = p.stopped === true;
    const error = typeof p.error === "string" && p.error ? p.error : undefined;
    const ended = typeof p.ended === "number" ? p.ended : Date.now();
    const { nextTurns, index } = findOrAppendTurn(prev.turns, turnId, {
      started: ended,
    });
    const cur = nextTurns[index];
    const closeStatus = stopped ? "stopped" : "completed";
    const blocks = (cur.blocks ?? []).map((b) => {
      if (typeof b === "string" || b.background || !running(b)) return b;
      return { ...b, status: closeStatus };
    });
    nextTurns[index] = {
      ...cur,
      blocks,
      ended,
      ...(error ? { error, outcome: "failed" } : { outcome: stopped ? "stopped" : "completed" }),
    };
    return {
      ...prev,
      loading: false,
      seq: env.seq,
      live: false,
      status: error ? "failed" : stopped ? "stopped" : "completed",
      turns: nextTurns,
    };
  }

  return { ...prev, seq: env.seq };
}
