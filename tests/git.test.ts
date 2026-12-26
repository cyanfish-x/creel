import { expect, test } from "bun:test";
import { buildTree, counts, fileName, groups, type Change, type Status } from "../src/git";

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
