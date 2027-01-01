# Qwen Code HTTP history import

The [Windows Stage test](../../../crates/syntra/tests/qwen_import.rs) used the official Qwen Code 0.36.0 CLI, an isolated profile and a synthetic loopback model. Two runs passed in 14.26 s and 13.44 s.

![Syntra Settings shows one imported conversation, one existing conversation and no failures](qwen-http-imported.png)

## What the test verifies

1. Syntra creates 51 turns in one conversation, closes and starts with an empty Syntra database against the same disposable CLI profile and project.
2. A new conversation keeps the managed daemon active. Settings → Import lists both sessions. The test expands the older session, verifies that its source is read-only daemon history and selects both rows.
3. Syntra matches the project folder automatically, imports the older conversation and skips the live one. Selecting the older conversation again adds no copy.
4. The live chat accepts another prompt with its prior context intact. The [launcher](../../../scripts/qwen-stage.py) checks exactly 53 model calls, with context lengths increasing by two from 2 through 102 for the first conversation, followed by 2 and 4 for the second. Browsing and importing add no model calls.
5. After shutdown the original CLI transcript is byte-for-byte unchanged. The SQLite copy has the HTTP import stamp, source session ID, original title and project. The test checks all 102 messages against the CLI records for ordering, role, text, source UUID and millisecond timestamp. One additional notice identifies the local copy. The imported chat has no live external ID or resume cursor.

## Protocol details

The first workspace-qualified turn-index request uses `GET /workspaces/{workspace}/session/{session}/turn-index?limit=50`. Qwen Code 0.36.0 rejects `start=0` without a snapshot with HTTP 400. The first page contains the newest turns. When it starts above zero, Syntra uses its snapshot to request the oldest page with `start=0` and advances through that snapshot in ordinal order.

The corresponding transcript route uses `limit=32` and follows each opaque `nextCursor` while `hasMore` is true. Both resources require multiple pages in this test. Only existing authenticated, trusted workspaces of the selected target qualify. The separate [offline import test](../../../crates/syntra/tests/acp_history.rs) covers local JSONL without a running CLI.

## Reproduction

Use a private official npm installation and Node.js on PATH. Set `$privateQwenCmd` to its absolute `qwen.cmd` path and `$shots` to a test output directory.

```powershell
$env:CARGO_BUILD_JOBS = "8"
cargo build --locked -p syntra-lab --bins
cargo test --locked -p syntra --test qwen_import --no-run
```

Set `$testBinary` to the exact executable printed for `qwen_import`, then run the test from the repository root.

```powershell
py -B scripts/qwen-stage.py --history --test-binary $testBinary --cli $privateQwenCmd --shots $shots
```

This scenario exercises text history on Windows. The [fixture tests](../../../crates/syntra/src/runtime/import/tests.rs) separately cover tool records, embedded images, parent IDs, oversized pages, mixed identities and incomplete replay.
