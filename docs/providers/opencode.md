# OpenCode

The built-in OpenCode entry uses an authenticated local server run by Syntra. See the [version and operation map](opencode-server.md) and [2.7.0 verification notes](opencode-evidence/v2.7.0.md). The historical [provider comparison](opencode-parity.md), [ownership decision](opencode-lifecycle.md) and [telemetry notes](opencode-telemetry.md) describe scope and limitations.

## Set up a chat

1. Enable OpenCode under Settings → Providers. Select the execution environment first. Local and each WSL distribution have separate installations and profiles.
2. Install a stable [OpenCode release](https://github.com/anomalyco/opencode/releases) **2.7.0 or later**. On Windows, Syntra also checks `%LOCALAPPDATA%\Programs\ai.opencode.desktop\opencode-cli.exe`. To override discovery, choose the CLI executable under Advanced. Update through OpenCode Desktop or the official release for that environment, close active work and check again.
3. Use **Sign in to a model provider** or run `opencode auth login` in the same environment. OpenCode handles account access. Syntra's server password only protects the local connection. A healthy server does not guarantee access or credit for a model.
4. Choose the backend and model explicitly. Project defaults take precedence. Choose a variant and primary agent when offered. The selected backend determines charges. Review each proposed write or command. Stop targets the active turn of the selected chat.
5. For a saved external chat, use Settings → Import. Select the target and destination project, inspect the preview and import explicitly. Imported transcripts are local copies. Continue in a new thread. Check the original session before manually resending anything marked unconfirmed.

## OpenCode controls

Open **Settings → Providers → OpenCode → OpenCode controls**. In a chat, use the model menu. Local Ollama chats also have a small status button beside the model name. A filled circle indicates a loaded model, a hollow circle an unloaded model, an ellipsis a pending operation, and a cross an offline endpoint. A warning means the last check failed.

### Local models

Syntra recognizes the `ollama/<name>` provider prefix. It only contacts IPv4 loopback on the selected host, with redirects and proxies disabled. The default comes from a local `OLLAMA_HOST` or port 11434. Set the local port to match the provider configured in OpenCode. A custom provider alias or a remote server cannot be inferred from a model name. Windows and each WSL distribution have independent settings. Local management requires host protocol 18.

- Use **Load model** to warm an installed model and **Unload model** to release memory. Syntra checks the loaded list again after each change. The context length and VRAM come from Ollama. The RAM estimate is the reported model allocation minus VRAM. It excludes other process memory.
- Use **Installed models and memory** to refresh the list, start the installed Ollama service on loopback, choose a timer, download a named model or manage an installed model. OpenCode must expose a model in its own catalog before it can be selected in a chat. A download uses disk space and network traffic. Update and removal require confirmation. Unload the model before either operation.
- If a model appears in Ollama but the chat reports **Model not verified**, check the OpenCode profile and its provider URL in the selected environment. Open **Server, agents and MCP → Run diagnostics** and check the catalog before sending. Starting Ollama does not edit the OpenCode configuration.
- Choose the server default, 5, 15 or 30 minutes, or keep the model loaded. Syntra applies an explicit timer on preload and after local turns while the model remains resident. Other clients can change the timer. The service is shared and may remain running after Syntra closes.
- Model changes are disabled during active OpenCode work on the same host. The guard covers Syntra sessions, approvals and background agents. It cannot observe unrelated applications using the server. After an uncertain reply, refresh before repeating a change.
- Time to first text measures the first public response seen by Syntra. Average output tokens per second use the whole turn, including tool calls and waits. A dash means timing or output counts are unavailable.

### Profile controls

Use **Connect a provider** to select a reported integration. Syntra launches the official CLI for authentication and rechecks access after it exits. Do not paste credentials into chat or instructions.

**Server, agents and MCP** checks the managed server, counts models and integrations, and lists the profile's MCP connections and primary agents. Restart is explicit, disconnects idle chats and never resends work. MCP connect and disconnect use the experimental OpenCode 2.7.0 API. Connecting a server can launch its configured program. Project-specific configuration can differ from the profile.

Agent instructions are Syntra preferences scoped to the environment and agent. They are prepended to ordinary outbound prompts, remain visible to the model and can appear in the upstream transcript. They do not change OpenCode system rules, tool permissions or slash commands. Clear the field and save to reset.

## Coverage by user workflow

The comparison covers workflows available in either the Codex or Claude Code integrations. **Live** means Windows with a real OpenCode server and a disposable local model. **Fixture** means deterministic adapter, runtime or UI coverage. **Shared** identifies common Syntra behavior without a separate OpenCode end-to-end pass. **Gap** marks functionality withheld or incomplete.

| Workflow | OpenCode behavior and evidence |
| --- | --- |
| Install, version, path, availability, login | Live discovery and catalog. Syntra checks stable GitHub releases. Installation and updates are manual. Real sign-in remains unverified. See syntra-host requests/maintenance and syntra-ui app/preferences. |
| Provider entry and migration | One opt-in entry retains the JSON open_code key and binary index 2. Registry selection is explicit in syntra/src/boot.rs. Existing independent ACP integrations keep their own launch plans. See syntra-store/tests/opencode.rs. |
| Environment, ownership and isolation | Live separate Git workspaces on Windows. One target-local server and one event subscription. Linux was tested inside WSL and through the Windows client with the Linux helper in an isolated Ubuntu 22.04 environment. Externally owned servers and parallel backend account profiles remain unverified. |
| New chat, reconnect and history | Session IDs and directory are checked on every resume. Unverifiable old ACP sessions remain readable. Start a new chat when the original permissions, identity or workspace cannot be verified. No title-based linking. See opencode/tests.rs. |
| Streaming, transcript and delivery | Live local streaming. Fixture tests cover stale IDs, dropped replies, parent filtering and replacement of partial text. Dedicated reasoning parts are filtered. The model may still include explanations in public text. On reopening an interrupted chat, match the saved user ID and public assistant parts, updating partial blocks in place. A crash can still leave unconfirmed work. Complete reconstruction of missed historical events across a process crash is a gap. |
| Parallel work, tabs and tray | Live three server sessions in two workspaces and a tray round trip with pending approval. Shared split panes, recents, search, archive, pins, drafts and local titles. No upstream title or archive synchronization. |
| Queue, editing, steering and interruption | Durable Syntra queue and edits use the common runtime. Live queued send during a write approval and Stop during streaming. Fixture checks for stale Stop and unresolved delivery. No server inbox, mid-turn steering or automatic replay. |
| Models, effort and agents | Connected providerID/modelID pairs, backend-specific variants and visible primary/all agents. The adapter rechecks the per-directory catalog on send. No implicit switch to a different provider or Fast mode. |
| Prompts, files and images | Text and target-local file references. MIME checks gate text, images and PDF by model support. Fixture coverage for file URI decoding and target checks. Live PNG delivered to the model. PDF and clipboard round trips unverified. |
| Commands and compact | Discovered commands require confirmation and validation against that chat. Explicit compaction uses the session compact operation and checks the resulting message status. Long operations serialize separately from Stop and approvals. No shell passthrough, TUI control or plugin manager. Configured profile MCP servers can be connected and disconnected. Live direct API review and manual compaction. Profile inventory lists tools, skills and MCP states. |
| Permissions and forms | Live write denied, write allowed once, pinned question and answer. Fixture coverage for multiple questions, ordered/custom answers, request replacement, stale responses, sensitive prompts and child ownership. Persistent grants and policy bypass are unavailable. |
| Tools, edits and workers | Live write with diff. Fixture coverage for command output, child work after parent idle, unrelated sessions and replayed patches. Child traversal and recovery are bounded. No claim of complete nested-agent history or interactive terminal support. |
| Usage, model costs and limits | Per-assistant token snapshots including cache and reasoning counts, reported cost when present, partial data marked. Shared statistics and export. Cost is informational. Live active context reading and model capacity. No reliable remaining quota, subscription reset time or automatic quota continuation. |
| Import and transfer | Read-only list, preview, scoped load and identity recheck. The common worker filters attachments against the destination root. Cursor pagination is bounded to 20 pages of 200 rows and 16 MiB per response. Missing attachment data is marked in the transcript. Existing duplicate checks apply. No direct access to an OpenCode database. Live GUI list, selection and import of a session already present in Syntra. Importing an unrelated external account's session remains unverified. |
| Fork, rewind and side effects | Live fork. Check the permissions on the new ID before use. Branch at a completed turn using the next user message as the exclusive boundary. No remote deletion, revert, automatic sharing or publication. Use a fork for independent work. |
| Diagnostics and localization | English and Russian setup and errors. See the screenshots. Transport failures are mapped to bounded messages. Raw HTTP errors, credentials and provider configuration are excluded from diagnostics. |

## Storage and rollback

There is no provider-key rewrite. The current build reads earlier preferences and preserves saved transcripts. A legacy model may require explicit reselection. Syntra checks the external ID, directory, permission rules and target before continuing. Syntra cannot establish equivalence between arbitrary profiles pointing at different data stores.

Before testing an older binary, exit Syntra completely and take a consistent offline copy of its data directory. Keep the current database intact. Test the previous binary with the pre-upgrade copy in a separate profile. Never open a newer database concurrently or assume an older ACP client can resume sessions created by the native adapter. Disabling OpenCode is sufficient to stop using this provider. Do not remove OpenCode's own profile.
