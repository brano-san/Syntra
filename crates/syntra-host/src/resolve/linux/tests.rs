#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;

#[test]
fn account_uses_native_c_char_and_matches_the_target_identity() {
    assert_eq!(size_of::<libc::c_char>(), 1);
    assert_eq!(account().1, identity().1.unwrap());
}

#[test]
fn nvm_uses_the_only_matching_cli_across_node_versions_without_an_interactive_shell() {
    let home = env::temp_dir().join(format!("syntra-nvm-{}", std::process::id()));
    let bin = home.join(".nvm/versions/node/v24.0.0/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(home.join(".bashrc"), "case $- in *i*) ;; *) return;; esac\nexport PATH=$HOME/.nvm/versions/node/v24.0.0/bin:$PATH").unwrap();
    std::os::unix::fs::symlink("/bin/echo", bin.join("node")).unwrap();
    fs::write(bin.join("codex"), b"#!/usr/bin/env node\n// on Windows we exec codex.exe instead\n").unwrap();
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).unwrap();
    let dir = nvm_bin(&home, "codex").unwrap();
    assert_eq!(find("codex", &[dir], &home, 0).unwrap(), bin.join("codex").canonicalize().unwrap());
    let other = home.join(".nvm/versions/node/v22.0.0/bin");
    fs::create_dir_all(&other).unwrap();
    std::os::unix::fs::symlink("/bin/echo", other.join("node")).unwrap();
    assert_eq!(nvm_bin(&home, "codex"), Some(bin.clone()));
    assert_eq!(nvm_bin(&home, "claude"), None);
    fs::copy(bin.join("codex"), other.join("codex")).unwrap();
    assert_eq!(nvm_bin(&home, "codex"), None);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn windows_mount_and_cmd_sibling_are_wsl_specific() {
    let path = Path::new("/mnt/d/bin/codex");
    let script = b"#!/usr/bin/env node\n";
    assert!(!foreign(path, script, false));
    assert!(foreign(path, script, true));
    assert!(!foreign(path, b"\x7fELF", true));
    assert!(foreign(path, b"MZ", false));
    let root = env::temp_dir().join(format!("syntra-wsl-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let file = root.join("codex");
    let shim = b"#!/bin/sh\nexec node \"$basedir/node_modules/@openai/codex/bin/codex.js\"";
    assert!(!foreign(&file, shim, true));
    fs::write(root.join("codex.cmd"), []).unwrap();
    assert!(foreign(&file, shim, true));
    assert!(!foreign(&file, shim, false));
    fs::write(&file, b"#!/bin/sh\nexec foo.exe\n").unwrap();
    fs::remove_file(root.join("codex.cmd")).unwrap();
    assert_eq!(check(&file, &[], &root, 0).unwrap_err().kind, HostErrorKind::ForeignExecutable);
    fs::remove_dir_all(root).unwrap();
}
