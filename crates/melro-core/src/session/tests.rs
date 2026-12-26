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
    SessionEvent { session: SessionId(1), connection, sequence: 0, at_ms: 5, scope, event }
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
    ApprovalRequest { id: ApprovalId { connection: LINK, serial }, operation: None, blocking: true, subject: ApprovalSubject::Command { command: "ls".into(), cwd: None }, reason: None, options: Vec::new() }
}

fn worker(id: &str, status: WorkerStatus) -> Worker {
    Worker { id: id.into(), kind: WorkerKind::Task, parent: None, operation: None, title: id.into(), role: None, status, started_ms: Some(1), ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: false }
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
    let changes = state.take_changes();
    assert!(changes.iter().any(|change| matches!(change, Change::Block { stream, .. } if *stream == child)));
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
    state.message_sent(&"u".into());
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
        for change in state.take_changes() {
            if let Change::Block { patch, .. } = change {
                mirror.apply(patch);
            }
        }
    }
    assert_eq!(mirror.len(), 10_000);
    assert!(state.transcript().live().count() <= LIVE_BLOCKS);
}
