# Antigravity verification · 2027-01-01

## Native renderer

[Before](before.png) shows the archived baseline at `c11cbe58`. The updated [provider list](agy-providers.png) and [setup](agy-setup.png) use an isolated test profile with Google Antigravity enabled. The different preferred provider in these two snapshots comes from the test profiles. The migration test separately verifies that the user's preference survives.

[Approval](agy-approve.png) · [Queue and running tool](agy-queue.png) · [Steering followed by queued delivery](agy-steered.png) · [Restored conversation in Russian at 125%](agy-restored-ru.png) · [Narrow pane at 150%](agy-narrow-ru.png)

The [19-second recording](offline.mp4) samples 116 native offscreen frames during the test at six source frames per playback second. Timing is compressed. This is the actual Syntra UI and adapter using a controlled ACP subprocess. It includes a simulated edit, the Working panel, pending prompts, cancellation and exact-ID recovery. No authorized Google prompt, live billing, real filesystem edit by a model or live subagent is represented. [The ADR](../antigravity-server.md) separates the official CLI checks from these fixtures.

## Build and verification record

Windows x64 and Ubuntu 22.04 under WSL2 used different Cargo target directories. Builds were limited to eight jobs. The working tree also contained parallel ZCode changes. The test runs spanned edits, so a full run and its subsequent targeted runs may use different build artifacts.

| Check | Result |
|---|---|
| `cargo fmt --all --check`, `git diff --check` | Passed |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | Passed on Windows |
| `cargo build --locked -p syntra-lab --bins`, `cargo build --locked -p syntra` | Passed on Windows. Linux lab binaries and application test targets built in WSL |
| `cargo test --locked --workspace --no-fail-fast` on Windows | The combined run failed in redesign_perf, usage_continuation and the host suite. All three targets subsequently passed. No claim of one clean workspace run |
| Windows reruns | `cargo test --locked -p syntra --test redesign_perf -- --test-threads=1` passed 5 active tests, `--test usage_continuation` passed, `cargo test --locked -p syntra-host --test host -- --test-threads=3` passed 58 active tests. The host test now verifies both rejection of a stale executable and a fresh resolution for the legacy CLI |
| Windows unit and integration checks | Workspace library tests passed with four test threads. The 13 dedicated adapter tests, two lab subprocess tests, migration test, four Antigravity runtime tests, and six desktop targets (antigravity, transfer_draft, agent_catalog, native_commands, providers, settings_import) passed in focused runs |
| `cargo test --locked --workspace --no-fail-fast` in WSL | The combined run failed in syntra and syntra-ui library tests and the host suite. The queue fixture was updated for asynchronous identity confirmation, the opt-in test for the new quota provider, and the host test for path matching |
| WSL reruns | `cargo test --locked -p syntra --lib -- --test-threads=3` passed 488 active tests. Syntra UI passed 1,019 and providers passed 469 with four test threads. Host integration passed 55. The window and three-process scenarios passed. Intermediate reruns also encountered timing, local channel and phone test failures which passed on subsequent runs |
| Official CLI | With fresh temporary HOME and cleared environment, the opt-in Linux host test `antigravity_real_cli_signed_out_probe` passed again. It verified sign-in required, no data, worker support and denied history listing. No prompt or login was sent |
| Platform gaps | No macOS validation, physical monitor DPI test, real CLI installation/update or authorized Google work. See the [matrix](../antigravity.md) for per-feature coverage and the gate |

Tests marked ignored by the repository were not assumed to pass. The signed-out probe was run explicitly. No installer was published or installed over Syntra.
