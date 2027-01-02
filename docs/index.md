# 项目知识入口

| 要判断的事情 | 直接证据 | 使用边界 |
| --- | --- | --- |
| Creel Dock 桌面悬浮栏 | [果冻鲨与交互设计](intent/creel-dock.md)、[多任务交互原型](creel-dock.html) | B 版形象、会话状态、重力回收与队列补位。独立浏览器原型，尚未接入桌面应用 |
| 内置网页浏览器选型与边界 | [开发浏览器架构](intent/embedded-browser.md) | 项目级右栏标签、Rust 管理子视图、网页共享独立 Profile。支持公网、内网、本机网页与必应搜索，后台验证覆盖同源存储、附件隔离与原生布局。单屏前台焦点、托盘与 DevTools 已验，跨屏 DPI 待验 |
| 当前能用什么，如何启动 | [README](../README.md)、[界面](../src/main.tsx)、[桌面命令](../src-tauri/src/main.rs) | Codex、Antigravity 与 ZCode Desktop 内置 CLI 支持对话、环境检测、手动定位、模型与档位、原生历史和续聊。安装、登录、审批、附件、技能与用量能力按助手区分，ZCode 验证边界见[协议实测](protocol.md#creel-适配器验证) |
| 桌面更新、签名与发版 | [发版流程](release.md)、[更新日志](../CHANGELOG.md)、[发版脚本](../scripts/release.ts) | Windows x64，首次签名发布后启用 main 根目录清单 |
| 产品范围和交互 | [验收场景](product.md) | 0.1 目标。在线编辑文件及部分跨重启布局/草稿持久化尚未接入 |
| 技术选型与进程生命周期 | [架构决策](architecture.md)、[协议实现](../src-tauri/src/agent.rs) | 先看实现边界再推断资源开销 |
| 主轮结束后子 Agent 丢失、后台回传与进程复用 | [运行时生命周期设计](intent/runtime-lifecycle.md) | 含三种原生 CLI 的两轮实验。M1～M5 已落地，跨项目共享仍需隔离验证 |
| 右栏子 Agent 会话观察视图 | [子 Agent 右栏设计](intent/subagent-side-tabs.md) | 复用主会话渲染与右栏 `chat` 作用域标签，按需只读订阅；覆盖 Codex、ZCode V4 与 Antigravity 追踪 |
| 会话治理与多 Agent 适配器演进 | [设计方案](intent/agent-adapter-and-sessions.md)、[外部 ACP 接入规范](acp-extension.md) | M0~M3 已落地（四源会话治理、内部适配器抽象、通用外部 ACP 接入） |
| 升级 CLI、排查丢消息或停止失败 | [本机协议实测](protocol.md) | 旧版 Node 探针的观察只适用于记录版本。重测时区分原生协议可用和桌面端已接入 |
| 选择测试、复现失败、维护用例 | [测试维护](testing.md) | 区分离线回放、桌面交互与真实 CLI 验收 |

新增经验优先修订对应记录。CLI 版本、框架或会话生命周期变化后，按实际影响复测，并同步说明仍未验证的部分。
