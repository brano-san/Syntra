# Local provider discovery

Syntra needs a compatible command-line process in the selected execution environment. Open Settings → Providers, choose the environment and provider, and use **Check installation** after installing a CLI. The check runs on the target host. It does not install software or migrate a running conversation. Existing shared Codex connections keep their executable until they close.

## Choosing an executable

Set `SYNTRA_<PROGRAM>_PATH` in the host process environment to an absolute executable filename. For example, use `SYNTRA_CLAUDE_PATH`, `SYNTRA_CODEX_PATH` or `SYNTRA_VIBE_ACP_PATH`. Uppercase the executable stem and replace hyphens with underscores. A host launch override takes precedence over an inherited variable. An invalid override stops discovery for that provider. Remove it to restore automatic selection. Environment changes outside an already running host may require restarting that host. No Windows override is copied to another environment by Syntra.

Automatic search checks the process or login PATH, installed package locations and registered paths. An explicitly supplied launch PATH confines lookup to that path. Windows also checks current-user and system PATH from the registry, App Paths, user and system package-manager locations, WinGet links, npm, vendor directories and known package families. The host checks console PE headers before probing a Windows executable. It resolves recognized npm launchers directly to native code or a known package entry point via Node. It never interprets arbitrary batch files, PowerShell installers or desktop application aliases as a CLI.

Linux and each WSL host use their own home, refreshed login-shell PATH, local package-manager bins and system directories, including Linuxbrew. Linux checks executable permissions, binary format and interpreter chains. Windows binaries are not fallback candidates. Syntra has no macOS window implementation. macOS packages, Homebrew paths and app bundles on macOS were not tested.

Search is limited to 384 directories, at most 512 entries in the WinGet package directory, and up to five native CLI version checks with a three-second timeout each within a seven-second candidate budget. Relative paths, project-local candidates and project npm bins are excluded. Inside a Git repository this includes `node_modules/.bin` in every parent folder up to the repository root. `~/node_modules/.bin` stays available when the home folder is not inside a repository. There is no recursive filesystem index. A successful version check alone does not establish a working session or authentication. Claude and Codex still use the adapter handshake and account checks. A failed manual check does not send a prompt.

On Linux and WSL, reading the login-shell PATH is limited to two seconds. After an error the last successful value remains in use. A single Node version under `~/.nvm/versions/node` contributes its bin directory. With several versions, Syntra uses the only one that contains the program. If more than one does, add the intended directory to the login PATH.

The host remembers the PATH and the launcher selected for each provider. An ordinary start reuses that launcher without another version probe. **Check installation** refreshes the PATH, verifies the launcher and selects again if the file disappeared, stopped responding or came from the fallback PATH.

## Verification matrix

The Windows checks used installed CLI processes and isolated synthetic HTTP responses. The Windows Desktop-only scenario used a fixture, then added a simulated CLI outside the process PATH and rechecked without restarting. The installed Windows profile had both the GUI and standalone CLIs. No clean-machine installer or external account was tested.

| Provider | Required process | Evidence |
| --- | --- | --- |
| [Claude Code](https://code.claude.com/docs/en/cli-reference) | `claude` with stream-json input and output | Real npm CLI 2.1.358. Windows package Claude 20.3155.1.0 registered `claude-desktop.exe` and helper aliases, with no public `claude.exe` CLI alias. Its GUI executable was identified without launching it. |
| [Codex](https://github.com/openai/codex) | `codex app-server` | Real npm CLI 0.177.4 and `app/resources/codex.exe` 0.180.0-alpha.5.1 in OpenAI.Codex 26.1218.14179.0 completed local test turns. The observed package layout may change. |
| [OpenCode](https://opencode.ai/docs/cli/acp/) | `opencode acp` | Fixture, PATH and `~/.opencode/bin` lookup |
| [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/developers/architecture/) | `qwen --acp` | Fixture, native and recognized npm entry point support |
| [Kimi Code](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/ides) | `kimi acp` | Fixture, native and recognized npm entry point support |
| [Mistral Vibe](https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides) | `vibe-acp` | Fixture, PATH and user bins |
| [Antigravity CLI](https://antigravity.google/docs/ide/extensions/acp/) | `agy acp` | Fixture, PATH and [Windows local agy/bin](https://antigravity.google/docs/cli/troubleshooting/) |
| [Devin CLI](https://docs.devin.ai/work-with-devin/devin-cli) | `devin acp` | Fixture. Devin Desktop can expose the binary on PATH via its Install Devin CLI action on eligible plans. |
| [Grok Build](https://docs.grok.com/build/cli/headless-scripting) | `grok agent stdio` | Fixture, PATH and [Grok bin](https://x.ai/cli/unified/install.ps1) |
| [MiMo Code](https://mimo.xiaomi.com/mimocode/cli-options) | `mimo acp` | Fixture, PATH and [MiMo bin](https://mimo.xiaomi.com/install.ps1) |
| [MiniMax Code](https://github.com/MiniMax-AI/minimax-code/blob/main/README.md) | `mcode acp` | Fixture, PATH, user install directory and recognized npm entry points |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/cli-help.md) | `dsh --profile acp` | Fixture, installed launcher only |
| [Muse Code](https://dev.meta.ai/docs/muse-code) | `muse acp` | Fixture, PATH and [Windows program directory](https://dev.meta.ai/install.ps1). PowerShell-only bootstrap scripts are not executed. |

ACP fixtures cover the executable names on Windows and Linux. The adapter verifies protocol version 1 and rejects an agent identifying itself as another known provider. ACP does not mandate a shared command-line identity switch. Unknown or absent server names cannot establish vendor identity. A successful launch also requires the adapter's options or session handshake. The latter can create an empty session. Physical ACP installations, script-only Windows launchers and all vendor-specific packaging combinations remain unverified.

[Claude Desktop deployment](https://support.claude.com/en/articles/12622703-deploy-claude-desktop-for-windows) and [Claude Code installation](https://code.claude.com/docs/en/setup) are separate workflows. The presence of the Code tab does not establish that a supported stand-alone command is installed. Syntra does not rely on private runtime caches or read Desktop credentials.
