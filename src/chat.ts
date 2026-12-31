import {
  getDefaultSource,
  isDesktopProfile,
  normalizeProfileSource,
} from "./agents";
import type { ChatImage } from "./attachments";
import { en, type ApprovalOptionKind, type ApprovalTitleKey, type Strings } from "./locales/en";

export type Agent = string;
export type SessionSource = string;

export function defaultSourceForAgent(agent: Agent): SessionSource {
  return getDefaultSource(agent);
}

export function isDesktopSource(source?: SessionSource): boolean {
  return isDesktopProfile(source);
}

export function normalizeSessionSource(
  agent: Agent,
  raw?: string,
  originator?: string,
  appDataDir?: string,
): SessionSource {
  return normalizeProfileSource(agent, raw, originator, appDataDir);
}

export function resolveChatSource(
  c: Pick<Chat, "agent" | "source">,
): SessionSource {
  return c.source ?? defaultSourceForAgent(c.agent);
}

export type HistoryState = "ready" | "unloaded" | "loading";

export function shouldLoadChatHistory(
  target:
    | Pick<Chat, "nativeId" | "status" | "historyState" | "turns">
    | undefined,
  native: boolean,
): boolean {
  return Boolean(
    native &&
      target?.nativeId &&
      !target.status &&
      target.historyState === "unloaded" &&
      target.turns.length === 0,
  );
}

/**
 * 冷读历史返回后的唯一写入入口：
 * 若会话正在运行、已进入 ready 或已存在本地轮次，绝不覆盖 turns，仅补齐缺失元数据。
 */
export function applyLoadedHistory(chat: Chat, data: LoadedSession): Chat {
  if (chat.status || chat.historyState === "ready" || chat.turns.length > 0) {
    const nextHistoryState: HistoryState =
      chat.historyState === "loading" ? "ready" : chat.historyState;
    const nextModel = chat.historyModel ?? data.model;
    const nextEffort = chat.historyEffort ?? data.effort;
    const nextContext = chat.contextUsage ?? data.contextUsage;
    return {
      ...chat,
      historyState: nextHistoryState,
      historyError: "",
      ...(nextContext ? { contextUsage: nextContext } : {}),
      ...(nextModel ? { historyModel: nextModel } : {}),
      ...(nextEffort ? { historyEffort: nextEffort } : {}),
    };
  }
  const nextModel = data.model ?? chat.historyModel;
  const nextEffort = data.effort ?? chat.historyEffort;
  return {
    ...chat,
    turns: restoredTurns(data.turns),
    ...(data.contextUsage ? { contextUsage: data.contextUsage } : {}),
    ...(nextModel ? { historyModel: nextModel } : {}),
    ...(nextEffort ? { historyEffort: nextEffort } : {}),
    historyState: "ready",
    historyError: "",
  };
}

export function applyHistoryError(
  chat: Chat,
  error: string,
  busy: boolean,
): Chat {
  if (chat.status || chat.historyState === "ready" || chat.turns.length > 0) {
    return {
      ...chat,
      historyState: chat.historyState === "loading" ? "ready" : chat.historyState,
      historyError: "",
    };
  }
  return {
    ...chat,
    historyState: "unloaded",
    historyError: busy ? "" : error,
  };
}

export type Project = { id: number; path: string; isNoProject?: boolean };
export type ApprovalOption = {
  id: string;
  kind?: ApprovalOptionKind | string;
  label: string;
  scope?: "once" | "session" | string;
  tone?: "allow" | "deny" | string;
};
export type Approval = {
  id: string;
  kind?: string;
  titleKey?: ApprovalTitleKey | string;
  title: string;
  detail?: string;
  grantRoot?: string;
  cwd?: string;
  options: ApprovalOption[];
  outcome?: "allowed" | "denied" | "cancelled" | "expired" | string;
  selectedKind?: ApprovalOptionKind | string;
  selectedLabel?: string;
};
export type ApprovalResolved = {
  id: string;
  outcome: string;
  selectedKind?: ApprovalOptionKind | string;
  label: string;
};
export type ActivityFile = {
  path: string;
  line?: number;
  additions?: number;
  deletions?: number;
  diff?: string;
  truncated?: boolean;
};
export type SubAgentInfo = {
  threadId?: string;
  path?: string;
  role?: string;
  typeName?: string;
  model?: string;
  effort?: string;
  state?: string;
  lastActivity?: string;
  lastMessage?: string;
};
export type Activity = {
  id?: string;
  kind?: string;
  toolName?: string;
  processId?: string;
  background?: boolean;
  command?: string;
  append?: string;
  exit?: number;
  duration?: number;
  start?: number;
  label?: string;
  detail?: string;
  truncated?: boolean;
  status?: string;
  approval?: Approval;
  files?: ActivityFile[];
  subAgent?: SubAgentInfo;
};
export type StepStatus =
  | "pending"
  | "in_progress"
  | "completed"
  | "failed"
  | "skipped"
  | "stopped";
export type StepItem = {
  title: string;
  status: StepStatus;
  anchorId?: string;
};
export type StepPlan = {
  explanation?: string;
  steps: StepItem[];
  updatedAt?: number;
};
export type TurnNoticeCode = "approval_denied" | "missing_reply";
export type FollowUp = {
  text: string;
  images: ChatImage[];
  choice: Record<string, unknown>;
  interrupt?: boolean;
  pauseAfter?: boolean;
};

/** 判断已排队项是否仅含纯文本且无结构化技能参数，可用于引导当前轮次。 */
export function canSteerQueued(item: FollowUp): boolean {
  const hasSkills =
    Array.isArray(item.choice?.skills) && item.choice.skills.length > 0;
  return !item.images.length && !hasSkills && Boolean(item.text.trim());
}

/** 将指定已排队项置顶并标记为打断当前轮次后发送。 */
export function promoteQueuedInterrupt(chat: Chat, item: FollowUp): Chat {
  const queue = chat.queue;
  if (!queue?.includes(item) || queue.some((q) => q.interrupt)) return chat;
  const promoted: FollowUp = {
    ...item,
    interrupt: true,
    pauseAfter: !!chat.queuePaused,
  };
  return {
    ...chat,
    steerError: undefined,
    sendError: undefined,
    queue: [promoted, ...queue.filter((q) => q !== item)],
  };
}

/** 清除排队项上残留的打断与暂停标记（停止失败后恢复队列可操作态）。 */
export function clearQueuedInterrupt(queue?: FollowUp[]): FollowUp[] | undefined {
  if (!queue?.some((item) => item.interrupt || item.pauseAfter)) return queue;
  return queue.map((item) => ({ ...item, interrupt: false, pauseAfter: false }));
}

/** 从排队列表中移除指定项，队空时顺带解除暂停标记。 */
export function removeQueuedItem(chat: Chat, item: FollowUp): Chat {
  const queue = chat.queue;
  if (!queue?.includes(item)) return chat;
  const next = queue.filter((q) => q !== item);
  return {
    ...chat,
    queue: next,
    queuePaused: next.length === 0 ? false : chat.queuePaused,
  };
}

export type MemoryReference = { location: string; note: string };

export type Turn = {
  automation?: boolean;
  automationDecision?: "NOTIFY" | "DONT_NOTIFY";
  memoryReferences?: MemoryReference[];
  steerTurnId?: string;
  guidance?: string[];
  started?: number;
  ended?: number;
  outcome?: string;
  messages?: Record<string, number>;
  question: string;
  images?: ChatImage[];
  reply: string;
  notice: string;
  noticeCode?: TurnNoticeCode;
  error?: string;
  time?: string;
  blocks?: (string | Activity)[];
  plan?: StepPlan;
};
export type Chat = {
  queue?: FollowUp[];
  queuePaused?: boolean;
  steering?: boolean;
  steerError?: string;
  sendError?: string;
  id: string;
  project: Project;
  agent: Agent;
  source?: SessionSource;
  turns: Turn[];
  unread?: boolean;
  draft: string;
  attachments?: ChatImage[];
  status: string;
  nativeId?: string;
  title?: string;
  lastPromptAt?: number;
  updatedAt?: number;
  historyState: HistoryState;
  historyError?: string;
  historyModel?: string;
  historyEffort?: string;
  catalog?: import("./models").Catalog;
  contextUsage?: import("./usage").ContextUsage;
  preferredMode?: string;
  runningMode?: string;
  loading?: string;
  retryModel?: string;
  problem?: string;
};
export type SessionSummary = {
  agent: Agent;
  source?: SessionSource;
  appDataDir?: string;
  nativeId: string;
  project: number;
  cwd: string;
  isNoProject?: boolean;
  title: string;
  updatedAt: number;
  model?: string;
  effort?: string;
  originator?: string;
  snippet?: string;
};
export type LoadedSession = {
  turns: Turn[];
  model?: string;
  effort?: string;
  contextUsage?: import("./usage").ContextUsage;
};
export type Event = {
  steerTurnId?: string;
  steered?: string;
  receivedAt?: number;
  nativeId?: string;
  phase?: string;
  finished?: boolean;
  stopped?: boolean;
  delivered?: boolean;
  error?: string;
  messageId?: string;
  snapshot?: string;
  transcriptBlocks?: (string | Activity)[];
  memoryReferences?: MemoryReference[];
  delta?: string;
  notice?: string;
  activity?: Activity;
  approval?: Approval;
  approvalResolved?: ApprovalResolved;
  boundary?: boolean;
  plan?: StepPlan;
  contextUsage?: import("./usage").ContextUsage;
  contextCompacted?: boolean;
  rateLimits?: import("./usage").UsageSnapshot;
};

export function isDeliveredEvent(event: Event): boolean {
  return Boolean(
    event.nativeId ||
      event.delivered === true ||
      event.delta ||
      event.activity ||
      event.approval ||
      event.phase === "generating" ||
      event.phase === "thinking" ||
      event.phase === "replying",
  );
}

export function newChatDraft(chats: Chat[], project: Project) {
  let fallback: Chat | undefined;
  for (const c of chats) {
    if (c.turns.length || c.nativeId) continue;
    const matches = project.isNoProject
      ? Boolean(c.project.isNoProject)
      : c.project.id === project.id;
    if (!matches) continue;
    if (c.draft || c.attachments?.length || c.sendError) return c;
    fallback ??= c;
  }
  return fallback;
}

export function chatTitle(c: Chat, strings: Strings = en) {
  if (c.title) return c.title;
  const first = c.turns[0];
  if (first?.question) return first.question;
  if (first?.images?.length) return strings.chat.imageChat;
  if (c.nativeId) return strings.chat.untitled;
  return strings.chat.newChat;
}

export function chatHistory(chats: Chat[], search: string, strings: Strings = en) {
  const query = search.toLowerCase();
  return chats.filter((c) => {
    if (!c.turns.length && !c.nativeId) return false;
    return chatTitle(c, strings).toLowerCase().includes(query);
  });
}

export function mergeRemoteSessions(
  chats: Chat[],
  summaries: SessionSummary[],
  options?: { reconcileAgent?: Agent; keepId?: string },
): Chat[] {
  const reconcileAgent = options?.reconcileAgent;
  const keepId = options?.keepId;
  const incomingIds = reconcileAgent
    ? new Set(
        summaries
          .filter((s) => s.agent === reconcileAgent)
          .map((s) => s.nativeId),
      )
    : undefined;
  let pruned = false;
  const working = incomingIds
    ? chats.filter((c) => {
        if (
          c.agent === reconcileAgent &&
          c.nativeId &&
          !c.status &&
          c.id !== keepId &&
          !incomingIds.has(c.nativeId)
        ) {
          pruned = true;
          return false;
        }
        return true;
      })
    : chats;

  const byKey = new Map<string, number>();
  working.forEach((c, i) => {
    if (c.nativeId) byKey.set(`${c.agent}:${c.nativeId}`, i);
  });
  const byProject = new Map(working.map((c) => [c.project.id, c.project]));
  const added: Chat[] = [];
  let updated: Chat[] | undefined;
  const seenAdded = new Set<string>();
  for (const s of [...summaries].sort((a, b) => b.updatedAt - a.updatedAt)) {
    const key = `${s.agent}:${s.nativeId}`;
    const source = normalizeSessionSource(
      s.agent,
      s.source,
      s.originator,
      s.appDataDir,
    );
    const existingIdx = byKey.get(key);
    if (existingIdx != null) {
      const cur = (updated ?? working)[existingIdx];
      const nextUpdatedAt = Math.max(cur.updatedAt ?? 0, s.updatedAt);
      const nextTitle =
        s.title && s.updatedAt >= (cur.updatedAt ?? 0) ? s.title : cur.title;
      const nextSource = cur.source ?? source;
      const nextModel = cur.historyModel ?? s.model;
      const nextEffort = cur.historyEffort ?? s.effort;
      const nextIsNoProject = Boolean(cur.project.isNoProject || s.isNoProject);
      const projectChanged =
        nextIsNoProject !== Boolean(cur.project.isNoProject);
      if (
        nextUpdatedAt !== cur.updatedAt ||
        nextTitle !== cur.title ||
        nextSource !== cur.source ||
        nextModel !== cur.historyModel ||
        nextEffort !== cur.historyEffort ||
        projectChanged
      ) {
        updated ??= [...working];
        updated[existingIdx] = {
          ...cur,
          ...(projectChanged
            ? { project: { ...cur.project, isNoProject: nextIsNoProject } }
            : {}),
          updatedAt: nextUpdatedAt,
          title: nextTitle,
          source: nextSource,
          ...(nextModel ? { historyModel: nextModel } : {}),
          ...(nextEffort ? { historyEffort: nextEffort } : {}),
        };
      }
      continue;
    }
    if (seenAdded.has(key)) continue;
    seenAdded.add(key);
    let project = byProject.get(s.project);
    if (!project) {
      project = {
        id: s.project,
        path: s.cwd,
        ...(s.isNoProject ? { isNoProject: true } : {}),
      };
      byProject.set(s.project, project);
    } else if (s.isNoProject && !project.isNoProject) {
      project = { ...project, isNoProject: true };
      byProject.set(s.project, project);
    }
    added.push({
      id: `native:${s.agent}:${s.nativeId}`,
      project,
      agent: s.agent,
      source,
      nativeId: s.nativeId,
      title: s.title,
      updatedAt: s.updatedAt,
      ...(s.model ? { historyModel: s.model } : {}),
      ...(s.effort ? { historyEffort: s.effort } : {}),
      turns: [],
      draft: "",
      status: "",
      historyState: "unloaded",
    });
  }
  const base = updated ?? (pruned ? working : chats);
  return added.length ? [...base, ...added] : base;
}

export function running(b: Activity) {
  return (
    b.status === "in_progress" ||
    b.status === "pending" ||
    b.status === "pendingInit" ||
    b.status === "running" ||
    b.status === "dispatched"
  );
}

// load_session 只提供历史快照，没有实时订阅。保留协议原文，展示时不推断成功或仍在运行。
export function restoredTurns(turns: Turn[]): Turn[] {
  return turns.map(turn => {
    if (!turn.blocks) return turn;
    const blocks = turn.blocks.map(block => {
      if (typeof block === "string") return block;
      const state = block.subAgent?.state;
      const pendingState = state && running({ status: state });
      if (!running(block) && !pendingState) return block;
      const status = running(block)
        ? (state && !pendingState ? state : "unknown")
        : block.status ?? "unknown";
      return {
        ...block,
        status,
        ...(pendingState ? { subAgent: { ...block.subAgent, state: status } } : {}),
      };
    });
    return { ...turn, blocks };
  });
}

function mergeSubAgent(
  prev?: SubAgentInfo,
  incoming?: SubAgentInfo,
): SubAgentInfo | undefined {
  if (!incoming) return prev;
  const out: SubAgentInfo = prev ? { ...prev } : {};
  for (const [k, v] of Object.entries(incoming)) {
    if (v != null && v !== "") {
      Object.assign(out, { [k]: v });
    }
  }
  return out;
}

function mergeActivityFiles(
  prev?: ActivityFile[],
  incoming?: ActivityFile[],
): ActivityFile[] | undefined {
  if (!incoming?.length) return prev;
  const out: ActivityFile[] = prev ? prev.map((f) => ({ ...f })) : [];
  for (const item of incoming) {
    if (!item.path) continue;
    const existing = out.find((f) => f.path === item.path);
    if (!existing) {
      out.push({ ...item });
      continue;
    }
    if (item.line != null && existing.line == null) existing.line = item.line;
    if (item.additions != null) existing.additions = item.additions;
    if (item.deletions != null) existing.deletions = item.deletions;
    if (item.diff) existing.diff = item.diff;
    if (item.truncated) existing.truncated = true;
  }
  return out;
}

export function mergeMemoryReferences(
  prev?: MemoryReference[],
  incoming?: MemoryReference[],
): MemoryReference[] | undefined {
  if (!incoming?.length) return prev;
  const out: MemoryReference[] = prev ? [...prev] : [];
  for (const ref of incoming) {
    if (
      !out.some(
        (existing) =>
          existing.location === ref.location && existing.note === ref.note,
      )
    ) {
      out.push(ref);
    }
  }
  return out;
}

export function receive(
  chats: Chat[],
  id: string,
  index: number,
  event: Event,
  now = event.receivedAt ?? Date.now(),
  background = false,
): Chat[] {
  const chat = chats.find((c) => c.id === id);
  if (!chat?.status || index !== chat.turns.length - 1) return chats;
  if (event.nativeId) {
    if (chat.nativeId) return chats;
    return chats.map((c) =>
      c === chat ? { ...c, nativeId: event.nativeId } : c,
    );
  }
  if (event.contextUsage || event.contextCompacted) {
    const prev = chat.contextUsage;
    const compacted = Boolean(event.contextCompacted || prev?.compacted);
    const incoming = event.contextUsage;
    const isZeroPlaceholder =
      incoming &&
      incoming.usedTokens === 0 &&
      !incoming.breakdown &&
      (prev?.usedTokens ?? 0) > 0;
    const nextUsage =
      incoming && !isZeroPlaceholder
        ? { ...incoming, ...(compacted ? { compacted: true } : {}) }
        : prev
          ? { ...prev, ...(compacted ? { compacted: true } : {}) }
          : { usedTokens: 0, compacted: true, updatedAt: now };
    return chats.map((c) =>
      c === chat ? { ...c, contextUsage: nextUsage } : c,
    );
  }
  if (event.rateLimits) {
    return chats;
  }
  const t = chat.turns[index],
    blocks = [...(t.blocks ?? [])];
  let { messages, reply, notice, noticeCode, error, outcome, plan } = t;
  let phase = event.phase;
  if (phase === "generating") {
    if (
      chat.status !== "connecting" &&
      chat.status !== "thinking" &&
      chat.status !== "retrying"
    ) {
      phase = undefined;
    }
  }
  if (event.finished && event.delivered === false && !reply && !blocks.length) {
    const prevTurns = chat.turns.slice(0, index);
    const nextDraft = !t.question
      ? chat.draft
      : !chat.draft
        ? t.question
        : `${t.question}\n${chat.draft}`;
    const nextAttachments = !t.images?.length
      ? chat.attachments
      : !chat.attachments?.length
        ? t.images
        : [
            ...t.images,
            ...chat.attachments.filter(
              (img) => !t.images!.some((prev) => prev.id === img.id),
            ),
          ];
    const interrupt = chat.queue?.[0]?.interrupt;
    return chats.map((c) =>
      c === chat
        ? {
            ...c,
            status: "",
            draft: nextDraft,
            ...(nextAttachments ? { attachments: nextAttachments } : {}),
            sendError: event.error || undefined,
            lastPromptAt: prevTurns.at(-1)?.started,
            queuePaused:
              !!chat.queue?.length &&
              (!!chat.queuePaused || !!event.error || !!event.stopped || chat.status === "stopping"),
            ...(interrupt && {
              queue: chat.queue?.map((item) => ({
                ...item,
                interrupt: false,
                pauseAfter: false,
              })),
            }),
            unread: prevTurns.length > 0 || Boolean(chat.nativeId) ? background : false,
            turns: prevTurns,
          }
        : c,
    );
  }
  if (event.finished) {
    outcome = event.stopped ? "stopped" : event.error ? "failed" : "completed";
    if (event.error && outcome === "failed") {
      error = event.error;
    }
    for (const [i, b] of blocks.entries())
      if (typeof b !== "string" && running(b)) {
        if (b.kind === "approval" && b.approval) {
          blocks[i] = {
            ...b,
            status: outcome === "stopped" ? "cancelled" : "expired",
            approval: {
              ...b.approval,
              outcome: outcome === "stopped" ? "cancelled" : "expired",
              selectedKind: undefined,
            },
          };
        } else if (b.kind === "subAgent" && b.status === "dispatched") {
          const finalStatus =
            outcome === "completed"
              ? "completed"
              : outcome === "stopped"
                ? "stopped"
                : "unknown";
          blocks[i] = {
            ...b,
            status: finalStatus,
            ...(b.start != null && b.duration == null
              ? { duration: Math.max(0, now - b.start) }
              : {}),
            subAgent: b.subAgent
              ? { ...b.subAgent, state: finalStatus }
              : undefined,
          };
        } else {
          const finalStatus = outcome === "stopped" ? "stopped" : "unknown";
          blocks[i] = {
            ...b,
            status: finalStatus,
            ...(b.start != null && b.duration == null
              ? { duration: Math.max(0, now - b.start) }
              : {}),
            ...(b.subAgent
              ? { subAgent: { ...b.subAgent, state: finalStatus } }
              : {}),
          };
        }
      }
    if (plan?.steps.some((st) => st.status === "in_progress")) {
      const nextStepStatus: StepStatus =
        outcome === "stopped"
          ? "stopped"
          : outcome === "failed"
            ? "failed"
            : "completed";
      plan = {
        ...plan,
        steps: plan.steps.map((st) =>
          st.status === "in_progress" ? { ...st, status: nextStepStatus } : st,
        ),
        updatedAt: now,
      };
    }
  } else if (event.transcriptBlocks) {
    const approvals = blocks.filter((b) => typeof b !== "string" && b.approval);
    blocks.splice(0, blocks.length, ...event.transcriptBlocks, ...approvals);
    messages = {};
    reply = blocks.filter((b) => typeof b === "string").join("\n\n");
  } else if (event.plan) {
    if (event.plan.steps.length) {
      const prevAnchors = new Map<string, string>();
      for (const prev of plan?.steps ?? []) {
        if (prev.anchorId) prevAnchors.set(prev.title, prev.anchorId);
      }
      plan = {
        ...(event.plan.explanation
          ? { explanation: event.plan.explanation }
          : {}),
        steps: event.plan.steps.map((st) => {
          const anchorId = st.anchorId ?? prevAnchors.get(st.title);
          return {
            title: st.title,
            status: st.status,
            ...(anchorId ? { anchorId } : {}),
          };
        }),
        updatedAt: now,
      };
    } else {
      plan = undefined;
    }
  } else if (event.approval) {
    const a = event.approval;
    blocks.push({
      id: `approval:${a.id}`,
      kind: "approval",
      label: a.title,
      detail: a.detail,
      status: "pending",
      approval: a,
    });
    phase = "waiting_approval";
  } else if (event.approvalResolved) {
    const r = event.approvalResolved;
    const key = `approval:${r.id}`;
    const i = blocks.findIndex((b) => typeof b !== "string" && b.id === key);
    if (i >= 0) {
      const prev = blocks[i] as Activity;
      blocks[i] = {
        ...prev,
        status: r.outcome,
        approval: prev.approval
          ? {
              ...prev.approval,
              outcome: r.outcome,
              ...(r.selectedKind ? { selectedKind: r.selectedKind } : {}),
              selectedLabel: r.label,
            }
          : undefined,
      };
    }
    if (!notice && !noticeCode && r.outcome === "denied") {
      noticeCode = "approval_denied";
    }
    phase = blocks.some(
      (b) => typeof b !== "string" && b.kind === "approval" && running(b),
    )
      ? "waiting_approval"
      : "generating";
  } else if (event.activity) {
    const item = event.activity;
    const i = item.id
      ? blocks.findIndex((b) => typeof b !== "string" && b.id === item.id)
      : -1;
    const prev = i < 0 ? {} : (blocks[i] as Activity);
    const next: Activity = { ...prev };
    for (const [k, v] of Object.entries(item))
      if (v != null && v !== "" && k !== "append" && k !== "files" && k !== "subAgent")
        Object.assign(next, { [k]: v });
    const mergedFiles = mergeActivityFiles(prev.files, item.files);
    if (mergedFiles) next.files = mergedFiles;
    const mergedSubAgent = mergeSubAgent(prev.subAgent, item.subAgent);
    if (mergedSubAgent) next.subAgent = mergedSubAgent;
    const detail = item.append
      ? (prev.detail ?? "") + item.append
      : next.detail;
    if (detail) {
      if (detail.length > 65536) {
        next.detail = detail.slice(-64000);
        next.truncated = true;
      } else {
        next.detail = detail;
      }
    }
    if (running(next)) next.start ??= now;
    else if (prev.start != null && next.duration == null)
      next.duration = now - prev.start;
    blocks[i < 0 ? blocks.length : i] = next;
    if (
      next.id &&
      next.kind !== "reasoning" &&
      next.kind !== "approval" &&
      plan?.steps.some((st) => st.status === "in_progress" && !st.anchorId)
    ) {
      let bound = false;
      plan = {
        ...plan,
        steps: plan.steps.map((st) => {
          if (!bound && st.status === "in_progress" && !st.anchorId) {
            bound = true;
            return { ...st, anchorId: next.id };
          }
          return st;
        }),
      };
    }
    phase = next.kind === "reasoning" && running(next) ? "thinking" : "generating";
  } else if (event.boundary) {
    if (typeof blocks.at(-1) === "string" && blocks.at(-1)) blocks.push("");
    phase = "generating";
  } else if (event.delta || event.snapshot != null) {
    const key = event.messageId && "m:" + event.messageId;
    let i = key ? messages?.[key] : undefined;
    if (i == null) {
      const last = blocks.at(-1);
      i =
        typeof last === "string" && (!key || !last)
          ? blocks.length - 1
          : blocks.length;
      if (key) messages = { ...messages, [key]: i };
    }
    const before = (blocks[i] as string) ?? "";
    const value = event.snapshot ?? before + event.delta!;
    blocks[i] = value;
    if (i === blocks.length - 1 && value.startsWith(before))
      reply += (!before && reply ? "\n\n" : "") + value.slice(before.length);
    else reply = blocks.filter((b) => typeof b === "string" && b).join("\n\n");
    phase = "replying";
  }
  if (event.notice && event.phase !== "retrying")
    notice = event.notice;
  if (
    (phase === "generating" || phase === "thinking") &&
    blocks.some(
      (b) => typeof b !== "string" && b.kind === "approval" && running(b),
    )
  )
    phase = "waiting_approval";
  else if (
    (phase === "generating" || phase === "thinking") &&
    blocks.some(
      (b) =>
        typeof b !== "string" &&
        b.kind !== "approval" &&
        b.kind !== "reasoning" &&
        running(b),
    )
  )
    phase = "running";
  else if (
    phase === "generating" &&
    blocks.some(
      (b) => typeof b !== "string" && b.kind === "reasoning" && running(b),
    )
  )
    phase = "thinking";
  const status = event.finished
    ? ""
    : chat.status === "stopping"
      ? chat.status
      : (phase ?? chat.status);
  const interrupt = chat.queue?.[0]?.interrupt;
  const interrupted = interrupt && chat.status === "stopping" && !event.error;
  const memoryReferences = mergeMemoryReferences(
    t.memoryReferences,
    event.memoryReferences,
  );
  const updated: Turn = {
    ...t,
    ...(memoryReferences && { memoryReferences }),
    ...(event.steerTurnId && { steerTurnId: event.steerTurnId }),
    ...(event.steered && { guidance: [...(t.guidance ?? []), event.steered] }),
    blocks,
    messages,
    reply,
    notice,
    ...(noticeCode ? { noticeCode } : {}),
    ...(error ? { error } : {}),
    ...(plan ? { plan } : t.plan ? { plan: undefined } : {}),
    outcome,
    ended: event.finished ? now : undefined,
  };
  return chats.map((c) =>
    c === chat
      ? {
          ...c,
          status,
          ...(event.finished && {
            updatedAt: Math.max(c.updatedAt ?? 0, now),
            queuePaused: !!chat.queue?.length && !interrupted &&
              (!!chat.queuePaused || !!event.error || !!event.stopped || chat.status === "stopping"),
            ...(interrupt && !interrupted && {
              queue: chat.queue?.map(item => ({ ...item, interrupt: false, pauseAfter: false })),
            }),
          }),
          unread: event.finished ? background : c.unread,
          turns: [...c.turns.slice(0, index), updated],
        }
      : c,
  );
}

export function taskNotice(batch: Event[]) {
  const end = batch.find(e => e.finished);
  if (end?.stopped) return null;
  if (end) return end.error ? "failed" : "completed";
  const pending = new Set<string>();
  for (const event of batch) {
    if (event.approval) pending.add(event.approval.id);
    if (event.approvalResolved) pending.delete(event.approvalResolved.id);
  }
  return pending.size ? "approval" : null;
}

export function isChatReading(state: {
  foreground: boolean;
  settingsOpen: boolean;
  settingsSuspended: boolean;
  onboardingOpen: boolean;
  searchOpen: boolean;
  showOverview: boolean;
  previewOpen: boolean;
  dockCovering: boolean;
}): boolean {
  return (
    state.foreground &&
    !(state.settingsOpen && !state.settingsSuspended) &&
    !state.onboardingOpen &&
    !state.searchOpen &&
    !state.showOverview &&
    !state.previewOpen &&
    !state.dockCovering
  );
}

export function eventQueue(
  consume: (batch: Event[]) => void,
  immediate: () => boolean,
) {
  const pending: Event[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  // 终态抵达后最多再分九帧。异常和后台完成直接清空缓冲。
  let remaining = Infinity;
  function flush() {
    timer = undefined;
    const batch: Event[] = [];
    while (pending.length) {
      const e = pending[0];
      if (e.delta && !immediate() && remaining > 1) {
        let n = Math.max(6, Math.ceil(e.delta.length / Math.min(9, remaining)));
        if (/[\uD800-\uDBFF]/.test(e.delta[n - 1] ?? "")) n++;
        if (n < e.delta.length) {
          batch.push({ ...e, delta: e.delta.slice(0, n) });
          e.delta = e.delta.slice(n);
          break;
        }
      }
      batch.push(pending.shift()!);
    }
    remaining--;
    if (batch.length) consume(batch);
    if (pending.length) timer = setTimeout(flush, 32);
  }
  return (e: Event) => {
    const last = pending.at(-1);
    if (e.delta && last?.delta && e.messageId === last.messageId)
      last.delta += e.delta;
    else if (e.phase && last?.phase === e.phase && !e.notice) return;
    else if (
      e.activity?.append &&
      last?.activity?.append &&
      last.activity.id === e.activity.id
    )
      last.activity = {
        ...last.activity,
        append: last.activity.append + e.activity.append,
      };
    else pending.push({ ...e, receivedAt: Date.now() });
    const abort = Boolean(e.error || e.stopped);
    if (e.finished) remaining = abort ? 1 : 9;
    if ((e.finished && immediate()) || abort) {
      clearTimeout(timer);
      flush();
    } else timer ??= setTimeout(flush, 24);
  };
}
