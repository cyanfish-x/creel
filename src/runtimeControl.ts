/** M1/M2b 控制面全量快照、状态推导与长订阅序号同步机。只有显式绑定操作可以切换会话或实例。 */
import type { Activity, MemoryReference, StepPlan, TurnNoticeCode } from "./chat";
import type { ContextUsage } from "./usage";

export type RuntimeBinding = { sessionId: string; generation: string };
export type RuntimeDelivery =
  | "writing"
  | "awaitingTurn"
  | "accepted"
  | "rejected"
  | "unknown";
export type RuntimeTaskStatus =
  | "running"
  | "completed"
  | "cancelled"
  | "failed"
  | "unknown";
export type RuntimeOwner = { turn: string } | { task: string };

export type RuntimeControl = {
  foreground: string | null;
  requests: Record<string, RuntimeDelivery>;
  tasks: Record<
    string,
    {
      turnId: string;
      status: RuntimeTaskStatus;
    }
  >;
  approvals: Record<string, RuntimeOwner>;
  disconnected: boolean;
};

export type RuntimeSnapshot = {
  binding: RuntimeBinding;
  revision: number;
  control: RuntimeControl;
};

export type RuntimeEventKind =
  | "control"
  | "turnStarted"
  | "turnSteered"
  | "turnDelta"
  | "turnActivity"
  | "turnBlocksSnapshot"
  | "turnFinished"
  | "taskUpdated"
  | "approvalRequested"
  | "approvalResolved"
  | "contextUsage"
  | "rateLimits";

export type RuntimeEventEnvelope = {
  binding: RuntimeBinding;
  seq: number;
  control?: RuntimeSnapshot;
  turnId?: string;
  requestId?: string;
  taskId?: string;
  approvalId?: string;
  kind: RuntimeEventKind;
  payload: Record<string, unknown>;
};

export type ManagedTurnSnapshot = {
  turnId: string;
  requestId?: string;
  autoTurn: boolean;
  steerTurnId?: string;
  guidance?: string[];
  question: string;
  reply: string;
  notice: string;
  noticeCode?: TurnNoticeCode;
  error?: string;
  outcome?: string;
  started?: number;
  ended?: number;
  plan?: StepPlan;
  memoryReferences?: MemoryReference[];
  messages?: Record<string, number>;
  blocks: (string | Activity)[];
};

export type RuntimeRecoverySnapshot = {
  binding: RuntimeBinding;
  eventSeq: number;
  control: RuntimeSnapshot;
  agent: string;
  project: number;
  cwd?: string;
  isNoProject?: boolean;
  nativeId?: string;
  source?: string;
  contextUsage?: ContextUsage;
  turns: ManagedTurnSnapshot[];
};

export function sameBinding(
  a?: RuntimeBinding,
  b?: RuntimeBinding,
): boolean {
  return Boolean(
    a &&
      b &&
      a.sessionId === b.sessionId &&
      a.generation === b.generation,
  );
}

export function latestControl(
  binding: RuntimeBinding,
  current: RuntimeSnapshot | undefined,
  incoming: RuntimeSnapshot,
) {
  const matches = (s: RuntimeSnapshot) =>
    s.binding.sessionId === binding.sessionId &&
    s.binding.generation === binding.generation;
  const prior = current && matches(current) ? current : undefined;
  if (!matches(incoming) || (prior && prior.revision >= incoming.revision))
    return prior;
  return incoming;
}

export function hasPendingRequest(control: RuntimeControl): boolean {
  return Object.values(control.requests).some(
    (v) => v === "writing" || v === "awaitingTurn" || v === "unknown",
  );
}

export function canSendManaged(control: RuntimeControl): boolean {
  return (
    !control.disconnected &&
    control.foreground === null &&
    !hasPendingRequest(control)
  );
}

export function hasActiveBackgroundTasks(control: RuntimeControl): boolean {
  return Object.values(control.tasks).some(
    (t) => t.status === "running" || t.status === "unknown",
  );
}

export function hasPendingApprovals(control: RuntimeControl): boolean {
  return Object.keys(control.approvals).length > 0;
}

export function hasManagedWork(control: RuntimeControl): boolean {
  return (
    !control.disconnected &&
    (control.foreground !== null ||
      hasPendingApprovals(control) ||
      hasPendingRequest(control) ||
      hasActiveBackgroundTasks(control))
  );
}

/**
 * 从控制面状态推导前台发送态：
 * 仅有后台任务或跨轮审批时返回空闲 `""`，允许用户继续追问。
 */
export function deriveManagedChatStatus(
  control: RuntimeControl,
  currentStatus = "",
): string {
  if (control.disconnected) return "";
  if (control.foreground !== null) {
    return currentStatus || "generating";
  }
  if (hasPendingRequest(control)) {
    return currentStatus === "stopping" ? "stopping" : "connecting";
  }
  return "";
}

export const MAX_SYNC_BUFFER = 256;
const MAX_RETIRED_GENERATIONS = 16;

export type ManagedSyncState = {
  binding?: RuntimeBinding;
  retiredGenerations: string[];
  syncing: boolean;
  lastSeq: number;
  buffer: RuntimeEventEnvelope[];
  overflowed: boolean;
  control?: RuntimeSnapshot;
};

export function createSyncState(syncing = true): ManagedSyncState {
  return {
    retiredGenerations: [],
    syncing,
    lastSeq: 0,
    buffer: [],
    overflowed: false,
  };
}

export function beginSync(state: ManagedSyncState): ManagedSyncState {
  if (state.syncing) return state;
  return {
    ...state,
    syncing: true,
    buffer: [],
    overflowed: false,
  };
}

export function onEnvelope(
  state: ManagedSyncState,
  envelope: RuntimeEventEnvelope,
  maxBuffer = MAX_SYNC_BUFFER,
): {
  state: ManagedSyncState;
  apply: RuntimeEventEnvelope[];
  needsResync: boolean;
} {
  if (state.syncing) {
    if (state.buffer.length >= maxBuffer) {
      return {
        state: { ...state, overflowed: true },
        apply: [],
        needsResync: false,
      };
    }
    return {
      state: { ...state, buffer: [...state.buffer, envelope] },
      apply: [],
      needsResync: false,
    };
  }

  if (!state.binding || state.binding.sessionId !== envelope.binding.sessionId) {
    return { state, apply: [], needsResync: false };
  }

  if (state.binding.generation !== envelope.binding.generation) {
    // 已淘汰的旧代次静默丢弃；未见过的新代次（重连/配置迁移）触发权威快照核实切换。
    if (state.retiredGenerations.includes(envelope.binding.generation)) {
      return { state, apply: [], needsResync: false };
    }
    return {
      state: {
        ...state,
        syncing: true,
        buffer: [envelope],
        overflowed: false,
      },
      apply: [],
      needsResync: true,
    };
  }

  if (envelope.seq <= state.lastSeq) {
    return { state, apply: [], needsResync: false };
  }

  if (envelope.seq > state.lastSeq + 1) {
    return {
      state: {
        ...state,
        syncing: true,
        buffer: [envelope],
        overflowed: false,
      },
      apply: [],
      needsResync: true,
    };
  }

  const nextControl = envelope.control
    ? latestControl(state.binding, state.control, envelope.control)
    : state.control;

  return {
    state: {
      ...state,
      lastSeq: envelope.seq,
      control: nextControl,
    },
    apply: [envelope],
    needsResync: false,
  };
}

export function onRecoverySnapshot(
  state: ManagedSyncState,
  snapshot: RuntimeRecoverySnapshot,
): {
  state: ManagedSyncState;
  apply: RuntimeEventEnvelope[];
  needsResync: boolean;
} {
  const { binding, eventSeq } = snapshot;
  const same = sameBinding(state.binding, binding);
  let retired = state.retiredGenerations;
  if (
    state.binding &&
    state.binding.sessionId === binding.sessionId &&
    state.binding.generation !== binding.generation &&
    !retired.includes(state.binding.generation)
  ) {
    retired = [...retired, state.binding.generation].slice(-MAX_RETIRED_GENERATIONS);
  }
  const nextControl = latestControl(
    binding,
    same ? state.control : undefined,
    snapshot.control,
  );
  const baseSeq = same ? Math.max(state.lastSeq, eventSeq) : eventSeq;

  const relevant = state.buffer
    .filter((ev) => sameBinding(ev.binding, binding) && ev.seq > baseSeq)
    .sort((a, b) => a.seq - b.seq);

  const apply: RuntimeEventEnvelope[] = [];
  let cursor = baseSeq;
  let gap = false;
  let control = nextControl;

  for (const ev of relevant) {
    if (ev.seq <= cursor) continue;
    if (ev.seq > cursor + 1) {
      gap = true;
      break;
    }
    cursor = ev.seq;
    if (ev.control) {
      control = latestControl(binding, control, ev.control);
    }
    apply.push(ev);
  }

  const needsResync = gap || state.overflowed;
  return {
    state: {
      binding,
      retiredGenerations: retired,
      syncing: needsResync,
      lastSeq: cursor,
      buffer: [],
      overflowed: false,
      control,
    },
    apply,
    needsResync,
  };
}
