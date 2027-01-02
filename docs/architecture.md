# Creel 0.1 架构决策

适用：Windows 桌面端 M1 | 性质：已采纳决策 | 重评：运行时依赖、前端构建或性能预算变化

用户在技术选型讨论中确认 Bun、React、Tauri 2、Rust，优先控制包体和资源开销。早期 Electron 方案见 Git 基线 e036ae0。它便于复用 Node 探针，但随应用分发 Chromium 和 Node。Tauri 复用系统 WebView2，避免捆绑浏览器内核，仍有 WebView 进程成本。尚无跨方案内存、启动或帧耗时对照。评估时分开统计应用本体、WebView 进程树和原生 CLI。

## 当前实现

- [前端脚本](../package.json)直接使用 Bun 处理 HTML、TSX、CSS 和 SVG。Vite 暂无必需能力。Bun 1.3.14 实测把 `--port 1420` 放在 HTML 后面仍启动于 3000，Tauri 会一直等待，因此使用 `bun --port=1420 ./index.html` 与 [Tauri 配置](../src-tauri/tauri.conf.json)匹配。另外 Bun 1.3.14 在开启 `--splitting` 构建 HTML 入口时存在上游 Bug（oven-sh/bun#24344），会把 Mermaid 子分片错误写入 `dist/index.html` 导致发布版白屏；现已升级至 **Bun 1.5.0**（PR #34113 修复）并通过 [构建脚本](../scripts/build.ts)在构建前清空 `dist/`（避免旧产物打进安装包）及校验入口 JS 包含应用挂载逻辑。升级 Bun 后用开发窗口和脱离服务器的 Release 程序分别验证。
- React 按本地会话 ID 和轮次归并正文与工具记录。正文使用 react-markdown 和 remark-gfm，跳过 HTML，图片和链接只展示文字。工具输出以纯文本展示。桌面端以受限命令选择目录、发送和停止，增量和终态由同一个 Tauri Channel 有序送回，避免大消息还在传输时先解除发送锁。前端按会话与轮次独立缓冲，只合并相邻同源增量。流式正文在围栏外按空行缓存长段落，临时补全只作用于显示，完成后整篇按 GFM 解析。遇到跨段列表、引用或超长单段时需复核最终重排和性能。浏览器没有 CLI 权限。参考 [Tauri Channel](https://v2.tauri.app/develop/calling-frontend/)。
- [模型配置](../src-tauri/src/agent/models.rs)按项目和助手读取，前端按会话保存选择，发送时取快照。Codex 从 model/list 读档位，config/read 只取当前模型和强度。Agy 用单独的 session/new 探测可选项，避免预览配置影响正在生成的会话，可能留下空的原生会话。发送时在 new/load 后依次确认模型和强度，回执不符则中止发送。协议变化后复查空会话成本及回执字段。
- Rust 持有目录表、原生会话映射与停止信号。Codex、ZCode 与自定义外部 ACP 按轮次独立启动进程并在结束后关闭；内置 Antigravity（`agy`）通过 [ACP 复用池](../src-tauri/src/agent/acp_pool.rs)按 `(appDataDir, skip_permissions, manual_path, proxy)` 复用空闲热进程（单轮/单次 RPC 独占借出、完成后后台异步 `session/close` 再归还不阻塞终态返回，每键保留 1 个、空闲 5 分钟回收；应用退出、改代理、清缓存，以及 `agy` 登录/更新/安装任务期间均会暂停入池并立即销毁空闲与在途关闭进程，防止 Windows 文件锁冲突或复用旧凭证；进程工作目录固定为临时目录以免锁定项目文件夹；Windows 系统代理改由 `winreg` 直接内存读取，避免异步路径同步拉起 `reg.exe`）。若冷启动时 `session/new` / `session/load` 缺少 `configOptions.model`（即便未显式指定模型/档位）或借出的旧进程断连，在发出 `session/prompt` 前丢弃异常进程并自动重启重试一次，且借出初始化阶段与重试边界均响应停止信号；重试仍失败时返回编码错误 `CLI_MODEL_CONFIG_UNAVAILABLE`。原生守护进程另计。
- [适配器](../src-tauri/src/agent.rs)只在发出本轮提示后转发正文，避免 Agy 加载历史时重复显示。停止意图等待 Codex 的 turn/started，再用其原生轮次 ID 请求中断。拒绝审批时单独保留提示，不能把正常结束当作操作获准。原生工具是否自动执行取决于 CLI 策略。思考事件统一归一化为 `activity.kind: "reasoning"`（状态 `"in_progress"` / `"completed"`），Codex 优先摘要 `summary`、回退 `content` 且不混拼双通道 delta，ACP/Agy 无 ID `agent_thought_chunk` 按连续段生成 `thought:<seq>` 并在切换块类型或结束时封口；空/加密思考不渲染空白抽屉。步骤清单作为轮次级状态（`event.plan` / `turn.plan`，整表覆盖，独立于 `blocks`），Codex 解析 `turn/plan/updated`，Agy 拦截 `name: "update_steps"` 的 `tool_call` 并记录 `toolCallId` 过滤后续无数据更新；终态时收口残留的 `in_progress` 步骤。工具 ID 只在本轮内有效，终态没有工具结果时标记未确认或已停止。单项输出超过 65536 个 UTF-16 码元时仅保留尾部并提示截断。
- [原生历史适配器](../src-tauri/src/agent/history.rs)把两家 CLI 作为会话列表与历史的唯一信源，不复制落盘聊天正文。`list_sessions` 并行拉取 Codex `thread/list` 与 Agy `session/list`，归一化为统一的 `SessionSummary` 并按规范化目录注册项目 ID；`load_session` 统一输出 `Turn[]`，其中 Codex 走只读 `thread/read(includeTurns: true)`（避免写锁冲突），Agy 走 `session/load` 并在 Rust 侧把 `session/update` 回放聚合成轮次。`search_sessions` 中 Codex 调原生 `thread/search`（含 `experimentalApi: true`），Agy 在内存懒缓存 `session/load` 正文后生成匹配摘要。续聊时若 Codex `thread/resume` 返回 `already has an active writer`，转化为只读占用提示。
- 窗口尺寸与居中只在 [tauri.conf.json](../src-tauri/tauri.conf.json) 维护一份（`create: false`），避免 Tauri 2 平台配置数组整块覆盖导致退回默认尺寸；平台外壳差异在 [main.rs](../src-tauri/src/main.rs) 的 `.setup()` 中通过 `WebviewWindowBuilder::from_config` 统一注入（Windows 无边框自绘 `— □ ×` 并开阴影，macOS `Overlay` 原生交通灯并隐藏标题）。全局滚动条与轻量表单/`<dialog>` 底座重置集中在 [style.css](../src/style.css)，局部禁止写 `scrollbar-width` 以免 WebView2 禁用 `::-webkit-scrollbar`。
- Windows x64 在 PATH 目录查原生 exe 和 Codex npm 包内的供应商二进制，Agy 还检查本地应用数据目录，并支持通过 [本地配置](../src-tauri/src/config.rs)（`app_data_dir()/local-config.json`）持久化用户通过原生文件选择器授予的手动 CLI 路径（手动路径失效时明确报错，不静默回退）。CLI 环境探测与一键无黑框登录见 [env.rs](../src-tauri/src/agent/env.rs)；图片附件在 [attachments.rs](../src-tauri/src/attachments.rs) 中按 SHA-256 去重、自动清理孤儿与超期/超额文件，并支持跨盘安全迁移自定义目录（配合 `asset_protocol_scope().allow_directory` 动态放行）。新目录由本机选择器授予（或由受信任的原生 CLI 列表返回后在 Rust 侧登记），前端只传数字项目 ID，不传任意外部程序、路径或命令行。升级 npm 包布局后需复查发现逻辑。
- **轻量双语国际化（i18n）**：零第三方依赖，前端文案集中于 [en.ts](../src/locales/en.ts)（基准真相源）与 [zh-CN.ts](../src/locales/zh-CN.ts)，通过 [i18n.tsx](../src/i18n.tsx) 支持 `auto`（默认跟随系统语言，最长前缀匹配）/ `en` / `zh-CN` 实时切换并同步 `<html lang>`。跨端状态机（`phase`/`outcome`/`stopped`/`approvalResolved.selectedKind`/`authMethod`/`detailCode`/`messageCode`/`titleKey`/`grantRoot`）全部使用语言无关枚举码，高频业务错误通过 [errors.ts](../src/errors.ts) 解析 `[CREEL_ERR:<CODE>(:<arg>)]` 前缀（严禁把路径塞进错误码头部），原生文件/目录选择弹窗标题由前端传入当前语言文案；磁盘缓存 `history_cache.rs`、`models.rs`、`usage.rs` 的 `CACHE_VERSION` 均升至 `2`。外部贡献者新增语言只需复制 `en.ts` 翻译并在 `src/i18n.tsx` 注册。

## 窗口与后台任务

[系统托盘](../src-tauri/src/tray.rs)按 Rust 会话的 busy 状态计数，含等待审批的轮次。托盘菜单与计数刷新统一投递到主线程执行并在执行时读取最新状态，避免并发覆写。默认有运行中会话时关窗只隐藏窗口，空闲时退出。设置中可改为始终隐藏或退出应用；关闭策略同步缓存到 `local-config.json` 的 `closeMode`，使应用启动初期（前端挂载前）关窗也能遵循用户偏好。隐藏后最后一个任务结束仍保留进程，便于通过托盘、再次启动或 Windows 通知返回。主动退出时若有会话运行会先确认，进程退出时清理终端和 CLI 管理任务。仅有独立终端或 CLI 安装任务不会触发默认隐藏。

开发构建（`cfg!(debug_assertions)`）在运行时将应用 identifier 追加 `.debug` 后缀，避免与正式版争用 Windows 单实例锁并隔离本地配置与 WebView2 数据；由于 `.debug` AUMID 未经安装器注册会被 Windows 静默丢弃，[通知服务](../src-tauri/src/notify.rs)在开发态未检测到 `.debug` 注册时优先复用已安装的正式 AUMID，否则回退 PowerShell AUMID。

Windows 通知统一收口在 Rust [notify.rs](../src-tauri/src/notify.rs)（覆盖托管运行时 Codex / ZCode 与旧链路 Antigravity / 外部 ACP），不再由前端 `main.tsx` 重复派发。通知与前端阅读态共用 `window_foreground`（可见、未最小化且聚焦），仅在主窗口未处于前台阅读态时触发；发送时按 `(session_id, kind)` 短窗口去重、复用托盘语言偏好并带上 Agent 展示名/项目名/操作摘要，同时叠加任务栏闪烁（`request_user_attention`）作为专注助手拦截时的兜底（后台验证模式跳过系统通知与闪烁）。点击通知后暂挂设置弹窗（保留未保存草稿）、收起搜索/概览/图片预览/最大化 Git 面板并按会话 ID 定位，后台完成的会话保持未读直到目标会话真正可见且聚焦后才标记已读。真正退出、关机或崩溃后无法接管执行中的轮次。如需跨进程接管，再评估独立后台服务和协议重连。

## 后续设计目标（未全部实现）

- 默认权限与默认模型/档位已通过 [settings.ts](../src/settings.ts) 持久化到 `localStorage`（`creel.settings.v1`），主题沿用 `localStorage`；布局状态（左右栏开合、右栏宽度、折叠项目）、已打开项目与活动项目、以及新对话/续聊/Git 提交草稿已通过 [persistence.ts](../src/persistence.ts) 持久化（`creel.layout.v1`、`creel.workspace.v1`、`creel.drafts.v1`）。启动时通过受限命令 `restore_folders` 校验并重新登记仍存在的目录。后续按需在设置面板中补齐默认模型可视化管理。
- 断线时清除旧连接的审批句柄，忽略迟到事件，禁止自动重发。
- 输入区展示最近确认的模型与档位。Codex 在新轮提交前校验选项组合。Agy 先改模型，从回执重建可选档位，再提交有效强度。模型切换成功但强度失败时显示原生实际值。生成中的修改排到下轮，不能改写历史。缺少能力时隐藏对应控件。

## 运行与故障处理

- 单会话一次一个活动轮次。先登记监听再发送。区分启动、运行、等待处理、停止中和终态。审批是独立待办，按连接与请求 ID 定位，拒绝、过期、已处理均不可复用。未知权限请求默认不放行。
- 用户在启动阶段点击停止时等待匹配事件，处理实测中的 Codex 竞态。Agy 停止后仍等待原 prompt 的结果。超时先标记状态待确认，允许用户重连。进程退出不能推断命令是否已执行。
- 按消息或工具 ID 归并增量，最终快照覆盖对应增量。批量刷新界面，大输出折叠并限制内存。工具结果、正文与整轮状态分别记录。后台审批提示带项目和 Agent，点击直达原会话。
- 第一个实现里程碑只接一个输入框和两条真实链路。用不同测试码验证并发隔离，再用合成事件回放覆盖拆包、重复结束、跨会话相同请求 ID、先停止后启动和重连后迟到的审批。最后用真实进程复核[验收表](product.md)。
