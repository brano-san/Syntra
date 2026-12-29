use super::*;
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::{version, Issue, Method, Report, Ticket, NPM_STAGE_TIMEOUT};

mod npm;
mod source;
#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
enum Installation {
    Npm(PathBuf),
    Native,
    Other,
}

impl Installation {
    fn method(&self) -> Method {
        match self {
            Self::Npm(_) => Method::Npm,
            Self::Native => Method::Native,
            Self::Other => Method::Other,
        }
    }

    fn detect(provider: ProviderKind, exe: &str, installed: &str, launch: &Launch) -> Self {
        let path = Path::new(exe);
        let home = Path::new(&launch.cwd);
        if provider == ProviderKind::Claude && version(installed).is_some() {
            let release = home.join(".local/share/claude/versions").join(installed);
            #[cfg(unix)]
            let native = release == path && native_launcher(launch, home, &release);
            #[cfg(windows)]
            let native = path == home.join(".local/bin/claude.exe") && (release.is_file() || release.with_file_name(format!("{installed}.exe")).is_file()) && path.symlink_metadata().is_ok_and(|meta| !files::linked(&meta));
            if native {
                return Self::Native;
            }
        }
        npm::prefix(provider, path, installed, launch).map_or(Self::Other, Self::Npm)
    }
}

#[cfg(unix)]
fn native_launcher(launch: &Launch, home: &Path, release: &Path) -> bool {
    let standard = home.join(".local/bin/claude");
    let selected = match &launch.program {
        Program::Named(name) if name == "claude" => variable(launch, "PATH").and_then(|path| std::env::split_paths(&path).map(|p| p.join(name)).find(|p| p.is_file())),
        Program::Path(path) | Program::Named(path) => Some(PathBuf::from(path)),
    };
    selected.as_ref() == Some(&standard) && standard.canonicalize().is_ok_and(|target| target == release)
}

fn variable(launch: &Launch, key: &str) -> Option<String> {
    launch.env.iter().rev().find(|(k, _)| k == key || cfg!(windows) && k.eq_ignore_ascii_case(key)).map_or_else(|| std::env::var(key).ok(), |(_, value)| value.clone())
}

fn prepare(mut launch: Launch, provider: ProviderKind) -> Result<(String, Launch), HostError> {
    let exe = resolve::prepare(&mut launch)?;
    let home = resolve::facts().home;
    if !Path::new(&home).is_absolute() || exe.len() > 32768 || exe.chars().any(char::is_control) {
        return Err(HostError::new(HostErrorKind::Unsupported, "invalid home folder"));
    }
    let mut env = vec![("PATH".into(), variable(&launch, "PATH"))];
    if provider == ProviderKind::Claude {
        env.push(("CLAUDE_CONFIG_DIR".into(), variable(&launch, "CLAUDE_CONFIG_DIR")));
    }
    launch.env = env;
    launch.cwd = home;
    launch.args.clear();
    Ok((exe, launch))
}

fn parse_version(provider: ProviderKind, output: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(output).ok()?.trim();
    let value = match provider {
        ProviderKind::Acp(_) => return None,
        ProviderKind::Codex => line.strip_prefix("codex-cli ").or_else(|| line.strip_prefix("codex "))?,
        ProviderKind::Claude => line.strip_suffix(" (Claude Code)")?,
    };
    let base = if let Some((base, suffix)) = value.split_once('-') {
        let (tag, number) = suffix.split_once('.')?;
        if !matches!(tag, "alpha" | "beta" | "rc") || number.is_empty() || number.len() > 10 || !number.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        base
    } else {
        value
    };
    version(base).map(|_| value.to_owned())
}

fn inspect(launch: Launch, provider: ProviderKind, stop: &AtomicBool) -> Result<(Report, Installation, Launch), HostError> {
    let (executable, launch) = prepare(launch, provider)?;
    let mut probe = launch.clone();
    probe.args.push("--version".into());
    probe.env.push(("DISABLE_UPDATES".into(), Some("1".into())));
    let installed = process::isolated(&executable, &probe, 1024, Duration::from_secs(8), stop).ok().and_then(|output| parse_version(provider, &output));
    check(stop)?;
    let installation = installed.as_deref().map_or(Installation::Other, |value| Installation::detect(provider, &executable, value, &launch));
    let method = installation.method();
    let mut report = Report { executable, installed, latest: None, method, channel: None, issue: None, ticket: None };
    match report.installed.as_deref() {
        None => report.issue = Some(Issue::Version),
        Some(value) if version(value).is_none() => report.issue = Some(Issue::Channel),
        Some(_) if method == Method::Other => report.issue = Some(Issue::Manual),
        Some(value) => match source::channel(provider, &launch, value) {
            Some(channel) => report.channel = Some(channel.into()),
            None => report.issue = Some(Issue::Channel),
        },
    }
    Ok((report, installation, launch))
}

fn verify(mut report: Report, same: bool, ticket: &Ticket, succeeded: bool) -> Report {
    report.latest = Some(ticket.latest.clone());
    if !succeeded {
        report.issue = Some(Issue::Update);
    } else if !same || report.channel.as_deref() != Some(ticket.channel.as_str()) || report.installed.as_deref() != Some(ticket.latest.as_str()) {
        report.issue = Some(Issue::Verification);
    }
    report
}

fn install_command(exe: &str, command: &Launch, installation: &Installation, stop: &AtomicBool, timeout: Duration) -> Result<(), Issue> {
    process::isolated(exe, command, MAX_CHUNK, timeout, stop).map(|_| ()).map_err(|error| {
        if let Installation::Npm(prefix) = installation {
            if error == HostError::from(io::Error::from(io::ErrorKind::TimedOut)) {
                return Issue::NpmTimeout { prefix: prefix.to_string_lossy().into_owned() };
            }
        }
        Issue::Update
    })
}

pub(super) fn run(launch: Launch, provider: ProviderKind, install: Option<&Ticket>, stop: &AtomicBool) -> Result<Report, HostError> {
    if provider.is_acp() {
        return Err(HostError::new(HostErrorKind::Unsupported, "unsupported installation"));
    }
    let (mut report, installation, prepared) = inspect(launch.clone(), provider, stop)?;
    let (Some(installed), Some(channel)) = (&report.installed, &report.channel) else {
        if install.is_some() && report.issue == Some(Issue::Manual) {
            report.issue = Some(Issue::Changed);
        }
        return Ok(report);
    };
    let Some(latest) = source::latest(provider, report.method, channel, stop) else {
        report.issue = Some(Issue::Network);
        return Ok(report);
    };
    check(stop)?;
    report.latest = Some(latest.clone());
    let ticket = Ticket { executable: report.executable.clone(), provider, method: report.method, installed: installed.clone(), latest, channel: channel.clone() };
    if install.is_some_and(|expected| expected != &ticket || !report.available()) {
        report.issue = Some(Issue::Changed);
        return Ok(report);
    }
    if !report.available() {
        return Ok(report);
    }
    let update = match &installation {
        Installation::Npm(prefix) => npm::command(prefix, &ticket, &prepared),
        Installation::Native => {
            let mut command = prepared;
            command.args.push("update".into());
            Some((ticket.executable.clone(), command, None))
        }
        Installation::Other => None,
    };
    let Some((exe, command, cache)) = update else {
        report.issue = Some(Issue::Manual);
        return Ok(report);
    };
    if install.is_none() {
        report.ticket = Some(ticket);
        return Ok(report);
    }
    if let Some(cache) = cache {
        if process::isolated(&exe, &cache, MAX_CHUNK, NPM_STAGE_TIMEOUT, stop).is_err() {
            check(stop)?;
            report.issue = Some(Issue::NpmDownload);
            return Ok(report);
        }
    }
    let (mut current, target, _) = inspect(launch.clone(), provider, stop)?;
    if target != installation || current.executable != ticket.executable || current.installed.as_deref() != Some(&ticket.installed) || current.channel.as_deref() != Some(&ticket.channel) {
        current.issue = Some(Issue::Changed);
        return Ok(current);
    }
    let timeout = if ticket.method == Method::Npm { NPM_STAGE_TIMEOUT } else { Duration::from_secs(120) };
    let result = install_command(&exe, &command, &installation, stop, timeout);
    check(stop)?;
    if let Err(issue @ Issue::NpmTimeout { .. }) = result {
        report.installed = None;
        report.issue = Some(issue);
        return Ok(report);
    }
    let succeeded = result.is_ok();
    match inspect(launch, provider, stop) {
        Ok((after, target, _)) => Ok(verify(after, target == installation, &ticket, succeeded)),
        Err(error) if error.kind == HostErrorKind::Cancelled => Err(error),
        Err(_) => {
            report.installed = None;
            Ok(verify(report, false, &ticket, succeeded))
        }
    }
}
