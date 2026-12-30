use super::*;
use std::sync::{LazyLock, Mutex};

#[derive(Default)]
pub(super) struct SearchPaths {
    path: Mutex<Option<CachedPath>>,
    selected: Mutex<std::collections::HashMap<String, Selection>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CachedPath {
    value: String,
    fallback: bool,
}

#[derive(Clone, Eq, PartialEq)]
struct Selection {
    launcher: PathBuf,
    fallback: bool,
}

static PATHS: LazyLock<SearchPaths> = LazyLock::new(SearchPaths::default);

impl SearchPaths {
    fn get(&self, refresh: bool, read: impl FnOnce() -> Option<String>) -> (CachedPath, bool) {
        let mut path = self.path.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = path.as_ref() {
            if !refresh {
                return (cached.clone(), false);
            }
            let previous = cached.clone();
            drop(path);
            let updated = read().map(|value| CachedPath { value, fallback: false });
            let mut path = self.path.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(updated) = updated {
                *path = Some(updated);
            }
            return (path.clone().unwrap_or(previous), true);
        }
        let value = read();
        let fallback = value.is_none();
        let value = value.unwrap_or_else(|| env::var("PATH").unwrap_or_else(|_| if cfg!(windows) { String::new() } else { "/usr/bin:/bin".into() }));
        let initial = CachedPath { value, fallback };
        *path = Some(initial.clone());
        (initial, true)
    }
}

pub(crate) fn prepare(launch: &mut Launch) -> Result<String, HostError> {
    prepare_default(launch, false)
}

pub(crate) fn prepare_default(launch: &mut Launch, refresh: bool) -> Result<String, HostError> {
    #[cfg(windows)]
    {
        prepare_with(launch, &PATHS, refresh, windows_path, env::var_os("USERPROFILE").map(PathBuf::from))
    }
    #[cfg(unix)]
    prepare_with(launch, &PATHS, refresh, linux::login_path, Some(linux::home()))
}

pub(super) fn prepare_with(launch: &mut Launch, cache: &SearchPaths, refresh: bool, read: impl Fn() -> Option<String>, profile: Option<PathBuf>) -> Result<String, HostError> {
    let cwd = std::path::absolute(&launch.cwd)?;
    if !cwd.is_dir() {
        return Err(HostError::new(HostErrorKind::NotFound, "working folder unavailable"));
    }
    launch.cwd = cwd.to_string_lossy().into_owned();
    if launch.env.iter().any(|(k, _)| k.is_empty() || k.contains(['=', '\0'])) {
        return Err(HostError::new(HostErrorKind::Io, "invalid environment key"));
    }
    let provider = match &launch.program {
        Program::Named(name) if matches!(name.as_str(), "codex" | "codex.exe" | "claude" | "claude.exe") || syntra_core::event::AcpAgent::ALL.iter().any(|a| a.program() == name) => Some(name.as_str()),
        _ => None,
    };
    let is_path = |key: &str| if cfg!(windows) { key.eq_ignore_ascii_case("PATH") } else { key == "PATH" };
    if provider.is_some() && env::var_os("SYNTRA_PATH_ONLY").is_some() && !launch.env.iter().any(|(k, _)| is_path(k)) {
        launch.env.push(("PATH".into(), env::var("PATH").ok()));
    }
    let override_path = launch.env.iter().rev().find(|(k, _)| is_path(k));
    let default_provider = provider.filter(|_| override_path.is_none());
    #[cfg(unix)]
    let default_search = override_path.is_none();
    let (mut path, mut fresh) = match override_path {
        Some((_, value)) => (CachedPath { value: value.clone().unwrap_or_default(), fallback: false }, true),
        #[cfg(windows)]
        None if provider.is_none() => (CachedPath { value: env::var("PATH").unwrap_or_default(), fallback: false }, true),
        None => cache.get(refresh && provider.is_some(), &read),
    };
    let project = provider.map(|_| cwd.canonicalize()).transpose()?;
    let previous = default_provider.and_then(|name| cache.selected.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned());
    let selected = previous.as_ref().filter(|s| !refresh || !s.fallback && s.launcher.is_file()).map(|s| s.launcher.as_path());
    loop {
        let mut dirs: Vec<_> = if path.value.is_empty() { Vec::new() } else { env::split_paths(&path.value).collect() };
        #[cfg(unix)]
        if let Some(home) = profile.as_deref().filter(|_| default_search) {
            let local = home.join(".local/bin");
            if !dirs.contains(&local) {
                dirs.insert(0, local);
            }
            if let Some(bin) = default_provider.and_then(|name| linux::nvm_bin(home, name)).filter(|bin| !dirs.contains(bin)) {
                dirs.push(bin);
            }
        }
        if let Some(project) = &project {
            dirs.retain(|p| trusted_directory(p, project, profile.as_deref()));
        }
        if project.is_some() || !launch.env.iter().any(|(k, _)| is_path(k)) {
            let filtered = env::join_paths(&dirs).ok().and_then(|v| v.into_string().ok()).ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "invalid search path"))?;
            launch.env.retain(|(k, _)| !is_path(k));
            launch.env.push(("PATH".into(), Some(filtered)));
        }
        for dir in &mut dirs {
            if dir.is_relative() {
                *dir = cwd.join(&*dir);
            }
        }
        let result = match &launch.program {
            Program::Path(p) => check(&cwd.join(p), &dirs, &cwd, 0).map(|file| (file, cwd.join(p))),
            #[cfg(windows)]
            Program::Named(name) if matches!(name.as_str(), "qwen" | "kimi") => npm_cli(name, &dirs, &cwd, &mut launch.args, selected),
            Program::Named(name) => {
                let project = project.as_deref().filter(|_| default_provider.is_some());
                named(name, &dirs, &cwd, project, selected, profile.as_deref())
            }
        };
        match result {
            Ok((file, launcher)) => {
                if let Some(name) = default_provider {
                    let mut choices = cache.selected.lock().unwrap_or_else(|e| e.into_inner());
                    let current = choices.get(name);
                    if selected.is_none() && current == previous.as_ref() {
                        choices.insert(name.into(), Selection { launcher, fallback: path.fallback });
                    } else if current.is_none_or(|s| s.launcher != launcher) {
                        return Err(HostError::new(HostErrorKind::NotFound, "CLI selection changed"));
                    }
                }
                return file.into_os_string().into_string().map_err(|_| HostError::new(HostErrorKind::Unsupported, "non-Unicode executable path"));
            }
            Err(error) if !fresh && default_provider.is_some() && matches!(error.kind, HostErrorKind::NotFound | HostErrorKind::ForeignExecutable) => {
                (path, fresh) = cache.get(true, &read);
            }
            Err(error) => return Err(error),
        }
    }
}

fn named(name: &str, dirs: &[PathBuf], cwd: &Path, project: Option<&Path>, selected: Option<&Path>, profile: Option<&Path>) -> Result<(PathBuf, PathBuf), HostError> {
    let trusted = |file: &Path| file.parent().zip(project).is_some_and(|(dir, project)| trusted_directory(dir, project, profile));
    if let Some(launcher) = selected {
        if trusted(launcher) && launcher.is_file() {
            return check(launcher, dirs, cwd, 0).map(|file| (file, launcher.to_owned()));
        }
        return find_entry(name, &[], cwd, 0);
    }
    let result = find_entry(name, dirs, cwd, 0);
    #[cfg(windows)]
    let result = result.or_else(|error| {
        let fallback = match name {
            "codex" if project.is_some() => env::var_os("LOCALAPPDATA").and_then(|root| winget(&PathBuf::from(root), cwd)),
            "claude" | "claude.exe" if project.is_some() => profile.map(|p| p.join(".local/bin/claude.exe")),
            _ => None,
        };
        let Some(file) = fallback.filter(|f| trusted(f)) else { return Err(error) };
        check(&file, dirs, cwd, 0).map(|exe| (exe, file)).map_err(|_| error)
    });
    result
}

#[cfg(test)]
mod tests;
