#![allow(clippy::unwrap_used)]
use super::*;

fn launch() -> Launch {
    Launch { program: Program::Named("qwen".into()), args: vec!["--syntra-qwen-http".into()], cwd: "/work".into(), env: vec![] }
}

#[test]
fn qwen_existing_only_refuses_to_launch_a_new_process() {
    let registry = Registry::default();
    let usage = crate::usage::Registry::default();
    assert!(matches!(registry.acquire_mode(&usage, ProcessId(1), "missing".into(), launch(), true), Err(e) if e.message == "qwen daemon not running"));
    assert!(registry.0.lock().unwrap().is_empty());
}

#[test]
fn qwen_is_not_routed_by_program_name_alone_and_never_falls_back_to_external_services() {
    for mode in ["auto", "managed", "existing", "unknown"] {
        let mut plan = launch();
        plan.args.push(mode.into());
        if matches!(mode, "auto" | "managed" | "existing") {
            assert_eq!(managed(&mut plan), Ok(true));
            assert!(plan.args.is_empty());
        } else {
            assert!(matches!(managed(&mut plan), Err(e) if e.kind == HostErrorKind::Unsupported));
        }
    }
    let mut plan = launch();
    plan.args = vec!["--version".into()];
    assert_eq!(managed(&mut plan), Ok(false));
    plan.args = vec!["--acp".into()];
    assert_eq!(managed(&mut plan), Ok(false));
    let mut other = launch();
    other.program = Program::Named("codex".into());
    assert_eq!(managed(&mut other), Ok(false));
}

#[test]
fn qwen_registration_has_one_writer_and_rechecks_route_identity_for_each_reader() {
    let route = WorkspaceRoute::from("/project");
    let (_keep, stop) = bounded(0);
    let (started, ready) = bounded(1);
    let (resume, next) = bounded(1);
    let writer = route.clone();
    let alive = stop.clone();
    let task = thread::spawn(move || {
        writer.verify(&alive, |can_register| {
            assert!(can_register);
            started.send(()).unwrap();
            next.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok("workspace".into())
        })
    });
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(route.confirmed().is_none());
    let (cancel, stopped) = bounded(1);
    cancel.send(()).unwrap();
    assert_eq!(route.verify(&stopped, |_| unreachable!()), Err("closed"));
    let reader = route.clone();
    let alive = stop.clone();
    let waiter = thread::spawn(move || {
        reader.verify(&alive, |can_register| {
            assert!(!can_register);
            Ok("workspace".into())
        })
    });
    resume.send(()).unwrap();
    assert_eq!(task.join().unwrap().unwrap(), "workspace");
    assert_eq!(waiter.join().unwrap().unwrap(), "workspace");
    assert_eq!(route.confirmed(), Some("workspace"));
    assert_eq!(route.verify(&stop, |_| Ok("another".into())), Err("workspace_mismatch"));
    assert_eq!(route.confirmed(), Some("workspace"));
}

#[test]
fn qwen_failed_registration_neither_retries_nor_exhausts_workspace_capacity() {
    let (_keep, stop) = bounded(0);
    let mut routes = vec![WorkspaceRoute::primary("/startup")];
    routes[0].verify(&stop, |_| Err("workspace_mismatch")).unwrap_err();
    prune_unconfirmed(&mut routes);
    assert!(!can_add_workspace(&routes, Path::new("/startup/nested")));
    routes[0]
        .verify(&stop, |can_register| {
            assert!(!can_register);
            Ok("primary".into())
        })
        .unwrap();
    for i in 0..MAX_SESSIONS * 2 {
        let route = WorkspaceRoute::from(format!("/project-{i}").as_str());
        assert!(can_add_workspace(&routes, Path::new(&route.cwd)));
        routes.push(route.clone());
        assert_eq!(route.verify(&stop, |_| Err("untrusted_workspace")), Err("untrusted_workspace"));
        assert_eq!(route.verify(&stop, |_| unreachable!()), Err("untrusted_workspace"));
        prune_unconfirmed(&mut routes);
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].confirmed(), Some("primary"));
    }
}

#[test]
fn nested_roots_cannot_share_a_qwen_daemon_but_siblings_can() {
    let active = ["/work/orchard".into(), "/other".into()];
    for path in ["/work", "/work/orchard", "/other/child"] {
        assert!(!can_add_workspace(&active, Path::new(path)));
    }
    for path in ["/work/orchard-tools", "/other2"] {
        assert!(can_add_workspace(&active, Path::new(path)));
    }
}

#[test]
fn qwen_managed_launch_keeps_npm_prefix_and_never_passes_the_ephemeral_bearer_in_arguments() {
    let mut plan = launch();
    assert_eq!(managed(&mut plan), Ok(true));
    plan.args.push("cli-entry.js".into());
    let ephemeral = random_id().unwrap();
    assert_eq!(ephemeral.len(), 64);
    assert!(random_id().unwrap() != ephemeral);
    configure(&mut plan, &ephemeral);
    assert!(plan.args.iter().all(|arg| !arg.contains(&ephemeral)));
    assert!(plan.env.iter().any(|(key, value)| key == "QWEN_SERVER_TOKEN" && value.as_ref() == Some(&ephemeral)));
    assert_eq!(plan.args, ["cli-entry.js", "serve", "--hostname", "127.0.0.1", "--port", "0", "--require-auth", "--no-web", "--no-token-qr", "--max-total-sessions", "16", "--max-pending-prompts-per-session", "2", "--workspace", "/work"]);
}

#[test]
fn qwen_listener_requires_an_api_server_on_an_exact_loopback_address_and_a_bounded_banner() {
    let banner = "qwen serve listening on http://127.0.0.1:4170 (mode=http-bridge, workspace=/work)\r\n";
    assert_eq!(announced_port(format!("loading\n{banner}").as_bytes()), Some(4170));
    for address in ["0.0.0.0:4170", "127.0.0.1:0", "[::1]:4170", "127.0.0.1:4170/path", "127.0.0.1:65536", "127.0.0.1:1@host:4170"] {
        assert_eq!(announced_port(banner.replace("127.0.0.1:4170", address).as_bytes()), None);
    }
    assert_eq!(announced_port(banner.trim().as_bytes()), None);
    assert_eq!(announced_port(format!("{}\n{banner}", "x".repeat(65536)).as_bytes()), None);
}

#[cfg(windows)]
fn health(endpoint: &Endpoint, authenticated: bool) -> u16 {
    let mut stream = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], endpoint.port).into(), Duration::from_secs(3)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    write!(stream, "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n", endpoint.port).unwrap();
    if authenticated {
        write!(stream, "Authorization: Bearer {}\r\n", endpoint.token).unwrap();
    }
    stream.write_all(b"\r\n").unwrap();
    let mut status = String::new();
    io::BufReader::new(stream).take(256).read_line(&mut status).unwrap();
    status.split_ascii_whitespace().nth(1).unwrap().parse().unwrap()
}

#[cfg(windows)]
#[test]
#[ignore = "requires absolute SYNTRA_TEST_NODE and SYNTRA_TEST_QWEN_CLI paths to Node and a private npm cli-entry.js"]
fn qwen_live_authenticated_shared_daemon() {
    let node = std::path::PathBuf::from(std::env::var_os("SYNTRA_TEST_NODE").unwrap());
    let cli = std::path::PathBuf::from(std::env::var_os("SYNTRA_TEST_QWEN_CLI").unwrap());
    assert!(node.is_absolute() && cli.is_absolute() && node.is_file() && cli.is_file());
    let root = std::env::temp_dir().join(format!("syntra-qwen-test-{}", random_id().unwrap()));
    std::fs::create_dir(&root).unwrap();
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let mut test = std::process::Command::new(std::env::current_exe().unwrap());
    test.env_clear().env("SystemRoot", &system).env("PATH", std::env::join_paths([node.parent().unwrap(), &system.join("System32")]).unwrap());
    test.env("SYNTRA_TEST_NODE", node).env("SYNTRA_TEST_QWEN_CLI", cli).env("SYNTRA_QWEN_TEST_ROOT", &root);
    for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "QWEN_HOME", "QWEN_RUNTIME_DIR", "TMP", "TEMP"] {
        test.env(name, &root);
    }
    let run = test.current_dir(&root).args(["--ignored", "--exact", "--nocapture", "server::qwen::tests::qwen_isolated_live_worker"]).status().unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(run.success());
}

#[cfg(windows)]
#[test]
#[ignore = "private worker for qwen_live_authenticated_shared_daemon"]
fn qwen_isolated_live_worker() {
    let root = std::env::var("SYNTRA_QWEN_TEST_ROOT").unwrap();
    assert_eq!(std::env::var("USERPROFILE").unwrap(), root);
    let exe = std::env::var("SYNTRA_TEST_NODE").unwrap();
    let registry = Registry::default();
    let usage = crate::usage::Registry::default();
    let start = Instant::now();
    let mut plan = launch();
    plan.args = vec![std::env::var("SYNTRA_TEST_QWEN_CLI").unwrap()];
    let first_project = std::path::Path::new(&root).join("first project");
    std::fs::create_dir(&first_project).unwrap();
    plan.cwd = first_project.to_str().unwrap().to_string();
    let mut first = registry.acquire_mode(&usage, ProcessId(1), exe.clone(), plan.clone(), false).unwrap();
    let second_project = std::path::Path::new(&root).join("other project");
    std::fs::create_dir(&second_project).unwrap();
    plan.cwd = second_project.to_str().unwrap().to_string();
    assert!(matches!(registry.acquire_mode(&usage, ProcessId(2), exe.clone(), plan.clone(), true), Err(e) if e.message == "qwen daemon not running"));
    let mut second = registry.acquire_mode(&usage, ProcessId(2), exe.clone(), plan.clone(), false).unwrap();
    assert!(matches!(registry.acquire_mode(&usage, ProcessId(3), exe.clone(), plan.clone(), true), Err(e) if e.message == "qwen daemon not running"));
    assert_eq!(first.pid, second.pid);
    let endpoint = loop {
        if let Some(endpoint) = first.endpoint().unwrap() {
            break endpoint;
        }
        thread::park_timeout(Duration::from_millis(20));
    };
    assert_eq!(endpoint.generation, second.endpoint().unwrap().unwrap().generation);
    let duration = start.elapsed();
    assert_eq!(health(&endpoint, false), 401);
    assert_eq!(health(&endpoint, true), 200);
    let probe = |lease: &Lease, path: &Path| {
        let (send, commands) = bounded(1);
        let (output, events) = bounded(2);
        let (_keep, stop) = bounded(0);
        send.send(br#"{"op":"open","probe":true}"#.to_vec()).unwrap();
        drop(send);
        let result = run(endpoint.clone(), lease.route().unwrap(), commands, output, stop, bounded(1).0);
        let ready: serde_json::Value = serde_json::from_slice(&events.try_recv().unwrap()).unwrap();
        assert_eq!(ready["type"], "ready", "probe result: {}", ready["code"]);
        assert_eq!(ready["generation"], endpoint.generation);
        assert_eq!(ready["session"]["qwenInventory"]["browser"], path == first_project);
        assert!(ready["session"]["qwenInventory"]["skills"].is_array());
        assert!(ready["session"]["qwenInventory"]["agents"].is_array());
        assert!(ready["session"]["qwenInventory"]["extensions"].is_array());
        assert!(result.is_ok());
        ready["workspace"].as_str().unwrap().to_string()
    };
    assert_ne!(probe(&first, &first_project), probe(&second, &second_project));
    let mut other_profile = plan.clone();
    other_profile.env.push(("QWEN_HOME".into(), Some(root.clone())));
    assert!(matches!(registry.acquire_mode(&usage, ProcessId(3), exe.clone(), other_profile, true),Err(e) if e.message=="qwen daemon not running"));
    let mut previous = registry.acquire_mode(&usage, ProcessId(3), exe.clone(), plan.clone(), true).unwrap();
    assert_eq!(previous.release(), Cleanup::Complete);
    let reused = registry.acquire_mode(&usage, ProcessId(3), exe.clone(), plan.clone(), true).unwrap();
    drop(previous);
    assert!(reused.alive());
    drop(reused);
    let read = |query| match registry.history(query, &std::sync::atomic::AtomicBool::new(false)).unwrap() {
        Reply::Bytes { bytes, .. } => bytes.0,
        _ => Vec::new(),
    };
    let workspaces: Vec<QwenWorkspace> = serde_json::from_slice(&read(QwenHistory::Workspaces { launcher: None })).unwrap();
    assert_eq!(workspaces.len(), 2);
    for scope in workspaces {
        let query = QwenPage::Sessions { cursor: None, archived: false };
        let listing: serde_json::Value = serde_json::from_slice(&read(QwenHistory::Page { scope, query })).unwrap();
        assert!(listing["sessions"].as_array().unwrap().is_empty());
    }
    let mut clients = (3..=MAX_SESSIONS as u32).map(|id| registry.acquire_mode(&usage, ProcessId(id), exe.clone(), plan.clone(), true).unwrap()).collect::<Vec<_>>();
    assert!(clients.iter().all(|client| client.pid == first.pid));
    assert!(matches!(registry.acquire_mode(&usage, ProcessId(100), exe, plan, false), Err(e) if e.kind == HostErrorKind::TooLarge));
    for mut client in clients.drain(..) {
        assert_eq!(client.release(), Cleanup::Complete);
    }
    thread::sleep(Duration::from_secs(3));
    let started = usage.snapshot(&std::sync::atomic::AtomicBool::new(false));
    let idle = Instant::now();
    thread::sleep(Duration::from_secs(2));
    let counters = usage.snapshot(&std::sync::atomic::AtomicBool::new(false));
    let cpu_ns = counters
        .members
        .iter()
        .filter_map(|(_, counter)| {
            let (_, prior) = started.members.iter().find(|(_, member)| member.pid == counter.pid && member.started == counter.started)?;
            counter.cpu_ns.checked_sub(prior.cpu_ns)
        })
        .sum::<u64>();
    let idle_cpu = cpu_ns as f64 * 100.0 / idle.elapsed().as_nanos() as f64;
    assert!(counters.members.iter().all(|(process, _)| process == &ProcessId(1)));
    assert_eq!(counters.members.iter().filter(|(_, counter)| counter.pid == first.pid).count(), 1);
    assert_eq!(first.release(), Cleanup::Complete);
    assert!(second.alive());
    assert_eq!(health(&endpoint, true), 200);
    let current = usage.snapshot(&std::sync::atomic::AtomicBool::new(false));
    assert!(current.members.iter().any(|(process, counter)| process == &ProcessId(2) && counter.pid == second.pid));
    let close = Instant::now();
    assert_eq!(second.release(), Cleanup::Complete);
    println!("qwen start={duration:?}, CPU (2 s, one core)={idle_cpu:.2}%, processes={}, resident={} KiB, shutdown={:?}", counters.members.len(), counters.members.iter().filter_map(|(_, counter)| counter.resident).sum::<u64>() / 1024, close.elapsed());
    assert!(std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], endpoint.port).into(), Duration::from_secs(1)).is_err());
}

#[test]
fn qwen_waiting_chat_takes_over_a_cancelled_registration_and_sees_the_original_error() {
    let (_keep, stop) = bounded(0);
    let waiting = |first: Result<String, &'static str>, second: fn(bool) -> Result<String, &'static str>| {
        let route = WorkspaceRoute::from("/project");
        let (started, ready) = bounded(1);
        let (resume, next) = bounded(1);
        let writer = route.clone();
        let alive = stop.clone();
        let task = thread::spawn(move || {
            writer.verify(&alive, |_| {
                started.send(()).unwrap();
                next.recv_timeout(Duration::from_secs(5)).unwrap();
                first
            })
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut routes = vec![route.clone()];
        prune_unconfirmed(&mut routes);
        assert_eq!(routes.len(), 1);
        let reader = route.clone();
        let alive = stop.clone();
        let waiter = thread::spawn(move || reader.verify(&alive, second));
        resume.send(()).unwrap();
        task.join().unwrap().unwrap_err();
        (waiter.join().unwrap(), route)
    };
    let (result, route) = waiting(Err("closed"), |can_register| {
        assert!(can_register);
        Ok("workspace".into())
    });
    assert_eq!(result.as_deref(), Ok("workspace"));
    assert_eq!(route.confirmed(), Some("workspace"));
    let (result, _) = waiting(Err("daemon_lost"), |_| unreachable!());
    assert_eq!(result, Err("daemon_lost"));
}
