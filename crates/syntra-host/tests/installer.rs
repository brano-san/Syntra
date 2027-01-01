#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::panic)]
use std::fs;
use std::process::{Command, Stdio};
use syntra_core::event::ProviderKind;
use syntra_core::maintenance::{InstallCause, InstallError, InstallProgress, Installer};
use syntra_host::{frame, proto::*};

#[test]
fn isolated_npm_installs_only_to_the_chosen_prefix_and_rechecks_the_real_launcher() {
    install_with(ProviderKind::Codex, ".local", "$HOME/.local/bin");
    install_with(ProviderKind::Kimi, ".local", "$HOME/.local/bin");
}

#[test]
fn the_only_nvm_version_is_offered_previewed_and_used_while_project_tools_are_ignored() {
    install_with(ProviderKind::Codex, ".nvm/versions/node/v22.0.0", "$HOME/work/app/node_modules/.bin");
}

fn install_with(provider: ProviderKind, node_root: &str, login_path: &str) {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let kimi = provider == ProviderKind::Kimi;
    let name = provider.program();
    let (old, node_version, output, package) = if kimi { ("v24.14.1", "v24.15.0", "2.12.0", "@moonshot-ai/kimi-code") } else { ("v17.9.1", "v18.0.0", "codex-cli 1.2.3", "@openai/codex") };
    let root = std::env::temp_dir().join(format!("syntra-install-test-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let node_root = root.join(node_root);
    let bin = node_root.join("bin");
    let npm = node_root.join("lib/node_modules/npm");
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
        r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then
    if [ -f old-node ]; then echo OLD; else echo CURRENT; fi
    exit 0
fi
if [ -f fail ]; then echo "secret-value network error" >&2; exit 17; fi
[ "$2" = "install" ]
[ "$3" = "--global" ]
[ "$4" = "--prefix=$PWD/.local" ]
/bin/mkdir -p .local/bin
printf '#!/bin/sh\necho "OUTPUT"\n' > .local/bin/NAME
/bin/chmod 700 .local/bin/NAME
"#
        .replace("OLD", old)
        .replace("CURRENT", node_version)
        .replace("OUTPUT", output)
        .replace("NAME", name),
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o700)).unwrap();
    let project = root.join("work/app/node_modules/.bin");
    fs::create_dir_all(&project).unwrap();
    fs::copy(&node, project.join("node")).unwrap();
    symlink(&script, project.join("npm")).unwrap();
    for profile in [".profile", ".bash_profile", ".zprofile"] {
        fs::write(root.join(profile), format!("export PATH={login_path}\n")).unwrap();
    }
    let process_path = root.join("empty");
    fs::create_dir(&process_path).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").env_clear().env("SYNTRA_ISOLATED_DISCOVERY", "1").env("HOME", &root).env("PATH", &process_path).current_dir(&root).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut buf = Vec::new();
    let FromHost::Welcome { facts } = frame::read_frame(&mut reader, &mut buf).unwrap() else { panic!() };
    assert_eq!(facts.home, root.to_str().unwrap());
    let plan = Launch { program: Program::Named(name.into()), args: vec![], cwd: root.join("work").to_str().unwrap().into(), env: vec![] };
    frame::write_frame(&mut writer, &ToHost::Spawn { process: ProcessId(1), launch: plan }, &mut buf).unwrap();
    let FromHost::SpawnFailed { error, .. } = frame::read_frame(&mut reader, &mut buf).unwrap() else { panic!() };
    assert_eq!(error.kind, HostErrorKind::CliMissing(syntra_core::maintenance::InstallTools { npm: true, winget: false }));
    let mut request = |n, request| {
        let id = RequestId(n);
        frame::write_frame(&mut writer, &ToHost::Request { id, request }, &mut buf).unwrap();
        let mut events = Vec::new();
        loop {
            let FromHost::Reply { id: received, result } = frame::read_frame(&mut reader, &mut buf).unwrap() else { panic!() };
            assert_eq!(received, id);
            match result.unwrap() {
                Reply::InstallProgress(event) => events.push(event),
                result => return (result, events),
            }
        }
    };
    fs::write(root.join("old-node"), b"").unwrap();
    let Reply::Inventory(old) = request(1, Request::InspectInstall(provider)).0 else { panic!() };
    assert!(!old.commands.iter().any(|(method, _)| *method == Installer::Npm));
    fs::remove_file(root.join("old-node")).unwrap();
    let Reply::Inventory(current) = request(2, Request::InspectInstall(provider)).0 else { panic!() };
    let offers_official = current.commands.iter().any(|(method, text)| *method == Installer::Official && text.contains("https://code.kimi.com/kimi-code/install.sh"));
    if facts.uid == Some(0) {
        assert!(current.commands.is_empty());
    } else {
        let (_, preview) = current.commands.into_iter().find(|(method, _)| *method == Installer::Npm).unwrap();
        assert!(preview.starts_with(&format!("'{}' '{}'", node.display(), script.display())));
        assert!(preview.ends_with(&format!("'{package}@latest'")) && preview.contains("'--ignore-scripts'"));
        let install = Request::ReviewedInstall { provider, installer: Installer::Npm, preview };
        fs::write(root.join("fail"), b"").unwrap();
        let (failed, events) = request(3, install.clone());
        assert_eq!(failed, Reply::InstallFailed(InstallError::Failed { code: Some(17), cause: InstallCause::Network }));
        assert_eq!(events, [InstallProgress::Started, InstallProgress::Diagnostic(InstallCause::Network), InstallProgress::Exit(Some(17))]);
        fs::remove_file(root.join("fail")).unwrap();
        let (reply, events) = request(4, install);
        assert_eq!(events, [InstallProgress::Started, InstallProgress::Exit(Some(0))]);
        let Reply::Maintenance(report) = reply else { panic!("{reply:?}") };
        assert_eq!(report.executable, root.join(".local/bin").join(name).to_str().unwrap());
        assert_eq!(report.installed.as_deref(), output.split(' ').next_back());
    }
    if kimi && facts.uid != Some(0) && std::path::Path::new("/usr/bin/curl").is_file() {
        assert!(offers_official);
    }
    frame::write_frame(&mut writer, &ToHost::Goodbye { grace_ms: 100 }, &mut buf).unwrap();
    assert!(matches!(frame::read_frame(&mut reader, &mut buf).unwrap(), FromHost::Drained { cleanup: Cleanup::Complete }));
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(&root).unwrap();
}
