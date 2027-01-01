#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::{InstallError, InstallProgress, Installer, Method};
use syntra_host::{frame, proto::*};

#[test]
#[ignore = "Downloads the official npm package to a new disposable profile"]
fn qwen_installs_into_a_disposable_profile_and_verifies_the_same_launcher() {
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    assert!(node.is_absolute() && node.is_file());
    let home = std::env::temp_dir().join(format!("syntra-qwen-install-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let roaming = home.join("roaming");
    let local = home.join("local");
    fs::create_dir(&roaming).unwrap();
    fs::create_dir(&local).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_syntra-hostd"));
    command.arg("serve").env_clear().current_dir(&home).stdin(Stdio::piped()).stdout(Stdio::piped());
    for key in ["SystemRoot", "ProgramFiles", "PATHEXT", "ComSpec", "USERNAME"] {
        command.env(key, std::env::var_os(key).unwrap());
    }
    for key in ["HOME", "USERPROFILE", "TEMP", "TMP"] {
        command.env(key, &home);
    }
    command.env("APPDATA", &roaming).env("LOCALAPPDATA", &local).env("PATH", node.parent().unwrap()).env("SYNTRA_ISOLATED_DISCOVERY", "1");
    let mut child = command.spawn().unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut buf = Vec::new();
    let FromHost::Welcome { facts } = frame::read_frame(&mut reader, &mut buf).unwrap() else { panic!() };
    assert_eq!(PathBuf::from(facts.home), home);
    let mut request = |n, request| {
        let id = RequestId(n);
        frame::write_frame(&mut writer, &ToHost::Request { id, request }, &mut buf).unwrap();
        let mut events = Vec::new();
        loop {
            let FromHost::Reply { id: actual, result } = frame::read_frame(&mut reader, &mut buf).unwrap() else { panic!() };
            assert_eq!(actual, id);
            match result.unwrap() {
                Reply::InstallProgress(event) => events.push(event),
                reply => return (reply, events),
            }
        }
    };
    let provider = ProviderKind::Qwen;
    let Reply::Inventory(inventory) = request(1, Request::InspectInstall(provider)).0 else { panic!() };
    let [(Installer::Npm, preview)] = inventory.commands.as_slice() else { panic!("no reviewed npm command") };
    assert!(preview.contains(roaming.join("npm").to_str().unwrap()) && preview.contains("--ignore-scripts") && preview.ends_with("'@qwen-code/qwen-code@latest'"));
    let install = |preview| Request::ReviewedInstall { provider, installer: Installer::Npm, preview };
    assert_eq!(request(2, install("unreviewed".into())), (Reply::InstallFailed(InstallError::Changed), vec![]));
    let (result, progress) = request(3, install(preview.clone()));
    assert!(progress.contains(&InstallProgress::Started) && progress.contains(&InstallProgress::Exit(Some(0))), "{progress:?}");
    let Reply::Maintenance(report) = result else { panic!("installation was not verified") };
    assert_eq!(report.issue, None);
    assert_eq!(report.method, Method::Npm);
    assert_eq!(PathBuf::from(&report.executable), roaming.join("npm/node_modules/@qwen-code/qwen-code/cli-entry.js"));
    assert!(report.installed.as_deref().is_some_and(|version| !provider.cli_below_minimum(version)));
    let launch = Launch { program: Program::Named("qwen".into()), args: vec![], env: vec![], cwd: home.to_str().unwrap().into() };
    let Reply::Maintenance(recheck) = request(4, Request::CliVersion { launch, provider }).0 else { panic!("no CLI version") };
    assert_eq!(report.executable, recheck.executable);
    assert_eq!(report.installed, recheck.installed);
    frame::write_frame(&mut writer, &ToHost::Goodbye { grace_ms: 1000 }, &mut buf).unwrap();
    assert!(matches!(frame::read_frame(&mut reader, &mut buf).unwrap(), FromHost::Drained { cleanup: Cleanup::Complete }));
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(&home).unwrap();
}
