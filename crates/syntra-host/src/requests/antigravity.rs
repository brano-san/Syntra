use super::*;
use std::time::Instant;
use syntra_core::event::{BucketStatus, ModelInfo, ProviderKind, QuotaAvailability, QuotaBucket, QuotaCoverage, QuotaObservation};
use syntra_core::maintenance::{AntigravityHealth as Health, AntigravityProbe, timestamp};

mod described;
use described::describe;
mod tag;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct Capture {
    code: Option<i32>,
    output: Vec<u8>,
    error: Vec<u8>,
}

fn invalid() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "unsupported command or response")
}

fn read(pipe: impl Read + Send + 'static) -> Result<Receiver<io::Result<Vec<u8>>>, HostError> {
    let (tx, rx) = bounded(1);
    std::thread::Builder::new().name("agy-diagnostic".into()).spawn(move || {
        let mut bytes = Vec::new();
        let result = pipe.take(MAX_CHUNK as u64 + 1).read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    })?;
    Ok(rx)
}

fn capture(exe: &str, launch: &Launch, args: &[&str], timeout: Duration, stop: &AtomicBool, isolated: bool) -> Result<Capture, HostError> {
    check(stop)?;
    let mut command = launch.clone();
    command.args = args.iter().map(|arg| (*arg).into()).collect();
    let mut tree = process::Tree::start(exe, &command, false, isolated)?;
    drop(tree.child.stdin.take());
    let out = read(tree.child.stdout.take().ok_or_else(invalid)?)?;
    let err = read(tree.child.stderr.take().ok_or_else(invalid)?)?;
    let deadline = Instant::now() + timeout;
    loop {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            tree.stop(true);
            check(stop)?;
            return Err(io::Error::from(io::ErrorKind::TimedOut).into());
        }
        if let Some(exit) = tree.poll()? {
            let finish = |rx: Receiver<io::Result<Vec<u8>>>| {
                let bytes = rx.recv_deadline(deadline).map_err(|_| invalid())??;
                if bytes.len() > MAX_CHUNK {
                    return Err(HostError::new(HostErrorKind::TooLarge, "command output too large"));
                }
                Ok(bytes)
            };
            return Ok(Capture { code: exit.code, output: finish(out)?, error: finish(err)? });
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

impl Capture {
    fn lines(&self) -> impl Iterator<Item = &str> {
        [&self.output, &self.error].into_iter().filter_map(|bytes| std::str::from_utf8(bytes).ok()).flat_map(str::lines).map(str::trim)
    }

    fn flag(&self, name: &str) -> bool {
        self.code == Some(0) && self.lines().any(|line| line.split_ascii_whitespace().next() == Some(name))
    }

    fn health(&self) -> Health {
        for line in self.lines() {
            let line = line.to_ascii_lowercase();
            if line.contains("not eligible for antigravity") || line.contains("account is not eligible for this service") || line.contains("not currently available in your location") || line.contains("access denied") || line.contains("permission_denied") {
                return Health::AccessDenied;
            }
            if line.contains("expired") || line.contains("invalid_grant") {
                return Health::Expired;
            }
            if line.contains("not signed in") || line.contains("please sign in") {
                return Health::SignedOut;
            }
            if line.contains("no such host") || line.contains("connection refused") || line.contains("network is unreachable") || line.contains("deadline exceeded") || line.contains("i/o timeout") {
                return Health::Offline;
            }
            if line.contains("quota exhausted") || line.contains("quota exceeded") {
                return Health::QuotaExhausted;
            }
        }
        Health::Unknown
    }
}

fn version(exe: &str, launch: &Launch, timeout: Duration, stop: &AtomicBool) -> Result<String, HostError> {
    let result = describe(exe, launch, &["--version"], timeout, stop, true)?;
    if result.code != Some(0) || result.output.len() > 1024 {
        return Err(invalid());
    }
    parse_version(ProviderKind::Antigravity, &result.output).ok_or_else(invalid)
}

fn bare(exe: &str, path: &str, home: &Path) -> Option<Launch> {
    Some(Launch { program: Program::Path(exe.into()), args: Vec::new(), cwd: home.to_str()?.into(), env: vec![("PATH".into(), Some(path.into())), ("AGY_CLI_DISABLE_AUTO_UPDATE".into(), Some("true".into()))] })
}

pub(crate) fn installed(exe: &str, path: &str, home: &Path, timeout: Duration) -> Option<String> {
    version(exe, &bare(exe, path, home)?, timeout, &AtomicBool::new(false)).ok()
}

fn acp_usage(line: &str) -> bool {
    let mut parts = line.split_ascii_whitespace();
    parts.next() == Some("Usage:") && matches!(parts.next(), Some("agy" | "agy.exe")) && parts.next() == Some("acp")
}

pub(crate) fn supports_workers(exe: &str, path: &str, home: &Path, timeout: Duration) -> Option<bool> {
    let start = Instant::now();
    let stop = AtomicBool::new(false);
    let launch = bare(exe, path, home)?;
    version(exe, &launch, timeout, &stop).ok()?;
    let help = describe(exe, &launch, &["acp", "--help"], timeout.checked_sub(start.elapsed())?, &stop, true).ok()?;
    (help.code == Some(0) && help.lines().any(acp_usage)).then(|| help.flag("--process-per-session"))
}

fn account(line: &str) -> Option<String> {
    let (user, method) = line.strip_prefix("Signed in as ")?.strip_suffix(").")?.rsplit_once(" (")?;
    let (local, domain) = user.split_once('@')?;
    if local.is_empty() || domain.is_empty() || domain.contains('@') || user.len() > 320 || user.contains(['/', ':', '?', '=']) || user.chars().any(|c| c.is_whitespace() || c.is_control()) || !label(method) {
        return None;
    }
    Some(format!("agy:{:016x}", tag::tag(["agy", &user.to_ascii_lowercase(), method])))
}

fn label(text: &str) -> bool {
    !text.is_empty() && text.len() <= 128 && text.chars().all(|c| c.is_alphanumeric() || " ._-()&+/,".contains(c))
}

fn id(text: &str) -> bool {
    !text.is_empty() && text.len() <= 128 && text.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn models(bytes: &[u8]) -> Vec<ModelInfo> {
    let Ok(text) = std::str::from_utf8(bytes) else { return Vec::new() };
    let rows = text.lines().filter_map(|row| {
        let (slug, name) = row.split_once(char::is_whitespace)?;
        let name = name.trim();
        if !id(slug) || !slug.contains('-') || !label(name) {
            return None;
        }
        Some(ModelInfo { id: slug.into(), label: name.into(), aliases: Vec::new(), unavailable: false, description: String::new(), efforts: Vec::new(), default_effort: None, supports_fast: false, is_default: false })
    });
    ModelInfo::normalize(rows.take(256).collect())
}

#[derive(serde::Deserialize)]
struct Group {
    name: Option<String>,
    #[serde(default)]
    buckets: Vec<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct Bucket {
    id: Option<String>,
    name: Option<String>,
    window: Option<String>,
    remaining_fraction: Option<f64>,
    remaining_amount: Option<u64>,
    reset_time: Option<String>,
    #[serde(default)]
    disabled: bool,
}

impl Bucket {
    fn measure(&self) -> (Option<f32>, BucketStatus, bool) {
        let fraction = self.remaining_fraction.filter(|left| (0.0..=1.0).contains(left));
        let used = fraction.map(|left| {
            let percent = ((1.0 - left) * 100.0) as f32;
            if left > 0.0 {
                percent.min(100_f32.next_down())
            } else {
                percent
            }
        });
        match (fraction, self.remaining_amount) {
            (Some(left), Some(count)) if (left == 0.0) != (count == 0) => (None, BucketStatus::Normal, false),
            (_, Some(count)) => (used, BucketStatus::Remaining(count), count == 0),
            (Some(0.0), None) => (used, BucketStatus::Exhausted, true),
            (_, None) => (used, BucketStatus::Normal, false),
        }
    }
}

fn usage(bytes: &[u8]) -> Option<(Vec<QuotaBucket>, bool)> {
    let mut response: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if response["status"] != "SUCCESS" || response["command"]["name"] != "usage" || response["num_turns"] != 0 {
        return None;
    }
    let groups: Vec<serde_json::Value> = serde_json::from_value(response["command"]["data"]["groups"].take()).ok()?;
    let mut seen = std::collections::HashSet::new();
    let mut buckets = Vec::new();
    let mut blocked = true;
    for group in groups {
        let Ok(group) = serde_json::from_value::<Group>(group) else {
            blocked = false;
            continue;
        };
        let group_name = group.name.filter(|name| label(name));
        let mut exhausted = false;
        for row in group.buckets.into_iter().filter_map(|row| serde_json::from_value::<Bucket>(row).ok()).filter(|row| !row.disabled) {
            let (used_percent, status, empty) = row.measure();
            let window_minutes = match row.window.as_deref() {
                Some("5h") => Some(300),
                Some("weekly") => Some(10080),
                _ => None,
            };
            let row_name = row.name.filter(|name| label(name));
            let key = match row.id.filter(|key| !key.is_empty()) {
                Some(key) if id(&key) => key,
                None if row_name.is_some() => [group_name.as_deref(), row_name.as_deref(), row.window.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("/"),
                _ => continue,
            };
            if seen.len() >= 64 || !seen.insert(key.clone()) {
                continue;
            }
            let title = if window_minutes.is_some() { group_name.clone().or(row_name) } else { row_name.or_else(|| group_name.clone()) };
            let resets_at_ms = row.reset_time.as_deref().filter(|s| s.get(4..5) == Some("-") && s.get(7..8) == Some("-") && s.get(13..14) == Some(":") && s.get(16..17) == Some(":")).and_then(timestamp).filter(|ms| *ms > 0);
            exhausted |= empty;
            buckets.push(QuotaBucket { id: key, name: title, window_minutes, used_percent, status, resets_at_ms });
        }
        blocked &= exhausted;
    }
    (!buckets.is_empty()).then_some((buckets, blocked))
}

fn login(result: &Capture) -> (Health, Option<String>) {
    if result.code == Some(0) {
        let mut accounts = result.lines().filter_map(account);
        let first = accounts.next();
        if accounts.next().is_some() {
            return (Health::Unknown, None);
        }
        return (Health::Ready, first);
    }
    match (result.code, result.health()) {
        (Some(1), Health::Unknown) => (Health::SignedOut, None),
        (_, state) => (state, None),
    }
}

pub(super) fn identity(mut launch: Launch, expected: &str, stop: &AtomicBool) -> Result<Reply, HostError> {
    if !launch.antigravity() || !launch.args.is_empty() {
        return Err(invalid());
    }
    let exe = resolve::prepare_default(&mut launch, false)?;
    if exe != expected {
        return Err(HostError::new(HostErrorKind::TargetMismatch, "provider executable changed"));
    }
    launch.cwd = resolve::facts().home;
    let limit = Duration::from_secs(5);
    let account = if describe(&exe, &launch, &["login", "--help"], limit, stop, false)?.flag("--status") { login(&capture(&exe, &launch, &["login", "--status"], limit, stop, false)?).1 } else { None };
    Ok(Reply::AntigravityIdentity(account.as_deref().and_then(|s| s.strip_prefix("agy:")).and_then(|s| u64::from_str_radix(s, 16).ok())))
}

pub(super) fn probe(mut launch: Launch, expected: &str, asked_ms: i64, stop: &AtomicBool) -> Result<Reply, HostError> {
    if !launch.antigravity() || !(launch.args.is_empty() || launch.args == ["acp"] || launch.args == ["acp", "--process-per-session"]) {
        return Err(invalid());
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    launch.args = vec!["acp".into()];
    let exe = resolve::prepare_default(&mut launch, true)?;
    if exe != expected {
        return Err(HostError::new(HostErrorKind::TargetMismatch, "provider executable changed"));
    }
    launch.cwd = resolve::facts().home;
    let timeout = || deadline.checked_duration_since(Instant::now()).map(|d| d.min(Duration::from_secs(8))).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut));
    let mut probe = AntigravityProbe {
        version: version(&exe, &launch, timeout()?, stop)?,
        process_per_session: launch.args == ["acp", "--process-per-session"],
        health: Health::Unknown,
        models: Vec::new(),
        quota: QuotaObservation { account: None, plan: None, availability: QuotaAvailability::Unsupported, buckets: Vec::new(), coverage: QuotaCoverage::Full { asked_ms }, blocked: None },
    };
    let run = |args: &[&str]| capture(&exe, &launch, args, timeout()?, stop, false);
    if describe(&exe, &launch, &["login", "--help"], timeout()?, stop, false)?.flag("--status") {
        (probe.health, probe.quota.account) = login(&run(&["login", "--status"])?);
        if probe.health == Health::Ready {
            let catalog = run(&["models"])?;
            if catalog.code == Some(0) {
                probe.models = models(&catalog.output);
            } else {
                probe.health = catalog.health();
            }
            if !matches!(probe.health, Health::SignedOut | Health::AccessDenied | Health::Expired | Health::Offline) && describe(&exe, &launch, &["usage", "--help"], timeout()?, stop, false)?.flag("--json") {
                let limits = run(&["usage", "--json"])?;
                if let Some((buckets, blocked)) = (limits.code == Some(0)).then(|| usage(&limits.output)).flatten() {
                    probe.quota.availability = QuotaAvailability::Reported;
                    probe.quota.buckets = buckets;
                    probe.quota.blocked = Some(blocked);
                    if blocked {
                        probe.health = Health::QuotaExhausted;
                    }
                } else {
                    if limits.health() != Health::Unknown {
                        probe.health = limits.health();
                    }
                    probe.quota.availability = QuotaAvailability::Failed { reason: "agy usage unavailable".into() };
                }
            }
            let after = login(&run(&["login", "--status"])?);
            let changed = probe.quota.account.as_ref().zip(after.1.as_ref()).is_some_and(|(before, after)| before != after);
            if after.0 == Health::Ready && !changed {
                probe.quota.account = probe.quota.account.take().or(after.1);
            } else {
                probe.health = if changed { Health::AccountChanged } else { after.0 };
                probe.models.clear();
                probe.quota.buckets.clear();
                probe.quota.account = after.1;
                probe.quota.blocked = None;
                probe.quota.availability = QuotaAvailability::Failed { reason: "agy account changed".into() };
            }
        }
    }
    if matches!(probe.health, Health::SignedOut | Health::Expired) {
        probe.quota.account = None;
        probe.quota.availability = QuotaAvailability::SignedOut;
        probe.models.clear();
    } else if probe.health == Health::Offline {
        probe.quota.availability = QuotaAvailability::Failed { reason: "agy usage unavailable".into() };
    }
    check(stop)?;
    Ok(Reply::AntigravityProbe(Box::new(probe)))
}
