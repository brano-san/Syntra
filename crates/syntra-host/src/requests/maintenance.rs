use super::*;
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::{version, Issue, Method, Report, Ticket, NPM_STAGE_TIMEOUT};

mod install;
pub(super) use install::{install, inventory};
mod npm;
mod source;
#[cfg(test)]
mod tests;

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const STAGED_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
enum Installation {
    Npm(PathBuf),
    Native,
    WinGet,
    Other,
}

impl Installation {
    fn method(&self) -> Method {
        match self {
            Self::Npm(_) => Method::Npm,
            Self::Native | Self::WinGet => Method::Native,
            Self::Other => Method::Other,
        }
    }

    fn detect(provider: ProviderKind, exe: &str, installed: &str, launch: &Launch) -> Self {
        if provider.is_opencode() {
            return Self::Other;
        }
        let path = Path::new(exe);
        let home = Path::new(&launch.cwd);
        if provider == ProviderKind::Antigravity {
            #[cfg(windows)]
            let standard = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).map(|p| p.join("agy/bin/agy.exe"));
            #[cfg(unix)]
            let standard = Some(home.join(".local/bin/agy"));
            return if standard.as_deref() == Some(path) && path.symlink_metadata().is_ok_and(|meta| meta.is_file() && !files::linked(&meta)) { Self::Native } else { Self::Other };
        }
        if provider == ProviderKind::Kimi {
            #[cfg(windows)]
            if resolve::winget_owns("kimi", path) {
                return Self::WinGet;
            }
            if kimi_native(home, path) {
                return Self::Native;
            }
        }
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

fn kimi_native(home: &Path, path: &Path) -> bool {
    let bin = home.join(".kimi-code/bin");
    path == bin.join(if cfg!(windows) { "kimi.exe" } else { "kimi" }) && [bin.as_path(), path].iter().all(|item| item.symlink_metadata().is_ok_and(|meta| !files::linked(&meta)))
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

fn prepare(mut launch: Launch, provider: ProviderKind, refresh: bool) -> Result<(String, Launch), HostError> {
    launch.args.clear();
    let original = launch.clone();
    let exe = match resolve::prepare_default(&mut launch, refresh) {
        Err(error) if provider == ProviderKind::Antigravity && error.message.starts_with(crate::error::AGY_WITHOUT_ACP) => {
            launch = Launch { args: vec!["--version".into()], ..original };
            let exe = resolve::prepare_default(&mut launch, refresh)?;
            launch.args.clear();
            exe
        }
        result => result?,
    };
    let home = resolve::facts().home;
    if !Path::new(&home).is_absolute() || exe.len() > 32768 || exe.chars().any(char::is_control) {
        return Err(HostError::new(HostErrorKind::Unsupported, "invalid home folder"));
    }
    let mut env = vec![("PATH".into(), variable(&launch, "PATH"))];
    if provider == ProviderKind::ZCode {
        env.push(("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE".into(), variable(&launch, "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE")));
    }
    if provider == ProviderKind::Kimi {
        env.push(("KIMI_CODE_HOME".into(), variable(&launch, "KIMI_CODE_HOME")));
    }
    if provider == ProviderKind::Claude {
        env.push(("CLAUDE_CONFIG_DIR".into(), variable(&launch, "CLAUDE_CONFIG_DIR")));
    }
    launch.env = env;
    launch.cwd = home;
    Ok((exe, launch))
}

pub(crate) fn parse_version(provider: ProviderKind, output: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(output).ok()?.trim();
    if provider == ProviderKind::Kimi {
        let base = line.split_once("-canary.").map_or(line, |(base, tag)| if tag.len() <= 64 && tag.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.')) { base } else { "" });
        return version(base).map(|_| line.to_owned());
    }
    let value = match provider {
        ProviderKind::Antigravity | ProviderKind::Qwen => line,
        ProviderKind::Acp(agent) => {
            let (prefix, number) = line.rsplit_once(' ').unwrap_or(("", line));
            let prefix = prefix.strip_suffix(", version").or_else(|| prefix.strip_suffix(" version")).unwrap_or(prefix);
            let prefix = prefix.strip_suffix(".exe").unwrap_or(prefix);
            if !prefix.is_empty() && !prefix.eq_ignore_ascii_case(agent.program()) && !prefix.eq_ignore_ascii_case(agent.label()) {
                return None;
            }
            number.strip_prefix('v').unwrap_or(number)
        }
        ProviderKind::ZCode => line,
        ProviderKind::Codex => line.strip_prefix("codex-cli ").or_else(|| line.strip_prefix("codex "))?,
        ProviderKind::Claude => line.strip_suffix(" (Claude Code)")?,
    };
    let base = if let Some((base, suffix)) = value.split_once('-') {
        let (tag, number) = suffix.split_once('.')?;
        if !matches!(tag, "alpha" | "beta" | "rc") || number.split('.').count() > 2 || number.split('.').any(|n| n.is_empty() || n.len() > 10 || !n.bytes().all(|c| c.is_ascii_digit())) {
            return None;
        }
        base
    } else {
        value
    };
    version(base).map(|_| value.to_owned())
}

fn probe_version(launch: Launch, provider: ProviderKind, refresh: bool, timeout: Duration, stop: &AtomicBool) -> Result<(String, Option<String>, Launch), HostError> {
    let (executable, launch) = prepare(launch, provider, refresh)?;
    let mut probe = launch.clone();
    probe.args.push("--version".into());
    if provider == ProviderKind::Antigravity {
        probe.env.push(("AGY_CLI_DISABLE_AUTO_UPDATE".into(), Some("true".into())));
    }
    if provider == ProviderKind::Kimi {
        probe.env.push((resolve::KIMI_MANUAL_UPDATES.into(), Some("1".into())));
    }
    probe.env.push(("DISABLE_UPDATES".into(), Some("1".into())));
    let installed = process::isolated(&executable, &probe, 1024, timeout, stop).ok().and_then(|output| parse_version(provider, &output));
    check(stop)?;
    Ok((executable, installed, launch))
}

pub(super) fn local_version(launch: Launch, provider: ProviderKind, stop: &AtomicBool) -> Result<Reply, HostError> {
    let program = provider.program();
    if !matches!(&launch.program, Program::Named(name) if name == program) {
        return Err(HostError::new(HostErrorKind::Unsupported, "unsupported installation"));
    }
    let (executable, installed, launch) = probe_version(launch, provider, false, PROBE_TIMEOUT, stop)?;
    let executable = resolve::launcher(&launch, &executable).to_owned();
    let issue = installed.is_none().then_some(Issue::Version);
    Ok(Reply::Maintenance(Box::new(Report { executable, installed, latest: None, method: Method::Other, channel: None, issue, ticket: None })))
}

fn inspect(launch: Launch, provider: ProviderKind, refresh: bool, timeout: Duration, stop: &AtomicBool) -> Result<(Report, Installation, Launch), HostError> {
    let (executable, installed, launch) = probe_version(launch, provider, refresh, timeout, stop)?;
    let executable = resolve::launcher(&launch, &executable).to_owned();
    let installation = installed.as_deref().map_or(Installation::Other, |value| Installation::detect(provider, &executable, value, &launch));
    let method = installation.method();
    let mut report = Report { executable, installed, latest: None, method, channel: None, issue: None, ticket: None };
    match report.installed.as_deref() {
        None => report.issue = Some(Issue::Version),
        Some(value) => match source::channel(provider, &launch, value) {
            Some(channel) => report.channel = Some(channel.into()),
            None => report.issue = Some(Issue::Channel),
        },
    }
    Ok((report, installation, launch))
}

fn native_update(provider: ProviderKind) -> &'static [&'static str] {
    if provider == ProviderKind::Kimi {
        &["upgrade", "-y"]
    } else {
        &["update"]
    }
}

#[cfg(windows)]
fn winget_update(mut launch: Launch, latest: &str) -> Option<(String, Launch, Option<Launch>)> {
    let exe = resolve::winget_installer()?.into_os_string().into_string().ok()?;
    launch.program = Program::Path(exe.clone());
    launch.args = ["upgrade", "--id", "MoonshotAI.KimiCodeCLI", "--exact", "--source", "winget", "--version", latest, "--disable-interactivity"].map(str::to_owned).into();
    Some((exe, launch, None))
}

#[cfg(unix)]
fn winget_update(_: Launch, _: &str) -> Option<(String, Launch, Option<Launch>)> {
    None
}

fn verify(mut report: Report, original: &Installation, current: &Installation, ticket: &Ticket, succeeded: bool) -> Report {
    report.latest = Some(ticket.latest.clone());
    if report.installed.is_none() {
        if let Installation::Npm(prefix) = original {
            report.issue = Some(Issue::NpmInterrupted { prefix: prefix.to_string_lossy().into_owned() });
            return report;
        }
    }
    if !succeeded {
        report.issue = Some(Issue::Update);
    } else if original != current || report.channel.as_deref() != Some(ticket.channel.as_str()) || report.installed.as_deref() != Some(ticket.latest.as_str()) {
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

fn download_command(exe: &str, cache: &Launch, prefix: &Path, mut report: Report, stop: &AtomicBool) -> Result<Reply, HostError> {
    let result = process::isolated(exe, cache, MAX_CHUNK, NPM_STAGE_TIMEOUT, stop);
    check(stop)?;
    if result.is_err() {
        report.issue = Some(Issue::NpmDownload);
        return Ok(Reply::Maintenance(Box::new(report)));
    }
    Ok(Reply::NpmDownloaded { prefix: prefix.to_string_lossy().into_owned() })
}

pub(super) fn run(launch: Launch, provider: ProviderKind, install: Option<&Ticket>, download: bool, stop: &AtomicBool) -> Result<Reply, HostError> {
    if provider == ProviderKind::Antigravity && (!launch.antigravity() || download) {
        return Err(HostError::new(HostErrorKind::Unsupported, "unsupported installation"));
    }
    if let ProviderKind::Acp(agent) = provider {
        if !provider.managed_cli() && (install.is_some() || download) || !matches!(&launch.program, Program::Named(name) if name == agent.program()) {
            return Err(HostError::new(HostErrorKind::Unsupported, "unsupported installation"));
        }
    }
    if download && install.is_none_or(|t| t.method != Method::Npm) {
        return Err(HostError::new(HostErrorKind::Unsupported, "unsupported installation"));
    }
    let reply = |report| Ok(Reply::Maintenance(Box::new(report)));
    let (mut report, installation, prepared) = inspect(launch.clone(), provider, install.is_none(), PROBE_TIMEOUT, stop)?;
    if install.is_some() && installation == Installation::Other {
        report.issue = Some(Issue::Changed);
        return reply(report);
    }
    let (Some(installed), Some(channel)) = (&report.installed, &report.channel) else {
        return reply(report);
    };
    let Some(latest) = (if installation == Installation::WinGet { source::winget_latest(stop) } else { source::latest(provider, report.method, channel, stop) }) else {
        report.issue = Some(Issue::Network);
        return reply(report);
    };
    check(stop)?;
    report.latest = Some(latest.clone());
    let ticket = Ticket { executable: report.executable.clone(), provider, method: report.method, installed: installed.clone(), latest, channel: channel.clone() };
    if install.is_some_and(|expected| expected != &ticket || !report.available() || provider.cli_below_minimum(&ticket.latest)) {
        report.issue = Some(Issue::Changed);
        return reply(report);
    }
    if !report.available() || provider.cli_below_minimum(&ticket.latest) {
        return reply(report);
    }
    let update = match &installation {
        Installation::Npm(prefix) => npm::command(prefix, &ticket, &prepared, stop),
        Installation::Native => {
            let mut command = prepared;
            command.args.extend(native_update(provider).iter().map(|arg| (*arg).to_owned()));
            Some((ticket.executable.clone(), command, None))
        }
        Installation::WinGet => winget_update(prepared, &ticket.latest),
        Installation::Other => None,
    };
    let Some((exe, command, cache)) = update else {
        report.issue = Some(Issue::Manual);
        return reply(report);
    };
    if install.is_none() {
        report.ticket = Some(ticket);
        return reply(report);
    }
    if download {
        let (Some(cache), Installation::Npm(prefix)) = (cache, &installation) else { return Err(HostError::new(HostErrorKind::Unsupported, "unsupported download")) };
        return download_command(&exe, &cache, prefix, report, stop);
    }
    let (mut current, target, _) = inspect(launch.clone(), provider, false, PROBE_TIMEOUT, stop)?;
    if target != installation || current.executable != ticket.executable || current.installed.as_deref() != Some(&ticket.installed) || current.channel.as_deref() != Some(&ticket.channel) {
        current.issue = Some(Issue::Changed);
        return reply(current);
    }
    let timeout = if ticket.method == Method::Npm { NPM_STAGE_TIMEOUT } else { ticket.provider.update_limit() };
    let result = install_command(&exe, &command, &installation, stop, timeout);
    check(stop)?;
    if let Err(issue @ Issue::NpmTimeout { .. }) = result {
        report.installed = None;
        report.issue = Some(issue);
        return reply(report);
    }
    let succeeded = result.is_ok();
    let probe = if provider == ProviderKind::Kimi && installation == Installation::Native { STAGED_TIMEOUT } else { PROBE_TIMEOUT };
    match inspect(launch, provider, false, probe, stop) {
        Ok((after, target, _)) => reply(verify(after, &installation, &target, &ticket, succeeded)),
        Err(error) if error.kind == HostErrorKind::Cancelled => Err(error),
        Err(_) => {
            report.installed = None;
            reply(verify(report, &installation, &Installation::Other, &ticket, succeeded))
        }
    }
}
