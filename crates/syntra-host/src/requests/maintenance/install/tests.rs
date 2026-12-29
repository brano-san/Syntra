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
        assert_eq!(Installer::WinGet.command(provider, true).is_some(), provider == Claude);
        for windows in [false, true] {
            assert_eq!(Installer::Npm.command(provider, windows), Some(provider.install_command()));
            for method in Installer::ALL {
                assert!(method.command(ProviderKind::Acp(AcpAgent::OpenCode), windows).is_none());
            }
        }
        let stopped = AtomicBool::new(true);
        assert_eq!(install(provider, Installer::Official, &stopped).unwrap_err().kind, HostErrorKind::Cancelled);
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

#[cfg(unix)]
#[test]
fn isolated_npm_installs_only_to_the_chosen_prefix_and_rechecks_the_real_launcher() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = std::env::temp_dir().join(format!("syntra-install-test-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    let bin = root.join(".local/bin");
    let npm = root.join(".local/lib/node_modules/npm");
    let script = npm.join("bin/npm-cli.js");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(npm.join("bin")).unwrap();
    fs::write(npm.join("package.json"), br#"{"name":"npm","version":"10.9.4"}"#).unwrap();
    fs::write(&script, b"#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&script, bin.join("npm")).unwrap();
    let node = bin.join("node");
    fs::write(
        &node,
        br#"#!/bin/sh
set -eu
[ "$2" = "install" ]
[ "$3" = "--global" ]
[ "$4" = "--prefix=$PWD/.local" ]
printf '#!/bin/sh\necho "codex-cli 1.2.3"\n' > .local/bin/codex
/bin/chmod 700 .local/bin/codex
"#,
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o700)).unwrap();
    let mut launch = Launch { program: Program::Named("codex".into()), args: vec![], env: vec![("PATH".into(), Some(bin.to_str().unwrap().into()))], cwd: root.to_str().unwrap().into() };
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    launch.cwd = project.to_string_lossy().into();
    absent(&mut launch).unwrap();
    launch.cwd = root.to_string_lossy().into();
    let (exe, operation) = command(&launch, Codex, Installer::Npm).unwrap();
    assert_eq!(Path::new(&exe), node.as_path());
    assert_eq!(operation.args.last().map(String::as_str), Some("@openai/codex@latest"));
    assert!(operation.args.iter().any(|a| a == "--ignore-scripts"));
    let status = std::process::Command::new(exe).env_clear().current_dir(&operation.cwd).args(&operation.args).status().unwrap();
    assert!(status.success());
    launch.program = Program::Path(bin.join("codex").to_string_lossy().into());
    assert_eq!(absent(&mut launch).unwrap_err().kind, HostErrorKind::AlreadyExists);
    let (executable, _) = prepare(launch, Codex).unwrap();
    assert_eq!(Path::new(&executable), bin.join("codex"));
    let output = std::process::Command::new(executable).env_clear().arg("--version").output().unwrap();
    assert!(output.status.success());
    assert_eq!(parse_version(Codex, &output.stdout).as_deref(), Some("1.2.3"));
    fs::remove_dir_all(&root).unwrap();
}
