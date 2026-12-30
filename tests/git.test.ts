import { expect, test } from "bun:test";
import { buildTree, clampPaneHeight, counts, fileName, formatRelativeTime, groups, parseStashTitle, resolvePaneHeights, type Change, type Status } from "../src/git";

import {
  clearFetchCache,
  FAILURE_BACKOFF_MS,
  fetchIfDue,
  FOCUS_COOLDOWN_MS,
  getFetchSnapshot,
  manualFetch,
  PERIODIC_INTERVAL_MS,
  recordRemoteSync,
  resetFetchBackoff,
  upstreamRemoteName,
} from "../src/gitFetch";

test("auto fetch uses dual cooldowns, per-remote scopes, backoff, and manual override", async () => {
  clearFetchCache();
  expect(upstreamRemoteName("origin/main")).toBe("origin");
  expect(upstreamRemoteName("upstream/feature/x")).toBe("upstream");

  let calls = 0;
  const run = async () => { calls++; };

  // 并发自动获取合并为一次
  const concurrent = await Promise.all([
    fetchIfDue("/repo", "origin", "mount", run, 1000, 1000),
    fetchIfDue("/repo", "origin", "focus", run, 1000, 1000),
    fetchIfDue("/repo", "origin", "interval", run, 1000, 1000),
  ]);
  expect(calls).toBe(1);
  expect(concurrent).toContain("fetched");
  expect(concurrent).toContain("skipped");
  expect(getFetchSnapshot("/repo", "origin").lastCheckedAt).toBe(1000);

  // 聚焦冷却 30s，周期冷却 180s
  expect(await fetchIfDue("/repo", "origin", "focus", run, 1000 + FOCUS_COOLDOWN_MS - 1, 2000)).toBe("throttled");
  expect(await fetchIfDue("/repo", "origin", "interval", run, 1000 + FOCUS_COOLDOWN_MS + 1, 2000)).toBe("throttled");
  expect(await fetchIfDue("/repo", "origin", "focus", run, 1000 + FOCUS_COOLDOWN_MS, 2000)).toBe("fetched");
  expect(calls).toBe(2);

  // 达到 180s 周期后可再次轮询
  expect(await fetchIfDue("/repo", "origin", "interval", run, 1000 + FOCUS_COOLDOWN_MS + PERIODIC_INTERVAL_MS, 3000)).toBe("fetched");
  expect(calls).toBe(3);

  // 不同远端互不阻塞
  expect(await fetchIfDue("/repo", "upstream", "mount", run, 1000 + FOCUS_COOLDOWN_MS, 3000)).toBe("fetched");
  expect(calls).toBe(4);

  // 跳过并发不刷新冷却也不计失败
  expect(await fetchIfDue("/repo", "other", "mount", async () => ({ skipped: true }), 100, 100)).toBe("skipped");
  expect(getFetchSnapshot("/repo", "other").lastCheckedAt).toBeNull();
  expect(await fetchIfDue("/repo", "other", "focus", run, 101, 101)).toBe("fetched");
  expect(calls).toBe(5);

  // 失败退避 30s -> 120s，保留错误码供界面本地化，网络恢复可立即重试
  expect(await fetchIfDue("/repo", "bad", "mount", async () => { throw Error("[CREEL_ERR:GIT_TIMEOUT] timed out"); }, 0, 5000)).toBe("error");
  expect(getFetchSnapshot("/repo", "bad").lastError).toBe("[CREEL_ERR:GIT_TIMEOUT] timed out");
  expect(await fetchIfDue("/repo", "bad", "focus", run, FAILURE_BACKOFF_MS[0] - 1, 5001)).toBe("throttled");
  expect(await fetchIfDue("/repo", "bad", "focus", async () => { throw Error("offline"); }, FAILURE_BACKOFF_MS[0], 6000)).toBe("error");
  expect(getFetchSnapshot("/repo", "bad").failures).toBe(2);
  expect(await fetchIfDue("/repo", "bad", "focus", run, FAILURE_BACKOFF_MS[0] + FAILURE_BACKOFF_MS[1] - 1, 6001)).toBe("throttled");
  expect(await fetchIfDue("/repo", "bad", "online", run, FAILURE_BACKOFF_MS[0] + 10, 6002)).toBe("fetched");
  expect(getFetchSnapshot("/repo", "bad").failures).toBe(0);
  expect(getFetchSnapshot("/repo", "bad").lastError).toBeNull();

  // 手动 fetch 不等待挂起的后台 autoFetch，且成功后重置所有远端冷却
  let releaseBg!: () => void;
  const bg = fetchIfDue("/hang", "origin", "mount", () => new Promise<void>((r) => { releaseBg = r; }), 1000, 1000);
  await Promise.resolve();
  await manualFetch("/hang", "*", async () => { calls++; }, 2000, 2000);
  expect(calls).toBe(7);
  releaseBg();
  expect(await bg).toBe("skipped");
  expect(getFetchSnapshot("/hang", "origin").lastCheckedAt).toBe(2000);
  expect(await fetchIfDue("/hang", "origin", "focus", run, 2000 + FOCUS_COOLDOWN_MS - 1, 2001)).toBe("throttled");

  // pull/sync 完成后 recordRemoteSync 也重置冷却与失败态
  await fetchIfDue("/pull", "origin", "mount", async () => { throw Error("net"); }, 100, 100);
  recordRemoteSync("/pull", "origin", 200, 200);
  expect(getFetchSnapshot("/pull", "origin").failures).toBe(0);
  expect(await fetchIfDue("/pull", "origin", "focus", run, 200 + FOCUS_COOLDOWN_MS - 1, 201)).toBe("throttled");

  // resetFetchBackoff 清理失败退避
  await fetchIfDue("/reset", "origin", "mount", async () => { throw Error("net"); }, 100, 100);
  resetFetchBackoff("/reset");
  expect(await fetchIfDue("/reset", "origin", "focus", run, 101, 101)).toBe("fetched");
});

function status(overrides: Partial<Status> = {}): Status {
  return {
    root: "/repo",
    branch: "main",
    oid: "0123456789abcdef0123456789abcdef01234567",
    upstream: "origin/main",
    ahead: 0,
    behind: 0,
    version: "v1",
    files: [],
    ...overrides,
  };
}

test("groups 正确区分合并冲突、已暂存、工作区和同步状态", () => {
  const s = status({
    ahead: 2,
    files: [
      { path: "a.ts", original: null, index: "M", work: "", conflict: false, submodule: false },
      { path: "b.ts", original: null, index: "A", work: "M", conflict: false, submodule: false },
      { path: "c.ts", original: null, index: "", work: "?", conflict: false, submodule: false },
      { path: "d.ts", original: null, index: "U", work: "U", conflict: true, submodule: false },
    ],
  });
  const g = groups(s);
  expect(g.merge.map((f) => f.path)).toEqual(["d.ts"]);
  expect(g.staged.map((f) => f.path)).toEqual(["a.ts", "b.ts"]);
  expect(g.work.map((f) => f.path)).toEqual(["b.ts", "c.ts"]);
  expect(g.conflicts).toBe(true);
  expect(g.sync).toBe(false);
});

test("工作区干净且有上游差异时进入同步态，进行中操作不进入同步态", () => {
  expect(groups(status({ ahead: 1 })).sync).toBe(true);
  expect(groups(status({ behind: 3 })).sync).toBe(true);
  expect(groups(status({ upstream: "", ahead: 1 })).sync).toBe(false);
  expect(groups(status()).sync).toBe(false);
  expect(groups(status({ ahead: 1, operation: "merge" })).sync).toBe(false);
  expect(groups(status({ behind: 1, operation: "rebase" })).sync).toBe(false);
});

test("joinRepoPath 按根目录风格拼接相对路径", async () => {
  const { joinRepoPath } = await import("../src/git");
  expect(joinRepoPath("D:\\dev\\creel", "src/GitPanel.tsx")).toBe("D:\\dev\\creel\\src\\GitPanel.tsx");
  expect(joinRepoPath("D:\\dev\\creel\\", "/src/git.ts")).toBe("D:\\dev\\creel\\src\\git.ts");
  expect(joinRepoPath("/repo/sub/", "src/git.ts")).toBe("/repo/sub/src/git.ts");
});

test("counts 与 fileName 格式化输出", () => {
  expect(counts(status({ ahead: 2, behind: 1 }))).toBe("1↓ 2↑");
  expect(counts(status({ ahead: 1 }))).toBe("1↑");
  expect(counts(status({ behind: 3 }))).toBe("3↓");
  expect(counts(status())).toBe("");
  expect(fileName("src/components/GitPanel.tsx")).toBe("GitPanel.tsx");
  expect(fileName("README.md")).toBe("README.md");
});

test("buildTree 合并单子目录并保持目录优先与名称排序", () => {
  const file = (path: string): Change => ({
    path,
    original: null,
    index: "",
    work: "M",
    conflict: false,
    submodule: false,
  });
  const tree = buildTree([
    file("README.md"),
    file("src-tauri/src/git/tests.rs"),
    file("src-tauri/src/main.rs"),
    file("src/a.ts"),
    file("src/b.ts"),
  ]);
  expect(tree.map((n) => [n.kind, n.name])).toEqual([
    ["dir", "src"],
    ["dir", "src-tauri/src"],
    ["file", "README.md"],
  ]);
  const rust = tree[1];
  expect(rust.kind).toBe("dir");
  if (rust.kind === "dir") {
    expect(rust.path).toBe("src-tauri/src");
    expect(rust.children.map((n) => [n.kind, n.name])).toEqual([
      ["dir", "git"],
      ["file", "main.rs"],
    ]);
  }
});

test("parseStashTitle 解析 WIP/自定义储藏标题、空消息与回退", () => {
  expect(parseStashTitle("WIP on dev: abc1234 修改用户管理")).toEqual({
    branch: "dev",
    message: "修改用户管理",
  });
  expect(parseStashTitle("WIP on feat/a: abc1234 ")).toEqual({
    branch: "feat/a",
    message: "",
  });
  expect(parseStashTitle("On main: 调整配置")).toEqual({
    branch: "main",
    message: "调整配置",
  });
  expect(parseStashTitle("On main: ")).toEqual({
    branch: "main",
    message: "",
  });
  expect(parseStashTitle("WIP on (no branch): 1234567 临时保存")).toEqual({
    branch: "(no branch)",
    message: "临时保存",
  });
  expect(parseStashTitle("自定义纯文本")).toEqual({
    branch: "",
    message: "自定义纯文本",
  });
});

test("formatRelativeTime 格式化相对时间并处理过期日期", () => {
  const now = Date.UTC(2026, 11, 28, 8, 0, 0);
  expect(formatRelativeTime(String(now / 1000 - 300), "zh-CN", now)).toContain("5");
  expect(formatRelativeTime(String(now / 1000 - 7200), "en", now)).toContain("2 hours");
  expect(formatRelativeTime("0", "zh-CN", now)).toBe("");
  expect(formatRelativeTime(String(now / 1000 - 14 * 86400), "en", now)).toBeTruthy();
});

test("clampPaneHeight 与 resolvePaneHeights 保护主工作区与双面板边界", () => {
  expect(clampPaneHeight(400, 500, 40, 38)).toBe(290);
  expect(clampPaneHeight(50, 500, 40, 38)).toBe(108);
  // 极矮窗口时允许钳制低于 MIN_PANE_HEIGHT（最低保留标题高度），避免拖拽起点粘滞
  expect(clampPaneHeight(108, 280, 40, 38)).toBe(70);

  // 两栏同时展开且空间不足时按比例缩放，不挤爆工作区
  const both = resolvePaneHeights({
    bodyHeight: 520,
    topHeight: 40,
    hasStashes: true,
    stashesOpen: true,
    stashHeight: 240,
    historyOpen: true,
    historyHeight: 240,
  });
  expect(both.stash + both.history).toBe(520 - 40 - 132);
  expect(both.stash).toBeGreaterThanOrEqual(108);
  expect(both.history).toBeGreaterThanOrEqual(108);

  // 极矮窗口双栏同时展开（available <= MIN_PANE_HEIGHT * 2）
  const cramped = resolvePaneHeights({
    bodyHeight: 360,
    topHeight: 40,
    hasStashes: true,
    stashesOpen: true,
    stashHeight: 200,
    historyOpen: true,
    historyHeight: 200,
  });
  expect(cramped.stash).toBe(94);
  expect(cramped.history).toBe(94);

  // 仅储藏展开时为折叠的提交历史保留标题高度
  const onlyStash = resolvePaneHeights({
    bodyHeight: 500,
    topHeight: 40,
    hasStashes: true,
    stashesOpen: true,
    stashHeight: 500,
    historyOpen: false,
    historyHeight: 240,
  });
  expect(onlyStash.stash).toBe(500 - 40 - 132 - 38);

  // 仅提交历史展开且无储藏时，不扣除储藏标题高度
  const onlyHistory = resolvePaneHeights({
    bodyHeight: 500,
    topHeight: 40,
    hasStashes: false,
    stashesOpen: false,
    stashHeight: 200,
    historyOpen: true,
    historyHeight: 500,
  });
  expect(onlyHistory.history).toBe(500 - 40 - 132);
});
