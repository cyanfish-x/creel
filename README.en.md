<p align="center">
  <img src="src/logo.svg" width="88" height="88" alt="Creel">
</p>

<h1 align="center">Creel</h1>

<p align="center">
  <strong>Work with Codex and Antigravity in one window.</strong><br>
  A lightweight Windows desktop client that uses your existing local CLI sign-ins.
</p>

<p align="center">
  <a href="https://github.com/cyanfish-x/creel/releases"><strong>Download Windows Preview</strong></a>
  &nbsp; · &nbsp;
  <a href="#quick-start">Quick start</a>
  &nbsp; · &nbsp;
  <a href="#highlights">Highlights</a>
  &nbsp; · &nbsp;
  <a href="docs/index.md">Docs (中文)</a>
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>
</p>

<p align="center">
  <img src="docs/images/creel-en.png" alt="Creel workspace screenshot: project and session sidebar on the left, Codex conversation and tool calls in the center, Git panel on the right" width="100%">
</p>

## Download

> [!TIP]
> Creel ships as a portable Windows x64 `.exe` preview build — download and double-click to run with no installer required.

Get the latest build from [GitHub Releases](https://github.com/cyanfish-x/creel/releases), or grab the current preview directly:

- **[Download Creel v0.1.0-alpha.10 (Windows x64)](https://github.com/cyanfish-x/creel/releases/download/v0.1.0-alpha.10/Creel_0.1.0-alpha.10_windows_x64.exe)** ([Release notes](https://github.com/cyanfish-x/creel/releases/tag/v0.1.0-alpha.10) · optional [SHA-256 checksums](https://github.com/cyanfish-x/creel/releases/download/v0.1.0-alpha.10/SHA256SUMS.txt))

> [!NOTE]
> Preview builds are not yet code-signed. If Windows SmartScreen displays "Windows protected your PC" on first launch and you downloaded it from this repository's GitHub Releases, click **More info → Run anyway**.

### Requirements

| Component | Requirement |
| --- | --- |
| System | Windows x64 and WebView2 (pre-installed on most Windows 10/11 systems) |
| Local CLIs | Install and sign in to `codex.exe` or `agy.exe` (auto-detected from `PATH`, or manually configured in Settings) |

## Highlights

Ask Codex to trace a request through your codebase while Antigravity checks which branches are missing tests. Both chats run in parallel, and when you switch back, your unfinished draft and scroll position are right where you left them.

- **Parallel assistants with independent control** — The sidebar groups chats by project with filtering, sorting, unread indicators, and full-text search across native CLI history. Switching chats never interrupts streaming, and Stop cancels only the active turn.
- **Built-in review workspace** — A dynamic right-hand dock brings together a Git panel (status, staging, commit, and history), a read-only CodeMirror file browser, safe Markdown/image previews, and compact Diff views. The composer supports `@` file references and `/` skill commands.
- **Image attachments & storage management** — Paste images into the composer, send them to both CLIs, inspect them in history, and zoom/pan in the lightbox. Includes SHA-256 deduplication, quota/expiry auto-cleanup, custom directory migration, and storage controls.
- **CLI detection & onboarding** — First-run onboarding and Settings automatically detect `codex` / `agy` availability and sign-in state, with manual executable paths and windowless login.
- **Bilingual UI & token usage stats** — Built-in Simplified Chinese and English UI that follows the system language and switches live in Settings. A token usage panel aggregates historical consumption by model, time, and project.
- **Permissions & cross-restart persistence** — Defaults to read-only for Codex and ask-for-approval for Antigravity, with interactive approval prompts and per-session mode switching. Reads native CLI history directly and persists open projects, layout state, unsent drafts, and default model/reasoning effort preferences.

## Quick start

1. **Launch Creel**: Run `Creel_0.1.0-alpha.10_windows_x64.exe` (or run from source below). First-run onboarding checks your local CLI setup.
2. **Open a project**: Click the project name in the top bar and choose a working directory (project-less chats are also supported).
3. **Pick an assistant and model**: Set permission mode in the lower left of the composer, and choose the assistant, model, and reasoning effort in the lower right. Changes made during a reply apply to the next turn.
4. **Start chatting**: Type `@` to reference project files, `/` for skill commands, or paste screenshots directly. Press <kbd>Enter</kbd> to send or <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line.

> [!IMPORTANT]
> Sending messages runs your local CLI and may count against your account quota. Stop active replies before quitting Creel.

## Build from source

For contributors or users who prefer building locally. You will also need **Bun 1.3.14**, **stable Rust (MSVC)**, **Visual Studio C++ Build Tools**, and the **Windows SDK**.

Run in PowerShell (skip the first line if Cargo is already on your `PATH`):

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
git clone https://github.com/cyanfish-x/creel.git
cd creel
bun install --frozen-lockfile
bun tauri dev
```

### Common commands

Creel uses React and Bun for the UI, with Tauri 2 and Rust driving local CLIs.

| Command | Purpose |
| --- | --- |
| `bun run dev` | Preview the UI in a browser (without desktop IPC or CLI execution) |
| `bun tauri dev` | Launch the desktop app to test folder picking, Git, and live CLI chats (auto-switches port if 1420 is busy or reserved) |
| `bun run verify` | Run TypeScript checks, Bun tests, and Rust tests (no CLI login required) |
| `bun tauri build --no-bundle` | Build `src-tauri/target/release/creel.exe` |

## Documentation (Chinese)

[Documentation index](docs/index.md) · [Architecture](docs/architecture.md) · [CLI protocols](docs/protocol.md) · [Testing](docs/testing.md) · [Product roadmap](docs/product.md)
