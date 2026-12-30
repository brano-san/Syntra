use crate::proto::*;
use syntra_core::target::TargetFacts;
use std::path::{Path, PathBuf};
use std::io::{self, Read};
use std::env;

pub fn facts() -> TargetFacts {
    #[cfg(unix)]
    let (user, uid, home, distro) = linux::identity();
    #[cfg(windows)]
    let (user, uid, home, distro) = (env::var("USERNAME").unwrap_or_default(), None, env::var("USERPROFILE").unwrap_or_default(), None);
    TargetFacts { os: env::consts::OS.into(), registration: None, distro, user, uid, home, helper_version: env!("CARGO_PKG_VERSION").into() }
}

pub(crate) fn prepare(launch: &mut Launch) -> Result<String, HostError> {
    let cwd = std::path::absolute(&launch.cwd)?;
    if !cwd.is_dir() {
        return Err(HostError::new(HostErrorKind::NotFound, "working folder unavailable"));
    }
    launch.cwd = cwd.to_string_lossy().into_owned();
    let provider = matches!(&launch.program, Program::Named(name) if matches!(name.as_str(), "codex" | "codex.exe" | "claude" | "claude.exe") || syntra_core::event::AcpAgent::ALL.iter().any(|a| a.program() == name));
    if provider && env::var_os("SYNTRA_PATH_ONLY").is_some() && !launch.env.iter().any(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case("PATH") } else { k == "PATH" }) {
        launch.env.push(("PATH".into(), env::var("PATH").ok()));
    }
    if launch.env.iter().any(|(k, _)| k.is_empty() || k.contains(['=', '\0'])) {
        return Err(HostError::new(HostErrorKind::Io, "invalid environment key"));
    }
    let override_path = launch.env.iter().rev().find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case("PATH") } else { k == "PATH" });
    #[cfg(windows)]
    let default_search = override_path.is_none();
    let path = if let Some((_, value)) = override_path {
        value.clone().unwrap_or_default()
    } else {
        #[cfg(unix)]
        let path = linux::login_path();
        #[cfg(windows)]
        let path = env::var("PATH").unwrap_or_default();
        launch.env.push(("PATH".into(), Some(path.clone())));
        path
    };
    let trusted = matches!(&launch.program, Program::Named(name) if matches!(name.as_str(),"codex"|"codex.exe") || syntra_core::event::AcpAgent::ALL.iter().any(|a| a.program()==name));
    let path = if trusted {
        let project = std::fs::canonicalize(&cwd)?;
        let paths = env::split_paths(&path).filter(|p| p.is_absolute() && std::fs::canonicalize(p).is_ok_and(|dir| dir != project && !dir.starts_with(project.join("node_modules"))));
        let filtered = env::join_paths(paths).ok().and_then(|v| v.into_string().ok()).ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "invalid agent path"))?;
        launch.env.retain(|(k, _)| if cfg!(windows) { !k.eq_ignore_ascii_case("PATH") } else { k != "PATH" });
        launch.env.push(("PATH".into(), Some(filtered.clone())));
        filtered
    } else {
        path
    };
    let dirs = if path.is_empty() { Vec::new() } else { env::split_paths(&path).map(|p| if p.is_absolute() { p } else { cwd.join(p) }).collect() };
    let file = match &launch.program {
        Program::Path(p) => check(&cwd.join(p), &dirs, &cwd, 0)?,
        #[cfg(windows)]
        Program::Named(name) if matches!(name.as_str(), "qwen" | "kimi") => npm_cli(name, &dirs, &cwd, &mut launch.args)?,
        #[cfg(windows)]
        Program::Named(name) if default_search && name == "codex" => find(name, &dirs, &cwd, 0).or_else(|e| env::var_os("LOCALAPPDATA").and_then(|root| winget(&PathBuf::from(root), &cwd)).ok_or(e))?,
        Program::Named(name) => find(name, &dirs, &cwd, 0)?,
    };
    file.into_os_string().into_string().map_err(|_| HostError::new(HostErrorKind::Unsupported, "non-Unicode executable path"))
}

#[cfg(windows)]
fn npm_cli(name: &str, dirs: &[PathBuf], cwd: &Path, args: &mut Vec<String>) -> Result<PathBuf, HostError> {
    for dir in dirs {
        let exe = dir.join(format!("{name}.exe"));
        if exe.is_file() {
            return Ok(exe);
        }
        let shim = dir.join(format!("{name}.cmd"));
        if !shim.is_file() {
            continue;
        }
        let entry = if name == "kimi" { "node_modules/@moonshot-ai/kimi-code/dist/main.mjs" } else { "node_modules/@qwen-code/qwen-code/cli-entry.js" };
        let script = dir.join(entry);
        let mut text = String::new();
        std::fs::File::open(&shim)?.take(8192).read_to_string(&mut text)?;
        if script.is_file() && text.replace('\\', "/").contains(entry) {
            let node = dir.join("node.exe");
            let node = if node.is_file() { node } else { find("node.exe", dirs, cwd, 0)? };
            args.insert(0, script.into_os_string().into_string().map_err(|_| HostError::new(HostErrorKind::Unsupported, "invalid script path"))?);
            return Ok(node);
        }
        return check(&shim, dirs, cwd, 0);
    }
    find(name, dirs, cwd, 0)
}

fn find(name: &str, dirs: &[PathBuf], cwd: &Path, depth: u8) -> Result<PathBuf, HostError> {
    if name.contains(['/', '\\']) {
        return check(&cwd.join(name), dirs, cwd, depth);
    }
    let mut error: Option<HostError> = None;
    #[cfg(windows)]
    let names = match name.rsplit_once('.') {
        Some((_, ext)) if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("cmd") => vec![name.to_owned()],
        _ => vec![format!("{name}.exe"), format!("{name}.cmd")],
    };
    #[cfg(unix)]
    let names = [name];
    for dir in dirs {
        for file in &names {
            let path = dir.join(file);
            if path.is_file() {
                match check(&path, dirs, cwd, depth) {
                    Ok(path) => return Ok(path),
                    Err(e) if depth > 0 && e.kind == HostErrorKind::ForeignExecutable => return Err(e),
                    Err(e) => {
                        if error.as_ref().is_none_or(|old| old.kind == HostErrorKind::ForeignExecutable && e.kind != HostErrorKind::ForeignExecutable) {
                            error = Some(e)
                        }
                    }
                }
            }
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    #[cfg(unix)]
    {
        let windows = [format!("{name}.exe"), format!("{name}.cmd")];
        for dir in dirs {
            for file in &windows {
                let path = dir.join(file);
                if path.is_file() {
                    return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
                }
            }
        }
    }
    let reason = match name {
        "git" | "git.exe" => "git not found on PATH",
        "codex" | "codex.exe" => "codex not found on PATH",
        "claude" | "claude.exe" => "claude not found on PATH",
        "node" | "node.exe" => "node not found on PATH",
        _ => "program not found on PATH",
    };
    Err(HostError::new(HostErrorKind::NotFound, reason))
}

#[cfg(windows)]
fn check(file: &Path, _dirs: &[PathBuf], _cwd: &Path, _depth: u8) -> Result<PathBuf, HostError> {
    if !file.is_file() {
        return Err(io::Error::from(io::ErrorKind::NotFound).into());
    }
    let ext = file.extension().unwrap_or_default();
    if ext.eq_ignore_ascii_case("exe") {
        return Ok(file.to_owned());
    }
    if ext.eq_ignore_ascii_case("cmd") {
        let base = file.parent().ok_or_else(|| io::Error::other("missing shim directory"))?;
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let triple = if arch == "arm64" { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" };
        if stem.eq_ignore_ascii_case("codex") {
            if let Some(exe) = winget_binary(base) {
                return Ok(exe);
            }
        }
        let mut shim = String::new();
        std::fs::File::open(file)?.take(MAX_CHUNK as u64).read_to_string(&mut shim)?;
        let modules = base.join("node_modules");
        let names = [format!("{stem}.exe"), format!("bin/{stem}.exe"), format!("vendor/{triple}/bin/{stem}.exe"), format!("vendor/{triple}/{stem}/{stem}.exe")];
        let normalized = shim.replace('\\', "/");
        for token in normalized.split(['"', '\'', ' ', '\r', '\n', '\t']) {
            let Some((_, rel)) = token.split_once("node_modules/") else { continue };
            if rel.contains(':') || rel.split('/').any(|p| p == ".." || p.is_empty()) {
                continue;
            }
            if rel.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe")) {
                let path = modules.join(rel);
                if path.is_file() {
                    return Ok(path);
                }
            }
            let package = rel.split('/').take(if rel.starts_with('@') { 2 } else { 1 }).collect::<PathBuf>();
            let root = modules.join(&package);
            let native = format!("{}-win32-{arch}", package.display());
            let nested = root.join("node_modules").join(&native);
            for p in [root, modules.join(native), nested] {
                if let Some(exe) = names.iter().map(|name| p.join(name)).find(|path| path.is_file()) {
                    return Ok(exe);
                }
            }
        }
    }
    Err(HostError::new(HostErrorKind::Unsupported, "missing native program"))
}

#[cfg(unix)]
use linux::check;

#[cfg(unix)]
mod linux {
    use super::*;
    use std::ffi::CStr;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{OnceLock, atomic::AtomicBool};
    use std::time::Duration;

    fn account() -> (String, u32, String, String) {
        // SAFETY: geteuid has no arguments or preconditions.
        let uid = unsafe { libc::geteuid() };
        let mut entry = std::mem::MaybeUninit::uninit();
        let mut buf = [0i8; 16384];
        let mut ptr = std::ptr::null_mut();
        // SAFETY: getpwuid_r fills entry and points its strings into the live caller-supplied buffer on success.
        unsafe {
            if libc::getpwuid_r(uid, entry.as_mut_ptr(), buf.as_mut_ptr(), buf.len(), &mut ptr) == 0 && !ptr.is_null() {
                let field = |s| CStr::from_ptr(s).to_string_lossy().into_owned();
                return (field((*ptr).pw_name), uid, field((*ptr).pw_dir), field((*ptr).pw_shell));
            }
        }
        (env::var("USER").unwrap_or_default(), uid, env::var("HOME").unwrap_or_default(), "/bin/sh".into())
    }

    pub(super) fn identity() -> (String, Option<u32>, String, Option<String>) {
        let (user, uid, home, _) = account();
        let distro = env::var("WSL_DISTRO_NAME").ok().filter(|s| !s.is_empty()).or_else(|| std::fs::read_to_string("/etc/os-release").ok()?.lines().find_map(|s| s.strip_prefix("ID=").map(|s| s.trim_matches('"').to_owned())));
        (user, Some(uid), env::var("HOME").unwrap_or(home), distro)
    }

    pub(super) fn login_path() -> String {
        static PATH: OnceLock<String> = OnceLock::new();
        PATH.get_or_init(|| {
            let (_, _, home, shell) = account();
            let home = env::var("HOME").unwrap_or(home);
            let launch = Launch { program: Program::Path(shell.clone()), args: vec!["-lc".into(), r#"printf '\n%s\n' "$PATH""#.into()], env: Vec::new(), cwd: home.clone() };
            let path = crate::process::capture(&shell, &launch, MAX_CHUNK, Duration::from_secs(2), &AtomicBool::new(false))
                .ok()
                .filter(|(_, t)| !*t)
                .and_then(|(b, _)| String::from_utf8(b).ok())
                .and_then(|s| s.lines().next_back().filter(|s| !s.is_empty()).map(str::to_owned))
                .unwrap_or_else(|| env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()));
            let local = format!("{home}/.local/bin");
            if path.split(':').any(|p| p == local) {
                path
            } else {
                format!("{local}:{path}")
            }
        })
        .clone()
    }

    pub(super) fn check(file: &Path, dirs: &[PathBuf], cwd: &Path, depth: u8) -> Result<PathBuf, HostError> {
        if depth > 8 {
            return Err(HostError::new(HostErrorKind::Unsupported, "interpreter recursion"));
        }
        let path = file.canonicalize()?;
        let meta = path.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)?.take(MAX_CHUNK as u64).read_to_end(&mut bytes)?;
        let mounted = path.strip_prefix("/mnt").ok().and_then(|p| p.components().next()).is_some_and(|s| s.as_os_str().len() == 1);
        if bytes.starts_with(b"MZ") || (mounted && !bytes.starts_with(b"\x7fELF")) {
            return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
        }
        if let Some(script) = bytes.strip_prefix(b"#!") {
            let text = String::from_utf8_lossy(script);
            let mut lines = text.lines();
            let mut header = lines.next().unwrap_or_default().split_whitespace();
            if let Some(interpreter) = header.next() {
                check(&cwd.join(interpreter), dirs, cwd, depth + 1)?;
                if interpreter.ends_with("/env") {
                    if let Some(name) = header.find(|s| !s.starts_with('-') && !s.contains('=')) {
                        find(name, dirs, cwd, depth + 1)?;
                    }
                }
            }
            let mut wrappers = 0;
            for line in lines {
                if line.trim_start().starts_with('#') {
                    continue;
                }
                let Some(args) = line.trim_start().strip_prefix("exec ").or_else(|| line.split_once(" exec ").map(|(_, args)| args)) else { continue };
                let arg = args.trim_start();
                let name = match arg.chars().next() {
                    Some(quote @ ('"' | '\'')) => arg[1..].split(quote).next().unwrap_or_default(),
                    _ => arg.split([' ', ';', '\t']).next().unwrap_or_default(),
                };
                let lower = name.to_ascii_lowercase();
                if [".exe", ".cmd", ".bat"].iter().any(|ext| lower.ends_with(ext)) {
                    return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
                }
                if !name.contains('$') && !name.is_empty() {
                    wrappers += 1;
                    if wrappers > 8 || depth > 3 && wrappers > 1 {
                        return Err(HostError::new(HostErrorKind::Unsupported, "complex executable wrapper"));
                    }
                    if let Err(e) = find(name, dirs, cwd, depth + 1) {
                        if matches!(e.kind, HostErrorKind::ForeignExecutable | HostErrorKind::Unsupported) {
                            return Err(e);
                        }
                    }
                }
            }
        } else if !bytes.starts_with(b"\x7fELF") {
            return Err(HostError::new(HostErrorKind::Unsupported, "expected ELF or interpreter directive"));
        }
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        Ok(path)
    }
}

#[cfg(windows)]
fn winget_binary(dir: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    let package = dir.file_name()?.to_str()?.to_ascii_lowercase();
    let suffix = package.strip_prefix("openai.codex_microsoft.winget.source_")?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) || !dir.parent()?.ends_with("WinGet/Packages") {
        return None;
    }
    let exe = dir.join(if cfg!(target_arch = "aarch64") { "codex-aarch64-pc-windows-msvc.exe" } else { "codex-x86_64-pc-windows-msvc.exe" });
    (exe.is_file() && exe.canonicalize().ok()?.parent() == Some(&dir)).then_some(exe)
}

#[cfg(windows)]
fn winget(local: &Path, cwd: &Path) -> Option<PathBuf> {
    if !local.is_absolute() {
        return None;
    }
    let root = local.join("Microsoft/WinGet");
    let cwd = cwd.canonicalize().ok()?;
    let link = root.join("Links/codex.exe");
    if link.is_file() && link.canonicalize().is_ok_and(|p| p.parent() != Some(&cwd)) {
        return Some(link);
    }
    let mut candidates = std::fs::read_dir(root.join("Packages"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|p| p.file_type().is_ok_and(|t| t.is_dir()) && p.file_name().to_string_lossy().to_ascii_lowercase().starts_with("openai.codex_"))
        .filter_map(|p| winget_binary(&p.path()))
        .filter(|p| p.parent() != Some(&cwd));
    let path = candidates.next()?;
    candidates.next().is_none().then_some(path)
}
#[cfg(all(test, windows))]
mod tests;
