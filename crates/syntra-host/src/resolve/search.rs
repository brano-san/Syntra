use super::*;
use super::discovery::{Places, Search};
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

pub(crate) fn agent_path() -> String {
    let path = PATHS.get(true, search_path).0.value;
    #[cfg(unix)]
    let path = with_local(&path, &linux::home());
    path
}

#[cfg(windows)]
fn search_path() -> Option<String> {
    env::var("PATH").ok()
}
#[cfg(unix)]
use linux::login_path as search_path;

#[cfg(unix)]
fn with_local(path: &str, home: &Path) -> String {
    let local = home.join(".local/bin");
    if env::split_paths(path).any(|p| p == local) {
        return path.into();
    }
    if path.is_empty() {
        return local.to_string_lossy().into_owned();
    }
    format!("{}:{path}", local.display())
}

pub(crate) fn prepare(launch: &mut Launch) -> Result<String, HostError> {
    prepare_default(launch, false)
}

pub(crate) fn prepare_default(launch: &mut Launch, refresh: bool) -> Result<String, HostError> {
    prepare_with(launch, &PATHS, refresh, search_path, &Places::current())
}

pub(super) fn prepare_with(launch: &mut Launch, cache: &SearchPaths, refresh: bool, read: impl Fn() -> Option<String>, places: &Places) -> Result<String, HostError> {
    let cwd = std::path::absolute(&launch.cwd)?;
    if !cwd.is_dir() {
        return Err(HostError::new(HostErrorKind::NotFound, "working folder unavailable"));
    }
    launch.cwd = cwd.to_string_lossy().into_owned();
    if launch.env.iter().any(|(k, _)| k.is_empty() || k.contains(['=', '\0'])) {
        return Err(HostError::new(HostErrorKind::Io, "invalid environment key"));
    }
    let provider = match &launch.program {
        Program::Named(name) => Some(name.strip_suffix(".exe").unwrap_or(name)).filter(|n| matches!(*n, "codex" | "claude") || syntra_core::event::AcpAgent::ALL.iter().any(|a| a.program() == *n)).map(str::to_owned),
        Program::Path(_) => None,
    };
    if let Some(name) = provider {
        return prepare_provider(&name, &cwd, launch, cache, refresh, read, places);
    }
    let path = match launch.env.iter().rev().find(|(k, _)| is_path(k)) {
        Some((_, value)) => value.clone().unwrap_or_default(),
        None => {
            #[cfg(windows)]
            let path = env::var("PATH").unwrap_or_default();
            #[cfg(unix)]
            let path = with_local(&cache.get(false, &read).0.value, &places.home);
            launch.env.push(("PATH".into(), Some(path.clone())));
            path
        }
    };
    let dirs: Vec<_> = if path.is_empty() { Vec::new() } else { env::split_paths(&path).map(|p| if p.is_absolute() { p } else { cwd.join(p) }).collect() };
    let file = match &launch.program {
        Program::Path(p) => check(&cwd.join(p), &dirs, &cwd, 0)?,
        Program::Named(name) => find(name, &dirs, &cwd, 0)?,
    };
    file.into_os_string().into_string().map_err(|_| HostError::new(HostErrorKind::Unsupported, "non-Unicode executable path"))
}

fn is_path(key: &str) -> bool {
    if cfg!(windows) {
        key.eq_ignore_ascii_case("PATH")
    } else {
        key == "PATH"
    }
}

fn prepare_provider(name: &str, cwd: &Path, launch: &mut Launch, cache: &SearchPaths, refresh: bool, read: impl Fn() -> Option<String>, places: &Places) -> Result<String, HostError> {
    let strict = env::var_os("SYNTRA_PATH_ONLY").is_some();
    let override_path = launch.env.iter().rev().find(|(k, _)| is_path(k)).map(|(_, value)| value.clone().unwrap_or_default()).or_else(|| strict.then(|| env::var("PATH").unwrap_or_default()));
    let explicit = discovery::explicit(name, &launch.env, places.system && !strict);
    let default_search = override_path.is_none() && explicit.is_none();
    let (mut path, mut fresh) = match override_path {
        Some(value) => (CachedPath { value, fallback: false }, true),
        None => cache.get(refresh, &read),
    };
    let previous = if default_search { cache.selected.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned() } else { None };
    let mut selected = previous.as_ref().filter(|s| !refresh || !s.fallback && s.launcher.is_file()).map(|s| s.launcher.clone());
    loop {
        #[cfg(unix)]
        if default_search {
            path.value = with_local(&path.value, &places.home);
        }
        let mut search = Search::new(name, cwd, &path.value, default_search, places)?;
        launch.env.retain(|(k, _)| !is_path(k));
        launch.env.push(("PATH".into(), Some(search.path.clone())));
        if let Some(file) = &explicit {
            return search.candidate(file, true, &mut launch.args).map_err(|_| discovery::override_error());
        }
        let result = match &selected {
            Some(file) if !file.is_file() || !search.trusts(file) => Err(search.missing()),
            Some(file) => match search.candidate(file, refresh, &mut launch.args) {
                Err(_) if refresh => {
                    selected = None;
                    search.find(&mut launch.args)
                }
                result => result.map(|exe| (exe, file.clone())),
            },
            None => search.find(&mut launch.args),
        };
        match result {
            Ok((file, launcher)) => {
                if default_search {
                    let mut choices = cache.selected.lock().unwrap_or_else(|e| e.into_inner());
                    let current = choices.get(name);
                    if selected.is_none() && current == previous.as_ref() {
                        choices.insert(name.into(), Selection { launcher, fallback: path.fallback });
                    } else if current.is_none_or(|s| s.launcher != launcher) {
                        return Err(HostError::new(HostErrorKind::NotFound, "CLI selection changed"));
                    }
                }
                return Ok(file);
            }
            Err(error) if !fresh && default_search && matches!(error.kind, HostErrorKind::NotFound | HostErrorKind::ForeignExecutable) => {
                (path, fresh) = cache.get(true, &read);
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
