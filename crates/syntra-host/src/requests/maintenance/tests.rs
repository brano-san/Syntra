#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::event::ProviderKind::{Claude, Codex};

fn report() -> Report {
    Report { executable: "/bin/codex".into(), installed: Some("0.9.9".into()), latest: Some("0.10.0".into()), method: Method::Npm, channel: Some("latest".into()), issue: None, ticket: None }
}

#[test]
fn accepts_only_identifiable_versions_without_command_output() {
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
fn zero_exit_still_requires_the_expected_version_installation_and_channel() {
    let mut report = report();
    let ticket = Ticket { provider: Codex, executable: report.executable.clone(), installed: "0.9.9".into(), latest: "0.10.0".into(), method: Method::Npm, channel: "latest".into() };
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
