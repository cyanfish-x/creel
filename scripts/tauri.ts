import net from "node:net";
import { spawn } from "node:child_process";
import { resolve } from "node:path";

const CANDIDATE_PORTS = [1420, 14200, 14201, 14202, 14203, 14204, 14205, 0];
const TAURI_CLI = resolve(import.meta.dir, "..", "node_modules", "@tauri-apps", "cli", "tauri.js");

function canBind(port: number, host: string): Promise<number | null> {
  return new Promise((resolvePort) => {
    const server = net.createServer();
    server.unref();
    server.once("error", () => resolvePort(null));
    server.listen({ port, host }, () => {
      const addr = server.address();
      const bound = typeof addr === "object" && addr ? addr.port : null;
      server.close(() => resolvePort(bound));
    });
  });
}

async function pickAvailablePort(): Promise<number> {
  for (const port of CANDIDATE_PORTS) {
    const v4 = await canBind(port, "127.0.0.1");
    if (v4 === null) continue;
    if (port === 0) {
      const v6 = await canBind(v4, "::1");
      if (v6 === null) continue;
      return v4;
    }
    const v6 = await canBind(port, "::1");
    if (v6 !== null) return port;
    if (v4 === port) return port;
  }
  throw new Error("未找到可用的本地开发端口。");
}

const args = process.argv.slice(2);
const isDev = args[0] === "dev";
const hasCustomConfig = args.some(
  (arg) => arg === "--config" || arg === "-c" || arg.startsWith("--config="),
);
const isHelp = args.includes("--help") || args.includes("-h");

if (isDev && !hasCustomConfig && !isHelp) {
  const port = await pickAvailablePort();
  const devUrl = `http://localhost:${port}`;
  const configOverride = JSON.stringify({
    build: {
      devUrl,
      beforeDevCommand: `bun --port=${port} ./index.html`,
    },
  });
  if (port !== 1420) {
    console.log(`[tauri] 默认端口 1420 不可用（可能被占用或系统保留），已自动切换至 ${devUrl}`);
  }
  args.splice(1, 0, "--config", configOverride);
}

const child = spawn(process.execPath, [TAURI_CLI, ...args], {
  stdio: "inherit",
  shell: false,
});

child.on("exit", (code) => {
  process.exit(code ?? 0);
});
