# Creel 开发入口

- 开工先看 [docs/index.md](docs/index.md)，按任务读取对应文档。按 living-context 在原处维护非显然决策、证据和重评条件，区分产品目标和实现现状。
- 前端用 Bun 与 bun.lock，Rust 用 Cargo 与 Cargo.lock。命令见 [README](README.md)。
- 增删改功能、修复缺陷、重构或调整测试前读[测试维护](docs/testing.md)，同步维护相关用例，日常运行 `bun run verify`。
- 界面和交互以 [prototype/index.html](prototype/index.html) 为准（本机目录 `D:\dev_work\creel\prototype`，含 `theme.css`、`panel.js` 和 `panel.css`）。改动前对照原型，沿用已有操作路径，不另行设计，不把模拟数据带入应用。
- 验证桌面 IPC 必须运行真实 Tauri 窗口，浏览器预览不能代替。真实 CLI 请求会消耗账户用量。
