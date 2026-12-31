#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("ls-{}", &syntra_core::ids::NativeId::unique().as_str()[..8]));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_second_start_shows_the_open_window_and_sigterm_closes_it() {
    let server = Command::new("Xvfb").args(["-displayfd", "1", "-nolisten", "tcp", "-nolisten", "unix", "-screen", "0", "1280x800x24"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(server) = server else {
        println!("skipped: Xvfb is not installed");
        return;
    };
    let mut server = Process(server);
    let mut number = String::new();
    BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut number).unwrap();
    let folder = Folder::new();
    let runtime = folder.0.join("run");
    std::fs::create_dir(&runtime).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let start = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_syntra"));
        command.env_clear().env("DISPLAY", format!(":{}", number.trim())).env("HOME", &folder.0).env("PATH", folder.0.join("bin")).env("XDG_RUNTIME_DIR", &runtime).env("SYNTRA_DATA", folder.0.join("data"));
        Process(command.stdout(Stdio::null()).spawn().unwrap())
    };
    let finish = |process: &mut Process| -> ExitStatus { wait("exit", || process.0.try_wait().unwrap()) };

    let mut first = start();
    wait("the first window", || folder.0.join("data/syntra.db").exists().then_some(()));
    std::thread::sleep(Duration::from_secs(1));
    let began = Instant::now();
    assert!(finish(&mut start()).success());
    assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
    assert!(first.0.try_wait().unwrap().is_none());

    let stop = |process: &mut Process| {
        // SAFETY: The signal goes to the child, which has not been reaped.
        unsafe { libc::kill(process.0.id() as libc::pid_t, libc::SIGTERM) };
        assert!(finish(process).success());
    };
    stop(&mut first);
    let mut next = start();
    std::thread::sleep(Duration::from_secs(2));
    assert!(next.0.try_wait().unwrap().is_none());
    stop(&mut next);
}
