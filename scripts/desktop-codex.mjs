import { existsSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

// 仅供桌面回归使用。每次 turn/start 都由测试端显式放行。
const root = process.env.CREEL_VERIFY_ROOT;
if (!root) process.exit(1);
if (process.argv.includes("--version")) {
  console.log("codex-cli 0.180.0");
  process.exit(0);
}
const send = frame => console.log(JSON.stringify(frame));
const thread = { id: "desktop-permissions" };
let session;
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  if (method === "initialized") continue;
  if (method === "thread/start" || method === "thread/resume") {
    session = method;
    const { sandbox, approvalPolicy, approvalsReviewer } = params;
    const type = { "read-only": "readOnly", "danger-full-access": "dangerFullAccess" }[sandbox];
    send({ id, result: { thread, sandbox: { type }, approvalPolicy, approvalsReviewer } });
  } else if (method === "turn/start") {
    const name = params.input.find(part => part.type === "text").text;
    if (!["first", "second", "third"].includes(name)) process.exit(1);
    const turn = { id: name };
    send({ id, result: { turn } });
    const path = join(root, name);
    writeFileSync(path + ".tmp", JSON.stringify([session, params.threadId, params.sandboxPolicy.type, params.approvalPolicy]));
    renameSync(path + ".tmp", path);
    const deadline = Date.now() + 30000;
    while (!existsSync(path + ".finish")) {
      if (Date.now() >= deadline || process.stdin.readableEnded) process.exit(1);
      await Bun.sleep(25);
    }
    send({ method: "turn/completed", params: { turn: { ...turn, status: "completed" } } });
    break;
  } else if (method === "initialize") {
    send({ id, result: {} });
  } else {
    send({ id, error: { code: -32601, message: "Unsupported fixture method" } });
  }
}
