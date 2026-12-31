use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};

fn main() -> io::Result<ExitCode> {
    #[cfg(unix)]
    if let Some(code) = syntra_host::program::run_if_asked() {
        return Ok(code);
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
        Some("--version") if args.next().is_none() && std::env::var_os("SYNTRA_TEST_EXTRA").is_none() => {
            let claude = std::env::current_exe()?.file_stem().is_some_and(|name| name == "claude");
            println!("{}", if claude { "2.1.347 (Claude Code)" } else { "codex-cli 0.177.4" });
        }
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
