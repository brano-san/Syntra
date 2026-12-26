use super::*;
use crate::document::Document;
use crate::transcript::Body;

const LINK: ConnectionId = ConnectionId(7);

fn state() -> SessionState {
    let mut state = SessionState::new(SessionId(1), Resume::default());
    state.connecting(LINK);
    state
}

fn event_on(connection: ConnectionId, scope: Scope, event: AgentEvent) -> SessionEvent {
    SessionEvent { session: SessionId(1), connection, at_ms: 5, scope, event }
}

fn feed(state: &mut SessionState, event: AgentEvent) {
    assert!(state.apply(event_on(LINK, Scope::Foreground, event)));
}

fn turn(state: &mut SessionState, name: &str) {
    feed(state, AgentEvent::TurnStarted { turn: name.into(), origin: TurnOrigin::Unknown });
}

fn command(background: bool) -> Operation {
    Operation { kind: OperationKind::Command, title: "run".into(), input: None, cwd: None, paths: Vec::new(), background }
}

fn request(serial: u32) -> ApprovalRequest {
    ApprovalRequest { id: ApprovalId { connection: LINK, serial }, operation: None, blocking: true, subject: ApprovalSubject::Command { command: "ls".into(), cwd: None, kind: CommandRequest::Run, extra: Vec::new() }, reason: None, options: Vec::new() }
}

fn worker(id: &str, status: WorkerStatus) -> Worker {
    Worker { id: id.into(), run: 1, kind: WorkerKind::Task, parent: None, operation: None, title: id.into(), role: None, status, started_ms: Some(1), ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: false }
}

#[test]
fn events_of_an_old_connection_are_refused() {
    let mut state = state();
    let late = event_on(ConnectionId(6), Scope::Foreground, AgentEvent::TextFinished { key: "m".into(), text: "ghost".into() });
    assert!(!state.apply(late));
    assert!(state.transcript().is_empty());
}

#[test]
fn an_approval_can_be_answered_once_and_dies_with_the_connection() {
    let mut state = state();
    turn(&mut state, "t1");
    feed(&mut state, AgentEvent::ApprovalRequested(request(0)));
    feed(&mut state, AgentEvent::ApprovalRequested(request(0)));
    assert_eq!((state.status().approvals.len(), state.status().activity()), (1, Activity::NeedsAnswer));
    let id = request(0).id;
    assert!(state.answered(id));
    assert!(!state.answered(id));
    assert_eq!(state.status().activity(), Activity::Running);
    feed(&mut state, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: String::new(), resumable: true });
    state.connecting(ConnectionId(8));
    assert!(!state.answered(id));
    assert!(matches!(state.transcript().block(BlockId(0)).unwrap().body, Body::Approval { resolution: Some(ApprovalResolution::Withdrawn), .. }));
}

#[test]
fn a_background_agent_keeps_its_approval_when_the_turn_ends() {
    let mut state = state();
    turn(&mut state, "t1");
    assert!(state.apply(event_on(LINK, Scope::Worker("a".into()), AgentEvent::ApprovalRequested(request(1)))));
    feed(&mut state, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Completed });
    assert_eq!(state.status().activity(), Activity::NeedsAnswer);
    assert!(matches!(&state.transcript().block(BlockId(0)).unwrap().body, Body::Approval { worker: Some(_), resolution: None, .. }));
}

#[test]
fn a_child_turn_does_not_touch_the_foreground_turn_or_text() {
    let mut state = state();
    turn(&mut state, "parent");
    let child = Scope::Worker("child".into());
    for event in [AgentEvent::TurnStarted { turn: "c1".into(), origin: TurnOrigin::Unknown }, AgentEvent::TextFinished { key: "m".into(), text: "from the child".into() }, AgentEvent::TurnEnded { turn: "c1".into(), outcome: TurnOutcome::Completed }] {
        assert!(state.apply(event_on(LINK, child.clone(), event)));
    }
    assert_eq!(state.status().turn.as_ref().unwrap().id, "parent".into());
    assert!(state.transcript().is_empty());
    let batch = state.take_batch().unwrap();
    assert!(batch.changes.iter().any(|change| matches!(change, Change::Block { stream, .. } if *stream == child)));
}

#[test]
fn the_end_of_an_earlier_turn_does_not_stop_the_current_one() {
    let mut state = state();
    turn(&mut state, "t2");
    feed(&mut state, AgentEvent::OperationStarted { key: "op".into(), operation: command(false) });
    feed(&mut state, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Interrupted });
    assert!(state.status().turn.is_some());
    state.interrupting(&"t1".into());
    assert!(!state.status().turn.as_ref().unwrap().interrupting);
}

#[test]
fn a_lost_link_loses_workers_and_leaves_unsure_messages() {
    let mut state = state();
    state.queue_message(1, "u".into(), "go".into(), Vec::new(), false);
    feed(&mut state, AgentEvent::MessageSent { key: "u".into() });
    feed(&mut state, AgentEvent::WorkerUpserted(worker("w", WorkerStatus::Running)));
    feed(&mut state, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: "gone".into(), resumable: true });
    assert_eq!(state.workers().all()[0].status, WorkerStatus::Lost);
    assert!(matches!(state.transcript().block(BlockId(0)).unwrap().body, Body::User { delivery: Delivery::Unconfirmed, .. }));
    assert!(matches!(state.status().link, Link::Lost { resumable: true, .. }));
}

#[test]
fn a_long_session_keeps_a_small_live_set_and_a_complete_mirror() {
    let mut state = state();
    let mut mirror = Document::default();
    for n in 0..5_000 {
        feed(&mut state, AgentEvent::OperationStarted { key: format!("o{n}").into(), operation: command(false) });
        feed(&mut state, AgentEvent::OperationFinished { key: format!("o{n}").into(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } });
        feed(&mut state, AgentEvent::TextFinished { key: format!("m{n}").into(), text: "done".into() });
        for change in state.take_batch().unwrap().changes.iter() {
            if let Change::Block { patch, .. } = change {
                mirror.apply(patch.clone());
            }
        }
    }
    assert_eq!(mirror.len(), 10_000);
    assert!(state.transcript().live().count() <= LIVE_BLOCKS);
}

#[test]
fn a_repeated_request_after_the_answer_stays_closed() {
    let mut state = state();
    turn(&mut state, "t1");
    feed(&mut state, AgentEvent::ApprovalRequested(request(3)));
    let id = request(3).id;
    assert!(state.answered(id));
    feed(&mut state, AgentEvent::ApprovalResolved { id, resolution: ApprovalResolution::Allowed });
    feed(&mut state, AgentEvent::ApprovalRequested(request(3)));
    assert!(state.status().approvals.is_empty());
    assert!(!state.answered(id));
}

#[test]
fn a_failed_reply_asks_again_or_withdraws() {
    let mut state = state();
    turn(&mut state, "t1");
    feed(&mut state, AgentEvent::ApprovalRequested(request(4)));
    let id = request(4).id;
    assert!(state.answered(id));
    feed(&mut state, AgentEvent::ApprovalReplyFailed { id, retryable: true });
    assert_eq!(state.status().activity(), Activity::NeedsAnswer);
    assert!(state.answered(id));
    feed(&mut state, AgentEvent::ApprovalReplyFailed { id, retryable: false });
    assert!(state.status().approvals.is_empty());
}

#[test]
fn a_late_end_of_a_child_turn_leaves_the_next_one_running() {
    let mut state = state();
    let child = |event| event_on(LINK, Scope::Worker("a".into()), event);
    state.apply(child(AgentEvent::TurnStarted { turn: "t1".into(), origin: TurnOrigin::Unknown }));
    state.apply(child(AgentEvent::TurnStarted { turn: "t2".into(), origin: TurnOrigin::Unknown }));
    state.apply(child(AgentEvent::OperationStarted { key: "op".into(), operation: command(false) }));
    state.apply(child(AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Interrupted }));
    let body = &state.stream(&"a".into()).unwrap().block(BlockId(0)).unwrap().body;
    assert!(matches!(body, Body::Work(group) if group.operations[0].result.status == OperationStatus::Running));
}

#[test]
fn a_child_cannot_disconnect_the_session_and_a_turn_ends_once() {
    let mut state = state();
    turn(&mut state, "t1");
    let gone = AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: String::new(), resumable: false };
    state.apply(event_on(LINK, Scope::Worker("a".into()), gone));
    assert!(state.status().turn.is_some());
    for _ in 0..2 {
        feed(&mut state, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Completed });
    }
    assert_eq!(state.status().finished_turns, 1);
}

#[test]
fn batches_are_contiguous_and_cover_local_changes() {
    let mut state = SessionState::new(SessionId(1), Resume { through: 40, ..Resume::default() });
    state.connecting(LINK);
    let first = state.take_batch().unwrap();
    let queued = state.queue_message(1, "u".into(), "go".into(), Vec::new(), false);
    let second = state.take_batch().unwrap();
    assert_eq!((first.from, first.through, second.from), (40, 41, 41));
    assert_eq!(second.through, queued);
    assert!(state.take_batch().is_none());
}

#[test]
fn a_correction_reaches_an_operation_far_above() {
    let mut state = state();
    turn(&mut state, "t1");
    feed(&mut state, AgentEvent::OperationStarted { key: "op".into(), operation: command(false) });
    feed(&mut state, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Completed });
    for n in 0..200 {
        feed(&mut state, AgentEvent::TextFinished { key: format!("m{n}").into(), text: "text".into() });
        state.take_batch();
    }
    feed(&mut state, AgentEvent::OperationFinished { key: "op".into(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } });
    let batch = state.take_batch().unwrap();
    assert!(matches!(&batch.changes[..], [Change::Block { patch: Patch::Put { block, .. }, .. }] if block.id == BlockId(0)));
}

#[test]
fn hidden_sessions_hold_little_memory() {
    let mut state = state();
    for n in 0..64 {
        feed(&mut state, AgentEvent::TextFinished { key: format!("m{n}").into(), text: "x".repeat(128 << 10).into() });
    }
    state.take_batch();
    assert!(state.transcript().live().map(crate::transcript::Block::weight).sum::<usize>() <= LIVE_BYTES);
}

#[test]
fn review_reconnected_operations_can_still_be_corrected_after_eviction() {
    let mut s = state();
    feed(&mut s, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: String::new(), resumable: true });
    s.take_batch();
    let conn = ConnectionId(12);
    s.connecting(conn);
    let send = |s: &mut SessionState, event| assert!(s.apply(event_on(conn, Scope::Foreground, event)));
    send(&mut s, AgentEvent::TurnStarted { turn: "new".into(), origin: TurnOrigin::Unknown });
    send(&mut s, AgentEvent::OperationStarted { key: "op".into(), operation: command(false) });
    send(&mut s, AgentEvent::TurnEnded { turn: "new".into(), outcome: TurnOutcome::Completed });
    for n in 0..32 {
        send(&mut s, AgentEvent::TextFinished { key: format!("text-{n}").into(), text: "x".into() });
        s.take_batch();
    }
    send(&mut s, AgentEvent::OperationFinished { key: "op".into(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } });
    assert!(s.take_batch().is_some());
}

#[test]
fn replacing_a_turn_retires_its_work_and_questions() {
    let mut s = state();
    turn(&mut s, "first");
    feed(&mut s, AgentEvent::OperationStarted { key: "op".into(), operation: command(false) });
    feed(&mut s, AgentEvent::ApprovalRequested(request(1)));
    turn(&mut s, "second");
    assert!(s.during(&Scope::Foreground, &"second".into()));
    assert!(!s.answered(request(1).id));
    assert!(matches!(&s.transcript().block(BlockId(0)).unwrap().body, Body::Work(g) if g.operations[0].result.status == OperationStatus::Unknown));
    assert_eq!(s.status().last_outcome, Some(TurnOutcome::Unknown));
}

#[test]
fn embedded_approval_identity_must_match_the_connection() {
    let mut s = state();
    turn(&mut s, "first");
    let mut old = request(1);
    old.id.connection = ConnectionId(5);
    feed(&mut s, AgentEvent::ApprovalRequested(old));
    assert!(s.status().approvals.is_empty());
    assert!(s.transcript().is_empty());
}

#[test]
fn unmatched_worker_ends_do_not_create_streams() {
    let mut s = state();
    s.apply(event_on(LINK, Scope::Worker("absent".into()), AgentEvent::TurnEnded { turn: "old".into(), outcome: TurnOutcome::Unknown }));
    assert!(s.streams.is_empty());
}

#[derive(Default)]
struct Invariants {
    lengths: HashMap<Scope, usize>,
    ended: HashMap<(NativeId, u32), WorkerStatus>,
    through: u64,
}

impl Invariants {
    fn check(&mut self, s: &mut SessionState) {
        let status = s.status();
        assert_eq!(s.main.turn.as_ref(), status.turn.as_ref().map(|t| &t.id));
        let mut live = HashSet::new();
        for p in &status.approvals {
            assert_eq!(Some(p.request.id.connection), status.connection);
            assert!(live.insert(p.request.id) && !s.closed_approvals.contains(&p.request.id));
            assert!(matches!(&s.transcript().block(p.block).unwrap().body, Body::Approval { request, worker, resolution: None } if request == &p.request && worker == &p.worker));
        }
        for w in s.workers().all() {
            let key = (w.id.clone(), w.run);
            if let Some(previous) = self.ended.get(&key) {
                assert_eq!(*previous, w.status);
            } else if matches!(w.status, WorkerStatus::Completed | WorkerStatus::Failed | WorkerStatus::Stopped) {
                self.ended.insert(key, w.status);
            }
            assert!(status.connection.is_some() || w.status != WorkerStatus::Running);
        }
        let children = s.streams.iter().map(|(id, stream)| (Scope::Worker(id.clone()), stream));
        for (scope, stream) in children.chain([(Scope::Foreground, &s.main)]) {
            assert!(status.connection.is_some() || stream.turn.is_none());
            let transcript = &stream.transcript;
            let previous = self.lengths.entry(scope).or_default();
            assert!(transcript.len() >= *previous);
            for index in *previous..transcript.len() {
                let id = BlockId(index as u32);
                assert_eq!(transcript.block(id).unwrap().id, id);
            }
            *previous = transcript.len();
            for block in transcript.live() {
                match &block.body {
                    Body::Approval { request, resolution: None, .. } => assert!(live.contains(&request.id)),
                    Body::Work(group) => {
                        for record in &group.operations {
                            if record.result.status == OperationStatus::Running {
                                assert!(status.connection.is_some() && (stream.turn.is_some() || record.operation.background));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(batch) = s.take_batch() {
            assert_eq!(batch.from, self.through);
            assert!(batch.through > batch.from);
            self.through = batch.through;
        }
    }
}

#[test]
fn seeded_turn_lifecycles() {
    let mut seed = 0x1675_9a41u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let rounds = std::env::var("SYNTRA_TEST_ROUNDS").map_or(24, |n| n.parse::<u32>().unwrap());
    for _ in 0..rounds {
        let mut s = state();
        let mut checker = Invariants::default();
        for n in 1..=16 {
            let scope = if next() & 1 == 0 { Scope::Foreground } else { Scope::Worker("agent".into()) };
            let mut emit = |event| {
                assert!(s.apply(event_on(LINK, scope.clone(), event)));
                checker.check(&mut s);
            };
            let turn: NativeId = format!("t{n}").into();
            let key: NativeId = format!("op{n}").into();
            let start = AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown };
            emit(start.clone());
            let mut w = worker("task", WorkerStatus::Running);
            w.run = n;
            emit(AgentEvent::WorkerUpserted(w.clone()));
            let finish = AgentEvent::OperationFinished { key: key.clone(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } };
            let order = next() % 3;
            if order == 0 {
                emit(finish.clone());
            }
            emit(AgentEvent::OperationStarted { key, operation: command(false) });
            emit(AgentEvent::ApprovalRequested(request(n)));
            if next() & 1 == 1 {
                emit(start);
                emit(AgentEvent::ApprovalResolved { id: request(n).id, resolution: ApprovalResolution::Denied });
            }
            if order == 1 {
                emit(finish);
            }
            let mut done = w.clone();
            done.status = if next() & 1 == 1 { WorkerStatus::Stopped } else { WorkerStatus::Completed };
            emit(AgentEvent::WorkerUpserted(done));
            emit(AgentEvent::WorkerUpserted(w));
            let end = AgentEvent::TurnEnded { turn, outcome: TurnOutcome::Completed };
            emit(end.clone());
            emit(end);
            assert!(!s.answered(request(n).id));
        }
        assert_eq!(checker.ended.len(), 16);
        turn(&mut s, "last");
        feed(&mut s, AgentEvent::ApprovalRequested(request(99)));
        feed(&mut s, AgentEvent::OperationStarted { key: "background".into(), operation: command(true) });
        feed(&mut s, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: String::new(), resumable: true });
        checker.check(&mut s);
    }
}

#[test]
fn activity_replay_deduplicates_snapshots_and_commands_across_connections() {
    let mut state = state();
    let command_event = AgentEvent::OperationStarted { key: "command-1".into(), operation: command(false) };
    let result = AgentEvent::OperationFinished { key: "command-1".into(), result: OperationResult { status: OperationStatus::Succeeded, exit_code: Some(0), ..OperationResult::running() } };
    turn(&mut state, "first");
    for event in [command_event.clone(), result.clone(), result.clone()] {
        feed(&mut state, event);
    }
    feed(&mut state, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    feed(&mut state, AgentEvent::Disconnected { reason: DisconnectReason::Requested, detail: String::new(), resumable: true });
    let next = ConnectionId(8);
    state.connecting(next);
    let agent = Worker { kind: WorkerKind::Agent, ..worker("worker", WorkerStatus::Running) };
    let snapshot = AgentEvent::WorkersRunning { kind: Some(WorkerKind::Agent), workers: vec![agent.clone()] };
    let named = Worker { title: "Reviewer".into(), ..agent.clone() };
    let complete = AgentEvent::WorkerUpserted(Worker { status: WorkerStatus::Completed, ..named.clone() });
    let retry = AgentEvent::OperationStarted { key: "command-2".into(), operation: command(false) };
    let events = [command_event, result, retry, AgentEvent::WorkerUpserted(agent), snapshot.clone(), snapshot, AgentEvent::WorkerUpserted(named), complete.clone(), complete];
    for event in events {
        assert!(state.apply(event_on(next, Scope::Foreground, event)));
    }
    let blocks = state.transcript().live().collect::<Vec<_>>();
    assert_eq!(blocks.len(), 3);
    for (index, expected) in [(0, "command-1"), (1, "command-2")] {
        let Body::Work(group) = &blocks[index].body else { panic!() };
        assert_eq!(group.operations.len(), 1);
        assert_eq!(group.operations[0].key.as_str(), expected);
    }
    let Body::Work(group) = &blocks[2].body else { panic!() };
    assert_eq!(group.agents.iter().map(|a| a.status).collect::<Vec<_>>(), [WorkerStatus::Running, WorkerStatus::Completed]);
    assert!(group.agents.iter().all(|a| a.id.as_str() == "worker" && a.at_ms == 5 && a.name == "Reviewer"));
}
