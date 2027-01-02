use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};

fn agy(args: &[String], stem: &str) -> io::Result<ExitCode> {
    if std::env::var("AGY_CLI_DISABLE_AUTO_UPDATE").as_deref() != Ok("true") {
        return Ok(ExitCode::FAILURE);
    }
    let mode = std::env::var("SYNTRA_AGY_FIXTURE").unwrap_or_default();
    let beside = |name: &str| std::env::current_exe().map(|path| path.with_file_name(name));
    if let Ok(mut log) = std::fs::OpenOptions::new().append(true).open(beside("launches")?) {
        writeln!(log, "{}", args.join(" "))?;
    }
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version"] if stem == "agy-old" => println!("1.0.3"),
        ["--version"] => println!("{}", std::fs::read_to_string(beside("version")?).unwrap_or_else(|_| "1.6.7".into())),
        ["acp", ..] if stem == "agy-old" => {
            eprintln!("Error: unknown command \"acp\" for \"agy\"");
            return Ok(ExitCode::FAILURE);
        }
        ["acp", "--help"] => {
            eprintln!("Usage: agy acp [flags]");
            if stem == "agy" {
                eprintln!("      --process-per-session  Enable workers");
            }
        }
        ["login", "--help"] => eprintln!("Usage: agy login [flags]\n    --status   Check authentication"),
        ["login", "--status"] => {
            if mode == "signed-out" {
                eprintln!("Error: not signed in; run 'agy login' to sign in");
                return Ok(ExitCode::FAILURE);
            }
            let changed = std::env::var_os("SYNTRA_AGY_FIXTURE_CHANGE").is_some_and(|p| std::path::Path::new(&p).is_file());
            if changed && mode == "no-email" {
                println!("Signed in.");
                return Ok(ExitCode::SUCCESS);
            }
            println!("Signed in as {}@example.invalid (Google OAuth).", if changed { "other" } else { "test" });
        }
        ["models"] if mode == "denied" => {
            eprintln!("Error: Eligibility check failed: Your current account is not eligible for Antigravity");
            return Ok(ExitCode::FAILURE);
        }
        ["models"] => println!("gemini-fixture-low\tGemini Fixture (Low)"),
        ["usage", "--help"] => eprintln!("Usage: agy usage [flags]\n    --json    Shorthand for --output-format json"),
        ["usage", "--json"] => {
            if let Some(path) = std::env::var_os("SYNTRA_AGY_FIXTURE_CHANGE") {
                std::fs::File::create_new(path)?;
            }
            let bucket = serde_json::json!({"id":"gemini-5h", "name":"Five Hour Limit", "window":"5h", "remaining_fraction":0.75, "reset_time":"2027-01-02T03:04:05Z"});
            println!("{}", serde_json::json!({"status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[bucket]}]}}}));
        }
        ["acp", ..] => println!("{}", args.join(" ")),
        _ => return Ok(ExitCode::FAILURE),
    }
    Ok(ExitCode::SUCCESS)
}

fn kimi(args: &[String]) -> io::Result<ExitCode> {
    let executable = std::env::current_exe()?;
    let mode = std::env::var("SYNTRA_KIMI_FIXTURE").unwrap_or_default();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version"] => println!("{}", std::fs::read_to_string(executable.with_file_name("kimi-version")).unwrap_or_else(|_| "2.12.0".into())),
        ["upgrade", "-y"] => {
            if let Ok(next) = std::fs::read_to_string(executable.with_file_name("kimi-next")) {
                std::fs::write(executable.with_file_name("kimi-version"), next)?;
            }
        }
        ["login"] | ["login", "--region", _] => {
            if !mode.is_empty() {
                Command::new(&executable).args(["grandchild", &mode]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            }
            println!("plain output");
            eprintln!("Open https://kimi.invalid/device?code=AB12");
            io::stdin().read_exact(&mut [0])?;
            eprintln!("Signed in");
        }
        ["provider", "list"] => {
            println!("managed:kimi-code  type=kimi  models=2  source=oauth");
            println!("local  type=openai  models=1  source=inline");
            println!("\nDefault model: kimi-code/fixture");
        }
        ["acp"] if !mode.is_empty() => {
            Command::new(&executable).args(["grandchild", &mode]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        ["acp"] => {
            for line in io::stdin().lines() {
                let request: serde_json::Value = serde_json::from_str(&line?)?;
                let mut reply = serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":{}});
                if request["method"] == "initialize" {
                    reply["result"] = serde_json::json!({"protocolVersion":1,"agentInfo":{"name":"Kimi Code CLI","version":"2.12.0"},"agentCapabilities":{"auth":{"logout":{}}}});
                } else if request["method"] == "logout" {
                    std::fs::write(executable.with_file_name("signed-out"), b"")?;
                }
                println!("{reply}");
            }
        }
        _ => return Err(io::Error::other("unknown kimi mode")),
    }
    Ok(ExitCode::SUCCESS)
}

fn winget(args: &[String]) -> io::Result<ExitCode> {
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let folder = local.join("Microsoft/WinGet/Packages/MoonshotAI.KimiCodeCLI_Microsoft.Winget.Source_8wekyb3d8bbwe");
    if let ["upgrade", "--id", "MoonshotAI.KimiCodeCLI", "--exact", "--source", "winget", "--version", version, "--disable-interactivity"] = args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        std::fs::write(folder.join("kimi-version"), version)?;
        return Ok(ExitCode::SUCCESS);
    }
    if !args.iter().map(String::as_str).eq("install --id MoonshotAI.KimiCodeCLI --exact --source winget --no-upgrade --disable-interactivity".split(' ')) {
        return Err(io::Error::other("unknown package"));
    }
    println!("Downloading https://code.kimi.invalid/kimi.exe");
    std::fs::create_dir_all(&folder)?;
    std::fs::copy(std::env::current_exe()?, folder.join("kimi.exe"))?;
    println!("Successfully installed");
    Ok(ExitCode::SUCCESS)
}

fn main() -> io::Result<ExitCode> {
    #[cfg(unix)]
    if let Some(code) = syntra_host::program::run_if_asked() {
        return Ok(code);
    }
    let executable = std::env::current_exe()?;
    if let Some(stem @ ("agy" | "agy-legacy" | "agy-old")) = executable.file_stem().and_then(|s| s.to_str()) {
        return agy(&std::env::args().skip(1).collect::<Vec<_>>(), stem);
    }
    let all = std::env::args().skip(1).collect::<Vec<_>>();
    match executable.file_stem().and_then(|s| s.to_str()) {
        Some("kimi") if all.first().is_none_or(|arg| arg != "grandchild") => return kimi(&all),
        Some("winget") => return winget(&all),
        _ => {}
    }
    let mut args = all.into_iter();
    match args.next().as_deref() {
        #[cfg(unix)]
        Some("local-after-replacement") => {
            std::io::stdin().read_exact(&mut [0])?;
            let (send, receive) = crossbeam_channel::bounded(4);
            let host = syntra_host::local::start(Box::new(move |event| {
                let _ = send.send(event);
            }))
            .map_err(io::Error::other)?;
            let wait = std::time::Duration::from_secs(5);
            if !matches!(receive.recv_timeout(wait), Ok(syntra_host::HostEvent::Ready(_))) {
                return Ok(ExitCode::FAILURE);
            }
            host.shutdown(wait);
            if !matches!(receive.recv_timeout(wait), Ok(syntra_host::HostEvent::Drained { .. })) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Some("--version") if args.next().is_none() && std::env::var_os("SYNTRA_TEST_EXTRA").is_none() => match executable.file_stem().and_then(|s| s.to_str()) {
            Some("opencode") => println!("2.7.0"),
            Some("qwen") => println!("0.36.0"),
            Some("claude") => println!("2.1.347 (Claude Code)"),
            _ => println!("codex-cli 0.177.4"),
        },
        Some("echo") => {
            io::copy(&mut io::stdin().lock(), &mut io::stdout().lock())?;
            io::stderr().write_all(&vec![b'x'; 128 << 10])?;
            eprint!("tail");
            print!("last");
            return Ok(ExitCode::from(37));
        }
        Some("flood") => {
            let mut out = io::stdout().lock();
            for _ in 0..2048 {
                out.write_all(&[b'a'; 65536])?
            }
        }
        Some("arg") => println!("{}", args.next().unwrap_or_default()),
        Some("tree") => {
            let mut child = Command::new(std::env::current_exe()?).arg("grandchild").arg(args.next().unwrap_or_default()).stdin(Stdio::null()).spawn()?;
            child.wait()?;
        }
        Some("grandchild") => {
            #[cfg(unix)]
            {
                // SAFETY: This child creates a session for itself and is not the process group leader.
                if unsafe { libc::setsid() } < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            let mut socket = std::net::TcpStream::connect(args.next().unwrap_or_default())?;
            socket.write_all(b"R")?;
            let mut b = [0u8; 1];
            while socket.read(&mut b)? != 0 {
                socket.write_all(&b)?
            }
        }
        _ => return Err(io::Error::other("unknown mode")),
    }
    Ok(ExitCode::SUCCESS)
}
