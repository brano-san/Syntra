fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "install") {
        return install_fixture();
    }
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("2.1.347 (Claude Code)");
        return Ok(());
    }
    syntra_lab::fake::executable(syntra_lab::fake::Provider::Claude)
}

#[cfg(windows)]
fn install_fixture() -> std::io::Result<()> {
    use std::{env, fs, io};
    let root = env::current_dir()?;
    let executable = env::current_exe()?;
    let command = ["install", "--id", "Anthropic.ClaudeCode", "--exact", "--source", "winget", "--no-upgrade", "--disable-interactivity"];
    if !env::args().skip(1).eq(command) || !root.file_name().is_some_and(|name| name.to_string_lossy().starts_with("syntra-stage-")) || executable.canonicalize()? != root.join("Microsoft/WindowsApps/winget.exe").canonicalize()? {
        return Err(io::Error::other("expected an isolated installation test"));
    }
    eprintln!("Downloading package fixture-private-value");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while root.join("wait-for-download-status").try_exists()? {
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::other("installation fixture status not observed"));
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let links = root.join("Microsoft/WinGet/Links");
    fs::create_dir_all(&links)?;
    let mut output = fs::File::create_new(links.join("claude.exe"))?;
    io::copy(&mut fs::File::open(executable)?, &mut output)?;
    println!("Successfully installed");
    Ok(())
}
