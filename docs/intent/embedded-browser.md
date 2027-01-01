# Creel 内置开发浏览器架构

适用 Windows 桌面端 | 支持 HTTP(S) 网页与搜索，跨屏 DPI 待验 | 更换右栏宿主、升级 Tauri/Wry、改变登录隔离要求或完成前台实测时重评

**一个项目可以有多个浏览器标签，一个窗口同一时刻最多显示一个网页。** 复用现有右栏、Tauri 和系统 WebView2。React 决定当前应该展示什么，Rust 管理原生视图，WebView2 报告实际地址、标题和加载结果。跨项目共享浏览器站点数据，主界面保留独立存储。

从右栏 `+` 打开浏览器，输入 `localhost:5173`，在聊天旁观察热更新。切换到 Git 后网页保活，切回继续使用。切换项目时只看到目标项目的标签，回到原项目能找回页面。关闭标签释放实例，退出后不恢复地址或标签。也可直接访问外站文档和内部系统。[产品范围](../product.md)的排期另行维护。

## 状态与职责

```text
React 主视图
  DockState ── 项目标签、当前会话选中的标签
  BrowserTab ─ 地址输入、前进后退、刷新、加载与错误、打开 DevTools
  BrowserHost ─ 汇总标签集合、可见目标、内容矩形与遮挡
      │  仅 main 可发起操作               ↑ 仅向 main 回传状态
Rust  BrowserManager ─ 实例表、来源校验、创建与销毁、可见性
      └─ Windows 适配代码 ─ Wry 子视图 / WebView2 事件
             ├─ 网页 A，浏览器 Profile
             └─ 网页 B，同一浏览器 Profile
```

以上名称表示建议的职责，首版用一个 React 协调组件和一个 Rust 模块即可。通过主视图的 `with_webview` 获取 WebView2 环境，直接用 Wry 创建、布局和释放网页子视图。网页不注册到 Tauri 的视图集合。原生对象及事件注册留在其所属线程，异步命令不持锁等待 UI 线程。沿用[桌面架构](../architecture.md)，不打包另一套 Chromium，不新增常驻自动化进程。iframe 会受目标站嵌入限制，独立窗口无法满足并排操作。

| 状态 | 唯一写入者 | 约束 |
| --- | --- | --- |
| 标签归属与选中项 | [dock.ts](../../src/dock.ts) | 注册 `browser` 为项目级、非单例。沿用 `activeByCtx`，同项目各会话可选中不同标签。复用 [DockPanel](../../src/DockPanel.tsx)，不嵌套第二套标签栏 |
| 地址栏草稿 | React，按标签保存 | 常见本地地址补 HTTP，普通域名补 HTTPS，显式协议原样解析。关键词提交给必应。单标签内网主机需带协议、端口或末尾斜线，避免按关键词搜索。输入中不被重定向覆盖，Esc 回到已提交地址。空白页先聚焦地址栏，首次有效导航才分配实例 |
| 地址、标题、前进后退能力、加载结果 | 网页原生事件，经 Rust 汇总 | 区分请求地址、实际地址、最后一次失败。覆盖重定向、同文档导航和取消。连接失败保留输入与重试入口，HTTP 错误页仍由站点展示 |
| 实例与实际可见性 | Rust | 绑定主窗口、项目、标签和实例代次。原生标签由 Rust 分配，前端不能指定任意目标 WebView。隐藏不等于暂停或卸载 |

### 最小通信契约

- **同步宿主状态**。主界面同步完整浏览器标签清单、唯一展示目标或空值、物理像素矩形及递增序号。清单取自全部 `state.tabs`，只用 `visibleTabs` 判断展示资格，否则切项目会误销毁旧页。首次连接及成员变化时传清单，几何变化只传目标与矩形。成员变更必须有序交付，不能被更新的几何帧覆盖。主界面重载时重新建立宿主身份，清理上一轮失主实例。
- **操作页面**。导航、后退、前进、刷新、聚焦、打开开发者工具均校验归属和实例代次。导航可触发首次创建。创建中再次提交只保留最新目标。显示前先隐藏旧视图、设置新矩形，重新确认仍为当前目标，再显示。切换本身不夺焦点。
- **回传快照**。Rust 定向向主视图发送带标签、代次、修订号的完整页面状态。先订阅再取快照，忽略旧修订。导航完成按原生导航 ID 归并，避免前一次取消冲掉新页面的加载状态。首版不向 Agent 暴露操作接口。
- **关闭优先**。关闭标签或移除项目先撤销实例资格，再注销回调、关闭视图。创建晚到则直接销毁，销毁失败保留清理记录并报告。网页进程异常时显示失败与重建入口，不自动重放表单。主界面卸载或应用退出回收全部实例。

例如 A 页还在创建时切到 B 项目，A 创建完成只能隐藏。此时若已移除 A，结果直接回收。即使新开的标签有相同地址，旧回调也不能更新新页。React 重渲染、动画和组件卸载都不单独决定实例生死。

## 数据与权限边界

**首选一个数据目录、两个 Profile。** 主视图保留默认 Profile，所有网页用同一个固定的非默认 Profile 名 `creel-browser-v1`，跨项目复用。标签按项目管理，不提供项目间的账号隔离。不要按标签随机生成 Profile，也不为保留会话 Cookie 常驻空白页。

[WebView2 多 Profile](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/multi-profile-support)允许分别存储站点数据。[本仓库锁定版本](../../src-tauri/Cargo.lock)的初版实验调用链为 Tauri 2.13.1 `WebviewBuilder::profile_identifier` → tauri-runtime-wry 2.14.0 `with_profile_name` → Wry 0.58.2 `SetProfileName`。现用 Wry 直接指定名称。Tauri 源码注明旧于 WebView2 101 的运行时会忽略配置。先创建不含外部内容的视图，确认实际 Profile 符合预期再导航。无法确认时禁用浏览器并提示原因，聊天继续工作。只有实测无法满足隔离时再评估独立数据目录及额外进程成本。

Profile 只解决站点数据问题。开放任意网页前还需分别验证以下路径。

| 路径 | 首版处理 |
| --- | --- |
| IPC 与事件 | [能力配置](../../src-tauri/capabilities/default.json)按[主视图](https://v2.tauri.app/reference/acl/capability/)授权，移除窗口级授权。[命令入口](../../src-tauri/src/main.rs)校验真实调用视图。主视图只加载可信应用内容，禁止被网页导航替换。审计现有全局广播，敏感事件只发给可信接收者 |
| 导航与内部资源 | 普通网页允许 HTTP(S) 导航。独立保护应用资源、IPC 和[附件协议](../../src-tauri/tauri.conf.json)。核验顶层、子框架、重定向和子资源，不能只检查地址栏。不向网页注册任何 Creel 资源协议。若仍能加载内部资源，暂停开放任意网页 |
| 新窗口与外部动作 | 常规用户点击的新链接优先在来源项目新标签打开，来源失效则丢弃。不能安全还原 opener、空白弹窗或 POST 时明确拒绝，不擅自转换为 GET。禁止自动拉起外部程序。下载、摄像头、麦克风等未设计授权流程的能力默认拒绝 |
| 调试 | 仅用户主动操作当前页时打开原生 DevTools。发行构建需单独验证 `devtools` 特性对主界面快捷键的影响。CDP 调试端口只用于隔离测试，正式运行不开放 |

依据 [WebView2 安全指南](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security)。Windows 适配代码独立于 Dock 和状态契约。

## 布局、遮挡与焦点

1. 工具栏与地址栏由 React 绘制。测量工具栏下方内容区，按实际缩放换算并取整四条边。尺寸变化用 ResizeObserver，拖动、过渡、位置变化和 DPI 切换期间按帧测量，结束补一次。相同矩形不发送，积压时只保留最新值。零面积、右栏关闭或当前页失去展示资格时立即隐藏。
2. 按原计划先在前台暴露遮挡，记录设置、搜索、图片预览、右键菜单、模型选择器和拖放区域的真实冲突。若复现，仅登记会盖住网页的浮层。全窗模态遮罩覆盖整页，局部浮层按相交区域判断。最后一个冲突消失再恢复，恢复前重查当前标签。无关菜单不影响网页。
3. 先测直接隐藏和恢复。若出现可见闪烁，再评估按需使用最后一帧占位，仅保存在内存，导航和销毁时清除。首版不做周期截图。
4. 空白标签焦点给地址栏。点击网页才交给网页，隐藏前若焦点仍在网页内则转交主视图，尊重用户刚选中的输入框或弹窗。Esc 优先关闭当前浮层或取消地址编辑，网页内按键默认交给网页。只为实测必要的宿主快捷键建立原生转发，避免双触发。

## 标杆中值得迁移的部分

| 源码与依据 | 取舍 |
| --- | --- |
| VS Code [架构](https://github.com/microsoft/vscode/blob/19202fa5a840df09446f3f1804fb5ecf3e6a9d9e/.github/skills/integrated-browser/SKILL.md)、[视图宿主](https://github.com/microsoft/vscode/blob/19202fa5a840df09446f3f1804fb5ecf3e6a9d9e/src/vs/workbench/contrib/browserView/electron-browser/webContentsViewHost.ts)、[遮挡判断](https://github.com/microsoft/vscode/blob/19202fa5a840df09446f3f1804fb5ecf3e6a9d9e/src/vs/workbench/contrib/browserView/electron-browser/overlayManager.ts) | 原生页面由宿主管理，前端负责协调几何、遮挡和焦点。Creel 只有一个右栏展示区域，先省去编辑器贡献系统和 Playwright 共享进程 |
| ZCode [实例管理](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/packages/desktop/src/main/browserView/browserGuestManager.ts)、[资源策略](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/docs/browser-use/2026-07-31-browser-tab-residency-budget-spec.md) | 借鉴归属校验、代次与迟到回调处理。不照搬 32 页上限及自动关页，开发页可能有未提交表单。出现持续资源压力时先测稳定负载，再考虑提示用户主动关闭 |
| DSH Desktop [侧栏浏览器](https://github.com/dataelement/dsh-desktop/blob/dfa0b49f5ad0055a563b259fa9f871d59f3aeb8b/src/main/sidebar-browser.ts) | 借鉴创建、绑定和释放时核对所有者。它按工作区分区，Creel 按主界面和网页分区，满足跨项目复用登录的选择 |

首版不做项目地址记忆、移动端预览、截图加入草稿、收藏、历史管理、密码管理、扩展或 Agent 操控。将来确需 Agent 使用时，单独设计用户授权、会话与标签绑定、撤销和审计。共享登录态不授予任何 Agent 访问权。

## P0 后台实验记录

2027-01-01，Windows，Tauri 2.13.1、Wry 0.58.2、WebView2 159.0.4402.78。在含 P0 实验代码的工作区中，使用 PowerShell 子会话设置 `$env:CREEL_BROWSER_PROBE='1'`，运行 `bun run dev:verify node scripts/browser-probe.mjs`。仅 Windows debug 验证实例注册实验命令 `browser_probe`。实验脚本在真实右栏预留 40 CSS 像素工具栏，分别加载不同端口及与主界面同源的受控本地页。

### 初版 Tauri 子视图（已替换）

- 拖动分隔线、最大化、还原及 CDP 模拟 1000 像素窄窗后，将内容区换算成物理像素传入子视图，原生位置与尺寸读回一致。只测了布局稳定后的同步，连续动画跟随、跨屏 DPI、项目切换及移除还需验证。
- 两页共存时隐藏再显示保留页面状态，关闭后 CDP 目标消失，同名重开没有旧页面变量。WebView2 控制器报告已隐藏时，页面仍报告 `document.hidden === false`。显隐以宿主为准。
- 初始、打开一页、隐藏、两页共存、关闭两页的渲染进程数依次为 1、2、2、3、1。一次采样中 WebView2 进程合计私有内存依次为 430、469、480、507、623 MiB。期间有窗口缩放，关闭后立即取样，无法据此估算稳定开销或判断泄漏。
- 两页的 `initial_folder`、窗口最大化查询、事件订阅均遭拒，主界面文件夹查询、窗口查询及主题命令成功。基线实验统一指定 WebView2 数据目录，未设置独立 Profile，同源子页能读取主界面写入的 localStorage 测试标记。下方补充实验验证了独立 Profile 的效果，内部资源协议、事件与新窗口仍需分别验证。
- Tauri 在同窗多视图时无法通过 `get_webview_window` 找到宿主。主题命令从调用视图取窗口，实验构建的托盘逻辑直接取窗口。后台实例禁用托盘，仍需前台复核。
- Wry 0.58.2 的 `src/webview2/mod.rs` 仅实现了打开 DevTools，关闭为空操作，打开状态恒为假。工具栏先按“打开开发者工具”设计。焦点、浮层、DevTools 窗口归属与销毁待前台实测。

### 同源存储补充实验

2027-01-01，同一运行时，使用 P0 临时副本，在所有测试子视图的 builder 上加 `.profile_identifier([47; 16])`，主视图保持默认。测试 ID 仅用于复现。主界面和子页使用完全相同的协议、主机与端口，写入同名 localStorage 键、会话 Cookie 和带 `Max-Age=3600` 的持久 Cookie。两轮独立临时目录均观察到以下结果。

1. 子页 A 看不到主界面的标记。A 写入后，同 Profile 的子页 B 能读到 A 的三项数据，主界面仍为原值。子页命令、窗口查询与事件订阅仍被拒绝。
2. 关闭 A、B 后在同一应用进程重建 C，localStorage 与持久 Cookie 仍在，会话 Cookie 已消失。最初假设最后一页关闭后会话 Cookie 仍保留，实测不成立。不能承诺所有站点免重新登录。
3. 未测跨应用重启、真实账号、所有存储类型与旧运行时。当前回归覆盖 Profile 共享、隔离和关闭重开后的持久数据。

### 选用 Wry 直接创建网页子视图

独立 Profile 解决了同源存储问题，但 Tauri 2.13.1 的 `manager/webview.rs` 为子视图注册了应用级协议。实测在主界面授权的临时目录创建一张 PNG，主界面与跨端口 Tauri 子页均能通过同一附件 URL 解码该图片。IPC 授权无法替代附件隔离。这是调整底层方案的决定性证据。

[当前实验](../../src-tauri/src/browser_probe.rs)通过 `with_environment` 复用主视图的 WebView2 环境，在 UI 线程调用 Wry 的 `build_as_child`，读回 Profile 名匹配后才加载测试地址。未向网页注册 Tauri 桥、资源协议或事件监听，宿主仍是单个 Tauri WebviewWindow，无需修改托盘和主题逻辑。Wry、webview2-com 和 windows-core 使用锁文件已有版本，已成为 Windows 直接依赖。实验命令仍仅在启用 browser-probe 的 debug 验证实例中可用。

[回归脚本](../../scripts/browser-probe.mjs)先确认主界面能解码测试 PNG，再确认同源和跨端口网页均无法解码。测试页请求新窗口时，宿主拒绝默认弹窗，将来源标签与 URL 发给主界面。实验只加载受控本地地址，未开放真实站点。尚需在正式入口核验新标签创建、子框架与重定向、外部程序、下载与权限处理。

## 正式入口现状

[右栏](../../src/DockPanel.tsx)保留各项目浏览器的地址草稿。[宿主协调](../../src/BrowserPane.tsx)先订阅再连接，串行发送成员、几何和操作，按代次、修订号合并命令快照与事件。[Windows 宿主](../../src-tauri/src/browser.rs)在 UI 线程管理 Wry 实例，主文档重新加载与退出均清理实例。主视图导航仅允许应用入口，应用事件定向发给 main。

公网、内网和本机共用 HTTP(S) 导航策略。禁止带用户凭据的 URL 和 tauri.localhost、asset.localhost、ipc.localhost 内部主机，同样检查重定向与子框架。此限制针对导航，网页仍可请求网络资源。Profile 读回不匹配、必要事件不可注册时不加载页面。普通新标签链接通过点击处理转交来源标签，原生弹窗默认拒绝，避免把 POST 改成 GET。未提供项目间登录隔离。DevTools 从工具栏调用当前页的 OpenDevToolsWindow，不开启全局 devtools 特性。

2027-01-01，WebView2 159.0.4402.78，使用[正式入口回归](../../scripts/browser-smoke.mjs)（另设 `CREEL_BROWSER_ONLINE=1` 可加测公网和搜索）在独立后台窗口验证本机页面、事件流更新、地址草稿、同文档历史、重定向、404、断线重试、切换项目、关闭和重载、渲染进程退出后手动重建。同源主界面存储与测试附件不可读，两个同源网页共享存储。仅 debug 验证实例回传控制器 IsVisible 和物理矩形，检查设置、搜索弹窗和最大化还原。验证实例还读回 WebView2 下载取消标志，测试外部协议被拦截且原页面地址未变。

同日用独立前台实例在 125% 缩放下实测。鼠标点击网页输入框后输入文本，再点击地址栏，焦点随点击切换。设置始终最小化到托盘，关闭后主窗口从 Windows 可见窗口清单消失，此时主页面仍报告 document.hidden 为 false。通过测试实例托盘图标恢复后窗口重新获得焦点，页面输入保留。DevTools 窗口标题匹配测试页端口及路径，关页后该窗口消失。未测试真实账号、已注册外部应用、跨应用重启或发行构建。Windows 仅枚举到一台显示器，跨屏 DPI 未验，该项影响布局验收，独立于导航范围。

## 实施与验收顺序

| 阶段 | 通过条件 |
| --- | --- |
| P0 补验 | 受控测试页验证 Profile 实际身份、不可用时停止加载、主界面事件及附件隔离、新窗口与外部动作策略。前台核对焦点、托盘、跨屏 DPI、DevTools 归属与关闭、浮层冲突。记录运行时版本和失败步骤，隔离回归时暂停开放外站 |
| P1 入口 | 在右栏补充入口、导航、加载与失败状态。走通打开本地服务、切回对话、换项目、重试和关页。用前台证据确定遮挡处理范围 |
| P2 实现 | 先打通单页导航和销毁，再接多标签、项目移除、布局动画、异常恢复及权限回归。保持 Wry 直接创建子视图，保留实验命令的验证环境限制 |
| 交付验证 | 按[测试维护](../testing.md)运行 `bun run verify` 覆盖 Dock、实例代次、乱序与权限，运行 `bun run test:desktop` 回归已有功能。再用 `bun run dev:verify` 在正式入口验证热更新、重定向、历史导航、同源存储、快速切换及关闭。前台验收动画中间帧、真实输入和多显示器，另验跨重启与发行构建 |
