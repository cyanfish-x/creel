import { running, type Activity, type Chat, type StepPlan } from "./chat";

const OVERVIEW_PREFS_KEY = "creel.overview.v1";

export type OverviewPrefs = {
  stepsOpen?: boolean;
  tasksOpen?: boolean;
};

export function readOverviewPrefs(): OverviewPrefs {
  try {
    const raw = globalThis.localStorage?.getItem(OVERVIEW_PREFS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return {};
    const out: OverviewPrefs = {};
    if (typeof (parsed as OverviewPrefs).stepsOpen === "boolean") {
      out.stepsOpen = (parsed as OverviewPrefs).stepsOpen;
    }
    if (typeof (parsed as OverviewPrefs).tasksOpen === "boolean") {
      out.tasksOpen = (parsed as OverviewPrefs).tasksOpen;
    }
    return out;
  } catch {
    return {};
  }
}

export function writeOverviewPrefs(prefs: OverviewPrefs): void {
  try {
    globalThis.localStorage?.setItem(OVERVIEW_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota or restricted context errors
  }
}

export type LatestStepPlan = {
  plan: StepPlan;
  turnIndex: number;
  live: boolean;
};

/** 返回当前会话最新一个包含步骤的轮次计划。 */
export function latestStepPlan(chat: Chat | undefined): LatestStepPlan | null {
  if (!chat?.turns.length) return null;
  const lastIdx = chat.turns.length - 1;
  for (let i = lastIdx; i >= 0; i--) {
    const plan = chat.turns[i].plan;
    if (plan && plan.steps.length > 0) {
      return {
        plan,
        turnIndex: i,
        live: Boolean(chat.status) && i === lastIdx,
      };
    }
  }
  return null;
}

export type OverviewTaskCategory = "subAgent" | "command" | "wait";

export type OverviewTask = {
  id: string;
  key: string;
  locatable: boolean;
  category: OverviewTaskCategory;
  title: string;
  subtitle?: string;
  kind?: string;
  toolName?: string;
  status: string;
  active: boolean;
  background: boolean;
  start?: number;
  duration?: number;
  exit?: number;
  command?: string;
  detail?: string;
  truncated?: boolean;
  processId?: string;
  subAgent?: Activity["subAgent"];
  turnIndex: number;
};

export type OverviewSummary = {
  tasks: OverviewTask[];
  activeCount: number;
};

function isCommandKind(kind?: string, toolName?: string): boolean {
  return (
    kind === "commandExecution" ||
    kind === "execute" ||
    toolName === "run_command"
  );
}

function isSubAgentKind(kind?: string): boolean {
  return kind === "subAgent" || kind === "collabAgentToolCall";
}

function isWaitKind(kind?: string): boolean {
  return kind === "sleep";
}

function classify(act: Activity): OverviewTaskCategory | null {
  if (isSubAgentKind(act.kind)) return "subAgent";
  if (isWaitKind(act.kind)) return "wait";
  if (isCommandKind(act.kind, act.toolName)) return "command";
  return null;
}

function isExplicitBackground(act: Activity, category: OverviewTaskCategory): boolean {
  return Boolean(act.background) || category === "subAgent" || category === "wait";
}

function commandPreview(cmd?: string): string | undefined {
  if (!cmd) return undefined;
  const oneLine = cmd.replace(/\s+/g, " ").trim();
  if (!oneLine) return undefined;
  return oneLine.length > 72 ? `${oneLine.slice(0, 72)}…` : oneLine;
}

function subAgentTitle(act: Activity): string {
  if (act.kind === "collabAgentToolCall") {
    return act.toolName || act.label || "collabAgentToolCall";
  }
  return (
    act.subAgent?.role ||
    act.label ||
    act.subAgent?.path ||
    act.subAgent?.typeName ||
    "Sub-agent"
  );
}

function subAgentSubtitle(act: Activity): string | undefined {
  const parts: string[] = [];
  if (act.subAgent?.lastActivity) parts.push(act.subAgent.lastActivity);
  else if (act.subAgent?.typeName && act.subAgent.role) parts.push(act.subAgent.typeName);
  if (act.subAgent?.model) parts.push(act.subAgent.model);
  if (act.subAgent?.effort) parts.push(act.subAgent.effort);
  if (parts.length > 0) return parts.join(" · ");
  if (act.subAgent?.lastMessage) return act.subAgent.lastMessage;
  if (act.subAgent?.path && act.subAgent.path !== act.label) return act.subAgent.path;
  return undefined;
}

/** 轻量计算当前会话活跃任务数，供概览浮层收起时显示徽标。 */
export function countActiveOverviewTasks(
  chat: Chat | undefined,
  hiddenKeys?: ReadonlySet<string>,
): number {
  if (!chat?.turns.length) return 0;
  let count = 0;
  for (let tIdx = chat.turns.length - 1; tIdx >= 0; tIdx--) {
    const blocks = chat.turns[tIdx].blocks ?? [];
    for (let bIdx = blocks.length - 1; bIdx >= 0; bIdx--) {
      const b = blocks[bIdx];
      if (typeof b === "string" || !b.kind || !running(b)) continue;
      if (!classify(b)) continue;
      if (hiddenKeys?.has(`${tIdx}:${b.id ?? `idx-${bIdx}`}`)) continue;
      count++;
    }
  }
  return count;
}

/**
 * 从会话中提取可在「概览」浮层观测与管理的子 Agent、后台命令与等待任务。
 * 活跃任务排在最前；已结束记录仅保留子 Agent、等待/后台任务及当前轮次命令。
 */
export function collectOverviewTasks(
  chat: Chat | undefined,
  hiddenKeys?: ReadonlySet<string>,
): OverviewSummary {
  if (!chat?.turns.length) {
    return { tasks: [], activeCount: 0 };
  }
  const items: OverviewTask[] = [];
  const lastTurnIdx = chat.turns.length - 1;
  for (let tIdx = lastTurnIdx; tIdx >= 0; tIdx--) {
    const turn = chat.turns[tIdx];
    const blocks = turn.blocks ?? [];
    for (let bIdx = blocks.length - 1; bIdx >= 0; bIdx--) {
      const b = blocks[bIdx];
      if (typeof b === "string" || !b.kind) continue;
      const category = classify(b);
      if (!category) continue;
      const key = `${tIdx}:${b.id ?? `idx-${bIdx}`}`;
      if (hiddenKeys?.has(key)) continue;
      const active = running(b);
      const isCollabWait = b.kind === "collabAgentToolCall" && b.toolName === "wait";
      const isExplicitBg = isExplicitBackground(b, category);
      if (!active && !isExplicitBg && tIdx !== lastTurnIdx) continue;
      const title =
        category === "subAgent"
          ? subAgentTitle(b)
          : category === "wait"
            ? b.label || "Sleep"
            : b.label && b.label !== "Command"
              ? b.label
              : commandPreview(b.command) || b.label || "Command";
      const subtitle =
        category === "subAgent"
          ? subAgentSubtitle(b)
          : category === "command" && b.label && b.label !== "Command"
            ? commandPreview(b.command)
            : b.processId
              ? `PID ${b.processId}`
              : undefined;
      const status = b.status || (isCollabWait ? "completed" : "unknown");
      items.push({
        id: b.id ?? key,
        key,
        locatable: Boolean(b.id),
        category,
        title,
        subtitle,
        kind: b.kind,
        toolName: b.toolName,
        status,
        active,
        background: isExplicitBg,
        start: b.start,
        duration: b.duration,
        exit: b.exit,
        command: b.command,
        detail: b.detail,
        truncated: b.truncated,
        processId: b.processId,
        subAgent: b.subAgent,
        turnIndex: tIdx,
      });
    }
  }
  items.sort((a, b) => {
    if (a.active !== b.active) return a.active ? -1 : 1;
    if (a.turnIndex !== b.turnIndex) return b.turnIndex - a.turnIndex;
    return (b.start ?? 0) - (a.start ?? 0);
  });
  let activeCount = 0;
  for (const item of items) {
    if (item.active) activeCount++;
  }
  return { tasks: items, activeCount };
}
