#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn review_cancel_during_suspend_does_not_leave_work_for_resume() {
    let (tx, rx) = bounded(4);
    let shared = Arc::new(Shared { generation: AtomicU64::new(1), waiting: Mutex::default(), sink: Box::new(move |e| tx.send(e).unwrap()), suspended: AtomicBool::new(true), paused: AtomicBool::new(false) });
    let mut session = Session { shared, inputs: HashMap::new(), rotation: VecDeque::new(), lines: Lines::default(), pending: VecDeque::new(), uploads: VecDeque::new(), heartbeat: Heartbeat::new(Instant::now()), closing: false };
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
