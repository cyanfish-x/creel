import { describe, expect, test } from "bun:test";
import {
  DRAFTS_KEY,
  LAYOUT_KEY,
  NO_PROJECT_KEY,
  WORKSPACE_KEY,
  clampDockWidth,
  clampFileTreeWidth,
  loadDrafts,
  loadLayout,
  loadWorkspace,
  normalizeProjectPath,
  projectKey,
  saveDrafts,
  saveLayout,
  saveWorkspace,
} from "../src/persistence";
import { SETTINGS_KEY, loadSettings, saveSettings } from "../src/settings";

function memoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear() {
      map.clear();
    },
    getItem(key: string) {
      return map.get(key) ?? null;
    },
    key(index: number) {
      return [...map.keys()][index] ?? null;
    },
    removeItem(key: string) {
      map.delete(key);
    },
    setItem(key: string, value: string) {
      map.set(key, value);
    },
  };
}

describe("persistence helpers", () => {
  test("normalizes Windows and POSIX project paths consistently", () => {
    expect(normalizeProjectPath("D:/Dev/Creel/")).toBe("d:\\dev\\creel");
    expect(normalizeProjectPath("D:\\Dev\\Creel\\\\")).toBe("d:\\dev\\creel");
    expect(normalizeProjectPath("/home/user/creel/")).toBe("/home/user/creel");
    expect(projectKey({ path: "D:/Dev/Creel", isNoProject: true })).toBe(
      NO_PROJECT_KEY,
    );
    expect(projectKey({ path: "D:/Dev/Creel/" })).toBe("d:\\dev\\creel");
  });

  test("clamps dock width and handles invalid inputs", () => {
    expect(clampDockWidth(null)).toBeNull();
    expect(clampDockWidth(Number.NaN)).toBeNull();
    expect(clampDockWidth(100)).toBe(200);
    expect(clampDockWidth(420.6)).toBe(421);
    expect(clampDockWidth(5000)).toBe(1200);
  });

  test("clamps file tree width and respects container limit", () => {
    expect(clampFileTreeWidth(null)).toBeNull();
    expect(clampFileTreeWidth(Number.NaN)).toBeNull();
    expect(clampFileTreeWidth(80)).toBe(140);
    expect(clampFileTreeWidth(240.4)).toBe(240);
    expect(clampFileTreeWidth(900)).toBe(280);
    expect(clampFileTreeWidth(400, 500)).toBe(175);
    expect(clampFileTreeWidth(400, 1000)).toBe(280);
  });

  test("persists and sanitizes layout state", () => {
    const storage = memoryStorage();
    expect(loadLayout(storage)).toEqual({
      side: true,
      dockWidth: null,
      fileTreeWidth: null,
      foldedPaths: [],
    });

    saveLayout(
      {
        side: false,
        dockWidth: 380,
        fileTreeWidth: 260,
        foldedPaths: ["D:/Repo/A", "d:\\repo\\a\\", NO_PROJECT_KEY, ""],
      },
      storage,
    );
    const saved = JSON.parse(storage.getItem(LAYOUT_KEY)!);
    expect(saved).not.toHaveProperty("dock");
    storage.setItem(LAYOUT_KEY, JSON.stringify({ ...saved, dock: true }));
    expect(loadLayout(storage)).toEqual({
      side: false,
      dockWidth: 380,
      fileTreeWidth: 260,
      foldedPaths: ["D:/Repo/A", NO_PROJECT_KEY],
    });

    storage.setItem(LAYOUT_KEY, "{bad-json");
    expect(loadLayout(storage).side).toBe(true);
  });

  test("persists, deduplicates, and restores workspace state", () => {
    const storage = memoryStorage();
    saveWorkspace(
      {
        folders: ["D:/Work/App", "d:\\work\\app\\", "D:/Work/Other"],
        activeProject: "D:/Work/Other/",
      },
      storage,
    );
    expect(storage.getItem(WORKSPACE_KEY)).toBeTruthy();
    expect(loadWorkspace(storage)).toEqual({
      folders: ["D:/Work/App", "D:/Work/Other"],
      activeProject: "d:\\work\\other",
    });

    saveWorkspace({ folders: [], activeProject: NO_PROJECT_KEY }, storage);
    expect(loadWorkspace(storage)).toEqual({
      folders: [],
      activeProject: NO_PROJECT_KEY,
    });
  });

  test("persists non-empty drafts and prunes empty entries", () => {
    const storage = memoryStorage();
    saveDrafts(
      {
        newChats: { "d:\\work\\app": "hello\n", "d:\\work\\empty": "" },
        sessions: { "codex:abc": "follow up", "agy:xyz": "" },
        git: { "d:\\work\\app": "feat: wip" },
      },
      storage,
    );
    expect(storage.getItem(DRAFTS_KEY)).toBeTruthy();
    expect(loadDrafts(storage)).toEqual({
      newChats: { "d:\\work\\app": "hello\n" },
      sessions: { "codex:abc": "follow up" },
      git: { "d:\\work\\app": "feat: wip" },
    });
  });

  test("keeps settings backward compatible and persists defaultModels", () => {
    const storage = memoryStorage();
    storage.setItem(
      SETTINGS_KEY,
      JSON.stringify({ defaultPermissions: { codex: "on-request", agy: "turbo" } }),
    );
    expect(loadSettings(storage)).toEqual({
      locale: "auto",
      defaultPermissions: { codex: "on-request", agy: "turbo" },
      defaultModels: {},
    });

    saveSettings(
      {
        locale: "en",
        defaultPermissions: { codex: "read-only", agy: "ask" },
        defaultModels: {
          codex: { model: "gpt-6.2-sol", effort: "medium" },
          agy: { model: "  ", effort: "" },
        },
      },
      storage,
    );
    expect(loadSettings(storage)).toEqual({
      locale: "en",
      defaultPermissions: { codex: "read-only", agy: "ask" },
      defaultModels: {
        codex: { model: "gpt-6.2-sol", effort: "medium" },
      },
    });
  });
});

test("tray close preference survives restart and rejects unknown modes", () => {
  const storage = memoryStorage();
  for (const closeMode of ["always", "exit", "busy"] as const) {
    saveSettings({ ...loadSettings(storage), closeMode }, storage);
    expect(loadSettings(storage).closeMode ?? "busy").toBe(closeMode);
  }
  storage.setItem(SETTINGS_KEY, JSON.stringify({ closeMode: "invalid" }));
  expect(loadSettings(storage).closeMode).toBeUndefined();
});

test("git auto-fetch preference survives restart and rejects unknown modes", () => {
  const storage = memoryStorage();
  for (const gitAutoFetch of ["off", "all", "upstream"] as const) {
    saveSettings(
      { ...loadSettings(storage), gitAutoFetch: gitAutoFetch === "upstream" ? undefined : gitAutoFetch },
      storage,
    );
    expect(loadSettings(storage).gitAutoFetch ?? "upstream").toBe(gitAutoFetch);
  }
  storage.setItem(SETTINGS_KEY, JSON.stringify({ gitAutoFetch: "invalid" }));
  expect(loadSettings(storage).gitAutoFetch).toBeUndefined();
});
