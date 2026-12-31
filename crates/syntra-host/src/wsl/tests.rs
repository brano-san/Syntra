use super::*;

#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn installer_verifies_before_publication() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::path::PathBuf;
    #[cfg(windows)]
    let shell = {
        let installed = std::env::var_os("ProgramFiles").map(|folder| PathBuf::from(folder).join("Git"));
        let on_path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).flat_map(|folder| folder.ancestors().take(3).map(PathBuf::from).collect::<Vec<_>>()).collect::<Vec<_>>();
        let found = installed.into_iter().chain(on_path).map(|folder| folder.join("usr/bin/sh.exe")).find(|shell| shell.is_file());
        found.expect("install Git for Windows: this test runs the helper installer with its usr/bin/sh.exe")
    };
    #[cfg(unix)]
    let shell = PathBuf::from("/bin/sh");
    let root = std::env::temp_dir().join(format!("syntra install {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let installer = format!("export HOME=\"$PWD\" PATH=/usr/bin:/bin\n{INSTALL}");
    let deliver = |bytes: &[u8], version: &str| {
        let mut child = Command::new(&shell).current_dir(&root).args(["-c", &installer, "syntra-install", version, hash]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        child.wait_with_output().unwrap()
    };
    let path = |version: &str| root.join(format!(".local/share/syntra/{version}-{hash}/syntra-hostd"));
    assert!(deliver(b"abc", "1.0").status.success());
    assert!(root.join(".local/share/syntra/attachments").is_dir());
    assert!(!deliver(b"invalid", "1.0").status.success());
    assert_eq!(std::fs::read(path("1.0")).unwrap(), b"abc");
    assert!(deliver(b"abc", "2.0").status.success());
    assert!(!path("1.0").exists());
    assert_eq!(std::fs::read(path("2.0")).unwrap(), b"abc");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(path("2.0")).unwrap().permissions().mode() & 0o777, 0o755);
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn localized_utf16_and_spaces() {
    let bytes = "\u{feff}  NAME                   STATE           VERSION\r\n* Ubuntu Dev             Running         2\r\n  Ubuntu                 Остановлено     1\r\n  Тест 24                Not Running     2\r\n\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let mut rows = ["Ubuntu", "Ubuntu Dev", "Тест 24"].map(|name| Distro { registration: name.into(), name: name.into(), state: String::new(), version: 2, default_uid: 1000, default: false });
    merge_states(&mut rows, &bytes);
    assert_eq!(rows[0].state, "Остановлено");
    assert_eq!(rows[1].state, "Running");
    assert!(rows[1].default);
    assert_eq!(rows[2].state, "Not Running");
    assert_eq!(decode(b"dev\n"), "dev");
}

#[test]
fn arguments_are_not_shell_source() {
    let name = "Dev $(exit 4)";
    let path = "/home/dev space/syntra-hostd";
    assert_eq!(args(name, "dev", &[path, "serve"]), ["-d", name, "-u", "dev", "--exec", path, "serve"]);
    let hash = "a".repeat(64);
    let command = install_args(name, "dev", &hash).unwrap_or_default();
    assert_eq!(&command[..7], ["-d", name, "-u", "dev", "--exec", "/bin/sh", "-c"]);
    assert!(!command[7].contains(name));
    assert!(!command[7].contains(&hash));
    assert_eq!(command.last(), Some(&hash.as_str()));
    assert!(install_args(name, "dev", ";exit 1").is_err());
}
