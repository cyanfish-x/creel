# Creel 测试维护

在仓库根目录按 [README](../README.md) 配好 Bun、Cargo、Windows 编译工具并安装依赖。提交前跑 `bun run verify`。任一步失败都会中止，修复后重跑整条命令。首次编译可能下载依赖，测试本身不启动 CLI、不读取账户。

## 定位失败

| 改动或现象 | 最短入口 | 观察点 |
| --- | --- | --- |
| 更新与发版 | `bun test tests/desktopUpdate.test.ts tests/updater.test.tsx tests/release.test.ts` | 验证轮询、手动检查、安装互斥和版本清单，桌面与签名按[发版流程](release.md)隔离验证 |
| React 调用方与事件类型 | `bun run check` | 检查 src 中的类型，JSON 实际字段还需协议测试 |
| 串流、停止状态回退、拒绝提示消失 | `bun test tests/chat.test.js` | [交错事件](../tests/chat.test.js)驱动[会话更新](../src/chat.ts)，核对目标轮、其他会话和草稿 |
| 表格、代码、工具分段、切换模型 | `bun test tests/render.test.tsx` | [渲染用例](../tests/render.test.tsx)覆盖分块 Markdown、HTML 隔离与档位变化，实际样式在桌面复核 |
| 提前停止 | `cargo test --manifest-path src-tauri/Cargo.toml codex_stop_waits_for_started` | 回执到达后请求停止，收到 started 前不能中断，之后只发一次，核对两个 ID 和终态 |
| 续聊重复、审批和断流 | `cargo test --manifest-path src-tauri/Cargo.toml agent::tests` | [协议用例](../src-tauri/src/agent/tests.rs)通过内存读写运行[真实协议循环](../src-tauri/src/agent.rs)，比较出站请求、界面事件和返回值 |

筛选时核对输出中的用例名，零条执行不算通过。排查重复消息可先筛 `agy_resume`，若事件里混入旧答案，检查 load 与 prompt 的先后。若离线通过而桌面仍重复，继续查 Channel 绑定的会话和轮次。

## 何时扩大验证

- 改布局、输入或切换逻辑时，在空白页和输入多行文字后，分别重复侧栏新建、收起左栏后的顶部加号和 Ctrl+K。文字和助手应保留，历史和搜索均无草稿。首次发送后增加一条历史，续聊不重复增加。
- 从历史返回新建应恢复本项目草稿。检查切换助手、切到已有草稿的项目再返回，确认各项目草稿和历史会话的续聊输入互不覆盖。浏览器只验证本地交互。
- 参照[原型](../prototype/index.html)点击输入框右下角，再点模型名，选完应返回强度面板。核对无档位、切换失败与 Esc 逐层返回。切换深浅主题时观察原生标题栏。对话只比视口高几十像素时，滚到顶部切换再返回仍应在顶部。
- 改 Tauri 命令、Channel、进程管理或升级 CLI 时，运行 `bun tauri dev`，在真实窗口核对初始目录、切换项目和受影响操作。内存回放不覆盖进程释放、真实权限策略或跨进程投递。
- 真实发送会消耗用量并留下历史。获准后在一次性目录按[桌面端回归](protocol.md#桌面端回归)用不同测试码验证并发、续聊和停止，停止后再发一轮确认可用。涉及退出清理时检查本轮客户端进程是否退出，区分常驻守护进程。发布或打包入口变化时再按 README 构建，关掉开发服务器后复测 EXE。

## 随行为维护

新增承诺或修 Bug 时，先用最小反例确认失败原因。事件顺序用可控输入复现，避免固定延时。协议样例仅保留必要字段和合成数据。升级后对照[版本记录](protocol.md)复核事件顺序和字段，记录实测范围。

预期变化先核对[产品目标](product.md)和现有调用方，保留未变承诺。迁移实现时随行为移动用例。下线能力前查清共享场景，例如删除某家助手时仍保留通用的会话隔离测试，清理专属样例、命令和文档引用。若同类桌面问题反复漏测或日常反馈明显变慢，再评估增加进程级夹具或拆分专项。
