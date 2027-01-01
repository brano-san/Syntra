use super::antigravity_history::exchange;
use super::*;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::time::Instant;
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::ProviderAccess;

const HOME: &str = "KIMI_CODE_HOME";
const MODEL: &str = "KIMI_MODEL_NAME";
const OVERRIDES: [&str; 4] = ["KIMI_CODE_CUSTOM_HEADERS", "KIMI_CODE_BASE_URL", "KIMI_CODE_OAUTH_HOST", "KIMI_OAUTH_HOST"];
const SUBSCRIPTION: &str = "managed:kimi-code";
const ENVIRONMENT_PROVIDER: &str = "__kimi_env__";
const MAX_PROVIDERS: usize = 16;
const MAX_NAME: usize = 64;
const MAX_HOME: usize = 4096;
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(25);
const EXIT_GRACE: Duration = Duration::from_secs(3);

fn unsupported() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "provider access")
}

fn unreadable() -> HostError {
    HostError::new(HostErrorKind::Io, "provider access unreadable")
}

fn logout_failed() -> HostError {
    HostError::new(HostErrorKind::Io, "logout failed")
}

pub(super) fn home(provider: ProviderKind) -> Result<Option<String>, HostError> {
    if provider != ProviderKind::Kimi {
        return Err(unsupported());
    }
    Ok(std::env::var(HOME).ok().and_then(usable_home))
}

fn usable_home(value: String) -> Option<String> {
    (value.len() <= MAX_HOME && Path::new(&value).is_absolute()).then_some(value)
}

fn overrides(launch: &[(String, Option<String>)], host: impl Fn(&str) -> bool) -> Vec<String> {
    let same = |key: &str, name: &str| key == name || cfg!(windows) && key.eq_ignore_ascii_case(name);
    let set = |name: &str| launch.iter().rev().find(|(key, _)| same(key, name)).map_or_else(|| host(name), |(_, value)| value.as_ref().is_some_and(|value| !value.trim().is_empty()));
    let model = (set(MODEL) && set("KIMI_MODEL_API_KEY")).then_some(MODEL);
    model.into_iter().chain(OVERRIDES.into_iter().filter(|name| set(name))).map(str::to_owned).collect()
}

fn parse(text: &str, environment: bool) -> Option<ProviderAccess> {
    let mut access = ProviderAccess::default();
    let text = text.split_once("\n\nDefault model: ").map_or(text, |(providers, _)| providers).trim();
    if text == "No providers configured." {
        return Some(access);
    }
    if text.is_empty() {
        return None;
    }
    for line in text.lines() {
        let (row, source) = line.rsplit_once("  source=")?;
        let (row, models) = row.rsplit_once("  models=")?;
        let (id, _) = row.rsplit_once("  type=")?;
        models.parse::<u32>().ok()?;
        if id == SUBSCRIPTION && source.trim_end() == "oauth" {
            access.subscription = true;
            continue;
        }
        let name: String = id.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
        if access.others.len() < MAX_PROVIDERS && !name.trim().is_empty() && !(environment && id == ENVIRONMENT_PROVIDER) {
            access.others.push(name);
        }
    }
    Some(access)
}

pub(super) fn access(mut launch: Launch, provider: ProviderKind, stop: &AtomicBool) -> Result<ProviderAccess, HostError> {
    if provider != ProviderKind::Kimi || !launch.kimi() {
        return Err(unsupported());
    }
    let overrides = overrides(&launch.env, |name| std::env::var(name).is_ok_and(|value| !value.trim().is_empty()));
    launch.args = vec!["provider".into(), "list".into()];
    launch.cwd = resolve::facts().home;
    let exe = resolve::prepare(&mut launch)?;
    let (bytes, cut) = process::capture(&exe, &launch, MAX_CHUNK, Duration::from_secs(20), stop)?;
    let text = std::str::from_utf8(&bytes).ok().filter(|_| !cut).map(|text| text.replace("\r\n", "\n")).ok_or_else(unreadable)?;
    let environment = overrides.iter().any(|name| name == MODEL);
    Ok(ProviderAccess { overrides, ..parse(&text, environment).ok_or_else(unreadable)? })
}

fn sign_out(mut input: impl Write, mut output: impl BufRead) -> Result<(), HostError> {
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}});
    let mut replay = Vec::new();
    let response = exchange(&mut input, &mut output, &init, &mut replay)?;
    if response["protocolVersion"] != 1 || response["agentInfo"]["name"] != "Kimi Code CLI" || !response["agentCapabilities"]["auth"]["logout"].is_object() {
        return Err(HostError::new(HostErrorKind::Unsupported, "unsupported logout"));
    }
    let logout = json!({"jsonrpc":"2.0","id":2,"method":"logout","params":{}});
    exchange(&mut input, &mut output, &logout, &mut replay).map_err(|_| logout_failed()).map(|_| ())
}

pub(super) fn logout(mut launch: Launch, provider: ProviderKind, stop: &AtomicBool) -> Result<Reply, HostError> {
    if provider != ProviderKind::Kimi || !launch.kimi() {
        return Err(unsupported());
    }
    launch.args = vec!["acp".into()];
    launch.cwd = resolve::facts().home;
    let exe = resolve::prepare(&mut launch)?;
    check(stop)?;
    run_logout(&exe, &launch, LOGOUT_TIMEOUT, stop)?;
    Ok(Reply::Text { text: String::new().into(), truncated: false })
}

fn run_logout(exe: &str, launch: &Launch, timeout: Duration, stop: &AtomicBool) -> Result<(), HostError> {
    let mut tree = process::Tree::start(exe, launch, true, false)?;
    let input = tree.child.stdin.take().ok_or_else(logout_failed)?;
    let output = tree.child.stdout.take().ok_or_else(logout_failed)?;
    let (sender, receiver) = bounded(1);
    std::thread::Builder::new().name("kimi-logout".into()).spawn(move || {
        let _ = sender.send(sign_out(input, BufReader::new(output)));
    })?;
    let end = Instant::now() + timeout;
    let reply = loop {
        match receiver.recv_timeout(Duration::from_millis(20)) {
            Ok(reply) => break reply,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break Err(logout_failed()),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::Acquire) || Instant::now() >= end {
            tree.stop(true);
            check(stop)?;
            return Err(HostError::new(HostErrorKind::Io, "command timed out"));
        }
        if tree.poll()?.is_some() {
            break receiver.recv_timeout(Duration::from_secs(1)).unwrap_or_else(|_| Err(logout_failed()));
        }
    };
    let grace = if reply.is_ok() { end.min(Instant::now() + EXIT_GRACE) } else { Instant::now() };
    while matches!(tree.poll(), Ok(None)) {
        if stop.load(Ordering::Acquire) || Instant::now() >= grace {
            tree.stop(true);
            break;
        }
        std::thread::park_timeout(Duration::from_millis(20));
    }
    reply
}

#[cfg(test)]
mod tests;
