use super::*;
use syntra_core::maintenance::{Installer, Inventory, InstallError, InstallProgress};

fn missing() -> HostError {
    HostError::new(HostErrorKind::NotFound, "installer unavailable")
}

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "unsupported installation")
}

fn command(launch: &Launch, provider: ProviderKind, installer: Installer, stop: &AtomicBool) -> Result<(String, Launch), HostError> {
    if matches!(provider, ProviderKind::Antigravity | ProviderKind::Kimi) && installer == Installer::Official && source::agy_platform().is_none() {
        return Err(unavailable());
    }
    let text = installer.command(provider, cfg!(windows)).ok_or_else(unavailable)?;
    let mut command = launch.clone();
    if installer == Installer::Npm {
        return npm::initial(provider, launch, stop).ok_or_else(missing);
    }
    #[cfg(windows)]
    {
        if installer == Installer::WinGet {
            let path = resolve::winget_installer().ok_or_else(missing)?;
            command.program = Program::Path(path.to_str().ok_or_else(missing)?.into());
            command.args = text.split_whitespace().skip(1).map(str::to_owned).collect();
        } else {
            if matches!(provider, ProviderKind::Antigravity | ProviderKind::Kimi) {
                for key in ["PROCESSOR_ARCHITECTURE", "PROCESSOR_ARCHITEW6432"] {
                    if let Ok(value) = std::env::var(key) {
                        command.env.push((key.into(), Some(value)));
                    }
                }
            }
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
    match resolve::prepare_default(launch, true) {
        Ok(_) => Err(HostError::new(HostErrorKind::AlreadyExists, "provider already installed")),
        Err(e) if matches!(e.kind, HostErrorKind::NotFound | HostErrorKind::ForeignExecutable) || e.message == resolve::KIMI_LEGACY => Ok(()),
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

fn preview(exe: &str, launch: &Launch) -> String {
    let quote = |text: &str| {
        if cfg!(windows) {
            format!("'{}'", text.replace('\'', "''"))
        } else {
            format!("'{}'", text.replace('\'', "'\\''"))
        }
    };
    let args = std::iter::once(exe).chain(launch.args.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ");
    if cfg!(windows) {
        format!("& {args}")
    } else {
        args
    }
}

pub(in crate::requests) fn inventory(provider: ProviderKind, stop: &AtomicBool) -> Result<Inventory, HostError> {
    check(stop)?;
    let home = resolve::facts();
    let name = provider.program();
    let resolve::Installation { launch, inventory: mut result, .. } = resolve::Installation::new(name, None, true)?;
    if home.uid == Some(0) || !provider.managed_cli() {
        return Ok(result);
    }
    for installer in Installer::ALL {
        check(stop)?;
        if let Ok((exe, command)) = command(&launch, provider, installer, stop) {
            let text = preview(&exe, &command);
            if text.len() <= 8192 && !text.chars().any(char::is_control) {
                result.commands.push((installer, text));
            }
        }
    }
    Ok(result)
}

pub(in crate::requests) fn install(provider: ProviderKind, installer: Installer, expected: Option<&str>, stop: &AtomicBool, progress: &mut dyn FnMut(InstallProgress)) -> Result<Reply, HostError> {
    check(stop)?;
    let home = resolve::facts();
    if !Path::new(&home.home).is_absolute() || !Path::new(&home.home).is_dir() || home.uid == Some(0) {
        return Err(HostError::new(HostErrorKind::PermissionDenied, "per-user installation only"));
    }
    let name = match provider {
        ProviderKind::Codex => "codex",
        ProviderKind::Claude => "claude",
        ProviderKind::Antigravity if expected.is_some() => "agy",
        ProviderKind::Kimi if expected.is_some() => "kimi",
        ProviderKind::Qwen if expected.is_some() && installer == Installer::Npm => "qwen",
        ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => return Err(unavailable()),
    };
    let launch = Launch { program: Program::Named(name.into()), args: vec![], env: vec![], cwd: home.home };
    absent(&mut launch.clone())?;
    let tools = resolve::Installation::new(name, None, false)?.launch;
    let (exe, operation) = command(&tools, provider, installer, stop)?;
    check(stop)?;
    absent(&mut launch.clone())?;
    if expected.is_some_and(|text| text != preview(&exe, &operation)) {
        return Ok(Reply::InstallFailed(InstallError::Changed));
    }
    let timeout = if installer == Installer::Npm { NPM_STAGE_TIMEOUT } else { installer.limit(provider) };
    if let Err(failure) = process::installer(&exe, &operation, timeout, stop, progress) {
        check(stop)?;
        return Ok(Reply::InstallFailed(failure));
    }
    check(stop)?;
    let (report, _, _) = inspect(launch, provider, true, PROBE_TIMEOUT, stop).map_err(|e| if e.kind == HostErrorKind::Cancelled { e } else { HostError::new(HostErrorKind::Io, "CLI not found after install") })?;
    Ok(Reply::Maintenance(Box::new(verified(report)?)))
}

#[cfg(test)]
mod tests;
