# Antigravity · Preview

Syntra 0.8.0 development tree, 2027-01-01. The [process ownership ADR](antigravity-server.md) records the release, commands, failed experiments, CPU, RSS and isolation caveat. This page supersedes the December [ACP inventory](agent-matrix.md) for this provider.

## Setup

1. Open Settings → Providers → Antigravity. Choose Local or a specific WSL target and enable the provider. Keep the existing default or choose another explicitly.
2. Select the official `agy` executable or use Install and verify after inspecting the command and destination. The standard installation is `%LOCALAPPDATA%\agy\bin\agy.exe` on Windows and `~/.local/bin/agy` on Linux. An IDE installation alone is insufficient. Run Check again after changing the path. Updates require an explicit action. An older agy without `agy acp` is reported with its version, and Check for updates can offer the update. Nonstandard paths can require manual updates through their original installer.
3. Reuse an existing CLI login. A ready account shows Signed in, and Change sign-in… lists the methods. When offered, choose Continue with Google for personal or eligible enterprise access. Complete the interaction with Google. The terminal fallback runs `agy login` in the same environment. For a terminal without browser callback, run the officially supported `agy login --no-browser` there and recheck. Keep authorization links, codes and keys in the CLI. Existing Gemini API or Google Cloud configuration is used only through the corresponding explicit choice. Check billing with the provider.
4. Choose Antigravity in a new chat. Check its environment and working folder. The first connection supplies supported models and modes. Global, project and chat settings retain their existing precedence. A selected option can be rejected by the CLI. The default access of Syntra applies to new Antigravity chats and is set before the first message. Read only becomes Plan, and Full access becomes CLI policy. If the CLI does not offer the selected mode, no message is sent. The mode named CLI policy is the CLI default. Auto can request approval. Never treat Auto as unrestricted access.
5. For a local copy, use Settings → Import → Antigravity. Review the project match or choose No project. Only sessions returned by the selected CLI are eligible. Listing never loads sessions. Explicit import or comparison can invoke `session/load`. A CLI may migrate its own saved state when loading. A copy does not attach to running work. If resume fails, select context, check the text, create a new draft and send it manually.
6. On a usage limit, inspect the quota strip and its detail view. Refresh after reset. Check whether the prior operation ran before continuing manually. No action enables paid overage. Manage MCP, skills, hooks, plugins and agents with the [official CLI](https://antigravity.google/docs/cli/reference/). Syntra supplies a link from provider settings.

## Data flow and compatibility

The composer emits a submission or a queue edit. The runtime verifies the target and connection, commits the pending write, waits for storage acknowledgement, checks the account and stages eligible media on a worker. The Antigravity adapter maps the selected options to negotiated ACP values and writes one scoped request through the selected host. ACP events and typed responses flow through runtime routing into `SessionState`. The UI and store receive changes. The store binds the actual upstream ID and maintains the transcript, queue and statistics. The connection generation identifies a live transport only. Restart creates a new generation.

Antigravity is an opt-in Preview provider in `ProviderKind::ALL`. Its dedicated adapter uses the shared ACP transport. Syntra checks the `agy` version and updates through the same provider registry as Claude, Codex and ZCode. Existing settings with `antigravity` in the `acp` list migrate to the `antigravity` flag on save. `ProviderKind::Antigravity` keeps the serialized key `antigravity`, postcard index 6 and SQLite catalog key `Antigravity CLI`. There is no per-row conversion to interrupt or repeat. Custom profiles and their executable paths remain distinct even if named agy. Existing draft, attachment, queue and history records are left in place. The two-open migration test starts from a modified copy of the 0.6.0 fixture. It checks the ID, settings, separate profile path, preferred provider, title flag, pin, archive, three turns and 1,280 total tokens. No production database was tested.

A write to stdin can start the local turn before an upstream acknowledgement. A lost connection can leave the outcome unknown. Syntra preserves the recorded output, flags uncertainty, pauses the queue and never resends the prompt automatically. UI close with background work enabled retains the runtime. An explicit idle session detach can send negotiated `session/close` before host shutdown, without waiting for confirmation. Neither closing a tab nor a transcript replay proves remote execution stopped or survived.

## Evidence key

**Live** means observed with official CLI 1.6.7. **Offline** means a fixture, local store or real Syntra UI with a controlled subprocess. **Shared** identifies a reused path with general coverage but no specific live Antigravity acceptance. **Blocked** requires an isolated authorized account, a platform or data unavailable in the test. **Unavailable** identifies a missing interface or an intentionally disabled operation. Codex and Claude columns describe baseline mechanisms in the tree. They do not claim new live tests of those providers.

Paths below are relative to `crates`. **ACP** is `syntra-providers/src/acp`, **RT** is `syntra/src/runtime`, **UI** is `syntra-ui/src/app`, **Host** is `syntra-host/src`. Test labels refer to the following suites.

- **Wire** — `syntra-providers/src/acp/antigravity/tests.rs` and shared `acp/tests.rs`. The initialization fixture contains sanitized capabilities. Subsequent exchanges are controlled protocol examples.
- **Pipes** — `tools/syntra-lab/tests/antigravity.rs` starts three independent `fake-acp` processes, two in one folder and one elsewhere. Includes Unicode, 512 KiB output, scoped approval, cancellation and exact-ID recovery.
- **Window** — `syntra/tests/antigravity.rs` runs the application with an isolated home, database, fake CLI, real host and native offscreen renderer. The fixture simulates edit events. It does not execute a real model-generated edit.
- **Health** — `syntra-host/src/requests/antigravity/tests.rs`, `syntra/src/runtime/tests/login.rs`, `syntra-ui/src/app/quota/tests.rs`. The opt-in `syntra-host/tests/host.rs` signed-out check uses an isolated Linux account.
- **History** — `syntra-providers/src/history`, `syntra-host/src/requests/antigravity_history/tests.rs`, `syntra/src/runtime/import/tests.rs`, `syntra-store/tests/antigravity.rs`.
- Other names identify shared test targets or module tests. Coverage of generic UI behavior and provider-specific protocol coverage are distinguished throughout.

## Feature matrix

| Feature | Codex | Claude Code | Antigravity mechanism | Location | Test | Evidence | Limitation or fallback |
|---|---|---|---|---|---|---|---|
| Provider identity | Native kind | Native kind | Stable key, dedicated adapter, single Preview entry | syntra-core/src/event/agents.rs, UI/preferences/providers.rs, syntra/src/boot.rs | Window, History | Offline | Promotion gate open |
| Default, project overrides | Settings | Settings | Existing provider key and project rules | syntra-core/src/providers.rs, UI/models.rs | History, providers | Offline | Retains the active default |
| Discovery | Host resolution | Host resolution | Override and trusted search in selected environment, version and ACP help. Version and help output are reused for ten minutes while the path, size and modification time stay the same. Each chat still runs `login --status` | Host/resolve | provider_discovery, Health | Live + offline | Desktop alone insufficient |
| Installation | Native card | Native card | Official CLI installer, progress, stop, retry and verification | Host/requests/maintenance, UI/preferences/applications.rs | provider_install, Health | Offline | No real shared install attempted |
| Update | Managed or manual | Managed or manual | Standard CLI location, version check, explicit update | Host/requests/maintenance.rs | provider_maintenance | Offline | Custom location may require manual update |
| Authentication | Browser or device | CLI login | Allowlisted advertised Google methods, terminal login | RT/authentication.rs, UI/sign_in.rs | Health, Wire | Live discovery, blocked login | No interactive login or credential entry tested |
| Account profiles | Saved logins | Saved logins | CLI account in selected environment, local opaque tag when identifiable. Only two known, different tags count as another account. A missing email or a signed-out status without a known account stays unknown | RT/work/antigravity.rs, UI/accounts.rs | Health | Offline | No independent saved Google profiles within one environment |
| Billing | Account usage | Account usage | Explicit key or cloud choice, provider settings | UI/sign_in.rs | Window | Offline | No switching on failure or verified billing data |
| Transport | App server | Streaming CLI | ACP 1, stdio, separate stderr and typed replies | ACP/mod.rs, ACP/antigravity, Host | Wire, Pipes | Live initialize | No shared daemon |
| Isolation | Shared process and thread IDs | Per chat | One host per chat, worker flag when advertised | RT/connections.rs, Host/resolve | Pipes, ADR | Live idle, offline active | Multiplexing unverified |
| Projects, worktrees, No project | Bound folder | Bound folder | Target, original root and exact ID | RT/connections.rs, RT/recovery.rs | Pipes, git_workflows | Offline + shared | A project move cannot retarget execution |
| New and resume | Thread start or resume | New or resume | Negotiate session/new, resume or load separately | ACP/mod.rs | Wire, Window | Offline | Live new returned an ID on Windows, no authorized session test |
| Fork | Thread fork | CLI fork | Advertised session/fork for supported points, otherwise selected context | RT/fork.rs, ACP | Wire, fork | Offline | No invented historical point selector |
| Detach and close | Unsubscribe | Process ownership | Negotiated idle close, process cleanup | RT/connections.rs, ACP/antigravity | Wire, background | Offline | Best effort, no server-wide cancellation |
| Models | App-server catalog | CLI catalog | Valid CLI rows for setup, ACP IDs and labels per session | Host/requests/antigravity.rs, ACP | Health, Wire | Offline | Real eligible catalog blocked |
| Thinking effort | Model options | Effort options | Advertised thought_level and model-dependent config | ACP, UI/models.rs | Wire | Offline | Hidden if unavailable |
| Policy | Approvals and sandbox | Permission mode | Negotiated CLI policy, Accept edits, Auto, Plan | ACP, UI/menus.rs | Window, Wire | Offline | No Full Access mapping. An unavailable mode stops the first message |
| Policy changes | Native acknowledgement | Control request | Applied settings after acknowledgement, or next turn | ACP, RT/routing.rs | Wire | Offline | Pending action still needs a decision. During a turn the CLI can move to a stricter mode. A mode looser than the one the turn started with, or an unknown mode, closes the connection |
| Streaming, Markdown, code, tables, links | Native events | Stream events | ACP text chunks and shared transcript | ACP/stream.rs, syntra-ui/src/transcript | Pipes, Window | Offline | Citations only when supplied in renderable content |
| Titles and manual edits | Session metadata | Title updates | Shared titles and provider updates when supplied | RT/routing.rs, UI | Window, claude_titles | Shared | No synthetic upstream metadata |
| Files, paste and images | Native attachments | Native content | Resource links, negotiated images and pasted text | ACP/antigravity, RT/work/antigravity.rs | Wire, attachment_preview | Offline | Reject invalid or changed files |
| PDF, audio and video | Provider-specific | Provider-specific | Embedded resources or audio subject to ACP flags and file signature | ACP/antigravity, RT/work/antigravity.rs | Wire, runtime work tests | Offline | 20 MiB per media file and 30 MiB per submission are local limits. Live acceptance of individual formats unverified |
| Live steering | Steer | In-flight user input | Version-gated concurrent prompt and independent acknowledgement | ACP/antigravity/mod.rs | Wire, Pipes, Window | Offline | 1.6.7 and newer, no slash steering, pending approval or steering of background work. A reply may follow the end of the turn by up to 5 seconds, then the message is unconfirmed and is not resent |
| Ordered queue | Durable queue | Durable queue | Shared edit, undo, reorder, release and retry | RT/queue.rs, UI | Window, runtime queue tests | Offline | Stops on uncertainty |
| Commands and output | Native activity | Tool events | Tool calls, locations, input, output and available timing | ACP/tools.rs, syntra-ui/src/transcript | Pipes, command_activity | Offline | No inferred exit status or missing output |
| Edits, diff and Git | Native and Git | Tool and Git | Structured edits, existing worktree checks and review | ACP/tools.rs, RT/work/git.rs | Window, git_workflows | Offline + shared | Real safe edit and conflict cycle blocked |
| Approvals | Native requests | Control requests | Exact RPC, session, generation and advertised choices | ACP/requests.rs, RT/routing.rs | Wire, Pipes, Window | Offline | Unknown or unsupported requests declined |
| Questions | Request input | AskUserQuestion | Form elicitation, choices, typed values, required fields and pinned panel | ACP/antigravity/forms.rs, ACP/requests.rs, UI | Wire, pinned_questions | Offline + shared | Text fields that ask for secrets and unsupported schemas declined. A closed choice may mention them |
| Host callbacks | Provider tools | Provider tools | Only implemented client capabilities | ACP/mod.rs, ACP/requests.rs | Wire | Unavailable | No host filesystem or terminal callbacks advertised |
| Slash commands | Native controls | CLI commands | Merge local actions and current advertised commands | UI/suggestions/slash.rs, ACP | Wire, native_commands | Shared | Terminal-only commands stay outside chat |
| Compaction, planning and review | Native commands | CLI or local | Negotiated mode or advertised command, explicit review draft | ACP, UI/transfer.rs | Wire, transfer_draft | Offline + shared | No advertised command means no corresponding upstream action |
| Selected context | Draft transfer | Draft transfer | Confirmed local draft for a new conversation | UI/transfer.rs, UI/recovery.rs | transfer_draft | Shared | No automatic send |
| MCP | Provider configuration | Provider configuration | CLI configuration, ACP tool activity, HTTP capability observed | UI/preferences/providers.rs, ACP/tools.rs | ADR, Wire | Live capability | No server cloning or session-specific MCP editor |
| Skills, hooks, plugins and custom agents | Provider tools | CLI configuration | Link to official CLI configuration | UI/preferences/providers.rs | Window | Shared | No unverified resource inventory or management API |
| Task popup, children and filters | Typed workers | Typed agents | Tool and progress events in transcript and Working | ACP/stream.rs, ACP/tools.rs | Window, Pipes | Offline | No verified child identity or pause/resume contract, no synthetic workers. Work reported after a turn opens an agent turn |
| Stop and late replies | Turn interrupt | Scoped interrupt | Exact turn and session cancel, bounded recovery | ACP, RT/routing.rs | Pipes, Window, stuck_interrupt | Offline | Unconfirmed cancellation stays uncertain. ACP does not report the end of background work, see [late work](acp-protocol.md) |
| Tray retention | Runtime owner | Runtime owner | Hide and reopen with live transport, or explicit shutdown | syntra/src/shell, RT | Window, background | Offline | No claim of surviving pipe loss |
| Notifications, unread and focus | Shared | Shared | Shared state and deduplication for surfaced events | UI/notifications.rs | attention, background, Window | Shared | Native notification delivery under live Google work blocked |
| Process usage and updater | Owned hosts | Owned hosts | Existing host tree accounting and active-work checks | Host, RT, syntra/src/update | ADR, update tests | Shared | No attachment to external shared servers, live restart unverified |
| Quota | Account refresh | Observed limits | `agy usage --json`, coalescing, owner and time checks | Host/requests/antigravity.rs, RT/usage.rs, UI/quota.rs | Health, Window | Offline | Real account response blocked. Unknown schema yields unavailable |
| Groups and resets | Provider windows | Model windows | Recognized Gemini and third-party bucket IDs, full details, distinct counts, fractions and UTC resets | syntra-core/src/quota.rs, UI/quota.rs | Health | Offline | No guessed reset or credits. A bucket without a usable value is shown as unknown and does not hide the others. Unknown mapping retains group labels |
| Ask, auto-continue and do nothing | Verified continuation path | Verified continuation path | Global preference retained, manual recovery for Antigravity | syntra-core/src/quota/limits.rs, RT/continuation.rs, UI/quota.rs | usage_continuation, runtime limits | Unavailable | No reliable interrupted-turn to bucket binding. No queued auto-resume, no duplicate prompt |
| Context and compaction | Structured context | Usage and compaction | Structured usage_update and negotiated commands | ACP/stream.rs, UI | Window, Wire | Offline | Missing telemetry leaves the ring unknown. Session /usage is not polled |
| Per-turn tokens and cache | Structured usage | Structured usage | ACP turn usage only when present | ACP, syntra-core/src/statistics.rs | Wire, History | Offline | No inferred cache, cost or unavailable counters |
| Calendar, reports and exports | Shared | Shared | Existing session IDs, typed usage, tools and local timestamps | syntra-store/src, syntra-core/src/statistics.rs | History, export_chat | Offline + shared | Historical totals preserved. Live token accuracy blocked |
| Import preview and matching | Local history | Local history | Read-only paged session/list, project and target matching. Automatic checks reuse a listing or its failure for two minutes | RT/import/antigravity.rs, UI/import.rs | History, settings_import | Live signed-out refusal, offline success | CLI-visible history only |
| Local archive and comparison | Import stamps | Import stamps | Explicit load, source and account checks, normalized record prefix digest | RT/import/comparison.rs, Host/requests/antigravity_history.rs | History | Offline | Replay above 1 MiB less 4 KiB is rejected without partial save |
| Search, archive and pinning | Shared | Shared | Original SQLite key and shared transcript index | syntra-store/src/catalog.rs | History, restore_view | Offline + shared | No upstream delete |
| Tabs, splits and background panes | Shared | Shared | Session-scoped handles and runtime ownership | UI, RT | Pipes, Window | Offline + shared | Three subprocesses tested, no three-pane live Google run |
| Localization, scaling and keyboard | Shared | Shared | Native controls, English and Russian, accessibility actions | UI | Window, app focus tests | Offline | Windows renderer at 100%, 125%, 150%. Physical DPI, screen reader and macOS not tested |
| Diagnostics | Setup and process report | Setup and process report | Sanitized status, version, path and installation progress | Host, UI/preferences | Health, Window | Offline | No raw credentials, approval answers or login URLs in diagnostics |
| Remote control and side features | Provider-specific | Provider-specific | No AGY server or Remote Control startup | RT/connections.rs | ADR | Unavailable | No equivalent verified for live Agent View, remote task control or provider-specific side requests |

## Review and retest

Independent review covered protocol messages, authentication and stale results, account isolation, migration, history, UI and background behavior. Changes included explicit refusal of sensitive form fields, positive steering acknowledgements, clear warnings for uncertain delivery, a bounded quota probe, owner and executable checks, retiring idle connections before login, blocking stale approvals and commands, tying import to the CLI account, comparing actual message bodies, handling localized dates, keeping incomplete lists distinct from missing IDs, and surfacing setup status consistently.

Build with eight jobs or fewer. Use a separate target in WSL. Run these from the repository root with no real provider credentials required.

```powershell
$env:CARGO_BUILD_JOBS = "8"
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked -p syntra-lab --bins
cargo build --locked -p syntra
cargo test --locked --workspace --no-fail-fast
```

Set `SYNTRA_SHOTS` to an empty writable directory for `cargo test --locked -p syntra --test antigravity`. Set `SYNTRA_AGY_FRAMES=1` to record sequential native renderer frames of that offline test. The [evidence folder](antigravity-evidence/) includes the original provider list, the updated card and the offline demonstration. It contains no recording of real account activity.

Keep Preview until a disposable authorized environment passes streaming, one denied and one separately approved harmless edit, steering, queueing, cancellation, exact-ID resume and a verified upgrade. Repeat the [shared-server experiments](antigravity-server.md) separately. Test the actual supported billing methods, quota response, context events and reset behavior before enabling any automatic continuation.

## References

[Google ACP integration](https://antigravity.google/docs/ide/extensions/acp/) · [Agent View](https://antigravity.google/docs/cli/agent-view/) · [CLI reference](https://antigravity.google/docs/cli/reference/) · [Usage](https://antigravity.google/docs/cli/commands/usage/) · [Official 1.6.7 release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.6.7) · [Issue tracker](https://github.com/google-antigravity/antigravity-cli/issues) · [Agent Client Protocol](https://agentclientprotocol.com/)
