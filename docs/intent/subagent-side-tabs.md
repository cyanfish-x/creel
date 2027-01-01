# Creel 右栏子 Agent 会话观察视图

适用 Windows 桌面端（Codex、ZCode Desktop、Antigravity） | 2027-01-01 协议核验基线 | CLI 协议升级或新增适配器时重评

## 目标与边界

主会话派发子 Agent 后，用户无需离开主对话即可在右侧共享面板新开标签页，按主会话相同的视觉与交互逻辑**流式观察**子 Agent 的完整工作过程（任务指令、思考、工具调用、命令输出、文件 Diff 与回复）及历史回放。

- **右栏标签模型**：在 [dock.ts](../../src/dock.ts) 注册 `kind: "subagent"`，作用域为 `scope: "chat"`（归属当前父会话，切换父会话只切换可见子标签组，不进 `+` 启动器 `TAB_REGISTRY`）。同一父会话按 `(agent, childId)` 去重，重复打开仅激活已有标签；纯内存态，不跨重启恢复。
- **渲染复用**：从 [main.tsx](../../src/main.tsx) 抽取轻量 `<TurnStream>` 复用 [Reply.tsx](../../src/Reply.tsx)，主会话与右栏子 Agent 视图共用同一套 Markdown、工具折叠、文件预览与 Diff 跳转逻辑，不另写第二套对话渲染器。
- **严格只读与审批上浮**：参考 `zai-org/ZCode` 桌面端（`docs/subagent-session-side-tabs.md`），右栏子标签页不提供输入框，禁止发消息、重试、分叉、停止与子窗直接审批；跨轮待审批项继续统一在主会话原轮次处理，子标签页顶栏在等待审批时提供「前往主对话处理」跳转入口。
- **防污染底线**：
  1. 子会话原始增量事件与主会话 `runtime-session-event` 物理隔离，绝不写入父会话轮次或刷新父会话活跃时间；
  2. 冷读或订阅子会话绝不把子会话写入主会话列表、搜索索引或历史缓存；
  3. 后端发送/续聊入口拒绝任何子会话 ID，不单靠前端隐藏输入框。

## 协议实测依据（2027-01-01 只读核验）

| 助手与实测版本 | 实时流通道 | 历史 / 首帧回补通道 | 关键约束 |
| --- | --- | --- | --- |
| Codex `0.180.0` | 父 stdio 同管道原生推送（按 `threadId` 命中子线程） | `thread/read({ threadId, includeTurns: true })` | 子线程首轮可能无 `userMessage` 项，任务提示词位于 `thread.preview`；`inProgress` 轮次不标为 `completed` |
| ZCode Desktop `4.2.4`（`zcode.cjs`） | 托管连接调 `v4/conversation/subscribe`（`topic: "conversation/<childSessionId>"`、`connectionId`、`clientMode: "desktop-continuous"`）接收 `v4/conversation/frame`，关闭标签调 `v4/conversation/unsubscribe` | 已结束直接走只读 `session/messages({ sessionId: childSessionId, direction: "forward" })` | `session/messages` 零冷恢复开销且 100% 复用 `zcode/transcript.rs::replay`；V4 帧需兼容 `complete` 与分片 `chunk` 重组及 `snapshot`/`delta` |
| Antigravity `1.6.7` | 协议无推送，改为只读增量读取本地 `brain/<conversationId>/.system_generated/logs/transcript.jsonl` | 已结束走 `session/load(childConversationId)` 或直接解析同一 `transcript.jsonl` | 活跃期严禁并发调用 `session/load`（会误报 `failed`）；[agy_subagents.rs](../../src-tauri/src/agent/agy_subagents.rs) 在无歧义时及时关联并透传 `conversationId` 到 `subAgent.threadId` |
| 自定义外部 ACP | 无标准子会话协议 | 无 | 缺 `childId` 时不展示查看入口，不创建空标签 |

## 通信契约

### 桌面命令与事件

- **命令 `subagent_open`**：传入 `{ agent, project, parentChatId, parentNativeId?, childId, source?, path?, active? }`。
  - 返回 `{ subscriptionId, live, status, model?, effort?, turns, seq, notice? }`。
  - 若目标子会话已结束，返回完整快照且 `live: false`（无需维持订阅）；若运行中，返回当前投影/首帧快照并在后端登记按需订阅，通过 Tauri 事件 `runtime-subagent-event`（仅发往 `main` 视图）推送增量。
- **命令 `subagent_close`**：传入 `{ subscriptionId }`，释放对应订阅（ZCode 同步发送 `v4/conversation/unsubscribe`，Agy 停止文件监听任务，Codex 移除观察者注册）。
- **事件 `runtime-subagent-event`**：携带 `{ subscriptionId, seq, kind, payload }`：
  - `kind: "snapshot"`：全量替换 `{ turns, status, live, model?, effort?, notice? }`（用于 ZCode V4 快照、重同步或 Agy 增量刷新）；
  - `kind: "event"`：复用现有单事件归并格式（`turnStarted` / `delta` / `activity` / `messageId`+`snapshot` / `turnFinished`），前端复用 `chat.ts` 归并逻辑更新子 `turns`；
  - `kind: "status"`：更新 `{ status, live, notice? }`。

### 入口与交互细节

- **概览面板**：[OverviewPopover.tsx](../../src/OverviewPopover.tsx) 中有 `subAgent.threadId` 的子 Agent 行可直接点击打开或通过「查看过程」打开右栏标签。
- **对话内卡片**：[Reply.tsx](../../src/Reply.tsx) 中有 `subAgent.threadId` 的 `subAgent` 活动行提供一键打开右栏标签入口。
- **状态同步**：右栏子标签顶部展示子 Agent 标题、实时状态/耗时、模型/档位、手动刷新按钮和「定位到主对话」按钮；父会话该任务存在未决审批时顶部显示跳转提示。

## 分阶段交付与实现现状

| 阶段 | 状态 | 范围与实测证据 |
| --- | --- | --- |
| M1 文档 | 已完成 | 本设计文档与 [docs/index.md](../index.md) 登记 |
| M2 公共链路 + Codex | 已完成 | [subagent_hub.rs](../../src-tauri/src/runtime/subagent_hub.rs)、[codex_runtime/managed.rs](../../src-tauri/src/agent/codex_runtime/managed.rs)、[history.rs](../../src-tauri/src/agent/history.rs)（`load_codex_subagent`）、[main.rs](../../src-tauri/src/main.rs)（`subagent_open`/`subagent_close` 与发送入口只读守卫）；前端 [subagent.ts](../../src/subagent.ts)、[TurnStream.tsx](../../src/TurnStream.tsx)、[SubAgentTab.tsx](../../src/SubAgentTab.tsx)、[dock.ts](../../src/dock.ts)、[DockPanel.tsx](../../src/DockPanel.tsx)、[OverviewPopover.tsx](../../src/OverviewPopover.tsx) 与 [Reply.tsx](../../src/Reply.tsx) |
| M3 ZCode | 已完成 | [zcode/v4_subagent.rs](../../src-tauri/src/agent/zcode/v4_subagent.rs)、[zcode/managed.rs](../../src-tauri/src/agent/zcode/managed.rs)（复用父托管连接 `v4/conversation/subscribe`/`unsubscribe` + 分片重组）与 [zcode.rs](../../src-tauri/src/agent/zcode.rs)（已结束只读 `session/messages` 回退） |
| M4 Antigravity | 已完成 | [agy_subagents.rs](../../src-tauri/src/agent/agy_subagents.rs)（`Tracker` 与 `Evidence::replay` 透传 `conversationId`，本地 `transcript.jsonl` 解析）与 [main.rs](../../src-tauri/src/main.rs) 活跃期 700ms 文件变更 tail 及终态 `session/load` 回退 |
| 验收 | 已完成 | 2027-01-01 `bun run verify`（`tsc` + 271 前端用例 + 224 Rust 用例）与独立后台 Tauri 窗口 `bun run test:desktop`（含概览点击直开右栏标签、模拟 Codex 子线程流式追加与终态切换、只读无输入框及关闭清理，零控制台报错）均通过；真实账户下 ZCode V4 运行中实时流与 Agy 活跃期日志 tail 待后续带真实额度场景补充复核 |
