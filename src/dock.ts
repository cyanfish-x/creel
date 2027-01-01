import { baseName } from "./fs";
import { normalizeAbsoluteFilePath } from "./fileRef";

export type TabScope = "chat" | "project" | "global";
export type TabKind = "git" | "file" | "diff" | "terminal" | "browser" | "subagent";

export type DockContext = {
  projectId: number;
  chatId: string;
};

export type GitPayload = Record<string, never>;
export type FileJumpTarget = { line: number; seq: number };
export type FilePayload = {
  path: string;
  projectId: number;
  jumpTo?: FileJumpTarget;
  external?: boolean;
  displayName?: string;
};
export type DiffPayload = {
  key: string;
  path: string;
  projectId: number;
  diff: string;
  additions?: number;
  deletions?: number;
  line?: number;
  inProject?: boolean;
  truncated?: boolean;
};
export type TerminalPayload = {
  projectId: number;
  seq: number;
};
export type SubAgentPayload = {
  projectId: number;
  parentChatId: string;
  parentNativeId?: string;
  agent: string;
  source?: string;
  childId: string;
  taskId?: string;
  role?: string;
  typeName?: string;
  model?: string;
  effort?: string;
  initialPrompt?: string;
};

export type BrowserTab = {
  id: string;
  kind: "browser";
  scope: "project";
  scopeKey: string;
  title: string;
  payload: { projectId: number; initialUrl?: string };
};

export type DockTab =
  | BrowserTab
  | {
      id: string;
      kind: "git";
      scope: "project";
      scopeKey: string;
      title: string;
      payload: GitPayload;
    }
  | {
      id: string;
      kind: "file";
      scope: "chat";
      scopeKey: string;
      title: string;
      payload: FilePayload;
    }
  | {
      id: string;
      kind: "diff";
      scope: "chat";
      scopeKey: string;
      title: string;
      payload: DiffPayload;
    }
  | {
      id: string;
      kind: "terminal";
      scope: "project";
      scopeKey: string;
      title: string;
      payload: TerminalPayload;
    }
  | {
      id: string;
      kind: "subagent";
      scope: "chat";
      scopeKey: string;
      title: string;
      payload: SubAgentPayload;
    };

export type TabRegistration = {
  kind: Exclude<TabKind, "diff" | "subagent">;
  icon: string;
  scope: TabScope;
  singleton: boolean;
};

/**
 * 右侧边栏可扩展标签注册表。
 * 后续新增工具时，只需在这里追加定义并接入渲染器。
 */
export const TAB_REGISTRY: readonly TabRegistration[] = [
  {
    kind: "git",
    icon: "git",
    scope: "project",
    singleton: true,
  },
  {
    kind: "file",
    icon: "file",
    scope: "chat",
    singleton: false,
  },
  {
    kind: "browser",
    icon: "globe",
    scope: "project",
    singleton: false,
  },
  {
    kind: "terminal",
    icon: "term",
    scope: "project",
    singleton: false,
  },
];

export type DockState = {
  tabs: DockTab[];
  /** 每个 (projectId, chatId) 上下文当前激活的标签 ID；null 表示停留在新标签页启动页 */
  activeByCtx: Record<string, string | null>;
  /** 每个项目最近打开过的文件相对路径（新 -> 旧） */
  recentFiles: Record<number, string[]>;
  /** 递增生成的纯数据 UID，保证重复打开/关闭终端等非单例标签时 ID 唯一 */
  nextTabUid?: number;
};

const MAX_RECENT_FILES = 20;

export function contextKey(ctx: DockContext): string {
  return `${ctx.projectId}:${ctx.chatId}`;
}

export function scopeKeyFor(scope: TabScope, ctx: DockContext): string {
  if (scope === "chat") return ctx.chatId;
  if (scope === "project") return String(ctx.projectId);
  return "global";
}

export function isTabVisible(tab: DockTab, ctx: DockContext): boolean {
  return tab.scopeKey === scopeKeyFor(tab.scope, ctx);
}

export function visibleTabs(state: DockState, ctx: DockContext): DockTab[] {
  return state.tabs.filter((t) => isTabVisible(t, ctx));
}

export function activeTabId(state: DockState, ctx: DockContext): string | null {
  const key = contextKey(ctx);
  if (!(key in state.activeByCtx)) {
    const first = visibleTabs(state, ctx)[0];
    return first ? first.id : null;
  }
  const current = state.activeByCtx[key];
  if (!current) return null;
  return visibleTabs(state, ctx).some((t) => t.id === current) ? current : null;
}

export function initialDockState(): DockState {
  return {
    tabs: [],
    activeByCtx: {},
    recentFiles: {},
    nextTabUid: 1,
  };
}

export function openGitTab(state: DockState, ctx: DockContext): DockState {
  const sKey = scopeKeyFor("project", ctx);
  const existing = state.tabs.find(
    (t) => t.kind === "git" && t.scopeKey === sKey,
  );
  const id = existing?.id ?? `git:${ctx.projectId}`;
  const tabs = existing
    ? state.tabs
    : [
        ...state.tabs,
        {
          id,
          kind: "git" as const,
          scope: "project" as const,
          scopeKey: sKey,
          title: "Git",
          payload: {},
        },
      ];
  return {
    ...state,
    tabs,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
  };
}

export function openEmptyFileTab(
  state: DockState,
  ctx: DockContext,
  title: string,
): DockState {
  const sKey = scopeKeyFor("chat", ctx);
  const existing = state.tabs.find(
    (t) => t.kind === "file" && t.scopeKey === sKey && !t.payload.path,
  );
  if (existing) {
    return {
      ...state,
      activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: existing.id },
    };
  }
  const uid = state.nextTabUid ?? 1;
  const id = `file:${ctx.projectId}:${ctx.chatId}:__empty__:${uid}`;
  return {
    ...state,
    tabs: [
      ...state.tabs,
      {
        id,
        kind: "file" as const,
        scope: "chat" as const,
        scopeKey: sKey,
        title,
        payload: {
          path: "",
          projectId: ctx.projectId,
        },
      },
    ],
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
    nextTabUid: uid + 1,
  };
}

export function openFileTab(
  state: DockState,
  ctx: DockContext,
  rawPath: string,
  line?: number,
  external?: boolean,
  replaceEmptyTabId?: string,
  displayName?: string,
): DockState {
  const slashed = rawPath.replace(/\\/g, "/");
  const path = external
    ? (normalizeAbsoluteFilePath(rawPath) ?? slashed)
    : slashed.replace(/^\/+/, "");
  if (!path) return state;
  const customTitle = displayName?.trim() || undefined;
  const tabTitle = customTitle ?? baseName(path);
  const dedupKey = external ? path.toLowerCase() : path;
  const validLine =
    line != null && Number.isInteger(line) && line > 0 ? line : undefined;
  const sKey = scopeKeyFor("chat", ctx);
  const existing = state.tabs.find(
    (t) =>
      t.kind === "file" &&
      t.scopeKey === sKey &&
      t.payload.projectId === ctx.projectId &&
      Boolean(t.payload.path) &&
      (Boolean(t.payload.external)
        ? (normalizeAbsoluteFilePath(t.payload.path) ?? t.payload.path.replace(/\\/g, "/")).toLowerCase()
        : t.payload.path) === dedupKey &&
      Boolean(t.payload.external) === Boolean(external),
  );
  const emptyTarget =
    replaceEmptyTabId && !existing
      ? state.tabs.find(
          (t) => t.id === replaceEmptyTabId && t.kind === "file" && !t.payload.path,
        )
      : undefined;
  const nextJump = (prev?: FileJumpTarget): FileJumpTarget | undefined =>
    validLine ? { line: validLine, seq: (prev?.seq ?? 0) + 1 } : prev;
  const newPayload: FilePayload = {
    path,
    projectId: ctx.projectId,
    ...(validLine ? { jumpTo: { line: validLine, seq: 1 } } : {}),
    ...(external ? { external: true } : {}),
    ...(customTitle ? { displayName: customTitle } : {}),
  };
  let id: string;
  let tabs: DockTab[];
  if (existing) {
    id = existing.id;
    const baseTabs = replaceEmptyTabId
      ? state.tabs.filter(
          (t) =>
            !(t.id === replaceEmptyTabId && t.kind === "file" && !t.payload.path),
        )
      : state.tabs;
    const shouldUpdateTitle =
      Boolean(customTitle) &&
      existing.kind === "file" &&
      existing.payload.displayName !== customTitle;
    tabs =
      validLine || shouldUpdateTitle
        ? baseTabs.map((t) =>
            t.id === existing.id && t.kind === "file"
              ? {
                  ...t,
                  ...(shouldUpdateTitle ? { title: tabTitle } : {}),
                  payload: {
                    ...t.payload,
                    ...(validLine
                      ? { jumpTo: nextJump(t.payload.jumpTo) }
                      : {}),
                    ...(shouldUpdateTitle
                      ? { displayName: customTitle }
                      : {}),
                  },
                }
              : t,
          )
        : baseTabs;
  } else if (emptyTarget) {
    // 保留原空态标签 ID，避免 React 卸载重建 FileTab 导致目录树展开状态丢失
    id = emptyTarget.id;
    tabs = state.tabs.map((t) =>
      t.id === emptyTarget.id && t.kind === "file"
        ? {
            ...t,
            title: tabTitle,
            payload: newPayload,
          }
        : t,
    );
  } else {
    id = `file:${ctx.projectId}:${ctx.chatId}:${external ? "ext:" : ""}${path}`;
    tabs = [
      ...state.tabs,
      {
        id,
        kind: "file" as const,
        scope: "chat" as const,
        scopeKey: sKey,
        title: tabTitle,
        payload: newPayload,
      },
    ];
  }
  const prevRecent = state.recentFiles[ctx.projectId] ?? [];
  const nextRecent = external
    ? prevRecent
    : [path, ...prevRecent.filter((p) => p !== path)].slice(0, MAX_RECENT_FILES);
  return {
    ...state,
    tabs,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
    recentFiles: { ...state.recentFiles, [ctx.projectId]: nextRecent },
  };
}

export function openDiffTab(
  state: DockState,
  ctx: DockContext,
  input: {
    key: string;
    path: string;
    diff: string;
    additions?: number;
    deletions?: number;
    line?: number;
    inProject?: boolean;
    truncated?: boolean;
  },
): DockState {
  const path = input.path.replace(/\\/g, "/").replace(/^\/+/, "");
  if (!path) return state;
  const sKey = scopeKeyFor("chat", ctx);
  const id = `diff:${ctx.projectId}:${ctx.chatId}:${input.key}`;
  const payload: DiffPayload = {
    key: input.key,
    path,
    projectId: ctx.projectId,
    diff: input.diff,
    ...(input.additions != null ? { additions: input.additions } : {}),
    ...(input.deletions != null ? { deletions: input.deletions } : {}),
    ...(input.line != null && input.line > 0 ? { line: input.line } : {}),
    ...(input.inProject != null ? { inProject: input.inProject } : {}),
    ...(input.truncated ? { truncated: true } : {}),
  };
  const existing = state.tabs.find((t) => t.id === id && t.kind === "diff");
  const tabs = existing
    ? state.tabs.map((t) =>
        t.id === id && t.kind === "diff"
          ? { ...t, title: baseName(path), payload }
          : t,
      )
    : [
        ...state.tabs,
        {
          id,
          kind: "diff" as const,
          scope: "chat" as const,
          scopeKey: sKey,
          title: baseName(path),
          payload,
        },
      ];
  const prevRecent = state.recentFiles[ctx.projectId] ?? [];
  const nextRecent =
    input.inProject === false
      ? prevRecent
      : [path, ...prevRecent.filter((p) => p !== path)].slice(
          0,
          MAX_RECENT_FILES,
        );
  return {
    ...state,
    tabs,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
    recentFiles: { ...state.recentFiles, [ctx.projectId]: nextRecent },
  };
}

export function openSubAgentTab(
  state: DockState,
  ctx: DockContext,
  input: Omit<SubAgentPayload, "projectId" | "parentChatId"> & { title: string },
): DockState {
  const childId = input.childId.trim();
  if (!childId) return state;
  const sKey = scopeKeyFor("chat", ctx);
  const id = `subagent:${ctx.projectId}:${ctx.chatId}:${input.agent}:${childId}`;
  const cleanTitle = input.title.trim() || "Sub-agent";
  const payload: SubAgentPayload = {
    projectId: ctx.projectId,
    parentChatId: ctx.chatId,
    ...(input.parentNativeId ? { parentNativeId: input.parentNativeId } : {}),
    agent: input.agent,
    ...(input.source ? { source: input.source } : {}),
    childId,
    ...(input.taskId ? { taskId: input.taskId } : {}),
    ...(input.role ? { role: input.role } : {}),
    ...(input.typeName ? { typeName: input.typeName } : {}),
    ...(input.model ? { model: input.model } : {}),
    ...(input.effort ? { effort: input.effort } : {}),
    ...(input.initialPrompt ? { initialPrompt: input.initialPrompt } : {}),
  };
  const existing = state.tabs.find((t) => t.id === id && t.kind === "subagent");
  const tabs = existing
    ? state.tabs.map((t) =>
        t.id === id && t.kind === "subagent"
          ? {
              ...t,
              title: input.title.trim() || t.title,
              payload: {
                ...t.payload,
                ...payload,
                initialPrompt: payload.initialPrompt ?? t.payload.initialPrompt,
              },
            }
          : t,
      )
    : [
        ...state.tabs,
        {
          id,
          kind: "subagent" as const,
          scope: "chat" as const,
          scopeKey: sKey,
          title: cleanTitle,
          payload,
        },
      ];
  return {
    ...state,
    tabs,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
  };
}

export function openBrowserTab(state: DockState, ctx: DockContext, initialUrl?: string): DockState {
  const uid = state.nextTabUid ?? 1;
  const id = "browser:" + ctx.projectId + ":" + uid;
  const tab: BrowserTab = {
    id, kind: "browser", scope: "project", scopeKey: String(ctx.projectId),
    title: "", payload: { projectId: ctx.projectId, initialUrl },
  };
  return {
    ...state,
    tabs: [...state.tabs, tab],
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
    nextTabUid: uid + 1,
  };
}

export function openTerminalTab(
  state: DockState,
  ctx: DockContext,
): DockState {
  const sKey = scopeKeyFor("project", ctx);
  let maxSeq = 0;
  for (const t of state.tabs) {
    if (t.kind === "terminal" && t.scopeKey === sKey && t.payload.seq > maxSeq) {
      maxSeq = t.payload.seq;
    }
  }
  const seq = maxSeq + 1;
  const uid = state.nextTabUid ?? 1;
  const id = `term:${ctx.projectId}:${uid}`;
  const tab: DockTab = {
    id,
    kind: "terminal",
    scope: "project",
    scopeKey: sKey,
    title: `Terminal ${seq}`,
    payload: { projectId: ctx.projectId, seq },
  };
  return {
    ...state,
    tabs: [...state.tabs, tab],
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
    nextTabUid: uid + 1,
  };
}

export function focusTab(
  state: DockState,
  ctx: DockContext,
  id: string,
): DockState {
  return {
    ...state,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: id },
  };
}

export function showNewTab(state: DockState, ctx: DockContext): DockState {
  return {
    ...state,
    activeByCtx: { ...state.activeByCtx, [contextKey(ctx)]: null },
  };
}

export function closeTab(
  state: DockState,
  ctx: DockContext,
  id: string,
): DockState {
  const visible = visibleTabs(state, ctx);
  const idx = visible.findIndex((t) => t.id === id);
  const tabs = state.tabs.filter((t) => t.id !== id);
  const cKey = contextKey(ctx);
  let nextActive = state.activeByCtx[cKey];
  if (nextActive === id || (nextActive === undefined && idx === 0)) {
    const remaining = visible.filter((t) => t.id !== id);
    const fallback = remaining[Math.min(Math.max(idx, 0), remaining.length - 1)];
    nextActive = fallback ? fallback.id : null;
  }
  const activeByCtx: Record<string, string | null> = {};
  for (const [key, val] of Object.entries(state.activeByCtx)) {
    if (key !== cKey && val === id) continue;
    activeByCtx[key] = val;
  }
  activeByCtx[cKey] = nextActive ?? null;
  return {
    ...state,
    tabs,
    activeByCtx,
  };
}

export function closeProjectTabs(
  state: DockState,
  projectId: number,
): DockState {
  const sKey = String(projectId);
  const tabs = state.tabs.filter((t) => {
    if (t.scope === "project" && t.scopeKey === sKey) return false;
    if ("projectId" in t.payload && t.payload.projectId === projectId) return false;
    return true;
  });
  const prefix = `${projectId}:`;
  const activeByCtx: Record<string, string | null> = {};
  for (const [key, val] of Object.entries(state.activeByCtx)) {
    if (!key.startsWith(prefix)) {
      activeByCtx[key] = val;
    }
  }
  return {
    ...state,
    tabs,
    activeByCtx,
  };
}
