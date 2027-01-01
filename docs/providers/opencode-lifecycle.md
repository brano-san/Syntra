# Historical 1.19.6 report · OpenCode ownership and startup checks

These observations predate the change to the 2.7.0 minimum. See the [current verification report](opencode-evidence/v2.7.0.md).

## What is available

The [CLI documentation](https://opencode.ai/docs/cli/) describes a shared background service. The [development API](https://opencode.ai/docs/build/api) also includes `GET /api/info` for identifying an instance. The [1.19.6 Windows distribution](https://registry.npmjs.org/opencode-windows-x64/1.19.6) behaved differently in a disposable profile.

| Candidate | Observed on Windows x64 | Syntra behavior |
| --- | --- | --- |
| Shared background service | No service subcommand in CLI help. Running `service --help` returned the general help text with exit code 0. No server identity operation in the release document. | Auto refuses to launch alongside a service registration or a busy Syntra lease. Stop the service in its owner and check again. Syntra never removes a registration. |
| Managed `serve` | `serve --help` accepts hostname, port and mDNS settings. Port zero selected 4096 on a free machine and a different port when occupied. An explicitly occupied port failed before the listening banner. | Auto and Managed start one private child under the target host. Reserve an OS-selected loopback port and specify it explicitly, disable mDNS, require the exact listening address. Report a busy port separately. |
| Existing local server | The CLI has an attach command. Authenticated `GET /api/info` returned HTML with status 200. `GET /path` returned home, state, config, worktree and directory. It supplies neither an operating-system owner nor a database identity. A custom `OPENCODE_DB` moved the database outside the normal data root without changing those fields. | External attachment is unavailable for this version. Knowing a port or seeing a matching path cannot establish ownership or exclusive execution. Syntra does not inspect another process's credentials, adopt that process, or issue commands to it. |

## Managed startup

The host resolves the executable inside the selected target. It rejects ambiguous profile roots and database overrides, checks for a service marker, locks the data directory's `syntra-http.lock` and rechecks the marker. It holds the lease through the managed process lifetime. The lock file contains no password or connection information. The lease coordinates Syntra instances only. An independently launched `serve` process can ignore it. Avoid editing an active session from another client.

Within an 18-second readiness deadline, the host requires the exact listening banner, an HTTP 401 challenge, authenticated health for the pinned release, a matching state directory from `GET /path` and a successful event subscription. Startup failures return localized messages. No raw child stderr, profile values, HTTP errors or auth headers go into them. Refusal, timeout or protocol mismatch ends the attempt without a second launch. The child process tree belongs to Syntra. Separate host targets keep separate local clients and leases.

## Verification

The [host tests](../../crates/syntra-host/src/server/running/opencode/tests.rs) include service and lease conflicts, malformed roots, profile mismatch, an occupied loopback port, auth challenges, wrong version and disconnected event streams. The [isolated transport test](../../crates/syntra-host/tests/opencode.rs) uses the real CLI with two Git workspaces, opens three sessions, verifies each server event, restarts and checks all original IDs and directories. Use the [test instructions](opencode-evidence/README.md) to reproduce it.

The process sample includes members of the server's process tree once per process identity. It excludes the separate test driver and host helper. Each measurement waits ten seconds after creation and takes three consecutive five-second intervals. CPU is expressed as a percentage of one core. Memory is the sum of resident bytes and can include shared pages. This short idle test has no active model turn.

Cold profiles can still install dependencies in the background. The [release's configuration loader](https://github.com/anomalyco/opencode/blob/v1.19.6/packages/opencode/src/config/config.ts#L417-L436) starts a separate dependency installation. In a disposable profile with network access the npm cache and config dependencies grew during measurement, and subsequent session creation exceeded the ordinary HTTP deadline. Those samples cannot establish idle usage. The transport fixture sets npm offline, directs external HTTP traffic to a closed local port and exempts loopback. This only affects the test child. Normal Syntra launches leave the user's npm settings alone.

The isolated Windows run on 2027-01-01 reached subscribed readiness in 3.017 s and restarted in 2.936 s. All three original IDs survived the restart. The run took 61.99 s.

| Open sessions | Processes in each sample | Median resident memory | Median CPU, one core | CPU range |
| --- | --- | ---: | ---: | ---: |
| 1 | 2, 2, 2 | 493.6 MiB | 0.62% | 0.00–2.50% |
| 3 | 2, 2, 2 | 494.6 MiB | 0.00% | 0.00–1.25% |

## CLI package verification

On Windows x64, Node 24.19.0 and npm 11.17.0 installed the official [opencode-ai package](https://registry.npmjs.org/opencode-ai/1.19.6) at 1.19.5 and upgraded it to 1.19.6 in an empty temporary prefix. Each operation used isolated home, config and cache paths. The executable printed the requested version after each operation, and the npm shim referred to `node_modules/opencode-ai/bin/opencode.exe`. The test uninstalled the disposable package and cleared its dedicated npm cache. It exercised the actual npm installation and upgrade, without invoking Syntra's interactive installer or modifying an installed production profile.
