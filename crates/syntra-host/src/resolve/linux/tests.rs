#![allow(clippy::unwrap_used)]
use super::*;
use std::fs;

#[test]
fn refresh_rereads_profile_and_does_not_cache_timeouts() {
    let cache = Mutex::new(None);
    let read = |refresh, value: Option<&str>| cached_path(&cache, refresh, "/home/user", || value.map(str::to_owned));
    assert!(read(false, Some("/first")).ends_with(":/first"));
    assert!(read(true, Some("/new")).ends_with(":/new"));
    read(true, None);
    assert!(read(false, Some("/recovered")).ends_with(":/recovered"));
    assert_eq!(size_of::<libc::c_char>(), 1);
    assert_eq!(account().1, identity().1.unwrap());
}

#[test]
fn single_nvm_version_is_available_without_an_interactive_shell() {
    let home = env::temp_dir().join(format!("syntra-nvm-{}", std::process::id()));
    let bin = home.join(".nvm/versions/node/v24.0.0/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(home.join(".bashrc"), "case $- in *i*) ;; *) return;; esac\nexport PATH=$HOME/.nvm/versions/node/v24.0.0/bin:$PATH").unwrap();
    std::os::unix::fs::symlink("/bin/echo", bin.join("node")).unwrap();
    fs::write(bin.join("codex"), b"#!/usr/bin/env node\n// on Windows we exec codex.exe instead\n").unwrap();
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).unwrap();
    let dir = nvm_bin(&home).unwrap();
    assert_eq!(find("codex", &[dir], &home, 0).unwrap(), bin.join("codex").canonicalize().unwrap());
    fs::create_dir(home.join(".nvm/versions/node/v22.0.0")).unwrap();
    assert_eq!(nvm_bin(&home), None);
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
