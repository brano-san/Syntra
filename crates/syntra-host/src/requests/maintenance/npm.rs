use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    #[serde(default)]
    bin: BTreeMap<String, String>,
    #[serde(default, rename = "optionalDependencies")]
    optional: BTreeMap<String, String>,
}

fn package(provider: ProviderKind) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match provider {
        ProviderKind::Qwen => ("@qwen-code/qwen-code", "qwen", "cli-entry.js"),
        ProviderKind::Kimi => ("@moonshot-ai/kimi-code", "kimi", "dist/main.mjs"),
        ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => return None,
        ProviderKind::Codex => ("@openai/codex", "codex", "bin/codex.js"),
        ProviderKind::Claude => ("@anthropic-ai/claude-code", "claude", "bin/claude.exe"),
    })
}

fn platform(provider: ProviderKind) -> String {
    let os = if cfg!(windows) { "win32" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let suffix = if cfg!(target_env = "musl") && provider == ProviderKind::Claude { "-musl" } else { "" };
    format!("{os}-{arch}{suffix}")
}

pub(super) fn published(provider: ProviderKind, bytes: &[u8]) -> Option<String> {
    let pkg: Package = serde_json::from_slice(bytes).ok()?;
    let (name, bin, entry) = package(provider)?;
    let platform = platform(provider);
    let dependency = match provider {
        ProviderKind::Qwen | ProviderKind::Kimi => return (pkg.name == name && pkg.bin.get(bin)? == entry).then_some(pkg.version),
        ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => return None,
        ProviderKind::Codex => format!("npm:{name}@{}-{platform}", pkg.version),
        ProviderKind::Claude => pkg.version.clone(),
    };
    (pkg.name == name && pkg.bin.get(bin)? == entry && pkg.optional.get(&format!("{name}-{platform}"))? == &dependency).then_some(pkg.version)
}

fn manifest(root: &Path) -> Option<Package> {
    let file = regular::icon_file(&root.join("package.json")).ok()?;
    if file.metadata().ok()?.len() > MAX_CHUNK as u64 {
        return None;
    }
    serde_json::from_reader(io::BufReader::new(file.take(MAX_CHUNK as u64))).ok()
}

#[cfg(windows)]
fn matches_executable(provider: ProviderKind, root: &Path, path: &Path) -> bool {
    if provider != ProviderKind::Codex {
        return package(provider).is_some_and(|p| path == root.join(p.2));
    }
    let triple = if cfg!(target_arch = "aarch64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" };
    let package_dir = root.join(format!("node_modules/@openai/codex-{}", platform(provider)));
    [package_dir, root.to_owned()].iter().any(|dir| [format!("vendor/{triple}/bin/codex.exe"), format!("vendor/{triple}/codex/codex.exe")].iter().any(|suffix| path == dir.join(suffix)))
}

#[cfg(unix)]
fn matches_executable(provider: ProviderKind, root: &Path, path: &Path) -> bool {
    package(provider).is_some_and(|p| path == root.join(p.2))
}

pub(super) fn prefix(provider: ProviderKind, path: &Path, installed: &str, launch: &Launch) -> Option<PathBuf> {
    let (name, bin, entry) = package(provider)?;
    let modules = path.ancestors().take(14).find(|p| p.ends_with("node_modules") && matches_executable(provider, &p.join(name), path))?;
    let root = modules.join(name);
    let package = manifest(&root)?;
    if package.name != name || package.version != installed || package.bin.get(bin)? != entry || !root.join(entry).is_file() {
        return None;
    }
    let prefix = modules.parent()?;
    #[cfg(unix)]
    let prefix = {
        if !prefix.ends_with("lib") {
            return None;
        }
        let base = prefix.parent()?;
        if base.join("bin").join(bin).canonicalize().ok()? != path {
            return None;
        }
        let _ = launch;
        base
    };
    #[cfg(windows)]
    {
        let shim = prefix.join(format!("{bin}.cmd"));
        if shim.symlink_metadata().ok().is_none_or(|m| !m.is_file() || files::linked(&m)) {
            return None;
        }
        let mut check = launch.clone();
        let variable = match provider {
            ProviderKind::Qwen => Some("SYNTRA_QWEN_PATH"),
            ProviderKind::Kimi => Some("SYNTRA_KIMI_PATH"),
            _ => None,
        };
        if let Some(variable) = variable {
            check.args.clear();
            check.env.push((variable.into(), Some(shim.to_str()?.into())));
        } else {
            check.program = Program::Path(shim.to_str()?.into());
        }
        let exe = resolve::prepare(&mut check).ok()?;
        if Path::new(resolve::launcher(&check, &exe)) != path || path.ancestors().take_while(|p| *p != prefix).any(|p| p.symlink_metadata().map_or(true, |m| files::linked(&m))) {
            return None;
        }
    }
    Some(prefix.to_owned())
}

fn tools(launch: &Launch, stop: &AtomicBool) -> Option<(String, PathBuf)> {
    let mut node = launch.clone();
    node.program = Program::Named("node".into());
    let resolved = resolve::prepare(&mut node).ok();
    #[cfg(windows)]
    let resolved = resolved.or_else(|| {
        let path = PathBuf::from(std::env::var_os("ProgramFiles")?).join("nodejs/node.exe");
        node.program = Program::Path(path.to_str()?.into());
        resolve::prepare(&mut node).ok()
    });
    let exe = resolved?;
    #[cfg(windows)]
    let cli = Path::new(&exe).parent()?.join("node_modules/npm/bin/npm-cli.js");
    #[cfg(unix)]
    let cli = {
        node.program = Program::Named("npm".into());
        PathBuf::from(resolve::prepare(&mut node).ok()?)
    };
    if !cli.ends_with("npm/bin/npm-cli.js") || !cli.is_file() {
        return None;
    }
    let pkg = manifest(cli.parent()?.parent()?)?;
    if pkg.name != "npm" || version(&pkg.version)?[0] >= 12 {
        return None;
    }
    let probe = Launch { program: Program::Path(exe.clone()), cwd: launch.cwd.clone(), args: vec!["--version".into()], env: vec![] };
    let output = process::isolated(&exe, &probe, 128, Duration::from_secs(3), stop).ok()?;
    let node_version = std::str::from_utf8(&output).ok()?.trim().strip_prefix('v')?;
    let minimum = match &launch.program {
        Program::Named(name) if name == "kimi" => [24, 15, 0],
        Program::Named(name) if name == "qwen" => [22, 0, 0],
        _ => [18, 0, 0],
    };
    if version(node_version)? < minimum {
        return None;
    }
    Some((exe, cli))
}

pub(super) fn command(prefix: &Path, ticket: &Ticket, launch: &Launch, stop: &AtomicBool) -> Option<(String, Launch, Option<Launch>)> {
    if prefix.metadata().ok()?.permissions().readonly() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = prefix.join("lib/node_modules").join(package(ticket.provider)?.0).metadata().ok()?.uid();
        if owner == 0 || Some(owner) != resolve::facts().uid {
            return None;
        }
    }
    let (node, mut command) = base_command(prefix, launch, stop)?;
    let cache = cache_command(&command, ticket)?;
    command.args.extend(["install", "--prefer-offline"].map(str::to_owned));
    command.args.extend(package_arguments(ticket.provider, &ticket.latest)?);
    Some((node, command, Some(cache)))
}

pub(super) fn initial(provider: ProviderKind, launch: &Launch, stop: &AtomicBool) -> Option<(String, Launch)> {
    #[cfg(windows)]
    let (prefix, modules) = (PathBuf::from(std::env::var_os("APPDATA")?).join("npm"), "node_modules");
    #[cfg(unix)]
    let (prefix, modules) = (Path::new(&launch.cwd).join(".local"), "lib/node_modules");
    if prefix.join(modules).join(package(provider)?.0).try_exists().ok()? {
        return None;
    }
    let (node, mut command) = base_command(&prefix, launch, stop)?;
    command.args.insert(1, "install".into());
    command.args.extend(package_arguments(provider, "latest")?);
    Some((node, command))
}

fn base_command(prefix: &Path, launch: &Launch, stop: &AtomicBool) -> Option<(String, Launch)> {
    let (node, cli) = tools(launch, stop)?;
    let home = Path::new(&launch.cwd);
    if !prefix.is_absolute() || prefix.parent().is_none() || home.join(".npmrc").try_exists().ok()? || std::env::var_os("NPM_CONFIG_REGISTRY").is_some() {
        return None;
    }
    let mut command = launch.clone();
    command.program = Program::Path(node.clone());
    let bin = Path::new(&node).parent()?;
    let path = std::env::join_paths(std::iter::once(bin.to_owned()).chain(std::env::split_paths(&variable(launch, "PATH")?).filter(|p| p.is_absolute()))).ok()?;
    command.env = vec![("PATH".into(), Some(path.into_string().ok()?))];
    command.args = vec![
        cli.to_str()?.into(),
        "--global".into(),
        format!("--prefix={}", prefix.to_str()?),
        "--registry=https://registry.npmjs.org/".into(),
        "--strict-ssl=true".into(),
        "--no-audit".into(),
        "--no-fund".into(),
        "--fetch-retries=0".into(),
        "--fetch-timeout=600000".into(),
        "--logs-max=0".into(),
        "--no-update-notifier".into(),
    ];
    for option in ["userconfig", "globalconfig"] {
        let disabled = bin.join(format!(".syntra-disabled-{option}"));
        if disabled.try_exists().ok()? {
            return None;
        }
        command.args.push(format!("--{option}={}", disabled.to_str()?));
    }
    Some((node, command))
}

fn package_arguments(provider: ProviderKind, release: &str) -> Option<Vec<String>> {
    let (name, _, _) = package(provider)?;
    let mut args = vec!["--include=optional".to_owned()];
    if matches!(provider, ProviderKind::Codex | ProviderKind::Qwen | ProviderKind::Kimi) {
        args.push("--ignore-scripts".into());
    }
    args.push(format!("{name}@{release}"));
    Some(args)
}

pub(super) fn cache_command(base: &Launch, ticket: &Ticket) -> Option<Launch> {
    let (name, _, _) = package(ticket.provider)?;
    let platform = platform(ticket.provider);
    let version = &ticket.latest;
    let native = match ticket.provider {
        ProviderKind::Qwen | ProviderKind::Kimi => None,
        ProviderKind::Codex => Some(format!("{name}@{version}-{platform}")),
        ProviderKind::Claude => Some(format!("{name}-{platform}@{version}")),
        ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => return None,
    };
    let mut cache = base.clone();
    cache.args.extend(["cache".into(), "add".into(), format!("{name}@{version}")]);
    cache.args.extend(native);
    Some(cache)
}
