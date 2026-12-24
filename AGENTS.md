# Creel 开发入口

- 开工先看 [docs/index.md](docs/index.md)，按任务读取对应文档。按 living-context 在原处维护非显然决策、证据和重评条件，区分产品目标和实现现状。
- 用户明确说“发版”时，按 [发版流程](docs/release.md) 预检、整理中文更新日志并执行 `bun run release`，含本次版本与清单提交、推送 main 和 Tag、发布 GitHub Release 及线上验证。默认递增 alpha 序号，指定版本优先。预检、咨询或明确不发布时不推送、不发布。
- 前端用 Bun 与 bun.lock，Rust 用 Cargo 与 Cargo.lock。命令见 [README](README.md)。
- 增删改功能、修复缺陷、重构或调整测试前读[测试维护](docs/testing.md)，同步维护相关用例，日常运行 `bun run verify`。
- 界面和交互以 [prototype/index.html](prototype/index.html) 为准（本机目录 `D:\dev_work\creel\prototype`，含 `theme.css`、`panel.js` 和 `panel.css`）。改动前对照原型，沿用已有操作路径，不另行设计，不把模拟数据带入应用。
- 验证桌面 IPC、启动流程或跨重启状态必须运行真实 Tauri 窗口，浏览器预览不能代替。无 GUI 操控工具时，在 Windows 下用 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>` 启动 `src-tauri/target/debug/creel.exe`（配合 `bun run dev`），通过 CDP 连接断言 IPC、DOM、`localStorage` 与零控制台报错；测试后还原用户 `localStorage` 并关闭测试进程。涉及真实 CLI 请求前注意会消耗账户用量。若 Shell `PATH` 缺 Cargo，先补 `$env:Path = "$HOME\.cargo\bin;$env:Path"`。
