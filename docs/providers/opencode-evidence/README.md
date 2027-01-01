# Historical 1.19.6 report · OpenCode Preview verification · Windows x64 · 2027-01-01

These observations predate the change to the 2.7.0 minimum. See the [current verification report](v2.7.0.md).

See the [real Ollama results on Windows and Linux under WSL](duggles.md) for a separate run with local inference.

## What ran

The official 1.19.6 CLI ran with a temporary home, XDG directories, disposable projects and a synthetic loopback model. No real model account, quota or billing was exercised. The production Rust adapter and host handled HTTP and SSE. The Node test script supplies only a deterministic local model endpoint. It never mediates Syntra traffic to OpenCode.

The offscreen Windows application test exercised [setup](setup.png), [chat and context](chat.png), [PNG input](image.png), [permission and diff](permission.png), tray close and reopen, denial without file creation, one approved write, [deferred delivery](queue.png), a [pinned question](question.png), Stop during streaming, [Russian restore](restored-ru.png), [import](import-ru.png) and a [new independent fork](fork-ru.png). It checks the IDs across restart and counts each scripted model request once. The last two desktop runs passed in 27.82 s and 40.87 s. Earlier runs under concurrent builds exposed an overly short restart assertion, an inconclusive CLI probe and a Windows sharing violation in test cleanup. The restart assertion still requires both the correct text and an idle chat. The discovery deadline is bounded. The shared cleanup assertion was left intact. The [narrow Russian setup](narrow-ru.png) and [account view at 150%](accounts-ru.png) use synthetic catalog data.

The separate host test opened two sessions in one Git repository and another in a second repository. After stopping and restarting the server it retrieved all three original session IDs in their original directories. It checked the subscription, per-session creation events, catalog and shutdown. An independent direct API exercise with the local model interrupted one of two chats. The deterministic provider tests cover event gaps, repeated updates, uncertain writes, unrelated parents and children, approval withdrawal, a competing answer, history revalidation and non-ASCII attachment paths. The old-database test opens a copy of the v0.6.0 fixture twice and checks saved preferences, draft, queue, identity and six transcript blocks. It then simulates a partial final answer, restores a separate pre-upgrade backup, checks SQLite integrity, verifies three original turn records and opens the restored copy. This verifies the data rollback procedure. An older desktop executable was not launched.

## Resource sample

The final isolated host run reached subscribed readiness in 4.743 s and restarted in 1.915 s. All three original IDs survived. Median readings follow a ten-second warm-up with three five-second intervals. A separate [measurement and upgrade run](../opencode-lifecycle.md) used the same CLI. These are server tree readings on this machine, excluding the Syntra renderer and local model.

| Open sessions | Processes | Resident memory | CPU, one core | Range |
| --- | ---: | ---: | ---: | ---: |
| 1 | 2 | 481.3 MiB | 0.31% | 0.31–0.94% |
| 3 | 2 | 483.7 MiB | 0.00% | 0.00–0.94% |

No sustained-load, sleep/wake, real-account, Linux, WSL or packaged release test is claimed. The isolated npm upgrade and clean stop/restart do not verify a desktop update during an active turn.

## Independent review and fault checks

* Reject child, archived and reverted IDs at resume. Verify effective Ask again on the independent fork. Reject incomplete edits or shell details and unverified backend IDs. A failed account catalog refresh must leave live chats connected.
* On reconnect, reload children, pending decisions and status. Re-read a child whose run started during the gap and advance its stored run number. Restore an interrupted reply in the existing block and publish the restored context after the ready transition.
* Carry the explicit current model through compaction. Reject stale profile paths. Verify title and parent again at import, retain the parent and mark missing media. A second import must neither append a new transcript nor replace the original.
* A direct protocol run kept a question open while stopping a write in another session. A third chat streamed from another Git project and was cancelled independently. The 1.19.6 server still listed the aborted permission after the session became idle. The UI withdraws the request locally and refuses a late answer. The tests do not automatically send a second response.
* A second prompt during a held response ran only after the first response completed. The release API accepted both IDs. This is insufficient for steering. The release's review command also generated additional server messages. Syntra correlates only messages with a verified parent and never resends the command to obtain them.

## Windows regression results

Formatting, git diff whitespace checks, the locked lab binaries and workspace Clippy with warnings denied passed. The full workspace run reported 2,798 passed, 91 ignored and three Qwen failures while Qwen was being edited separately. A separate intermediate provider run also caught an ACP command fixture using the changing Qwen allowlist. On the final combined rerun of both affected libraries, all 533 provider and 1,065 UI tests passed, including those four cases. Six UI tests were ignored. This is a targeted rerun, not a second complete workspace run.

OpenCode coverage includes 34 adapter tests, 12 host tests, five UI tests, the core interrupted block test, the SQLite upgrade and rollback test, both explicitly enabled executable tests and the independent three-session protocol script. The direct script interrupts the SSE connection before creating a child and verifies the owner by reading children after reconnecting. This is separate from the host fixture that drops a response and checks that no POST is repeated. The real server does not expose a selectable per-turn abort ID.

## Reproduce

Use a fresh scratch directory outside any checkout for TEMP and TMP. Use an official isolated CLI binary and a build matching the current checkout. The UI test requires the lab binaries and Node 20 or newer. A test failure retains local scratch files for diagnosis. Inspect only synthetic data before sharing evidence.

```powershell
$env:CARGO_BUILD_JOBS = "8"
$env:SYNTRA_OPENCODE_TEST_EXE = (Resolve-Path .\opencode.exe).Path
cargo build --locked -p syntra-lab --bins
cargo test --locked -p syntra-host --lib opencode
cargo test --locked -p syntra-providers --lib opencode
cargo test --locked -p syntra-ui --lib opencode
cargo test --locked -p syntra-store --test opencode
cargo test --locked -p syntra-host --test opencode -- --ignored --nocapture
$events = cargo test --locked -p syntra --test opencode --no-run --message-format=json
$artifact = $events | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.target.name -eq 'opencode' -and $_.executable }
node scripts/verify-opencode.cjs $artifact.executable
node scripts/verify-opencode.cjs --parallel
```

The general repository checks still apply. Use a separate target directory for Linux and verify the WSL helper in the selected distribution. Follow the [upgrade procedure](../opencode-server.md) before changing the version pin.
