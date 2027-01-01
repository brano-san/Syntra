# Kimi Code

Kimi Code is an opt-in provider. A native Rust adapter talks to the official CLI over the Agent Client Protocol (`kimi acp`, JSON-RPC over stdio). The tested CLI is 2.12.0, npm `@moonshot-ai/kimi-code`, MIT. The archived Python `kimi-cli` shares the command name and is rejected with an explanation.

The model turns behind this document came from a scripted loopback model. A completed Kimi sign-in, subscription models and real quota errors have **not** been exercised. See [what is verified](#verification).

## Account and payment

The CLI owns the credentials. Syntra never reads, copies or stores tokens and never moves a sign-in between Windows and WSL.

1. **Sign in to Kimi** starts `kimi login` in the selected environment. The CLI opens the system browser and polls for the result. Syntra shows the one-time code and accepts links only on `kimi.com` and `kimi.ai` over HTTPS.
2. The CLI replaces an expired code by itself. Cancelling or closing the sign-in stops its process tree. The limit is 15 minutes.
3. ACP `authenticate` only checks an existing sign-in. Syntra does not present it as a login.
4. **Sign out** uses ACP `logout`. It signs out every Kimi application sharing that CLI home.

Kimi's [data and client guidance](https://www.kimi.com/code/docs/en/) lists ACP as the way to embed the CLI in another client. Subscriptions are for personal interactive use. Syntra therefore does not resume Kimi chats automatically when a limit resets.

`kimi provider list` tells which provider pays. The plain form prints no secrets. Its `--json` form prints API keys, so Syntra never calls it. Models named `kimi-code/<id>` belong to the Kimi account. Every other prefix is a provider the user configured in the CLI and may be charged separately. Environment variables that redirect requests are reported by name only. The CLI does not report whether the plan is active, and Syntra says so. Syntra never switches a model or provider after an error.

## Process model

One `kimi acp` process serves every Kimi chat in an environment with the same CLI path. Measured on Windows with 2.12.0:

| Layout | Memory |
| --- | --- |
| One process, eight sessions | 311 MB |
| Four processes, one session each | 1103 MB |

Four sessions streamed in parallel in one process without slowing each other. A process needs 0.6–0.7 s to initialize and 0.2–0.4 s to open a session.

The process starts when Kimi is first needed. Starting Syntra does not launch it unless a Kimi chat is already on screen. An account check keeps it for two minutes so the first chat can reuse it. It stops with its last chat. A crash affects every chat in that environment: each one shows the lost connection and can reconnect. No message is resent.

### Alternatives

| Interface | Result |
| --- | --- |
| `kimi acp` | Chosen. Documented for embedding, owns sign-in, needs no port or server. |
| KAP and `kimi web` (HTTP and WebSocket) | Rejected. It adds explicit turn events, token usage and the quota route, but its account routes are marked unstable, it needs a local server, and it does not exit when its parent does. |
| ACP together with KAP | Rejected. Two owners of one session can lock each other out. |
| Python Wire protocol | Rejected. The project is archived. |

ACP leaves three gaps. Syntra fills two: the end of an autonomous turn is recognised from `usage_update`, and subagents from the `agent-N` prefix of tool identifiers. Subscription limits stay unavailable.

## Behaviour worth knowing

- **Modes.** Ask is `default`, Plan is `plan`, Auto is `yolo`, Full access is `auto`. Kimi's own `auto` runs unattended and skips questions, which is why it maps to Full access.
- **Approve for this session** covers only that exact command or path.
- **Plans.** Approving a plan leaves plan mode. Alternatives named by the agent appear as separate buttons.
- **Steering** uses `_session/steering`. If Kimi reports no running turn, the text stays in the draft or queue.
- **Background work** continues after a turn. Kimi sends no message when a background turn fails.
- **Retries.** Kimi does not withdraw partial text before a retry. Syntra marks the retry.
- **`/undo`** changes the conversation only. Files stay as they are.
- **Busy session.** A session open in another Kimi application cannot be opened here at the same time.

## Limits and usage

ACP has no quota interface. The only source is an unstable local server route, and reading it with the CLI's token is not acceptable. Syntra shows that the limits are not provided by the CLI and links to the official page. No percentage is invented.

ACP reports context fill but no token split. The CLI writes the split to its own session journal. After each turn a background thread reads the lines added to that journal and attaches input, output and cached tokens to the turn. The journal and ACP identifiers carry the same turn number, and usage is matched by that number, so a resumed or forked chat is not counted twice. If the journal cannot be read, or the chat is closed in the first moments after a turn, usage stays unknown. Tokens of a subagent that finishes later are added to the next turn. Syntra shows no price.

## History

The import reads `sessions/<workspace>/<session>` in the Kimi home of the selected environment without starting the CLI. It covers chats created in the terminal, over ACP and in the desktop application. Text, reasoning, tools, images, questions and subagents are copied. Originals are never changed, and credential files are never opened. The supported journal versions are 1.0 to 1.5. Newer versions are reported instead of guessed.

An imported chat is a local copy. **Continue the original** opens the same Kimi session through `session/resume`. It is offered only when the folder matches and no other chat in Syntra owns the session. Imported usage is shown per reply and left out of the statistics totals.

## Protocol details

- A JSON-RPC batch makes the process exit. Syntra sends single frames.
- `-32000` also covers 403 errors with a readable message. Quota errors carry no code of their own and are recognised by text.
- `session/list` works without a sign-in and is not a complete list.
- `plan_revise` and `plan_reject_and_exit` share one kind. Replies use the option identifier.
- A cancelled turn withdraws open forms but not permission requests. Syntra closes both.
- Client file system and terminal capabilities are not advertised, because the CLI works on files itself.
- The CLI loads project skills from `.kimi-code/skills` and `.agents/skills` without a trust prompt. Syntra reads the folder names in the background and shows a warning under the message field before the first message. After the CLI starts, the warning is kept in the chat once; it returns only when the project brings new names. It does not block them and does not notice a changed file under a known name.
- Project MCP servers and permission rules take effect only after the folder is trusted in the terminal version of Kimi Code. The CLI skips them silently over ACP.

## Verification

| Checked | How |
| --- | --- |
| Protocol, streaming, approvals, questions, steering, background turns, forks | CLI 2.12.0 in an isolated home with a scripted loopback model. Captures without personal data are replayed in `acp/kimi/tests`. |
| Version, payment source, sign-out without an account, sign-in text | The same isolated CLI, without completing a sign-in |
| History and usage | Eleven corpora written by the isolated CLI, plus synthetic damaged journals |
| The window flow: sign-in, model choice, approval, question, steering, stop, two chats in one process, restart, sign-out | `crates/syntra/tests/kimi.rs` with a fake CLI from `tools/syntra-lab` |

Not checked: a completed sign-in, a subscription, real quota errors, and installing or upgrading the CLI from Syntra on a real system.

## Icon

The provider mark is redrawn as vector strokes from `apps/desktop/src/renderer/ui/icons/kimi/kimi.svg` in the [Kimi Code repository](https://github.com/MoonshotAI/kimi-code) at commit `fb9d7e33f5c6e99e42efe91226c3baefe047495a`, MIT. The licence covers the file. It grants no trademark rights, and the mark only identifies the provider.

