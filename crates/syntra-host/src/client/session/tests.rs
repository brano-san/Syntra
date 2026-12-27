#![allow(clippy::unwrap_used)]
use super::*;

fn session(suspended: bool) -> (Session, Receiver<HostEvent>) {
    let (tx, rx) = bounded(4);
    let shared = Arc::new(Shared { generation: AtomicU64::new(1), waiting: Mutex::default(), sink: Box::new(move |e| tx.send(e).unwrap()), suspended: AtomicBool::new(suspended), paused: AtomicBool::new(false) });
    let session = Session { shared, inputs: HashMap::new(), rotation: VecDeque::new(), lines: Lines::default(), pending: VecDeque::new(), uploads: VecDeque::new(), heartbeat: Heartbeat::new(Instant::now()), closing: false };
    (session, rx)
}

#[test]
fn sending_during_output_moves_the_line_once_and_waits_for_the_last_credit() {
    let (mut session, rx) = session(false);
    let process = ProcessId(9);
    session.rotation.push_back(process);
    session.inputs.insert(process, Input { returned: [512, 0], ..Input::default() });
    let bytes = b"send\n".to_vec();
    let allocation = bytes.as_ptr();
    let line = Line { bytes, sent: 0, written: 0, urgent: false, tag: Some("msg".into()) };
    session.action(Action::Line { process, line });
    session.action(Action::Frame(ToHost::CloseStdin { process }));
    assert!(matches!(session.next(), Some(ToHost::Stdin { bytes, .. }) if bytes.0.as_ptr() == allocation && bytes.0 == b"send\n"));
    assert!(matches!(session.next(), Some(ToHost::Credit { pipe: Pipe::Stdout, bytes: 512, .. })));
    session.message(FromHost::StdinCredit { process, bytes: 4 }).unwrap();
    assert!(session.next().is_none());
    assert!(rx.is_empty());
    session.message(FromHost::StdinCredit { process, bytes: 1 }).unwrap();
    assert!(matches!(rx.try_recv(), Ok(HostEvent::Written { tag, .. }) if tag.as_str() == "msg"));
    assert!(matches!(session.next(), Some(ToHost::CloseStdin { .. })));
    assert!(session.next().is_none());
}

#[test]
fn stdin_window_limits_large_lines_and_releases_storage_before_confirmation() {
    let size = STDIN_WINDOW as usize;
    let mut line = Line { bytes: vec![1; size + 8], sent: 0, written: 0, urgent: false, tag: None };
    while line.sent < size {
        assert_eq!(line.chunk().unwrap().0.len(), MAX_CHUNK);
    }
    assert!(line.chunk().is_none());
    line.written += 8;
    assert_eq!(line.chunk().unwrap().0, [1; 8]);
    assert_eq!(line.bytes.capacity(), 0);
    assert!(line.chunk().is_none());
}

#[test]
fn review_cancel_during_suspend_does_not_leave_work_for_resume() {
    let (mut session, rx) = session(true);
    let id = RequestId(7);
    let process = ProcessId(9);
    session.shared.lock().requests.insert(id);
    session.shared.lock().spawning.insert(process);
    session.shared.lock().upload_bytes = 3;
    let frame = ToHost::Request { id, request: Request::Write { path: "test".into(), size: 3, create_new: true } };
    session.action(Action::Upload { id, frame, bytes: vec![1, 2, 3] });
    let launch = Launch { program: Program::Named("test".into()), cwd: ".".into(), args: vec![], env: vec![] };
    session.action(Action::Frame(ToHost::Spawn { process, launch }));
    session.action(Action::Frame(ToHost::Cancel { id }));
    session.action(Action::Frame(ToHost::Kill { process, grace_ms: 0 }));
    assert!(session.pending.is_empty());
    assert!(session.uploads.is_empty());
    let state = session.shared.lock();
    assert!(state.requests.is_empty() && state.spawning.is_empty());
    assert_eq!(state.upload_bytes, 0);
    assert!(matches!(rx.try_recv(), Ok(HostEvent::Reply {id: RequestId(7), result: Err(e)}) if e.kind == HostErrorKind::Cancelled));
    assert!(matches!(rx.try_recv(), Ok(HostEvent::SpawnFailed {process: ProcessId(9), error}) if error.kind == HostErrorKind::Cancelled));
    assert!(rx.is_empty());
}

#[test]
fn suspend_requires_fresh_matching_pong() {
    let shared = Shared { generation: AtomicU64::new(7), waiting: Mutex::default(), sink: Box::new(|_| {}), suspended: AtomicBool::new(false), paused: AtomicBool::new(false) };
    let start = Instant::now();
    let mut beat = Heartbeat::new(start);
    assert!(matches!(beat.tick(start + PERIOD, &shared), Ok(Some(ToHost::Ping { nonce: 1 }))));
    beat.tick(start + PERIOD * 2, &shared).unwrap();
    beat.tick(start + PERIOD * 3, &shared).unwrap();
    let resume = start + Duration::from_secs(3600);
    assert!(matches!(beat.tick(resume, &shared), Ok(Some(ToHost::Ping { nonce: 4 }))));
    beat.pong(3, &shared);
    assert!(shared.suspended.load(Ordering::Acquire));
    beat.tick(resume + PERIOD, &shared).unwrap();
    beat.pong(4, &shared);
    assert!(shared.suspended.load(Ordering::Acquire));
    beat.pong(5, &shared);
    assert!(!shared.suspended.load(Ordering::Acquire));
    assert!(beat.waiting.is_none());
}
