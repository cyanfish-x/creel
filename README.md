# Creel

Windows 本地桌面客户端，在独立会话中使用 Codex 与 Antigravity。当前里程碑是原生 CLI 的文字对话链路。见[项目知识入口](docs/index.md)。

## 启动

需要 Windows x64、WebView2、已登录的原生 CLI。开发还需 Bun 1.3.14、Rust stable MSVC、Visual Studio C++ 工具及 Windows SDK。在项目根目录使用 PowerShell。若 Cargo 已在 PATH 中，可略过第一行。

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
bun install --frozen-lockfile
bun tauri dev
```

输入框上方显示当前工作目录，可点击项目名选择目录。发送会调用当前用户的原生 CLI，可能使用会员额度。Codex 请求只读沙箱，Agy 继承原生配置。应用拒绝交互式权限请求，已获授权的原生工具仍可能运行。只在可信目录使用。

切换到其他对话后，正在生成的会话仍会继续。重启应用会丢失本地会话列表，原生 CLI 可能保留历史。不要在运行中关闭应用来代替停止任务。

## 验证与构建

```powershell
bun run verify
bun tauri build --no-bundle
```

日常运行 `bun run verify`，依次检查 TypeScript、Bun 测试和 Rust 测试，无需登录 CLI。单项复现与桌面验收见[测试维护](docs/testing.md)。

发布构建使用第二条命令，生成 src-tauri/target/release/creel.exe。单独运行 bun run dev 仅供浏览器预览。前端使用 Bun 原生 HTML 入口，开发端口 1420。
