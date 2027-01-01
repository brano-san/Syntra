use crate::proto::*;
use syntra_core::maintenance::InstallTools;
use syntra_core::target::TargetFacts;
use std::path::{Path, PathBuf};
use std::io::{self, Read};
use std::env;

mod discovery;
#[cfg(windows)]
mod registry;
mod search;
pub(crate) use discovery::{KIMI_LEGACY, KIMI_MANUAL_UPDATES};
pub(crate) use search::{Installation, own_path, prepare, prepare_default};

pub fn facts() -> TargetFacts {
    #[cfg(unix)]
    let (user, uid, home, distro) = linux::identity();
    #[cfg(windows)]
    let (user, uid, home, distro) = (env::var("USERNAME").unwrap_or_default(), None, env::var("USERPROFILE").unwrap_or_default(), None);
    TargetFacts { os: env::consts::OS.into(), registration: None, distro, user, uid, home, helper_version: env!("CARGO_PKG_VERSION").into() }
}

pub(crate) fn launcher<'a>(launch: &'a Launch, executable: &'a str) -> &'a str {
    #[cfg(windows)]
    if let Some(entry) = match &launch.program {
        Program::Named(name) if name == "qwen" || name == "qwen.exe" => Some("node_modules/@qwen-code/qwen-code/cli-entry.js"),
        Program::Named(name) if name == "kimi" || name == "kimi.exe" => Some("node_modules/@moonshot-ai/kimi-code/dist/main.mjs"),
        _ => None,
    } {
        let node = Path::new(executable).file_name().is_some_and(|s| s.eq_ignore_ascii_case("node.exe"));
        if let Some(script) = launch.args.first().filter(|arg| node && Path::new(arg).is_absolute() && Path::new(arg).ends_with(entry)) {
            return script;
        }
    }
    if matches!(&launch.program, Program::Named(name) if name == "zcode" || name == "zcode.exe") {
        if let Some(script) = launch.args.first().filter(|arg| Path::new(arg).is_absolute() && discovery::zcode_script(Path::new(arg))) {
            return script;
        }
    }
    executable
}

pub(crate) fn prepare_profile(launch: &Launch) -> Result<(), HostError> {
    let Program::Named(name) = &launch.program else { return Ok(()) };
    let variable = match name.as_str() {
        "codex" => "CODEX_HOME",
        "claude" => "CLAUDE_CONFIG_DIR",
        "zcode" => "ZCODE_DATA_BASE_DIR",
        _ => return Ok(()),
    };
    let Some((_, Some(folder))) = launch.env.iter().rev().find(|(k, _)| k == variable) else { return Ok(()) };
    let home = PathBuf::from(facts().home);
    let root = home.join(".syntra/profiles");
    let Some(id) = Path::new(folder).file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix(name)).and_then(|s| s.strip_prefix('-')) else { return Ok(()) };
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || Path::new(folder).parent() != Some(root.as_path()) {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    #[cfg(windows)]
    builder.recursive(false);
    for path in [home.join(".syntra"), root, PathBuf::from(folder)] {
        if let Err(error) = builder.create(&path) {
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error.into());
            }
        }
        let info = path.symlink_metadata()?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            info.file_attributes() & 0x400 != 0
        };
        #[cfg(unix)]
        let link = info.is_symlink();
        if link || !info.is_dir() {
            return Err(HostError::new(HostErrorKind::PermissionDenied, "profile directory unavailable"));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn winget_installer() -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Microsoft/WindowsApps/winget.exe");
    (path.is_absolute() && path.is_file()).then_some(path)
}

pub(crate) fn install_tools(name: &str, path: Option<String>) -> InstallTools {
    let Ok(Installation { launch, dirs, .. }) = Installation::new(name, path, false) else { return InstallTools::default() };
    #[cfg(windows)]
    {
        let _ = launch;
        let has = |name: &str| dirs.iter().any(|dir| dir.join(name).is_file());
        InstallTools { npm: has("npm.exe") || has("npm.cmd") && has("node.exe"), winget: winget_installer().is_some() }
    }
    #[cfg(unix)]
    {
        InstallTools { npm: find("npm", &dirs, Path::new(&launch.cwd), 0).is_ok(), winget: false }
    }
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
        "zcode" | "zcode.exe" => "zcode not found on PATH",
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
            if let Some(exe) = winget_binary("codex", base) {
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
        let mut buf = [0 as libc::c_char; 16384];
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

    pub(super) fn login_path() -> Option<String> {
        let (_, _, home, shell) = account();
        let home = env::var("HOME").unwrap_or(home);
        let launch = Launch { program: Program::Path(shell.clone()), args: vec!["-lc".into(), r#"printf '\n%s\n' "$PATH""#.into()], env: Vec::new(), cwd: home };
        crate::process::capture(&shell, &launch, MAX_CHUNK, Duration::from_secs(2), &AtomicBool::new(false)).ok().filter(|(_, t)| !*t).and_then(|(b, _)| String::from_utf8(b).ok()).and_then(|s| s.lines().next_back().filter(|s| !s.is_empty()).map(str::to_owned))
    }

    pub(super) fn nvm_bin(home: &Path, name: &str) -> Option<PathBuf> {
        let versions = std::fs::read_dir(home.join(".nvm/versions/node")).ok()?;
        let mut only = None;
        let mut found = None;
        let mut count = 0;
        for (index, version) in versions.enumerate() {
            if index >= 128 {
                return None;
            }
            let version = version.ok()?;
            let bin = version.path().join("bin");
            if !version.file_name().as_encoded_bytes().starts_with(b"v") || !bin.join("node").is_file() {
                continue;
            }
            if bin.join(name).is_file() && found.replace(bin.clone()).is_some() {
                return None;
            }
            only = Some(bin);
            count += 1;
        }
        found.or(only.filter(|_| count == 1))
    }

    fn wsl() -> bool {
        static WSL: OnceLock<bool> = OnceLock::new();
        *WSL.get_or_init(|| env::var_os("WSL_DISTRO_NAME").is_some() || std::fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|s| s.to_ascii_lowercase().contains("microsoft")))
    }

    pub(super) fn foreign_script(path: &Path) -> bool {
        wsl() && path.canonicalize().is_ok_and(|p| foreign(&p, &[], true))
    }

    fn foreign(path: &Path, bytes: &[u8], wsl: bool) -> bool {
        if bytes.starts_with(b"MZ") {
            return true;
        }
        if !wsl || bytes.starts_with(b"\x7fELF") {
            return false;
        }
        path.strip_prefix("/mnt").ok().and_then(|p| p.components().next()).is_some_and(|s| s.as_os_str().len() == 1) || bytes.starts_with(b"#!") && path.with_added_extension("cmd").is_file()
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
        if foreign(&path, &bytes, wsl()) {
            return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
        }
        if let Some(script) = bytes.strip_prefix(b"#!") {
            let text = String::from_utf8_lossy(script);
            let mut lines = text.lines();
            let mut header = lines.next().unwrap_or_default().split_whitespace();
            let mut shell = false;
            if let Some(interpreter) = header.next() {
                check(&cwd.join(interpreter), dirs, cwd, depth + 1)?;
                let mut program = interpreter;
                if interpreter.ends_with("/env") {
                    if let Some(name) = header.find(|s| !s.starts_with('-') && !s.contains('=')) {
                        find(name, dirs, cwd, depth + 1)?;
                        program = name;
                    }
                }
                shell = matches!(program.rsplit('/').next(), Some("sh" | "bash" | "dash" | "zsh" | "ksh"));
            }
            if shell {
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
            }
        } else if !bytes.starts_with(b"\x7fELF") {
            return Err(HostError::new(HostErrorKind::Unsupported, "expected ELF or interpreter directive"));
        }
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        Ok(path)
    }

    #[cfg(test)]
    mod tests;
}

#[cfg(windows)]
fn winget_package(name: &str) -> Option<(&'static str, &'static [&'static str])> {
    let arm = cfg!(target_arch = "aarch64");
    Some(match name {
        "codex" if arm => ("openai.codex_", &["codex-aarch64-pc-windows-msvc.exe"]),
        "codex" => ("openai.codex_", &["codex-x86_64-pc-windows-msvc.exe"]),
        "kimi" if arm => ("moonshotai.kimicodecli_", &["kimi.exe", "kimi-code-win32-arm64.exe"]),
        "kimi" => ("moonshotai.kimicodecli_", &["kimi.exe", "kimi-code-win32-x64.exe"]),
        _ => return None,
    })
}

#[cfg(windows)]
pub(crate) fn winget_owns(name: &str, exe: &Path) -> bool {
    exe.canonicalize().is_ok_and(|exe| exe.parent().and_then(|dir| winget_binary(name, dir)) == Some(exe))
}

#[cfg(windows)]
fn winget_binary(name: &str, dir: &Path) -> Option<PathBuf> {
    let (prefix, files) = winget_package(name)?;
    let dir = dir.canonicalize().ok()?;
    let package = dir.file_name()?.to_str()?.to_ascii_lowercase();
    let suffix = package.strip_prefix(prefix)?.strip_prefix("microsoft.winget.source_")?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) || !dir.parent()?.ends_with("WinGet/Packages") {
        return None;
    }
    let exe = files.iter().map(|file| dir.join(file)).find(|exe| exe.is_file())?;
    (exe.canonicalize().ok()?.parent() == Some(&dir)).then_some(exe)
}

#[cfg(windows)]
fn winget(name: &str, local: &Path, cwd: &Path) -> Option<PathBuf> {
    let (prefix, _) = winget_package(name)?;
    if !local.is_absolute() {
        return None;
    }
    let root = local.join("Microsoft/WinGet");
    let cwd = cwd.canonicalize().ok()?;
    let link = root.join("Links").join(format!("{name}.exe"));
    if link.is_file() && link.canonicalize().is_ok_and(|p| p.parent() != Some(&cwd)) {
        return Some(link);
    }
    let mut candidates = std::fs::read_dir(root.join("Packages"))
        .ok()?
        .take(512)
        .filter_map(Result::ok)
        .filter(|p| p.file_type().is_ok_and(|t| t.is_dir()) && p.file_name().to_string_lossy().to_ascii_lowercase().starts_with(prefix))
        .filter_map(|p| winget_binary(name, &p.path()))
        .filter(|p| p.parent() != Some(&cwd));
    let path = candidates.next()?;
    candidates.next().is_none().then_some(path)
}
#[cfg(all(test, windows))]
mod tests;
