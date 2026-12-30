import { existsSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

const SCRIPT_TAG_RE = /<script\b[^>]*\btype=["']module["'][^>]*\bsrc=["']([^"']+)["'][^>]*>/i;
const ROOT_MOUNT_MARKER = 'getElementById("root")';

export function verifyBuiltEntry(distDir: string): string {
  const indexPath = join(distDir, "index.html");
  if (!existsSync(indexPath)) {
    throw new Error(`构建产物缺少入口页面：${indexPath}`);
  }
  const html = readFileSync(indexPath, "utf8");
  const match = SCRIPT_TAG_RE.exec(html);
  if (!match) {
    throw new Error("dist/index.html 未找到 module script 入口");
  }
  const src = match[1];
  const relative = src.replace(/^\.\//, "").replace(/^\/+/, "");
  const entryPath = join(distDir, relative);
  if (!existsSync(entryPath)) {
    throw new Error(`dist/index.html 引用的入口文件不存在：${src}`);
  }
  const content = readFileSync(entryPath, "utf8");
  if (!content.includes(ROOT_MOUNT_MARKER)) {
    throw new Error(
      `dist/index.html 引用的入口文件不含应用挂载逻辑（${src}），请检查打包器 --splitting 兼容性`,
    );
  }
  return src;
}

export function buildFrontend(distDir = resolve("dist")): string {
  rmSync(distDir, { recursive: true, force: true });
  const result = Bun.spawnSync(
    [
      process.execPath,
      "build",
      "./index.html",
      "--minify",
      "--splitting",
      `--outdir=${distDir}`,
      "--production",
    ],
    { stdout: "inherit", stderr: "inherit" },
  );
  if (!result.success) {
    process.exit(result.exitCode ?? 1);
  }
  return verifyBuiltEntry(distDir);
}

if (import.meta.main) {
  const entry = buildFrontend();
  console.log(`[build] verified entry: ${entry}`);
}
