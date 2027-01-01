import { existsSync, mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, sep } from "node:path";
import { buildFrontend } from "./build";

const command = Bun.argv.slice(2);
const foreground = command[0] === "--foreground";
if (foreground) command.shift();
if (process.platform !== "win32" || !command.length) {
  throw new Error("Windows 用法：bun run dev:verify <验证命令> [参数...]");
}
// Windows 开发窗口会锁住自身 EXE，验证构建独立复用缓存。
const target = resolve("src-tauri/target/desktop-verify");
const features = process.env.CREEL_BROWSER_PROBE === "1" ? ["--features", "browser-probe"] : [];
const build = Bun.spawnSync(["cargo", "build", ...features, "--target-dir", target, "--locked", "--manifest-path", "src-tauri/Cargo.toml"], {
  stdout: "inherit", stderr: "inherit",
});
if (!build.success) process.exit(1);

const root = mkdtempSync(join(tmpdir(), "creel-verify-"));
const dist = resolve(root, "dist");
const profile = join(root, "webview");
const work = join(root, "workspace");
let app: Bun.Subprocess | undefined;
let runner: Bun.Subprocess | undefined;
let server: ReturnType<typeof Bun.serve> | undefined;

const probe = Bun.listen({
  hostname: "127.0.0.1", port: 0, socket: { data() {} },
});
const port = probe.port;
probe.stop();

function stop() {
  runner?.kill();
  app?.kill();
}
process.once("SIGINT", stop);
process.once("SIGTERM", stop);
try {
  buildFrontend(dist);
  server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(req) {
      const pathname = new URL(req.url).pathname;
      if (pathname === "/browser-fixture" || (features.length && pathname.startsWith("/probe/"))) {
        return new Response("<body style='background:lime'>same origin</body>", {
          headers: { "Content-Type": "text/html" },
        });
      }
      if (pathname === "/favicon.ico") {
        return new Response(Bun.file("src-tauri/icons/icon.ico"));
      }
      const rel = pathname === "/" ? "index.html" : pathname.replace(/^\/+/, "");
      const targetFile = resolve(dist, rel);
      if (targetFile.startsWith(dist + sep) && existsSync(targetFile)) {
        return new Response(Bun.file(targetFile));
      }
      return new Response("Not Found", { status: 404 });
    },
  });
  const serverUrl = server.url.href;

  async function endpoint() {
    const url = "http://127.0.0.1:" + port;
    for (let i = 0; i < 200; i++) {
      if (app?.exitCode != null) throw new Error("验证实例提前退出");
      const pages = await fetch(url + "/json/list", { signal: AbortSignal.timeout(500) })
        .then(r => r.json()).catch(() => []);
      if (pages.some((p: { url: string }) => p.url === serverUrl)) return url;
      await Bun.sleep(100);
    }
    throw new Error("等待独立 WebView2 调试页面超时");
  }

  mkdirSync(work);

  const mockCodex = command.some(arg => resolve(arg) === resolve("scripts/desktop-smoke.mjs"));
  if (mockCodex) {
    const fixture = Bun.spawnSync([process.execPath, "build", "--compile", "scripts/desktop-codex.mjs",
      "--outfile", join(root, "desktop-codex.exe")], { stderr: "inherit" });
    if (!fixture.success) throw new Error("Cannot compile desktop Codex fixture");
  }
  app = Bun.spawn([resolve(target, "debug/creel.exe")], {
    cwd: work, windowsHide: true, stdout: "inherit", stderr: "inherit",
    env: {
      ...process.env, CREEL_VERIFY_FOREGROUND: foreground ? "1" : "", CREEL_VERIFY_ROOT: root, CREEL_VERIFY_PORT: String(server.port),
      CREEL_VERIFY_CODEX: mockCodex ? "fixture" : "",
      HOME: root, CODEX_HOME: join(root, ".codex"),
      WEBVIEW2_USER_DATA_FOLDER: profile,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=" + port,
    },
  });
  const url = await endpoint();
  runner = Bun.spawn(command, {
    stdout: "inherit", stderr: "inherit", stdin: "inherit",
    env: { ...process.env, CREEL_CDP: url, CREEL_VERIFY_PID: String(app.pid), CREEL_VERIFY_FOREGROUND: foreground ? "1" : "", CREEL_VERIFY_DIR: root },
  });
  process.exitCode = await runner.exited;
} finally {
  stop();
  await app?.exited;
  await server?.stop(true);
  // WebView2 子进程会在主窗口退出后短暂持有配置文件。
  for (let attempt = 0; ; attempt++) {
    try {
      rmSync(root, { recursive: true, force: true });
      break;
    } catch (error) {
      if (attempt >= 30) throw error;
      await Bun.sleep(200);
    }
  }
}
