use super::*;
use syntra_core::maintenance::Feed;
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
    if version(installed).is_none() {
        if provider != ProviderKind::Acp(syntra_core::event::AcpAgent::DeepSeek) {
            return None;
        }
        return Some(syntra_core::maintenance::preview_version(installed)?.0);
    }
    if provider != ProviderKind::Claude {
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

const RELEASE_LIMIT: usize = 256 << 10;

#[cfg(target_env = "musl")]
fn metadata(url: &str, stop: &AtomicBool) -> Option<Vec<u8>> {
    let exe = "/usr/bin/curl";
    let mut launch = Launch {
        program: Program::Path(exe.into()),
        args: ["-q", "--proto", "=https", "--silent", "--fail", "--max-redirs", "0", "--connect-timeout", "5", "--max-time", "11", "--max-filesize", &RELEASE_LIMIT.to_string(), "--noproxy", "*", "--write-out", "\\n%{http_code}", "--", url].map(str::to_owned).into(),
        cwd: "/".into(),
        env: vec![("PATH".into(), Some("/usr/bin:/bin".into()))],
    };
    let executable = resolve::prepare(&mut launch).ok()?;
    let mut bytes = process::isolated(&executable, &launch, RELEASE_LIMIT + 4, Duration::from_secs(12), stop).ok()?;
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
    response.body_mut().as_reader().take(RELEASE_LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= RELEASE_LIMIT).then_some(bytes)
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

fn manifest_version(bytes: &[u8], key: &str, expected: &str, bin: Option<&str>, channel: &str) -> Option<String> {
    let data: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if data[key].as_str()? != expected || bin.is_some_and(|name| !data["bin"][name].is_string()) {
        return None;
    }
    let value = data["version"].as_str()?;
    (version(value).is_some() || syntra_core::maintenance::preview_version(value).is_some_and(|(tag, ..)| tag == channel)).then(|| value.to_owned())
}

pub(super) fn latest(provider: ProviderKind, method: Method, channel: &str, stop: &AtomicBool) -> Option<String> {
    lookup(provider, method, channel, |url| metadata(url, stop))
}

pub(super) fn winget_latest(stop: &AtomicBool) -> Option<String> {
    winget_release(&metadata("https://api.github.com/repos/microsoft/winget-pkgs/git/trees/master:manifests/m/MoonshotAI/KimiCodeCLI", stop)?)
}

fn winget_release(bytes: &[u8]) -> Option<String> {
    let listing: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if listing["truncated"] != false {
        return None;
    }
    let releases = listing["tree"].as_array()?.iter().filter(|entry| entry["type"] == "tree").filter_map(|entry| entry["path"].as_str());
    releases.filter_map(|path| Some((version(path)?, path))).max().map(|(_, path)| path.to_owned())
}

fn lookup(provider: ProviderKind, method: Method, channel: &str, fetch: impl Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    let url = match (provider.cli_support().feed, method, channel) {
        (Feed::OpenCode, Method::Other, "latest") => {
            let release: serde_json::Value = serde_json::from_slice(&fetch("https://api.github.com/repos/anomalyco/opencode/releases/latest")?).ok()?;
            if release["draft"] != false || release["prerelease"] != false {
                return None;
            }
            let tag = release["tag_name"].as_str()?.strip_prefix('v')?;
            return syntra_core::maintenance::supported_opencode_version(tag).then(|| tag.to_owned());
        }
        (Feed::Package("@qwen-code/qwen-code", "qwen"), Method::Npm, "latest") => "https://registry.npmjs.org/@qwen-code%2fqwen-code/latest",
        (Feed::Package("@moonshot-ai/kimi-code", "kimi"), Method::Npm, "latest") => "https://registry.npmjs.org/@moonshot-ai%2fkimi-code/latest",
        (Feed::Package("@moonshot-ai/kimi-code", "kimi"), Method::Native, "latest") => "https://cdn.kimi.com/kimi-code/latest",
        (Feed::Registry(id), Method::Other, "latest") => {
            let url = format!("https://raw.githubusercontent.com/agentclientprotocol/registry/main/{id}/agent.json");
            return manifest_version(&fetch(&url)?, "id", id, None, channel);
        }
        (Feed::Package(name, bin), Method::Other, "latest" | "rc" | "alpha" | "beta") => {
            let url = format!("https://registry.npmjs.org/{}/latest", name.replace('/', "%2f"));
            return manifest_version(&fetch(&url)?, "name", name, Some(bin), channel);
        }
        (Feed::ZCode, Method::Other, "latest") => {
            let release: serde_json::Value = serde_json::from_slice(&fetch("https://api.github.com/repos/zai-org/ZCode/releases/latest")?).ok()?;
            let tag = release["tag_name"].as_str()?;
            version(tag.strip_prefix('v')?)?;
            let url = format!("https://raw.githubusercontent.com/zai-org/ZCode/{tag}/apps/zcode-cli/package.json");
            return manifest_version(&fetch(&url)?, "name", "zcode-cli", None, channel);
        }
        (Feed::Antigravity, Method::Native | Method::Other, "latest") => {
            let url = format!("https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{}.json", agy_platform()?);
            return agy_release(&fetch(&url)?);
        }
        (Feed::Codex, Method::Npm | Method::Other, "latest") => "https://registry.npmjs.org/@openai%2fcodex/latest",
        (Feed::Claude, Method::Npm, "stable") => "https://registry.npmjs.org/@anthropic-ai%2fclaude-code/stable",
        (Feed::Claude, Method::Npm, "latest") => "https://registry.npmjs.org/@anthropic-ai%2fclaude-code/latest",
        (Feed::Claude, Method::Native | Method::Other, "stable") => "https://downloads.claude.ai/claude-code-releases/stable",
        (Feed::Claude, Method::Native | Method::Other, "latest") => "https://downloads.claude.ai/claude-code-releases/latest",
        _ => return None,
    };
    let bytes = fetch(url)?;
    let value = if method == Method::Npm || provider == ProviderKind::Codex { npm::published(provider, &bytes)? } else { std::str::from_utf8(&bytes).ok()?.trim().to_owned() };
    version(&value).map(|_| value)
}
