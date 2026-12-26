use melro_host::server;
use std::io;
use std::process::ExitCode;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("serve") => server::serve(io::stdin(), io::stdout())?,
        #[cfg(unix)]
        Some("reap") => server::reap()?,
        Some("probe") => serde_json::to_writer(io::stdout().lock(), &server::facts())?,
        Some("--version") => println!("melro-hostd {}", env!("CARGO_PKG_VERSION")),
        _ => return Err("usage: melro-hostd serve | probe | --version".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("melro-hostd: {e}");
            ExitCode::FAILURE
        }
    }
}
