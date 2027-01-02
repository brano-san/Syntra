# Syntra

<p align="center">
  <a href="https://github.com/brano-san/syntra">
    <img src="assets/icon/hicolor/512x512/apps/syntra.png" width="160" alt="Syntra">
  </a>
</p>

<p align="center">
  <a href=".github/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-workflow-555?style=flat-square&logo=github" alt="CI workflow"></a>
  <a href="https://github.com/brano-san/syntra/releases/latest"><img src="https://img.shields.io/github/v/release/brano-san/syntra?style=flat-square" alt="Latest release"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.98.1-orange?style=flat-square&logo=rust" alt="Rust 1.98.1"></a>
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-blue?style=flat-square" alt="Windows and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-green?style=flat-square" alt="MIT license"></a>
</p>

[Русская версия](README.ru.md)

## A native workspace for Claude Code and Codex

Open several agent conversations in one window on Windows or Linux. Split the workspace, drag tabs between panes and review one agent’s changes while another runs tests. Each chat shows its model and execution environment. Press `F8` to jump to a question or approval request.

Syntra stores chat history, drafts and window layout locally in SQLite. Sign in through each provider’s CLI. The selected CLI handles messages and attachments according to its provider’s policies. A WSL distribution needs its own installation and sign-in.

![Three conversations with a SQL review, file edits and an approval request in Ubuntu](assets/screenshots/syntra_main.png)

## Getting started

1. [Download Syntra](https://github.com/brano-san/syntra/releases/latest) and unpack the x86-64 archive. Run `syntra.exe` on Windows or `bin/syntra` on Linux. Debian and Ubuntu users can also install the amd64 `.deb` and update it through their package manager.
2. Install Claude Code or Codex and sign in. Make sure `claude` or `codex` runs in the environment you want to use.
3. Choose **Add project** and select a folder, or start a chat without a project. Pick the provider, model and permissions. The first message binds the chat to its environment.
4. To work in WSL, open **Settings → Execution environments**. Select the distribution and user and choose **Check installation**. If prompted, copy the sign-in command to PowerShell. It runs the Linux CLI in that distribution. Check sign-in and send your message manually.

Open **Settings → Providers** to review availability and defaults. [Qwen Code Preview](docs/providers/qwen.md) runs a private local `qwen serve` process. [Kimi Code](docs/providers/kimi.md) uses the official CLI with your Kimi account. **Add provider** also lists experimental ACP integrations. Select a provider, review the CLI requirements, enable it and check installation. These integrations use the CLI’s settings and billing. See [local provider discovery](docs/providers/local-discovery.md) for supported executables and the [provider matrix](docs/providers/agent-matrix.md) for limitations.

## Working with agents

* Use **Settings → Accounts** to manage profiles by provider and environment. Removing a profile from the list keeps its CLI sign-in and existing chat bindings. Use **Restore profile** to list it again.
* Click the usage strip to inspect quota windows, resets and data freshness. Pin an account or follow the active chat. The CPU and RAM display opens the process breakdown.
* Click the project's added and deleted line counts to see Git changes across the working tree. These include edits made outside Syntra. Expand an activity summary to inspect individual commands, files and results.
* Select a child agent to read its conversation. Return with **Main conversation**. Press `F8` to cycle through pending requests.
* Enter `@` to find project files or `/` to search [chat commands](docs/providers/slash-commands.md). Use `/fork` to branch a chat, `/bg` for a Claude background branch or `/cloud` for a separate Codex task. Codex also supports `/prompts:` and `/worktree`.
* Queue a message while the agent works. After a stop, failure or restart, queued work waits for your decision. **Stop and send** stops the answer and sends the first queued message. In Claude Code, Codex and ZCode, `Ctrl+Enter` sends a clarification during a turn.
* Use `/btw` to ask a side question. Codex uses the current context. Claude receives an excerpt in a separate process. Side questions, prompt suggestions and Fast mode can consume additional quota. Disable suggestions under **Settings → Chat**. Press `Tab` to accept a suggestion or `Esc` to dismiss it.
* Full access allows commands and file edits without further prompts. Enabling it requires confirmation. In an active Claude Code chat, **Grant full access** can also approve the displayed request once after Claude confirms the mode change. In Codex the change starts with the next turn. Decide the pending request separately.
* By default, closing the window leaves active chats running on Windows and Linux. Open Syntra again to return to the same sessions. To stop everything, choose **Settings → General → Stop all and quit** and confirm. To stop on close, turn off **Continue running chats after closing Syntra**. [Background work](docs/background-work.md) ends at sign-out or shutdown.

## Keyboard shortcuts

| Action | Keys |
| --- | --- |
| All shortcuts | `F1` |
| New, close, reopen chat | `Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+T` |
| Search chats and commands, find in chat | `Ctrl+K`, `Ctrl+F` |
| Split right or down | `Ctrl+D`, `Ctrl+Shift+D` |
| Maximize or restore pane | `Ctrl+Shift+M` |
| Focus pane, move tab to pane | `Ctrl+Alt+Arrow`, `Ctrl+Shift+Arrow` |
| Next tab, numbered tab, reorder | `Ctrl+Tab`, `Ctrl+1…9`, `Ctrl+Shift+PgUp/PgDn` |
| Previous or next prompt | `Alt+↑`, `Alt+↓` |
| Jump to prompt, toggle bookmark, exit preview | `Enter`, `Space`, `Esc` |
| Back or forward | `Alt+←`, `Alt+→` or mouse side buttons |
| Toggle sidebar, focus input, jump to latest | `Ctrl+B`, `Ctrl+L`, `Ctrl+End` |
| Attach files, copy selection | `Ctrl+O`, `Ctrl+C` |
| Chat actions, project actions | `Ctrl+Shift+K`, `Ctrl+Shift+P` |
| Cycle window regions, ask a side question | `F6`, `Ctrl+Shift+B` |

## Build from source

Install [rustup](https://rustup.rs/). The first build downloads the Rust version pinned in [rust-toolchain.toml](rust-toolchain.toml), currently 1.98.1. Syntra uses the [Flit](https://github.com/brano-san/Flit) renderer with Direct3D 11 and DirectWrite on Windows, and OpenGL ES on Wayland or X11.

On Windows 10 or 11 x64, install Visual Studio C++ Build Tools and the Windows SDK. The first command installs the build target for the embedded WSL helper.

```powershell
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked -p syntra -j 8
.\target\release\syntra.exe
```

On Linux, build and run the binary or install it under `~/.local/bin` with the desktop entry and icon.

```sh
cargo build --release --locked -p syntra -j 8
sh scripts/install-linux.sh
```

The database lives at `%LOCALAPPDATA%\Syntra\syntra.db` on Windows or `~/.local/share/syntra/syntra.db` on Linux. Set `SYNTRA_DATA` to use another directory.

## Contributing

Report bugs in [GitHub Issues](https://github.com/brano-san/syntra/issues) with reproduction steps, OS and provider versions. Remove private data first. Read the [project guide](docs/PROJECT.md) and [contributor instructions](AGENTS.md). See the [status](docs/STATUS.md), [known issues](docs/KNOWN_ISSUES.md), [benchmarks](docs/PERFORMANCE.md), [release notes](docs/releases/0.8.0.md), [updates](docs/architecture/updates.md) and [installation guide](docs/architecture/installers.md).

## License

Syntra is available under the [MIT license](LICENSE). See [third-party notices](THIRD-PARTY.md).
