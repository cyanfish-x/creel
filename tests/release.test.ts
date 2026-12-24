import { expect, test } from "bun:test";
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
