# Creel

[简体中文](README.md) · English

Creel is a Windows desktop client for Codex and Antigravity. Each conversation keeps its own draft and context. While Codex reviews your code, you can ask Antigravity a question in another chat and switch back to see the reply as it streams in.

## Run from source

You'll need Windows x64, WebView2, Bun 1.3.14, stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK. Before sending a message, install and sign in to the CLI you want to use. Make sure Creel can find `codex.exe` or `agy.exe` on your `PATH`.

Run these commands in PowerShell. Skip the first line if Cargo is already on your `PATH`.

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

## Start a conversation

The desktop interface is currently in Chinese.

1. Choose an assistant, then click the project name above the input box to select a trusted working directory.
2. Press `Enter` to send a message or `Shift + Enter` to insert a line break. Sending a message runs the local CLI and may count against your account quota.
3. Use the sidebar to start a chat (新建对话) or search existing chats (搜索对话). Switching assistants after sending a message starts a new chat. To interrupt a reply, use the stop button in that chat before closing the app.

**Permissions and history**

Creel requests a read-only sandbox for Codex. Antigravity uses your local CLI settings. Creel declines interactive permission requests, but previously authorized tools can still run. You can resume chats while the app is open. Restarting Creel clears its chat list. The underlying CLIs may retain their own history.

## Development and testing

Creel uses React and Bun for the frontend and Tauri 2 and Rust for the desktop app. Run these commands from the project root.

| Command | Purpose |
| --- | --- |
| `bun run verify` | Run TypeScript checks, Bun tests, and Rust tests in order. No CLI login required. |
| `bun run dev` | Preview the UI on port 1420. Desktop commands are unavailable in the browser. |
| `bun tauri dev` | Launch the desktop app to test folder selection and CLI conversations. |
| `bun tauri build --no-bundle` | Build `src-tauri/target/release/creel.exe`. |

The [interactive prototype](prototype/index.html) also shows a tools panel, model controls, and permission prompts. These features are still pending in the desktop app. The [project guide](docs/index.md), [architecture notes](docs/architecture.md), and [testing guide](docs/testing.md) are in Chinese.
