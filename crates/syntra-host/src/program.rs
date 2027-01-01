use crate::server;
use std::io;
use std::process::{Command, ExitCode};
use crate::proto::Launch;
use syntra_core::target::Target;

pub fn interactive_login(target: &Target, expected: &str, mut launch: Launch, cancelled: impl Fn() -> bool) -> io::Result<bool> {
    let mut command;
    if target.is_local() {
        let path = crate::resolve::prepare(&mut launch).map_err(|_| io::Error::other("CLI unavailable"))?;
        if expected != crate::resolve::launcher(&launch, &path) {
            return Err(io::Error::other("CLI changed"));
        }
        if matches!(&launch.program, crate::proto::Program::Named(name) if name == "zcode") {
            crate::resolve::prepare_profile(&launch).map_err(|_| io::Error::other("Profile unavailable"))?;
        }
        #[cfg(windows)]
        {
            command = Command::new(path);
        }
        #[cfg(unix)]
        {
            command = Command::new("/usr/bin/x-terminal-emulator");
            command.arg("-e").arg(path);
        }
        command.current_dir(&launch.cwd);
        for (key, value) in launch.env {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
        command.args(launch.args);
    } else {
        #[cfg(unix)]
        return Err(io::Error::other("Unsupported target"));
        #[cfg(windows)]
        {
            let Target::Wsl(wsl) = target else { return Err(io::Error::other("Invalid target")) };
            let distro = crate::wsl::resolve(&wsl.registration).ok_or_else(|| io::Error::other("Unknown distribution"))?;
            if !expected.starts_with('/') || !launch.cwd.starts_with('/') || wsl.user.is_empty() {
                return Err(io::Error::other("Invalid target"));
            }
            let root = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot unavailable"))?;
            command = Command::new(std::path::PathBuf::from(root).join(r"System32\wsl.exe"));
            command.args(["-d", &distro, "-u", &wsl.user, "--cd", &launch.cwd, "--exec", "/usr/bin/env"]);
            for (key, _) in launch.env.iter().filter(|(_, v)| v.is_none()) {
                command.arg("-u").arg(key);
            }
            for (key, value) in launch.env {
                if let Some(v) = value {
                    command.arg(format!("{key}={v}"));
                }
            }
            command.arg(expected).args(launch.args);
        }
    }
    if cancelled() {
        return Ok(false);
    }
    #[cfg(windows)]
    let mut tree = crate::process::Tree::interactive(command)?;
    #[cfg(unix)]
    let mut child = command.spawn()?;
    loop {
        if cancelled() {
            #[cfg(windows)]
            tree.stop(true);
            #[cfg(unix)]
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Ok(false);
        }
        #[cfg(windows)]
        if let Some(status) = tree.poll()? {
            return Ok(status.code == Some(0));
        }
        #[cfg(unix)]
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        std::thread::park_timeout(std::time::Duration::from_millis(100));
    }
}

pub fn run_if_asked() -> Option<ExitCode> {
    let outcome = match std::env::args().nth(1).as_deref()? {
        "serve" => server::serve(io::stdin(), io::stdout()).map_err(|error| error.to_string()),
        #[cfg(unix)]
        "reap" => server::reap().map_err(|error| format!("cannot supervise the child process ({})", error.kind())),
        "probe" => serde_json::to_writer(io::stdout().lock(), &server::facts()).map_err(|_| "cannot write host details to stdout".to_owned()),
        _ => return None,
    };
    Some(match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("syntra host: {error}");
            ExitCode::FAILURE
        }
    })
}
