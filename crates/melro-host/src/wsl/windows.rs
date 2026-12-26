use super::*;
use crate::{
    client::{self, HostEvent, HostHandle, Sink, Transport},
    proto::{HostError, HostErrorKind},
};
use melro_core::target::{Target, WslTarget};
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::path::PathBuf;
use ::windows::Win32::System::Threading::CREATE_NO_WINDOW;

fn wsl(arguments: &[&str]) -> Command {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\wsl.exe");
    let mut cmd = Command::new(exe);
    cmd.args(arguments).creation_flags(CREATE_NO_WINDOW.0);
    cmd
}

fn output(args: &[&str]) -> Result<Vec<u8>, HostError> {
    let out = wsl(args).output()?;
    if !out.status.success() {
        return Err(HostError::new(HostErrorKind::Io, format!("WSL command failed ({})", out.status)));
    }
    Ok(out.stdout)
}

pub fn list() -> Result<Vec<Distro>, HostError> {
    let mut entries = registry::distributions()?;
    merge_states(&mut entries, &output(&["-l", "-v"])?);
    Ok(entries)
}

pub fn resolve(registration: &str) -> Option<String> {
    registry::distributions().ok()?.into_iter().find(|r| r.registration.eq_ignore_ascii_case(registration)).map(|r| r.name)
}

pub fn default_user(name: &str) -> Result<String, HostError> {
    let user = decode(&output(&["-d", name, "--exec", "id", "-un"])?);
    if user.is_empty() || user.contains(['\n', '\r', '\0']) {
        return Err(HostError::new(HostErrorKind::Io, "invalid WSL username"));
    }
    Ok(user)
}

fn mismatch() -> HostError {
    HostError::new(HostErrorKind::TargetMismatch, "WSL registration or account changed")
}

pub fn start(target: &WslTarget, helper_path: &str, sink: Sink) -> Result<HostHandle, HostError> {
    let name = resolve(&target.registration).ok_or_else(mismatch)?;
    let command = wsl(&args(&name, &target.user, &[helper_path, "serve"]));
    let registration = target.registration.clone();
    let observed: Sink = Box::new(move |mut event| {
        if let HostEvent::Lost { reason } | HostEvent::Refused(reason) = &mut event {
            if reason.kind == HostErrorKind::Io {
                if let Ok(rows) = list() {
                    match rows.into_iter().find(|r| r.registration.eq_ignore_ascii_case(&registration)) {
                        None => *reason = mismatch(),
                        Some(row) if !row.state.is_empty() => reason.message = format!("WSL ({}): {}", row.state, reason.message),
                        _ => {}
                    }
                }
            }
        }
        sink(event);
    });
    let target = target.clone();
    client::connect(Transport::spawn(command)?, observed, move |facts| {
        if resolve(&target.registration).as_ref() != Some(&name) {
            return Err(mismatch());
        }
        facts.registration = Some(target.registration.to_string());
        Target::Wsl(target).accepts(None, facts).map_err(|_| mismatch())
    })
}

pub fn install(distro: &str, bytes: &[u8], sha256: &str) -> Result<String, HostError> {
    deliver(distro, &default_user(distro)?, bytes, sha256)
}

pub fn install_for(target: &WslTarget, bytes: &[u8], sha256: &str) -> Result<String, HostError> {
    let name = resolve(&target.registration).ok_or_else(mismatch)?;
    deliver(&name, &target.user, bytes, sha256)
}

fn deliver(name: &str, user: &str, bytes: &[u8], sha256: &str) -> Result<String, HostError> {
    let hash = sha256.to_ascii_lowercase();
    let mut child = wsl(&install_args(name, user, &hash)?).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| io::Error::other("missing installer stdin"))?;
    let result = stdin.write_all(bytes);
    drop(stdin);
    let output = child.wait_with_output()?;
    result?;
    if !output.status.success() {
        return Err(HostError::new(HostErrorKind::Io, "helper installation or verification failed"));
    }
    let path = decode(&output.stdout);
    if !path.starts_with('/') || !path.ends_with("/melro-hostd") || path.contains(['\r', '\n', '\0']) {
        return Err(HostError::new(HostErrorKind::Io, "invalid installed path"));
    }
    Ok(path)
}
