#![allow(clippy::unwrap_used, clippy::panic)]
use syntra_host::{HostEvent, HostHandle, client, proto::*, frame};
use crossbeam_channel::{bounded, Receiver};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration};
use std::fs;

const WAIT: Duration = Duration::from_secs(10);

#[path = "host/git.rs"]
mod git;
#[path = "host/kimi.rs"]
mod kimi;

fn child_path() -> PathBuf {
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_syntra-hostd"));
    helper.parent().unwrap().join("examples").join(format!("child{}", std::env::consts::EXE_SUFFIX))
}

fn launch(args: &[&str]) -> Launch {
    Launch { program: Program::Path(child_path().to_string_lossy().into()), args: args.iter().map(|s| s.to_string()).collect(), cwd: std::env::current_dir().unwrap().to_string_lossy().into(), env: Vec::new() }
}

fn start(pipes: bool) -> (HostHandle, Receiver<HostEvent>) {
    let (tx, rx) = bounded(256);
    let sink: client::Sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    #[cfg(windows)]
    let local = !pipes;
    #[cfg(unix)]
    let local = {
        let _ = pipes;
        false
    };
    let host = if local { syntra_host::local::start(sink) } else { client::spawned(env!("CARGO_BIN_EXE_syntra-hostd"), sink) }.unwrap();
    assert!(matches!(next(&rx), HostEvent::Ready(_)));
    (host, rx)
}

fn next(rx: &Receiver<HostEvent>) -> HostEvent {
    match rx.recv_timeout(WAIT).unwrap() {
        HostEvent::SpawnFailed { error, .. } | HostEvent::Lost { reason: error } | HostEvent::Refused(error) => panic!("{error:?}"),
        e => e,
    }
}

fn spawned(host: &HostHandle, rx: &Receiver<HostEvent>, launch: Launch) -> ProcessId {
    let id = host.spawn(launch);
    assert!(matches!(next(rx),HostEvent::Spawned{process,..} if process==id));
    id
}

fn shutdown(host: &HostHandle, rx: &Receiver<HostEvent>) {
    assert!(host.shutdown(Duration::from_millis(100)));
    assert!(matches!(next(rx), HostEvent::Drained { cleanup: Cleanup::Complete }));
}

#[test]
fn maintenance_probes_the_selected_program_without_forwarding_session_arguments() {
    use syntra_core::event::ProviderKind;
    use syntra_core::maintenance::{Issue, Method, Ticket};
    let (host, rx) = start(true);
    let mut plan = launch(&["flood"]);
    plan.env.push(("SYNTRA_TEST_EXTRA".into(), Some("ignored".into())));
    let Reply::Resolved { executable, .. } = reply(&rx, host.request(Request::Resolve { launch: plan.clone() })).unwrap() else { panic!("wrong reply") };
    let request = |provider, install| {
        let op = Request::Maintenance { launch: plan.clone(), provider, install };
        let Reply::Maintenance(report) = reply(&rx, host.request(op)).unwrap() else { panic!("wrong reply") };
        report
    };
    let report = request(ProviderKind::Codex, None);
    assert_eq!(report.executable, executable);
    assert_eq!(report.installed.as_deref(), Some("0.177.4"));
    assert_eq!(report.method, Method::Other);
    assert_eq!(report.issue, Some(Issue::Manual));
    assert!(report.ticket.is_none());
    let ticket = Ticket { provider: ProviderKind::Codex, executable, installed: "0.177.4".into(), latest: "0.178.0".into(), channel: "latest".into(), method: Method::Npm };
    assert_eq!(request(ProviderKind::Codex, Some(Box::new(ticket))).issue, Some(Issue::Changed));
    let wrong = request(ProviderKind::Claude, None);
    assert_eq!(wrong.issue, Some(Issue::Version));
    assert!(wrong.installed.is_none());
    shutdown(&host, &rx);
}

#[test]
#[ignore = "reports local start and write latencies"]
fn local_send_timing() {
    use std::time::Instant;
    for _ in 0..6 {
        let start_at = Instant::now();
        let (host, rx) = start(false);
        let ready = Instant::now();
        let id = spawned(&host, &rx, launch(&["echo"]));
        let started = Instant::now();
        let mut times = Vec::new();
        for _ in 0..11 {
            let now = Instant::now();
            assert!(host.write_line(id, b"send".to_vec(), false, Some("tag".into())));
            let mut written = false;
            let mut echoed = false;
            while !written || !echoed {
                match next(&rx) {
                    HostEvent::Written { .. } => written = true,
                    HostEvent::Line { bytes, .. } => {
                        assert_eq!(bytes, b"send");
                        echoed = true;
                    }
                    _ => panic!("unexpected event"),
                }
            }
            times.push(now.elapsed());
        }
        let first = times.remove(0);
        times.sort();
        println!("host {:?} spawn {:?} echo {:?} warm {:?}", ready.duration_since(start_at), started.duration_since(ready), first, times[5]);
        assert!(host.send(ToHost::CloseStdin { process: id }));
        while !matches!(next(&rx), HostEvent::Exited { cleanup: Cleanup::Complete, .. }) {}
        shutdown(&host, &rx);
    }
}

#[test]
fn stdin_confirmation_priority_eof_exit_and_stderr() {
    let (host, rx) = start(false);
    let id = spawned(&host, &rx, launch(&["echo"]));
    let bytes = vec![b'z'; (2 << 20) + 3];
    assert!(host.ready_for(id));
    assert!(host.write_line(id, bytes.clone(), false, Some("tag".into())));
    assert!(!host.ready_for(id));
    assert!(!host.write_line(id, vec![0], false, None));
    assert!(host.write_line(id, b"urgent".to_vec(), true, None));
    assert!(host.send(ToHost::CloseStdin { process: id }));
    let mut written = false;
    let mut lines = Vec::new();
    loop {
        match next(&rx) {
            HostEvent::Written { process, tag } => {
                assert_eq!(process, id);
                assert_eq!(tag.as_str(), "tag");
                assert!(!written);
                written = true;
            }
            HostEvent::Line { bytes, .. } => lines.push(bytes),
            HostEvent::Exited { code, signal, truncated, stderr_tail, cleanup, .. } => {
                assert_eq!(code, Some(37));
                assert_eq!(signal, None);
                assert!(!truncated);
                assert_eq!(cleanup, Cleanup::Complete);
                assert_eq!(stderr_tail.len(), STDERR_WINDOW as usize);
                assert!(stderr_tail.ends_with(b"tail"));
                break;
            }
            _ => panic!("unexpected event"),
        }
    }
    assert!(written);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2], b"last");
    assert!(lines[..2].contains(&bytes) && lines[..2].contains(&b"urgent".to_vec()));
    shutdown(&host, &rx);
}

#[test]
fn stalled_consumer_does_not_block_control_or_other_cli() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let (tx, rx) = bounded(512);
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        while let Ok(msg) = frame::read_frame::<FromHost>(&mut reader, &mut buf) {
            if tx.send(msg).is_err() {
                break;
            }
        }
    });
    let recv = || rx.recv_timeout(WAIT).unwrap();
    let mut send = |msg| frame::write_frame(&mut writer, &msg, &mut Vec::new()).unwrap();
    assert!(matches!(recv(), FromHost::Welcome { .. }));
    let a = ProcessId(1);
    let b = ProcessId(2);
    send(ToHost::Spawn { process: a, launch: launch(&["flood"]) });
    let mut total = 0;
    while total < STDOUT_WINDOW {
        match recv() {
            FromHost::Output { process, bytes, .. } => {
                assert_eq!(process, a);
                total += bytes.0.len() as u32;
            }
            FromHost::Spawned { .. } => {}
            msg => panic!("{msg:?}"),
        }
    }
    assert_eq!(total, STDOUT_WINDOW);
    for _ in 0..4 {
        send(ToHost::Stdin { process: a, bytes: Payload(vec![0; MAX_CHUNK]) });
    }
    send(ToHost::Spawn { process: b, launch: launch(&["arg", "привет"]) });
    send(ToHost::Ping { nonce: 72 });
    let (mut output, mut pong, mut exited) = (Vec::new(), false, false);
    while !pong || !exited {
        match recv() {
            FromHost::Pong { nonce: 72 } => pong = true,
            FromHost::Output { process, bytes, .. } => {
                assert_eq!(process, b);
                output.extend(bytes.0);
            }
            FromHost::Exited { process, code: Some(0), .. } => {
                assert_eq!(process, b);
                exited = true;
            }
            FromHost::Spawned { .. } | FromHost::StdinClosed { .. } | FromHost::StdinCredit { .. } => {}
            msg => panic!("{msg:?}"),
        }
    }
    assert_eq!(output, "привет\n".as_bytes());
    send(ToHost::Kill { process: a, grace_ms: 5 });
    loop {
        match recv() {
            FromHost::Exited { process, truncated, cleanup, .. } => {
                assert_eq!(process, a);
                assert!(truncated);
                assert_eq!(cleanup, Cleanup::Complete);
                break;
            }
            FromHost::StdinClosed { .. } | FromHost::StdinCredit { .. } => {}
            msg => panic!("{msg:?}"),
        }
    }
    send(ToHost::Goodbye { grace_ms: 0 });
    assert_eq!(recv(), FromHost::Drained { cleanup: Cleanup::Complete });
    assert!(child.wait().unwrap().success());
}

fn watched_tree() -> (Launch, impl FnOnce() -> TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, accepted) = bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send(listener.accept());
    });
    (launch(&["tree", &address.to_string()]), move || {
        let (mut conn, _) = accepted.recv_timeout(WAIT).unwrap().unwrap();
        conn.set_read_timeout(Some(WAIT)).unwrap();
        let mut ready = [0];
        conn.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"R");
        conn
    })
}

fn tree(host: &HostHandle, rx: &Receiver<HostEvent>) -> (ProcessId, TcpStream) {
    let (launch, accept) = watched_tree();
    (spawned(host, rx, launch), accept())
}

#[test]
#[ignore = "measure four live process trees and compare resident memory"]
fn process_usage_sampling_cost() {
    let (host, rx) = start(false);
    let tasks: Vec<_> = (0..4).map(|_| tree(&host, &rx)).collect();
    let mut times = Vec::new();
    let mut members = Vec::new();
    for _ in 0..100 {
        let at = std::time::Instant::now();
        let Reply::ProcessUsage(snapshot) = reply(&rx, host.request(Request::ProcessUsage)).unwrap() else { panic!("missing counters") };
        times.push(at.elapsed().as_micros());
        members = snapshot.members;
    }
    times.sort();
    eprintln!("{} processes, median {} us, p95 {} us", members.len(), times[50], times[95]);
    #[cfg(windows)]
    {
        let ids = members.iter().map(|(_, c)| c.pid.to_string()).collect::<Vec<_>>().join(",");
        let status = format!("Get-Process -Id {ids} -ErrorAction Stop | ForEach-Object {{ '{{0}} {{1}} {{2}}' -f $_.Id,$_.WorkingSet64,$_.TotalProcessorTime.Ticks }}");
        let ps = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &status]).output().unwrap();
        assert!(ps.status.success());
        let lines = String::from_utf8(ps.stdout).unwrap();
        assert_eq!(lines.lines().count(), members.len());
        for line in lines.lines() {
            let values = line.split_whitespace().map(|n| n.parse::<u64>().unwrap()).collect::<Vec<_>>();
            let (_, process) = members.iter().find(|(_, c)| u64::from(c.pid) == values[0]).unwrap();
            let ram_delta = values[1].abs_diff(process.resident.unwrap());
            let cpu_delta = (100 * values[2]).abs_diff(process.cpu_ns);
            eprintln!("Get-Process difference: {ram_delta} bytes, {cpu_delta} ns");
            assert!(ram_delta <= 1024 * 1024 && cpu_delta <= 50_000_000);
        }
    }
    #[cfg(unix)]
    for (_, process) in members {
        let ps = Command::new("/usr/bin/ps").args(["-p", &process.pid.to_string(), "-o", "rss="]).output().unwrap();
        assert!(ps.status.success());
        let bytes = String::from_utf8(ps.stdout).unwrap().trim().parse::<u64>().unwrap() * 1024;
        eprintln!("ps={bytes} sample={:?}", process.resident);
        assert!(bytes.abs_diff(process.resident.unwrap()) <= 1024 * 1024);
    }
    for (process, stream) in tasks {
        drop(stream);
        assert!(matches!(next(&rx), HostEvent::Exited { process: id, cleanup: Cleanup::Complete, .. } if id == process));
    }
    shutdown(&host, &rx);
}

#[test]
fn process_usage_follows_only_owned_trees_and_removes_exits() {
    let (other, events) = start(false);
    let (unrelated, outside) = tree(&other, &events);
    let (host, rx) = start(false);
    let mut tasks: Vec<_> = (0..4).map(|_| tree(&host, &rx)).collect();
    let sample = |host: &HostHandle, rx: &Receiver<HostEvent>| {
        let Reply::ProcessUsage(snapshot) = reply(rx, host.request(Request::ProcessUsage)).unwrap() else { panic!("missing counters") };
        snapshot.members
    };
    let external = sample(&other, &events);
    assert!(external.len() >= 2 && external.iter().all(|(id, _)| *id == unrelated));
    for left in (1..=4).rev() {
        let mut rows = sample(&host, &rx);
        assert_eq!(tasks.len(), left);
        assert!(rows.iter().all(|(id, _)| tasks.iter().any(|(running, _)| running == id)));
        for (id, _) in &tasks {
            assert!(rows.iter().filter(|(p, _)| p == id).count() >= 2);
        }
        assert!(rows.iter().all(|(_, c)| c.resident.is_some() && c.started > 0 && !external.iter().any(|(_, e)| e.pid == c.pid)));
        let members = rows.len();
        rows.sort_by_key(|(_, c)| c.pid);
        rows.dedup_by_key(|(_, c)| c.pid);
        assert_eq!(rows.len(), members);
        let (process, stream) = tasks.pop().unwrap();
        drop(stream);
        assert!(matches!(next(&rx), HostEvent::Exited { process: id, cleanup: Cleanup::Complete, .. } if id == process));
    }
    assert!(sample(&host, &rx).is_empty());
    shutdown(&host, &rx);
    drop(outside);
    assert!(matches!(next(&events), HostEvent::Exited { process, cleanup: Cleanup::Complete, .. } if process == unrelated));
    shutdown(&other, &events);
}

fn disconnected(mut conn: TcpStream) {
    match conn.read(&mut [0]) {
        Ok(0) => {}
        Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => {}
        other => panic!("grandchild still alive {other:?}"),
    }
}

#[test]
fn isolated_grandchildren_and_drop() {
    let (host, rx) = start(false);
    let (a, first) = tree(&host, &rx);
    let (_, mut second) = tree(&host, &rx);
    assert!(host.send(ToHost::Kill { process: a, grace_ms: 10 }));
    assert!(matches!(next(&rx),HostEvent::Exited{process,cleanup:Cleanup::Complete,..} if process==a));
    disconnected(first);
    second.write_all(b"X").unwrap();
    let mut alive = [0];
    second.read_exact(&mut alive).unwrap();
    assert_eq!(&alive, b"X");
    drop(host);
    disconnected(second);
}

#[test]
fn helper_eof_and_goodbye_clean_tree() {
    for graceful in [true, false] {
        let (host, rx) = start(true);
        let (_, conn) = tree(&host, &rx);
        if graceful {
            host.shutdown(Duration::from_millis(10));
            assert!(matches!(next(&rx), HostEvent::Exited { cleanup: Cleanup::Complete, .. }));
            assert!(matches!(next(&rx), HostEvent::Drained { cleanup: Cleanup::Complete }));
        }
        drop(host);
        disconnected(conn);
    }
}

fn reply(rx: &Receiver<HostEvent>, id: RequestId) -> Result<Reply, HostError> {
    match next(rx) {
        HostEvent::Reply { id: got, result } => {
            assert_eq!(got, id);
            result
        }
        _ => panic!("expected reply"),
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("syntra {} Юникод {name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn atomic_files_cancellation_and_unicode() {
    let temp = Temp::new("files");
    let base = temp.0.to_string_lossy().into_owned();
    let path = temp.0.join("проект файл.txt").to_string_lossy().into_owned();
    let (host, rx) = start(true);
    let mut data = vec![42; MAX_CHUNK * 4 + 10];
    data.extend_from_slice(b"tail");
    let size = data.len() as u64;
    assert_eq!(reply(&rx, host.upload(&path, data, true)), Ok(Reply::Written { path: path.clone() }));
    assert_eq!(reply(&rx, host.upload(&path, vec![], true)).unwrap_err().kind, HostErrorKind::AlreadyExists);
    let id = host.request(Request::Write { path: path.clone(), size, create_new: false });
    assert!(host.send(ToHost::Upload { id, offset: 0, bytes: Payload(vec![1; 10]) }));
    assert!(host.send(ToHost::Cancel { id }));
    assert_eq!(reply(&rx, id).unwrap_err().kind, HostErrorKind::Cancelled);
    let read = host.request(Request::Read { path: path.clone(), offset: size - 4, limit: 10 });
    assert_eq!(reply(&rx, read), Ok(Reply::Bytes { bytes: Payload(b"tail".to_vec()), total: size }));
    let stat = host.request(Request::Stat { path: "проект файл.txt".into(), base: Some(base.clone()) });
    assert!(matches!(reply(&rx,stat),Ok(Reply::Stat(info)) if info.size==size));
    for skip in [".git", "node_modules", "target"] {
        fs::create_dir(temp.0.join(skip)).unwrap();
        fs::write(temp.0.join(skip).join("файл"), b"").unwrap();
    }
    let search = host.request(Request::Search { root: base.clone(), query: "ФАЙЛ".into(), limit: 10 });
    assert!(matches!(reply(&rx,search),Ok(Reply::Entries{entries,truncated:false}) if entries.len()==1));
    let list = host.request(Request::List { path: base, after: None, limit: 1 });
    assert!(matches!(reply(&rx,list),Ok(Reply::Entries{entries,truncated:true}) if entries.len()==1));
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 4);
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
fn followup_probe_finds_a_moved_cli_in_the_same_host() {
    let temp = Temp::new("probe");
    let first = temp.0.join("first");
    let second = temp.0.join("second");
    for dir in [&first, &second] {
        fs::create_dir(dir).unwrap();
        fs::copy(child_path(), dir.join("codex.exe")).unwrap();
    }
    let mut helper = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").env("PATH", std::env::join_paths([&first, &second]).unwrap()).env("USERPROFILE", &temp.0).env_remove("SYNTRA_PATH_ONLY").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut writer = helper.stdin.take().unwrap();
    let mut reader = helper.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut recv = || frame::read_frame::<FromHost>(&mut reader, &mut Vec::new()).unwrap();
    let mut send = |msg: ToHost| frame::write_frame(&mut writer, &msg, &mut Vec::new()).unwrap();
    assert!(matches!(recv(), FromHost::Welcome { .. }));
    let launch = Launch { program: Program::Named("codex.exe".into()), cwd: temp.0.to_str().unwrap().into(), args: vec!["--version".into()], env: vec![] };
    send(ToHost::Request { id: RequestId(1), request: Request::Resolve { launch: launch.clone() } });
    assert!(matches!(recv(), FromHost::Reply { result: Ok(Reply::Resolved { executable, .. }), .. } if std::path::Path::new(&executable) == first.join("codex.exe")));
    fs::remove_file(first.join("codex.exe")).unwrap();
    send(ToHost::Probe { process: ProcessId(2), launch });
    assert!(matches!(recv(), FromHost::Spawned { executable, .. } if std::path::Path::new(&executable) == second.join("codex.exe")));
    while !matches!(recv(), FromHost::Exited { .. }) {}
    send(ToHost::Goodbye { grace_ms: 100 });
    assert!(matches!(recv(), FromHost::Drained { .. }));
    assert!(helper.wait().unwrap().success());
}

#[test]
fn providers_ignore_project_paths_and_empty_search_entries() {
    let temp = Temp::new("trusted");
    let project = temp.0.join("repo");
    let modules = project.join("node_modules/.bin");
    let tools = temp.0.join("tools");
    fs::create_dir_all(&modules).unwrap();
    fs::create_dir(&tools).unwrap();
    let path = std::env::join_paths([std::path::Path::new(""), std::path::Path::new("./node_modules/.bin"), &project, &modules, &tools]).unwrap().into_string().unwrap();
    let (host, rx) = start(true);
    for program in ["claude", "codex", "qwen"] {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        for dir in [&project, &modules, &tools] {
            fs::copy(child_path(), dir.join(&name)).unwrap();
        }
        let mut plan = launch(&["arg", "safe"]);
        plan.cwd = project.to_str().unwrap().into();
        plan.program = Program::Named(program.into());
        plan.env.push(("PATH".into(), Some(path.clone())));
        let Reply::Resolved { executable, .. } = reply(&rx, host.request(Request::Resolve { launch: plan })).unwrap() else { panic!() };
        assert_eq!(PathBuf::from(executable).canonicalize().unwrap(), tools.join(name).canonicalize().unwrap());
    }
    shutdown(&host, &rx);
}

#[cfg(unix)]
#[test]
fn local_host_starts_from_the_running_image_after_replacement() {
    let temp = Temp::new("unlinked");
    let image = temp.0.join("app");
    fs::copy(child_path(), &image).unwrap();
    let mut child = Command::new(&image).arg("local-after-replacement").env_remove("SYNTRA_HOST").stdin(Stdio::piped()).spawn().unwrap();
    fs::remove_file(image).unwrap();
    child.stdin.take().unwrap().write_all(b"x").unwrap();
    assert!(child.wait().unwrap().success());
}

#[cfg(windows)]
#[test]
fn missing_cli_reports_only_tools_on_the_filtered_path_without_running_them() {
    let temp = Temp::new("install-tools");
    let mut plan = launch(&[]);
    plan.program = Program::Named("claude".into());
    plan.env.push(("Path".into(), Some(temp.0.to_str().unwrap().into())));
    let (host, rx) = start(true);
    let winget = std::env::var_os("LOCALAPPDATA").is_some_and(|local| PathBuf::from(local).join("Microsoft/WindowsApps/winget.exe").is_file());
    for (name, npm) in [("npm.cmd", false), ("node.exe", true), ("winget.exe", true)] {
        fs::write(temp.0.join(name), []).unwrap();
        host.spawn(plan.clone());
        let HostEvent::SpawnFailed { error, .. } = rx.recv_timeout(WAIT).unwrap() else { panic!() };
        assert_eq!(error.kind, HostErrorKind::CliMissing(syntra_core::maintenance::InstallTools { npm, winget }));
    }
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
fn winget_is_detected_previewed_and_run_only_from_windows_apps() {
    use syntra_core::event::ProviderKind::Codex;
    use syntra_core::maintenance::{InstallError, InstallTools, Installer};
    let temp = Temp::new("winget");
    let decoy = temp.0.join("earlier");
    let apps = temp.0.join("Microsoft/WindowsApps");
    for dir in [&decoy, &apps] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(decoy.join("winget.exe"), []).unwrap();
    let mut helper = Command::new(env!("CARGO_BIN_EXE_syntra-hostd"))
        .arg("serve")
        .envs([("PATH", &decoy), ("USERPROFILE", &temp.0), ("LOCALAPPDATA", &temp.0), ("APPDATA", &temp.0)])
        .env("SYNTRA_ISOLATED_DISCOVERY", "1")
        .env_remove("SYNTRA_PATH_ONLY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = helper.stdin.take().unwrap();
    let mut reader = helper.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut recv = || frame::read_frame::<FromHost>(&mut reader, &mut Vec::new()).unwrap();
    let mut send = |msg: ToHost| frame::write_frame(&mut writer, &msg, &mut Vec::new()).unwrap();
    assert!(matches!(recv(), FromHost::Welcome { .. }));
    let plan = Launch { program: Program::Named("codex".into()), cwd: temp.0.to_str().unwrap().into(), args: vec![], env: vec![] };
    let mut inspect = |id| {
        send(ToHost::Spawn { process: ProcessId(id), launch: plan.clone() });
        let FromHost::SpawnFailed { error, .. } = recv() else { panic!() };
        let HostErrorKind::CliMissing(InstallTools { winget, .. }) = error.kind else { panic!("{error:?}") };
        send(ToHost::Request { id: RequestId(id.into()), request: Request::InspectInstall(Codex) });
        let FromHost::Reply { result: Ok(Reply::Inventory(inventory)), .. } = recv() else { panic!() };
        (winget, inventory.commands.into_iter().find(|(installer, _)| *installer == Installer::WinGet).map(|(_, preview)| preview))
    };
    assert_eq!(inspect(1), (false, None));
    let trusted = apps.join("winget.exe");
    fs::copy(child_path(), &trusted).unwrap();
    let (detected, preview) = inspect(2);
    let preview = preview.unwrap();
    assert!(detected);
    let path = preview.strip_prefix("& '").and_then(|text| text.split('\'').next()).unwrap();
    assert_eq!(std::path::Path::new(path), trusted);
    send(ToHost::Request { id: RequestId(3), request: Request::ReviewedInstall { provider: Codex, installer: Installer::WinGet, preview } });
    let result = loop {
        match recv() {
            FromHost::Reply { result: Ok(Reply::InstallProgress(_)), .. } => {}
            FromHost::Reply { result, .. } => break result.unwrap(),
            _ => panic!("unexpected frame"),
        }
    };
    assert!(matches!(result, Reply::InstallFailed(InstallError::Failed { code: Some(1), .. })), "{result:?}");
    send(ToHost::Goodbye { grace_ms: 100 });
    assert!(matches!(recv(), FromHost::Drained { .. }));
    assert!(helper.wait().unwrap().success());
}

#[test]
fn resolve_and_spawn_agree_without_shell_quoting() {
    let temp = Temp::new("resolve");
    let executable = temp.0.join(format!("про грамма{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &executable).unwrap();
    let (host, rx) = start(true);
    let argument = "слово & | $HOME \" 你好";
    let mut plan = launch(&["arg", argument]);
    plan.cwd = temp.0.to_string_lossy().into();
    plan.program = Program::Named("про грамма".into());
    plan.env.push(("PATH".into(), Some(".".into())));
    let result = reply(&rx, host.request(Request::Resolve { launch: plan.clone() })).unwrap();
    let Reply::Resolved { executable, .. } = result else { panic!("wrong reply") };
    let id = host.spawn(plan);
    assert!(matches!(next(&rx),HostEvent::Spawned{process,executable:path,..} if process==id && path==executable));
    assert!(matches!(next(&rx),HostEvent::Line{bytes,..} if bytes==argument.as_bytes()));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), truncated: false, .. }));
    shutdown(&host, &rx);
}

#[test]
fn discovery_rechecks_installs_prioritizes_explicit_paths_and_skips_unusable_copies() {
    let temp = Temp::new("discover");
    let (host, rx) = start(true);
    let project = temp.0.join("project");
    let nested = project.join("node_modules/.bin");
    let first = temp.0.join("old");
    let second = temp.0.join("Папка с пробелами");
    for path in [&nested, &first, &second] {
        fs::create_dir_all(path).unwrap();
    }
    let file = format!("codex{}", std::env::consts::EXE_SUFFIX);
    let mut plan = launch(&["arg", "opened"]);
    plan.program = Program::Named("codex".into());
    plan.cwd = project.to_string_lossy().into();
    plan.env.push(("PATH".into(), Some(std::env::join_paths([&project, &nested, &first, &second]).unwrap().into_string().unwrap())));
    let resolve = |launch| reply(&rx, host.request(Request::Resolve { launch }));
    fs::copy(child_path(), project.join(&file)).unwrap();
    fs::copy(child_path(), nested.join(&file)).unwrap();
    assert_eq!(resolve(plan.clone()).unwrap_err().kind, HostErrorKind::NotFound);
    fs::copy(env!("CARGO_BIN_EXE_syntra-hostd"), first.join(&file)).unwrap();
    assert_eq!(resolve(plan.clone()).unwrap_err().kind, HostErrorKind::Unsupported);
    let valid = second.join(&file);
    fs::copy(child_path(), &valid).unwrap();
    let Reply::Resolved { executable, .. } = resolve(plan.clone()).unwrap() else { panic!("no CLI") };
    assert_eq!(PathBuf::from(executable), valid);
    let alt = second.join(format!("selected{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &alt).unwrap();
    for invalid in [PathBuf::from(&file), project.join(&file), first.join(&file), first.join("absent")] {
        let mut bad = plan.clone();
        bad.env.push(("SYNTRA_CODEX_PATH".into(), Some(invalid.to_string_lossy().into())));
        assert_eq!(resolve(bad).unwrap_err().message, "invalid provider override");
    }
    plan.env.push(("SYNTRA_CODEX_PATH".into(), Some(alt.to_string_lossy().into())));
    let id = host.spawn(plan);
    assert!(matches!(next(&rx),HostEvent::Spawned{process,executable,..} if process==id && std::path::Path::new(&executable)==alt));
    assert!(matches!(next(&rx), HostEvent::Line{bytes,..} if bytes==b"opened"));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    shutdown(&host, &rx);
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires an isolated signed-out test HOME and SYNTRA_AGY_TEST_CLI"]
fn antigravity_real_cli_signed_out_probe() {
    let path = std::env::var("SYNTRA_AGY_TEST_CLI").unwrap();
    let home = std::env::var("HOME").unwrap();
    assert!(home.starts_with("/tmp/syntra-agy-home.") && std::path::Path::new(&home).read_dir().unwrap().next().is_none());
    let (host, rx) = start(true);
    let launch = Launch { program: Program::Named("agy".into()), cwd: home, args: Vec::new(), env: vec![("SYNTRA_AGY_PATH".into(), Some(path))] };
    let Reply::AntigravityProbe(result) = reply(&rx, host.request(Request::AntigravityProbe { launch, executable: std::env::var("SYNTRA_AGY_TEST_CLI").unwrap(), asked_ms: 10 })).unwrap() else { panic!("wrong reply") };
    assert_eq!(result.health, syntra_core::maintenance::AntigravityHealth::SignedOut);
    assert!(result.quota.account.is_none() && result.quota.buckets.is_empty() && result.models.is_empty());
    assert!(result.process_per_session);
    assert!(!result.version.is_empty());
    let history = Request::AntigravityHistory { launcher: Some(std::env::var("SYNTRA_AGY_TEST_CLI").unwrap()), query: AntigravityHistory::List { cursor: None } };
    assert_eq!(reply(&rx, host.request(history)).unwrap_err().kind, HostErrorKind::PermissionDenied);
    shutdown(&host, &rx);
}

#[test]
fn antigravity_host_discovers_the_exact_cli_and_confines_profile_probes() {
    use syntra_core::event::{QuotaAvailability, QuotaCoverage};
    use syntra_core::maintenance::AntigravityHealth as Health;
    let temp = Temp::new("agy");
    let (host, rx) = start(true);
    let project = temp.0.join("workspace");
    let bin = temp.0.join("bin");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let file = format!("agy{}", std::env::consts::EXE_SUFFIX);
    let mut launch = Launch { program: Program::Named("agy".into()), cwd: project.to_string_lossy().into(), args: vec!["acp".into()], env: vec![("PATH".into(), Some(std::env::join_paths([&project, &bin]).unwrap().into_string().unwrap()))] };
    let resolve = |launch| reply(&rx, host.request(Request::Resolve { launch }));
    fs::copy(child_path(), project.join(&file)).unwrap();
    assert_eq!(resolve(launch.clone()).unwrap_err().kind, HostErrorKind::NotFound);
    fs::copy(env!("CARGO_BIN_EXE_syntra-hostd"), bin.join(&file)).unwrap();
    assert_eq!(resolve(launch.clone()).unwrap_err().kind, HostErrorKind::Unsupported);
    fs::copy(child_path(), bin.join(&file)).unwrap();
    let Reply::Resolved { executable, .. } = resolve(launch.clone()).unwrap() else { panic!("wrong reply") };
    let wrong = Request::AntigravityProbe { launch: launch.clone(), executable: "wrong-path".into(), asked_ms: 12 };
    assert_eq!(reply(&rx, host.request(wrong)).unwrap_err().kind, HostErrorKind::TargetMismatch);
    let inspect = |launch| {
        let Reply::AntigravityProbe(result) = reply(&rx, host.request(Request::AntigravityProbe { launch, executable: executable.clone(), asked_ms: 12 })).unwrap() else { panic!("wrong reply") };
        result
    };
    let ready = inspect(launch.clone());
    assert_eq!(ready.version, "1.6.7");
    assert_eq!(ready.health, Health::Ready);
    assert!(ready.process_per_session);
    assert_eq!(ready.models[0].id, "gemini-fixture-low");
    assert_eq!(ready.quota.coverage, QuotaCoverage::Full { asked_ms: 12 });
    assert_eq!(ready.quota.buckets[0].used_percent, Some(25.0));
    assert!(ready.quota.account.as_deref().is_some_and(|s| s.starts_with("agy:")));
    assert!(!format!("{ready:?}").contains("@example.invalid"));
    for (mode, expected) in [("signed-out", Health::SignedOut), ("denied", Health::AccessDenied)] {
        let mut modified = launch.clone();
        modified.env.push(("SYNTRA_AGY_FIXTURE".into(), Some(mode.into())));
        let result = inspect(modified);
        assert_eq!(result.health, expected);
        assert!(result.models.is_empty());
        assert!(result.quota.buckets.is_empty());
    }
    let mut changed = launch.clone();
    changed.env.push(("SYNTRA_AGY_FIXTURE_CHANGE".into(), Some(temp.0.join("switch").to_string_lossy().into())));
    let result = inspect(changed);
    assert_eq!(result.health, Health::AccountChanged);
    assert!(matches!(result.quota.availability, QuotaAvailability::Failed { .. }));
    assert_ne!(result.quota.account, ready.quota.account);
    assert!(result.models.is_empty() && result.quota.account.is_some() && result.quota.buckets.is_empty());
    let mut unnamed = launch.clone();
    unnamed.env.extend([("SYNTRA_AGY_FIXTURE".into(), Some("no-email".into())), ("SYNTRA_AGY_FIXTURE_CHANGE".into(), Some(temp.0.join("unnamed").to_string_lossy().into()))]);
    let result = inspect(unnamed);
    assert!(temp.0.join("unnamed").is_file());
    assert_eq!(result.health, Health::Ready);
    assert_eq!(result.quota.account, ready.quota.account);
    assert_eq!(result.quota.buckets, ready.quota.buckets);
    let check_launch = |plan, expected: &[u8]| {
        let id = spawned(&host, &rx, plan);
        assert!(matches!(next(&rx), HostEvent::Line { process, bytes, .. } if process == id && bytes == expected));
        assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    };
    check_launch(launch.clone(), b"acp --process-per-session");
    let mut custom = launch.clone();
    custom.args.push("--custom".into());
    check_launch(custom, b"acp --custom");
    let legacy = bin.join(format!("agy-legacy{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &legacy).unwrap();
    launch.env.push(("SYNTRA_AGY_PATH".into(), Some(legacy.to_string_lossy().into())));
    let stale = Request::AntigravityProbe { launch: launch.clone(), executable, asked_ms: 14 };
    assert_eq!(reply(&rx, host.request(stale)).unwrap_err().kind, HostErrorKind::TargetMismatch);
    let Reply::Resolved { executable, .. } = resolve(launch.clone()).unwrap() else { panic!("wrong reply") };
    let request = Request::AntigravityProbe { launch: launch.clone(), executable, asked_ms: 15 };
    let Reply::AntigravityProbe(probe) = reply(&rx, host.request(request)).unwrap() else { panic!("wrong reply") };
    assert!(!probe.process_per_session);
    check_launch(launch, b"acp");
    shutdown(&host, &rx);
}

#[test]
fn antigravity_chats_reuse_checks_of_the_same_executable_and_repeat_them_after_an_update() {
    let temp = Temp::new("agy-launches");
    let (host, rx) = start(true);
    let bin = temp.0.join("bin");
    let project = temp.0.join("workspace");
    for folder in [&bin, &project] {
        fs::create_dir_all(folder).unwrap();
    }
    let file = bin.join(format!("agy{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &file).unwrap();
    let log = bin.join("launches");
    fs::write(&log, "").unwrap();
    let launch = Launch { program: Program::Named("agy".into()), cwd: project.to_string_lossy().into(), args: vec!["acp".into()], env: vec![("PATH".into(), Some(bin.to_string_lossy().into()))] };
    let identity = Launch { args: Vec::new(), ..launch.clone() };
    let chat = || {
        fs::write(&log, "").unwrap();
        let process = host.spawn(launch.clone());
        let HostEvent::Spawned { executable, .. } = next(&rx) else { panic!("not started") };
        assert!(matches!(next(&rx), HostEvent::Line { process: id, bytes, .. } if id == process && bytes == b"acp --process-per-session"));
        assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
        let Reply::AntigravityIdentity(Some(_)) = reply(&rx, host.request(Request::AntigravityIdentity { launch: identity.clone(), executable: executable.clone() })).unwrap() else { panic!("no account") };
        (executable, fs::read_to_string(&log).unwrap().lines().map(str::to_owned).collect::<Vec<_>>())
    };
    let version = |executable: &str| {
        let Reply::AntigravityProbe(probe) = reply(&rx, host.request(Request::AntigravityProbe { launch: launch.clone(), executable: executable.into(), asked_ms: 1 })).unwrap() else { panic!("wrong reply") };
        probe.version
    };
    let (executable, first) = chat();
    assert_eq!(first.len(), 5, "{first:?}");
    for _ in 0..3 {
        assert_eq!(chat().1, ["acp --process-per-session", "login --status"]);
    }
    assert_eq!(version(&executable), "1.6.7");
    fs::write(bin.join("version"), "1.6.8").unwrap();
    assert_eq!(version(&executable), "1.6.7");
    let mut image = fs::read(&file).unwrap();
    image.extend([0; 16]);
    fs::write(&file, image).unwrap();
    assert_eq!(chat().1.len(), 5);
    assert_eq!(version(&executable), "1.6.8");
    assert_eq!(chat().1.len(), 2);
    shutdown(&host, &rx);
}

#[test]
fn an_agy_without_acp_reports_its_version_and_stays_available_for_maintenance() {
    use syntra_core::event::ProviderKind;
    let temp = Temp::new("agy-old");
    let (host, rx) = start(true);
    let project = temp.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let old = temp.0.join(format!("agy-old{}", std::env::consts::EXE_SUFFIX));
    fs::copy(child_path(), &old).unwrap();
    let launch = Launch { program: Program::Named("agy".into()), cwd: project.to_string_lossy().into(), args: vec!["acp".into()], env: vec![("SYNTRA_AGY_PATH".into(), Some(old.to_string_lossy().into()))] };
    let error = reply(&rx, host.request(Request::Resolve { launch: launch.clone() })).unwrap_err();
    assert_eq!(error.kind, HostErrorKind::Unsupported);
    for russian in [false, true] {
        let text = syntra_core::phrase::pick(&error.to_string(), russian).into_owned();
        assert!(text.contains("Antigravity CLI 1.0.3") && text.contains("agy acp"), "{text}");
    }
    let provider = ProviderKind::Antigravity;
    let Reply::Maintenance(report) = reply(&rx, host.request(Request::Maintenance { launch, provider, install: None })).unwrap() else { panic!("wrong reply") };
    assert_eq!(report.installed.as_deref(), Some("1.0.3"));
    shutdown(&host, &rx);
}

#[test]
fn every_acp_program_uses_the_same_absolute_search_and_rejects_project_copies() {
    let temp = Temp::new("acp");
    let (host, rx) = start(true);
    let project = temp.0.join("project");
    let bin = temp.0.join("programs");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&bin).unwrap();
    for agent in syntra_core::event::AcpAgent::ALL {
        let mut plan = launch(agent.args());
        plan.cwd = project.to_string_lossy().into();
        plan.program = Program::Named(agent.program().into());
        plan.env.push(("PATH".into(), Some(std::env::join_paths([&project, &bin]).unwrap().into_string().unwrap())));
        let file = format!("{}{}", agent.program(), std::env::consts::EXE_SUFFIX);
        fs::hard_link(child_path(), project.join(&file)).or_else(|_| fs::copy(child_path(), project.join(&file)).map(|_| ())).unwrap();
        let candidate = bin.join(&file);
        fs::hard_link(child_path(), &candidate).or_else(|_| fs::copy(child_path(), &candidate).map(|_| ())).unwrap();
        let Reply::Resolved { executable, .. } = reply(&rx, host.request(Request::Resolve { launch: plan })).unwrap() else { panic!("no CLI") };
        assert_eq!(PathBuf::from(executable), candidate);
    }
    shutdown(&host, &rx);
}

#[test]
fn probe_and_version() {
    for arg in ["probe", "--version"] {
        let out = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg(arg).output().unwrap();
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        if arg == "probe" {
            let facts: syntra_core::target::TargetFacts = serde_json::from_slice(&out.stdout).unwrap();
            assert!(facts.registration.is_none());
            assert_eq!(facts.os, std::env::consts::OS);
        } else {
            assert!(String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")))
        }
    }
}

#[test]
fn oversized_line_terminates_only_its_process() {
    let (host, rx) = start(false);
    let id = spawned(&host, &rx, launch(&["flood"]));
    assert!(matches!(next(&rx),HostEvent::LineTooLong{process,shared:false} if process==id));
    assert!(matches!(next(&rx),HostEvent::Exited{process,cleanup:Cleanup::Complete,..} if process==id));
    spawned(&host, &rx, launch(&["arg", "still alive"]));
    assert!(matches!(next(&rx),HostEvent::Line{bytes,..} if bytes==b"still alive"));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
fn npm_shim_selects_native_binary() {
    let temp = Temp::new("npm");
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let triple = if arch == "arm64" { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" };
    let bin = temp.0.join(format!("node_modules/@openai/codex/node_modules/@openai/codex-win32-{arch}/vendor/{triple}/codex"));
    fs::create_dir_all(&bin).unwrap();
    fs::copy(child_path(), bin.join("codex.exe")).unwrap();
    fs::write(temp.0.join("codex.cmd"), r#"@"%dp0%\node.exe" "%dp0%\node_modules\@openai\codex\bin\codex.js" %*"#).unwrap();
    let (host, rx) = start(false);
    let mut launch = launch(&["arg", "a & b"]);
    launch.program = Program::Named("codex".into());
    launch.env.push(("Path".into(), Some(temp.0.to_string_lossy().into())));
    let id = host.spawn(launch);
    assert!(matches!(next(&rx),HostEvent::Spawned{process,executable,..} if process==id && std::path::Path::new(&executable)==bin.join("codex.exe")));
    assert!(matches!(next(&rx),HostEvent::Line{bytes,..} if bytes==b"a & b"));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    shutdown(&host, &rx);
}

#[cfg(unix)]
#[test]
fn linux_npm_launch_and_diagnostics_take_precedence_over_windows_shims() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = Temp::new("npm-linux");
    let windows = temp.0.join("windows");
    let bin = temp.0.join("bin");
    let script = temp.0.join("lib/node_modules/@openai/codex/bin/codex.js");
    fs::create_dir(&windows).unwrap();
    fs::create_dir(&bin).unwrap();
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(windows.join("codex.cmd"), b"windows").unwrap();
    let (host, rx) = start(true);
    let mut plan = launch(&[]);
    plan.program = Program::Named("codex".into());
    plan.env.push(("PATH".into(), Some(std::env::join_paths([&windows, &bin]).unwrap().into_string().unwrap())));
    let resolve = || reply(&rx, host.request(Request::Resolve { launch: plan.clone() }));
    assert_eq!(resolve().unwrap_err().kind, HostErrorKind::ForeignExecutable);

    fs::write(&script, b"#!/usr/bin/env node\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&script, bin.join("codex")).unwrap();
    let missing = resolve().unwrap_err();
    assert_eq!(missing.kind, HostErrorKind::NotFound);
    assert!(missing.message.contains("node"));
    fs::write(windows.join("codex"), b"MZ").unwrap();
    assert_eq!(resolve().unwrap_err().kind, HostErrorKind::NotFound);
    fs::write(windows.join("node.exe"), b"MZ").unwrap();
    assert_eq!(resolve().unwrap_err().kind, HostErrorKind::ForeignExecutable);

    fs::write(bin.join("node"), b"#!/bin/sh\nif [ \"$2\" = --version ]; then echo 'codex-cli 0.177.4'; else echo \"$1\"; fi\n").unwrap();
    fs::set_permissions(bin.join("node"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(resolve().unwrap_err().kind, HostErrorKind::PermissionDenied);
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let Reply::Resolved { executable, .. } = resolve().unwrap() else { panic!("wrong reply") };
    assert_eq!(PathBuf::from(&executable), script.canonicalize().unwrap());
    let process = host.spawn(plan);
    assert!(matches!(next(&rx), HostEvent::Spawned { process: id, executable: path, .. } if id == process && path == executable));
    assert!(matches!(next(&rx), HostEvent::Line { bytes, .. } if bytes == executable.as_bytes()));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    shutdown(&host, &rx);
}

#[cfg(unix)]
#[test]
fn foreign_files_and_wrappers_are_rejected() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Temp::new("foreign");
    let (host, rx) = start(true);
    let pe = temp.0.join("windows binary");
    fs::write(&pe, b"MZ").unwrap();
    let wrapper = temp.0.join("wrapper");
    fs::write(&wrapper, format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", pe.display())).unwrap();
    for path in [pe, wrapper] {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let mut launch = launch(&[]);
        launch.program = Program::Path(path.to_string_lossy().into());
        let error = reply(&rx, host.request(Request::Resolve { launch: launch.clone() })).unwrap_err();
        assert_eq!(error.kind, HostErrorKind::ForeignExecutable);
        host.spawn(launch);
        assert!(matches!(rx.recv_timeout(WAIT).unwrap(), HostEvent::SpawnFailed { error: HostError { kind: HostErrorKind::ForeignExecutable, .. }, .. }));
    }
    shutdown(&host, &rx);
}

#[test]
fn git_status_and_diff_in_new_repository() {
    let temp = Temp::new("git");
    fs::create_dir_all(temp.0.join(".git/refs/heads")).unwrap();
    fs::create_dir_all(temp.0.join(".git/objects")).unwrap();
    fs::write(temp.0.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let file = "файл .txt";
    fs::write(temp.0.join(file), "new\n").unwrap();
    let path = temp.0.to_string_lossy().into_owned();
    let (host, rx) = start(false);
    let status = host.request(Request::GitStatus { path: path.clone(), limit: 5 });
    assert!(matches!(reply(&rx,status),Ok(Reply::GitStatus(s)) if s.changed.len()==1 && s.changed[0].path==file));
    let diff = host.request(Request::GitDiff { path, file: Some(file.into()), limit: 4096 });
    assert!(matches!(reply(&rx,diff),Ok(Reply::Text{text,truncated:false}) if text.is_empty()));
    shutdown(&host, &rx);
}

#[test]
fn shared_deadline_reaps_grandchild_while_stdout_paused() {
    for pipes in [true, false] {
        let (host, rx) = start(pipes);
        let (_, conn) = tree(&host, &rx);
        assert!(host.pause_output(true));
        spawned(&host, &rx, launch(&["flood"]));
        let start = std::time::Instant::now();
        assert!(host.shutdown(Duration::from_millis(1850)));
        assert!(!host.shutdown(Duration::from_millis(1850)));
        let mut exited = 0;
        loop {
            match rx.recv_deadline(start + Duration::from_secs(2)).unwrap() {
                HostEvent::Exited { cleanup: Cleanup::Complete, .. } => exited += 1,
                HostEvent::Drained { cleanup: Cleanup::Complete } => break,
                _ => panic!("unexpected event during shutdown"),
            }
        }
        assert_eq!(exited, 2);
        disconnected(conn);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn stat_resolves_parent_before_outside_check() {
    let temp = Temp::new("paths");
    let base = temp.0.join("project");
    fs::create_dir(&base).unwrap();
    let sibling = temp.0.join("project file.txt");
    fs::write(&sibling, b"hello").unwrap();
    let (host, rx) = start(true);
    let id = host.request(Request::Stat { base: Some(base.to_string_lossy().into()), path: "../project file.txt".into() });
    let Reply::Stat(stat) = reply(&rx, id).unwrap() else { panic!() };
    assert_eq!(fs::canonicalize(&stat.path).unwrap(), fs::canonicalize(&sibling).unwrap());
    assert!(!stat.path.contains(".."));
    let id = host.request(Request::Write { path: sibling.to_string_lossy().into(), size: (64 << 20) + 1, create_new: true });
    assert_eq!(reply(&rx, id).unwrap_err().kind, HostErrorKind::TooLarge);
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
fn killed_helper_closes_tree_and_fresh_helper_accepts_requests() {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let mut helper = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut writer = helper.stdin.take().unwrap();
    let mut reader = helper.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut buf = Vec::new();
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Welcome { .. }));
    let (launch, accept) = watched_tree();
    frame::write_frame(&mut writer, &ToHost::Spawn { process: ProcessId(1), launch }, &mut buf).unwrap();
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Spawned { process: ProcessId(1), .. }));
    let socket = accept();
    helper.kill().unwrap();
    helper.wait().unwrap();
    disconnected(socket);
    assert!(frame::read_frame::<FromHost>(&mut reader, &mut buf).is_err());
    let (host, rx) = start(true);
    let id = host.request(Request::List { path: ".".into(), after: None, limit: 1 });
    assert!(reply(&rx, id).is_ok());
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
fn unread_local_output_does_not_prevent_goodbye_from_ending_the_process_tree() {
    let (to_host, input) = bounded(4);
    let (output, from_host) = bounded(0);
    let (finished, result) = bounded(1);
    std::thread::spawn(move || {
        let _ = finished.send(syntra_host::server::serve_channels(input, output));
    });
    let limit = Duration::from_secs(2);
    assert!(matches!(from_host.recv_timeout(limit).unwrap(), FromHost::Welcome { .. }));
    let (launch, accept) = watched_tree();
    to_host.send(ToHost::Spawn { process: ProcessId(1), launch }).unwrap();
    assert!(matches!(from_host.recv_timeout(limit).unwrap(), FromHost::Spawned { .. }));
    let socket = accept();
    to_host.send(ToHost::Ping { nonce: 1 }).unwrap();
    to_host.send(ToHost::Goodbye { grace_ms: 0 }).unwrap();
    assert!(matches!(result.recv_timeout(limit).unwrap(), Err(frame::FrameError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut));
    disconnected(socket);
}

fn flooding_hostd() -> (std::process::Child, std::process::ChildStdin, std::process::ChildStdout, TcpStream) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut writer = child.stdin.take().unwrap();
    let mut reader = child.stdout.take().unwrap();
    frame::handshake_client(&mut reader, &mut writer).unwrap();
    let mut buf = Vec::new();
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Welcome { .. }));
    let (tree, accept) = watched_tree();
    frame::write_frame(&mut writer, &ToHost::Spawn { process: ProcessId(2), launch: tree }, &mut buf).unwrap();
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Spawned { .. }));
    let socket = accept();
    frame::write_frame(&mut writer, &ToHost::Spawn { process: ProcessId(1), launch: launch(&["flood"]) }, &mut buf).unwrap();
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Spawned { .. }));
    assert!(matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Output { .. }));
    (child, writer, reader, socket)
}

#[test]
fn hostd_slow_reader_keeps_the_connection() {
    let (mut child, mut writer, mut reader, socket) = flooding_hostd();
    let mut buf = Vec::new();
    std::thread::sleep(Duration::from_millis(1250));
    frame::write_frame(&mut writer, &ToHost::Ping { nonce: 17 }, &mut buf).unwrap();
    loop {
        match frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap() {
            FromHost::Output { .. } => {}
            FromHost::Pong { nonce: 17 } => break,
            other => panic!("unexpected event {other:?}"),
        }
    }
    frame::write_frame(&mut writer, &ToHost::Goodbye { grace_ms: 0 }, &mut buf).unwrap();
    while !matches!(frame::read_frame::<FromHost>(&mut reader, &mut buf).unwrap(), FromHost::Drained { cleanup: Cleanup::Complete }) {}
    assert!(child.wait().unwrap().success());
    disconnected(socket);
}

#[test]
fn hostd_stalled_pipe_does_not_hold_goodbye() {
    let (mut child, mut writer, reader, socket) = flooding_hostd();
    frame::write_frame(&mut writer, &ToHost::Goodbye { grace_ms: 0 }, &mut Vec::new()).unwrap();
    let (tx, rx) = bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    let exit = rx.recv_timeout(Duration::from_millis(2400));
    drop(reader);
    assert!(!exit.unwrap().unwrap().success());
    disconnected(socket);
}

#[test]
fn acp_commands_do_not_resolve_from_the_workspace() {
    let temp = Temp::new("shadow");
    fs::copy(child_path(), temp.0.join(format!("opencode{}", std::env::consts::EXE_SUFFIX))).unwrap();
    let (host, rx) = start(false);
    for dir in [".".into(), temp.0.to_string_lossy().to_string()] {
        let mut plan = launch(&["acp"]);
        plan.program = Program::Named("opencode".into());
        plan.cwd = temp.0.to_string_lossy().into();
        plan.env.push(("PATH".into(), Some(dir)));
        assert!(reply(&rx, host.request(Request::Resolve { launch: plan })).is_err());
    }
    shutdown(&host, &rx);
}

#[cfg(windows)]
#[test]
#[ignore = "uses the absolute SYNTRA_TEST_NODE path and a private Qwen npm fixture"]
fn qwen_npm_uses_node_and_never_executes_the_command_script() {
    let temp = Temp::new("qwen shim");
    let node = PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    assert!(node.is_absolute() && node.is_file());
    let package = temp.0.join("node_modules/@qwen-code/qwen-code");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), br#"{"name":"@qwen-code/qwen-code","bin":{"qwen":"cli-entry.js"}}"#).unwrap();
    fs::write(package.join("cli-entry.js"), "console.log(process.argv[2] === '--version' ? '0.36.0' : JSON.stringify(process.argv.slice(2)))").unwrap();
    fs::write(
        temp.0.join("qwen.cmd"),
        r#"@exit /b 92
@"%dp0%\node.exe" "%dp0%\node_modules\@qwen-code\qwen-code\cli-entry.js" %*"#,
    )
    .unwrap();
    let (host, rx) = start(false);
    let mut plan = launch(&["--acp"]);
    plan.program = Program::Named("qwen".into());
    let path = std::env::join_paths([temp.0.as_path(), node.parent().unwrap()]).unwrap();
    plan.env.push(("Path".into(), Some(path.into_string().unwrap())));
    let id = host.spawn(plan);
    assert!(matches!(next(&rx),HostEvent::Spawned{process,executable,..} if process==id && std::path::Path::new(executable.as_str())==package.join("cli-entry.js")));
    assert!(matches!(next(&rx),HostEvent::Line{bytes,..} if bytes==br#"["--acp"]"#));
    assert!(matches!(next(&rx), HostEvent::Exited { code: Some(0), .. }));
    shutdown(&host, &rx);
}

#[cfg(target_os = "linux")]
#[test]
fn an_unconfirmed_exit_is_reported_once_before_or_after_goodbye() {
    for goodbye_first in [false, true] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_syntra-hostd")).arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut writer = child.stdin.take().unwrap();
        let mut reader = child.stdout.take().unwrap();
        frame::handshake_client(&mut reader, &mut writer).unwrap();
        let mut recv = || frame::read_frame::<FromHost>(&mut reader, &mut Vec::new()).unwrap();
        let mut send = |msg| frame::write_frame(&mut writer, &msg, &mut Vec::new()).unwrap();
        assert!(matches!(recv(), FromHost::Welcome { .. }));
        send(ToHost::Spawn { process: ProcessId(1), launch: launch(&["echo"]) });
        let FromHost::Spawned { os_pid, .. } = recv() else { panic!("not spawned") };
        let stat = fs::read_to_string(format!("/proc/{os_pid}/stat")).unwrap();
        let owner = stat.rsplit_once(')').unwrap().1.split_whitespace().nth(1).unwrap();
        let signal = |name: &str| assert!(Command::new("kill").args([name, owner]).status().unwrap().success());
        signal("-STOP");
        if goodbye_first {
            send(ToHost::Goodbye { grace_ms: 2000 });
            while !matches!(recv(), FromHost::StdinClosed { .. }) {}
        }
        signal("-KILL");
        loop {
            match recv() {
                FromHost::Exited { cleanup, .. } => {
                    assert_eq!(cleanup, Cleanup::Unknown);
                    break;
                }
                FromHost::Drained { .. } => panic!("exit not reported"),
                _ => {}
            }
        }
        if !goodbye_first {
            send(ToHost::Goodbye { grace_ms: 100 });
        }
        assert_eq!(recv(), FromHost::Drained { cleanup: Cleanup::Complete });
        assert!(child.wait().unwrap().success());
    }
}
