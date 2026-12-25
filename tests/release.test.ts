import { expect, test } from "bun:test";
import { releaseNotes, prependRelease } from "../scripts/changelog";
import { bump, nextVersion, parseArgs } from "../scripts/release";
import { endpoint, manifest } from "../scripts/make-latest-json";
import config from "../src-tauri/tauri.conf.json";

test("只默认递增 alpha，拒绝降级和错误参数", () => {
  expect(nextVersion("0.1.0-alpha.9")).toBe("0.1.0-alpha.10");
  expect(nextVersion("0.1.0-alpha.9", "0.1.0")).toBe("0.1.0");
  expect(() => nextVersion("0.1.0")).toThrow();
  for (const value of ["0.1.0-alpha.9", "0.1.0-alpha.8", "0.1.0-alpha.010", "v0.2.0"]) {
    expect(() => nextVersion("0.1.0-alpha.9", value)).toThrow();
  }
  expect(parseArgs(["--dry-run"]).dry).toBe(true);
  expect(() => parseArgs(["--dryrun"])).toThrow();
  expect(() => parseArgs(["--notes-file", "--dry-run"])).toThrow();
});

test("只升级 Creel 自身版本，保留 Cargo.lock 换行和同版本依赖", () => {
  const files = ['"version": "1.0.0"', 'version = "1.0.0"', 'name = "other"\r\nversion = "1.0.0"\r\nname = "creel"\r\nversion = "1.0.0"'];
  expect(bump(files, "1.0.0", "1.0.1")).toEqual(files.map(f => f.replace(/1\.0\.0"$/, '1.0.1"')));
  expect(() => bump(files, "0.9.0", "1.0.1")).toThrow();
});

test("更新源与配置一致，清单明确指定预览 Tag、签名及 x64 安装包", () => {
  expect(config.plugins.updater.endpoints).toEqual([endpoint]);
  expect(config.plugins.updater.requireSignedVersion).toBe(true);
  const json = manifest("1.0.0-alpha.1", "修复", "file.exe", "signed");
  expect(json.platforms["windows-x86_64"]).toEqual({
    signature: "signed", url: "https://github.com/cyanfish-x/creel/releases/download/v1.0.0-alpha.1/file.exe",
  });
  expect(() => manifest("1.0.0", "修复", "file.exe", "")).toThrow();
});

test("版本与更新日志同步，历史条目按规范排版且可单独提取", async () => {
  const log = (await Bun.file("CHANGELOG.md").text()).replaceAll("\r\n", "\n");
  const { version } = await Bun.file("package.json").json();
  expect(releaseNotes(log, version).plain).toBeTruthy();
  for (const entry of log.split(/^## /m).slice(1)) {
    const [heading, ...body] = entry.split("\n");
    const match = /^\[(.+?)\]\(https:\/\/github.com\/cyanfish-x\/creel\/.+\) - \d{4}-\d{2}-\d{2}$/.exec(heading);
    expect(match).toBeTruthy();
    expect(releaseNotes("## " + entry, match![1]).markdown).toBe(body.join("\n").trim());
  }
});

test("纯修复版只发布本版非空板块，客户端保留分行", () => {
  const history = "# 更新日志\n\n## [1.0.0](url) - 2026-01-01\n\n### 新功能\n\n- 旧内容\n";
  const log = prependRelease(history, "1.0.0", "1.0.1", "### 新功能\r\n\r\n### 问题修复\r\n- 修复闪退");
  expect(log).toContain("compare/v1.0.0...v1.0.1");
  expect(log.endsWith(history.slice(history.indexOf("## ")))).toBe(true);
  expect(releaseNotes(log, "1.0.1")).toEqual({ markdown: "### 问题修复\n\n- 修复闪退", plain: "问题修复\n- 修复闪退" });
  expect(() => prependRelease(log, "1.0.0", "1.0.1", "### 新功能\n- 重复")).toThrow();
});

test("按固定顺序输出，拒绝空稿、未分类、占位、未知标题和重复条目", () => {
  const render = (draft: string) => releaseNotes("## [1.0.0](url) - 2026-01-01\n" + draft, "1.0.0");
  expect(render("### 安全更新\n- 加固\n### 重要提示\n- 先备份").plain).toBe("重要提示\n- 先备份\n\n安全更新\n- 加固");
  for (const draft of ["", "### 新功能", "- 无分类", "### 其他\n- 内容", "### 新功能\n- 暂无", "### 新功能\n- 同项\n### 体验优化\n- 同项"]) {
    expect(() => render(draft)).toThrow();
  }
});
