# 会话管理重构与可扩展 Agent 适配器架构

> 状态：M1 + M2 + M3 通用外部 ACP 已落地 | 适用：Creel 桌面端 | 配套文档：[本机协议实测](../protocol.md#antigravity-桌面端目录写入与隔离实测)、[外部 ACP 接入规范](../acp-extension.md)

## 1. 确认意图

- **目标**：
  1. 将 **Codex CLI**、**Codex Desktop**、**Antigravity CLI**、**Antigravity Desktop** 四个来源全部纳入 Creel 的显式管理，彻底消除数据落点不清与侧栏混杂问题。
  2. 理顺侧栏会话管理：保持纯粹的「项目 + 对话」两层结构，把各家无项目沙箱目录归入「对话」、过滤已删除的临时目录、刷新时与原生列表严格差集同步，并补齐单条归档、Codex 列表翻页与历史模型回填。
  3. 抽离 Creel 内部 `AgentAdapter` 抽象层与 `Capabilities`（能力声明）体系，消除前后端对 `"codex" | "agy"` 的硬编码。
  4. 复用标准 **ACP（Agent Client Protocol）** 作为通用外部接入协议，支持后续接入 **Zcode**、自研 Agent 以及社区桥接器。
- **用户**：同时使用多家 CLI / 桌面端 Agent 的开发者，以及希望用自定义/社区 Agent 接入 Creel 桌面的高级用户。
- **核心判断（为什么这样设计）**：
  - 现有 4 个管理对象并非 4 套独立协议，而是 **`Provider`（协议引擎）× `Profile / Source`（数据目录与来源通道）** 的二维正交组合；按此建模可避免逻辑复制，并天然兼容未来的多账号/多数据目录。
  - 前端 [chat.ts](../../src/chat.ts) 已经具备完整的内部归一化事件模型，内部抽象层只需在 Rust 与前端补齐 `AgentAdapter` Trait + `Capabilities` 注册表；对外则直接采用开放标准 ACP（JSON-RPC over stdio）而非发明私有插件 SDK，大幅降低社区接入与维护成本。
- **明确不做（Out of scope）**：
  - 不在 Creel 侧复制落盘聊天正文（正文继续以原生 CLI/存储为唯一信源）；
  - 不冒险物理删除原生 CLI/桌面端的会话文件（单条会话治理通过 Creel 本地轻量索引实现“隐藏/归档”）；
  - 不引入 Rust 动态库（`.dll`/`.so`）或 WASM 插件运行时，外部扩展一律采用进程隔离的 stdio ACP 协议；
  - 不改变现有桌面受限命令安全边界（前端不传任意本地路径或任意命令行）。

---

## 2. 核心领域模型

### 2.1 二维抽象：`Provider` × `Profile / Source`

| 概念 | 职责 | 当前示例 | 未来示例 |
| --- | --- | --- | --- |
| **Provider（协议适配器）** | 通信协议、事件归一化、模型/审批/历史/环境接口实现 | `codex`、`agy` | `zcode`、`acp`（通用外部 ACP） |
| **Profile / Source（实例与来源通道）** | 数据目录隔离、会话来源标识、新建落点、读写策略、统计归属 | `codex_cli`、`codex_desktop`、`agy_cli`、`agy_desktop` | 自定义 `CODEX_HOME`、用户注册的自定义 ACP Agent |

#### 当前四个来源的精确映射

| Source ID | Provider | 底层数据目录 / 判定依据 | 列表可见 | 新建支持 | 续聊写入策略 | 备注 |
| --- | --- | --- | --- | --- | --- | --- |
| `codex_cli` | `codex` | `$CODEX_HOME`（默认 `~/.codex`），`originator` 非 Desktop | 是 | 是（默认） | 可写；遇活跃写锁自动降级只读提示 | 与 Codex Desktop 共用底层存储 |
| `codex_desktop` | `codex` | `$CODEX_HOME`，`originator == "Codex Desktop"` | 是 | 否（由官方桌面端创建，Creel 新建记为 `creel`） | 未被桌面端占用时可续写；被占用时报 `SESSION_IN_USE` 只读 | 侧栏与统计均显式标明桌面端来源 |
| `agy_cli` | `agy` | `~/.gemini/antigravity-cli`（默认 `--app-data-dir antigravity-cli`） | 是 | 是（默认） | 可写 | 物理独立于桌面端目录 |
| `agy_desktop` | `agy` | `~/.gemini/antigravity`（`--app-data-dir antigravity`） | 是（可按来源筛选） | 可选（需显式选择目标 Profile） | **默认允许续聊**（已实测在 `Antigravity.exe` 运行时可安全新建与跨进程续聊，但官方桌面端 UI 不会自动热刷新显示外部写入的新会话） | 侧栏显示桌面端角标以明确数据落点 |

> **关键约束**：
> - `SessionSummary` 与前端 `Chat` 必须携带 `provider: string`、`source: string`（四源枚举或自定义 Profile ID）与可选 `readOnly?: boolean`；
> - Antigravity 的 `appDataDir` 不再仅存在 Rust 内存 `Store.agy_sources` 中，而是作为 `SessionSummary.source` 持久化在缓存和会话模型里，避免未刷新列表时续聊丢失目录路由。

### 2.2 分层能力声明（`Capabilities`）

每个 Provider / Profile 向前端暴露一份声明式 `AgentDescriptor`，前端 UI 完全按能力渲染，不再按 `agent === "agy"` 硬编码判断：

```ts
export type AgentCapabilities = {
  // L1 核心能力
  streaming: boolean;
  cancel: boolean;
  // L2 标准工作流能力
  historyList: boolean;
  historyLoad: boolean;
  historyPagination: boolean;
  models: boolean;
  reasoningEffort: boolean;
  approvals: boolean;
  permissionModes: PermissionModeDescriptor[];
  images: boolean;
  skills: boolean;
  slashCommands: boolean;
  // L3 生态增强能力
  nativeSearch: boolean;
  quotaUsage: boolean;
  tokenStats: boolean;
  selfInstall: boolean;
  selfUpdate: boolean;
  profiles: ProfileDescriptor[];
};
```

---

## 3. 会话管理重构方案（M1）

### 3.1 保持纯粹的「项目 + 对话」镜像模型

- **一视同仁展示所有真实项目**：不再人为拆出「其他目录历史」中间层；无论会话最初在 Creel、Codex CLI/桌面端还是 Antigravity CLI/桌面端创建，只要属于真实项目目录，统一归入「项目」区（不需要关注的老项目沿用右键「移除项目」隐藏）。
- **准确收敛各家无项目会话到「对话」区**：除 Creel 自身的 `no-project` 目录外，自动将 Codex Desktop 生成的 `<Documents>/Codex/<YYYY-MM-DD>/*` 沙箱目录标记为 `isNoProject: true` 归入「对话」区，同时保留原 `cwd` 确保续聊不断链。
- **自动丢弃已删临时目录 & 差集同步**：过滤位于系统临时目录（`std::env::temp_dir()`）或内部 `brain/*/scratch` 下且已从磁盘删除的目录；刷新拉回完整列表时，`mergeRemoteSessions` 同步移除官方已丢弃的非活跃历史会话。

### 3.2 侧栏视觉与信息层级

1. **活跃任务优先区（仅存在活动会话时显示）**：
   - 聚合当前处于 `waiting_approval` / `running` / `thinking` / `replying` / `connecting` 状态的会话，显示项目名 + 来源图标 + 状态标签，点击直达，解决多 Agent 并行时来回翻找的问题。
2. **来源筛选与角标**：
   - 筛选器从单一的 `Codex / Antigravity` 扩展为支持两级或清晰分项：`全部`、`Codex`（含子项 CLI / Desktop）、`Antigravity`（含子项 CLI / Desktop）。
   - 会话行在来源属于桌面端（`codex_desktop` / `agy_desktop`）时展示轻量角标（如小桌面图标或 tooltip），并在新建对话的 Agent 选择处允许用户明确选择落点（默认 `Codex` / `Antigravity CLI`，展开/设置开启后可选 `Antigravity Desktop`）。
3. **统一本地会话元数据层（`session-meta.json`）**：
   - 在 Rust 侧或统一本地存储收敛原本散落的单条会话元数据（按 `source:nativeId` 索引）：
     - `pinned: boolean`
     - `archived: boolean`（单条会话在 Creel 内归档/隐藏，主列表默认过滤，筛选里可切到“已归档”找回或取消归档）
     - `alias?: string`（可选本地备注标题，不改写原生文件）
     - `lastReadAt?: number` / `manualUnread?: boolean`
   - 启动时兼容迁移现有 `creel.pinnedChats.v1` 和 `creel.readState.v1`，不丢失用户已有置顶和已读状态。

### 3.3 同步修复的历史一致性硬伤

1. **Codex 列表分页**：`history::list` 支持透传或自动拉取多页 `nextCursor`（例如首屏拉取至上限如 100 条，同时提供 `load_more_sessions` 命令按需继续翻页），解决旧会话消失在 25 条之后的问题。
2. **历史模型与档位回填**：[main.tsx](../../src/main.tsx) 的 `loadHistory` 消费后端已返回的 `LoadedSession.model` 与 `LoadedSession.effort`，同步写入该会话的当前模型选择（校验存在于当前 catalog；若已下线则仅作只读展示并在发送前提示）。
3. **Agy 桌面端 Skills 补全**：`skills::discover_agy_skills` 补充扫描 `~/.gemini/antigravity/skills` 与 `~/.gemini/antigravity/builtin/skills`（按目标 Profile 对齐优先级）。
4. **Codex Desktop 二进制自动发现**：Windows 自动探测在 `PATH` 与 npm vendor 之后，补充检查 `%LOCALAPPDATA%\OpenAI\Codex\bin\*\codex.exe`（[优先匹配注册包](../protocol.md#cli-安装渠道与更新)）作为兜底，支持只装了 Codex Desktop 未单独装 CLI 的用户开箱即用。

---

## 4. 内部适配器抽象层（M2）

### 4.1 Rust 分层 Trait 设计

将当前混在一起的 `src-tauri/src/agent.rs` 及子模块重构为**协议无关的调度内核 + 按 Provider 拆分的适配器模块**：

```text
src-tauri/src/
  adapters/
    mod.rs              # AgentAdapter Trait、Capability/Profile 类型、AdapterRegistry
    acp/                # 通用标准 ACP 客户端基座（initialize / session/* / update 解析）
    codex/              # Codex App Server 适配器（含 rollout 统计、thread/*、rateLimits）
    agy/                # Antigravity 适配器（复用 acp 基座 + --app-data-dir / agy usage / transcript）
```

核心 Trait 边界（Rust `async_trait` 或原生 RPITIT / boxed future）：

- **必选核心（L1）**：
  - `descriptor(&self) -> AgentDescriptor`
  - `run_turn(&self, ctx: TurnRequest, events: EventSink, control: TurnControl) -> Result<RunOutcome>`
  - `probe_env(&self, cfg: &LocalConfig) -> CliEnvStatus`
- **标准能力（L2，默认返回 `Unsupported`）**：
  - `list_sessions(&self, req: ListRequest) -> Result<SessionPage>`
  - `load_session(&self, req: LoadRequest) -> Result<LoadedSession>`
  - `query_models(&self, req: ModelsRequest) -> Result<ModelCatalog>`
- **生态增强（L3，默认返回 `None` / `Unsupported`）**：
  - `search_sessions(&self, req: SearchRequest) -> Result<Vec<SessionSummary>>`
  - `fetch_usage(&self, req: UsageRequest) -> Result<UsageSnapshot>`
  - `start_env_task(&self, task: EnvTaskKind) -> Result<CliTaskHandle>`
  - `scan_token_stats(&self, ...)`

### 4.2 前端去硬编码改造

- `export type Agent = "codex" | "agy"` 逐步替换为 `ProviderId = string` + `SourceId = string`。
- 启动时通过 `list_agents` 命令获取 `AgentDescriptor[]`，以下模块全部改为读 Descriptor：
  - 权限模式选择器（读 `capabilities.permissionModes`）
  - CLI 环境与安装/更新卡片（读 `capabilities.selfInstall` / `selfUpdate`）
  - 模型与档位选择器（读 `capabilities.models` / `reasoningEffort`）
  - 侧栏来源筛选与 Token 统计来源筛选（读 `profiles`）

---

## 5. 外部扩展协议与新 Agent 接入（M3）

### 5.1 通用 ACP 自定义 Agent（零编译扩展）

复用 `src-tauri/src/adapters/acp/`，在 `local-config.json` 中支持配置外部 ACP Agent：

```json
{
  "customAgents": [
    {
      "id": "my-agent",
      "name": "My Custom Agent",
      "protocol": "acp",
      "command": "D:\\path\\to\\my-agent.exe",
      "args": ["acp"],
      "env": {},
      "enabled": true
    }
  ]
}
```

- **安全边界**：自定义 Agent 配置只能通过受限设置界面（由 Rust `rfd` 选择可执行文件或显式保存本地配置）登记，不接受前端发消息时临时传入任意命令。
- **扩展字段约定**：标准功能严格遵循 [Agent Client Protocol](https://agentclientprotocol.com)；Creel 特有增强（如额度、上下文细分）统一通过可选 `_meta.creel.*` 读取，缺省时优雅降级隐藏对应 UI。
- **社区桥接路径**：任何未原生支持 ACP 的第三方 Agent，社区或用户只需用任意语言编写轻量 stdio ACP Bridge 进程即可接入 Creel。

### 5.2 接入第 3 家 Agent（如 Zcode）

- 若目标 Agent 原生支持 ACP：优先通过通用 ACP 基座跑通 L1 + L2，再按需补充专属环境探测 / 历史 / Token 统计。
- 若目标 Agent 使用自有协议：新增 `src-tauri/src/adapters/zcode/` 实现 `AgentAdapter` Trait，同时作为抽象层的真实压力测试。

---

## 6. 分阶段实施路线与验收标准

| 阶段 | 范围 | 核心验收标准 |
| --- | --- | --- |
| **M0（当前）** | 桌面端写入实测 + 本设计稿确认 | 实测结论落盘 [protocol.md](../protocol.md)；设计边界获确认 |
| **M1** | 四源会话模型 + 纯粹「项目/对话」镜像 + 无项目与临时目录治理 + 差集同步 + 单条归档 + Codex 翻页/模型回填 + Codex Desktop 二进制发现 | 四源来源清晰可筛选；Codex `new-chat` 归入「对话」；已删临时目录不再污染列表；官方丢弃会话刷新后同步消失；`bun run verify` + 真实 Tauri 窗口回归全绿 |
| **M2** | Rust `AgentAdapter` Trait 与 `adapters/` 拆分 + 前端全 `Capabilities` 驱动 | 源码中消除业务层 `if agent == "agy"` 特判；现有全部单测、回放测试与真实 Tauri 窗口零退化 |
| **M3** | 抽出通用 `acp` 基座 + 接入 Zcode + 开放自定义 ACP Agent 配置 | 外部 ACP Agent 可配置并完成对话/流式/中断/工具展示；Zcode 完成接入验收 |
