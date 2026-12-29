use super::*;
use syntra_core::maintenance::Installer;

fn missing() -> HostError {
    HostError::new(HostErrorKind::NotFound, "installer unavailable")
}

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "unsupported installation")
}

fn command(launch: &Launch, provider: ProviderKind, installer: Installer) -> Result<(String, Launch), HostError> {
    let text = installer.command(provider, cfg!(windows)).ok_or_else(unavailable)?;
    let mut command = launch.clone();
    if installer == Installer::Npm {
        return npm::initial(provider, launch).ok_or_else(missing);
    }
    #[cfg(windows)]
    {
        if installer == Installer::WinGet {
            let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(missing)?).join("Microsoft/WindowsApps/winget.exe");
            command.program = Program::Path(path.to_str().ok_or_else(missing)?.into());
            command.args = text.split_whitespace().skip(1).map(str::to_owned).collect();
        } else {
            let path = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(missing)?).join("System32/WindowsPowerShell/v1.0/powershell.exe");
            command.program = Program::Path(path.to_str().ok_or_else(missing)?.into());
            command.args = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", text].map(str::to_owned).into();
        }
    }
    #[cfg(unix)]
    {
        command.program = Program::Path("/bin/bash".into());
        command.env = vec![("PATH".into(), Some("/usr/bin:/bin".into()))];
        let mut curl = command.clone();
        curl.program = Program::Named("curl".into());
        resolve::prepare(&mut curl).map_err(|_| missing())?;
        command.args = ["-o", "pipefail", "-c", text].map(str::to_owned).into();
    }
    let exe = resolve::prepare(&mut command)?;
    Ok((exe, command))
}

fn absent(launch: &mut Launch) -> Result<(), HostError> {
    match resolve::prepare(launch) {
        Ok(_) => Err(HostError::new(HostErrorKind::AlreadyExists, "provider already installed")),
        Err(e) if matches!(e.kind, HostErrorKind::NotFound | HostErrorKind::ForeignExecutable) => Ok(()),
        Err(e) => Err(e),
    }
}

fn verified(mut report: Report) -> Result<Report, HostError> {
    if report.installed.is_none() {
        return Err(HostError::new(HostErrorKind::Io, "CLI version unavailable"));
    }
    report.issue = None;
    Ok(report)
}

pub(in crate::requests) fn install(provider: ProviderKind, installer: Installer, stop: &AtomicBool) -> Result<Report, HostError> {
    check(stop)?;
    let home = resolve::facts();
    if !Path::new(&home.home).is_absolute() || !Path::new(&home.home).is_dir() || home.uid == Some(0) {
        return Err(HostError::new(HostErrorKind::PermissionDenied, "per-user installation only"));
    }
    let name = match provider {
        ProviderKind::Codex => "codex",
        ProviderKind::Claude => "claude",
        ProviderKind::Acp(_) => return Err(unavailable()),
    };
    let launch = Launch { program: Program::Named(name.into()), args: vec![], env: vec![], cwd: home.home };
    let mut resolved = launch.clone();
    absent(&mut resolved)?;
    let (exe, operation) = command(&resolved, provider, installer)?;
    check(stop)?;
    absent(&mut launch.clone())?;
    process::isolated(&exe, &operation, MAX_CHUNK, Duration::from_secs(180), stop).map_err(|e| if e.kind == HostErrorKind::TooLarge { HostError::new(HostErrorKind::Io, "installer output exceeded limit") } else { e })?;
    check(stop)?;
    let (report, _, _) = inspect(launch, provider, stop).map_err(|e| if e.kind == HostErrorKind::Cancelled { e } else { HostError::new(HostErrorKind::Io, "CLI not found after install") })?;
    verified(report)
}

#[cfg(test)]
mod tests;
