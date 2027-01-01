use super::*;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    auto_updates_channel: Option<String>,
    minimum_version: Option<String>,
    #[serde(default)]
    env: Flags,
}

#[derive(Default, Deserialize)]
struct Flags {
    #[serde(rename = "DISABLE_UPDATES")]
    disabled: Option<String>,
}

#[cfg(test)]
mod tests;

fn settings(path: &Path) -> Option<Settings> {
    if !path.try_exists().ok()? {
        return Some(Settings::default());
    }
    let file = regular::icon_file(path).ok()?;
    if file.metadata().ok()?.len() > MAX_CHUNK as u64 {
        return None;
    }
    serde_json::from_reader(io::BufReader::new(file.take(MAX_CHUNK as u64))).ok()
}

fn selected(settings: Settings, installed: &str) -> Option<&'static str> {
    if settings.env.disabled.is_some() {
        return None;
    }
    if let Some(minimum) = settings.minimum_version {
        if version(&minimum)? > version(installed)? {
            return None;
        }
    }
    match settings.auto_updates_channel.as_deref() {
        None | Some("latest") => Some("latest"),
        Some("stable") => Some("stable"),
        _ => None,
    }
}

pub(super) fn channel(provider: ProviderKind, launch: &Launch, installed: &str) -> Option<&'static str> {
    if matches!(provider, ProviderKind::Codex | ANTIGRAVITY) {
        return Some("latest");
    }
    #[cfg(unix)]
    let managed = PathBuf::from("/etc/claude-code");
    #[cfg(windows)]
    let managed = PathBuf::from(std::env::var_os("ProgramFiles")?).join("ClaudeCode");
    if managed.join("managed-settings.json").try_exists().ok()? || managed.join("managed-settings.d").try_exists().ok()? || std::env::var_os("DISABLE_UPDATES").is_some() {
        return None;
    }
    let root = variable(launch, "CLAUDE_CONFIG_DIR").map_or_else(|| Path::new(&launch.cwd).join(".claude"), PathBuf::from);
    if !root.is_absolute() || root.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    selected(settings(&root.join("settings.json"))?, installed)
}

#[cfg(target_env = "musl")]
fn metadata(url: &str, stop: &AtomicBool) -> Option<Vec<u8>> {
    let exe = "/usr/bin/curl";
    let mut launch = Launch {
        program: Program::Path(exe.into()),
        args: ["-q", "--proto", "=https", "--silent", "--fail", "--max-redirs", "0", "--connect-timeout", "5", "--max-time", "11", "--max-filesize", "65536", "--noproxy", "*", "--write-out", "\\n%{http_code}", "--", url].map(str::to_owned).into(),
        cwd: "/".into(),
        env: vec![("PATH".into(), Some("/usr/bin:/bin".into()))],
    };
    let executable = resolve::prepare(&mut launch).ok()?;
    let mut bytes = process::isolated(&executable, &launch, MAX_CHUNK + 4, Duration::from_secs(12), stop).ok()?;
    if !bytes.ends_with(b"\n200") {
        return None;
    }
    bytes.truncate(bytes.len() - 4);
    Some(bytes)
}

#[cfg(not(target_env = "musl"))]
fn metadata(url: &str, _stop: &AtomicBool) -> Option<Vec<u8>> {
    #[expect(deprecated, reason = "Share the workspace ring TLS backend")]
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into()).build();
    let client = ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(concat!("Syntra/", env!("CARGO_PKG_VERSION")))
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(12)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_per_read(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let mut response = client.get(url).header("Accept-Encoding", "identity").call().ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut bytes = Vec::new();
    response.body_mut().as_reader().take(MAX_CHUNK as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_CHUNK).then_some(bytes)
}

pub(super) fn agy_platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows_amd64"),
        ("windows", "aarch64") => Some("windows_arm64"),
        ("linux", "x86_64") if Path::new("/lib64/ld-linux-x86-64.so.2").is_file() => Some("linux_amd64"),
        ("linux", "aarch64") if Path::new("/lib/ld-linux-aarch64.so.1").is_file() => Some("linux_arm64"),
        _ => None,
    }
}

fn agy_release(bytes: &[u8]) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let release = manifest["version"].as_str()?;
    version(release)?;
    let hash = manifest["sha512"].as_str()?;
    let url = manifest["url"].as_str()?;
    (hash.len() == 128 && hash.bytes().all(|c| c.is_ascii_hexdigit()) && url.starts_with("https://storage.googleapis.com/antigravity-public/antigravity-cli/")).then(|| release.to_owned())
}

pub(super) fn latest(provider: ProviderKind, method: Method, channel: &str, stop: &AtomicBool) -> Option<String> {
    let url = match (provider, method, channel) {
        (ANTIGRAVITY, Method::Native, "latest") => {
            let url = format!("https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{}.json", agy_platform()?);
            return agy_release(&metadata(&url, stop)?);
        }
        (ProviderKind::Codex, Method::Npm, "latest") => "https://registry.npmjs.org/@openai%2fcodex/latest",
        (ProviderKind::Claude, Method::Npm, "stable") => "https://registry.npmjs.org/@anthropic-ai%2fclaude-code/stable",
        (ProviderKind::Claude, Method::Npm, "latest") => "https://registry.npmjs.org/@anthropic-ai%2fclaude-code/latest",
        (ProviderKind::Claude, Method::Native, "stable") => "https://downloads.claude.ai/claude-code-releases/stable",
        (ProviderKind::Claude, Method::Native, "latest") => "https://downloads.claude.ai/claude-code-releases/latest",
        _ => return None,
    };
    let bytes = metadata(url, stop)?;
    let value = if method == Method::Npm { npm::published(provider, &bytes)? } else { std::str::from_utf8(&bytes).ok()?.trim().to_owned() };
    version(&value).map(|_| value)
}
