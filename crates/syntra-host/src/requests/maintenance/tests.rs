#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::event::ProviderKind::{Claude, Codex};

fn report() -> Report {
    Report { executable: "/bin/codex".into(), installed: Some("0.9.9".into()), latest: Some("0.10.0".into()), method: Method::Npm, channel: Some("latest".into()), issue: None, ticket: None }
}

#[test]
fn qwen_uses_the_official_npm_package_and_checks_the_cli_version() {
    let provider = ProviderKind::Qwen;
    assert_eq!(parse_version(provider, b"0.36.0\r\n").as_deref(), Some("0.36.0"));
    assert!(parse_version(provider, b"v24.19.0\n").is_none());
    assert!(parse_version(provider, b"0.36.0\nunexpected").is_none());
    assert!(provider.cli_below_minimum("0.33.1"));
    for windows in [false, true] {
        use syntra_core::maintenance::Installer;
        assert_eq!(Installer::Npm.command(provider, windows), Some("npm install -g @qwen-code/qwen-code@latest"));
        assert!(Installer::Official.command(provider, windows).is_none());
        assert!(Installer::WinGet.command(provider, windows).is_none());
    }
    let manifest = br#"{"name":"@qwen-code/qwen-code","version":"0.36.0","bin":{"qwen":"cli-entry.js"}}"#;
    assert_eq!(npm::published(provider, manifest).as_deref(), Some("0.36.0"));
    for invalid in [r#"{"name":"qwen-code","version":"0.36.0","bin":{"qwen":"cli-entry.js"}}"#, r#"{"name":"@qwen-code/qwen-code","version":"0.36.0","bin":{"qwen":"../cli-entry.js"}}"#] {
        assert!(npm::published(provider, invalid.as_bytes()).is_none());
    }
    let ticket = Ticket { provider, executable: "qwen".into(), method: Method::Npm, installed: "0.33.1".into(), latest: "0.36.0".into(), channel: "latest".into() };
    let base = Launch { program: Program::Path("node".into()), args: vec!["npm-cli.js".into()], cwd: "/tmp".into(), env: vec![] };
    assert_eq!(npm::cache_command(&base, &ticket).unwrap().args, ["npm-cli.js", "cache", "add", "@qwen-code/qwen-code@0.36.0"]);
}

#[test]
fn kimi_updates_through_the_manager_that_installed_it() {
    let home = std::env::temp_dir().join(format!("syntra-kimi-method-{}", std::process::id()));
    let bin = home.join(".kimi-code/bin");
    fs::create_dir_all(&bin).unwrap();
    let name = if cfg!(windows) { "kimi.exe" } else { "kimi" };
    let launch = Launch { program: Program::Named("kimi".into()), args: vec![], cwd: home.to_str().unwrap().into(), env: vec![("PATH".into(), Some(String::new()))] };
    let detect = |path: &Path| Installation::detect(ProviderKind::Kimi, path.to_str().unwrap(), "2.12.0", &launch);
    for path in [bin.join(name), home.join(name)] {
        fs::write(path, []).unwrap();
    }
    let modules = if cfg!(windows) { "node_modules" } else { "lib/node_modules" };
    let package = home.join("npm").join(modules).join("@moonshot-ai/kimi-code");
    let entry = package.join("dist/main.mjs");
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, []).unwrap();
    fs::write(package.join("package.json"), br#"{"name":"@moonshot-ai/kimi-code","version":"2.12.0","bin":{"kimi":"dist/main.mjs"}}"#).unwrap();
    let results = [detect(&bin.join(name)), detect(&home.join(name)), detect(&entry)];
    #[cfg(windows)]
    let winget = {
        let folder = home.join("Microsoft/WinGet/Packages/MoonshotAI.KimiCodeCLI_Microsoft.Winget.Source_8wekyb3d8bbwe");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("kimi.exe"), []).unwrap();
        detect(&folder.join("kimi.exe"))
    };
    fs::remove_dir_all(&home).unwrap();
    assert_eq!(results, [Installation::Native, Installation::Other, Installation::Other]);
    #[cfg(windows)]
    assert_eq!(winget, Installation::WinGet);
    assert_eq!(native_update(ProviderKind::Kimi), ["upgrade", "-y"]);
    assert_eq!(native_update(Claude), ["update"]);
    let ticket = Ticket { provider: ProviderKind::Kimi, executable: "kimi".into(), method: Method::Native, installed: "2.12.0".into(), latest: "2.13.0".into(), channel: "latest".into() };
    let after = |installed: &str| verify(Report { installed: Some(installed.into()), method: Method::Native, ..report() }, &Installation::Native, &Installation::Native, &ticket, true).issue;
    assert_eq!(after("2.12.0"), Some(Issue::Verification));
    assert_eq!(after("2.13.0"), None);
}

#[test]
fn accepts_only_identifiable_versions_without_command_output() {
    assert_eq!(parse_version(ProviderKind::Antigravity, b"1.6.7\n").as_deref(), Some("1.6.7"));
    assert_eq!(parse_version(ProviderKind::Antigravity, b"1.6.7\nadditional output"), None);
    assert_eq!(parse_version(ProviderKind::ZCode, b"0.18.4\n").as_deref(), Some("0.18.4"));
    assert_eq!(parse_version(ProviderKind::ZCode, b"v24.19.0\n"), None);
    assert_eq!(parse_version(ProviderKind::ZCode, b"0.18.4\nprivate\n"), None);
    assert_eq!(parse_version(Codex, b"codex-cli 0.177.4\r\n").as_deref(), Some("0.177.4"));
    assert_eq!(parse_version(Claude, b"2.1.347 (Claude Code)\n").as_deref(), Some("2.1.347"));
    assert_eq!(parse_version(Codex, b"codex-cli 0.178.0-alpha.7").as_deref(), Some("0.178.0-alpha.7"));
    assert_eq!(parse_version(Codex, b"codex-cli 0.180.0-alpha.5.1").as_deref(), Some("0.180.0-alpha.5.1"));
    for input in ["codex-cli 1.2.3-alpha.5.", "codex-cli 1.2.3-beta.1.1.1", "0.9.0", "claude 1.0.0", "codex-cli 1.2", "codex-cli 2.3.4\nanother line", "codex-cli 1.2.3-rc.secrets", "codex-cli 1.2.3;exit", "codex-cli 2.1.2.3", "codex-cli 03.1.2"] {
        assert_eq!(parse_version(Codex, input.as_bytes()), None);
    }
    assert_eq!(parse_version(Claude, b"codex-cli 0.177.4\n"), None);
}

#[test]
fn only_newer_releases_on_the_same_channel_can_be_offered() {
    let mut report = report();
    assert!(report.available());
    for candidate in ["0.9.9", "0.9.8", "0.10.2-beta.1", "1.0.0+build", "-1.0.0", "1.0", "4294967296.0.0", "2..2"] {
        report.latest = Some(candidate.into());
        assert!(!report.available());
    }
    report.installed = Some("0.9.9-alpha.2".into());
    report.latest = Some("1.0.0".into());
    assert!(!report.available());
}

#[test]
fn review_external_npm_failure_with_missing_cli_offers_repair() {
    let mut broken = report();
    broken.installed = None;
    let ticket = Ticket { provider: Codex, executable: broken.executable.clone(), installed: "0.9.9".into(), latest: "0.10.0".into(), method: Method::Npm, channel: "latest".into() };
    for succeeded in [false, true] {
        let after = verify(broken.clone(), &Installation::Npm("tools folder".into()), &Installation::Other, &ticket, succeeded);
        assert_eq!(after.issue, Some(Issue::NpmInterrupted { prefix: "tools folder".into() }));
        assert_eq!(after.latest, Some(ticket.latest.clone()));
    }
}

#[test]
fn zero_exit_still_requires_the_expected_version_installation_and_channel() {
    let mut report = report();
    let ticket = Ticket { provider: Codex, executable: report.executable.clone(), installed: "0.9.9".into(), latest: "0.10.0".into(), method: Method::Npm, channel: "latest".into() };
    let original = Installation::Npm("tools".into());
    let verify = |report, same: bool, ticket: &Ticket, succeeded| verify(report, &original, if same { &original } else { &Installation::Other }, ticket, succeeded);
    assert_eq!(verify(report.clone(), true, &ticket, true).issue, Some(Issue::Verification));
    report.installed = Some("0.10.0".into());
    assert_eq!(verify(report.clone(), true, &ticket, true).issue, None);
    assert_eq!(verify(report.clone(), false, &ticket, true).issue, Some(Issue::Verification));
    assert_eq!(verify(report.clone(), true, &ticket, false).issue, Some(Issue::Update));
    report.channel = Some("stable".into());
    assert_eq!(verify(report, true, &ticket, true).issue, Some(Issue::Verification));
}

#[test]
fn registry_must_publish_the_cli_for_this_platform() {
    let os = if cfg!(windows) { "win32" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let mut pkg = serde_json::json!({
        "name": "@openai/codex", "version": "0.180.0", "bin": {"codex":"bin/codex.js"},
        "optionalDependencies": {format!("@openai/codex-{os}-{arch}"): format!("npm:@openai/codex@0.180.0-{os}-{arch}")}
    });
    assert_eq!(npm::published(Codex, &serde_json::to_vec(&pkg).unwrap()).as_deref(), Some("0.180.0"));
    assert_eq!(npm::published(Claude, &serde_json::to_vec(&pkg).unwrap()), None);
    pkg["optionalDependencies"] = serde_json::json!({});
    assert_eq!(npm::published(Codex, &serde_json::to_vec(&pkg).unwrap()), None);
}

#[test]
fn cache_add_targets_the_confirmed_cli_and_platform_before_installation() {
    let base = Launch { program: Program::Path("node".into()), args: vec!["npm-cli.js".into(), "--strict-ssl=true".into()], cwd: "/tmp".into(), env: vec![] };
    for provider in [Claude, Codex] {
        let ticket = Ticket { provider, executable: "cli".into(), method: Method::Npm, installed: "1.0.0".into(), latest: "2.0.0".into(), channel: "latest".into() };
        let cache = npm::cache_command(&base, &ticket).unwrap();
        let os = if cfg!(windows) { "win32" } else { "linux" };
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let suffix = if cfg!(target_env = "musl") { "-musl" } else { "" };
        let (package, native) = if provider == Codex { ("@openai/codex@2.0.0", format!("@openai/codex@2.0.0-{os}-{arch}")) } else { ("@anthropic-ai/claude-code@2.0.0", format!("@anthropic-ai/claude-code-{os}-{arch}{suffix}@2.0.0")) };
        assert_eq!(cache.args, ["npm-cli.js", "--strict-ssl=true", "cache", "add", package, &native]);
    }
}

#[cfg(windows)]
#[test]
fn interrupted_npm_reports_the_original_prefix_after_retiring_the_launcher() {
    const MARKER: &str = "SYNTRA_TEST_NPM_RETIRE";
    if let Some(prefix) = std::env::var_os(MARKER) {
        let prefix = PathBuf::from(prefix);
        assert_eq!(prefix.parent(), Some(std::env::temp_dir().as_path()));
        let launcher = prefix.join("fake-cli.cmd");
        fs::File::create_new(&launcher).unwrap();
        fs::rename(launcher, prefix.join("retired.cmd")).unwrap();
        if std::env::var_os("SYNTRA_TEST_NPM_EXIT").is_some() {
            std::process::exit(19);
        }
        std::thread::sleep(Duration::from_secs(10));
        return;
    }
    let base = std::env::temp_dir().join(format!("syntra-npm-timeout-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&base).unwrap();
    let exe = std::env::current_exe().unwrap().to_str().unwrap().to_owned();
    let prefix = base.to_str().unwrap().to_string();
    let mut launch = Launch { program: Program::Path(exe.clone()), args: vec!["interrupted_npm_reports_the_original_prefix_after_retiring_the_launcher".into()], cwd: std::env::temp_dir().to_str().unwrap().into(), env: vec![(MARKER.into(), Some(prefix.clone()))] };
    launch.env.push(("SYNTRA_TEST_NPM_EXIT".into(), Some("1".into())));
    let installation = Installation::Npm(base.clone());
    let abrupt = install_command(&exe, &launch, &installation, &AtomicBool::new(false), Duration::from_secs(5));
    assert_eq!(abrupt, Err(Issue::Update));
    assert!(base.join("retired.cmd").is_file() && !base.join("fake-cli.cmd").exists());
    let mut broken = report();
    broken.installed = None;
    let ticket = Ticket { provider: Codex, executable: broken.executable.clone(), installed: "0.9.9".into(), latest: "0.10.0".into(), method: Method::Npm, channel: "latest".into() };
    assert_eq!(verify(broken, &installation, &Installation::Other, &ticket, abrupt.is_ok()).issue, Some(Issue::NpmInterrupted { prefix: prefix.clone() }));
    launch.env.pop();
    fs::remove_file(base.join("retired.cmd")).unwrap();
    let result = install_command(&exe, &launch, &Installation::Npm(base.clone()), &AtomicBool::new(false), Duration::from_secs(2));
    assert!(base.join("retired.cmd").is_file() && !base.join("fake-cli.cmd").exists());
    assert_eq!(result, Err(Issue::NpmTimeout { prefix }));
    fs::remove_dir_all(base).unwrap();
}

#[cfg(windows)]
#[test]
fn review_npm_only_successful_cache_completion_allows_installation() {
    let exe = std::env::current_exe().unwrap().to_str().unwrap().to_owned();
    let home = std::env::temp_dir();
    let prefix = home.to_str().unwrap().to_owned();
    let mut command = Launch { program: Program::Path(exe.clone()), args: vec!["--invalid-flag".into()], cwd: prefix.clone(), env: vec![] };
    let stop = AtomicBool::new(false);
    let failed = download_command(&exe, &command, &home, report(), &stop).unwrap();
    assert!(matches!(failed, Reply::Maintenance(r) if r.issue == Some(Issue::NpmDownload) && r.ticket.is_none()));
    command.args = vec!["--list".into()];
    assert_eq!(download_command(&exe, &command, &home, report(), &stop).unwrap(), Reply::NpmDownloaded { prefix });
    assert_eq!(download_command(&exe, &command, &home, report(), &AtomicBool::new(true)).unwrap_err().kind, HostErrorKind::Cancelled);
}

#[test]
fn npm_requires_the_version_manifest_and_launcher_at_the_same_prefix() {
    let base = std::env::temp_dir().join(format!("syntra-cli-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    let root = base.join(if cfg!(windows) { "node_modules" } else { "lib/node_modules" }).join("@anthropic-ai/claude-code");
    fs::create_dir_all(root.join("bin")).unwrap();
    let exe = root.join("bin/claude.exe");
    fs::write(&exe, []).unwrap();
    let manifest = root.join("package.json");
    fs::write(&manifest, br#"{"name":"@anthropic-ai/claude-code","bin":{"claude":"bin/claude.exe"},"version":"2.1.352"}"#).unwrap();
    let launch = Launch { program: Program::Named("claude".into()), args: vec![], cwd: base.to_str().unwrap().into(), env: vec![("PATH".into(), Some(String::new()))] };
    assert_eq!(npm::prefix(Claude, &exe, "2.1.352", &launch), None);
    #[cfg(windows)]
    fs::write(base.join("claude.cmd"), r#""%dp0%\node_modules\@anthropic-ai\claude-code\bin\claude.exe" %*"#).unwrap();
    #[cfg(unix)]
    {
        fs::create_dir(base.join("bin")).unwrap();
        std::os::unix::fs::symlink(&exe, base.join("bin/claude")).unwrap();
    }
    assert_eq!(npm::prefix(Claude, &exe, "2.1.352", &launch).as_ref(), Some(&base));
    assert_eq!(npm::prefix(Claude, &exe, "2.1.351", &launch), None);
    assert_eq!(npm::prefix(Codex, &exe, "2.1.352", &launch), None);
    fs::write(&manifest, br#"{"name":"other","bin":{"claude":"bin/claude.exe"},"version":"2.1.352"}"#).unwrap();
    assert_eq!(npm::prefix(Claude, &exe, "2.1.352", &launch), None);
    fs::remove_dir_all(base).unwrap();
}
