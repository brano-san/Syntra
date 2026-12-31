#![allow(clippy::unwrap_used)]
use super::*;
use syntra_core::event::{
    AcpAgent,
    ProviderKind::{Claude, Codex},
};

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
                assert!(method.command(ProviderKind::Acp(AcpAgent::OpenCode), windows).is_none());
            }
        }
        let stopped = AtomicBool::new(true);
        assert_eq!(install(provider, Installer::Official, None, &stopped, &mut |_| {}).unwrap_err().kind, HostErrorKind::Cancelled);
    }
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

#[cfg(windows)]
#[test]
fn winget_is_previewed_from_the_same_folders_that_detect_it() {
    let dir = std::env::temp_dir().join(format!("syntra-winget-list-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let folder = dir.to_str().unwrap().to_owned();
    let launch = Launch { program: Program::Named("codex".into()), args: vec![], cwd: folder.clone(), env: vec![("PATH".into(), Some(folder.clone()))] };
    let stop = AtomicBool::new(false);
    let absent = command(&launch, Codex, Installer::WinGet, &stop);
    std::fs::write(dir.join("winget.exe"), []).unwrap();
    let tools = resolve::install_tools("codex", Some(folder));
    let found = command(&launch, Codex, Installer::WinGet, &stop);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(absent.unwrap_err().kind, HostErrorKind::NotFound);
    assert!(tools.winget);
    assert_eq!(Path::new(&found.unwrap().0), dir.join("winget.exe"));
}
