# 右侧边栏动态标签宿主与只读文件浏览器

## 确认意图

- **目标**：把 Creel 右侧边栏重构成**带作用域（scope）的可扩展动态标签页宿主**（对齐 Agy 的 `+` 新标签页与可关闭 Tab 交互），将现有 Git 迁移为普通动态标签，并基于 **CodeMirror 6** 新增轻量只读文件浏览器。
- **用户**：在 Creel 里并行使用多会话、多项目的开发者，需要在对话旁随时查阅代码（含大文件）、操作 Git，也为以后接终端等工具留好地基。
- **为什么现在做**：当前右栏把 Git 写死成唯一固定视图，继续硬塞「文件」标签会固化错结构；用 CodeMirror 6 一步到位避开大文件卡顿和后续扩展的推倒重来。
- **成功标准**：
  1. **动态标签宿主与 `scope` 隔离**：标签类型通过注册表声明 `scope`（**文件按会话隔离**，**Git 及未来终端按项目隔离**），支持 `×` 关闭、切换保活。
  2. **空标签页 / 新建标签页**：点击 `+` 或关闭最后一个标签后进入**新标签页启动页**，列出当前已注册的可用入口（首版为 **Git** 与 **打开文件**）。
  3. **Open File 弹框**：点击「打开文件」弹出项目文件搜索弹窗（复用 `searchDialog` 的键盘交互），空搜索词时展示**最近打开的文件**，输入时按文件名/相对路径检索项目文件，选中后打开为独立 Tab（已打开则聚焦）。
  4. **文件 Tab 视图**：每个文件独占一个 Tab，基于 **CodeMirror 6 只读模式**提供语法高亮、行号、虚拟滚动、面包屑、刷新、`≡` 文件树开关（宽栏/最大化并排，窄栏切换/覆盖），以及 `⋮` 菜单：**复制内容、复制路径、在资源管理器中显示、轻量页内搜索**。
  5. 后续接入终端/浏览器等工具时，只需注册新的标签类型，无需改动宿主核心逻辑。
- **约束**：沿用 Creel 现有 Tauri + React 架构与亮暗主题（`Compartment` 动态切主题，确保 `@codemirror/state` 单实例）；Rust 文件读取/搜索做路径越界校验、大小与二进制保护，并默认跳过 `node_modules` / `.git` / `target` / `dist` 等重目录；切标签不丢 Git 提交草稿与 `EditorState`。
- **明确不做（Out of scope）**：在线编辑/保存、下载文件、实时文件监听（`notify`）、终端/浏览器/Side Question/Plugins 等具体新工具（也不在启动页放不可用的占位项）。

## 架构设计

### 1. 标签注册表与 `scope` 模型（`src/dock.ts`）

- 每种标签类型注册一份 `TabDefinition`：
  - `kind`: 唯一标识（首版 `"git" | "file"`，后续可直接追加 `"terminal" | "browser"` 等）
  - `scope`: `"chat" | "project" | "global"` — 决定标签归属与切换时的可见集合：
    - `file`：`scope: "chat"`（按会话 `chat.id` 隔离）
    - `git`：`scope: "project"`（按项目 `project.id` 隔离，单例）
  - `singleton`: 是否在同作用域内只允许存在一个实例（Git 为 `true`，File 按相对路径去重）
- 标签实例 `DockTab`：`{ id, kind, scope, scopeKey, title, payload }`。
- 当前可见标签集合由 `(activeChatId, activeProjectId)` 计算得到；每个作用域独立记忆当前激活的 Tab ID（`null` 表示显示新标签页启动页）。
- **保活策略**：已打开的 Tab 通过 CSS `hidden` 切换显隐而非卸载，确保 Git 提交草稿、滚动位置、以及 CodeMirror 6 的 `EditorState`（滚动、折叠、搜索词）切换不丢失。

### 2. Rust 文件系统命令（`src-tauri/src/fs.rs`）

统一使用 `#[tauri::command] pub async fn fs(state, project, request)`：

| op | 参数 | 返回 | 安全边界 |
| --- | --- | --- | --- |
| `list_dir` | `path: String` | `{ root, path, entries: [{ name, path, isDir, size }] }` | 校验 canonicalize 后仍位于项目根目录内；目录在前、按名称排序 |
| `read_file` | `path: String` | `{ path, absPath, size, content, binary, truncated }` | 拒绝目录与越界路径；单文件上限 2 MB；前 8 KB 含 NUL 或非 UTF-8 标为 `binary` |
| `search_files` | `query: String, limit?: number` | `{ files: string[] }` | 跳过 `.git` / `node_modules` / `target` / `dist` / `build` 等重目录；限制遍历数量防卡顿 |
| `reveal` | `path: String` | `()` | 校验路径在项目根目录内，调用系统文件管理器定位文件 |

### 3. 前端组件拆分

- `src/dock.ts`：纯逻辑与类型（标签注册表、作用域过滤、打开/聚焦/关闭/最近文件列表），可脱离 DOM 跑单元测试。
- `src/DockPanel.tsx`：右栏宿主容器，保留 `.gitDock` 宽度拖拽、最大化与过渡动画，渲染动态 Tab 栏、`+` 按钮、新标签页启动页与保活内容区。
- `src/OpenFileDialog.tsx`：复用 `<dialog className="searchDialog">` 视觉与键盘交互（`↑` / `↓` / `Enter` / `Esc`），空查询显示最近打开的文件，输入时调用 `search_files`。
- `src/CodeViewer.tsx`：CodeMirror 6 只读封装，`Compartment` 动态切换亮暗主题与语言包，支持行号、虚拟滚动、代码折叠、轻量页内搜索（`Ctrl+F` / 菜单触发）。
- `src/FileTab.tsx`：单文件 Tab 视图，包含面包屑、`⋮` 菜单（复制内容、复制路径、在资源管理器中显示、页内搜索）、刷新按钮、`≡` 文件树开关（懒加载目录树，宽栏/最大化并排，窄栏切换/覆盖）。
- `src/GitPanel.tsx`：移除自带的 `.gitDock` 壳子与拖拽条（上移到 `DockPanel`），保留全部 Git 逻辑与交互。
