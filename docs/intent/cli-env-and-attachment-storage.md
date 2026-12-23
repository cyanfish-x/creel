# CLI 环境检测与手动定位 + 图片附件存储治理

> 状态：已实现（Phase 1 + Phase 2 已落地） | 适用：Windows 桌面端 | 共用统一的本地配置底座与设置弹窗扩展。

## 确认意图

- **目标**：
  1. **Phase 1（验收场景 01）**：补齐 Codex 与 Antigravity 的环境检测、版本与登录状态展示、手动定位可执行文件，以及不打扰心流的「一键无黑框登录」体验。
  2. **Phase 2（存储治理）**：解决图片附件默认全部落在 C 盘且只增不减的问题，补齐自动清理、内容去重、配额淘汰，以及切换存储目录（如移至 D 盘）与可视化清理能力。
- **用户**：在 Windows 桌面端并行使用 Codex 与 Antigravity 的开发者，希望开箱即用、登录少打断、且长期使用不会撑爆系统盘。
- **为什么合并设计**：两项功能都需要 **Rust 侧持久化配置**（前端 `localStorage` 不透传给后端）以及在现有 [SettingsDialog.tsx](../../src/SettingsDialog.tsx) 内扩展新分组。先定好统一的本地配置结构与设置导航，Phase 1 搭好底座，Phase 2 直接增量扩展，避免后续推倒重来或出现多份零散配置文件。
- **成功标准**：
  - **Phase 1**：
    1. 干净环境、仅装一家 CLI、单方未登录、双方均已登录四种环境下，各自准确展示状态、检测路径、来源（自动/手动）与版本号，**单方不可用不阻断另一方**。
    2. 支持通过系统文件选择器手动定位可执行文件并持久化生效；支持恢复自动检测；手动路径失效时明确提示，不静默回退。
    3. 未登录时支持在 Creel 内点击「登录」，由后台无黑框进程自动拉起默认浏览器完成官方 OAuth，确认后自动刷新为就绪；同时保留复制命令/授权链接兜底。
    4. 诊断、对话、模型列表、历史加载与用量查询共用同一套路径解析逻辑，不存在双轨不一致。
  - **Phase 2**：
    1. 启动时自动清理未发送的孤儿图片；同一图片重复发送按内容哈希去重；达到容量上限或超过保留天数时按最久未用自动淘汰，且历史气泡走已有 `missing: true` 优雅降级。
    2. 支持在设置页查看图片附件占用大小与张数、一键打开目录、手动清理，以及把存储目录改到用户指定的文件夹（如 D 盘），改完后历史图片与新图片均正常预览。
- **约束**：
  - 遵循 [架构决策](../architecture.md) 的受限命令边界：**前端不传任意本地路径或任意外部命令**，所有可执行文件和目录选择均由 Rust 通过已有 `rfd` 弹窗授予并校验后落盘（不新增 `tauri-plugin-dialog` 或 `tauri-plugin-shell`）。
  - 登录交给官方 CLI，不要求用户配置模型 API Key，不在 Creel 内嵌密码或 OAuth 表单。
  - 不在日志或缓存文件中落盘完整邮箱或敏感凭证信息。
  - 沿用现有 [SettingsDialog.tsx](../../src/SettingsDialog.tsx) 的导航与卡片风格，不新增强阻塞的全屏启动向导。
- **明确不做（Out of scope）**：
  - 不自动下载、安装或升级 CLI；
  - 不做账号切换/多账号托管；
  - 不把全量 `codex doctor` 报告做成主交互页面；
  - 不接管两家 CLI 自身的原始数据目录（如 `.codex` / Agy 内部状态目录）。

---

## 共享底座

### 1. 统一本地配置文件（`src-tauri/src/config.rs`）

所有需要 Rust 后端在启动或执行阶段直接读取的配置，统一存于 Creel 应用数据目录（Windows 下即 `%APPDATA%\dev.cyanfish.creel\local-config.json`），文件体积仅几百字节，采用 `.tmp` + `rename` 原子写入：

```json
{
  "version": 1,
  "cliPaths": {
    "codex": null,
    "agy": null
  },
  "attachments": {
    "dir": null,
    "maxTotalBytes": 524288000,
    "maxAgeDays": 30
  }
}
```

- `cliPaths`：Phase 1 使用，`null` 表示自动探测，非空字符串表示用户通过文件选择器授予的绝对路径。
- `attachments`：Phase 2 使用，`dir: null` 表示沿用默认 `$APPDATA/attachments`；`maxTotalBytes`（默认 500 MB，`null` 表示不限制）与 `maxAgeDays`（默认 30 天，`null` 表示不限制）控制自动淘汰。
- Rust 侧维护线程安全的 `LocalConfigStore`，通过 `app.manage(...)` 注入，启动时加载，修改后立即落盘。

### 2. 设置弹窗统一导航（[SettingsDialog.tsx](../../src/SettingsDialog.tsx)）

在现有左侧分组导航上扩展，不另起新弹窗：

| 分组 | 导航项 (`SectionId`) | 阶段 | 职责 |
| --- | --- | --- | --- |
| 助手与权限 | `permissions`（权限） | 已有 | 双端默认权限策略 |
| 助手与权限 | `cli`（CLI 环境） | Phase 1 | 路径检测/手动定位、版本、登录状态、一键登录 |
| 数据与存储 | `storage`（存储管理） | Phase 2 | 图片附件占用统计、存储位置切换、清理与配额策略 |

- 为 `SettingsDialog` 新增可选 prop `initialSection?: SectionId`，便于从空对话引导或异常提示一键直达对应页签。

---

## Phase 1：CLI 环境检测、手动定位与一键无黑框登录

### 1. 路径解析与单一信源

改造 [agent.rs](../../src-tauri/src/agent.rs) 的 `executable(name)`，改为接受自定义路径映射（或统一读取 `LocalConfigStore`），确保 `agent::run`、`agent::models`、`agent::history`、`agent::usage` 与 `agent::env` **全部走同一套解析函数**：

1. **解析优先级**：
   - 若 `cliPaths[agent]` 有值：校验该文件是否存在且为常规文件。**若文件已删除或不可用，直接返回 `invalid_path` 错误，绝不静默回退到自动探测**，避免用户误以为跑的是手动指定的版本。
   - 若 `cliPaths[agent]` 为空：沿用现有自动探测（`PATH` + Windows x64 下 Codex npm 包内 vendor `codex.exe` + Agy 追加 `%LOCALAPPDATA%\agy\bin`）。
2. **Windows `.cmd` shim 兼容**：
   - 若用户在手动选择 Codex 时选中了 npm 全局目录里的 `codex.cmd`，自动检查同目录下 `node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe`，存在则自动转换为真实 `.exe` 路径保存；否则返回明确提示（不支持直接执行该脚本，请选择真实 `.exe`）。
3. **缓存联动失效**：
   - 修改或清除某个 Agent 的手动路径后，立即清空该 Agent 的 `ModelCache`、`HistoryCache` 与 `UsageCache`，并触发一次该 Agent 的环境重探。

### 2. 零用量环境探测（`src-tauri/src/agent/env.rs`）

本机实测两家 CLI 均支持零额度、非交互的版本与登录态检查：

| Agent | 版本命令 | 登录态命令 | 实测判定 |
| --- | --- | --- | --- |
| Codex | `codex --version` | `codex login status` | 退出码 `0` 且输出含已登录信息（如 `Logged in using ...`）；非 `0` 判为未登录 |
| Antigravity | `agy --version` | `agy login --status` | 官方约定退出码 `0` 表示已登录，`1` 表示未登录 |

- **探测流程（单端独立、双端并发）**：
  1. 解析路径与来源（`auto` / `manual`）。找不到路径直接返回 `not_found`（自动）或 `invalid_path`（手动）。
  2. 执行 `--version`（`CREATE_NO_WINDOW`，超时 3 s）。若执行失败或超时，返回 `error`（附精简原因），不再继续检查登录态。
  3. 执行登录态命令（`CREATE_NO_WINDOW`，超时 5 s）。按退出码与输出判定 `ready` 或 `not_logged_in`；异常超时或未知错误返回 `error`。
  4. 脱敏处理：仅提取简短登录方式/状态摘要（如「已登录（ChatGPT）」/「已登录（Google OAuth）」），**不将完整邮箱写入日志或磁盘缓存**。
- **返回结构（`CliEnvStatus`）**：

```ts
export type CliStatusKind =
  | "checking"
  | "ready"
  | "not_found"
  | "not_logged_in"
  | "invalid_path"
  | "error";

export type CliEnvStatus = {
  agent: "codex" | "agy";
  status: Exclude<CliStatusKind, "checking">;
  source: "auto" | "manual";
  path?: string;
  version?: string;
  authSummary?: string;
  detail?: string;
  checkedAt: number;
};
```

- **探测时机（避免拖慢正常发消息）**：
  - 不在每次发送消息前执行 `login status`（`agy login --status` 实测约 1.3 s）。
  - 仅在以下四个时机触发：应用启动后台异步探测、打开 `CLI 环境` 设置页、手动更改/清除路径或点击「重新检测」、真实调用返回找不到可执行文件或鉴权失败时按需刷新该 Agent。

### 3. 一键无黑框登录（尽量不打扰心流）

两家 CLI 的 `login` 子命令默认均采用「本地回调 + 拉起系统默认浏览器 OAuth」模式，无需弹出黑框终端：

1. 用户在设置页或内联提示中点击 **「登录」**。
2. 前端调用 `start_cli_login(agent)`，Rust 使用 `CREATE_NO_WINDOW` 后台启动 `codex login` 或 `agy login`（同 Agent 同时只允许一个登录进程，重复点击直接复用当前状态）。
3. 后台流式读取子进程 `stdout`/`stderr`：若输出中出现 `https://...` 授权链接，提取并通过事件推送给前端（仅作浏览器未自动弹起时的兜底复制/打开）。
4. 前端按钮变为 **「等待浏览器确认…」** + **「取消」** 按钮（不阻塞切换到另一家已就绪的 Agent 继续干活）。
5. 进程退出后：
   - 退出码 `0`：Rust 自动触发 `check_cli_env(agent)` 并通过事件通知前端，界面自动切换为 **「就绪」**，无需用户手动点「重新检测」。
   - 非 `0` 或超时（默认 5 分钟自动终止）：返回精简失败原因，界面保留「重试」与折叠兜底（复制 `codex login` / `agy login` 命令，覆盖 `--device-auth` / `--no-browser` 等特殊场景）。
6. 用户点击「取消」或关闭应用时，立即终止对应子进程（`kill_on_drop(true)` + 显式 `kill()`）。

### 4. Tauri 命令清单（Phase 1）

| Command | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `check_cli_env` | `agent?: "codex" \| "agy"` | `CliEnvStatus[]` | 传空时并发探测两家；传单家时仅探测该家 |
| `pick_cli_executable` | `agent: "codex" \| "agy"` | `CliEnvStatus \| null` | 弹出 `rfd` 文件选择框（Windows 默认过滤 `.exe`/`.cmd`），校验并写入 `local-config.json`，清缓存后返回最新探测状态；取消返回 `null` |
| `clear_cli_executable` | `agent: "codex" \| "agy"` | `CliEnvStatus` | 清空手动路径恢复自动探测，清缓存并返回最新状态 |
| `start_cli_login` | `agent: "codex" \| "agy"` | `{ started: boolean }` | 后台无黑框拉起官方 `login`，通过事件 `cli-login-state` 推送 `{ agent, phase, authUrl?, message?, env? }` |
| `cancel_cli_login` | `agent: "codex" \| "agy"` | `()` | 取消并终止正在进行的登录子进程 |

### 5. 前端交互设计（Phase 1）

- **`CLI 环境` 设置页**：
  - 顶部带「全部重新检测」按钮与简要说明（登录由官方 CLI 完成，Creel 不保存账号密码或 API Key）。
  - Codex 与 Antigravity 各自独立卡片：
    - 标题行：名称 + 状态徽标（检测中 / 就绪 / 未安装 / 需登录 / 路径无效 / 异常）
    - 信息行：版本、路径（附 `自动` / `手动` 标签，超长省略 + `title` 悬停看完整路径）、登录状态摘要、异常原因（如有）
    - 操作行：
      - `not_logged_in`：主按钮 **「登录」**（登录中变为「等待浏览器确认…」+「取消」），次按钮「复制命令」「定位文件…」
      - `not_found` / `invalid_path`：主按钮 **「定位可执行文件…」**，手动模式下带「恢复自动检测」
      - `ready` / `error`：「重新检测」「更换路径…」「恢复自动检测」（手动模式）
- **主界面轻量引导（非阻断）**：
  - 前端初始状态为 `checking`，仅在收到真实探测结果后才显示告警，避免启动瞬间闪烁“未安装”。
  - **两家均不可用（干净环境）**：在 [main.tsx](../../src/main.tsx) 的 `.empty` 空状态区增加一句简洁提示与「打开 CLI 环境设置」按钮。
  - **仅一家可用 / 单方未登录**：可用一方完全正常选项目、发消息、看历史；切到不可用一方时，在空状态或输入区上方显示单行内联提示条，直接提供「登录」或「去定位」快捷按钮。

---

## Phase 2：图片附件存储治理

### 1. 现状问题与改造原则

当前 [attachments.ts](../../src/attachments.ts) 与 [attachments.rs](../../src-tauri/src/attachments.rs) 已具备超过 1.5 MB 大图缩放压缩与加载历史时的 `missing: true` 容错占位，但存在四个容易撑爆 C 盘的缺口：
1. 未发送的草稿残留图（关窗口/崩溃）不会自动清理；
2. 每次保存带时间戳和随机数生成新文件，重复发送同一张图占多份空间；
3. 没有总容量上限和过期自动淘汰策略；
4. 存储路径写死在 `$APPDATA/attachments`，且 [tauri.conf.json](../../src-tauri/tauri.conf.json) 的 `assetProtocol.scope` 写死了 `$APPDATA/attachments/**`。

改造原则：**默认零配置就不会爆盘，同时允许重度用户把附件改存到 D 盘并随时一键清理**。

### 2. 自动体积治理（默认开启）

1. **内容哈希去重**：
   - 将 `generate_id(bytes)` 改为基于 `SHA-256(bytes)` 的确定性 ID（取前 32 位十六进制），同一图片重复发送或跨会话发送只保留一份物理文件。
   - 保持 `delete_unreferenced(id)` 的引用检查：只有 `index.json` 中没有任何轮次引用该 `id` 时才真正删文件。
2. **启动后台清理孤儿文件**：
   - 应用启动后异步扫描附件目录：对不在 `index.json` 中、且最后修改时间距今超过 24 小时的图片文件（以及残留的 `.tmp` 文件）自动删除。
3. **配额与过期自动淘汰**：
   - 默认策略：`maxTotalBytes = 500 MB`、`maxAgeDays = 30 天`（可在设置页调整或设为不限制）。
   - 触发时机：应用启动后台一次 + 每次保存新图片后轻量检查是否超出容量阈值。
   - 淘汰顺序：先清孤儿文件；仍超限时按文件最后访问/修改时间从最老开始删除物理图片文件。
   - **安全降级**：淘汰时**保留 `index.json` 中的轮次元数据**，下次加载该历史会话时 `hydrate_loaded_turns` 会自动标为 `missing: true`，气泡温和提示“图片已清理”，绝不破坏文字历史。
4. **截图体积优化（前端）**：
   - 在 [attachments.ts](../../src/attachments.ts) 中，对超过 256 KB 的非 GIF 图片尝试编码为 WebP（质量 0.88，支持透明通道）；仅当编码后体积比原图减少 ≥ 20% 时采用，否则保留原图，兼顾清晰度与体积（两家 CLI 均支持 `image/webp`）。

### 3. 自定义存储目录（迁移到 D 盘等非系统盘）

1. **目录选择与校验**：
   - Rust 通过 `rfd::AsyncFileDialog::pick_folder()` 让用户选择目标目录，自动创建或复用其下的附件目录（避免把图片直接散落在用户选中的根目录里，如果所选目录非空可自动定位到 `<selected>/creel-attachments` 或明确提示）。
   - 校验目标目录可写、不是磁盘根目录（如 `C:\`、`D:\`）且不等于当前目录。
2. **动态放行 Tauri Asset Protocol**：
   - 保持 [tauri.conf.json](../../src-tauri/tauri.conf.json) 默认白名单 `$APPDATA/attachments/**`。
   - Rust 在 `.setup()` 加载 `local-config.json` 时，以及用户切换目录成功时，调用 `app.asset_protocol_scope().allow_directory(&custom_dir, true)` 动态放行新目录，确保前端 `convertFileSrc(...)` 可直接渲染新目录下的图片。
3. **切换目录时的迁移策略**：
   - 弹窗提供两种模式（默认模式一）：
     - **迁移现有图片并切换（推荐）**：将旧目录下的图片文件与 `index.json` 复制到新目录、校验写入成功并切换 `AttachmentStore` 句柄，最后删除旧目录文件；随后将新目录写入 `local-config.json`。
     - **仅对新图片生效**：保留原目录已有文件，仅更新后续新图片的写入目录（需记录历史目录或直接只读展示新目录内文件；为避免多目录复杂度，**首版建议统一采用「迁移现有图片并切换」**，失败则完整回滚旧目录不变，实现最干净）。
   - **边界说明**：Creel 历史气泡回显通过 `index.json` 中的 `id` 在当前 `AttachmentStore` 目录定位，迁移后所有历史图片气泡均可正常显示；仅 Codex 原生历史记录中写入的旧绝对路径不会改写（极久远会话若让 Codex 重新读取旧图文件会读不到，文字记录不受影响）。

### 4. Tauri 命令清单（Phase 2）

| Command | 参数 | 返回 | 说明 |
| --- | --- | --- | --- |
| `get_storage_stats` | 无 | `{ dir, isDefault, totalBytes, fileCount, orphanBytes, orphanCount, maxTotalBytes, maxAgeDays }` | 统计当前附件目录占用与策略配置 |
| `update_storage_policy` | `{ maxTotalBytes: number \| null, maxAgeDays: number \| null }` | `StorageStats` | 更新配额/保留天数，写入 `local-config.json` 并按需触发一次清理 |
| `pick_attachments_dir` | 无 | `StorageStats \| null` | 选择新目录、迁移现有附件与索引、放行 `asset_protocol_scope` 并持久化 |
| `reset_attachments_dir` | 无 | `StorageStats` | 迁回默认 `$APPDATA/attachments` 目录 |
| `cleanup_attachments` | `{ mode: "expired" \| "all" }` | `{ removedFiles, freedBytes, stats }` | `expired` 清理孤儿与超期/超额图；`all` 清空全部图片文件（保留文字历史） |
| `open_attachments_dir` | 无 | `()` | 在系统资源管理器中打开当前附件目录 |

### 5. 前端交互设计（Phase 2）

- **`存储管理` 设置页**（`SettingsDialog` 新增 `数据与存储` → `存储管理`）：
  - **占用概览卡片**：显示当前已用空间（如 `128 MB · 214 张图片`）、存储路径（带 `默认` / `自定义` 标签）与按钮：**「更改位置…」**、**「打开文件夹」**、**「恢复默认」**（自定义时显示）。
  - **自动清理策略卡片**：
    - 空间上限下拉：`200 MB` / `500 MB（默认）` / `1 GB` / `2 GB` / `不限制`
    - 保留时长下拉：`7 天` / `30 天（默认）` / `90 天` / `不限制`
  - **手动释放空间卡片**：
    - **「清理过期与临时图片」**（立即可用，低风险）
    - **「清空全部图片附件」**（带二次确认，明确说明仅删本地图片缓存，不删除对话文字记录）

---

## 实施顺序与验证计划

按两期独立提交、逐期闭环验证（遵循 [测试维护](../testing.md)）：

### Phase 1（优先，关闭验收场景 01）
1. **底座与后端**：新增 `src-tauri/src/config.rs`（`LocalConfigStore`）与 `src-tauri/src/agent/env.rs`；改造 `executable()` 与全链路调用点；接入 5 个 Tauri 命令与一键登录子进程管理。
2. **前端**：扩展 [SettingsDialog.tsx](../../src/SettingsDialog.tsx) 增加 `CLI 环境` 页与 `initialSection`；在 [main.tsx](../../src/main.tsx) 接入启动异步探测、登录事件监听与非阻断提示。
3. **验证闭环**：
   - `cargo test`：用临时假可执行文件覆盖自动/手动优先级、手动路径失效报 `invalid_path` 不静默回退、`.cmd` 映射、版本与登录输出解析、超时隔离、登录取消与退出清理。
   - `bun test` + `bun run verify`：覆盖各状态展示、`checking` 不误报、单方不可用不阻断另一方、`initialSection` 跳转。
   - 真实 Tauri 窗口（CDP）：验证干净环境（临时覆盖探测环境）、仅装一家、已登录、手动定位与一键登录交互流程，测完还原 `local-config.json` 与 `localStorage`。

### Phase 2（紧接其后，图片存储治理）
1. **后端**：改造 [attachments.rs](../../src-tauri/src/attachments.rs) 支持 SHA-256 去重、动态目录切换与原子迁移、孤儿清理、LRU/TTL 淘汰与 `asset_protocol_scope` 动态放行；新增 6 个存储命令。
2. **前端**：优化 [attachments.ts](../../src/attachments.ts) 截图 WebP 压缩；在 [SettingsDialog.tsx](../../src/SettingsDialog.tsx) 增加 `存储管理` 页。
3. **验证闭环**：
   - `cargo test`：覆盖同图去重、未引用才删除、孤儿文件清理、按配额与天数淘汰后 `hydrate_loaded_turns` 正确标 `missing: true`、目录迁移成功与失败回滚。
   - `bun test` + `bun run verify`：覆盖 WebP 压缩回退策略与存储管理 UI 交互。
   - 真实 Tauri 窗口（CDP）：实测改存到临时目录后新旧图片预览均正常加载（验证 `asset_protocol_scope` 放行生效）、手动清理与恢复默认目录。

---

## 风险与重评条件

- **CLI 输出格式变更**：`codex login status` 与 `agy login --status` 依赖当前实测版本（Codex 0.179.0、Agy 1.6.3）的退出码与输出格式；后续升级 CLI 时需同步在 [本机协议实测](../protocol.md) 复核。
- **登录回调超时与残留进程**：用户直接关闭浏览器标签页时官方 `login` 进程不会自动退出，必须依靠 5 分钟超时 + 前端「取消」按钮 + 应用退出时的子进程清理兜底。
- **跨盘迁移耗时**：Windows 下从 C 盘迁到 D 盘不能使用 `fs::rename`（跨卷会报 `EXDEV`），必须走复制 + 核对 + 删除，并在 `spawn_blocking` 中执行避免卡住 UI 线程。
