# Syntra contributor guide

Syntra is a native Rust desktop application for multiple live Claude Code, Codex and experimental ACP chats in one window. Start with the [project overview](docs/PROJECT.md), then read the [architecture](docs/architecture/architecture.md) and [verification status](docs/STATUS.md).

Before publishing a release, read the [release guide](docs/RELEASE.md) for the notes template and package checks.

## Verification

```powershell
$env:CARGO_BUILD_JOBS = "8"
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --locked -p syntra-lab --bins
cargo test --workspace
```

Limit builds to eight parallel jobs. For fast iterations use `cargo test -p <crate>`. Verify Linux code in WSL with its own `CARGO_TARGET_DIR`.

## Code

- Keep code free of comments except for a single `// SAFETY:` line directly above unsafe operations. Use descriptive names and structure.
- Outside tests, avoid `unwrap`, `expect`, `panic` and `todo`. Use typed errors.
- Put tests in `crates/<crate>/tests` or `src/<module>/tests.rs`.
- Use English for identifiers, protocol strings and primary contributor documentation. Use Russian for owner reports. Supply all supported translations for user-visible strings.
- Justify any new dependency, check license compatibility and record the decision in [docs/DECISIONS.md](docs/DECISIONS.md).

## Invariants

- Only `syntra_core::session::SessionState` on the runtime thread changes session state. The UI and storage apply `Change` records.
- The UI thread never reads files, waits for processes or accesses SQLite.
- Every command sent to a live provider carries a `ConnectionId`. Interrupts also identify the turn. Reject stale commands without retargeting them.
- Never repeat a command or message automatically.
- The target (Local or a specific WSL environment) stays fixed after the first message. Never substitute a Windows binary for a WSL executable.
- Keep unselected panes and tabs at full brightness.
- Never read credentials, copy them between systems or include them in logs, databases, snapshots or fixtures. The only exception is the ZCode account sign-in made inside Syntra: the local host keeps it in its own folder and passes its tokens only to ZCode and the Z.ai service that issues them. See [docs/DECISIONS.md](docs/DECISIONS.md).
- Bound queues, caches and in-memory history according to the architecture budgets.
