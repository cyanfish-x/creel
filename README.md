<p align="center">
  <img src="src/logo.svg" width="88" height="88" alt="Creel">
</p>

<h1 align="center">Creel</h1>

<p align="center">
  <strong>一个窗口，同时使用 Codex、Antigravity 和 ZCode。</strong><br>
  为 Windows 打造的轻量桌面客户端，直接沿用你已登录的本机 CLI。
</p>

<p align="center">
  <a href="https://github.com/cyanfish-x/creel/releases"><strong>下载 Windows 预览版</strong></a>
  &nbsp; · &nbsp;
  <a href="#快速开始">快速开始</a>
  &nbsp; · &nbsp;
  <a href="#核心功能">核心功能</a>
  &nbsp; · &nbsp;
  <a href="docs/index.md">项目文档</a>
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a>
</p>

<p align="center">
  <img src="docs/images/creel-zh.png" alt="Creel 工作区界面截图：左侧项目与会话列表，中间 Codex 对话与工具调用，右侧 Git 面板" width="100%">
</p>

## 下载与使用

> [!TIP]
> 目前提供 Windows x64 免安装预览版（便携 `.exe`），下载后双击即可运行。

前往 [GitHub Releases](https://github.com/cyanfish-x/creel/releases) 获取最新版本，或直接下载当前预览版：

- **[下载 Creel v0.1.0-alpha.15 (Windows x64)](https://github.com/cyanfish-x/creel/releases/download/v0.1.0-alpha.15/Creel_0.1.0-alpha.15_windows_x64.exe)**（[版本说明](https://github.com/cyanfish-x/creel/releases/tag/v0.1.0-alpha.15) · 可选 [SHA-256 校验文件](https://github.com/cyanfish-x/creel/releases/download/v0.1.0-alpha.15/SHA256SUMS.txt)）

> [!NOTE]
> 当前预览版 `.exe` 尚未进行代码签名。首次双击若出现 Windows 蓝色拦截弹窗（“Windows 已保护你的电脑”），确认下载自本仓库 GitHub Releases 后，点击「更多信息 → 仍要运行」即可。

### 环境要求

| 项目 | 要求 |
| --- | --- |
| 操作系统 | Windows x64、WebView2（Windows 10/11 通常已预装） |
| 本机助手 | 安装并登录 Codex CLI、Antigravity CLI 或 ZCode Desktop 中的任意一个 |

使用 ZCode 时，请先在桌面端配置可用模型，并确保系统能从 PATH 找到 Node.js（已测试 22.22.0）。如果自动检测失败，可在设置中选择安装目录内的 `ZCode.exe`。环境检测只确认内置 CLI 可以启动，账号和套餐由 ZCode 管理。

在新对话的助手菜单中选择 ZCode，可切换模型和推理档位，选择变更前确认、自主模式（默认）或完全访问，或从侧栏打开原生历史继续聊天。支持向视觉模型发送图片、通过输入框的 `/` 菜单引用技能、全文搜索和按来源查看 Token 统计。首次搜索或统计时会在本机建立会话正文索引。在“上下文与用量”中可查看已配置的 Z.ai、智谱 GLM Coding Plan 剩余额度和重置时间。仅支持可直接读取的官方配置，使用加密凭据或团队套餐时请在 ZCode 查看。避免同时在两个客户端向同一会话发送消息。

## 核心功能

让 Codex 追踪一次请求的调用链，同时让 Antigravity 检查哪些分支缺少测试。两段对话可以并行运行，切回来时，没写完的追问和阅读位置都在原处。

- **双助手并行与独立控制** — 侧栏按项目分组，支持筛选、排序、未读提醒与全文搜索原生历史。切换对话不会中断后台流式回复，点击停止只会中断当前轮次。
- **内置审阅工作区** — 右侧栏支持动态标签页，集成 Git 面板（状态、暂存、提交与历史）、CodeMirror 只读文件浏览器、Markdown / 图片预览与紧凑 Diff 视图；输入框支持 `@` 引用文件与 `/` 调用技能命令。
- **图片附件与存储管理** — 支持粘贴图片并发送给支持视觉输入的助手、在历史中回显并通过灯箱缩放拖动；内置 SHA-256 去重、超限与过期自动淘汰、自定义存储目录迁移和空间清理。
- **CLI 环境检测与引导** — 启动引导与设置面板自动探测 `codex` / `agy` 安装与登录状态，支持手动定位可执行文件与一键无黑框登录。
- **双语界面与用量统计** — 内置简体中文与英文界面，默认跟随系统语言并支持在设置中实时切换；提供 Token 用量统计面板，按模型、时间与项目汇总历史消耗。
- **权限可控与跨重启续聊** — 默认将 Codex 设为「只读」、Antigravity 设为「请求批准」，支持交互式审批与按会话切换权限。直接读取两家原生会话历史，并持久化已打开项目、布局状态、未发送草稿与默认模型/推理档位。

## 快速开始

1. **启动 Creel**：运行下载的 `Creel_0.1.0-alpha.15_windows_x64.exe`（或按下方说明从源码启动）。首次运行引导会检查本机 CLI 状态。
2. **打开项目**：点击顶栏项目名，选择「打开文件夹」并选取工作目录（也支持无项目对话）。
3. **选择助手与模型**：在输入框左下角设置权限模式，在右下角切换助手、模型和推理强度；生成中调整的档位从下一轮生效。
4. **开始对话**：输入 `@` 引用项目文件，输入 `/` 调用技能命令，粘贴截图直接附带图片。按 <kbd>Enter</kbd> 发送，按 <kbd>Shift</kbd> + <kbd>Enter</kbd> 换行。

> [!IMPORTANT]
> 发送消息会调用本机 CLI，可能消耗账户额度。退出程序前，请先停止仍在生成的回复。

## 从源码构建

面向开发者或希望自行构建的用户。额外需要安装 **Bun 1.5.0**、**Rust stable（MSVC）**、**Visual Studio C++ 生成工具**与 **Windows SDK**。

在 PowerShell 中运行（如果 Cargo 已在 `PATH` 中，可跳过第一行）：

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

### 常用命令

Creel 使用 React 与 Bun 构建界面，通过 Tauri 2 和 Rust 调用本机 CLI。

| 命令 | 用途 |
| --- | --- |
| `bun run dev` | 在浏览器中预览界面（无桌面 IPC 与 CLI 调用） |
| `bun tauri dev` | 启动桌面应用，验证目录选择、Git 与真实 CLI 对话（端口被占用或保留时自动换端口） |
| `bun run verify` | 依次运行 TypeScript 检查、Bun 测试与 Rust 测试（无需登录 CLI） |
| `bun tauri build --no-bundle` | 生成 `src-tauri/target/release/creel.exe` |

## 更多文档

[项目知识入口](docs/index.md) · [架构决策](docs/architecture.md) · [CLI 协议实测](docs/protocol.md) · [测试维护](docs/testing.md) · [产品规划](docs/product.md)
