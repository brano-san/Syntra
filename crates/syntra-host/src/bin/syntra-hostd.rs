use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("syntra-hostd {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    syntra_host::program::run_if_asked().unwrap_or_else(|| {
        eprintln!("usage: syntra-hostd serve | probe | --version");
        ExitCode::FAILURE
    })
}
