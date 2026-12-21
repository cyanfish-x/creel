# Creel

简体中文 · [English](README.en.md)

Creel 是一款 Windows 桌面客户端，让你在同一个窗口里使用 Codex 和 Antigravity。每段对话都有独立的草稿和上下文。你可以让 Codex 继续分析代码，同时切到另一段对话向 Antigravity 提问，再回来查看流式回复。

## 从源码启动

准备 Windows x64、WebView2、Bun 1.3.14、Rust stable（MSVC 工具链）、Visual Studio C++ 生成工具和 Windows SDK。要发送消息，请先在本机安装并登录准备使用的 CLI（`codex.exe` 或 `agy.exe`），确保 Creel 能通过 `PATH` 找到它。

在 PowerShell 中运行以下命令。如果 Cargo 已在 `PATH` 中，可略过第一行。

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

## 开始对话

1. 选择助手，点击输入框上方的项目名，选择可信的工作目录。
2. 输入问题，按 `Enter` 发送，按 `Shift + Enter` 换行。发送消息会调用本机 CLI，可能消耗账户额度。
3. 在侧栏新建或搜索对话。已有消息时切换助手会新建对话。要中断生成，请在对应对话中点击停止，再退出应用。

**权限与历史**

Creel 向 Codex 请求只读沙箱，Antigravity 沿用本机 CLI 配置。Creel 会拒绝交互式权限请求，已获授权的工具仍可能运行。应用运行期间可以继续之前的对话。重启后，Creel 会清空会话列表，原生 CLI 可能仍保留历史。

## 开发与验证

前端使用 React 和 Bun，桌面端使用 Tauri 2 和 Rust。在项目根目录按需运行下列命令。

| 命令 | 用途 |
| --- | --- |
| `bun run verify` | 依次运行 TypeScript 检查、Bun 测试和 Rust 测试，无需登录 CLI |
| `bun run dev` | 在 1420 端口预览界面，浏览器无法调用桌面命令 |
| `bun tauri dev` | 启动真实桌面窗口，验证目录选择和 CLI 对话 |
| `bun tauri build --no-bundle` | 生成 `src-tauri/target/release/creel.exe` |

[交互原型](prototype/index.html)还展示了右侧工具面板、模型调节和权限审批，这些功能尚未接入桌面端。进一步了解[项目文档](docs/index.md)、[架构决策](docs/architecture.md)和[测试方法](docs/testing.md)。
