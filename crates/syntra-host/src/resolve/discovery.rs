use super::*;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use syntra_core::event::ProviderKind;

const MAX_DIRS: usize = 384;
const MAX_CHECKS: usize = 5;

#[derive(Default)]
struct Sources {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    desktop: bool,
    #[cfg(windows)]
    gui: Vec<PathBuf>,
}

impl Sources {
    fn new(name: &str, path: &str, home: &Path, cwd: &Path, default_search: bool) -> Self {
        let mut sources = Self::default();
        sources.dirs.extend(env::split_paths(path).take(128));
        if default_search {
            let system = env::var_os("SYNTRA_ISOLATED_DISCOVERY").is_none();
            sources.dirs.extend([".local/bin", ".cargo/bin", ".bun/bin", ".volta/bin"].map(|p| home.join(p)));
            let vendor = match name {
                "opencode" => Some(".opencode/bin"),
                "grok" => Some(".grok/bin"),
                "mimo" => Some(".mimocode/bin"),
                "mcode" => Some(".minimax-code/bin"),
                _ => None,
            };
            if let Some(vendor) = vendor {
                sources.dirs.push(home.join(vendor));
            }
            if name == "mcode" {
                sources.dirs.push(home.join(".minimax-code"));
            }
            if let Some(configured) = match name {
                "grok" => env::var_os("GROK_HOME").map(|p| PathBuf::from(p).join("bin")),
                "mimo" => env::var_os("MIMOCODE_INSTALL_DIR").map(PathBuf::from),
                "mcode" => env::var_os("MCODE_INSTALL_DIR").map(|p| PathBuf::from(p).join("bin")),
                _ => None,
            } {
                sources.dirs.insert(0, configured);
            }
            #[cfg(windows)]
            sources.windows(name, cwd, system);
            #[cfg(unix)]
            {
                let _ = cwd;
                sources.dirs.extend([".npm-global/bin", ".local/share/pnpm", ".local/share/mise/shims"].map(|p| home.join(p)));
                if system {
                    sources.dirs.extend(["/usr/local/bin", "/usr/bin", "/home/linuxbrew/.linuxbrew/bin", "/snap/bin"].map(PathBuf::from));
                    if name == "claude" {
                        sources.desktop = Path::new("/usr/share/applications/claude-desktop.desktop").is_file() || Path::new("/opt/Claude/claude-desktop").is_file();
                    }
                }
            }
        }
        sources
    }

    #[cfg(windows)]
    fn desktop_path(&mut self, path: PathBuf) {
        if path.is_file() {
            self.desktop = true;
            if let Ok(actual) = path.canonicalize() {
                self.gui.push(actual);
            }
        }
    }

    #[cfg(windows)]
    fn windows(&mut self, name: &str, cwd: &Path, system: bool) {
        if system {
            registry::locations(name, &mut self.dirs, &mut self.files);
        }
        if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            self.dirs.extend(["Microsoft/WinGet/Links", "Microsoft/WindowsApps", "pnpm", "Volta/bin"].map(|p| local.join(p)));
            match name {
                "codex" => {
                    self.dirs.push(local.join("Programs/OpenAI/Codex/bin"));
                    for p in ["Programs/OpenAI/Codex/Codex.exe", "Programs/Codex/Codex.exe", "Microsoft/WindowsApps/chatgpt-desktop.exe"] {
                        self.desktop_path(local.join(p));
                    }
                    self.files.extend(winget(&local, cwd));
                }
                "claude" => {
                    for p in ["AnthropicClaude/Claude.exe", "Programs/Claude/Claude.exe", "Claude/Claude.exe", "Microsoft/WindowsApps/claude-desktop.exe"] {
                        self.desktop_path(local.join(p));
                    }
                }
                "agy" => self.dirs.push(local.join("agy/bin")),
                "muse" => self.dirs.push(local.join("Programs/muse")),
                _ => {}
            }
        }
        if let Some(roaming) = env::var_os("APPDATA") {
            self.dirs.push(PathBuf::from(roaming).join("npm"));
        }
        if !system {
            return;
        }
        for base in ["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(env::var_os).map(PathBuf::from) {
            self.dirs.extend(["nodejs", "WinGet/Links"].map(|p| base.join(p)));
            match name {
                "codex" => self.dirs.push(base.join("OpenAI/Codex/bin")),
                "claude" => {
                    self.dirs.push(base.join("Anthropic/Claude Code/bin"));
                    self.desktop_path(base.join("Claude/Claude.exe"));
                }
                _ => {}
            }
        }
        if let Some(data) = env::var_os("ProgramData") {
            self.dirs.push(PathBuf::from(data).join("chocolatey/bin"));
        }
        if let Some(home) = env::var_os("USERPROFILE") {
            self.dirs.push(PathBuf::from(home).join("scoop/shims"));
        }
        match name {
            "codex" => {
                if let Some(package) = registry::package("OpenAI.Codex_2p2nqsd0c76g0") {
                    self.desktop = true;
                    self.desktop_path(package.join("app/ChatGPT.exe"));
                    self.desktop_path(package.join("app/Codex.exe"));
                    self.files.push(package.join("app/resources/codex.exe"));
                }
            }
            "claude" => {
                if let Some(package) = registry::package("Claude_pzs8sxrjxfjjc") {
                    self.desktop = true;
                    self.desktop_path(package.join("app/Claude.exe"));
                }
            }
            _ => {}
        }
    }

    fn missing(&self, name: &str) -> HostError {
        let reason = match (self.desktop, name) {
            (true, "claude") => "claude desktop only",
            (true, "codex") => "codex desktop only",
            (_, "claude") => "claude not found on PATH",
            (_, "codex") => "codex not found on PATH",
            _ => "program not found on PATH",
        };
        HostError::new(HostErrorKind::NotFound, reason)
    }
}

pub(crate) fn inventory(name: &str, home: &str) -> syntra_core::maintenance::Inventory {
    let home = Path::new(home);
    let sources = Sources::new(name, &agent_path(), home, home, true);
    let mut locations = Vec::new();
    let scope = Scope { project: home.canonicalize().unwrap_or_default(), home: home.canonicalize().unwrap_or_default() };
    for path in sources.files.into_iter().chain(sources.dirs.into_iter().filter(|dir| scope.allows(dir)).map(|d| d.join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }))).filter(|p| Scope::safe_path(p)).take(MAX_DIRS) {
        let path = if cfg!(windows) && !path.is_file() && path.with_extension("cmd").is_file() { path.with_extension("cmd") } else { path };
        let found = path.is_file();
        let text = path.to_string_lossy();
        if text.len() <= 512 && !text.chars().any(char::is_control) && !locations.iter().any(|(s, _): &(String, bool)| s == &text) {
            locations.push((text.into_owned(), found));
        }
    }
    locations.sort_by_key(|(_, found)| !found);
    locations.truncate(64);
    syntra_core::maintenance::Inventory { desktop: sources.desktop, locations, commands: Vec::new() }
}

struct Scope {
    project: PathBuf,
    home: PathBuf,
}

impl Scope {
    fn safe_path(path: &Path) -> bool {
        #[cfg(windows)]
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))) {
            return false;
        }
        path.is_absolute() && !path.ancestors().any(|p| p.ends_with("node_modules/.bin"))
    }

    fn allows(&self, path: &Path) -> bool {
        Self::safe_path(path) && path.canonicalize().is_ok_and(|p| !p.starts_with(&self.project) || self.project == self.home && p != self.project && !p.starts_with(self.home.join("node_modules")))
    }
}

fn incompatible() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "incompatible provider executable")
}

fn override_error() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "invalid provider override")
}

#[cfg(windows)]
pub(super) fn console(file: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let read = || -> io::Result<bool> {
        let mut file = std::fs::File::open(file)?;
        let mut header = [0; 64];
        file.read_exact(&mut header)?;
        let offset = u32::from_le_bytes([header[60], header[61], header[62], header[63]]);
        if &header[..2] != b"MZ" || !(64..=1024 * 1024).contains(&offset) {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(u64::from(offset)))?;
        let mut pe = [0; 94];
        file.read_exact(&mut pe)?;
        Ok(&pe[..4] == b"PE\0\0" && matches!(u16::from_le_bytes([pe[24], pe[25]]), 0x10b | 0x20b) && u16::from_le_bytes([pe[92], pe[93]]) == 3)
    };
    read().unwrap_or(false)
}

#[cfg(windows)]
fn script(name: &str, file: &Path, scope: &Scope) -> Option<PathBuf> {
    let dir = file.parent()?;
    let package = match name {
        "qwen" => "@qwen-code/qwen-code",
        "kimi" => "@moonshot-ai/kimi-code",
        "opencode" => "@opencode/cli",
        "mcode" => "@minimax-ai/code",
        _ => return None,
    };
    let root = dir.join("node_modules").join(package);
    let mut shim = String::new();
    std::fs::File::open(file).ok()?.take(8192).read_to_string(&mut shim).ok()?;
    let shim = shim.replace('\\', "/");
    let entry = if let Ok(manifest) = std::fs::File::open(root.join("package.json")) {
        let meta: serde_json::Value = serde_json::from_reader(manifest.take(MAX_CHUNK as u64)).ok()?;
        if meta["name"] != package {
            return None;
        }
        let bin = &meta["bin"];
        bin[name].as_str().or_else(|| bin.as_str())?.trim_start_matches("./").to_owned()
    } else {
        match name {
            "qwen" => "cli-entry.js".into(),
            "kimi" => "dist/main.mjs".into(),
            _ => return None,
        }
    };
    if entry.contains([':', '\\']) || entry.split('/').any(|p| matches!(p, ".." | "." | "")) || !entry.ends_with(".js") && !entry.ends_with(".mjs") && !entry.ends_with(".cjs") {
        return None;
    }
    let script = root.join(&entry);
    (shim.contains(&format!("node_modules/{package}/{entry}")) && script.is_file() && scope.allows(&script) && script.canonicalize().ok()?.starts_with(root.canonicalize().ok()?)).then_some(script)
}

struct Search<'a> {
    name: &'a str,
    scope: Scope,
    cwd: &'a Path,
    dirs: Vec<PathBuf>,
    path: String,
    deadline: Instant,
    probes: usize,
}

impl Search<'_> {
    fn candidate(&mut self, file: &Path, args: &mut Vec<String>) -> Result<String, HostError> {
        if !self.scope.allows(file) {
            return Err(incompatible());
        }
        #[cfg(windows)]
        let script = file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cmd")).then(|| script(self.name, file, &self.scope)).flatten();
        #[cfg(unix)]
        let script: Option<PathBuf> = None;
        let exe = if script.is_some() {
            let local = file.with_file_name("node.exe");
            if local.is_file() {
                local
            } else {
                find("node.exe", &self.dirs, self.cwd, 0)?
            }
        } else {
            check(file, &self.dirs, self.cwd, 0)?
        };
        if !self.scope.allows(&exe) {
            return Err(incompatible());
        }
        #[cfg(windows)]
        if !console(&exe) {
            return Err(incompatible());
        }
        let executable = exe.into_os_string().into_string().map_err(|_| incompatible())?;
        let provider = match self.name {
            "claude" => Some(ProviderKind::Claude),
            "codex" => Some(ProviderKind::Codex),
            _ => None,
        };
        if let Some(provider) = provider {
            self.probes += 1;
            let probe = Launch { program: Program::Path(executable.clone()), args: vec!["--version".into()], cwd: self.scope.home.to_string_lossy().into_owned(), env: vec![("PATH".into(), Some(self.path.clone())), ("DISABLE_UPDATES".into(), Some("1".into()))] };
            let timeout = self.deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(3));
            let version = crate::process::isolated(&executable, &probe, 1024, timeout, &AtomicBool::new(false)).ok().and_then(|bytes| crate::requests::parse_version(provider, &bytes));
            if version.is_none() {
                return Err(incompatible());
            }
        }
        if let Some(script) = script {
            args.insert(0, script.into_os_string().into_string().map_err(|_| incompatible())?);
        }
        Ok(executable)
    }
}

pub(super) fn resolve(name: &str, cwd: &Path, path: &str, default_search: bool, envs: &mut Vec<(String, Option<String>)>, args: &mut Vec<String>) -> Result<String, HostError> {
    let home = PathBuf::from(facts().home);
    if !home.is_absolute() {
        return Err(HostError::new(HostErrorKind::Unsupported, "invalid home folder"));
    }
    let scope = Scope { project: cwd.canonicalize()?, home: home.canonicalize()? };
    let key = format!("SYNTRA_{}_PATH", name.to_ascii_uppercase().replace('-', "_"));
    let explicit =
        envs.iter().rev().find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case(&key) } else { k == &key }).map_or_else(|| env::var_os(key).filter(|_| env::var_os("SYNTRA_ISOLATED_DISCOVERY").is_none()).map(PathBuf::from), |(_, v)| v.as_ref().map(PathBuf::from));
    let mut sources = Sources::new(name, path, &home, cwd, default_search && explicit.is_none());
    let mut dirs = Vec::new();
    for dir in sources.dirs.drain(..).take(MAX_DIRS) {
        if !dirs.contains(&dir) && scope.allows(&dir) && dir.is_dir() {
            dirs.push(dir);
        }
    }
    let filtered = env::join_paths(&dirs).ok().and_then(|v| v.into_string().ok()).ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "invalid agent path"))?;
    envs.retain(|(k, _)| if cfg!(windows) { !k.eq_ignore_ascii_case("PATH") } else { k != "PATH" });
    envs.push(("PATH".into(), Some(filtered.clone())));
    let mut search = Search { name, scope, cwd, dirs, path: filtered, deadline: Instant::now() + Duration::from_secs(7), probes: 0 };
    if let Some(file) = explicit {
        return search.candidate(&file, args).map_err(|_| override_error());
    }
    let mut error = None;
    let mut candidates = Vec::new();
    for dir in &search.dirs {
        #[cfg(windows)]
        candidates.extend([dir.join(format!("{name}.exe")), dir.join(format!("{name}.cmd"))]);
        #[cfg(unix)]
        candidates.push(dir.join(name));
    }
    candidates.append(&mut sources.files);
    for file in candidates {
        if search.probes >= MAX_CHECKS || Instant::now() >= search.deadline {
            break;
        }
        if !Scope::safe_path(&file) || !file.is_file() {
            continue;
        }
        #[cfg(windows)]
        if !sources.gui.is_empty() && file.canonicalize().is_ok_and(|p| sources.gui.contains(&p)) {
            continue;
        }
        match search.candidate(&file, args) {
            Ok(exe) => return Ok(exe),
            Err(e) if error.as_ref().is_none_or(|old: &HostError| old.kind == HostErrorKind::ForeignExecutable) => error = Some(e),
            Err(_) => {}
        }
    }
    #[cfg(unix)]
    if error.is_none() && search.dirs.iter().any(|dir| ["exe", "cmd"].iter().any(|suffix| dir.join(format!("{name}.{suffix}")).is_file())) {
        return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
    }
    Err(error.unwrap_or_else(|| sources.missing(name)))
}
