#![allow(clippy::unwrap_used, clippy::panic)]
use crossbeam_channel::{bounded, Receiver};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use syntra_host::{client, proto::*, HostEvent, HostHandle};

struct Host {
    handle: HostHandle,
    events: Receiver<HostEvent>,
    process: ProcessId,
    created: Vec<String>,
}

impl Host {
    fn new() -> Self {
        let (tx, events) = bounded(256);
        let handle = client::spawned(
            env!("CARGO_BIN_EXE_syntra-hostd"),
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        )
        .unwrap();
        let host = Self { handle, events, process: ProcessId(0), created: Vec::new() };
        assert!(matches!(host.next(), HostEvent::Ready(_)));
        host
    }

    fn next(&self) -> HostEvent {
        self.events.recv_timeout(Duration::from_secs(22)).unwrap()
    }

    fn start(&mut self, plan: &Launch) {
        let started = Instant::now();
        self.process = self.handle.spawn(plan.clone());
        match self.next() {
            HostEvent::Spawned { process, .. } => assert_eq!(process, self.process),
            HostEvent::SpawnFailed { error, .. } => panic!("OpenCode startup failed: {error}"),
            _ => panic!("Unexpected startup event"),
        }
        println!("OpenCode ready with event subscription in {} ms", started.elapsed().as_millis());
    }

    fn call(&mut self, method: &str, path: &str, directory: &Path) -> Value {
        let mut request = json!({"id": 42,"method":method,"path":path,"directory":directory});
        if method == "POST" {
            request["body"] = json!({"permission":[{"permission":"*","pattern":"*","action":"ask"}]});
        }
        assert!(self.handle.write_line(self.process, serde_json::to_vec(&request).unwrap(), false, Some("probe".into())));
        let mut written = false;
        let mut result: Option<Value> = None;
        while !written || result.is_none() || method == "POST" && !self.created.iter().any(|id| result.as_ref().is_some_and(|session| session["id"] == *id)) {
            match self.next() {
                HostEvent::Written { .. } => written = true,
                HostEvent::Line { process, bytes } if process == self.process => {
                    let mut line: Value = serde_json::from_slice(&bytes).unwrap();
                    if line["id"] == 42 {
                        assert_eq!(line["status"], 200, "{method} {path}");
                        result = Some(line["body"].take());
                    } else if line["event"]["type"] == "session.created" {
                        self.created.push(line["event"]["properties"]["info"]["id"].as_str().unwrap().into());
                    }
                }
                _ => panic!("Unexpected host event during {method} {path}"),
            }
        }
        result.unwrap()
    }

    fn measure(&self, count: u32) {
        let usage = || {
            let request = self.handle.request(Request::ProcessUsage);
            loop {
                match self.next() {
                    HostEvent::Reply { id, result: Ok(Reply::ProcessUsage(snapshot)) } if id == request => {
                        assert!(!snapshot.partial && !snapshot.members.is_empty());
                        assert!(snapshot.members.iter().all(|(process, _)| *process == self.process));
                        return snapshot.members;
                    }
                    HostEvent::Line { .. } => {}
                    _ => panic!("Unexpected process usage event"),
                }
            }
        };
        std::thread::sleep(Duration::from_secs(10));
        let mut before = usage();
        let mut cpu = [0.0; 3];
        let mut memory = [0.0; 3];
        let mut processes = [0; 3];
        for i in 0..3 {
            let now = Instant::now();
            std::thread::sleep(Duration::from_secs(5));
            let after = usage();
            let ns = after
                .iter()
                .map(|(_, c)| {
                    let previous = before.iter().find(|(_, b)| (b.pid, b.started) == (c.pid, c.started)).map_or(0, |(_, b)| b.cpu_ns);
                    c.cpu_ns.saturating_sub(previous)
                })
                .sum::<u64>();
            cpu[i] = ns as f64 * 100.0 / now.elapsed().as_nanos() as f64;
            memory[i] = after.iter().map(|(_, c)| c.resident.unwrap()).sum::<u64>() as f64 / 1048576.0;
            processes[i] = after.len();
            before = after;
        }
        cpu.sort_by(f64::total_cmp);
        memory.sort_by(f64::total_cmp);
        println!("{count} sessions, {processes:?} processes, median {:.1} MiB resident, median {:.2}% of one core (range {:.2}–{:.2}%), 10 s warm-up + 3 x 5 s idle", memory[1], cpu[1], cpu[0], cpu[2]);
    }

    fn stop(&self) {
        assert!(self.handle.send(ToHost::Kill { process: self.process, grace_ms: 0 }));
        loop {
            match self.next() {
                HostEvent::Exited { cleanup: Cleanup::Complete, truncated: false, stderr_tail, .. } if stderr_tail.is_empty() => break,
                HostEvent::Line { .. } => {}
                _ => panic!("Incomplete local server cleanup"),
            }
        }
    }
}

fn verify(root: &Path, binary: &Path) {
    let a = root.join("first & shared");
    let b = root.join("second");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    for path in [root, &a, &b].into_iter().filter(|_| std::env::var_os("SYNTRA_OPENCODE_TEST_PLAIN").is_none()) {
        assert!(Command::new("git").args(["init", "--quiet"]).current_dir(path).status().unwrap().success());
        assert!(Command::new("git").args(["-c", "user.name=Syntra", "-c", "user.email=syntra@example.invalid", "commit", "--allow-empty", "--quiet", "-m"]).arg(path.file_name().unwrap()).current_dir(path).status().unwrap().success());
    }
    let plan =
        Launch { program: Program::Named("opencode".into()), args: ["serve", "--hostname", "127.0.0.1", "--port", "0"].map(String::from).into(), cwd: root.to_string_lossy().into(), env: vec![("SYNTRA_OPENCODE_PATH".into(), Some(binary.to_string_lossy().into()))] };
    let mut host = Host::new();
    host.start(&plan);
    assert_eq!(host.call("GET", "/global/health", root)["version"], "2.7.0");
    assert!(host.call("GET", "/provider", &a)["all"].is_array());
    assert!(host.call("GET", "/provider/auth", &a).is_object());
    assert!(host.call("GET", "/agent", &a).is_array());
    assert!(host.call("GET", "/command", &a).is_array());
    let mut ids = Vec::new();
    for dir in [&a, &a, &b] {
        let session = host.call("POST", "/session", dir);
        let id = session["id"].as_str().unwrap().to_owned();
        assert_eq!(session["directory"], json!(dir));
        assert!(!ids.contains(&id));
        ids.push(id);
        if ids.len() == 1 {
            host.measure(1);
        }
    }
    assert!(host.call("GET", "/session/status", &a).is_object());
    assert!(host.call("GET", "/session?limit=1", &a).as_array().is_some_and(|items| items.len() == 1));
    assert!(ids.iter().all(|id| host.created.contains(id)));
    host.measure(3);
    host.stop();
    host.start(&plan);
    for (id, dir) in ids.iter().zip([&a, &a, &b]) {
        let session = host.call("GET", &format!("/session/{id}"), dir);
        assert_eq!(session["id"], *id);
        assert_eq!(session["directory"], json!(dir));
    }
    host.stop();
    assert!(host.handle.shutdown(Duration::from_secs(2)));
    assert!(matches!(host.next(), HostEvent::Drained { cleanup: Cleanup::Complete }));
}

#[test]
#[ignore = "requires SYNTRA_OPENCODE_TEST_EXE pointing at an official 2.7.0 binary"]
fn isolated_opencode_transport() {
    let binary = PathBuf::from(std::env::var_os("SYNTRA_OPENCODE_TEST_EXE").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    if let Some(home) = std::env::var_os("SYNTRA_OPENCODE_TEST_CHILD") {
        let root = PathBuf::from(home);
        assert_eq!(std::env::current_dir().unwrap(), root);
        let workspaces = root.join("projects");
        std::fs::create_dir(&workspaces).unwrap();
        verify(&workspaces, &binary);
        return;
    }
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).unwrap();
    let root = std::env::temp_dir().join(format!("syntra-oc-{:x}", u64::from_ne_bytes(bytes)));
    std::fs::create_dir(&root).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.env_clear().current_dir(&root).args(["--ignored", "--exact", "isolated_opencode_transport", "--nocapture"]);
    for key in ["SystemRoot", "PATH", "PATHEXT", "ComSpec"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let home = root.join("home");
    std::fs::create_dir(&home).unwrap();
    cmd.env("SYNTRA_OPENCODE_TEST_CHILD", &root);
    for key in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR"] {
        cmd.env(key, &home);
    }
    for key in ["XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        cmd.env(key, root.join(key));
    }
    cmd.env("SYNTRA_OPENCODE_TEST_EXE", binary).env("OPENCODE_CONFIG_CONTENT", r#"{"snapshot":false}"#);
    cmd.env("SYNTRA_PATH_ONLY", "1")
        .env("SYNTRA_ISOLATED_DISCOVERY", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "http://127.0.0.1:1")
        .env("NO_PROXY", "localhost,127.0.0.1");
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        cmd.env(key, "http://127.0.0.1:1");
    }
    if std::env::var_os("SYNTRA_OPENCODE_TEST_PLAIN").is_some() {
        cmd.env("SYNTRA_OPENCODE_TEST_PLAIN", "1");
        #[cfg(windows)]
        cmd.env("PATH", PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32"));
    }
    for key in [
        "OPENCODE_DISABLE_MODELS_FETCH",
        "OPENCODE_DISABLE_AUTOUPDATE",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
        "OPENCODE_DISABLE_FILEWATCHER",
        "OPENCODE_DISABLE_FFF",
        "OPENCODE_DISABLE_DEFAULT_PLUGINS",
        "OPENCODE_DISABLE_LSP_DOWNLOAD",
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_PROJECT_INSTRUCTIONS",
        "OPENCODE_DISABLE_EXTERNAL_SKILLS",
        "OPENCODE_DISABLE_SHARE",
        "OPENCODE_DISABLE_TERMINAL_TITLE",
    ] {
        cmd.env(key, "true");
    }
    let status = cmd.status().unwrap();
    assert!(root.is_absolute() && root.parent() == Some(std::env::temp_dir().as_path()) && !root.is_symlink());
    for _ in 0..15 {
        if std::fs::remove_dir_all(&root).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!root.exists());
    assert!(status.success());
}
