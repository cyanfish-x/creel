import type { Project } from "./chat";

export const LAYOUT_KEY = "creel.layout.v1";
export const WORKSPACE_KEY = "creel.workspace.v1";
export const DRAFTS_KEY = "creel.drafts.v1";
export const NO_PROJECT_KEY = "__no_project__";

const MAX_FOLDERS = 50;
const MAX_DRAFTS_PER_BUCKET = 100;
const DOCK_MIN_WIDTH = 275;
const DOCK_MAX_WIDTH = 1200;
const FILE_TREE_MIN_WIDTH = 140;
const FILE_TREE_MAX_WIDTH = 480;

export type LayoutState = {
  side: boolean;
  dock: boolean;
  dockWidth: number | null;
  fileTreeWidth: number | null;
  foldedPaths: string[];
};

export type WorkspaceState = {
  folders: string[];
  activeProject?: string;
};

export type DraftsState = {
  newChats: Record<string, string>;
  sessions: Record<string, string>;
  git: Record<string, string>;
};

export function defaultLayout(): LayoutState {
  return {
    side: true,
    dock: false,
    dockWidth: null,
    fileTreeWidth: null,
    foldedPaths: [],
  };
}

export function defaultWorkspace(): WorkspaceState {
  return {
    folders: [],
  };
}

export function defaultDrafts(): DraftsState {
  return {
    newChats: {},
    sessions: {},
    git: {},
  };
}

export function normalizeProjectPath(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return "";
  const isWindowsPath = /^[a-zA-Z]:/.test(trimmed) || trimmed.includes("\\");
  return isWindowsPath ? trimmed.replace(/\//g, "\\").toLowerCase() : trimmed;
}

export function projectKey(project: Pick<Project, "path" | "isNoProject">): string {
  if (project.isNoProject) return NO_PROJECT_KEY;
  return normalizeProjectPath(project.path);
}

export function clampDockWidth(width: number | null | undefined): number | null {
  if (width === null || width === undefined || !Number.isFinite(width)) {
    return null;
  }
  return Math.round(Math.min(DOCK_MAX_WIDTH, Math.max(DOCK_MIN_WIDTH, width)));
}

export function clampFileTreeWidth(
  width: number | null | undefined,
  containerWidth?: number,
): number | null {
  if (width === null || width === undefined || !Number.isFinite(width)) {
    return null;
  }
  const dynamicMax =
    containerWidth !== undefined && Number.isFinite(containerWidth) && containerWidth > 0
      ? Math.max(FILE_TREE_MIN_WIDTH, Math.min(FILE_TREE_MAX_WIDTH, Math.floor(containerWidth * 0.6)))
      : FILE_TREE_MAX_WIDTH;
  return Math.round(Math.min(dynamicMax, Math.max(FILE_TREE_MIN_WIDTH, width)));
}

function dedupeStrings(values: unknown, limit: number): string[] {
  if (!Array.isArray(values)) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of values) {
    if (typeof item !== "string") continue;
    const trimmed = item.trim();
    if (!trimmed) continue;
    const key = item === NO_PROJECT_KEY ? NO_PROJECT_KEY : normalizeProjectPath(trimmed);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
    if (out.length >= limit) break;
  }
  return out;
}

function sanitizeDraftMap(value: unknown, limit = MAX_DRAFTS_PER_BUCKET): Record<string, string> {
  if (!value || typeof value !== "object") return {};
  const out: Record<string, string> = {};
  let count = 0;
  for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
    if (!k || typeof v !== "string" || !v) continue;
    out[k] = v;
    count += 1;
    if (count >= limit) break;
  }
  return out;
}

export function loadLayout(
  storage: Storage | undefined = globalThis.localStorage,
): LayoutState {
  if (!storage) return defaultLayout();
  try {
    const raw = storage.getItem(LAYOUT_KEY);
    if (!raw) return defaultLayout();
    const parsed = JSON.parse(raw) as Partial<LayoutState>;
    return {
      side: typeof parsed.side === "boolean" ? parsed.side : true,
      dock: typeof parsed.dock === "boolean" ? parsed.dock : false,
      dockWidth: clampDockWidth(parsed.dockWidth),
      fileTreeWidth: clampFileTreeWidth(parsed.fileTreeWidth),
      foldedPaths: dedupeStrings(parsed.foldedPaths, MAX_FOLDERS),
    };
  } catch {
    return defaultLayout();
  }
}

export function saveLayout(
  state: LayoutState,
  storage: Storage | undefined = globalThis.localStorage,
): void {
  try {
    const payload: LayoutState = {
      side: state.side,
      dock: state.dock,
      dockWidth: clampDockWidth(state.dockWidth),
      fileTreeWidth: clampFileTreeWidth(state.fileTreeWidth),
      foldedPaths: dedupeStrings(state.foldedPaths, MAX_FOLDERS),
    };
    storage?.setItem(LAYOUT_KEY, JSON.stringify(payload));
  } catch {
    // 存储空间不足或隐私模式时忽略写入错误
  }
}

export function loadWorkspace(
  storage: Storage | undefined = globalThis.localStorage,
): WorkspaceState {
  if (!storage) return defaultWorkspace();
  try {
    const raw = storage.getItem(WORKSPACE_KEY);
    if (!raw) return defaultWorkspace();
    const parsed = JSON.parse(raw) as Partial<WorkspaceState>;
    const activeProject =
      typeof parsed.activeProject === "string" && parsed.activeProject.trim()
        ? parsed.activeProject === NO_PROJECT_KEY
          ? NO_PROJECT_KEY
          : normalizeProjectPath(parsed.activeProject)
        : undefined;
    return {
      folders: dedupeStrings(parsed.folders, MAX_FOLDERS),
      ...(activeProject ? { activeProject } : {}),
    };
  } catch {
    return defaultWorkspace();
  }
}

export function saveWorkspace(
  state: WorkspaceState,
  storage: Storage | undefined = globalThis.localStorage,
): void {
  try {
    const payload: WorkspaceState = {
      folders: dedupeStrings(state.folders, MAX_FOLDERS),
      ...(state.activeProject
        ? {
            activeProject:
              state.activeProject === NO_PROJECT_KEY
                ? NO_PROJECT_KEY
                : normalizeProjectPath(state.activeProject),
          }
        : {}),
    };
    storage?.setItem(WORKSPACE_KEY, JSON.stringify(payload));
  } catch {
    // 存储空间不足或隐私模式时忽略写入错误
  }
}

export function loadDrafts(
  storage: Storage | undefined = globalThis.localStorage,
): DraftsState {
  if (!storage) return defaultDrafts();
  try {
    const raw = storage.getItem(DRAFTS_KEY);
    if (!raw) return defaultDrafts();
    const parsed = JSON.parse(raw) as Partial<DraftsState>;
    return {
      newChats: sanitizeDraftMap(parsed.newChats),
      sessions: sanitizeDraftMap(parsed.sessions),
      git: sanitizeDraftMap(parsed.git),
    };
  } catch {
    return defaultDrafts();
  }
}

export function saveDrafts(
  state: DraftsState,
  storage: Storage | undefined = globalThis.localStorage,
): void {
  try {
    const payload: DraftsState = {
      newChats: sanitizeDraftMap(state.newChats),
      sessions: sanitizeDraftMap(state.sessions),
      git: sanitizeDraftMap(state.git),
    };
    storage?.setItem(DRAFTS_KEY, JSON.stringify(payload));
  } catch {
    // 存储空间不足或隐私模式时忽略写入错误
  }
}
