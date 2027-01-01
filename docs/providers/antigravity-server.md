# ADR · Antigravity process ownership

## Decision

Keep the background runtime as the persistent stdio owner. Use one ACP host per chat, prefer `agy acp --process-per-session` when the selected CLI advertises it, and respect explicit launcher arguments. Keep the connection alive when the UI hides. Treat disconnection as potentially interrupted work. An exact-ID resume or replay is insufficient evidence of ongoing execution. Never repeat a prompt to recover. Do not start a shared daemon, enable Remote Control, attach through undocumented flags, or stop a shared process.

The [ACP guide](https://antigravity.google/docs/ide/extensions/acp/) describes the worker flag and stdio transport. The [Agent View guide](https://antigravity.google/docs/cli/agent-view/) documents live sharing across CLI terminals. Neither provides a tested contract for controlling the same live work from ACP and Agent View. Multiplexing requires independent evidence for worker failures, permissions and cancellation before consolidating hosts.

## Observations · 2027-01-01 Moscow time

No `agy` on PATH in either environment, no matching process found. Used the [official 1.6.7 release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.6.7) x64 archives, compared SHA-256 with GitHub release metadata, extracted only in temporary test directories and used copies named `agy`. Windows signature valid. No global installation, terminal login, model request, private endpoint, account change or existing server shutdown.

| Environment | Executable | Account and discovery |
|---|---|---|
| Windows 10.0.26200 x64 | `%TEMP%\syntra-agy-research\agy.exe` | `--version` 1.6.7. Server inactive. Even with an allowlisted environment and fresh HOME, USERPROFILE, APPDATA, LOCALAPPDATA, TEMP and workspace, `login --status` returned 0. Both `models` and `usage --json` returned 1 for regional ineligibility. During the initial automated B probe, list returned a sessions field and new returned sessionId, models, modes and configOptions. No content or ID recorded. A blank session may have been created. Stopped further native probes because account isolation could not be established. |
| Ubuntu 22.04 on WSL2 6.6.87.2 x86_64 | `/tmp/syntra-agy-research.*/agy` | Same version. Clean allowlisted environment, fresh HOME and TMPDIR under /tmp, no credentials. Server inactive. `login --status`, `models`, `usage --json` each exited 1 requiring sign-in. No account-specific catalog, reset data or quota schema measured. |

`--help` exposed acp, login, models, usage, update, mcp, server, --server and --no-server. WSL `acp --help` exposed --stdio (default), --process-per-session, --login, --disable-telemetry, --sandbox, --gemini-dir and --app-data-dir. `server --help` exposed start, status, stop, restart and run. `login --help` documented --status and --no-browser. Help may go to stderr. See [CLI reference](https://antigravity.google/docs/cli/reference/) and [usage](https://antigravity.google/docs/cli/commands/usage/).

Both platforms answered [initialize](https://agentclientprotocol.com/protocol/initialization) with ACP 1, agentInfo name `Antigravity ACP Server`, version 1.6.7. Advertised image, audio and embeddedContext, loadSession, session capabilities resume, close, load, list, additionalDirectories and fork, HTTP MCP, logout and Antigravity metadata tier, systemPrompt.append, autoReview and turnUsage. Methods were `oauth-personal` (Continue with Google), `gemini-api-key` and `agent-platform`. Advertising a method does not verify sign-in, model availability, billing or steering.

| Case | Result |
|---|---|
| A · plain | WSL initialized, list and new returned -32000 signed out. EOF exit 0. |
| B · worker | Same on WSL. Extra worker processes observed and gone after EOF. Windows initialized, results above, EOF exit 0. |
| C · shared positive control | Isolated WSL `server start` exited 1 requiring saved CLI credentials. Two `agy --server` launches in separate pseudo-terminals each exited 1. Status remained inactive. No live detach test possible. |
| D · ACP with shared server | Blocked by C. With no server running, `agy --server acp` still answered initialize in 71 ms and failed list and new with -32000. Parser acceptance cannot establish shared ownership. |
| E · background and crash | No authorized running turn. EOF cleanup observed only. UI continuity, missed events, approval races, worker survival, stop and reconnect to running work remain unverified live. |

The Linux-only ignored test `antigravity_real_cli_signed_out_probe` ran through `syntra-hostd` with an empty temporary HOME and a cleared environment. It confirmed the signed-out state, absent quota and model data, worker availability and a permission error from a real ACP session list. This did not open a conversation.

### Resource sample

WSL single run with one or three independent clients, first two in the same disposable folder, third in a second folder. Timings are elapsed from process creation. No usable session reached. Sampled Linux /proc process trees, each PID counted once, RSS includes shared pages for every mapping and can overstate physical cost. CPU is sampled cumulative user plus system time, including transient children observed. No additional CPU ticks in a two-second idle window after 500 ms settling. No remaining observed workers after EOF. These are signed-out probes, **not estimates of active turn costs**.

| Mode | Clients | Initialize ms | New failed ms | Processes peak / idle | RSS MiB peak / idle | CPU ms |
|---|---:|---:|---:|---:|---:|---:|
| Plain | 1 | 73 | 99 | 1 / 1 | 240.4 / 240.4 | 140 |
| Plain | 3 | 99–105 | 152–153 | 3 / 3 | 723.0 / 723.0 | 590 |
| Worker | 1 | 84 | 359 | 3 / 2 | 676.1 / 440.2 | 490 |
| Worker | 3 | 82–83 | 405–411 | 9 / 6 | 2047.2 / 1321.0 | 1570 |

### Retest

Run `python3 scripts/probe-antigravity.py /absolute/path/to/agy` under a disposable Linux user. It checks signed-out status and an inactive server before the protocol checks. The script does not start a daemon. Repeat C manually with `agy server status`, `agy server start` and two terminals using `agy --server` only under an isolated authorized test user. Use a separate Windows OS account or disposable VM, since environment overrides alone were insufficient. Confirm exact live session identity, a unique marker executed once, scoped permission and cancellation events, subagent IDs and work survival after UI close, then independently after pipe loss. Compare Google and other authorized accounts separately. Retest D only using documented attachment interfaces. Keep Preview until the live acceptance gate passes.
