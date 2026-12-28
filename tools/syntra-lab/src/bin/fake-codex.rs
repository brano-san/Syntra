fn main() -> std::io::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("codex-cli 0.177.4");
        return Ok(());
    }
    syntra_lab::fake::executable(syntra_lab::fake::Provider::Codex)
}
