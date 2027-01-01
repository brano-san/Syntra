# Qwen Code Preview

Qwen Code is an opt-in provider. A native Rust adapter talks to an official CLI in the selected environment over authenticated HTTP and SSE. No provider SDK, web client or JavaScript helper ships with Syntra. See the [setup gallery and installer checks](qwen-evidence/setup.md).

## Setup and ownership

1. Enable Qwen Code in Settings → Providers. Pick the target and check installation. Syntra can use a reviewed npm installation of `@qwen-code/qwen-code` or an explicit CLI path. The tested baseline is 0.36.0 on Windows with Node.js 24.19.0. The npm installer requires Node.js 22+.
2. Use the CLI in that environment for `/auth` and folder trust. When Qwen Code advertises device authorization for the checked folder, choose **Sign in to Qwen** to continue in the browser. The CLI handles the exchange and stores credentials. Syntra rechecks the same environment after authorization or after leaving the CLI. Ready confirms the daemon protocol and model discovery. A backend can still require sign-in when creating a session. A selected backend may bill requests.
3. Auto and Managed can start a private `qwen serve`. **Running Syntra daemon only** requires an active server owned by the same Syntra host, with matching launcher, arguments, environment and canonical workspace. The setup check uses the home folder, which can differ from a project chat. External services remain unsupported. Syntra never searches for a token, starts a persistent system service, changes trust or silently switches transports. Local and WSL hosts own separate registries. A helper older than the Qwen protocol gate must be updated.
4. Choose a model before sending. Only options announced by the CLI are available. An uncertain setting change prevents the prompt. After an uncertain delivery, check history before explicitly resubmitting. Stop is limited to the active connection and turn.

### Implementation

The [target host](../../crates/syntra-host/src/server/qwen/mod.rs) groups leases by resolved executable, launcher prefix and environment. The same directory and sibling directories can share a daemon. A parent and its descendant require separate daemons because Qwen rejects nested workspace registration with HTTP 409. The host caps the pool at four daemons and 16 concurrent leases per daemon. Qwen can impose a smaller limit or retain detached sessions. A busy server can reject new chats. The last lease stops its owned process tree. Closing the window to the tray keeps work alive. Closing a tab only removes a view.

The child receives a fresh 32-byte random bearer through its environment. Launch uses `serve --hostname 127.0.0.1 --port 0 --require-auth --no-web --no-token-qr --max-total-sessions 16 --max-pending-prompts-per-session 2 --workspace <cwd>`. Only the bounded listener banner supplies the port. [HTTP](../../crates/syntra-host/src/server/qwen/transport.rs) disables redirects and proxies. Requests use an allowlist and validated path components. Authorization and client identity stay inside the target host. The server token is independent of model authentication. Never archive daemon output, profile files or HTTP headers.

The [adapter](../../crates/syntra-providers/src/qwen/mod.rs) converts protocol frames to the normal runtime events. SessionState remains the single writer. Settings, turns, approvals, input receipts, tools, workers, usage and cursor changes flow through the normal persistence path. The host limits bodies and SSE records to 12 MiB. The parser accepts fragmented UTF-8, BOM, CR/LF and multiline data. One bounded SSE reader runs per session. A short outage reconnects with Last-Event-ID and X-Qwen-Event-Epoch, with four bounded attempts. The in-memory cursor follows ordered frame handoff. The stored cursor tracks applied changes and is scoped to the session, workspace, daemon generation and epoch. A fresh daemon verifies the saved session from its transcript and starts a fresh subscription. It never replays mutations from the database.

## Contract and evidence

References include the [server guide](https://qwenlm.github.io/qwen-code-docs/en/users/qwen-serve/), [protocol](https://qwenlm.github.io/qwen-code-docs/en/developers/qwen-serve-protocol/) and [sessions guide](https://qwenlm.github.io/qwen-code-docs/en/users/qwen-serve-sessions/). The [upstream inspection snapshot](https://github.com/QwenLM/qwen-code/tree/b2c0c5dd36a6f49433df46afdcd824aec69ec7ce) was a depth-one checkout. Relevant paths at that revision include `packages/serve/src/routes`, `packages/acp-bridge/src/session/session-control-plane.ts`, `packages/sdk-typescript/src/daemon/{DaemonClient,RestSseTransport,sse-multiplexer}.ts` and `packages/web-shell/client`. The shipped npm CLI was checked independently. Its v1 capabilities are authoritative at runtime.

The table reports Windows observations on a disposable profile. **Live** means the actual CLI with a scripted loopback model or a signed-out profile. **Fixture** means deterministic Rust tests. Session-relative paths start at `/session/{sessionId}`.

| Operation | Contract and observed behavior | Evidence and limits |
|---|---|---|
| Startup | GET /health returned 401 without bearer and 200 with it. GET /capabilities returned v1, qwenCodeVersion, features, limits and a delayed workspace list. | Live. Startup can precede workspace registration by seconds. |
| Workspace | POST /workspaces with cwd returned 201 or an existing-workspace conflict. Match local canonical cwd, id and trusted state. GET /workspaces returned 404. | Live with two folders. SSH and unverifiable workspaces rejected. |
| Probe | GET /workspaces/{id}/models provides modelId and authType. GET /workspace/auth/status can have an empty providers list with a valid local backend. | Live. No test prompt on check. No account or balance inferred. |
| Browser | Explicit user request only. POST /workspace/auth/device-flow with qwen-oauth, poll the new flow by ID, attempt DELETE on cancellation. Require the initiating client ID and an HTTPS authorization link on chat.qwen.ai. Reject an attached flow. | Local protocol fixtures. No live OAuth exchange or account changes. |
| Advanced | Read-only GETs under /workspaces/{id} for tools, skills, mcp, agents, extensions, hooks and memory. Validate version, cwd and workspace. Keep up to 128 filtered names per category and counts for hooks and instruction files. Never request file contents. | Live. Settings reflects the home folder. /debug-config shows the connected working folder and /agents includes available agents. An empty memory snapshot can have initialized=false. The source hardcodes ruleCount to zero so Syntra omits it. |
| Create | POST /session with cwd, thread scope and default approval mode returns sessionId, workspaceCwd, clientId and attached=false. Missing authentication returned 500 with data.authMethods. | Live. An arbitrary client identity was rejected with 400. |
| Resume | GET /workspaces/{id}/session/{sid}/transcript?limit=32 with opaque nextCursor, POST /session/{sid}/resume, verify session, cwd, status, context and approval mode. | Live after restart. Empty intermediate pages are allowed. The verifier rejects partial, mixed-session, repeated cursor and oversized histories. |
| Branch | Verify workspace transcript, select the last assistant branchRecordId within the requested promptId, POST /load then /branch with atRecordId, release the temporary client via /detach, resume the verified child. | Live 201 with a distinct ID and exact forkedFrom.sessionId. The separate /fork route starts an agent. The non-destructive branch leaves files alone. Direct /rewind with an unproven target returned invalid_rewind_target and is unavailable. |
| Browse | GET /workspaces/{id}/sessions?size=50&archiveState=active or archived, /session/{sid}/turn-index?limit=50&start=0 followed by snapshot and start, then transcript pages. | Live route checks. Import checks profile, registered workspace generation, turn index, timestamps, page and event identity. No model or live session creation. |
| Subscribe | GET /events before prompt, X-Qwen-Client-Id on scoped operations. POST /heartbeat when supported. POST /detach releases the client. | Live SSE and heartbeat. Fixture for eviction, partial reads, duplicate frames and reconnect. Multiplexing remains unused. |
| Send | POST /prompt with blocking=false, UUID v4 promptId and content blocks. 202 acknowledges admission. session_update carries data.update and promptId. turn_complete or turn_error ends the turn. | Live streamed text. GET /turns/{promptId} returned completed and resultText. Delivery recovery never resends. |
| In-flight controls | GET /turns/{promptId} checks identity before DELETE /pending-prompts/{promptId}. POST /mid-turn-message with messageId and message, then /mid-turn-messages/send-now. | Live DELETE returned removed=true for the running ID and false for a stale attempt. Three simultaneous prompts in two folders ended cancelled, completed and completed. A promoted mid-turn message has pending_prompt_started with promptId equal to messageId. The adapter tracks accepted IDs and never reposts. |
| Permissions | permission_request → POST /permission/{requestId} with selected outcome. permission_resolved includes voterClientId. /status.pendingInteractions is authoritative. /pending-interactions returned 404. | Live read, denied write with file absent, second client approved one write with verified content. Stale vote returned 404. |
| Questions | ask_user_question uses the permission route with decimal answer keys. session_async_user_questions enables asyncUserQuestions and an ask_user_reply tied to the tool ID via /mid-turn-message. | Live single choice via protocol. Fixtures cover multiple answers, split nonblocking forms, external decisions, input receipts and duplicate events. |
| Context | GET /context, /supported-commands, /tasks, /status and /transcript. approval_mode_changed supplies next. POST /model with modelId and _meta containing qwen.session.modelPersistDefault=false and qwenModelSwitchGuard from the matching context token. Read back /context. | Live reads, mode change and session-local model switch while two other clients awaited input. A malformed guard yielded HTTP 409 with session_busy and left the selected model unchanged. |
| Children | GET /tasks?includeSubSessions=true reports subSessions separately. sub_session_task_changed broadcasts the **parent** ID to the whole workspace. Only the matching parent refreshes. | Live. POST /sub-sessions from a test client and reject the child model call. Only the parent listed the failed session and kept its pending approval. Tool details and worker controls have fixture coverage. |
| Recovery | Last-Event-ID and X-Qwen-Event-Epoch on compatible subscriptions. For ring eviction, drain the stale tail through replay_complete before reading /status, /tasks?includeSubSessions=true, /pending-prompts, /mid-turn-messages and transcript pages. | Live lost admission body and dropped SSE yielded one model execution and exact text. A two-event ring triggered state_resync_required, replay_complete and a matching transcript. After a forced restart the interrupted chat resumed idle. Fixtures cover eviction, gaps and overlapping events. An epoch reset interrupts the turn. Large missing tool output can remain incomplete. |

### Capability gates

Check the features array on every launch. The 0.36.0 baseline includes non_blocking_prompt, caller_prompt_id, session_events, session_prompt and session_permission_vote. A missing required feature fails setup. client_heartbeat and client_identity describe the client lease. The model and permissions path uses session_context, session_set_model and session_approval_mode_control. Session-specific options still require an advertised model, mode or effort. session_context_usage and session_supported_commands enable their own reads. session_turn_status plus session_cancel guard scoped cancellation. session_tasks and session_async_user_questions do not authorize actions for a different chat.

session_mid_turn_send_now enables steering. The release also advertises session_mid_turn_reorder and session_mid_turn_message_mutation. Syntra edits only its own queue and transfers ownership on acceptance. session_resume, session_load, session_branch, session_transcript_pagination and workspace_persisted_transcript support recovery and branching. session_turn_navigation is additionally required for paginated import. The presence of session_rewind alone does not establish a safe file rollback. auth_device_flow alone does not establish that the account accepts that flow. See [settings](../../crates/syntra-providers/src/qwen/settings.rs), [access](../../crates/syntra-host/src/server/qwen/transport/access.rs) and [history gates](../../crates/syntra-host/src/server/qwen/transport/history.rs).

## Workflow comparison

Claude Code and Codex columns identify Syntra's existing reference paths. They were not retested against paid services in this change.

| Workflow | Claude Code | Codex | Qwen Code |
|---|---|---|---|
| Target and process | CLI per chat | Shared app-server | Managed serve with per-session SSE and client id |
| Setup and login | CLI login | CLI login | npm check/install, interactive /auth, capability-gated browser login, discovery. No silent fallback |
| Prompt, partial output, stop | Stream JSON | Thread and turn events | Native content blocks, terminal events, guarded cancel. No automatic retry |
| Queue and steer | Syntra queue | Queue and steer | Syntra queue, capability-gated text steering. No remote queue editor |
| Permissions and forms | Control requests | Server requests | Single-use votes, external resolution, blocking and nonblocking questions. No automatic persistent grants |
| Model, tools and context | CLI settings | Thread settings | Runtime catalog, guarded changes, default or plan, tool results and diffs, conditional image input, builtin compress via confirmed /compact |
| Workers | Child sessions | Child threads | Parent links, local child sessions, summaries, shell output and scoped stop. Cross-workspace delegation unavailable |
| History | CLI history | Thread history | Verified resume and turn branches. Paginated HTTP and read-only local JSONL import into independent chats. No destructive upstream rewind or deletion |
| Statistics and limits | Provider usage | Provider usage | Per-round usage when supplied. Separate daemon capacity, throttling, explicit quota and balance errors. No authoritative subscription reset or automatic continuation |
| Commands | Reviewed CLI actions | Thread actions and skills | Confirmed /compact maps to builtin compress. Confirmed /review requires the advertised bundled skill in ACP-compatible mode and accepts no options. /context and /plan use desktop controls |
| Extensions | CLI configuration | Runtime catalogs | Read-only home and chat inventories for agents, tools, MCP, skills, hooks, instructions and extensions. Shared configuration stays in Qwen Code |
| Desktop | Search, projects, splits, tabs, tray | Search, projects, splits, tabs, tray | Shared session shell and project navigation. Native split branch, tray reopen and restored drafts use the same local store. Updater handoff remains unverified |

### Implementation and test map

The reference columns below describe existing Syntra workflows. Live coverage uses the disposable Windows model. Offline coverage includes shared application regression tests and Qwen-specific fixtures. Tests named without paths are in [the application integration suite](../../crates/syntra/tests).

| Area | Codex | Claude Code | Qwen implementation and checks |
|---|---|---|---|
| Defaults, models, account | Account catalog and thread options | CLI profile and runtime options | [Sign-in](../../crates/syntra-ui/src/app/sign_in.rs), [provider setup](../../crates/syntra-ui/src/app/preferences/providers.rs), [adapter settings](../../crates/syntra-providers/src/qwen/settings.rs). Live model discovery and guarded switch. Offline failure, cancellation, expiry and option visibility. |
| Identity, sessions, worktrees | Thread ID and workspace | Session ID and working directory | [Runtime connections](../../crates/syntra/src/runtime/connections.rs), [host](../../crates/syntra-host/src/server/qwen/mod.rs). Live resume, canonical workspace and split branch. Offline projects, project_models, turn_branch and store migration. No implicit retargeting. |
| Drafts, quote, paste, images | Composer with attachments | Composer with attachments | [Settings and input validation](../../crates/syntra-providers/src/qwen/settings.rs). Offline image_limits, quote_draft, transfer_draft and provider image fixtures. No live multimodal backend. |
| Actions while running | Queue, steer, interrupt | Queue and interrupt | [Adapter](../../crates/syntra-providers/src/qwen/mod.rs), [Stage](../../crates/syntra/tests/qwen.rs). Live remove, undo, delivery, Send now and stop. Offline queue_actions and queue_crash. |
| Text, context and compaction | Thread deltas and limits | Stream and usage | [Stream](../../crates/syntra-providers/src/qwen/stream.rs), [fixtures](../../crates/syntra-providers/src/qwen/tests.rs). Live partial text. Offline usage, hidden-thought filtering and compaction gates. No synthetic subscription balance. |
| Decisions and questions | Approval and input requests | CLI permission events | [Interactions](../../crates/syntra-providers/src/qwen/interactions.rs). Live write refusal, approval, read, question and external resolution. Offline async forms, duplicate receipts, scope and stale votes. |
| Git, tasks and activity | Thread tools and children | Tools and agents | [Tasks](../../crates/syntra-providers/src/qwen/tasks.rs), [async fixtures](../../crates/syntra-providers/src/qwen/tests/async_tasks.rs). Live file state and child failure. Offline git_workflows, worker_status, live_workers, diffs and task snapshots. |
| Commands, diagnostics, export | Thread and local commands | Provider and local commands | [Slash actions](../../crates/syntra-ui/src/app/suggestions/slash.rs), [reports](../../crates/syntra-ui/src/app/suggestions/native.rs). Live /debug-config. Offline native_commands, review guards, context and export. CLI-only operations stay in the CLI. |
| Archive, import and search | Thread archive | CLI archive | [HTTP import](../../crates/syntra/src/runtime/import/qwen.rs), [parser](../../crates/syntra-providers/src/history/qwen.rs). Live route reads. Offline acp_history, duplicate prevention, target matching, archive selection and tool parsing. Upstream names, archives and deletion are outside Syntra's local organization. |
| Statistics, notifications and updates | Shared store and background owner | Shared store and background owner | [State](../../crates/syntra-core/src/session.rs), [store](../../crates/syntra-store/src/blocks.rs), [continuity tests](../../crates/syntra-providers/src/qwen/tests/continuity.rs). Live tray reopen and restoration. Offline turn_usage, process_usage, visual_reading and worker_overlay. No verified live update handoff. |

### Compatibility and checks

The serialized provider key remains `qwen`. The AcpAgent discriminant is retained for persisted settings, tabs, models and statistics. It no longer selects the ACP adapter. A pre-native chat with target facts, no conflicting profile or import binding, a known upstream ID and two final confirmed text blocks can be checked against the exact trusted workspace and the final transcript pair. Each local block must fit in 16 KiB. Only a successful handshake promotes the binding. Unverifiable histories remain local with explicit continuation in a fresh thread. Schema 14 adds a cursor table. Imported archives retain their source and do not claim a live CLI session. Provider enablement defaults are unchanged.

- [Transport tests](../../crates/syntra-host/src/server/qwen/transport/tests.rs) and [launcher tests](../../crates/syntra-host/src/server/qwen/tests.rs)
- [Adapter fixtures](../../crates/syntra-providers/src/qwen/tests.rs) and [archive parser tests](../../crates/syntra-providers/src/history/tests.rs)
- [Migration and statistics](../../crates/syntra-store/tests/qwen.rs) and [native UI flow](../../crates/syntra/tests/qwen.rs)

```powershell
$env:CARGO_BUILD_JOBS = "8"
cargo build --locked -p syntra-lab --bins
cargo test --locked -p syntra-host --lib qwen
cargo test --locked -p syntra-providers --lib qwen
cargo test --locked -p syntra-store --test qwen
cargo test --locked -p syntra-store --test store qwen_checkpoint
cargo test --locked -p syntra --test acp_history
cargo test --locked -p syntra-ui --lib qwen
```

For the isolated Windows launcher test set SYNTRA_TEST_NODE to the absolute node.exe and SYNTRA_TEST_QWEN_CLI to the absolute private npm cli-entry.js. Run `cargo test -p syntra-host --lib qwen_live_authenticated_shared_daemon -- --ignored --nocapture`. The live test checked sharing across folders, 16 leases, refusal of a 17th, and tree cleanup. A sample cold start took 1.00 s to announce the listener and 3.67 s to expose workspaces. Five processes totalled about 634 MiB of summed working sets after warmup and about 1% of one core while idle. Sample shutdown times ranged from 32 to 75 ms. These are observations on one Windows machine, not performance guarantees.

### Service comparison

The final isolated host run reported a 437 ms listener startup, 6 processes, 679,316 KiB summed resident memory, 0.78% of one core over two seconds and 29 ms shutdown. Three consecutive Stage runs observed 168, 173 and 148 ms from loopback model output to an offscreen frame including GPU readback. Each run saw 16 model requests. An earlier test that released the streaming response immediately after admission sometimes saw a separate skills reminder request before cancellation. The current test holds the response open until steering reaches the model. The number of internal Qwen model calls in a race with natural completion remains outside Syntra's control.

In a second disposable Windows environment, `qwen daemon start --hostname 127.0.0.1 --port 0 --require-auth --workspace <cwd> --no-web --no-save-token --wait --json` returned after 5.91 s. The same 401/200 health checks passed. Five processes used about 728 MiB of summed working sets and 0.54% of a core over a short idle sample. The stop command for this test port exited with code 1 after 1.90 s and all five processes remained. The test cleaned up its own process tree. The cause was not established. These measurements and the ability to directly own startup, shutdown and authorization favor foreground serve. An unrelated local daemon cannot be authenticated and matched to a profile by port alone. No external service was attached, stopped or benchmarked.

### Desktop reproduction

Build the lab binaries above, then run `cargo test --locked -p syntra --test qwen --no-run` and use the exact test executable printed by Cargo. The [test-only Python launcher](../../scripts/qwen-stage.py) runs a local HTTP model with synthetic responses and a private home. Supply a private global-layout npm shim for this test. The launcher test above takes the JS entry point instead.

```powershell
py -B scripts/qwen-stage.py --test-binary $testBinary --cli $privateQwenCmd --shots $outputDirectory
py -B scripts/qwen-recovery.py --cli-entry $privateCliEntry
```

In the Windows offscreen renderer the [real settings probe](qwen-evidence/qwen-settings-en.png) reported 0.36.0. The test sent one prompt, moved to the tray, reopened and displayed the [first reply](qwen-evidence/qwen-response-en.png). [Chat diagnostics](qwen-evidence/qwen-config-en.png) showed the current backend, tools, skills and one instruction file. A fresh shell restored the chat at 125%, resized to [150% in Russian](qwen-evidence/qwen-narrow-ru.png), sent another prompt and showed [two replies](qwen-evidence/qwen-resumed-ru.png). A second restart with the native marker removed verified a legacy candidate. A [new branch](qwen-evidence/qwen-branched-en.png) started at turn one with a distinct upstream ID. The test [denied a write](qwen-evidence/qwen-deny.png), approved a second write, read back its content, [answered a question](qwen-evidence/qwen-question.png), removed and restored a queued item, used [Send now](qwen-evidence/qwen-steer.png) and [stopped a partial answer](qwen-evidence/qwen-stopped.png). The [import screenshot](qwen-evidence/qwen-import-selected.png) uses a local archive fixture.

After a CLI update, install the new package into an isolated npm prefix. Read both serve and daemon help and repeat the host, Stage and [protocol tests](../../scripts/qwen-recovery.py) above. Use the same private prefix for the shim and cli-entry.js. Compare the live capability response with the conditions in settings.rs and the table above. The protocol script creates a real ACP session with a synthetic model, terminates ACP and checks its exact transcript and resume through HTTP. It also exercises three concurrent chats, an external vote, model isolation, child failure, lost admission, a daemon restart and replay overflow. Any new status, event or request count needs investigation. Keep tokens, headers, raw traces and the test CLI outside the repository.

Independent transport and desktop reviews led to regression checks for subscriber eviction, approval decisions by another client, mode changes, compact dispatch and legacy archive parsing. The end-to-end restart check exposed the nested workspace conflict. Settings checks cover the renderer and accessibility tree. They do not measure screen reader behavior or an installed desktop package.

### Windows verification on 2027-01-01

The locked lab build, workspace format check and Clippy with warnings denied passed. The Windows workspace run completed with 2,819 passed, 91 ignored and no failures. Subsequent project inventory and transcript checks were followed by a library rerun with 2,458 passed and 25 ignored. Targeted checks cover the later UI and workspace event changes. These runs refer to a development tree with concurrent changes.

The Codex quota scene in `visual_reading` originally expected a background completion in a focused chat. The corrected test checks the retained result while the window lacks focus, then verifies dismissal and access to usage limits after focus returns. Both visual tests passed, including signed geometry, as did 22 related Working and attention tests. See the [Russian acceptance report](qwen-evidence/acceptance.ru.md) for the scope of each check.

Preview remains appropriate. A real user login, paid streaming, billing, unattended updates, Linux and WSL operation, long-running recovery, complete worker parity and compatibility with other CLI releases remain unverified.
