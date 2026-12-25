import { describe, expect, test } from "bun:test";
import {
  activeTabId,
  closeTab,
  initialDockState,
  openDiffTab,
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

  test("openFileTab records and increments jumpTo line sequence", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "src/main.tsx", 42);
    const tab1 = visibleTabs(state, ctxA).find((t) => t.kind === "file");
    expect(tab1?.kind === "file" ? tab1.payload.jumpTo : undefined).toEqual({
      line: 42,
      seq: 1,
    });

    // 同一文件再次带行号打开时更新行号并递增 seq
    state = openFileTab(state, ctxA, "src/main.tsx", 100);
    const tab2 = visibleTabs(state, ctxA).find((t) => t.kind === "file");
    expect(tab2?.kind === "file" ? tab2.payload.jumpTo : undefined).toEqual({
      line: 100,
      seq: 2,
    });
  });

  test("openDiffTab scopes per chat, reuses same key, and coexists with file tabs", () => {
    let state = initialDockState(1);
    state = openFileTab(state, ctxA, "src/style.css");
    state = openDiffTab(state, ctxA, {
      key: "tc-1:0:src/style.css",
      path: "src/style.css",
      diff: "--- a/src/style.css\n+++ b/src/style.css\n@@ -1,1 +1,1 @@\n-a\n+b\n",
      additions: 1,
      deletions: 1,
      line: 1,
      inProject: true,
    });
    expect(visibleTabs(state, ctxA).map((t) => `${t.kind}:${t.title}`)).toEqual([
      "git:Git",
      "file:style.css",
      "diff:style.css",
    ]);
    expect(visibleTabs(state, ctxB).map((t) => t.kind)).toEqual(["git"]);

    // 同一 key 再次打开更新载荷不重复新建标签
    state = openDiffTab(state, ctxA, {
      key: "tc-1:0:src/style.css",
      path: "src/style.css",
      diff: "--- a/src/style.css\n+++ b/src/style.css\n@@ -1,1 +1,2 @@\n-a\n+b\n+c\n",
      additions: 2,
      deletions: 1,
      inProject: true,
    });
    const diffTabs = visibleTabs(state, ctxA).filter((t) => t.kind === "diff");
    expect(diffTabs.length).toBe(1);
    expect(diffTabs[0].kind === "diff" ? diffTabs[0].payload.additions : 0).toBe(2);

    // 项目外 diff 不污染 recentFiles
    state = openDiffTab(state, ctxA, {
      key: "tc-ext:0:C:/other/a.txt",
      path: "C:/other/a.txt",
      diff: "--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-x\n+y\n",
      inProject: false,
    });
    expect(state.recentFiles[1]).toEqual(["src/style.css"]);

    // 项目外文件标签保留 external 标记且不污染 recentFiles
    state = openFileTab(state, ctxA, "C:/other/verify.mjs", 12, true);
    const extTab = visibleTabs(state, ctxA).find(
      (t) => t.kind === "file" && t.payload.external,
    );
    expect(extTab?.kind === "file" ? extTab.payload.path : undefined).toBe(
      "C:/other/verify.mjs",
    );
    expect(extTab?.kind === "file" ? extTab.payload.jumpTo?.line : undefined).toBe(12);
    expect(state.recentFiles[1]).toEqual(["src/style.css"]);

    // Windows 盘符大小写 / 斜杠方向不同时应去重到同一外部标签
    const deduped = openFileTab(
      state,
      ctxA,
      "c:\\other\\verify.mjs",
      24,
      true,
    );
    const extTabs = visibleTabs(deduped, ctxA).filter(
      (t) => t.kind === "file" && t.payload.external,
    );
    expect(extTabs.length).toBe(1);
    expect(extTabs[0].kind === "file" ? extTabs[0].payload.jumpTo?.line : undefined).toBe(24);
  });
});
