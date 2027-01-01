#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::event::{
    AcpAgent,
    ProviderKind::{Claude, Codex},
};

#[test]
fn antigravity_only_offers_the_reviewed_official_installer() {
    assert_eq!(Installer::Official.command(ProviderKind::Antigravity, true), Some("irm https://antigravity.google/cli/install.ps1 | iex"));
    assert_eq!(Installer::Official.command(ProviderKind::Antigravity, false), Some("curl -q -fsSL --proto =https https://antigravity.google/cli/install.sh | bash"));
    for windows in [false, true] {
        assert!(Installer::Npm.command(ProviderKind::Antigravity, windows).is_none());
        assert!(Installer::WinGet.command(ProviderKind::Antigravity, windows).is_none());
    }
    assert!(install(ProviderKind::Antigravity, Installer::Official, None, &AtomicBool::new(false), &mut |_| {}).is_err());
}

#[test]
fn installer_commands_stay_in_the_selected_environment() {
    for provider in [Codex, Claude] {
        assert!(Installer::Official.command(provider, true).unwrap().contains(".ps1"));
        assert!(Installer::Official.command(provider, false).unwrap().contains(".sh"));
        assert!(Installer::WinGet.command(provider, false).is_none());
        let package = if provider == Codex { "OpenAI.Codex" } else { "Anthropic.ClaudeCode" };
        assert!(Installer::WinGet.command(provider, true).unwrap().contains(package));
        for windows in [false, true] {
            assert_eq!(Installer::Npm.command(provider, windows), provider.install_command());
            for method in Installer::ALL {
                assert!(method.command(ProviderKind::Acp(AcpAgent::Vibe), windows).is_none());
            }
        }
        let stopped = AtomicBool::new(true);
        assert_eq!(install(provider, Installer::Official, None, &stopped, &mut |_| {}).unwrap_err().kind, HostErrorKind::Cancelled);
    }
}

#[test]
fn kimi_offers_every_official_channel_and_names_its_side_effects() {
    let kimi = ProviderKind::Kimi;
    assert_eq!(Installer::Official.command(kimi, true), Some("irm https://code.kimi.com/kimi-code/install.ps1 | iex"));
    assert_eq!(Installer::Official.command(kimi, false), Some("curl -q -fsSL --proto =https https://code.kimi.com/kimi-code/install.sh | bash"));
    assert!(Installer::WinGet.command(kimi, true).unwrap().contains("--id MoonshotAI.KimiCodeCLI --exact"));
    assert!(Installer::WinGet.command(kimi, false).is_none());
    for windows in [false, true] {
        assert_eq!(Installer::Npm.command(kimi, windows), Some("npm install -g @moonshot-ai/kimi-code@latest"));
        assert!(Installer::Npm.side_effect(kimi, windows).is_none());
        for installer in Installer::ALL {
            assert!(installer.side_effect(Codex, windows).is_none());
        }
    }
    assert!(Installer::Official.side_effect(kimi, true).unwrap().contains("kimi-legacy"));
    assert!(Installer::Official.side_effect(kimi, false).is_none());
    assert!(install(kimi, Installer::Official, None, &AtomicBool::new(false), &mut |_| {}).is_err());
}

#[test]
fn opencode_uses_manual_installation_and_cannot_install_the_legacy_package() {
    let provider = ProviderKind::Acp(AcpAgent::OpenCode);
    for windows in [false, true] {
        assert_eq!(Installer::Npm.command(provider, windows), None);
        assert!(Installer::Official.command(provider, windows).is_none());
        assert!(Installer::WinGet.command(provider, windows).is_none());
    }
    assert!(install(provider, Installer::Npm, None, &AtomicBool::new(false), &mut |_| {}).is_err());
}

#[test]
fn a_new_install_requires_a_missing_executable_and_a_verified_version() {
    let path = std::env::current_exe().unwrap();
    let mut launch = Launch { cwd: path.parent().unwrap().to_string_lossy().into(), program: Program::Path(path.to_string_lossy().into()), args: vec![], env: vec![] };
    assert_eq!(absent(&mut launch).unwrap_err().kind, HostErrorKind::AlreadyExists);
    let mut report = Report { executable: "fixture".into(), installed: None, latest: None, method: Method::Other, channel: None, issue: Some(Issue::Version), ticket: None };
    assert!(verified(report.clone()).is_err());
    report.installed = Some("1.2.3".into());
    report.issue = Some(Issue::Manual);
    assert_eq!(verified(report).unwrap().issue, None);
}

#[test]
fn command_preview_preserves_argument_boundaries_and_literal_dollars() {
    let launch = Launch { program: Program::Named("test".into()), args: vec!["a b".into(), "a'b".into(), "$HOME".into()], cwd: ".".into(), env: Vec::new() };
    let result = preview("a b", &launch);
    if cfg!(windows) {
        assert_eq!(result, "& 'a b' 'a b' 'a''b' '$HOME'");
    } else {
        assert_eq!(result, r"'a b' 'a b' 'a'\''b' '$HOME'");
    }
}

#[test]
fn installer_output_is_bounded_and_only_reports_recognized_events() {
    use std::io::Read;
    use syntra_core::maintenance::InstallCause;
    let tail = "work error\rDownloading https://invalid.example/private\nDownloading...\nExtracting\nSuccessfully installed\n".repeat(300);
    let input = "secret-value net".as_bytes().chain(tail.as_bytes());
    let mut events = Vec::new();
    process::installer_output(input, |event| events.push(event));
    assert_eq!(events, [InstallProgress::Diagnostic(InstallCause::Network), InstallProgress::Downloading, InstallProgress::Extracting, InstallProgress::Installed]);
}

#[cfg(windows)]
#[test]
fn installer_fixture_exit() {
    if std::env::var("SYNTRA_FAKE_INSTALL_EXIT").as_deref() == Ok("17") {
        eprintln!("secret-value network error");
        std::process::exit(17);
    }
}

#[cfg(windows)]
#[test]
fn failed_launch_and_exit_are_reported_without_raw_output() {
    use syntra_core::maintenance::{InstallCause, InstallError};
    let tool = std::env::current_exe().unwrap();
    let args = ["installer_fixture_exit", "--nocapture"];
    let launch = Launch { program: Program::Path(tool.to_string_lossy().into_owned()), args: args.into_iter().map(str::to_owned).collect(), cwd: std::env::temp_dir().to_string_lossy().into_owned(), env: vec![("SYNTRA_FAKE_INSTALL_EXIT".into(), Some("17".into()))] };
    let stop = AtomicBool::new(false);
    let mut events = Vec::new();
    assert_eq!(process::installer(tool.to_str().unwrap(), &launch, Duration::from_secs(5), &stop, &mut |event| events.push(event)), Err(InstallError::Failed { code: Some(17), cause: InstallCause::Network }));
    assert_eq!(events, [InstallProgress::Started, InstallProgress::Diagnostic(InstallCause::Network), InstallProgress::Exit(Some(17))]);
    events.clear();
    assert!(matches!(process::installer("not-a-real-installer", &launch, Duration::from_secs(5), &stop, &mut |event| events.push(event)), Err(InstallError::Launch(_))));
    assert!(events.is_empty());
}
