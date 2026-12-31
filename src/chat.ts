import {
  getDefaultSource,
  isDesktopProfile,
  normalizeProfileSource,
} from "./agents";
import type { ChatImage } from "./attachments";
import { en, type ApprovalOptionKind, type ApprovalTitleKey, type Strings } from "./locales/en";
import {
  deriveManagedChatStatus,
  hasManagedWork,
  latestControl,
  sameBinding,
  type RuntimeBinding,
  type RuntimeDelivery,
  type RuntimeEventEnvelope,
  type RuntimeRecoverySnapshot,
  type RuntimeSnapshot,
} from "./runtimeControl";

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
    | Pick<Chat, "nativeId" | "status" | "historyState" | "turns" | "runtimeBinding">
    | undefined,
  native: boolean,
): boolean {
  return Boolean(
    native &&
      target?.nativeId &&
      !target.status &&
      !target.runtimeBinding &&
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
  requestId?: string;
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
  turnId?: string;
  requestId?: string;
  autoTurn?: boolean;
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
  runtimeBinding?: RuntimeBinding;
  runtimeControl?: RuntimeSnapshot;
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
        const hasLiveManaged = Boolean(
          c.runtimeControl && hasManagedWork(c.runtimeControl.control),
        );
        if (
          c.agent === reconcileAgent &&
          c.nativeId &&
          !c.status &&
          !hasLiveManaged &&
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
      const nextProjectPath = cur.project.path || s.cwd || "";
      const projectChanged =
        nextIsNoProject !== Boolean(cur.project.isNoProject) ||
        nextProjectPath !== cur.project.path;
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
            ? {
                project: {
                  ...cur.project,
                  path: nextProjectPath,
                  ...(nextIsNoProject ? { isNoProject: true } : {}),
                },
              }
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

/** 受管会话按稳定 requestId 确认队列出队；受理未知时暂停队列，绝不自动重发。 */
export function confirmQueuedRequest(
  chat: Chat,
  requestId: string,
  delivery: RuntimeDelivery,
): Chat {
  const queue = chat.queue;
  if (!queue?.length) return chat;
  const idx = queue.findIndex((item) => item.requestId === requestId);
  if (idx < 0) return chat;
  if (delivery === "accepted") {
    const next = [...queue.slice(0, idx), ...queue.slice(idx + 1)];
    return {
      ...chat,
      queue: next,
      queuePaused: next.length === 0 ? false : chat.queuePaused,
    };
  }
  if (delivery === "rejected" || delivery === "unknown") {
    return {
      ...chat,
      queuePaused: true,
    };
  }
  return chat;
}

export function matchesManagedSession(
  chat: Pick<Chat, "id" | "runtimeBinding">,
  sessionId: string,
): boolean {
  return chat.id === sessionId || chat.runtimeBinding?.sessionId === sessionId;
}

/** 仅明确终态视为已结算；`"unknown"` 允许对账恢复。 */
function isTerminalTaskStatus(status?: string): boolean {
  return (
    status === "completed" ||
    status === "failed" ||
    status === "stopped" ||
    status === "cancelled" ||
    status === "canceled" ||
    status === "error"
  );
}

function mergeManagedActivityBlock(
  blocks: (string | Activity)[],
  incoming: Activity,
  now: number,
  protectSettledBackground: boolean,
): (string | Activity)[] {
  const nextBlocks = [...blocks];
  const i = incoming.id
    ? nextBlocks.findIndex((b) => typeof b !== "string" && b.id === incoming.id)
    : -1;
  if (i >= 0) {
    const prev = nextBlocks[i] as Activity;
    if (protectSettledBackground && prev.background && isTerminalTaskStatus(prev.status)) {
      return nextBlocks;
    }
    const merged: Activity = { ...prev };
    for (const [k, v] of Object.entries(incoming)) {
      if (v != null && v !== "" && k !== "append" && k !== "files" && k !== "subAgent") {
        Object.assign(merged, { [k]: v });
      }
    }
    const mergedFiles = mergeActivityFiles(prev.files, incoming.files);
    if (mergedFiles) merged.files = mergedFiles;
    const mergedSubAgent = mergeSubAgent(prev.subAgent, incoming.subAgent);
    if (mergedSubAgent) merged.subAgent = mergedSubAgent;
    const detail = incoming.append
      ? (prev.detail ?? "") + incoming.append
      : merged.detail;
    if (detail) {
      if (detail.length > 65536) {
        merged.detail = detail.slice(-64000);
        merged.truncated = true;
      } else {
        merged.detail = detail;
      }
    }
    if (running(merged)) merged.start ??= now;
    else if (prev.start != null && merged.duration == null) {
      merged.duration = Math.max(0, now - prev.start);
    }
    nextBlocks[i] = merged;
    return nextBlocks;
  }
  const created: Activity = { ...incoming };
  if (created.append) {
    created.detail = created.append;
    delete created.append;
  }
  if (running(created)) created.start ??= now;
  nextBlocks.push(created);
  return nextBlocks;
}

function applyDisconnectToTurns(turns: Turn[]): Turn[] {
  return turns.map((turn) => {
    if (!turn.blocks?.length) return turn;
    let changed = false;
    const nextBlocks = turn.blocks.map((block) => {
      if (typeof block === "string" || !running(block)) return block;
      changed = true;
      if (block.kind === "approval" && block.approval) {
        return {
          ...block,
          status: "expired",
          approval: {
            ...block.approval,
            outcome: "expired",
          },
        };
      }
      return {
        ...block,
        status: "unknown",
        ...(block.subAgent
          ? { subAgent: { ...block.subAgent, state: "unknown" } }
          : {}),
      };
    });
    return changed ? { ...turn, blocks: nextBlocks } : turn;
  });
}

function managedTurnFromSnapshot(
  snap: RuntimeRecoverySnapshot["turns"][number],
): Turn {
  return {
    turnId: snap.turnId,
    ...(snap.requestId ? { requestId: snap.requestId } : {}),
    ...(snap.autoTurn ? { autoTurn: true } : {}),
    ...(snap.steerTurnId ? { steerTurnId: snap.steerTurnId } : {}),
    ...(snap.guidance?.length ? { guidance: [...snap.guidance] } : {}),
    question: snap.question,
    reply: snap.reply,
    notice: snap.notice,
    ...(snap.noticeCode ? { noticeCode: snap.noticeCode } : {}),
    ...(snap.error ? { error: snap.error } : {}),
    ...(snap.outcome ? { outcome: snap.outcome } : {}),
    ...(snap.started != null ? { started: snap.started } : {}),
    ...(snap.ended != null ? { ended: snap.ended } : {}),
    ...(snap.plan ? { plan: snap.plan } : {}),
    ...(snap.memoryReferences?.length
      ? { memoryReferences: snap.memoryReferences }
      : {}),
    ...(snap.messages && Object.keys(snap.messages).length
      ? { messages: { ...snap.messages } }
      : {}),
    blocks: snap.blocks,
  };
}

/**
 * WebView 重载或序号缺口重同步时，应用后端权威恢复快照（T02）：
 * 完整恢复绑定、控制状态、后台运行中任务与待审批卡片，不把活任务降级为 unknown。
 */
export function applyManagedSnapshot(
  chats: Chat[],
  snapshot: RuntimeRecoverySnapshot,
  projects?: Map<number, Project>,
  now = Date.now(),
): Chat[] {
  const { binding } = snapshot;
  const idx = chats.findIndex(
    (c) =>
      matchesManagedSession(c, binding.sessionId) ||
      (snapshot.nativeId &&
        c.agent === snapshot.agent &&
        c.nativeId === snapshot.nativeId),
  );
  const existing = idx >= 0 ? chats[idx] : undefined;
  const nextControl =
    latestControl(
      binding,
      sameBinding(existing?.runtimeBinding, binding)
        ? existing?.runtimeControl
        : undefined,
      snapshot.control,
    ) ?? snapshot.control;

  const snapTurns = snapshot.turns.map(managedTurnFromSnapshot);
  let mergedTurns = snapTurns;
  if (existing?.turns.length && snapTurns.length) {
    const byId = new Map(snapTurns.map((t) => [t.turnId, t]));
    const byRequestId = new Map<string, Turn>();
    for (const t of snapTurns) {
      if (t.requestId) byRequestId.set(t.requestId, t);
    }
    const consumedTurnIds = new Set<string>();
    const kept = existing.turns.map((t) => {
      if (t.turnId && byId.has(t.turnId)) {
        consumedTurnIds.add(t.turnId);
        return byId.get(t.turnId)!;
      }
      if (!t.turnId && t.requestId && byRequestId.has(t.requestId)) {
        const matched = byRequestId.get(t.requestId)!;
        if (matched.turnId) consumedTurnIds.add(matched.turnId);
        return {
          ...matched,
          ...(t.images?.length ? { images: t.images } : {}),
          ...(t.time ? { time: t.time } : {}),
        };
      }
      return t;
    });
    for (const t of snapTurns) {
      if (!t.turnId || !consumedTurnIds.has(t.turnId)) {
        kept.push(t);
      }
    }
    mergedTurns = kept;
  } else if (existing?.turns.length && !snapTurns.length) {
    mergedTurns = existing.turns;
  }

  const derivedStatus = deriveManagedChatStatus(
    nextControl.control,
    existing?.status ?? "",
  );

  if (existing) {
    const backfilledProject =
      !existing.project.path && snapshot.cwd
        ? {
            ...existing.project,
            path: snapshot.cwd,
            ...(snapshot.isNoProject ? { isNoProject: true } : {}),
          }
        : existing.project;
    let nextChat: Chat = {
      ...existing,
      project: backfilledProject,
      runtimeBinding: binding,
      runtimeControl: nextControl,
      status: derivedStatus,
      historyState: "ready",
      historyError: "",
      ...(snapshot.nativeId ? { nativeId: snapshot.nativeId } : {}),
      ...(snapshot.source ? { source: snapshot.source } : {}),
      ...(snapshot.contextUsage ? { contextUsage: snapshot.contextUsage } : {}),
      turns: nextControl.control.disconnected
        ? applyDisconnectToTurns(mergedTurns)
        : mergedTurns,
    };
    for (const [reqId, delivery] of Object.entries(nextControl.control.requests)) {
      nextChat = confirmQueuedRequest(nextChat, reqId, delivery);
    }
    return chats.map((c, i) => (i === idx ? nextChat : c));
  }

  const project = projects?.get(snapshot.project) ?? {
    id: snapshot.project,
    path: snapshot.cwd ?? "",
    ...(snapshot.isNoProject ? { isNoProject: true } : {}),
  };
  const created: Chat = {
    id: binding.sessionId,
    project,
    agent: snapshot.agent,
    source: snapshot.source ?? defaultSourceForAgent(snapshot.agent),
    ...(snapshot.nativeId ? { nativeId: snapshot.nativeId } : {}),
    turns: nextControl.control.disconnected
      ? applyDisconnectToTurns(snapTurns)
      : snapTurns,
    draft: "",
    status: derivedStatus,
    historyState: "ready",
    updatedAt: now,
    ...(snapshot.contextUsage ? { contextUsage: snapshot.contextUsage } : {}),
    runtimeBinding: binding,
    runtimeControl: nextControl,
  };
  return [created, ...chats];
}

/**
 * M2b 受管会话事件归约器：
 * - 严格按 `(sessionId, generation)` 隔离，拒绝跨代/跨会话事件；
 * - 严格按 `turnId` 路由正文、活动、后台任务更新与审批，绝不猜测归属末轮；
 * - 主轮 `turnFinished` 保留 `background: true` 任务与任务级审批，迟到旧轮终态不结束新轮；
 * - 原生自动轮直接创建 `autoTurn: true` 且无伪造用户问题的轮次。
 */
export function receiveManagedEvent(
  chats: Chat[],
  envelope: RuntimeEventEnvelope,
  now = Date.now(),
  background = false,
): Chat[] {
  const { binding } = envelope;
  const idx = chats.findIndex((c) => matchesManagedSession(c, binding.sessionId));
  if (idx < 0) return chats;
  const chat = chats[idx];
  if (chat.runtimeBinding && !sameBinding(chat.runtimeBinding, binding)) {
    return chats;
  }

  const nextControl = envelope.control
    ? latestControl(binding, chat.runtimeControl, envelope.control) ?? chat.runtimeControl
    : chat.runtimeControl;

  let turns = [...chat.turns];
  let status = chat.status;
  let unread = chat.unread;
  let updatedAt = chat.updatedAt;
  let nativeId = chat.nativeId;
  let contextUsage = chat.contextUsage;
  let queuePaused = chat.queuePaused;
  let queue = chat.queue;
  const payload = envelope.payload ?? {};

  const findTurnIndex = (turnId?: string) =>
    turnId ? turns.findIndex((t) => t.turnId === turnId) : -1;

  switch (envelope.kind) {
    case "control": {
      if (typeof payload.nativeId === "string" && payload.nativeId) {
        nativeId = payload.nativeId;
      }
      if (nextControl?.control.disconnected) {
        turns = applyDisconnectToTurns(turns);
        if (queue?.length) queuePaused = true;
      }
      break;
    }
    case "turnStarted": {
      const turnId = envelope.turnId;
      if (!turnId) break;
      const steerTurnId =
        typeof payload.steerTurnId === "string" && payload.steerTurnId
          ? payload.steerTurnId
          : undefined;
      const existingTurnIdx = findTurnIndex(turnId);
      if (existingTurnIdx < 0) {
        const placeholderIdx = envelope.requestId
          ? turns.findIndex((t) => !t.turnId && t.requestId === envelope.requestId)
          : -1;
        const autoTurn = Boolean(payload.auto);
        const question = autoTurn
          ? ""
          : typeof payload.question === "string"
            ? payload.question
            : "";
        const started =
          typeof payload.started === "number" ? payload.started : now;
        if (placeholderIdx >= 0) {
          turns[placeholderIdx] = {
            ...turns[placeholderIdx],
            turnId,
            ...(steerTurnId ? { steerTurnId } : {}),
          };
        } else {
          turns.push({
            turnId,
            ...(envelope.requestId ? { requestId: envelope.requestId } : {}),
            ...(autoTurn ? { autoTurn: true } : {}),
            ...(steerTurnId ? { steerTurnId } : {}),
            question,
            reply: "",
            notice: "",
            started,
            time: new Date(started).toTimeString().slice(0, 5),
            blocks: [],
          });
        }
      } else if (steerTurnId && !turns[existingTurnIdx].steerTurnId) {
        turns[existingTurnIdx] = {
          ...turns[existingTurnIdx],
          steerTurnId,
        };
      }
      if (status !== "stopping") {
        status = "generating";
      }
      break;
    }
    case "turnSteered": {
      const tIdx = findTurnIndex(envelope.turnId);
      const steered =
        typeof payload.steered === "string" && payload.steered
          ? payload.steered
          : undefined;
      if (tIdx < 0 || !steered) break;
      const t = turns[tIdx];
      turns[tIdx] = {
        ...t,
        guidance: [...(t.guidance ?? []), steered],
      };
      break;
    }
    case "turnDelta": {
      const tIdx = findTurnIndex(envelope.turnId);
      if (tIdx < 0) break;
      const t = turns[tIdx];
      const blocks = [...(t.blocks ?? [])];
      if (payload.boundary === true) {
        if (typeof blocks.at(-1) === "string" && blocks.at(-1)) {
          blocks.push("");
        }
        turns[tIdx] = { ...t, blocks };
        if (
          status !== "stopping" &&
          (!nextControl || nextControl.control.foreground === envelope.turnId)
        ) {
          const hasPendingApproval = blocks.some(
            (b) => typeof b !== "string" && b.kind === "approval" && running(b),
          );
          status = hasPendingApproval ? "waiting_approval" : "generating";
        }
        break;
      }
      const incomingRefs = Array.isArray(payload.memoryReferences)
        ? (payload.memoryReferences as MemoryReference[])
        : undefined;
      const memoryReferences = mergeMemoryReferences(
        t.memoryReferences,
        incomingRefs,
      );
      let messages = t.messages;
      const messageId =
        typeof payload.messageId === "string" && payload.messageId
          ? payload.messageId
          : undefined;
      const delta = typeof payload.delta === "string" ? payload.delta : undefined;
      const snapshot =
        typeof payload.snapshot === "string" ? payload.snapshot : undefined;
      if (delta == null && snapshot == null) {
        if (memoryReferences !== t.memoryReferences) {
          turns[tIdx] = { ...t, memoryReferences };
        }
        break;
      }
      const key = messageId ? `m:${messageId}` : undefined;
      let bi = key ? messages?.[key] : undefined;
      if (bi == null) {
        const last = blocks.at(-1);
        bi =
          typeof last === "string" && (!key || !last)
            ? blocks.length - 1
            : blocks.length;
        if (key) messages = { ...messages, [key]: bi };
      }
      const before = (blocks[bi] as string) ?? "";
      const value = snapshot ?? before + (delta ?? "");
      blocks[bi] = value;
      const reply = blocks
        .filter((b): b is string => typeof b === "string" && Boolean(b))
        .join("\n\n");
      turns[tIdx] = {
        ...t,
        blocks,
        messages,
        reply,
        ...(memoryReferences ? { memoryReferences } : {}),
      };
      if (
        status !== "stopping" &&
        (!nextControl || nextControl.control.foreground === envelope.turnId)
      ) {
        const hasPendingApproval = blocks.some(
          (b) => typeof b !== "string" && b.kind === "approval" && running(b),
        );
        status = hasPendingApproval ? "waiting_approval" : "replying";
      }
      break;
    }
    case "turnActivity":
    case "taskUpdated": {
      const tIdx = findTurnIndex(envelope.turnId);
      if (tIdx < 0) break;
      const t = turns[tIdx];
      let blocks = t.blocks ?? [];
      let plan = t.plan;
      let notice = t.notice;
      const incomingPlan = payload.plan as StepPlan | undefined;
      if (incomingPlan && Array.isArray(incomingPlan.steps)) {
        if (incomingPlan.steps.length) {
          const prevAnchors = new Map<string, string>();
          for (const prev of plan?.steps ?? []) {
            if (prev.anchorId) prevAnchors.set(prev.title, prev.anchorId);
          }
          plan = {
            ...(incomingPlan.explanation
              ? { explanation: incomingPlan.explanation }
              : {}),
            steps: incomingPlan.steps.map((st) => {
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
      }
      const phase =
        typeof payload.phase === "string" && payload.phase
          ? payload.phase
          : undefined;
      if (
        typeof payload.notice === "string" &&
        payload.notice &&
        phase !== "retrying"
      ) {
        notice = payload.notice;
      }
      const activity = payload.activity as Activity | undefined;
      if (activity && typeof activity === "object") {
        blocks = mergeManagedActivityBlock(
          blocks,
          activity,
          now,
          envelope.kind === "taskUpdated",
        );
        if (
          activity.id &&
          activity.kind !== "reasoning" &&
          activity.kind !== "approval" &&
          plan?.steps.some((st) => st.status === "in_progress" && !st.anchorId)
        ) {
          let bound = false;
          plan = {
            ...plan,
            steps: plan.steps.map((st) => {
              if (!bound && st.status === "in_progress" && !st.anchorId) {
                bound = true;
                return { ...st, anchorId: activity.id };
              }
              return st;
            }),
          };
        }
      }
      turns[tIdx] = {
        ...t,
        blocks,
        notice,
        ...(plan ? { plan } : t.plan ? { plan: undefined } : {}),
      };
      if (
        envelope.kind === "turnActivity" &&
        status !== "stopping" &&
        (!nextControl || nextControl.control.foreground === envelope.turnId)
      ) {
        const hasPendingApproval = blocks.some(
          (b) => typeof b !== "string" && b.kind === "approval" && running(b),
        );
        if (hasPendingApproval) {
          status = "waiting_approval";
        } else if (activity && typeof activity === "object") {
          if (activity.kind === "reasoning") {
            if (running(activity)) {
              status = "thinking";
            } else if (
              blocks.some(
                (b) =>
                  typeof b !== "string" &&
                  b.kind !== "approval" &&
                  b.kind !== "reasoning" &&
                  running(b),
              )
            ) {
              status = "running";
            } else {
              status = "generating";
            }
          } else {
            const hasRunningTool = blocks.some(
              (b) =>
                typeof b !== "string" &&
                b.kind !== "approval" &&
                b.kind !== "reasoning" &&
                running(b),
            );
            status = running(activity) || hasRunningTool ? "running" : "generating";
          }
        } else if (phase) {
          status = phase;
        }
      }
      break;
    }
    case "turnBlocksSnapshot": {
      const tIdx = findTurnIndex(envelope.turnId);
      const incoming = payload.transcriptBlocks as (string | Activity)[] | undefined;
      if (tIdx < 0 || !Array.isArray(incoming)) break;
      const t = turns[tIdx];
      const existingBlocks = t.blocks ?? [];
      const approvals = existingBlocks.filter(
        (b) => typeof b !== "string" && b.approval,
      );
      const settledBg = new Map<string, Activity>();
      for (const b of existingBlocks) {
        if (typeof b !== "string" && b.background && b.id && isTerminalTaskStatus(b.status)) {
          settledBg.set(b.id, b);
        }
      }
      const merged = incoming.map((b) =>
        typeof b !== "string" && b.id && settledBg.has(b.id)
          ? settledBg.get(b.id)!
          : b,
      );
      const blocks = [...merged, ...approvals];
      const reply = blocks
        .filter((b): b is string => typeof b === "string" && Boolean(b))
        .join("\n\n");
      turns[tIdx] = { ...t, blocks, messages: {}, reply };
      break;
    }
    case "turnFinished": {
      const tIdx = findTurnIndex(envelope.turnId);
      if (tIdx < 0) break;
      const t = turns[tIdx];
      if (t.outcome) break;
      const stopped = Boolean(payload.stopped);
      const err =
        typeof payload.error === "string" && payload.error
          ? payload.error
          : undefined;
      const outcome = stopped ? "stopped" : err ? "failed" : "completed";
      const ended = typeof payload.ended === "number" ? payload.ended : now;
      const blocks = (t.blocks ?? []).map((b) => {
        if (typeof b === "string" || !running(b)) return b;
        // 后台任务不随主轮结束收口，继续跨轮存活。
        if (b.background) return b;
        if (b.kind === "approval" && b.approval) {
          // 归属于后台任务的审批不随主轮结束撤销。
          if ((b as Activity & { taskId?: string }).taskId) return b;
          const apOutcome = outcome === "stopped" ? "cancelled" : "expired";
          return {
            ...b,
            status: apOutcome,
            approval: { ...b.approval, outcome: apOutcome },
          };
        }
        return {
          ...b,
          status: outcome === "stopped" ? "stopped" : "unknown",
        };
      });
      let plan = t.plan;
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
          updatedAt: ended,
        };
      }
      turns[tIdx] = {
        ...t,
        blocks,
        ...(plan ? { plan } : {}),
        outcome,
        ...(err ? { error: err } : {}),
        ended,
      };
      updatedAt = Math.max(updatedAt ?? 0, ended);
      unread = background ? true : unread;
      const interrupt = queue?.[0]?.interrupt;
      const interrupted = Boolean(interrupt && chat.status === "stopping" && !err);
      if (queue?.length) {
        queuePaused =
          !interrupted &&
          Boolean(queuePaused || err || stopped || chat.status === "stopping");
        if (interrupt && !interrupted) {
          queue = queue.map((item) => ({
            ...item,
            interrupt: false,
            pauseAfter: false,
          }));
        }
      }
      if (!nextControl) {
        status = "";
      }
      break;
    }
    case "approvalRequested": {
      const tIdx = findTurnIndex(envelope.turnId);
      const approval = payload.approval as Approval | undefined;
      if (tIdx < 0 || !approval?.id) break;
      const t = turns[tIdx];
      const blockId = `approval:${approval.id}`;
      const existingBlocks = t.blocks ?? [];
      if (existingBlocks.some((b) => typeof b !== "string" && b.id === blockId)) {
        break;
      }
      const block: Activity & { taskId?: string } = {
        id: blockId,
        kind: "approval",
        label: approval.title,
        detail: approval.detail,
        status: "pending",
        approval,
        ...(envelope.taskId ? { taskId: envelope.taskId } : {}),
      };
      turns[tIdx] = { ...t, blocks: [...existingBlocks, block] };
      if (
        status !== "stopping" &&
        (!nextControl || nextControl.control.foreground === envelope.turnId)
      ) {
        status = "waiting_approval";
      }
      break;
    }
    case "approvalResolved": {
      const resolved = payload.approvalResolved as ApprovalResolved | undefined;
      if (!resolved?.id) break;
      const blockId = `approval:${resolved.id}`;
      const applyToIndex = (targetIdx: number): boolean => {
        const t = turns[targetIdx];
        const blocks = [...(t.blocks ?? [])];
        const bi = blocks.findIndex(
          (b) => typeof b !== "string" && b.id === blockId,
        );
        if (bi < 0) return false;
        const prev = blocks[bi] as Activity;
        blocks[bi] = {
          ...prev,
          status: resolved.outcome,
          approval: prev.approval
            ? {
                ...prev.approval,
                outcome: resolved.outcome,
                ...(resolved.selectedKind
                  ? { selectedKind: resolved.selectedKind }
                  : {}),
                selectedLabel: resolved.label,
              }
            : undefined,
        };
        const noticeCode =
          !t.notice && !t.noticeCode && resolved.outcome === "denied"
            ? "approval_denied"
            : t.noticeCode;
        turns[targetIdx] = {
          ...t,
          blocks,
          ...(noticeCode ? { noticeCode } : {}),
        };
        return true;
      };
      const directIdx = findTurnIndex(envelope.turnId);
      let resolvedTurnIdx = -1;
      if (directIdx >= 0 && applyToIndex(directIdx)) {
        resolvedTurnIdx = directIdx;
      } else {
        for (let i = 0; i < turns.length; i++) {
          if (applyToIndex(i)) {
            resolvedTurnIdx = i;
            break;
          }
        }
      }
      if (status === "waiting_approval" && resolvedTurnIdx >= 0) {
        const targetTurn = turns[resolvedTurnIdx];
        const fgTurnId = nextControl?.control.foreground;
        if (!fgTurnId || targetTurn.turnId === fgTurnId) {
          const stillWaiting = (targetTurn.blocks ?? []).some(
            (b) => typeof b !== "string" && b.kind === "approval" && running(b),
          );
          if (!stillWaiting) {
            status = "generating";
          }
        }
      }
      break;
    }
    case "contextUsage": {
      const incoming = payload.contextUsage as Chat["contextUsage"] | undefined;
      const compacted = Boolean(
        payload.contextCompacted || contextUsage?.compacted,
      );
      const isZeroPlaceholder =
        incoming &&
        incoming.usedTokens === 0 &&
        !incoming.breakdown &&
        (contextUsage?.usedTokens ?? 0) > 0;
      if (incoming && !isZeroPlaceholder) {
        contextUsage = compacted ? { ...incoming, compacted: true } : incoming;
      } else if (compacted) {
        contextUsage = contextUsage
          ? { ...contextUsage, compacted: true }
          : { usedTokens: 0, compacted: true, updatedAt: now };
      }
      break;
    }
    case "rateLimits":
      break;
  }

  if (nextControl) {
    status = deriveManagedChatStatus(nextControl.control, status);
  }

  let updatedChat: Chat = {
    ...chat,
    runtimeBinding: binding,
    runtimeControl: nextControl,
    status,
    unread,
    updatedAt,
    nativeId,
    contextUsage,
    queue,
    queuePaused,
    turns,
  };

  if (nextControl) {
    for (const [reqId, delivery] of Object.entries(nextControl.control.requests)) {
      updatedChat = confirmQueuedRequest(updatedChat, reqId, delivery);
    }
  }

  return chats.map((c, i) => (i === idx ? updatedChat : c));
}
