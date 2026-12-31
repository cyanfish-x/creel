# 原生 CLI 接入实测

2026-12-21，Windows，Node.js 22.20.0。测试对象是本机 CLI，未接入 [HTML 原型](../prototype/index.html)。两套进程可并行处理独立的真实请求。结论只覆盖本次版本和账户。

## Codex 消息展示（2026-12-26）

同一条回答在本机 rollout 中以 XML 形式附带记忆引用，实际调用 `thread/read` 时正文已经去掉引用，来源位于 `agentMessage.memoryCitation.entries`。实时完成事件与历史回放共用字段提取，前端仅对 Codex 消息兼容完整的文本尾注。浏览器操作结束标记独占一条助手消息，展示为过程记录，不改变前序工具的成功或失败状态。

升级 CLI 后，若引用缺失或重复，先对照 `thread/read` 与 `item/completed` 的实际字段，再检查 Markdown。历史字段已在桌面回放验证，实时字段以离线协议用例覆盖。

## 复测方法

在临时目录创建只含随机测试码的 sample.txt。用 Node 子进程通过标准输入输出逐行收发 JSON-RPC，stderr 单独处理。两端使用相同目录，各自只接收任务指令，不传另一方输出。每次新起客户端进程，保存自己的原生会话 ID。实测工具调用均限定在测试任务，权限请求只拒绝。真实提示会消耗账户用量，并可能在 CLI 留下测试历史。

| 步骤 | Codex CLI 0.179.0 | Antigravity CLI 1.6.1 |
| --- | --- | --- |
| 发现 | PATH 中优先找到 npm 启动器，另有桌面版 exe。本次用 Node 运行 npm 包入口，等价命令为 codex app-server --stdio | PATH 未命中，使用 %LOCALAPPDATA% 下 agy/bin/agy.exe acp。未修改 PATH |
| 握手 | initialize → initialized。account/read 返回 chatgpt、plus，account/rateLimits/read 返回数据 | initialize 协议版本 1 → session/new，传绝对 cwd 与空 mcpServers。未重新登录即完成真实请求。未确认具体扣费账户或套餐 |
| 读取 sample.txt | thread/start 指定 read-only、on-request，turn/start 后有 item/agentMessage/delta、item/commandExecution/outputDelta 和 turn/completed | session/prompt 后收到 tool_call、tool_call_update、agent_message_chunk，响应 end_turn |
| 核对结果 | 前置说明和最终答案都产生增量，最终得到 PINE-738 | 正文得到 PINE-738。还收到 available_commands_update、usage_update 和 agent_thought_chunk 类型事件 |
| 重启、查找、续聊 | thread/list 命中该 ID，thread/resume 返回已有轮次 | session/list 命中该 ID，session/load 通过 session/update 回放，能看到旧答案 |
| 不提供原码，要求不用工具复述 | 返回 PINE-738 | 返回 PINE-738 |
| 要求执行 echo CREEL，拒绝审批 | read-only、untrusted 下收到 item/commandExecution/requestApproval，回复 decline，收到 serverRequest/resolved。正文反馈被拒绝，轮次仍 completed | 收到 session/request_permission，返回 cancelled，随后 end_turn，无新增正文 |
| 打断计数任务，另发只回复 OK | 等 turn/started 后调用 turn/interrupt，收到 interrupted，再发返回 OK | 发出 session/prompt 约 600 ms 后通知 session/cancel，原请求返回 cancelled，再发返回 OK |

**停止竞态**。一次在 turn/start 响应后立即发 turn/interrupt，得到 -32600 和 no active turn to interrupt。改为监听匹配的 turn/started 再中断后通过。发请求前就要监听事件，用户提前点击停止时记录意图，轮次已结束就清除，不能误停下一轮。600 ms 仅是试验时机，不应写成产品延时。

## 模型与原生配置

- Codex 的 model/list 返回 9 项。gpt-6.3-astra 暴露 low、medium、high、xhigh、max、ultra、persistent，gpt-6.2-sol 暴露前六项。本次在 turn/start 指定 gpt-6.2-sol 和 medium，收到 OK。thread/read 的最后一轮没有 model 和 effort 字段，重新启动并 thread/resume 后在响应顶层读回 model 和 reasoningEffort。未逐档验证特殊模式。
- Agy 的 models.availableModels 有 23 项，configOptions 中 model 有 8 项，另有 thought_level 和 mode。以会话配置为选择依据，不拼接两份列表。session/set_config_option 将 thought_level 从 high 改为 medium 再恢复，收到回执。切 gemini-4-neon → gemini-4-carbon → gemini-4-neon 时可选档位为 4 → 3 → 4。验证了配置回读，未在 Carbon 上发生成请求。
- Codex 的 skills/list 返回 74 项、mcpServerStatus/list 返回 4 项。枚举成功不能证明工具均可执行。收到 configWarning 和 deprecationNotice 等事件，未逐项解析。Agy 声明支持图片、音频和嵌入上下文，未实发附件。

## 尚未覆盖

授权通过及写入 Diff、官方 Antigravity Desktop UI 热刷新与同会话并发双写、同一提供方多会话并行、意外崩溃后恢复、原生规则实际生效、MCP 与 Skills 执行、会员额度归属与扣减。下一次验证在一次性 Git 仓库只修改一个哨兵文件，对照审批前后工作区和 git diff，分别记录拒绝与允许结果。不得修改真实项目来验证权限。

协议依据见 [Codex App Server](https://developers.openai.com/codex/app-server/)、[Antigravity ACP](https://antigravity.google/docs/cli/acp/) 和 [ACP 会话加载](https://agentclientprotocol.com/protocol/session-setup)。升级时重跑表内场景，比较能力字段、事件顺序与最终结果，样本不保存令牌、用户路径或私有提示。

## 桌面端回归

适用：Windows x64、M1、上述 CLI 版本 | 性质：本机观察 | 重评：改动分帧、恢复或取消流程时

在 WebView2 开发窗口分别给两个 Agent 不同测试码，切换会话后确认内容不串流。第二轮不提供码，要求复述，各自只回传本会话的码一次。再分别在生成中停止，两边均显示已停止。退出开发服务器后运行 Release EXE，两个新会话并发发送并分别收到了正确测试码。该测试未评估长历史、冷启动和内存上限。

复测时检查前端会话归属、[Rust 适配器](../src-tauri/src/agent.rs)与原生端三处，尤其注意 ACP 加载期回放。上下文窗口与助手额度现已接入界面，详见下方实测记录。

### 模型选择与流式渲染回归

Windows x64 开发窗口，临时空目录。Codex 列出 9 个模型，从 GPT-6.3-Astra 切换到 GPT-6.2-Sol，档位由 7 变为 6。Antigravity 列出 8 个会话模型，从 Gemini Neon 切换到 Gemini Carbon，档位由 4 变为 3。两边均选择中档并实际发送，第二轮只要求复述，各自返回对应测试码。Codex 的表格右对齐、加粗和行内代码在 WebView2 中实测。该结果只覆盖当时账户和所选模型，不能据此推断所有档位可用。

命令输出展开、拒绝提示、无档位模型、配置失败回退和停止后再发用模拟 CLI 在同一桌面程序复测，未执行真实文件操作。

### 流式输出与后台会话回归

2026-12-22，Windows x64，Codex CLI 0.179.0、Antigravity CLI 1.6.1。Release 桌面窗口在临时目录读取同一个测试文件。Codex 展开命令可见实际命令、测试码和退出码 0，Markdown 表格共 20 行。Antigravity 展示文件读取记录并按要求附加前缀返回测试码，续发后停止，窗口从停止中切到已停止。两次后台完成均显示未读，进入对应会话后清除。上滚后切换会话再返回仍能使用回到底部按钮。最后一次构建后在 Codex 生成时停止，收到已停止，再在同一会话续发，返回 OK，前一轮保留停止状态。

### 原生会话列表与只读加载实测

2026-12-22，Windows x64，Codex CLI 0.179.0、Antigravity CLI 1.6.1，全程只读未发送提示。

- **列表**：Codex `thread/list` 总计约 351 ms（`init` 161 ms + `list` 150 ms），默认返回 25 条并带 `nextCursor`；含 `id`、`cwd`、`name`（14/25）、`preview`（25/25）、Unix 秒时间戳（`createdAt`/`updatedAt`/`recencyAt`）、`model`、`reasoningEffort`、`originator`。Agy `session/list` 总计约 2200 ms（`init` 156 ms + `list` 1913 ms），返回全量 11 条且无分页；仅含 `sessionId`、`cwd`、`title`、ISO-8601 UTC `updatedAt`。前端需并发拉取，Codex 先出结果再补 Agy。
- **读取历史**：Codex `thread/resume` 在线程被其他进程占用时报 `-32600: thread ... already has an active writer`，而 `thread/list` 中 `status.type` 仍显示 `notLoaded` 无法预判；改用 `thread/read({ threadId, includeTurns: true })` 约 151 ms 即可绕过写锁返回完整 `thread.turns[]`（部分轮次 `startedAt`/`completedAt` 可能为 `null`，需回退到 `items[].startedAtMs`/`completedAtMs` 与 `durationMs`）。Agy `session/load` 单次约 19 ms，返回 `configOptions` 并按时间序通过 `session/update` 回放 `user_message_chunk`、`tool_call`（已带完整状态与输出）、`agent_thought_chunk` 和 `agent_message_chunk`，但这些回放事件均不含时间戳；当前在轮次数量严格一致时从本地 `~/.gemini/{antigravity-cli,antigravity}/brain/<sessionId>/.system_generated/logs/transcript.jsonl` 的 `created_at` 回填每轮 `started`/`ended`。
- **全文搜索**：Codex `thread/search` 可用，必须传 `searchTerm` 并在 `initialize` 中声明 `capabilities: { experimentalApi: true }`，实测约 1146 ms，返回 `{ data: [{ thread, snippet }], nextCursor, backwardsCursor }`（`thread/list` 的 `searchTerm` 仅匹配标题）。因依赖 `experimentalApi`，升级 Codex CLI 后需复核字段与可用性。Agy ACP 未暴露 `search` RPC；实测在单条连接内顺序 `session/load` 全部 11 条会话总耗时 203 ms（平均 18 ms/条），可用于纯内存文本缓存搜索。

### 上下文与额度实测

2026-12-22，Windows x64，Codex CLI 0.179.0、Antigravity CLI 1.6.1，一次性临时目录最小请求（仅回复 `OK`）。

- **Codex 额度**：`account/rateLimits/read` 返回 `rateLimits` 与 `rateLimitsByLimitId`（含 `primary` 300m / `secondary` 10080m、`usedPercent`、`resetsAt`、`planType`）；轮次中也会推送 `account/rateLimits/updated`。
- **Codex 上下文**：轮次中推送 `thread/tokenUsage/updated`，含 `tokenUsage.last`、`tokenUsage.total` 与 `modelContextWindow`（实测 `258400`）；`thread/read(includeTurns: true)` 顶层和轮次均**不含** token 占用。前端取 `last.totalTokens` 作为当前窗口占用。
- **Agy 额度**：只读子命令 `agy usage --json` 返回 `command.data.groups[]`（`Gemini Models` / `Claude and GPT models`），每组含 `5h` 和 `weekly` bucket（`remaining_fraction`、可选 `reset_time`、`description`）。未使用过的分组 `reset_time` 为空。
- **Agy 上下文**：`initialize` 声明 `_meta.antigravity.turnUsage: true`；轮次中先后收到初始 `{"sessionUpdate":"usage_update","used":0,"size":1048576}` 与真实 `{"sessionUpdate":"usage_update","used":16692,"size":1048576,"_meta":{"antigravity":{"turnUsage":{...}}}}`。
- **细粒度拆解**：两端均不暴露 `Instructions and tools` 与 `Conversation` 的独立占比，界面仅展示协议真实返回的已用/总量、缓存/输入/输出/推理细分与压缩标记。

### 图片输入实测

2026-12-23，Windows x64，Codex CLI 0.179.0、Antigravity CLI 1.6.3，一次性临时目录与 64×64 纯色 PNG 测试图。

- **能力声明**：Codex `model/list` 返回的 9 个模型均包含 `inputModalities: ["text", "image"]`（`gpt-6.3-astra` 额外含 `"audio"`）。Agy `initialize` 返回 `agentCapabilities.promptCapabilities: { image: true, audio: true, embeddedContext: true }`。
- **Codex `localImage`**：`turn/start` 支持 `{ "type": "localImage", "path": "<absPath>" }`（也接受 `detail` 可选字段与 `image` URL/fileId 变体）。默认 `read-only` 沙箱下可直接读取 `cwd` 外部路径，普通 Windows 路径与 `\\?\` verbatim 路径均成功识别颜色；**支持纯图片（无 `text` 项）**。删掉原图后 `thread/read(includeTurns: true)` 仍原样返回原始 `localImage.path`，说明 Codex 不保存图片副本，因此持久化附件不能放可清理缓存目录，应存 `app_data_dir/attachments/`。
- **Agy `image`**：`session/prompt` 仅传 `uri` 或空 `data` + `uri` 均报 `-32602: Invalid prompt: prompt[0]: image: data is required`，必须传标准 `{ "type": "image", "mimeType": "image/png", "data": "<base64>" }`；**支持纯图片（无 `text` 项）**。Agy 收到后会内部写入 `.user_uploaded/`，但 `session/load` 回放 `user_message_chunk` 时**不吐回 Base64，也完全省略图片块**，仅回放文本。因此 Creel 需维护本地轻量索引（`app_data_dir/attachments/index.json`）以支持跨重启历史气泡回显。

### 子 Agent 与后台命令等待实测

2026-12-24，Windows x64，Codex CLI 0.180.0、Antigravity CLI 1.6.4，一次性临时目录最小任务，并在主轮次终态后继续监听 15 秒观察异步推送。4 组场景 `postDoneEvents` 均为 0。

- **Codex 子 Agent**：主线程先发 `subAgentActivity`（`kind: "started"`、`agentThreadId`、`agentPath`、`model`、`reasoningEffort`），**同一条 stdio 管道随后混入子线程的完整通知流**（含子线程自己的 `agentMessage` 和 `turn/completed`）；主线程等待时发 `collabAgentToolCall`（`tool: "wait"`，实测 `receiverThreadIds: []`、`agentsStates: {}`）；最后发 `subAgentActivity`（`kind: "completed"`）和主线程 `turn/completed`。适配器须按 `threadId` 将子线程事件分流到对应子 Agent 卡片，严禁让子线程 `turn/completed` 提前结束主轮次或混入主回复。
- **Codex 后台命令**：2026-12-24 实测（Codex CLI 0.180.0）中 5.2 秒长命令正常推送 `item/commandExecution/outputDelta` 与退出码。2026-12-26 复测（本机 PATH `D:\Programs\nodejs\codex.ps1`，Codex CLI 0.179.0，一次性临时目录）确认 7 ms 前台命令 `echo FG-CODEX-OK` 与 3.0 s 命令 `Start-Sleep -Seconds 3` 均返回 `source: "unifiedExecStartup"` 与 `processId`，且 `CommandExecutionThreadItem` Schema 不含 `background`/`isDaemon` 字段；因此不得将 `unifiedExecStartup` 视为后台命令。当前前后端统一仅将 `source: "unifiedExecInteraction"`、`sleep`、`subAgent` 与 `collabAgentToolCall(wait)` 纳入后台任务；未覆盖 `item/commandExecution/terminalInteraction` 轮询实测样本（若未来发现 `unifiedExecInteraction` 与原 `unifiedExecStartup` 使用不同 `id`，再评估是否按 `processId` 关联）。
- **Agy 子 Agent**：发 `tool_call`（`name: "invoke_subagent"`、`kind: "other"`、`rawInput: { Role, TypeName, Prompt }`），**58 ms 后即发 `tool_call_update`（`status: "completed"`）**，此后至主回复一次性吐出结果（约 18 秒）无任何子 Agent 内部进度事件。适配器把 `invoke_subagent` 的 `completed` 映射为 `dispatched`（已派发、等待回报），2026-12-31 实测 ACP 回放不含创建和管理工具的输出。实时与历史通过本地 transcript 的同轮角色和提示词关联创建结果，按子会话 ID 核对终止成功回执和完整活跃列表。普通消息不代表退出。日志缺失、同批创建多个子任务或关联有歧义时保留原状态，实时由主轮结束兜底。若 ACP 后续直接提供子会话 ID 和终态，优先使用协议事件。
- **Agy 后台命令**：发 `tool_call`（`name: "run_command"`、`kind: "execute"`、`args/rawInput: { CommandLine, IsDaemon, WaitMsBeforeAsync, NotificationTimeoutSeconds?, toolSummary }`）。2026-12-26 复测（Antigravity CLI 1.6.4）确认 `IsDaemon` 布尔字段会在 `args` 与 `rawInput` 同步透传；而在 `WaitMsBeforeAsync: 500`（无论 `IsDaemon: false` 还是 `IsDaemon: true` 的 2 s 短命令）下，`agy acp` 均保持 `tool_call_update` 为 `in_progress` 直至命令退出后才返回 `completed` 与 `rawOutput: { output, exit_code }`。适配器仅按显式后台标志（`IsDaemon: true`，或通用 ACP 的 `run_in_background: true` / `background: true`）标记 `background: true`，不把 `WaitMsBeforeAsync` 作为后台判据。
- **Agy 活跃会话并发 `session/load` 误报 `failed`（2026-12-26 实测）**：在 `agy acp` 1.6.4 上对仍在运行后台 `run_command` 的活跃会话另起进程调用 `session/load`，回放会把该运行中的 `tool_call` 上报为 `status: "failed"` 并紧跟等待文案（原进程最终完成时仍为 `completed` / `exit_code: 0`）。若命令在 `in_progress` 阶段收到 `session/cancel`，实时与回放都会变为 `failed`（`exit_code: 1`）；若命令完成后在最终总结阶段收到 `session/cancel`，则保持 `completed`。因此前后端在会话活跃期间均必须拦截 `load_session`，防止脏回放覆盖实时状态或污染 `history_cache`。

### 旧版 CLI 登录与安装/更新实测

2026-12-24，Windows x64，Antigravity CLI 1.5.15（升级前）、1.6.4（升级后），Codex CLI 0.180.0。

- **Agy 1.5.15**：`agy login --status` 与 `agy login` 均以退出码 `2` 退出，stderr 首行为 `Error: unexpected argument "login".`、末行为 `Prompts are read only from -p/--print, -i/--prompt-interactive, or stdin...`。探测与登录流程须按逐行文本识别 `login_unsupported`，不可仅看末行或把非零退出一律归为未登录。
- **Agy 一键更新**：`agy update` 在无黑框管道模式下会实时输出进度文本（如 `Downloading update...`），Creel 通过固定高度全量滚动日志框展示（支持 `\r` 原地刷新、ANSI 清理与缩进保留）。
- **官方安装脚本与代理**：双端 Windows 官方脚本分别为 `irm https://chatgpt.com/codex/install.ps1 | iex` 与 `irm https://antigravity.google/cli/install.ps1 | iex`（Codex 兜底附带 `npm install -g @openai/codex`）。PowerShell 5.1 的 `irm` 不原生支持 `socks5://` 代理，开启代理时仅注入子进程并保护 `localhost,127.0.0.1,::1`；安装完成后通过 `.NET Environment` API（UTF-8）回读用户与系统 `PATH` 以规避旧进程环境与非 UTF-8 用户名路径损坏。

### 步骤清单（Plan / update_steps）实测

2026-12-25，Windows x64，Codex CLI 0.179.0、Antigravity CLI 1.6.4。全程只读未发送提示。

- **Codex 步骤清单**：本机 `codex app-server generate-json-schema` 确认实时推送 `turn/plan/updated`（`TurnPlanUpdatedNotification`），字段为 `threadId`、`turnId`、可选 `explanation` 与 `plan: [{ step, status }]`，状态枚举为 `pending`、`inProgress`、`completed`，语义为整表快照覆盖。另一通知 `item/plan/delta` 与 `ThreadItem.plan`（`PlanThreadItem`）属于 Plan 模式文档正文流，并非步骤清单。历史查询 `thread/read(includeTurns: true)` 的 `Turn` schema **不含**步骤清单字段，因此历史轮次不回放 Codex 步骤清单。
- **Agy 步骤清单**：通过 `agy acp` 对已有含 `update_steps` 的会话执行只读 `session/load`，回放事件为 `sessionUpdate: "tool_call"`（非独立 `sessionUpdate: "plan"`），含 `toolCallId`、`name: "update_steps"`、`kind: "other"`、`rawInput: { steps: [{ title, status }] }`（与 `args` 同步）。状态值为 `pending`、`in_progress`、`completed`、`skipped`、`failed`，语义同为整表快照覆盖。因走 `tool_call` 通道，历史回放可逐次取最新快照；适配器需按 `toolCallId` 拦截后续无 `name`/`steps` 的 `tool_call_update`，避免在工具时间线里渲染空行。

升级时用本机 `codex app-server generate-json-schema --out <临时目录>` 对照 v2 的 ItemStartedNotification、ItemCompletedNotification 和增量字段。2026-12-25 核对本机 Codex `ReasoningThreadItem` 含 `id`、`summary: string[]`、`content: string[]`（无 `durationMs`/`text`），增量含 `summaryPartAdded`、`summaryTextDelta`、`textDelta`；适配器已按 `kind: "reasoning"` 归一化实时流与历史回放（摘要优先、双通道隔离，无文本不渲染空块）。思考事件、断流、同类工具聚合与正文快照纠正另有离线测试。没有收到思考事件时保持生成中，不以等待时间推断思考。

### CLI 安装渠道与更新

自动发现和手动选择都按最终程序判断安装渠道和更新方式。Codex Desktop 和 ZCode Desktop 由桌面端管理，Creel 不触发客户端升级，也不替换运行中的进程。Codex 的 Programs/OpenAI/Codex/bin 属于独立安装。仅完整 npm 布局使用 npm 清单和指定版本更新，其他路径沿用原渠道。Agy 可自行查新，缺少目标版本时仍须核对更新前后路径。

Windows 商店版 Codex 26.1218.6710.0 的 app/resources/codex.exe 与本机解包副本 SHA-256 相同，直接启动包内程序被系统拒绝。解析时从当前用户注册包读取文件长度与前 4096 字节，优先选择匹配的解包副本，跳过文件头异常或节数据被截断的候选。没有匹配时按修改时间兜底。此匹配只用于选版本，不能验证文件完整性。包身份、目录或可执行格式改变时重测。

手动选择桌面端程序可跟随桌面端或固定文件。原有散列目录路径默认跟随桌面端，不受 PATH 新增 CLI 影响。明确固定时在 cliPaths.codex 中保存 fixed: 前缀，文件失效时提示重新定位。普通手动路径保持固定。

### Antigravity 桌面端与 CLI 依赖

Windows 桌面端 2.43.1 的安装目录未发现 agy.exe，language_server.exe --help 未列出 ACP 入口。Creel 使用独立的 agy acp 访问两种会话来源。自动查找 CLI 失败时，默认目录下的 Antigravity.exe 仅用于提示补装，不能证明可对话。若官方提供内置 ACP 入口，再复测登录、续聊和更新归属。agy update 可能超过缓存清单版本，复检需保持路径一致，允许更高的三段数字版本。

### Antigravity 桌面端目录写入与隔离实测

2026-12-26，Windows x64，Antigravity CLI 1.6.4、Codex CLI 0.179.0，在官方 `Antigravity.exe`（含 `language_server`）与 Codex Desktop（内嵌路径 `%LOCALAPPDATA%\OpenAI\Codex\bin\<hash>\codex.exe`）均处于运行状态时，使用一次性临时空目录执行探针测试。

- **双目录物理隔离与规模**：`agy acp --app-data-dir antigravity`（桌面端目录）返回 98 条会话，`agy acp --app-data-dir antigravity-cli`（CLI 目录）返回 40 条会话；两套目录顺序拉取耗时约 6.9~8.8 s。两目录下均存在独立的 `conversations/`、`brain/`、`conversation_summaries.db`、`daemon/` 与 `builtin/skills/`，彼此默认不互通。
- **桌面端运行中新建与写入**：在 `Antigravity.exe` 运行期间，通过 `agy acp --app-data-dir antigravity` 执行 `session/new` 与 `session/prompt` 正常完成（`stopReason: "end_turn"`，零 stderr 报错，耗时约 9.0 s，未触发数据库锁冲突）。新会话落盘至 `~/.gemini/antigravity/conversations/<id>.db`（SQLite WAL）、`~/.gemini/antigravity/brain/<id>/` 并刷新 `conversation_summaries.db-wal`；`antigravity-cli` 目录下无任何写入。
- **新进程列表可见性与跨进程续聊**：新启动的 `agy acp --app-data-dir antigravity` 在 `session/list` 中立即检索到该会话（含自动生成标题），而 `antigravity-cli` 的 `session/list` 中不可见；随后以新进程执行 `session/load`（回放 3 条 update）+ 第二轮 `session/prompt` 要求不提供原码复述，准确复述测试码（耗时约 8.7 s，零 stderr 报错）。`Antigravity.exe` 进程全程稳定运行。
- **官方桌面端 UI 热刷新观察**：实测在未重启官方 Antigravity Desktop 时，在桌面端搜索框检索新写入的测试码（`CREEL-PROBE-842`）返回「未找到结果」，说明官方桌面端 UI **不会自动热刷新**由外部 `agy acp --app-data-dir antigravity` 写入的新会话（需要桌面端重载/重启后才可见）。
- **仍未验证的边界**：官方 Antigravity Desktop UI 与 Creel **同时打开并并发写入同一条会话**时的锁/覆盖行为。因此在设计上将桌面端数据作为独立 Profile（`agy_desktop`）显式标记，默认允许续聊并支持按需新建，同时通过来源角标提醒用户该会话归属桌面端目录。

### 2026-12-26 无项目历史回放

- Codex 桌面端定时任务经 `thread/read` 返回同轮的 `functionCallOutput(name=automation_run)` 和 `agentMessage`。仅有该任务标记时提取 heartbeat 的 message，普通轮次保留原文。实测 8 次通知均有正文。
- Antigravity CLI 的 `session/load` 在一次缺回复的会话中只回放了用户、助手、用户三条消息。原生库另有系统通知，协议未返回，无法确定该轮停止原因。仅提示历史缺少回复。若 ACP 后续提供明确终态，优先展示协议原因。
- 2026-12-27 复核本机 heartbeat 指令，NOTIFY 允许前置正文，DONT_NOTIFY 的状态说明只在展开后展示。缺少有效决策或消息的协议片段保留为可见文本。
- ACP 回放以最后记录的步骤与子代理状态为准。结束回放本身不提供成功证据，末尾缺少助手正文时提示未记录最终回复。若将来协议提供终态或消息阶段，优先按协议判定。

## Antigravity ACP 单进程复用与冷启动配置缺失实测（2026-12-29）

Windows x64，Antigravity CLI 1.6.5，只读协议探针（未发送 `session/prompt`）。

- **冷启动 `loadCodeAssist: EOF` 负缓存与误报**：进程启动期请求 `daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist` 若遇代理/网络 `EOF`（本机代理在 5.00 s 处偶发断链），`agy` 会负缓存该失败并在 `session/new` 中仍返回 `sessionId`（约 10~14 s），但响应省略 `models` 与 `configOptions`；随后调用 `session/set_config_option(model)` 立即被负缓存拒绝并误报 `-32602: Unknown model ID: <id>`。同一进程一旦冷启动成功，后续连续请求稳定复用内存模型表与连接。
- **单进程顺序复用边界**：进程 `current_dir` 固定为临时目录，`initialize` 一次后顺序执行 `session/list`（首次启动后端约 3.7 s）→ `session/new(cwd=A)`（39 ms，完整 8 项模型）→ `session/set_config_option`（9 ms）→ `session/close`（1 ms）→ `session/new(cwd=B)`（56 ms，默认模型未受前会话污染）→ `session/load`（21 ms）。注意 `session/close` 返回后约 25~30 ms 仍可能到达迟到的 `available_commands_update` 通知，因此复用池采用单调递增 JSON-RPC `id` 且所有通知按 `params.sessionId` 过滤。
- **已接入与仍未覆盖**：内置 `agy` 的对话、模型目录、历史列表/加载/搜索缓存与分叉已接入空闲进程池（[acp_pool.rs](../src-tauri/src/agent/acp_pool.rs)）及发送前冷启动自愈重试；同进程并发多路复用（多个活跃轮次共享一条管道）未启用，多并发轮次由池按需另起独立进程隔离。自定义外部 ACP 暂不自动入池，以免不兼容 `session/close` 或依赖进程 `cwd` 的第三方实现。
- **`available_commands_update` 延迟实测（2026-12-31，Antigravity CLI 1.6.6）**：只读探针确认仅调用 `session/new` 时，首条 `available_commands_update`（33 项内置命令与本地 Skill）在冷启动后约 229 ms、热进程约 176 ms 到达；按目录探测流程连续执行 7 次 `session/set_config_option(model)`（总耗时约 108–126 ms）后，首条 `available_commands_update` 推迟至循环结束后 327–421 ms（距 `session/new` 453–545 ms）到达，且关闭会话后仍会补发多条旧 `sessionId` 的延迟通知。内置 `agy` 目录探测的兜底等待窗口已由 200 ms 调整为 2000 ms（命中当前 `sessionId` 即提前返回），同时 `AgyAdapter::is_catalog_stale` 将空 `commands` 判为过期以自愈历史缓存；自定义外部 ACP 仍维持 200 ms 短等待。

## 对话分叉（2026-12-27）

- Codex 0.180.0 的 `thread/fork.lastTurnId` 包含目标轮。用与历史展示相同的解析逻辑过滤空轮，再定位原生 ID，轮数不一致时拒绝。隔离 WebView2 中用两轮测试记录点击第一轮分叉，重新加载仅保留第一轮。
- Agy 1.6.4 在 ACP 初始化中声明 `sessionCapabilities.fork`。隔离空会话已实测跨进程 `session/new` → `session/fork` → `session/load`。仅在末轮开放，未验证带消息的历史截断。升级后若新增截止参数，先验证后续轮确实被排除再开放历史入口。

## ZCode Desktop 内置 CLI 探针（2026-12-28）

Windows，Desktop 4.2.1.11467，CLI 0.18.4，Node 22.22.0。以下是独立进程实测，尚未在 Creel 窗口中验证。桌面应用未主动退出。

- 以安装目录为根，子进程设置 `ZCODE_BUILTIN_PROVIDER_CONFIG_FILE` 指向 `resources/config/provider/zcode-builtin.json`，运行 `node resources/glm/zcode.cjs app-server --stdio --surface desktop`。缺配置时版本查询成功但服务启动失败。每行一个 JSON 对象，使用 id、method、params，直接调用 `runtime/capabilities`，`initialize` 返回 -32601。
- `session/list` 默认返回 50 条，limit 500 返回 217 条，216 个 sessionId 匹配桌面任务索引快照的 264 个 task_id 中的记录。不能推断所有桌面任务均可恢复。未激活的会话直接 `session/read` 返回 -32004。
- 临时目录的 workspacePath、workspaceKey 都取绝对目录路径，`session/create` 传 workspace 和 mode=plan。从 session.sessionId 取 ID。必须并行处理服务反向请求，`session/requestRuntimePreferences` 需要布尔字段 nativeSearchEnhancementsEnabled（探针取 false），不答约 15 秒超时。见到官方 MCP 鉴权和回复语言请求，未提供认证头，未验证 MCP。
- `session/subscribe` 传 sessionId 和 deliveryKind=desktop-continuous，再以 sessionId、content 调用 `session/send`。accepted 只代表受理。监听 `session/event` 的 type，model.streaming 的 payload.kind 区分 reasoning_delta 和 text_delta。等到 turn.completed，再用 session/read 核对 messages 中助手的 text 分段。推理命中测试码或达到固定事件数都不能提前断开，否则可能只留下中断记录。
- 在新进程中用原 workspace、sessionId 调用 `session/resume`，重新订阅，第二轮不提供测试码。两轮均收到 turn.completed，最终正文均命中。未发消息的空会话重启恢复曾报 project.session-lineage-invalid。默认 zai-api / GLM-5.4 对应本机 Z.ai Coding Plan 配置，未重新登录，未核实账单或其他登录方式。

### Creel 适配器验证

内置 ID 采用 `zcode-desktop`，保留自定义 ACP 的 `zcode` 名称。设置中定位 `ZCode.exe`，运行时使用 PATH 中的 Node.js。通过 `session/messages` 的 forward 方向可冷读文本历史，无需激活会话。

实测传入 plan 后回读仍为 build。适配器在发送前显式调用 `session/setMode` 并校验 `settings.permission.mode` 与选择一致，否则中止发送。按内置 CLI 的模式定义，变更前确认、自主模式、完全访问分别对应 build、guarded、yolo，缺省沿用 guarded。模型按 providerId 和 modelId 联合标识，GLM-5.4 的 `session/setModel` 还需传 options.reasoningLevel。可选项来自空会话的 settings.model.available。切换后回读确认。

运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml live_zcode_roundtrip -- --ignored` 会使用本机默认模型，消耗额度并创建原生测试会话。已验证自动定位、模型查询、流式正文、完成事件及重启进程后的列表和正文。隔离 Tauri 窗口验证了助手选择与切回，未连接真实账号。

### ZCode 0.18.4 的兼容边界

- 模型列表来自空会话，未找到等价的只读模型枚举方法。临时工作区创建后按 sessionId 查询列表返回 0 条，不能据此保证没有初始化成本。沿用现有模型缓存。若提供独立模型查询，优先切换，避免初始化 MCP。
- 会话列表只有 limit，没有游标。首批请求 512 条，满批时扩大窗口，达到 65536 条仍满批则明确报错。若上游增加游标，改用按页增量读取。
- 审批以 kind 区分 allow_once 和 deny，界面保留原始 optionId，interaction/requestPermission 回包只传 decision=allow 或 deny。实测只传 optionId 时允许一次也会报 Permission request failed。不要暴露项目永久授权。ZCode 0.18.4 对未决的 `interaction/requestPermission` 与 `interaction/requestUserInput` 启用了 `reannounceIntervalMs: 1000`（退避上限 10s，未见默认超时），每次重发更换外层 JSON-RPC `id` 但保持 `params.requestId` 不变；适配器按 `requestId` 去重并原地刷新回复用的外层 `id`，同时记录已答复/已结算的 `requestId` 以忽略在途滞留重发。发送已写入但仍未确认时收到停止，应绑定原生 ID 并发送 session/stop。
- 实测工具流包含 tool.updated 和 streamRecovery.updated，增量有时没有完整输入。终态使用 turn.started 的 messageId 作为 afterMessageId，向前读取本轮快照并与冷读历史共用分段转换。若读取失败或跨入下一轮，保留已有增量。
- 离线回放覆盖审批允许与拒绝、权限及推理档位回读失败、发送确认前停止、断流、跨轮事件、工具和正文纠正。真实模型测试核对正文增量、终态快照和重新加载的原生历史。独立 CLI 在临时目录验证了 build 模式下 Write 的单次审批，以及生成中停止后历史记录 model_request_cancelled。桌面退出后的认证和同会话双写仍未验证。

### ZCode 图片、技能、搜索与统计（CLI 0.18.4）

| 能力 | 协议证据与实现边界 |
| --- | --- |
| 图片 | 按模型 properties.inputFormat.supportsImage 校验。session/send 的 attachments 使用 kind=image、localPath 和 mimeType。传 type/path 或 content 时也会受理，但实测消息只有文本。正确字段下 GLM-5.4 识别出绿色，session/messages 用户消息含 file。Creel 自己发送的图片沿用本地附件记录。 |
| Skills | skills/referenceCatalog 传 workspace，取启用且路径为绝对 Markdown 文件的条目。项目 .zcode/skills 下的测试技能可枚举，提示词 /creel-probe 触发工具并返回技能中的测试码。由模型解释斜杠文本，未声明结构化调用。 |
| 搜索 | 未找到原生正文搜索。一次进程顺序冷读 229 个会话耗时约 19 秒，耗时随历史量变化。按 nativeId 和 updatedAt 复用本地缓存目录中的 zcode-index-v1.json，存储用户问题、助手正文和统计事件，不索引推理与工具输出。列表更新和对话结束后后台刷新，搜索和统计只读最近发布的快照。单条读取失败时保留上次结果并在下一次刷新重试，列表确认删除后才移除。清理缓存使在途刷新失效，未完成的单会话失效记录随索引保存，重启后重读。 |
| 统计 | 同一批历史含 14584 条有 tokens 的助手消息，均有时间和模型。按消息 info.tokens 计数，实测 total=19109、input=18888、output=221、cache.read=2432，缓存已在输入内。usage/stats 的 dailyModelUsage 只有按日模型总量，session/usage 缺少逐轮时间，不重复叠加。统计范围受 session/list 可见性限制。CLI 未发现套餐余量接口。 |

### ZCode Desktop 套餐用量

2026-12-31，Windows Desktop 4.2.1。启用的 `builtin:zai` 使用官方地址，实测 GET `https://api.z.ai/api/monitor/usage/quota/limit` 返回 5 小时、每周及 MCP 月度窗口，percentage 为已用百分比，nextResetTime 为毫秒。仅打开面板和手动刷新时查询，查询前后核对配置，不复用助手级磁盘缓存。仅处理官方来源的可读 Key 和明文 zcodejwttoken，不解密系统凭据。智谱和赠送余额路径参考 [Magpie](https://github.com/magpie-community/plugins/blob/main/packages/zcode/index.mjs)，未用真实账号验证。升级或凭据格式变化时复测。

升级后复测模型输入声明、附件回显、技能调用和 Token 字段口径。若新增原生搜索、增量历史或套餐接口，重新评估索引与用量来源。
