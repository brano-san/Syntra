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

fn main() -> io::Result<ExitCode> {
    #[cfg(unix)]
    if let Some(code) = syntra_host::program::run_if_asked() {
        return Ok(code);
    }
    let executable = std::env::current_exe()?;
    if let Some(stem @ ("agy" | "agy-legacy" | "agy-old")) = executable.file_stem().and_then(|s| s.to_str()) {
        return agy(&std::env::args().skip(1).collect::<Vec<_>>(), stem);
    }
    let mut args = std::env::args().skip(1);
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
