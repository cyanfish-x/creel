<p align="center">
  <img src="src/logo.svg" width="88" height="88" alt="Creel">
</p>

<h1 align="center">Creel</h1>

<p align="center">
  <strong>Work with Codex and Antigravity in one window.</strong><br>
  A Windows desktop client that uses your existing CLI sign-ins.
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>
  &nbsp; | &nbsp;
  <a href="#quick-start">Quick start</a> · <a href="docs/index.md">Documentation (中文)</a>
</p>

## Keep each conversation in context

Ask Codex to trace a request through your code while Antigravity looks for gaps in test coverage along the same path. Both chats can run at once. When you switch back, your unfinished follow-up is right where you left it.

- **Find chats by project.** The sidebar groups conversations by working directory with filtering, time sorting, unread indicators, and full-text search across native CLI history.
- **Switch assistants.** Once a chat is underway, choosing another assistant opens a new chat in the same project. The original chat keeps its context and draft.
- **Control each reply.** Replies keep streaming when you switch chats. The stop button interrupts only the current reply.
- **Built-in review tools.** A scoped right-hand dock provides dynamic tabs for Git, a read-only CodeMirror file browser, and safe Markdown/image previews. The composer supports `@` file references and `/` skill commands.

## Quick start

### 1. Prepare your environment

| Component | Requirements |
| --- | --- |
| System | Windows x64 and WebView2 |
| Development tools | Bun 1.3.14, stable Rust (MSVC), Visual Studio C++ Build Tools, and the Windows SDK |
| Assistant | Install and sign in to your preferred CLI. Make sure `codex.exe` or `agy.exe` is on your `PATH`. |

### 2. Run from source

Run these commands in PowerShell. Skip the first line if Cargo is already on your `PATH`.

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

### 3. Start your first chat

The interface is currently in Chinese. Click the project name in the top bar and choose 打开文件夹 to select a trusted working directory (project-less chats are also supported). Use the assistant and model picker in the lower right of the composer to switch assistants, models, and reasoning effort. Available levels depend on the model, and changes made during a reply apply to the next turn. Type `@` to reference project files or `/` to run skill commands.

Try asking “How does this project start up? Show me the entry points in the order they run.” Press <kbd>Enter</kbd> to send or <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line.

> [!IMPORTANT]
> Sending a message runs the local CLI and may count against your account quota. Creel defaults to read-only for Codex and ask-for-approval for Antigravity, supports interactive permission prompts, and lets you change permission modes per session or in Settings.

### Chat history

Creel reads native session lists and read-only history directly from both CLIs so you can browse and resume conversations across restarts, with a local list cache for faster startup and search. Stop active replies before quitting. Open project tabs, layout state, unsent drafts, and default model/effort preferences are not yet persisted across restarts.

## Development and testing

Creel uses React and Bun for the interface and Tauri 2 and Rust to run local CLIs. Run these commands from the project root.

| Command | Purpose |
| --- | --- |
| `bun run dev` | Preview the UI on port 1420 without desktop commands. |
| `bun tauri dev` | Launch the desktop app to test folder selection and CLI conversations. |
| `bun run verify` | Run TypeScript checks, Bun tests, and Rust tests in order. No CLI login required. |
| `bun tauri build --no-bundle` | Build `src-tauri/target/release/creel.exe`. |

Further reading in Chinese · [Architecture](docs/architecture.md) · [CLI protocols](docs/protocol.md) · [Testing](docs/testing.md) · [Product roadmap](docs/product.md)
