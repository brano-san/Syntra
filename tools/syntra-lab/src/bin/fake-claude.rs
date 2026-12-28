fn main() -> std::io::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("2.1.347 (Claude Code)");
        return Ok(());
    }
    syntra_lab::fake::executable(syntra_lab::fake::Provider::Claude)
}
