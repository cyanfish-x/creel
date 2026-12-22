import { describe, expect, test } from "bun:test";
import {
  activeTabId,
  closeTab,
  initialDockState,
  openFileTab,
  openGitTab,
  showNewTab,
  visibleTabs,
} from "../src/dock";

const ctxA = { projectId: 1, chatId: "chat-a" };
const ctxB = { projectId: 1, chatId: "chat-b" };
const ctxOtherProj = { projectId: 2, chatId: "chat-c" };

describe("dock tab registry & scope isolation", () => {
  test("file tabs are scoped per chat while git tabs are scoped per project", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "src/main.tsx");
    state = openFileTab(state, ctxB, "src/git.ts");
    state = openGitTab(state, ctxOtherProj);

    expect(visibleTabs(state, ctxA).map((t) => t.title)).toEqual([
      "Git",
      "main.tsx",
    ]);
    expect(visibleTabs(state, ctxB).map((t) => t.title)).toEqual([
      "Git",
      "git.ts",
    ]);
    expect(visibleTabs(state, ctxOtherProj).map((t) => t.title)).toEqual(["Git"]);
  });

  test("re-opening an existing file or git tab focuses it without duplicating", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "src/chat.ts");
    const firstId = activeTabId(state, ctxA);
    state = openFileTab(state, ctxA, "src/git.ts");
    expect(visibleTabs(state, ctxA).length).toBe(3);

    state = openFileTab(state, ctxA, "src\\chat.ts");
    expect(visibleTabs(state, ctxA).length).toBe(3);
    expect(activeTabId(state, ctxA)).toBe(firstId);

    state = openGitTab(state, ctxA);
    expect(visibleTabs(state, ctxA).filter((t) => t.kind === "git").length).toBe(
      1,
    );
  });

  test("closing all tabs falls back to empty new-tab launcher (null)", () => {
    let state = initialDockState(1);
    const gitId = visibleTabs(state, ctxA)[0].id;
    state = closeTab(state, ctxA, gitId);
    expect(visibleTabs(state, ctxA)).toEqual([]);
    expect(activeTabId(state, ctxA)).toBeNull();
  });

  test("showNewTab enters launcher without closing existing tabs", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "README.md");
    state = showNewTab(state, ctxA);
    expect(visibleTabs(state, ctxA).length).toBe(2);
    expect(activeTabId(state, ctxA)).toBeNull();
  });

  test("tracks recent files per project in MRU order without duplicates", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "a.ts");
    state = openFileTab(state, ctxA, "b.ts");
    state = openFileTab(state, ctxA, "a.ts");
    state = openFileTab(state, ctxOtherProj, "c.ts");

    expect(state.recentFiles[1]).toEqual(["a.ts", "b.ts"]);
    expect(state.recentFiles[2]).toEqual(["c.ts"]);
  });
});
