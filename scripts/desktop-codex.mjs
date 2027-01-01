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
let activeTurn;
const finishedTurns = new Set();
function complete(turn, status) {
  if (finishedTurns.has(turn.id)) return;
  finishedTurns.add(turn.id);
  if (activeTurn?.id === turn.id) activeTurn = null;
  send({ method: "turn/completed", params: { threadId: thread.id, turn: { ...turn, status } } });
}
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  if (method === "initialized") continue;
  if (method === "thread/start" || method === "thread/resume") {
    session = method;
    const { sandbox, approvalPolicy, approvalsReviewer } = params;
    const type = { "read-only": "readOnly", "danger-full-access": "dangerFullAccess" }[sandbox];
    send({ id, result: { thread, sandbox: { type }, approvalPolicy, approvalsReviewer } });
  } else if (method === "thread/unsubscribe") {
    send({ id, result: { status: "unsubscribed" } });
  } else if (method === "turn/start") {
    const name = params.input.find(part => part.type === "text").text;
    if (!["first", "second", "third", "jump-now", "later", "subagent-demo", "overview-overflow"].includes(name)) process.exit(1);
    const turn = { id: name };
    activeTurn = turn;
    finishedTurns.delete(turn.id);
    send({ id, result: { turn } });
    send({ method: "turn/started", params: { threadId: thread.id, turn } });
    if (name === "overview-overflow") {
      send({
        method: "turn/plan/updated",
        params: {
          threadId: thread.id,
          turnId: turn.id,
          plan: Array.from({ length: 8 }, (_, i) => ({
            step: `推进 P${i + 2} 阶段核心重构、边界兼容与全量回归验证`,
            status: i < 7 ? "completed" : "inProgress",
          })),
        },
      });
      for (let i = 1; i <= 10; i++) {
        const childTid = `overflow-child-${i}`;
        const path = `/root/P${i}-Worker-Long-Title-Engine`;
        send({
          method: "item/started",
          params: {
            threadId: thread.id,
            turnId: turn.id,
            item: {
              type: "subAgentActivity",
              id: `overflow-sub-${i}`,
              kind: "started",
              agentThreadId: childTid,
              agentPath: path,
              model: "gpt-6.3-astra",
              reasoningEffort: "medium",
            },
          },
        });
        if (i > 1) {
          send({
            method: "item/completed",
            params: {
              threadId: thread.id,
              turnId: turn.id,
              item: {
                type: "subAgentActivity",
                id: `overflow-sub-${i}`,
                kind: "completed",
                agentThreadId: childTid,
                agentPath: path,
              },
            },
          });
        }
      }
    }
    if (name === "subagent-demo") {
      const childTid = "child-demo-1";
      send({
        method: "item/started",
        params: {
          threadId: thread.id,
          turnId: turn.id,
          item: {
            type: "subAgentActivity",
            id: "sub-act-1",
            kind: "started",
            agentThreadId: childTid,
            agentPath: "/root/worker",
            model: "gpt-6.3-astra",
            reasoningEffort: "medium",
          },
        },
      });
      send({ method: "turn/started", params: { threadId: childTid, turn: { id: "sub-t1" } } });
      send({
        method: "item/started",
        params: {
          threadId: childTid,
          turnId: "sub-t1",
          item: { type: "commandExecution", id: "sub-cmd-1", command: "rg subagent", status: "inProgress" },
        },
      });
      send({
        method: "item/commandExecution/outputDelta",
        params: { threadId: childTid, turnId: "sub-t1", itemId: "sub-cmd-1", delta: "found 3 hits\n" },
      });
      send({
        method: "item/completed",
        params: {
          threadId: childTid,
          turnId: "sub-t1",
          item: {
            type: "commandExecution",
            id: "sub-cmd-1",
            command: "rg subagent",
            status: "completed",
            aggregatedOutput: "found 3 hits\n",
            exitCode: 0,
          },
        },
      });
      send({
        method: "item/agentMessage/delta",
        params: { threadId: childTid, turnId: "sub-t1", itemId: "sub-msg-1", delta: "Step 1: " },
      });
      void (async () => {
        const deadline = Date.now() + 30000;
        const childFinish = join(root, "subagent-demo.child-finish");
        while (!existsSync(childFinish)) {
          if (Date.now() >= deadline || process.stdin.readableEnded) process.exit(1);
          await Bun.sleep(25);
        }
        send({
          method: "item/agentMessage/delta",
          params: { threadId: childTid, turnId: "sub-t1", itemId: "sub-msg-1", delta: "all verified!" },
        });
        send({
          method: "item/completed",
          params: {
            threadId: childTid,
            turnId: "sub-t1",
            item: { type: "agentMessage", id: "sub-msg-1", text: "Step 1: all verified!" },
          },
        });
        send({
          method: "turn/completed",
          params: { threadId: childTid, turn: { id: "sub-t1", status: "completed" } },
        });
        send({
          method: "item/completed",
          params: {
            threadId: thread.id,
            turnId: turn.id,
            item: {
              type: "subAgentActivity",
              id: "sub-act-2",
              kind: "completed",
              agentThreadId: childTid,
              agentPath: "/root/worker",
            },
          },
        });
      })();
    }
    const path = join(root, name);
    writeFileSync(path + ".tmp", JSON.stringify([session, params.threadId, params.sandboxPolicy.type, params.approvalPolicy]));
    renameSync(path + ".tmp", path);
    void (async () => {
      const deadline = Date.now() + 30000;
      while (!finishedTurns.has(turn.id) && !existsSync(path + ".finish")) {
        if (Date.now() >= deadline || process.stdin.readableEnded) process.exit(1);
        await Bun.sleep(25);
      }
      complete(turn, "completed");
    })();
  } else if (method === "turn/steer") {
    const text = params.input.find(part => part.type === "text")?.text ?? "";
    const path = join(root, "steer");
    writeFileSync(path + ".tmp", JSON.stringify([params.expectedTurnId, text]));
    renameSync(path + ".tmp", path);
    send({ id, result: { turnId: params.expectedTurnId } });
  } else if (method === "turn/interrupt") {
    const path = join(root, "interrupt");
    writeFileSync(path + ".tmp", JSON.stringify([params.turnId]));
    renameSync(path + ".tmp", path);
    send({ id, result: {} });
    if (activeTurn) complete(activeTurn, "interrupted");
  } else if (method === "initialize") {
    send({ id, result: {} });
  } else {
    send({ id, error: { code: -32601, message: "Unsupported fixture method" } });
  }
}
