# OpenCode server decision

## Stable CLI 2.7.0 or later

The tested release is [2.7.0](https://github.com/anomalyco/opencode/releases/tag/v2.7.0). See the [API documentation](https://opencode.ai/docs/build/api) and [verification record](opencode-evidence/v2.7.0.md). Older releases and ambiguous or prerelease version strings are rejected. Later stable versions still have to pass the runtime checks.

Syntra runs `serve` on IPv4 loopback with an explicit port, target-local profile lock and generated server password. It checks the authenticated `GET /api/info` version and PID against the process launched for that target, then waits for `server.connected` on `GET /api/event`. Linux tracks the server PID separately from the child supervisor. Environment and profile selection stay local to the target.

| Operation | 2.7.0 wire contract |
| --- | --- |
| Discovery | Directory-scoped model, default model, agent, command, skill, integration and MCP queries under `/api`. |
| Session and history | `/api/session`, active sessions and paginated messages. Verify ID, directory and Ask policy before sending. Fork uses the exclusive before boundary. |
| Delivery | Verify agent and model switches. Send one prompt with a stable ID. A command without a returned ID requires a unique new user message. Uncertain delivery never triggers replay. |
| Approval | Read permission requests and forms. Submit decisions to their owning session and request ID. Recheck form fields and map option labels to values. |
| Stop and compact | Use session interrupt and compact. Confirm completion from the admitted compaction message. |
| Streaming | Decode type, data and location. The host converts public parts, tool status, requests and token data into internal events. Internal operation names are independent of HTTP routes. |

There is no fallback to the legacy wire protocol. Keep existing chat identities and local transcripts. Only resume a session after its original scope and policy are verified.

## Historical compatibility review for 1.19.6

The remainder of this document records the previous release contract. Its installation instructions, route names and version pin no longer apply.

| Evidence | Observed contract | Decision |
| --- | --- | --- |
| [Official server API](https://opencode.ai/docs/build/api), [SDK](https://opencode.ai/docs/sdk/) and [ACP](https://opencode.ai/docs/acp/) | Multiple surfaces exist. Server sessions have native IDs and structured events. | Use the HTTP API from Rust. Leave independently configured ACP launchers alone. |
| [One-commit source snapshot](https://github.com/anomalyco/opencode/tree/2ecef5d18eee1d76602b6d5452fb870bbe7b99cc) | [CLI handler](https://github.com/anomalyco/opencode/blob/2ecef5d18eee1d76602b6d5452fb870bbe7b99cc/packages/cli/src/commands/handlers/serve.ts), [protocol](https://github.com/anomalyco/opencode/blob/2ecef5d18eee1d76602b6d5452fb870bbe7b99cc/packages/protocol/openapi.json), [session handlers](https://github.com/anomalyco/opencode/blob/2ecef5d18eee1d76602b6d5452fb870bbe7b99cc/packages/server/src/handlers/session.ts) and [inbox](https://github.com/anomalyco/opencode/blob/2ecef5d18eee1d76602b6d5452fb870bbe7b99cc/packages/core/src/session/inbox.ts). The experimental HttpApi schema reports 0.0.1 and 223 operations, including /api/session/{sessionID}/inbox and /api/event. | This is a separate development snapshot. Its service, stdio and inbox behavior cannot establish support in a released binary. |
| [Windows x64 package 1.19.6](https://registry.npmjs.org/opencode-windows-x64/1.19.6) | Disposable npm binary, authenticated /global/health, /doc info.version 1.0.0. The /api subset includes v2.health.get, v2.session.prompt, switchAgent, switchModel, compact, interrupt and v2.event.subscribe with data. Missing v2 command and inbox. /api/info returned HTML with HTTP 200. | Pin CLI **1.19.6**. Use only its unprefixed operations and payload.properties events. Treat HTML, other versions and incorrect framing as incompatible. No automatic fallback. |

## Wire map for 1.19.6

Paths below are relative to the origin selected by the host. Session requests carry the target directory. The explicit all-project import list omits it.

| Purpose | Operations | Checks and recovery |
| --- | --- | --- |
| Identity | GET /global/health (global.health), /path (path.get), /global/event (global.event) | Require an unauthenticated 401, then authenticated healthy and exact version. Match the reported state directory to the locked profile. Require SSE media type and server.connected before accepting work. |
| Discovery | GET /provider/auth (provider.auth), /provider (provider.list), /agent (app.agents), /command (command.list) | Expose labels and connected models, validate model, agent and variant against the chat's own directory. Keep authentication in the CLI. |
| Binding | POST /session (session.create), GET /session/{id} (session.get), /session/status (session.status) | Require ses_ ID, matching directory, no routed workspace, wildcard Ask rules and an idle session. Resume also requires the stored ID. Reject child, reverted or archived sessions. No title matching or implicit replacement. |
| Extensions | GET /experimental/tool/ids (tool.ids), /skill (app.skills), /mcp (mcp.status) | Optional discovery in the profile directory. Bound the returned names and map known states. If unavailable, omit that inventory. Never send configuration or server diagnostics to the view. |
| Branch | POST /session/{id}/fork (session.fork), PATCH /session/{copy} (session.update), GET /session/{copy} (session.get) | Check source and project, then omit the boundary or pass the next user messageID as the exclusive boundary. Require a distinct ses_ response with the same project and directory. Apply only wildcard Ask to the new copy. Read it back and verify idle before binding. If ambiguous, inspect the server list before any manual retry. |
| Turns | POST /session/{id}/prompt_async (session.prompt_async), /command (session.command), /summarize (session.summarize), /abort (session.abort) | Stable msg_syntra_ key. 204 admits a prompt. Reconcile assistant parentID and terminal state against status. Abort needs the same connection and turn. The server abort operation itself is session-wide. |
| Recovery | GET /session/{id}/message (session.messages), /children (session.children), /permission (permission.list), /question (question.list), /session/status | Up to 100 root messages and 50 per new or active child on recovery. Use absolute part snapshots to replace deltas. Re-read after overlapping changes. Unknown outcomes stay visible. |
| Decisions | POST /permission/{requestID}/reply (permission.reply), /question/{requestID}/reply or /reject (question.reply, question.reject) | Bind the request and scope. Check the server response or corresponding event. Withhold persistent allow. Never retry a write after losing its response. |
| Import | GET /experimental/session?limit=200&cursor={updated} (experimental.session.list), session.get, session.messages, session.get | Experimental list spans separate Git projects. Plain session.list was project-scoped. Omit the cursor on the first page. Reject changed identity, title, parent or timestamps. No writes to the source history. |

## Ownership and failure handling

Auto and Managed both require an owned server. The release has no verified contract for adopting an existing owner with the same profile, target and permissions. Existing-server attachment is unavailable. A registered service or a busy profile lock blocks launch. This lock coordinates Syntra instances only. A manually started independent CLI can still change state. Avoid modifying the same active session from another client.

The host reserves a loopback port, releases it for the child, then checks the exact startup banner and challenge. A bind race fails startup. It supplies a fresh password in the child environment, disables auto-update and never forwards the password, server output or raw HTTP error bodies to the UI. No external origin, redirects, proxy or cross-target forwarding. The host process tree owns teardown. Reuse one process per active target scope. Closing to tray preserves the running runtime. Explicit quit stops owned work.

The CLI version probe can use the remaining discovery budget of seven seconds. Report a failed version probe separately from a missing path. Server readiness has an 18 s deadline. The host limits HTTP responses to 16 MiB and framed commands to 32 MiB. A separate worker handles long requests. Another concurrent long operation receives a conflict. The adapter limits pending chat requests and invalidates their IDs on detach. SSE reconnect uses up to five attempts with exponential backoff and jitter. On a gap, request snapshots before trusting completion. During a long active turn the watchdog also rechecks state. Idle chats have no periodic message scan. No automatic resubmission, including after process death.

## Upgrade procedure

1. Obtain one disposable copy of the exact release and record the CLI version, authenticated /doc schema and upstream SHA separately. Compare the selected operations, event envelope, authentication and service ownership against this table.
2. Run the transport, adapter, history, storage and UI checks in [the evidence notes](opencode-evidence/README.md). Check a dropped POST response, lost SSE, overlapping children, stale permissions, paths with spaces and non-ASCII characters, two separate Git workspaces and restart. Recheck the fork boundary and effective policy on the new copy.
3. Check npm identity and platform dependency, minimum version, host and adapter version guards, localized install and error text together. Revalidate on Windows, Linux and a specific WSL distribution. Keep Preview until outstanding rows in [the matrix](opencode.md) have evidence.
