#![allow(clippy::unwrap_used)]
use super::*;
use std::time::Instant;

struct Wake;
impl Waker for Wake {
    fn wake(&self) {}
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("si-{}", &syntra_core::ids::NativeId::unique().as_str()[..8]));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_second_start_reaches_the_window_that_owns_the_folder() {
    let folder = Folder::new();
    let path = address(&folder.0, &folder.0.join("syntra.db")).unwrap();
    assert!(!ask(&path, "early"));
    drop(UnixListener::bind(&path).unwrap());
    assert!(path.exists() && !ask(&path, "stale"));

    let (outbox, inbox) = channel();
    listen_at(&outbox, path.clone(), Arc::new(Wake)).unwrap();
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let requests = inbox.requests.clone();
    let window = std::thread::spawn(move || {
        [0, 1].map(|_| {
            let activation = requests.recv_timeout(Duration::from_secs(5)).unwrap();
            let token = activation.token.clone();
            activation.accept();
            token
        })
    });
    let began = Instant::now();
    assert!(ask(&path, "token-3") && ask(&path, ""));
    assert!(began.elapsed() < Duration::from_secs(1));
    assert_eq!(window.join().unwrap(), [Some("token-3".to_owned()), None]);
    drop(inbox);
    assert!(!path.exists() && !ask(&path, "closed"));
}

#[test]
fn a_silent_window_refuses_and_a_closed_one_leaves_no_socket() {
    let folder = Folder::new();
    let path = address(&folder.0, &folder.0.join("syntra.db")).unwrap();
    let (outbox, inbox) = channel();
    listen_at(&outbox, path.clone(), Arc::new(Wake)).unwrap();
    assert!(!ask(&path, ""));
    drop(inbox);
    let (outbox, inbox) = channel();
    drop(inbox);
    listen_at(&outbox, path.clone(), Arc::new(Wake)).unwrap();
    assert!(!path.exists());
}

#[test]
fn a_malformed_token_is_dropped() {
    let folder = Folder::new();
    let path = address(&folder.0, &folder.0.join("syntra.db")).unwrap();
    let (outbox, inbox) = channel();
    listen_at(&outbox, path.clone(), Arc::new(Wake)).unwrap();
    let requests = inbox.requests.clone();
    let window = std::thread::spawn(move || {
        let activation = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        let token = activation.token.clone();
        activation.accept();
        token
    });
    assert!(ask(&path, "token\0"));
    assert_eq!(window.join().unwrap(), None);
}

#[test]
fn each_data_folder_has_its_own_address() {
    let (one, two) = (Folder::new(), Folder::new());
    let runtime = Path::new("/run/user/1000");
    let first = address(runtime, &one.0.join("syntra.db")).unwrap();
    assert_ne!(first, address(runtime, &two.0.join("syntra.db")).unwrap());
    let link = two.0.join("link");
    std::os::unix::fs::symlink(&one.0, &link).unwrap();
    assert_eq!(first, address(runtime, &link.join("syntra.db")).unwrap());
    assert!(address(runtime, &one.0.join("missing/syntra.db")).is_none());
}
