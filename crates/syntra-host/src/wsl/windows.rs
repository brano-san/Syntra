use super::*;
use crate::{
    client::{self, HostHandle, Sink, Transport},
    proto::{HostError, HostErrorKind},
};
use syntra_core::target::{Target, TargetMismatch, WslTarget};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use std::process::Command;
use std::path::PathBuf;

fn wsl(arguments: &[&str]) -> Command {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\wsl.exe");
    let mut cmd = Command::new(exe);
    cmd.args(arguments);
    cmd
}

fn output(args: &[&str]) -> Result<Vec<u8>, HostError> {
    run(args, None, &AtomicBool::new(false))
}

fn run(args: &[&str], input: Option<Vec<u8>>, cancel: &AtomicBool) -> Result<Vec<u8>, HostError> {
    use crate::proto::{Launch, Program};
    let installing = input.is_some();
    let command = wsl(args);
    let path = command.get_program().to_string_lossy();
    let launch = Launch { program: Program::Path(path.to_string()), args: args.iter().map(|s| s.to_string()).collect(), cwd: ".".into(), env: Vec::new() };
    let (out, truncated) = crate::process::capture_with_input(&path, &launch, 128 << 10, Duration::from_secs(15), cancel, input).map_err(|error| {
        let reason = match (error.kind, error.message.as_str(), args.first()) {
            (HostErrorKind::NotFound, _, _) => "WSL unavailable",
            (_, "command timed out", _) => "WSL timeout",
            (_, "command failed", Some(&"-l")) => "WSL list failed",
            (_, "command failed", _) if installing => "WSL installation failed",
            (_, "command failed", _) => "WSL user lookup failed",
            _ => return error,
        };
        HostError::new(error.kind, reason)
    })?;
    if truncated {
        return Err(HostError::new(HostErrorKind::TooLarge, "WSL output too large"));
    }
    Ok(out)
}

pub fn list() -> Result<Vec<Distro>, HostError> {
    let mut entries = registry::distributions().map_err(|error| HostError::new(HostError::from(error).kind, "WSL registry unavailable"))?;
    merge_states(&mut entries, &output(&["-l", "-v"])?);
    Ok(entries)
}

pub fn resolve(registration: &str) -> Option<String> {
    registered_name(registration).ok()
}

fn registered_name(registration: &str) -> Result<String, HostError> {
    let entries = registry::distributions().map_err(|_| HostError::new(HostErrorKind::TargetMismatch, "WSL registry unavailable"))?;
    entries.into_iter().find(|r| r.registration.eq_ignore_ascii_case(registration)).map(|r| r.name).ok_or_else(mismatch)
}

pub fn default_user(name: &str) -> Result<String, HostError> {
    let user = decode(&output(&["-d", name, "--exec", "id", "-un"])?);
    if user.is_empty() || user.contains(['\n', '\r', '\0']) {
        return Err(HostError::new(HostErrorKind::Io, "invalid WSL username"));
    }
    Ok(user)
}

fn mismatch() -> HostError {
    HostError::new(HostErrorKind::TargetMismatch, "WSL registration changed")
}

pub fn start(target: &WslTarget, helper_path: &str, sink: Sink) -> Result<HostHandle, HostError> {
    let name = registered_name(&target.registration)?;
    let command = wsl(&args(&name, &target.user, &[helper_path, "serve"]));
    let target = target.clone();
    client::connect(Transport::spawn(command)?, sink, move |facts| {
        if registered_name(&target.registration)? != name {
            return Err(mismatch());
        }
        facts.registration = Some(target.registration.to_string());
        Target::Wsl(target).accepts(None, facts).map_err(|reason| match reason {
            TargetMismatch::User => HostError::new(HostErrorKind::TargetMismatch, "WSL account changed"),
            TargetMismatch::System => HostError::new(HostErrorKind::TargetMismatch, "WSL system mismatch"),
            _ => mismatch(),
        })
    })
}

pub fn install(distro: &str, bytes: &[u8], sha256: &str) -> Result<String, HostError> {
    deliver(distro, &default_user(distro)?, bytes, sha256, &AtomicBool::new(false))
}

pub fn install_for(target: &WslTarget, bytes: &[u8], sha256: &str) -> Result<String, HostError> {
    let name = registered_name(&target.registration)?;
    deliver(&name, &target.user, bytes, sha256, &AtomicBool::new(false))
}

pub fn install_cancellable(target: &WslTarget, bytes: &[u8], sha256: &str, cancel: &AtomicBool) -> Result<String, HostError> {
    let name = registered_name(&target.registration)?;
    deliver(&name, &target.user, bytes, sha256, cancel)
}

fn deliver(name: &str, user: &str, bytes: &[u8], sha256: &str, cancel: &AtomicBool) -> Result<String, HostError> {
    let hash = sha256.to_ascii_lowercase();
    let path = decode(&run(&install_args(name, user, &hash)?, Some(bytes.to_vec()), cancel)?);
    if !path.starts_with('/') || !path.ends_with("/syntra-hostd") || path.contains(['\r', '\n', '\0']) {
        return Err(HostError::new(HostErrorKind::Io, "invalid installed path"));
    }
    Ok(path)
}
