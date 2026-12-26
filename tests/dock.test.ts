import { describe, expect, test } from "bun:test";
import {
  activeTabId,
  closeProjectTabs,
  closeTab,
  focusTab,
  initialDockState,
  openDiffTab,
  openEmptyFileTab,
  openFileTab,
  openGitTab,
  openTerminalTab,
  showNewTab,
  visibleTabs,
} from "../src/dock";

const ctxA = { projectId: 1, chatId: "chat-a" };
const ctxB = { projectId: 1, chatId: "chat-b" };
const ctxOtherProj = { projectId: 2, chatId: "chat-c" };

describe("dock tab registry & scope isolation", () => {
  test("startup waits for repository detection before opening Git", () => {
    const state = initialDockState();
    expect(visibleTabs(state, ctxA)).toEqual([]);
    expect(activeTabId(state, ctxA)).toBeNull();

    const detected = openGitTab(state, ctxA);
    expect(activeTabId(detected, ctxA)).toBe("git:1");
    expect(visibleTabs(detected, ctxOtherProj)).toEqual([]);
  });

  test("file tabs are scoped per chat while git tabs are scoped per project", () => {
    let state = openGitTab(initialDockState(), ctxA);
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
    let state = openGitTab(initialDockState(), ctxA);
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
    let state = openGitTab(initialDockState(), ctxA);
    const gitId = visibleTabs(state, ctxA)[0].id;
    state = closeTab(state, ctxA, gitId);
    expect(visibleTabs(state, ctxA)).toEqual([]);
    expect(activeTabId(state, ctxA)).toBeNull();
  });

  test("showNewTab enters launcher without closing existing tabs", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openFileTab(state, ctxA, "README.md");
    state = showNewTab(state, ctxA);
    expect(visibleTabs(state, ctxA).length).toBe(2);
    expect(activeTabId(state, ctxA)).toBeNull();
  });

  test("tracks recent files per project in MRU order without duplicates", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openFileTab(state, ctxA, "a.ts");
    state = openFileTab(state, ctxA, "b.ts");
    state = openFileTab(state, ctxA, "a.ts");
    state = openFileTab(state, ctxOtherProj, "c.ts");

    expect(state.recentFiles[1]).toEqual(["a.ts", "b.ts"]);
    expect(state.recentFiles[2]).toEqual(["c.ts"]);
  });

  test("openFileTab records and increments jumpTo line sequence", () => {
    let state = openGitTab(initialDockState(), ctxA);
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
    let state = openGitTab(initialDockState(), ctxA);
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

  test("openTerminalTab supports multiple terminals per project with unique IDs and project isolation", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openTerminalTab(state, ctxA);
    state = openTerminalTab(state, ctxB);

    const termsProj1 = visibleTabs(state, ctxA).filter((t) => t.kind === "terminal");
    expect(termsProj1.length).toBe(2);
    expect(termsProj1.map((t) => t.id)).toEqual(["term:1:1", "term:1:2"]);
    expect(
      termsProj1.map((t) => (t.kind === "terminal" ? t.payload.seq : 0)),
    ).toEqual([1, 2]);

    // 同项目另一个会话可见相同终端，不同项目完全隔离
    expect(visibleTabs(state, ctxB).map((t) => t.id)).toEqual([
      "git:1",
      "term:1:1",
      "term:1:2",
    ]);
    expect(visibleTabs(state, ctxOtherProj)).toEqual([]);

    // 关闭终端 1 后再开新终端，ID 仍保持全局唯一不碰撞
    state = closeTab(state, ctxA, "term:1:1");
    state = openTerminalTab(state, ctxA);
    const afterReopen = visibleTabs(state, ctxA).filter((t) => t.kind === "terminal");
    expect(afterReopen.map((t) => t.id)).toEqual(["term:1:2", "term:1:3"]);
    expect(
      afterReopen.map((t) => (t.kind === "terminal" ? t.payload.seq : 0)),
    ).toEqual([2, 3]);
  });

  test("closing a project-scoped terminal tab cleans up other chats' activeByCtx entries", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openTerminalTab(state, ctxA);
    const termId = activeTabId(state, ctxA)!;
    expect(termId).toBe("term:1:1");

    // 会话 B 也停留在同一个项目级终端标签上
    state = focusTab(state, ctxB, termId);
    expect(activeTabId(state, ctxB)).toBe(termId);

    // 在会话 A 中关闭该终端后，切回会话 B 不应悬空落入启动页 (null)
    state = closeTab(state, ctxA, termId);
    expect(activeTabId(state, ctxB)).toBe("git:1");
    expect(state.activeByCtx[`${ctxB.projectId}:${ctxB.chatId}`]).toBeUndefined();
  });

  test("closeProjectTabs removes project tabs and activeByCtx prefixes without leaving null", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openFileTab(state, ctxA, "src/main.tsx");
    state = openDiffTab(state, ctxA, {
      key: "d1",
      path: "src/dock.ts",
      diff: "--- a/src/dock.ts\n+++ b/src/dock.ts\n@@ -1,1 +1,1 @@\n-a\n+b\n",
    });
    state = openTerminalTab(state, ctxA);
    state = showNewTab(state, ctxB);
    state = openGitTab(state, ctxOtherProj);
    state = openTerminalTab(state, ctxOtherProj);

    state = closeProjectTabs(state, 1);

    expect(visibleTabs(state, ctxA)).toEqual([]);
    expect(visibleTabs(state, ctxB)).toEqual([]);
    expect(Object.keys(state.activeByCtx).some((k) => k.startsWith("1:"))).toBe(
      false,
    );

    // 其他项目不受影响
    expect(visibleTabs(state, ctxOtherProj).map((t) => t.kind)).toEqual([
      "git",
      "terminal",
    ]);

    // 重新打开同一 projectId 时不卡在启动页
    state = openGitTab(state, ctxA);
    expect(activeTabId(state, ctxA)).toBe("git:1");
    expect(activeTabId(state, ctxB)).toBe("git:1");
  });

  test("openEmptyFileTab opens a singleton explorer tab and replaces in place", () => {
    let state = openGitTab(initialDockState(), ctxA);
    state = openEmptyFileTab(state, ctxA, "打开文件");
    const emptyId = activeTabId(state, ctxA)!;
    const emptyTab = visibleTabs(state, ctxA).find((t) => t.id === emptyId);
    expect(emptyTab?.kind).toBe("file");
    expect(emptyTab?.kind === "file" ? emptyTab.payload.path : null).toBe("");

    // 重复打开空态标签不新增重复 tab
    state = openEmptyFileTab(state, ctxA, "打开文件");
    expect(visibleTabs(state, ctxA).filter((t) => t.kind === "file").length).toBe(1);

    // 从空态标签选择新文件时原地替换并保留 ID
    state = openFileTab(state, ctxA, "src/dock.ts", undefined, false, emptyId);
    expect(activeTabId(state, ctxA)).toBe(emptyId);
    const replaced = visibleTabs(state, ctxA).find((t) => t.id === emptyId);
    expect(replaced?.title).toBe("dock.ts");
    expect(replaced?.kind === "file" ? replaced.payload.path : "").toBe("src/dock.ts");
    expect(state.recentFiles[1]).toEqual(["src/dock.ts"]);

    // 若目标文件已在其他标签打开，则关闭空态标签并聚焦已有标签
    state = openFileTab(state, ctxA, "README.md");
    const readmeId = activeTabId(state, ctxA)!;
    state = openEmptyFileTab(state, ctxA, "打开文件");
    const emptyId2 = activeTabId(state, ctxA)!;
    state = openFileTab(state, ctxA, "README.md", undefined, false, emptyId2);
    expect(activeTabId(state, ctxA)).toBe(readmeId);
    expect(visibleTabs(state, ctxA).some((t) => t.id === emptyId2)).toBe(false);
  });

  test("openFileTab uses and updates custom displayName for external attachment images", () => {
    const extPath = "C:/Users/demo/AppData/Roaming/creel/attachments/8f3a9c2e1b4d7e60.webp";
    let state = openGitTab(initialDockState(), ctxA);
    state = openFileTab(state, ctxA, extPath, undefined, true);
    let tab = visibleTabs(state, ctxA).find((t) => t.kind === "file");
    expect(tab?.title).toBe("8f3a9c2e1b4d7e60.webp");
    expect(tab?.kind === "file" ? tab.payload.displayName : undefined).toBeUndefined();

    // 同一外部文件再次携带原始名称打开时，复用标签并更新显示标题
    state = openFileTab(state, ctxA, extPath, undefined, true, undefined, "报错截图.webp");
    const tabs = visibleTabs(state, ctxA).filter((t) => t.kind === "file");
    expect(tabs.length).toBe(1);
    tab = tabs[0];
    expect(tab?.title).toBe("报错截图.webp");
    expect(tab?.kind === "file" ? tab.payload.displayName : undefined).toBe("报错截图.webp");
  });
});
