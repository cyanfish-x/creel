<p align="center">
  <img src="src/logo.svg" width="88" height="88" alt="Creel">
</p>

<h1 align="center">Creel</h1>

<p align="center">
  <strong>一个窗口，同时使用 Codex 和 Antigravity。</strong><br>
  为 Windows 打造的桌面客户端，沿用你已登录的本机 CLI。
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a>
  &nbsp; | &nbsp;
  <a href="#快速开始">快速开始</a> · <a href="docs/index.md">项目文档</a>
</p>

## 多段对话，各自独立

请 Codex 追踪一次请求的调用链，同时让 Antigravity 检查哪些分支缺少测试。两段对话可以并行，切回来时，没写完的追问还在原处。

- **按项目整理对话**。侧栏按工作目录分组，支持筛选、时间排序、未读提醒与全文搜索原生历史。
- **随时切换助手**。对话开始后，切换助手会在同一项目下新开一段对话，原来的上下文和草稿各自保留。
- **独立控制回复**。切换对话后，回复仍会持续生成。点击停止只会中断当前回复。
- **内置审阅工具**。右侧栏支持动态标签页，提供 Git 面板、CodeMirror 只读文件浏览器、Markdown 与图片预览，输入框支持 `@` 文件引用和 `/` 技能命令。

## 快速开始

### 1. 准备环境

| 环境 | 要求 |
| --- | --- |
| 系统 | Windows x64、WebView2 |
| 开发工具 | Bun 1.3.14、Rust stable（MSVC）、Visual Studio C++ 生成工具、Windows SDK |
| 助手 | 安装并登录要使用的 CLI，确保能从 `PATH` 找到 `codex.exe` 或 `agy.exe` |

### 2. 从源码启动

在 PowerShell 中运行。如果 Cargo 已在 `PATH` 中，可跳过第一行。

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

### 3. 开始第一段对话

点击顶栏项目名，选择「打开文件夹」并选取可信的工作目录（也支持无项目会话）。在输入框右下角的助手图标与模型名处切换助手、模型和推理强度；可用档位随模型变化，生成中的调整从下一轮生效。点击输入框左下角的 `+` 菜单可管理常用入口，输入 `@` 引用项目文件，输入 `/` 调用技能命令。

试着问一句「这个项目从哪里启动？请列出入口文件和调用顺序。」按 <kbd>Enter</kbd> 发送，按 <kbd>Shift</kbd> + <kbd>Enter</kbd> 换行。

> [!IMPORTANT]
> 发送消息会调用本机 CLI，可能消耗账户额度。Creel 默认将 Codex 设为「只读」、Antigravity 设为「请求批准」，并支持交互式审批与在设置面板或会话中切换权限模式。

### 会话与历史

Creel 直接读取两家 CLI 的原生会话列表与只读历史，支持跨重启查看和续聊，并在本地缓存会话列表以加快启动和搜索。退出前请先停止仍在生成的回复；已打开项目列表、布局状态、未发送草稿和默认模型/档位暂未跨重启持久化。

## 开发与验证

Creel 使用 React 和 Bun 构建界面，通过 Tauri 2 和 Rust 调用本机 CLI。以下命令均在项目根目录运行。

| 命令 | 用途 |
| --- | --- |
| `bun run dev` | 在 1420 端口预览界面，仅限浏览器交互 |
| `bun tauri dev` | 启动桌面应用，验证目录选择和 CLI 对话 |
| `bun run verify` | 依次运行 TypeScript 检查、Bun 测试和 Rust 测试，无需登录 CLI |
| `bun tauri build --no-bundle` | 生成 `src-tauri/target/release/creel.exe` |

[架构决策](docs/architecture.md) · [CLI 协议](docs/protocol.md) · [测试指南](docs/testing.md) · [产品规划](docs/product.md)
