use super::*;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use syntra_core::event::{AcpAgent, ProviderKind};

const MAX_DIRS: usize = 384;
const MAX_CHECKS: usize = 5;
pub(crate) const KIMI_MANUAL_UPDATES: &str = "KIMI_CODE_NO_AUTO_UPDATE";

pub(super) struct Places {
    pub home: PathBuf,
    #[cfg(windows)]
    pub local: Option<PathBuf>,
    #[cfg(windows)]
    pub roaming: Option<PathBuf>,
    pub system: bool,
    pub usable: fn(&Probe) -> Result<(), &'static str>,
}

impl Places {
    pub fn current() -> Self {
        #[cfg(windows)]
        let folder = |name| env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        Self {
            home: facts().home.into(),
            #[cfg(windows)]
            local: folder("LOCALAPPDATA"),
            #[cfg(windows)]
            roaming: folder("APPDATA"),
            system: env::var_os("SYNTRA_ISOLATED_DISCOVERY").is_none(),
            usable: responds,
        }
    }
}

pub(super) struct Probe<'a> {
    pub provider: Option<ProviderKind>,
    pub executable: &'a str,
    pub script: Option<&'a Path>,
    pub path: &'a str,
    pub home: &'a Path,
    pub timeout: Duration,
}

const INCOMPATIBLE: &str = "incompatible provider executable";
pub(crate) const KIMI_LEGACY: &str = "kimi legacy";

fn rejection(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Acp(AcpAgent::OpenCode) => "opencode probe",
        ProviderKind::Qwen => "qwen incompatible",
        ProviderKind::Kimi => "kimi incompatible",
        ProviderKind::ZCode => "zcode incompatible",
        _ => INCOMPATIBLE,
    }
}

fn python_kimi(file: &Path) -> bool {
    let limit = if cfg!(windows) { 256 << 10 } else { 4096 };
    let read = || -> io::Result<Vec<u8>> {
        let file = std::fs::File::open(file)?;
        let mut bytes = Vec::new();
        if file.metadata()?.len() <= 1 << 20 {
            file.take(limit).read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    };
    read().is_ok_and(|bytes| bytes.windows(8).any(|part| part == b"kimi_cli"))
}

fn python_version(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).ok().and_then(|text| text.trim().strip_prefix("kimi, version ")).is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
}

fn responds(probe: &Probe) -> Result<(), &'static str> {
    let Some(provider) = probe.provider else { return Ok(()) };
    let mut launch = Launch { program: Program::Path(probe.executable.into()), args: vec!["--version".into()], cwd: probe.home.to_string_lossy().into_owned(), env: vec![("PATH".into(), Some(probe.path.into())), ("DISABLE_UPDATES".into(), Some("1".into()))] };
    if let Some(script) = probe.script {
        launch.args.insert(0, script.to_string_lossy().into_owned());
        if let Some(config) = zcode_config(script) {
            launch.env.push(("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE".into(), Some(config.to_string_lossy().into_owned())));
        }
    }
    if provider == ProviderKind::Kimi {
        launch.env.push((KIMI_MANUAL_UPDATES.into(), Some("1".into())));
    }
    let output = crate::process::isolated(probe.executable, &launch, 1024, probe.timeout, &AtomicBool::new(false)).map_err(|_| rejection(provider))?;
    if provider == ProviderKind::Kimi && python_version(&output) {
        return Err(KIMI_LEGACY);
    }
    let version = crate::requests::parse_version(provider, &output).ok_or(rejection(provider))?;
    if provider.is_opencode() && !syntra_core::maintenance::supported_opencode_version(&version) {
        return Err(rejection(provider));
    }
    Ok(())
}

#[derive(Default)]
struct Sources {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    desktop: bool,
    #[cfg(windows)]
    gui: Vec<PathBuf>,
}

impl Sources {
    fn new(name: &str, path: &str, places: &Places, cwd: &Path, default_search: bool) -> Self {
        let home = &places.home;
        #[cfg(unix)]
        let system = places.system;
        let mut sources = Self::default();
        sources.dirs.extend(env::split_paths(path).take(128));
        if default_search {
            sources.dirs.extend([".local/bin", ".cargo/bin", ".bun/bin", ".volta/bin"].map(|p| home.join(p)));
            if name == "zcode" {
                sources.files.push(home.join(".zcode/runtime/bin/zcode.mjs"));
                sources.files.push(home.join(".zcode/server/agents/glm").join(format!("zcode-agent{}", env::consts::EXE_SUFFIX)));
            }
            let vendor = match name {
                "opencode" => Some(".opencode/bin"),
                "grok" => Some(".grok/bin"),
                "mimo" => Some(".mimocode/bin"),
                "mcode" => Some(".minimax-code/bin"),
                "kimi" => Some(".kimi-code/bin"),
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
                "kimi" => env::var_os("KIMI_INSTALL_DIR").map(|p| PathBuf::from(p).join("bin")),
                _ => None,
            } {
                sources.dirs.insert(0, configured);
            }
            #[cfg(windows)]
            sources.windows(name, cwd, places);
            #[cfg(unix)]
            {
                let _ = cwd;
                sources.dirs.extend(linux::nvm_bin(home, name));
                sources.dirs.extend([".npm-global/bin", ".local/share/pnpm", ".local/share/mise/shims"].map(|p| home.join(p)));
                if system {
                    sources.dirs.extend(["/usr/local/bin", "/usr/bin", "/home/linuxbrew/.linuxbrew/bin", "/snap/bin"].map(PathBuf::from));
                    if name == "zcode" {
                        sources.desktop = Path::new("/usr/share/applications/zcode.desktop").is_file() || Path::new("/opt/ZCode/zcode").is_file();
                        sources.files.push(PathBuf::from("/opt/ZCode/resources/glm/zcode.cjs"));
                    }
                    if name == "claude" {
                        sources.desktop = Path::new("/usr/share/applications/claude-desktop.desktop").is_file() || Path::new("/opt/Claude/claude-desktop").is_file();
                    }
                    if name == "agy" {
                        sources.desktop = Path::new("/usr/share/applications/antigravity.desktop").is_file() || Path::new("/usr/share/antigravity/antigravity").is_file();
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
    fn windows(&mut self, name: &str, cwd: &Path, places: &Places) {
        if places.system {
            registry::locations(name, &mut self.dirs, &mut self.files);
        }
        if let Some(local) = &places.local {
            self.dirs.extend(["Microsoft/WinGet/Links", "Microsoft/WindowsApps", "pnpm", "Volta/bin"].map(|p| local.join(p)));
            match name {
                "opencode" => self.files.push(local.join("Programs/ai.opencode.desktop/opencode-cli.exe")),
                "codex" => {
                    self.dirs.push(local.join("Programs/OpenAI/Codex/bin"));
                    for p in ["Programs/OpenAI/Codex/Codex.exe", "Programs/Codex/Codex.exe", "Microsoft/WindowsApps/chatgpt-desktop.exe"] {
                        self.desktop_path(local.join(p));
                    }
                    self.files.extend(winget(name, local, cwd));
                }
                "kimi" => self.files.extend(winget(name, local, cwd)),
                "claude" => {
                    for p in ["AnthropicClaude/Claude.exe", "Programs/Claude/Claude.exe", "Claude/Claude.exe", "Microsoft/WindowsApps/claude-desktop.exe"] {
                        self.desktop_path(local.join(p));
                    }
                }
                "zcode" => {
                    self.desktop_path(local.join("Programs/ZCode/ZCode.exe"));
                    self.files.push(local.join("Programs/ZCode/resources/glm/zcode.cjs"));
                }
                "agy" => {
                    self.dirs.push(local.join("agy/bin"));
                    self.desktop_path(local.join("Programs/Antigravity/Antigravity.exe"));
                    self.desktop_path(local.join("Programs/Antigravity IDE/Antigravity IDE.exe"));
                }
                "muse" => self.dirs.push(local.join("Programs/muse")),
                _ => {}
            }
        }
        if let Some(roaming) = &places.roaming {
            self.dirs.push(roaming.join("npm"));
        }
        if !places.system {
            return;
        }
        for base in ["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(env::var_os).map(PathBuf::from) {
            self.dirs.extend(["nodejs", "WinGet/Links"].map(|p| base.join(p)));
            match name {
                "agy" => self.desktop_path(base.join("Antigravity/Antigravity.exe")),
                "zcode" => {
                    self.desktop_path(base.join("ZCode/ZCode.exe"));
                    self.files.push(base.join("ZCode/resources/glm/zcode.cjs"));
                }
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
            (true, "agy") => "agy desktop only",
            (_, "agy") => "agy not found on PATH",
            (_, "opencode") => "opencode not found on PATH",
            (_, "qwen") => "qwen not found on PATH",
            (_, "kimi") => "kimi not found on PATH",
            (true, "zcode") => "zcode desktop only",
            (_, "zcode") => "zcode not found on PATH",
            (true, "claude") => "claude desktop only",
            (true, "codex") => "codex desktop only",
            (_, "claude") => "claude not found on PATH",
            (_, "codex") => "codex not found on PATH",
            _ => "program not found on PATH",
        };
        HostError::new(HostErrorKind::NotFound, reason)
    }
}

pub(super) fn inventory(search: Search) -> syntra_core::maintenance::Inventory {
    let Search { name, scope, dirs, sources, .. } = search;
    let mut locations = Vec::new();
    for path in sources.files.into_iter().chain(dirs.into_iter().map(|d| d.join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }))).filter(|p| scope.safe_path(p)).take(MAX_DIRS) {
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

pub(super) struct Scope {
    project: PathBuf,
    home: PathBuf,
    personal: Vec<PathBuf>,
    bin: Option<PathBuf>,
}

impl Scope {
    pub fn new(project: PathBuf, profile: &Path, home: PathBuf) -> Self {
        let shared = project.ancestors().find(|p| p.join(".git").exists()).is_some_and(|root| home.starts_with(root));
        let personal = if shared { Vec::new() } else { [profile, &home].map(|p| p.join("node_modules/.bin")).into() };
        let bin = home.join("node_modules/.bin").canonicalize().ok().filter(|bin| !shared && local_modules(bin) && bin.parent().and_then(Path::parent) == Some(&home));
        Self { project, home, personal, bin }
    }

    fn personal(&self, path: &Path) -> bool {
        self.personal.iter().any(|bin| path.starts_with(bin))
    }

    fn truly_personal(&self, path: &Path, real: &Path) -> bool {
        let Some(bin) = self.bin.as_ref().filter(|_| self.personal(path)) else { return false };
        real.starts_with(bin) || bin.parent().is_some_and(|modules| real.starts_with(modules)) && path.parent().and_then(|folder| folder.canonicalize().ok()).is_some_and(|folder| folder.starts_with(bin))
    }

    fn safe_path(&self, path: &Path) -> bool {
        #[cfg(windows)]
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))) {
            return false;
        }
        path.is_absolute() && (self.personal(path) || !local_modules(path))
    }

    pub fn allows(&self, path: &Path) -> bool {
        self.safe_path(path) && path.canonicalize().is_ok_and(|p| self.truly_personal(path, &p) || !local_modules(&p) && (!p.starts_with(&self.project) || self.project == self.home && p != self.project && !p.starts_with(self.home.join("node_modules"))))
    }

    fn allows_target(&self, launcher: &Path, target: &Path) -> bool {
        self.allows(target) || self.personal(launcher) && target.canonicalize().is_ok_and(|p| p.starts_with(self.home.join("node_modules")))
    }
}

fn local_modules(path: &Path) -> bool {
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|part| part.eq_ignore_ascii_case(name));
    path.ancestors().any(|p| named(p, ".bin") && p.parent().is_some_and(|p| named(p, "node_modules")))
}

fn incompatible() -> HostError {
    HostError::new(HostErrorKind::Unsupported, INCOMPATIBLE)
}

pub(super) fn override_error() -> HostError {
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
            "kimi" => "dist/main.mjs".into(),
            _ => return None,
        }
    };
    if name == "qwen" && entry != "cli-entry.js" {
        return None;
    }
    if entry.contains([':', '\\']) || entry.split('/').any(|p| matches!(p, ".." | "." | "")) || !entry.ends_with(".js") && !entry.ends_with(".mjs") && !entry.ends_with(".cjs") {
        return None;
    }
    let script = root.join(&entry);
    (shim.contains(&format!("node_modules/{package}/{entry}")) && script.is_file() && scope.allows(&script) && script.canonicalize().ok()?.starts_with(root.canonicalize().ok()?)).then_some(script)
}

pub(super) fn zcode_script(path: &Path) -> bool {
    path.file_name().is_some_and(|s| s.eq_ignore_ascii_case("zcode.cjs") || s.eq_ignore_ascii_case("zcode.mjs"))
}

pub(super) fn zcode_config(script: &Path) -> Option<PathBuf> {
    let resources = script.parent()?.parent()?;
    (script.ends_with("resources/glm/zcode.cjs")).then(|| resources.join("config/provider/zcode-builtin.json"))
}

pub(super) struct Search<'a> {
    name: &'a str,
    scope: Scope,
    cwd: &'a Path,
    pub dirs: Vec<PathBuf>,
    sources: Sources,
    usable: fn(&Probe) -> Result<(), &'static str>,
    deadline: Instant,
    probes: usize,
    pub path: String,
}

impl<'a> Search<'a> {
    pub fn new(name: &'a str, cwd: &'a Path, path: &str, default_search: bool, places: &Places) -> Result<Self, HostError> {
        if !places.home.is_absolute() {
            return Err(HostError::new(HostErrorKind::Unsupported, "invalid home folder"));
        }
        let scope = Scope::new(cwd.canonicalize()?, &places.home, places.home.canonicalize()?);
        let mut sources = Sources::new(name, path, places, cwd, default_search);
        let mut dirs = Vec::new();
        for dir in sources.dirs.drain(..).take(MAX_DIRS) {
            if !dirs.contains(&dir) && scope.allows(&dir) && dir.is_dir() {
                dirs.push(dir);
            }
        }
        let path = env::join_paths(&dirs).ok().and_then(|v| v.into_string().ok()).ok_or_else(|| HostError::new(HostErrorKind::Unsupported, "invalid agent path"))?;
        Ok(Self { name, scope, cwd, dirs, sources, usable: places.usable, deadline: Instant::now() + Duration::from_secs(7), probes: 0, path })
    }

    pub fn missing(&self) -> HostError {
        self.sources.missing(self.name)
    }

    pub fn trusts(&self, file: &Path) -> bool {
        self.scope.allows(file)
    }

    #[cfg(windows)]
    fn desktop(&self, file: &Path) -> bool {
        !self.sources.gui.is_empty() && file.canonicalize().is_ok_and(|p| self.sources.gui.contains(&p))
    }

    pub fn candidate(&mut self, file: &Path, verify: bool, args: &mut Vec<String>) -> Result<String, HostError> {
        if !self.scope.allows(file) {
            return Err(incompatible());
        }
        #[cfg(windows)]
        let script = if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cmd")) {
            let script = script(self.name, file, &self.scope);
            if self.name == "qwen" && script.is_none() {
                return Err(HostError::new(HostErrorKind::Unsupported, "qwen incompatible"));
            }
            script
        } else {
            None
        };
        #[cfg(unix)]
        let script: Option<PathBuf> = None;
        let zcode = self.name == "zcode" && zcode_script(file);
        let script = if zcode {
            if !file.is_file() || zcode_config(file).is_some_and(|p| !p.is_file() || !self.scope.allows(&p)) {
                return Err(HostError::new(HostErrorKind::Unsupported, "zcode incompatible"));
            }
            #[cfg(unix)]
            if linux::foreign_script(file) {
                return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
            }
            Some(file.to_owned())
        } else {
            script
        };
        let exe = if zcode {
            find("node", &self.dirs, self.cwd, 0)?
        } else if script.is_some() {
            let local = file.with_file_name("node.exe");
            if local.is_file() {
                local
            } else {
                find("node.exe", &self.dirs, self.cwd, 0)?
            }
        } else {
            check(file, &self.dirs, self.cwd, 0)?
        };
        if !self.scope.allows_target(file, &exe) {
            return Err(incompatible());
        }
        #[cfg(windows)]
        if self.desktop(file) || self.desktop(&exe) {
            return Err(self.missing());
        }
        #[cfg(windows)]
        if !console(&exe) {
            return Err(incompatible());
        }
        let executable = exe.into_os_string().into_string().map_err(|_| incompatible())?;
        if self.name == "agy" && args.as_slice() != ["--version"] && (verify || args.as_slice() == ["acp"]) {
            self.probes += 1;
            let timeout = self.deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(3));
            let isolated = crate::requests::antigravity::supports_workers(&executable, &self.path, &self.scope.home, timeout).ok_or_else(|| {
                let version = crate::requests::antigravity::installed(&executable, &self.path, &self.scope.home, timeout);
                version.map_or_else(incompatible, |version| HostError { kind: HostErrorKind::Unsupported, message: format!("{}{version}", crate::error::AGY_WITHOUT_ACP) })
            })?;
            if isolated && args.as_slice() == ["acp"] {
                args.push("--process-per-session".into());
            }
        }
        if verify {
            if self.name == "kimi" && python_kimi(Path::new(&executable)) {
                return Err(HostError::new(HostErrorKind::Unsupported, KIMI_LEGACY));
            }
            let provider = match self.name {
                "opencode" => Some(ProviderKind::Acp(AcpAgent::OpenCode)),
                "kimi" => Some(ProviderKind::Kimi),
                "qwen" => Some(ProviderKind::Qwen),
                "zcode" => Some(ProviderKind::ZCode),
                "claude" => Some(ProviderKind::Claude),
                "codex" => Some(ProviderKind::Codex),
                _ => None,
            };
            self.probes += usize::from(provider.is_some());
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let timeout = if matches!(provider, Some(ProviderKind::ZCode | ProviderKind::Qwen | ProviderKind::Kimi)) || provider.is_some_and(ProviderKind::is_opencode) { remaining } else { remaining.min(Duration::from_secs(3)) };
            (self.usable)(&Probe { provider, executable: &executable, script: script.as_deref(), path: &self.path, home: &self.scope.home, timeout }).map_err(|reason| HostError::new(HostErrorKind::Unsupported, reason))?;
        }
        if let Some(script) = script {
            args.insert(0, script.into_os_string().into_string().map_err(|_| incompatible())?);
        }
        Ok(executable)
    }

    pub fn find(&mut self, args: &mut Vec<String>) -> Result<(String, PathBuf), HostError> {
        let name = self.name;
        let mut error = None;
        let mut candidates = Vec::new();
        for dir in &self.dirs {
            #[cfg(windows)]
            candidates.extend([dir.join(format!("{name}.exe")), dir.join(format!("{name}.cmd"))]);
            #[cfg(unix)]
            candidates.push(dir.join(name));
        }
        candidates.append(&mut self.sources.files);
        for file in candidates {
            if self.probes >= MAX_CHECKS || Instant::now() >= self.deadline {
                break;
            }
            if !self.scope.safe_path(&file) || !file.is_file() {
                continue;
            }
            #[cfg(windows)]
            if self.desktop(&file) {
                continue;
            }
            match self.candidate(&file, true, args) {
                Ok(exe) => return Ok((exe, file)),
                Err(e) if error.as_ref().is_none_or(|old: &HostError| old.kind == HostErrorKind::ForeignExecutable || old.message == KIMI_LEGACY) => error = Some(e),
                Err(_) => {}
            }
        }
        #[cfg(unix)]
        if error.is_none() && self.dirs.iter().any(|dir| ["exe", "cmd"].iter().any(|suffix| dir.join(format!("{name}.{suffix}")).is_file())) {
            return Err(HostError::new(HostErrorKind::ForeignExecutable, "Windows executable in Linux"));
        }
        Err(error.unwrap_or_else(|| self.missing()))
    }
}

pub(super) fn explicit(name: &str, envs: &[(String, Option<String>)], environment: bool) -> Option<PathBuf> {
    let key = format!("SYNTRA_{}_PATH", name.to_ascii_uppercase().replace('-', "_"));
    match envs.iter().rev().find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case(&key) } else { k == &key }) {
        Some((_, value)) => value.as_ref().map(PathBuf::from),
        None => env::var_os(key).filter(|_| environment).map(PathBuf::from),
    }
}

#[cfg(test)]
pub(super) fn places(home: &Path) -> Places {
    Places {
        home: home.to_owned(),
        #[cfg(windows)]
        local: None,
        #[cfg(windows)]
        roaming: None,
        system: false,
        usable: |_| Ok(()),
    }
}

#[cfg(all(test, windows))]
pub(super) fn program(subsystem: u8) -> Vec<u8> {
    let mut image = vec![0; 64 + 94];
    image[..2].copy_from_slice(b"MZ");
    image[60] = 64;
    image[64..68].copy_from_slice(b"PE\0\0");
    image[64 + 24..64 + 26].copy_from_slice(&0x20bu16.to_le_bytes());
    image[64 + 92] = subsystem;
    image
}
