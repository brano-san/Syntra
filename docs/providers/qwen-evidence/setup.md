# Qwen Code setup checks

The Windows gallery renders Syntra's native provider settings offscreen. Each image uses a synthetic ready state, an illustrative CLI path and a model catalog without effort options. The gallery checks that the provider is visible in the accessibility tree. The interaction test navigates the daemon menu using the keyboard and checks the resulting settings and recheck requests.

| UI language | Display scale | Logical width | Image |
|---|---|---|---|
| English | 100% | 1140 | [Settings](qwen-en-100.png) |
| Russian | 125% | 900 | [Settings](qwen-ru-125.png) |
| Russian | 150% | 410 | [Settings](qwen-ru-150.png) |

Run from the repository root in PowerShell with a writable temporary directory.

```powershell
$env:CARGO_BUILD_JOBS = "8"
$env:SYNTRA_SHOTS = Join-Path $env:TEMP "qwen-settings"
cargo test -p syntra-ui --lib app::tests::qwen:: -- --include-ignored
cargo test -p syntra-host --lib qwen
```

The optional Windows installer test requires Node.js 22 or later with bundled npm below 12 and access to the npm registry. It runs the real host in a disposable profile with isolated discovery, checks the reviewed npm command, rejects a modified preview, downloads the official package with lifecycle scripts disabled and verifies the installed CLI twice. It removes its temporary profile on success. The test makes no model request and never performs a provider login.

```powershell
$env:SYNTRA_TEST_NODE = (Get-Command node.exe).Source
cargo test -p syntra-host --test qwen_install -- --ignored
```

The minimum supported CLI is 0.36.0. Auto and Managed use authenticated local `qwen serve`. Running Syntra daemon only requires an existing service for the same installation, environment and workspace. External services remain unsupported. The advanced section lists the CLI's read-only home-folder inventory when available. Daemon authentication is separate from access to the model provider. The CLI handles sign-in through an advertised Qwen browser flow or interactive `/auth`. Local HTTP fixtures exercise ownership, browser URL validation, completion, cancellation and an already-pending flow. The screenshots and installer test do not verify a paid account, real model availability, billing or fresh interactive sign-in.
