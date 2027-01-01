#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn four_silent_lines_never_block_twenty_other_processes() {
    let mut lines = lines::Lines::default();
    for i in 1..=24 {
        lines.open(ProcessId(i));
    }
    let mut rejected = Vec::new();
    let mut complete = 0;
    let mut event = |event| match event {
        HostEvent::LineTooLong { process, shared: true } => rejected.push(process),
        HostEvent::Line { bytes, .. } => {
            assert_eq!(bytes, b"hello");
            complete += 1;
        }
        _ => unreachable!(),
    };
    let chunk = vec![b'a'; MAX_CHUNK];
    for _ in 0..256 {
        for i in 1..=4 {
            lines.output(ProcessId(i), Pipe::Stdout, &chunk, &mut event);
        }
    }
    for i in 5..=24 {
        lines.output(ProcessId(i), Pipe::Stdout, b"he", &mut event);
        lines.output(ProcessId(i), Pipe::Stdout, b"llo\r\n", &mut event);
    }
    assert_eq!(complete, 20);
    assert_eq!(rejected.len(), 1);
    assert!(rejected[0].0 <= 4);
}

#[test]
fn a_long_line_is_not_copied_again_for_every_chunk() {
    let mut lines = lines::Lines::default();
    lines.open(ProcessId(1));
    let chunk = vec![b'a'; MAX_CHUNK];
    let (mut reserved, mut moves) = (0, 0);
    for _ in 0..480 {
        lines.output(ProcessId(1), Pipe::Stdout, &chunk, |_| panic!());
        moves += usize::from(std::mem::replace(&mut reserved, lines.used) != lines.used);
    }
    assert!(moves < 24, "{moves}");
    let mut received = 0;
    lines.output(ProcessId(1), Pipe::Stdout, b"end\n", |event| {
        if let HostEvent::Line { bytes, .. } = event {
            received = bytes.len()
        }
    });
    assert_eq!((received, lines.used), (480 * MAX_CHUNK + 3, 0));
}

#[test]
fn generations_reject_late_events() {
    let (tx, rx) = bounded(2);
    let gate = Generations::default();
    let old = gate.next(Box::new(move |_| {
        let _ = tx.send(1);
    }));
    let new = gate.next(Box::new(|_| {}));
    old(HostEvent::Drained { cleanup: Cleanup::Complete });
    new(HostEvent::Drained { cleanup: Cleanup::Complete });
    assert!(rx.try_recv().is_err());
}

#[test]
fn frame_limit_includes_the_request_envelope() {
    let (tx, commands) = bounded(4);
    let (responses, rx) = bounded(4);
    let host = connect(Transport::channels(tx, rx), Box::new(|_| {}), |_| Ok(())).unwrap();
    responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
    let stat = |id, size| ToHost::Request { id: RequestId(id), request: Request::Stat { path: "x".repeat(size), base: None } };
    let overhead = postcard::experimental::serialized_size(&stat(1, MAX_FRAME)).unwrap() - MAX_FRAME;
    let exact = stat(1, MAX_FRAME - overhead);
    assert_eq!(postcard::experimental::serialized_size(&exact).unwrap(), MAX_FRAME);
    assert!(host.send(exact));
    assert!(!host.send(stat(2, MAX_FRAME - overhead + 1)));
    assert!(host.send(ToHost::Ping { nonce: 8 }));
    assert!(matches!(commands.recv_timeout(Duration::from_secs(2)), Ok(ToHost::Request { id: RequestId(1), .. })));
    assert!(matches!(commands.recv_timeout(Duration::from_secs(2)), Ok(ToHost::Ping { nonce: 8 })));
}

#[test]
fn git_protocol_eight_keeps_both_boolean_fields_and_rejects_notices() {
    use syntra_core::git::{DiffNotice, GitCoverage, GitData, GitFile, GitFileKind, GitStats};
    let files = [GitFileKind::Filtered, GitFileKind::Uncounted].map(|kind| GitFile { kind, ..Default::default() }).into();
    let stats = GitStats { files, coverage: GitCoverage::IncompleteCounts, ..Default::default() };
    let reply = |data| FromHost::Reply { id: RequestId(1), result: Ok(Reply::GitData(data)) };
    let msg = reply(GitData::Files(Box::new(stats)));
    assert_eq!(msg.clone().for_version(11), msg);
    let old = msg.clone().for_version(8);
    assert_eq!(msg.for_version(10), old);
    let bytes = postcard::to_stdvec(&old).unwrap();
    assert_eq!(&bytes[bytes.len() - 2..], &[1, 1]);
    assert_eq!(postcard::from_bytes::<FromHost>(&bytes).unwrap(), old);
    assert_eq!(postcard::from_bytes::<GitCoverage>(&[0]).unwrap(), GitCoverage::Complete);
    assert_eq!(postcard::from_bytes::<GitFileKind>(&[0]).unwrap(), GitFileKind::Text);
    for version in [8, 10] {
        assert!(matches!(reply(GitData::Notice(DiffNotice::Empty)).for_version(version), FromHost::Reply { result: Err(_), .. }));
    }
}

#[test]
fn installation_keeps_its_released_wire_positions_and_versions() {
    use syntra_core::event::ProviderKind::Codex;
    use syntra_core::maintenance::{InstallError, InstallProgress, Installer, Inventory};
    let install = Request::Install { provider: Codex, installer: Installer::Official };
    let inspect = Request::InspectInstall(Codex);
    let reviewed = Request::ReviewedInstall { provider: Codex, installer: Installer::Npm, preview: "a".into() };
    let codex = postcard::to_stdvec(&Codex).unwrap();
    assert_eq!(postcard::to_stdvec(&install).unwrap(), [&[16], codex.as_slice(), &[0]].concat());
    assert_eq!(postcard::to_stdvec(&inspect).unwrap(), [&[17], codex.as_slice()].concat());
    assert_eq!(postcard::to_stdvec(&reviewed).unwrap(), [&[18], codex.as_slice(), &[1, 1, b'a']].concat());
    let replies = [Reply::Inventory(Inventory::default()), Reply::InstallFailed(InstallError::TimedOut), Reply::InstallProgress(InstallProgress::Started), Reply::NpmDownloaded { prefix: String::new() }];
    assert_eq!(replies.map(|reply| postcard::to_stdvec(&reply).unwrap()[0]), [14, 15, 16, 17]);

    let (tx, commands) = bounded(4);
    let (responses, rx) = bounded(4);
    let (events, seen) = bounded(4);
    let transport = Transport::channels(tx, rx);
    let negotiated = transport.version.clone();
    let host = connect(
        transport,
        Box::new(move |e| {
            let _ = events.send(e);
        }),
        |_| Ok(()),
    )
    .unwrap();
    responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
    let wait = Duration::from_secs(2);
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Ready(_))));
    let history = Request::ZCodeHistory { launcher: None, query: ZCodeHistory::List { id: None } };
    let zcode = Request::InspectInstall(syntra_core::event::ProviderKind::ZCode);
    let agy_history = Request::AntigravityHistory { launcher: None, query: AntigravityHistory::List { cursor: None } };
    let agy = Request::InspectInstall(syntra_core::event::ProviderKind::Antigravity);
    let access = Request::ProviderAccess { launch: Launch { program: Program::Named("kimi".into()), cwd: "/tmp".into(), args: vec![], env: vec![] }, provider: syntra_core::event::ProviderKind::Kimi };
    let kimi_home = Request::ProviderHome { provider: syntra_core::event::ProviderKind::Kimi };
    let logout = Request::ProviderLogout { launch: Launch { program: Program::Named("kimi".into()), cwd: "/tmp".into(), args: vec![], env: vec![] }, provider: syntra_core::event::ProviderKind::Kimi };
    assert_eq!([&access, &kimi_home, &logout].map(|request| postcard::to_stdvec(request).unwrap()[0]), [29, 30, 31]);
    let probe = Request::AntigravityProbe { launch: Launch { program: Program::Named("agy".into()), cwd: "/tmp".into(), args: vec![], env: vec![] }, executable: "/bin/agy".into(), asked_ms: 10 };
    for (request, needed) in [(install, 9), (inspect, 10), (reviewed, 10), (history, 12), (zcode, 12), (agy_history, 13), (agy, 13), (probe, 13), (access, 19), (kimi_home, 19), (logout, 19)] {
        negotiated.store(needed - 1, Ordering::Release);
        let id = host.request(request.clone());
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
        negotiated.store(needed, Ordering::Release);
        let id = host.request(request.clone());
        assert_eq!(commands.recv_timeout(wait).unwrap(), ToHost::Request { id, request });
    }
}

#[test]
fn edit_review_is_refused_locally_on_protocol_four_without_breaking_git_inspection() {
    use syntra_core::git::{AgentEdit, EditAction, GitQuery};
    let (tx, commands) = bounded(4);
    let (responses, rx) = bounded(4);
    let (events, seen) = bounded(8);
    let transport = Transport::channels(tx, rx);
    let negotiated = transport.version.clone();
    negotiated.store(4, Ordering::Release);
    let host = connect(
        transport,
        Box::new(move |e| {
            let _ = events.send(e);
        }),
        |_| Ok(()),
    )
    .unwrap();
    responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
    let wait = Duration::from_secs(2);
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Ready(_))));
    let edit = AgentEdit { worktree: "/repo".into(), head: "a".repeat(40), dirty: vec![], path: "f".into(), other_paths: vec![], patches: vec![] };
    let id = host.request(Request::ReviewEdit { cwd: "/repo".into(), edit: Box::new(edit), action: EditAction::Preview });
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    let launch = Launch { program: Program::Named("codex".into()), cwd: "/repo".into(), args: vec![], env: vec![] };
    negotiated.store(OPENCODE_VERSION - 1, Ordering::Release);
    let server = Launch { program: Program::Named("opencode".into()), cwd: "/repo".into(), args: ["serve", "--hostname", "127.0.0.1", "--port", "0"].map(String::from).into(), env: vec![] };
    let process = ProcessId(33);
    for action in [ToHost::Probe { process, launch: server.clone() }, ToHost::Spawn { process, launch: server }] {
        assert!(host.send(action));
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::SpawnFailed { process: got, error: HostError { kind: HostErrorKind::Unsupported, .. } }) if got == process));
        assert!(commands.is_empty());
    }
    let mut ids = 40..;
    for args in [vec!["login"], vec!["login", "--region", "cn"], vec!["acp"]] {
        for (version, probe) in [(ACCESS_VERSION - 1, true), (ACCESS_VERSION - 1, false), (ACCESS_VERSION, true), (ACCESS_VERSION, false)] {
            negotiated.store(version, Ordering::Release);
            let process = ProcessId(ids.next().unwrap());
            let launch = Launch { program: Program::Named("kimi".into()), cwd: "/repo".into(), args: args.iter().map(|arg| (*arg).to_owned()).collect(), env: vec![] };
            let action = if probe { ToHost::Probe { process, launch } } else { ToHost::Spawn { process, launch } };
            assert!(host.send(action.clone()));
            if args[0] == "login" && version < ACCESS_VERSION {
                assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::SpawnFailed { process: got, error: HostError { kind: HostErrorKind::Unsupported, .. } }) if got == process));
            } else {
                assert_eq!(commands.recv_timeout(wait).unwrap(), action);
            }
        }
    }
    negotiated.store(13, Ordering::Release);
    let id = host.request(Request::CliVersion { launch: launch.clone(), provider: syntra_core::event::ProviderKind::Codex });
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    assert!(commands.is_empty());
    negotiated.store(4, Ordering::Release);
    let id = host.request(Request::Maintenance { launch, provider: syntra_core::event::ProviderKind::Codex, install: None });
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    let id = host.request(Request::Install { provider: syntra_core::event::ProviderKind::Codex, installer: syntra_core::maintenance::Installer::Official });
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    let id = host.request(Request::ProcessUsage);
    assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    let profile = Request::ReadProfileImage { root: "/repo".into(), path: "a.png".into(), live: (syntra_core::event::ProviderKind::Codex, None), login: 1, at_ms: 1, offset: 0, expected: None };
    let branch = Request::Utility { cwd: "/repo".into(), operation: syntra_core::command::Utility::WorktreeBranch("one".into()) };
    let since = GitQuery::Since { worktree: "/repo".into(), head: "a".repeat(40), path: None };
    let untracked = GitQuery::Untracked { worktree: "/repo".into(), path: "a".into() };
    let queries = [GitQuery::ReviewTargets, GitQuery::ReviewBase, GitQuery::Copies, since, untracked, GitQuery::TurnStart].map(|query| Request::ReadGit { cwd: "/repo".into(), query });
    for (version, request) in [4, 10].into_iter().flat_map(|version| queries.iter().chain([&profile, &branch]).map(move |request| (version, request.clone()))) {
        negotiated.store(version, Ordering::Release);
        let id = host.request(request);
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
    }
    negotiated.store(4, Ordering::Release);
    let id = host.request(Request::ReadGit { cwd: "/repo".into(), query: GitQuery::Worktrees });
    assert!(matches!(commands.recv_timeout(wait), Ok(ToHost::Request { id: got, request: Request::ReadGit { .. } }) if got == id));
}

#[test]
fn followup_explicit_probe_is_downgraded_for_older_helpers() {
    for version in [8, 10, 11] {
        let (tx, commands) = bounded(4);
        let (responses, rx) = bounded(4);
        let (events, seen) = bounded(4);
        let transport = Transport::channels(tx, rx);
        transport.version.store(version, Ordering::Release);
        let host = connect(
            transport,
            Box::new(move |e| {
                let _ = events.send(e);
            }),
            |_| Ok(()),
        )
        .unwrap();
        responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
        let wait = Duration::from_secs(2);
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Ready(_))));
        let launch = Launch { program: Program::Named("claude".into()), cwd: "/repo".into(), args: vec![], env: vec![] };
        let process = ProcessId(12);
        let probe = ToHost::Probe { process, launch: launch.clone() };
        assert!(host.send(probe.clone()));
        assert!(!host.send(probe.clone()));
        assert_eq!(commands.recv_timeout(wait).unwrap(), if version < 11 { ToHost::Spawn { process, launch } } else { probe });
    }
}

#[test]
fn older_helpers_can_check_npm_but_never_offer_or_start_an_unprotected_install() {
    use syntra_core::event::ProviderKind;
    use syntra_core::maintenance::{Issue, Method, Report, Ticket};
    let provider = ProviderKind::Codex;
    let ticket = Ticket { executable: "cli".into(), provider, method: Method::Npm, installed: "1.0.0".into(), latest: "2.0.0".into(), channel: "latest".into() };
    let launch = Launch { program: Program::Named("codex".into()), cwd: "/repo".into(), args: vec![], env: vec![] };
    for version in [8, 10] {
        let (tx, commands) = bounded(4);
        let (responses, rx) = bounded(4);
        let (events, seen) = bounded(4);
        let transport = Transport::channels(tx, rx);
        transport.version.store(version, Ordering::Release);
        let host = connect(
            transport,
            Box::new(move |e| {
                let _ = events.send(e);
            }),
            |_| Ok(()),
        )
        .unwrap();
        responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
        let wait = Duration::from_secs(2);
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Ready(_))));
        let id = host.request(Request::Maintenance { launch: launch.clone(), provider, install: None });
        assert!(matches!(commands.recv_timeout(wait), Ok(ToHost::Request { id: got, .. }) if got == id));
        let report = Report { executable: "cli".into(), installed: Some("1.0.0".into()), latest: Some("2.0.0".into()), method: Method::Npm, channel: None, issue: None, ticket: Some(ticket.clone()) };
        responses.send(FromHost::Reply { id, result: Ok(Reply::Maintenance(Box::new(report))) }).unwrap();
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { result: Ok(Reply::Maintenance(r)), .. }) if r.issue == Some(Issue::Manual) && r.ticket.is_none()));
        let id = host.request(Request::NpmDownload { launch: launch.clone(), ticket: Box::new(ticket.clone()) });
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
        let id = host.request(Request::Maintenance { launch: launch.clone(), provider, install: Some(Box::new(ticket.clone())) });
        assert!(matches!(seen.recv_timeout(wait), Ok(HostEvent::Reply { id: got, result: Err(HostError { kind: HostErrorKind::Unsupported, .. }) }) if got == id));
        assert!(commands.is_empty());
    }
}

#[test]
fn pending_requests_are_uncertain_on_eof() {
    let (tx, commands) = bounded(4);
    let (responses, rx) = bounded(4);
    let (events, seen) = bounded(8);
    let host = connect(
        Transport::channels(tx, rx),
        Box::new(move |e| {
            let _ = events.send(e);
        }),
        |_| Ok(()),
    )
    .unwrap();
    responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
    assert!(matches!(seen.recv().unwrap(), HostEvent::Ready(_)));
    let id = host.request(Request::List { path: ".".into(), after: None, limit: 10 });
    assert!(matches!(commands.recv().unwrap(), ToHost::Request { .. }));
    drop(responses);
    assert!(matches!(seen.recv().unwrap(),HostEvent::Reply{id:got,result:Err(HostError{kind:HostErrorKind::OutcomeUnknown,..})} if got==id));
    assert!(matches!(seen.recv().unwrap(), HostEvent::Lost { .. }));
}

#[test]
fn closing_without_welcome_bypasses_saturated_command_queue() {
    let (tx, _commands) = bounded(1);
    let (_responses, rx) = bounded(1);
    let (events, seen) = bounded(2);
    let host = connect(
        Transport::channels(tx, rx),
        Box::new(move |event| {
            let _ = events.send(event);
        }),
        |_| Ok(()),
    )
    .unwrap();
    for nonce in 0..128 {
        assert!(host.send(ToHost::Ping { nonce }));
    }
    assert!(!host.send(ToHost::Ping { nonce: 128 }));
    assert!(host.shutdown(Duration::from_secs(2)));
    assert!(matches!(seen.recv_timeout(Duration::from_secs(1)), Ok(HostEvent::Drained { cleanup: Cleanup::Complete })));
}

#[test]
fn shutdown_interrupts_blocked_transport() {
    let (tx, _commands) = bounded(0);
    let (responses, rx) = bounded(1);
    let (events, seen) = bounded(2);
    let host = connect(
        Transport::channels(tx, rx),
        Box::new(move |event| {
            let _ = events.send(event);
        }),
        |_| Ok(()),
    )
    .unwrap();
    responses.send(FromHost::Welcome { facts: crate::server::facts() }).unwrap();
    assert!(matches!(seen.recv_timeout(Duration::from_secs(1)), Ok(HostEvent::Ready(_))));
    assert!(host.shutdown(Duration::ZERO));
    assert!(matches!(seen.recv_timeout(Duration::from_secs(2)), Ok(HostEvent::Lost { .. })));
}
