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

- **Find chats by project.** The sidebar groups conversations by working directory. Search for a phrase from your opening message to find a chat.
- **Switch assistants.** Once a chat is underway, choosing another assistant opens a new chat in the same project. The original chat keeps its context and draft.
- **Control each reply.** Replies keep streaming when you switch chats. The stop button interrupts only the current reply.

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

The interface is currently in Chinese. Choose an assistant, then click the project name above the input box and choose 打开文件夹 to select a trusted working directory. Click the model in the lower right to adjust reasoning effort. Click its name again in the panel to switch models. Available levels depend on the model. Changes made during a reply apply to the next turn.

Try asking “How does this project start up? Show me the entry points in the order they run.” Press <kbd>Enter</kbd> to send or <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line.

> [!IMPORTANT]
> Sending a message runs the local CLI and may count against your account quota. Creel requests a read-only sandbox for Codex. Antigravity uses your local settings. Creel declines interactive permission requests, but previously authorized tools can still run.

### Chat history

You can return to any conversation in the sidebar while Creel is running. Stop active replies before quitting. Restarting Creel clears the chat list. The underlying CLIs may retain their own history.

## Development and testing

Creel uses React and Bun for the interface and Tauri 2 and Rust to run local CLIs. Run these commands from the project root.

| Command | Purpose |
| --- | --- |
| `bun run dev` | Preview the UI on port 1420 without desktop commands. |
| `bun tauri dev` | Launch the desktop app to test folder selection and CLI conversations. |
| `bun run verify` | Run TypeScript checks, Bun tests, and Rust tests in order. No CLI login required. |
| `bun tauri build --no-bundle` | Build `src-tauri/target/release/creel.exe`. |

Further reading in Chinese · [Architecture](docs/architecture.md) · [CLI protocols](docs/protocol.md) · [Testing](docs/testing.md) · [Product roadmap](docs/product.md)
