#![allow(clippy::unwrap_used, clippy::panic)]
use std::fs;
use std::path::Path;
use std::time::Duration;
use syntra_host::{HostEvent, client, proto::*};

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn an_isolated_host_finds_providers_only_in_its_own_path() {
    let root = std::env::temp_dir().join(format!("syntra-path-only-{}", std::process::id()));
    let [allowed, installed] = ["allowed", ".local/bin"].map(|folder| root.join(folder));
    for folder in [&allowed, &installed] {
        fs::create_dir_all(folder).unwrap();
    }
    let child = Path::new(env!("CARGO_BIN_EXE_syntra-hostd")).with_file_name("examples").join(format!("child{}", std::env::consts::EXE_SUFFIX));
    let install = |folder: &Path, name: &str| fs::copy(&child, folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))).unwrap();
    install(&installed, "claude");
    install(&installed, "codex");
    fs::write(root.join(".profile"), "PATH=\"$HOME/.local/bin\"\n").unwrap();
    // SAFETY: This binary runs one test and configures its environment before starting the host.
    unsafe {
        std::env::set_var("HOME", &root);
        std::env::set_var("USERPROFILE", &root);
        std::env::set_var("PATH", &allowed);
        std::env::set_var("SYNTRA_PATH_ONLY", "1");
    }
    let (tx, rx) = crossbeam_channel::bounded(64);
    let sink: client::Sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let host = client::spawned(env!("CARGO_BIN_EXE_syntra-hostd"), sink).unwrap();
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), HostEvent::Ready(_)));
    let resolve = |name: &str, path: Option<&Path>| {
        let env = path.map(|path| ("PATH".to_owned(), Some(path.to_string_lossy().into_owned()))).into_iter().collect();
        let id = host.request(Request::Resolve { launch: Launch { program: Program::Named(name.into()), args: vec![], cwd: root.to_string_lossy().into(), env } });
        loop {
            match rx.recv_timeout(WAIT).unwrap() {
                HostEvent::Reply { id: got, result } if got == id => {
                    return result.map(|reply| match reply {
                        Reply::Resolved { executable, .. } => fs::canonicalize(executable).unwrap(),
                        _ => panic!("wrong reply"),
                    });
                }
                HostEvent::Reply { .. } => {}
                _ => panic!("unexpected event"),
            }
        }
    };
    for name in ["claude", "codex"] {
        assert_eq!(resolve(name, None).unwrap_err().kind, HostErrorKind::NotFound, "{name}");
        assert!(resolve(name, Some(&installed)).unwrap().starts_with(fs::canonicalize(&installed).unwrap()));
    }
    install(&allowed, "claude");
    assert!(resolve("claude", None).unwrap().starts_with(fs::canonicalize(&allowed).unwrap()));
    host.shutdown(Duration::from_millis(100));
    drop(host);
    let _ = fs::remove_dir_all(&root);
}
