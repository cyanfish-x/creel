# Creel 测试维护

在仓库根目录按 [README](../README.md) 配好 Bun、Cargo、Windows 编译工具并安装依赖。提交前按改动范围分级验证：

- **仅前端（TS/TSX/CSS/文案）**：`bun run verify:web`（`tsc --noEmit` + 全量 `bun test`，约 15 秒，其中 `bun test` 约 4～8 秒）。
- **仅 Rust**：`bun run verify:rust`（`cargo test --locked --manifest-path src-tauri/Cargo.toml`）。
- **跨前后端契约、构建配置、依赖变更或发版**：`bun run verify`（串联以上两项）。`scripts/release.ts` 发版前仍强制执行全量 `bun run verify`。

任一步失败都会中止，修复后重跑对应命令。首次编译可能下载依赖，测试本身不启动 CLI、不读取账户。

Windows 商店版 Codex 已安装且启动过时，可运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml installed_codex_desktop_matches_registered_package -- --ignored`，只读核对注册包与桌面端解包程序。

## 离线覆盖率

需要量化回归缺口时运行 `bun run coverage`，首次使用先通过 `rustup component add llvm-tools-preview` 安装当前工具链的 LLVM 工具。命令会重新运行 Bun 测试及插桩的 Rust 测试，不替代日常类型检查。结果保存在本地 `coverage/`，不参与提交。

- `report.md` 按未命中行数排序，列出行和函数的命中数、总数与比例。变化列以本机上次成功采集的 `counts.json` 为基准，跨分支或工具链升级后先核对统计范围。原始 LCOV 文件为 `frontend.info`、`rust.info`。
- 前端只统计进入 Bun 报告的 src 下 TS/TSX，排除类型声明。Rust 只统计 src-tauri/src，排除独立 tests.rs，仍包含同文件内嵌测试。未收录文件单列，不进入分母。不合并两端比例，不计桌面回归和分支覆盖率。
- 优先核查数据丢失、消息串台、失败后无法恢复等行为。没有稳定的统一分母前，不设百分比门禁。

## 后台桌面验证

Windows 常驻回归用 `bun run test:desktop`，依赖 Git、Node.js 和 Bun 安装的 playwright-core，直接连接 WebView2，无需下载浏览器。首次会单独编译到 src-tauri/target/desktop-verify，避免和运行中的开发窗口争用 EXE。后续复用该目录。

[桌面用例](../scripts/desktop-smoke.mjs) 在临时工作区恢复第二个项目，验证重复新建、两项目草稿隔离、页面重载恢复、图片粘贴与预览移除、存储路径、主题保存、Git 变更与自动 Fetch（临时远端领先时显示 1↓，本地 HEAD 和未跟踪文件不变）、文本预览和窄窗概览。图片通过页面内 paste 事件输入，不读写系统剪贴板。重载只覆盖同一进程内的恢复。新增用例优先复用真实交互，避免依赖用户账户和固定延时。

队列权限用例由 `bun run test:desktop` 启动，验证脚本将[模拟 Codex](../scripts/desktop-codex.mjs) 编译到临时目录。只有该用例启用模拟程序，找不到时仍禁止解析真实 CLI。测试通过实际 IPC 发送三轮消息，核对同一线程的新建、续聊及每轮沙箱与审批策略。模拟程序不执行模型请求，真实文件写入限制需单独验证。

Windows 上运行 `bun run dev:verify node <脚本路径>`，也可换成 Bun 或其他验证命令。入口先编译 debug EXE，再启动临时本地前端和独立 WebView2。命令退出时回收实例、服务和临时目录，返回该命令的退出码。截图需另存到临时目录之外。此入口按需运行，不并入离线 verify。

- 验证命令从环境变量 `CREEL_CDP` 取得本机调试地址，可用原生 CDP 或已有 Playwright 的 `chromium.connectOverCDP(process.env.CREEL_CDP)` 接入。连接后等待实际页面状态，首次打开会出现引导。项目不依赖全局安装的 Playwright。
- `CREEL_VERIFY_DIR` 是本轮数据根目录。检查存储位置落在其 attachments 下。配置、缓存、工作目录和 WebView2 数据分开创建。验证模式禁用常规 CLI 解析和预热，不替换 Windows USERPROFILE，以免影响 WebView2 启动。它不提供系统沙箱，勿操作真实文件、安装、登录或更新。
- 修改启动入口时，记录启动到退出期间的前台窗口，确认测试实例没有抢焦点。在其他窗口遮挡下跳过引导、打开设置、切换存储管理，核对两张截图内容、搜索输入、滚动、刷新和控制台。再用失败命令复测退出码和清理。
- 后台窗口保持渲染，禁用焦点并跳过托盘。窗口焦点、托盘、真实 CLI、正常首启和跨重启状态需另用对应环境验收。需要前台操作时先征得同意。

### 内置开发浏览器

运行 `bun run dev:verify node scripts/browser-smoke.mjs`。脚本使用临时 HTTP 服务，直接操作右栏入口和 WebView2 子页，覆盖[开发浏览器验收](intent/embedded-browser.md#正式入口现状)。脚本通过 CDP 让隔离的测试网页渲染进程退出以验证重建，勿连接日常窗口。可用 CREEL_BROWSER_SHOTS 指定临时截图目录。主视图截图不含原生子页，需同时核对子页内容、控制器可见性与物理矩形。前台验收先征得同意。使用 `bun run dev:verify --foreground node scripts/browser-smoke.mjs` 启用真实焦点和托盘，仍使用独立数据与验证环境。专项脚本不自动点击系统托盘或打开 DevTools。手动验收时保持验证命令运行，用 CREEL_VERIFY_PID 区分测试窗口，核对网页输入、托盘恢复、开发者工具标题与关闭，以及不同缩放屏幕间移动后的对齐。

## 定位失败

| 改动或现象 | 最短入口 | 观察点 |
| --- | --- | --- |
| 更新与发版 | `bun test tests/desktopUpdate.test.ts tests/updater.test.tsx tests/release.test.ts` | 验证轮询、手动检查、安装互斥、版本清单、日志分类及历史版本提取，桌面与签名按[发版流程](release.md)隔离验证 |
| React 调用方与事件类型 | `bun run check` | 检查 src 中的类型，JSON 实际字段还需协议测试 |
| 串流、停止状态回退、拒绝提示消失 | `bun test tests/chat.test.js` | [交错事件](../tests/chat.test.js)驱动[会话更新](../src/chat.ts)，核对目标轮、其他会话和草稿 |
| 表格、代码、工具分段、切换模型 | `bun test tests/render.test.tsx` | [渲染用例](../tests/render.test.tsx)覆盖分块 Markdown、HTML 隔离与档位变化，实际样式在桌面复核 |
| 提前停止 | `cargo test --manifest-path src-tauri/Cargo.toml codex_stop_waits_for_started` | 回执到达后请求停止，收到 started 前不能中断，之后只发一次，核对两个 ID 和终态 |
| 续聊重复、审批和断流 | `cargo test --manifest-path src-tauri/Cargo.toml agent::tests` | [协议用例](../src-tauri/src/agent/tests.rs)通过内存读写运行[真实协议循环](../src-tauri/src/agent.rs)，比较出站请求、界面事件和返回值 |

筛选时核对输出中的用例名，零条执行不算通过。排查重复消息可先筛 `agy_resume`，若事件里混入旧答案，检查 load 与 prompt 的先后。若离线通过而桌面仍重复，继续查 Channel 绑定的会话和轮次。

## 何时扩大验证

- 在 1040px 断点两侧展开、收起右栏并在动画中途反向切换。逐帧检查标题栏，概览按钮应从当前位置向目标移动，全程位于主题按钮左侧，最大化按钮出现时图标不重叠。
- 分别在左栏展开和收起时最大化、还原右栏，检查过渡中和结束后窗口控制按钮始终完整可见，关闭按钮右缘保持不动。
- CLI 更新覆盖 [版本判断与提醒](../tests/cliEnv.test.tsx) 和 [任务互斥、路径与版本复核](../src-tauri/src/agent/env/tests.rs)。Windows x64 桌面验收用独立 WebView2 数据目录和临时 npm 前缀，前缀内放置 Node、npm 和旧版 Codex，放在测试进程 PATH 首位。点击前确认卡片路径指向临时目录，完成后核对版本、登录、两个提醒入口及原安装未变。其他安装布局保留手动路径，增加支持前先验证能唯一定位安装目标。
- “版本与更新”的三个外链及 AI 助手的两个官方公告入口要在真实 Tauri 窗口逐个打开，确认系统浏览器收到对应地址、设置页仍在原处。默认新窗口策略会拦截裸 `target="_blank"`。桌面端由 [ExternalLink](../src/ExternalLink.tsx) 显式调用 opener，关闭插件全局点击监听以免接管聊天链接。增改目标时同步核对[授权范围](../src-tauri/capabilities/default.json)，并验证未列出的地址仍被拒绝。
- 概览打开时，宽会话区让正文与输入框一起左移并保持宽度，窄会话区覆盖显示。展开右栏应收起概览，再点按钮可重开。拖动分隔条时按钮和面板均跟随会话右缘，关闭右栏保留当前开关状态。在 1040px 断点两侧检查概览不遮挡右栏。可见会话区不足 264px 时，手动打开概览应收起右栏，自动计划不抢占右栏。深浅主题下核对概览、用量和模型菜单的边框与投影。
- 概览同时显示一条执行中和一条已完成的后台任务时，仅执行中的状态文字前有一个垂直居中的圆点。计数和任务图标只高亮。开启减少动态效果后圆点静止，同时核对回复进度和处理过程标题的运行指示仍在。
- 外观配色用 `bun test tests/theme.test.ts` 覆盖对比度和配置回退。桌面端分别修改两套配色，检查 HEX、色块、预设与恢复默认，切换时保留草稿，重启后核对两套配色。预设菜单应勾选当前项，修改 HEX 后显示“自定义”，Esc 只关闭菜单。模式仍用 `theme`，`creel.themes.v1` 只保存输入色，避免自动校正覆盖原值。

- 主题过渡要在含多张表格的长会话中测，展开 Git 右栏，分别在标题栏和外观页快速反向点击。用真实鼠标或 CDP 鼠标事件核对点击次数与最终模式，DOM `click()` 无法发现快照拦截输入。观察首帧和 `document.getAnimations()`，主题只淡出旧画面，动画数不应随单元格数量增长。中间帧检查设置卡片、表格线、输入区和左栏底部，确认滚动位置不变，减少动态效果时立即换色。
- Git 提交按钮用雾蓝和石墨灰两套配色检查。空消息时移动鼠标进出，文字和图标应清晰且背景稳定。在隔离的暂存区有文件时填写消息，核对可用态与悬停态，再清空消息。验证样式无需执行提交。
- 改布局、输入或切换逻辑时，在空白页和输入多行文字后，分别重复侧栏新建、收起左栏后的顶部加号和 Ctrl+K。文字和助手应保留，历史和搜索均无草稿。首次发送后增加一条历史，续聊不重复增加。
- 从历史返回新建应恢复本项目草稿。检查切换助手、切到已有草稿的项目再返回，确认各项目草稿和历史会话的续聊输入互不覆盖。浏览器只验证本地交互。
- 参照[原型](../prototype/index.html)点击输入框右下角，再点模型名，选完应返回强度面板。核对无档位、切换失败与 Esc 逐层返回。切换深浅主题时观察原生标题栏。对话只比视口高几十像素时，滚到顶部切换再返回仍应在顶部。
- 改 Tauri 命令、Channel、进程管理或升级 CLI 时，运行 `bun tauri dev`，在真实窗口核对初始目录、切换项目和受影响操作。内存回放不覆盖进程释放、真实权限策略或跨进程投递。
- 真实发送会消耗用量并留下历史。获准后在一次性目录按[桌面端回归](protocol.md#桌面端回归)用不同测试码验证并发、续聊和停止，停止后再发一轮确认可用。涉及退出清理时检查本轮客户端进程是否退出，区分常驻守护进程。发布或打包入口变化时再按 README 构建，关掉开发服务器后复测 EXE。

## 随行为维护

新增承诺或修 Bug 时，先用最小反例确认失败原因。事件顺序用可控输入复现，避免固定延时。协议样例仅保留必要字段和合成数据。升级后对照[版本记录](protocol.md)复核事件顺序和字段，记录实测范围。

预期变化先核对[产品目标](product.md)和现有调用方，保留未变承诺。迁移实现时随行为移动用例。下线能力前查清共享场景，例如删除某家助手时仍保留通用的会话隔离测试，清理专属样例、命令和文档引用。若同类桌面问题反复漏测或日常反馈明显变慢，再评估增加进程级夹具或拆分专项。
