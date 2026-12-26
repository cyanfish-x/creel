# Creel 外部 Agent 开放接入规范（ACP + Creel 扩展）

> 状态：v1 草案（随 M3 落地） | 协议基础：[Agent Client Protocol (ACP)](https://agentclientprotocol.com) | 传输方式：JSON-RPC 2.0 over stdio（逐行 JSON）

本文档面向希望把**自研 Agent**、**第三方 CLI 桥接器**或**社区适配器**接入 Creel 桌面端的开发者。

---

## 1. 核心定位与 3 条元规矩

Creel 不另造私有基础协议，外部接入采用 **“标准 ACP 核心 + 可选 Creel 扩展”** 的双层策略：

1. **命名空间与按特性协商**
   - 所有 Creel 扩展字段统一放在标准对象的 `_meta.creel` 命名空间下，绝不向 ACP 标准对象顶层添加私有字段。
   - 所有 Creel 扩展 JSON-RPC 方法统一使用 `_creel/<name>` 前缀（符合 ACP 规范对 `_` 前缀扩展方法的保留约定）。
   - 握手阶段（`initialize`）通过 `capabilities._meta.creel` 按**单个特性开关**协商能力（例如 `{ "version": 1, "turnUsage": true, "usage": true, "searchSessions": true }`），不以单一版本号捆绑全部特性，保证未来增量演进向后兼容。
2. **绝不与标准 ACP 重复造轮子**
   - 正文流、思考过程、工具调用与 Diff、权限审批、模型/推理档位切换、斜杠命令、图片输入、步骤清单、会话列表/加载/取消，全部遵循标准 ACP 定义。
3. **优雅降级**
   - 仅实现最小 L1 标准 ACP 的 Agent 即可直接在 Creel 中完成流式对话与中断；不支持的高级能力（历史、模型切换、额度查询、原生搜索等）在 Creel 界面中自动隐藏或回退。

---

## 2. 接入分级（标准 ACP 部分）

### L1：最小可对话（必需）

任何实现以下 4 个标准 ACP 交互的 stdio 程序即可接入 Creel：

| 步骤 | 方向 | 方法 / 通知 | 说明 |
| --- | --- | --- | --- |
| 1 | Creel → Agent | `initialize` | `params.protocolVersion = 1`，附带 `clientInfo` 与 `clientCapabilities._meta.creel` |
| 2 | Creel → Agent | `session/new` | `params: { cwd, mcpServers: [] }`，返回 `{ sessionId, configOptions? }` |
| 3 | Creel → Agent | `session/prompt` | `params: { sessionId, prompt: [{ type: "text", text } \| { type: "image", mimeType, data }] }` |
| 4 | Agent → Creel | `session/update`（通知） | 推送 `agent_message_chunk`（流式正文）；完成后响应 `session/prompt` 返回 `{ stopReason: "end_turn" \| "cancelled" }` |

### L2：标准桌面工作流（可选，按需实现）

- **中断停止**：处理 `session/cancel` 通知，并尽快让在途 `session/prompt` 返回 `{ stopReason: "cancelled" }`。
- **思考过程与步骤清单**：通过 `session/update` 推送 `agent_thought_chunk` 或工具/步骤更新。
- **工具调用与文件 Diff**：推送 `tool_call` / `tool_call_update`（编辑类可携带 `oldText`/`newText` 供 Creel 渲染紧凑 Diff）。
- **交互式权限审批**：发起 `session/request_permission` 请求，Creel 展示审批卡片并返回用户选择的 `optionId` 或 `cancelled`。
- **模型与推理档位**：在 `session/new` 返回 `configOptions`（`id: "model"` / `"thought_level"`），并响应 `session/set_config_option`。
- **历史会话与续聊**：实现 `session/list` 与 `session/load`（不支持时返回标准 JSON-RPC `-32601 Method not found`，Creel 自动降级为空列表）。
- **斜杠命令**：推送 `available_commands_update`。

---

## 3. 可选 Creel 扩展（v1）

以下 3 项仅补齐标准 ACP 尚未覆盖的桌面端能力，**全部可选**：

### 3.1 上下文 Token 细分（`_meta.creel.turnUsage`）

在标准 `session/update` 的 `usage_update` 事件中附带 `_meta.creel.turnUsage`：

```json
{
  "jsonrpc": "2.0",
  "method": "session/update",
  "params": {
    "sessionId": "s1",
    "update": {
      "sessionUpdate": "usage_update",
      "used": 16420,
      "size": 200000,
      "_meta": {
        "creel": {
          "turnUsage": {
            "inputTokens": 12000,
            "cachedInputTokens": 3800,
            "outputTokens": 620,
            "reasoningTokens": 240
          }
        }
      }
    }
  }
}
```

### 3.2 会员/配额查询（`_creel/usage`，可选请求）

当 Agent 在 `initialize` 响应的 `agentCapabilities._meta.creel.usage === true` 时，Creel 可按需发起 `_creel/usage` 请求，返回分组剩余额度或速率窗口（未声明时 Creel 自动隐藏额度展示区）。

### 3.3 原生全文搜索（`_creel/search_sessions`，可选请求）

当 Agent 在 `initialize` 响应的 `agentCapabilities._meta.creel.searchSessions === true` 时，Creel 可发起 `_creel/search_sessions`（`params: { query, limit? }`）；未声明时，Creel 自动走前端/本地历史缓存检索。

---

## 4. 在 Creel 中注册自定义 ACP Agent

在 Creel **「设置 → CLI 环境 → 自定义 ACP 助手」** 中添加，配置持久化于 Creel 应用数据目录下的 `local-config.json`：

```json
{
  "customAgents": [
    {
      "id": "my-acp-agent",
      "name": "My ACP Agent",
      "command": "C:\\path\\to\\my-agent.exe",
      "args": ["acp"],
      "env": {},
      "enabled": true
    }
  ]
}
```

- `id`：仅允许小写字母、数字、`-`、`_`（1~32 字符），不可与内置 `codex` / `agy` 重名。
- `command`：本地可执行文件绝对路径（如 `bun.exe`、`node.exe`、`python.exe` 或独立 `.exe`）；脚本路径可放在 `args` 中（例如 `command: "bun.exe"`, `args: ["D:\\agents\\my-acp.mjs"]`）。

---

## 5. 最小可运行示例（Bun / Node.js）

```js
import readline from "node:readline";

const rl = readline.createInterface({ input: process.stdin });
const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\n");

rl.on("line", (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    return send({
      id: msg.id,
      result: {
        protocolVersion: 1,
        agentInfo: { name: "minimal-acp", version: "0.1.0" },
        agentCapabilities: { promptCapabilities: { image: false } },
      },
    });
  }
  if (msg.method === "session/new") {
    return send({ id: msg.id, result: { sessionId: crypto.randomUUID(), configOptions: [] } });
  }
  if (msg.method === "session/list") {
    return send({ id: msg.id, result: { sessions: [] } });
  }
  if (msg.method === "session/prompt") {
    const text = (msg.params?.prompt || []).map((p) => p.text || "").join("\n");
    send({
      method: "session/update",
      params: {
        sessionId: msg.params.sessionId,
        update: {
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: `Echo: ${text}` },
        },
      },
    });
    return send({ id: msg.id, result: { stopReason: "end_turn" } });
  }
});
```
