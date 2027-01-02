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
    Operation { invocation: None, kind: OperationKind::Command, title: "run".into(), input: None, cwd: None, paths: Vec::new(), background }
}

#[test]
fn metrics_count_overlapping_requests_once_and_keep_parent_usage_on_replay() {
    let mut s = state();
    let settings = ProviderSettings { fast: true, model: Some("selected".into()), effort: Some("high".into()), ..Default::default() };
    feed(&mut s, AgentEvent::SettingsApplied(settings));
    turn(&mut s, "turn");
    feed(&mut s, AgentEvent::EffectiveModel("actual".into()));
    let mut event = |at_ms, e| s.apply(SessionEvent { at_ms, ..event_on(LINK, Scope::Foreground, e) });
    for (serial, at_ms) in [(0, 100), (1, 150), (1, 170)] {
        event(at_ms, AgentEvent::ApprovalRequested(request(serial)));
    }
    for (serial, at_ms) in [(0, 250), (1, 330)] {
        event(at_ms, AgentEvent::ApprovalResolved { id: request(serial).id, resolution: ApprovalResolution::Allowed });
    }
    event(360, AgentEvent::TextFinished { key: "a".into(), text: "done".into() });
    let usage = TurnUsage { input: Some(50), output: Some(15), cached_input: Some(20), reasoning: Some(10), total: Some(65), ..Default::default() };
    for _ in 0..2 {
        event(370, AgentEvent::TurnUsage { turn: "turn".into(), usage });
    }
    event(380, AgentEvent::UserTurnConfirmed { turn: "turn".into(), message: "client".into() });
    s.apply(event_on(LINK, Scope::Worker("child".into()), AgentEvent::TurnUsage { turn: "turn".into(), usage: TurnUsage::default() }));
    for _ in 0..2 {
        s.apply(SessionEvent { at_ms: 405, ..event_on(LINK, Scope::Foreground, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed }) });
    }
    turn(&mut s, "turn");
    assert!(s.status.turn.is_none());
    assert_eq!(s.finished.len(), 1);
    assert_eq!(s.finished[0].user_prompt, Some(true));
    let snapshot = s.finished[0].summary.as_ref().unwrap();
    assert_eq!((snapshot.model.as_deref(), snapshot.fast, snapshot.effort.as_deref()), (Some("actual"), Some(true), Some("high")));
    assert_eq!((snapshot.wait_ms, snapshot.usage), (Some(230), Some(usage)));
    assert_eq!(snapshot.first_text_ms, Some(355));
    assert_eq!((usage.token_count(), usage.hit_rate()), (Some(65), Some(40.)));
    let attached = s
        .transcript()
        .live()
        .find_map(|b| match &b.body {
            Body::Assistant { summary, .. } => summary.as_ref(),
            _ => None,
        })
        .unwrap();
    assert!(Arc::ptr_eq(snapshot, attached));
}

#[test]
fn usage_found_after_a_turn_is_attached_once_even_when_the_next_turn_is_running() {
    let mut s = state();
    turn(&mut s, "first");
    feed(&mut s, AgentEvent::TextFinished { key: "a".into(), text: "done".into() });
    feed(&mut s, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    turn(&mut s, "second");
    s.take_batch();
    let usage = TurnUsage { input: Some(50), output: Some(15), total: Some(65), ..Default::default() };
    assert!(!s.late_usage(&"second".into(), usage));
    assert!(!s.late_usage(&"unknown".into(), usage));
    assert!(!s.has_changes());
    assert!(s.late_usage(&"first".into(), usage));
    assert!(!s.late_usage(&"first".into(), usage));
    let batch = s.take_batch().unwrap();
    assert_eq!(batch.changes.iter().filter(|change| matches!(change, Change::TurnUsage { end: 1, usage: found } if *found == usage)).count(), 1);
    assert!(batch.changes.iter().any(|change| matches!(change, Change::Block { patch: Patch::Put { block, .. }, .. } if matches!(&block.body, Body::Assistant { summary: Some(summary), .. } if summary.usage == Some(usage)))));
    assert!(s.usage.is_none());
}

#[test]
fn failed_command_preserves_the_completed_turn_and_its_diagnostics() {
    let mut s = state();
    turn(&mut s, "turn");
    feed(&mut s, AgentEvent::OperationStarted { key: "probe".into(), operation: command(false) });
    let result = OperationResult { status: OperationStatus::Failed, exit_code: Some(1), duration_ms: Some(0), error: Some("no match".into()), ..OperationResult::running() };
    feed(&mut s, AgentEvent::OperationFinished { key: "probe".into(), result: result.clone() });
    feed(&mut s, AgentEvent::TextFinished { key: "answer".into(), text: "Done".into() });
    feed(&mut s, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
    assert_eq!(s.status().last_outcome, Some(TurnOutcome::Completed));
    let record = &s.finished[0];
    assert!(record.completed && !record.failed && !record.interrupted);
    let summary = record.summary.as_ref().unwrap();
    assert_eq!((summary.commands, summary.succeeded, summary.failed), (1, 0, 1));
    assert!(matches!(&s.transcript().block(BlockId(0)).unwrap().body, Body::Work(group) if group.operations[0].result == result));
}

#[test]
fn metrics_do_not_attribute_multi_model_turn_to_the_last_model() {
    let mut s = state();
    turn(&mut s, "turn");
    feed(&mut s, AgentEvent::EffectiveModel("one".into()));
    feed(&mut s, AgentEvent::EffectiveModel("two".into()));
    feed(&mut s, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Failed { message: "failed".into() } });
    let record = &s.finished[0];
    assert!(record.failed && !record.completed && !record.interrupted);
    assert_eq!(record.summary.as_ref().unwrap().model, None);
    let partial = TurnUsage { input: Some(40), output: Some(20), cached_input: Some(30), partial: true, ..Default::default() };
    assert_eq!((partial.token_count(), partial.hit_rate()), (None, None));
}

#[test]
fn only_the_last_reply_gets_the_completed_turn_duration() {
    let mut state = state();
    turn(&mut state, "first");
    for key in ["interim", "final"] {
        feed(&mut state, AgentEvent::TextFinished { key: key.into(), text: key.into() });
    }
    state.take_batch();
    let mut end = event_on(LINK, Scope::Foreground, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    end.at_ms = 61_250;
    state.apply(end);
    turn(&mut state, "empty");
    feed(&mut state, AgentEvent::TurnEnded { turn: "empty".into(), outcome: TurnOutcome::Completed });
    turn(&mut state, "cancel");
    feed(&mut state, AgentEvent::TextFinished { key: "last".into(), text: "partial".into() });
    feed(&mut state, AgentEvent::TurnEnded { turn: "cancel".into(), outcome: TurnOutcome::Interrupted });
    let times = state
        .transcript()
        .live()
        .filter_map(|b| match b.body {
            Body::Assistant { duration_ms, .. } => Some(duration_ms),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(times, [None, Some(61_245), None]);
}

fn request(serial: u32) -> ApprovalRequest {
    ApprovalRequest { id: ApprovalId { connection: LINK, serial }, operation: None, blocking: true, subject: ApprovalSubject::Command { command: "ls".into(), cwd: None, kind: CommandRequest::Run, extra: Vec::new() }, reason: None, options: Vec::new() }
}

fn worker(id: &str, status: WorkerStatus) -> Worker {
    Worker { id: id.into(), run: 1, kind: WorkerKind::Task, parent: None, operation: None, title: id.into(), role: None, status, started_ms: Some(1), ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: false }
}

#[test]
fn cyber_notice_survives_eviction_and_only_changes_in_its_own_stream() {
    use crate::failure::{CYBER_WARNING, CYBER_BLOCKED};
    let mut s = state();
    s.queue_message(0, "prompt".into(), "hello".into(), vec![], false);
    feed(&mut s, AgentEvent::TurnStarted { turn: "parent".into(), origin: TurnOrigin::User { message: "prompt".into() } });
    let warning = AgentEvent::Notice { severity: Severity::Warning, text: CYBER_WARNING.into(), detail: Some("Contact support".into()) };
    feed(&mut s, warning.clone());
    let child = Scope::Worker("child".into());
    assert!(s.apply(event_on(LINK, child.clone(), AgentEvent::TurnStarted { turn: "child-turn".into(), origin: TurnOrigin::Unknown })));
    assert!(s.apply(event_on(LINK, child, warning)));
    s.take_batch();
    for i in 0..40 {
        feed(&mut s, AgentEvent::Notice { severity: Severity::Info, text: i.to_string(), detail: None });
    }
    s.take_batch();
    s.take_batch();
    let before = s.transcript().len();
    feed(&mut s, AgentEvent::TurnEnded { turn: "parent".into(), outcome: TurnOutcome::Failed { message: format!("{CYBER_BLOCKED}\nHTTP 403") } });
    assert_eq!(s.transcript().len(), before);
    assert!(matches!(&s.transcript().block(BlockId(1)).unwrap().body, Body::Cybersecurity {severity:Severity::Error,prompt:Some(BlockId(0)),detail:Some(d),..} if d.contains("Contact support") && d.contains("HTTP 403")));
    assert!(matches!(s.stream(&"child".into()).unwrap().live().next().unwrap().body, Body::Cybersecurity { severity: Severity::Warning, prompt: None, .. }));
}

#[test]
fn terminal_failures_are_scoped_by_connection_turn_and_stream() {
    let quota = "Usage limit reached";
    let generic = "Codex could not finish the turn";
    let mut s = state();
    for (name, first, last) in [("a", generic, quota), ("b", quota, generic), ("c", quota, quota)] {
        turn(&mut s, name);
        assert!(s.status().failure.is_none());
        feed(&mut s, AgentEvent::Notice { severity: Severity::Error, text: first.into(), detail: None });
        s.take_batch();
        let failed = AgentEvent::TurnEnded { turn: name.into(), outcome: TurnOutcome::Failed { message: last.into() } };
        feed(&mut s, failed.clone());
        feed(&mut s, failed);
        assert_eq!(s.status().failure, Some(FailureKind::Quota));
        assert_eq!(s.status().last_outcome, Some(TurnOutcome::Failed { message: quota.into() }));
        assert_eq!(s.transcript().len(), s.status().finished_turns as usize);
    }
    turn(&mut s, "d");
    turn(&mut s, "a");
    assert!(s.during(&Scope::Foreground, &"d".into()));
    feed(&mut s, AgentEvent::Notice { severity: Severity::Error, text: "Network error".into(), detail: None });
    feed(&mut s, AgentEvent::TurnEnded { turn: "d".into(), outcome: TurnOutcome::Failed { message: quota.into() } });
    assert_eq!(s.transcript().len(), 5);
    feed(&mut s, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: "unreachable".into(), resumable: true });
    assert_eq!(s.status().failure, Some(FailureKind::Quota));
    s.connecting(ConnectionId(9));
    assert!(!s.apply(event_on(LINK, Scope::Foreground, AgentEvent::TurnStarted { turn: "late".into(), origin: TurnOrigin::Unknown })));
    assert_eq!(s.status().failure, Some(FailureKind::Quota));
    assert!(s.apply(event_on(ConnectionId(9), Scope::Foreground, AgentEvent::TurnStarted { turn: "a".into(), origin: TurnOrigin::Unknown })));
    assert!(s.status().failure.is_none());
}

#[test]
fn child_turn_terminal_reconciles_matching_run_and_leaves_independent_work_alive() {
    let mut s = state();
    turn(&mut s, "parent");
    let agent = Worker { kind: WorkerKind::Agent, ..worker("child", WorkerStatus::Running) };
    feed(&mut s, AgentEvent::WorkerUpserted(agent.clone()));
    feed(&mut s, AgentEvent::WorkerUpserted(worker("background", WorkerStatus::Running)));
    feed(&mut s, AgentEvent::OperationStarted { key: "foreground-command".into(), operation: command(false) });
    feed(&mut s, AgentEvent::WorkerUpserted(Worker { operation: Some("foreground-command".into()), can_stop: false, ..worker("provisional", WorkerStatus::Running) }));
    let scope = Scope::Worker("child".into());
    s.apply(event_on(LINK, scope.clone(), AgentEvent::TurnStarted { turn: "child-1".into(), origin: TurnOrigin::Unknown }));
    feed(&mut s, AgentEvent::TurnEnded { turn: "parent".into(), outcome: TurnOutcome::Failed { message: "Usage limit reached".into() } });
    assert_eq!(s.workers().active().agents, 1);
    assert_eq!(s.status().activity_with(s.workers()), Activity::Running);
    assert_eq!(s.workers().get(&"provisional".into()).unwrap().status, WorkerStatus::Lost);
    assert_eq!(s.workers().active().tasks, 1);
    s.apply(event_on(LINK, scope, AgentEvent::TurnEnded { turn: "child-1".into(), outcome: TurnOutcome::Failed { message: "Network error".into() } }));
    feed(&mut s, AgentEvent::WorkerUpserted(agent));
    assert_eq!(s.workers().active().agents, 0);
    assert_eq!(s.workers().active().tasks, 1);
    assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
    assert_eq!(s.status().failure, Some(FailureKind::Quota));
    feed(&mut s, AgentEvent::Disconnected { reason: DisconnectReason::TargetLost, detail: "lost".into(), resumable: true });
    assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
}

#[test]
fn background_server_and_late_task_events_do_not_change_foreground_turns() {
    let mut s = state();
    turn(&mut s, "one");
    let server = Worker { operation: Some("serve".into()), ..worker("server", WorkerStatus::Running) };
    feed(&mut s, AgentEvent::OperationStarted { key: "serve".into(), operation: command(true) });
    feed(&mut s, AgentEvent::WorkerUpserted(server.clone()));
    feed(&mut s, AgentEvent::OperationStarted { key: "check".into(), operation: command(false) });
    assert_eq!(s.status().activity_with(s.workers()), Activity::Running);
    feed(&mut s, AgentEvent::OperationFinished { key: "check".into(), result: OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() } });
    assert_eq!(s.status().activity_with(s.workers()), Activity::Running);
    feed(&mut s, AgentEvent::TextFinished { key: "reply".into(), text: "Ready".into() });
    feed(&mut s, AgentEvent::TurnEnded { turn: "one".into(), outcome: TurnOutcome::Completed });
    let completed = s.status().clone();
    assert_eq!(completed.activity_with(s.workers()), Activity::Quiet);
    assert_eq!(s.workers().active().tasks, 1);
    let delayed = worker("delayed", WorkerStatus::Running);
    feed(&mut s, AgentEvent::WorkersRunning { kind: Some(WorkerKind::Task), workers: vec![server.clone(), delayed.clone()] });
    feed(&mut s, AgentEvent::OperationOutput { key: "serve".into(), chunk: "listening".into() });
    assert_eq!(s.workers().active().tasks, 2);
    assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
    feed(&mut s, AgentEvent::WorkerUpserted(Worker { status: WorkerStatus::Failed, ..delayed.clone() }));
    feed(&mut s, AgentEvent::WorkerUpserted(delayed));
    feed(&mut s, AgentEvent::TurnEnded { turn: "one".into(), outcome: TurnOutcome::Failed { message: "late".into() } });
    assert_eq!(s.workers().active().tasks, 1);
    assert_eq!(s.status(), &completed);
    assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
    turn(&mut s, "two");
    feed(&mut s, AgentEvent::OperationFinished { key: "serve".into(), result: OperationResult { status: OperationStatus::Failed, exit_code: Some(1), ..OperationResult::running() } });
    feed(&mut s, AgentEvent::WorkerUpserted(Worker { status: WorkerStatus::Failed, ..server }));
    assert_eq!(s.status().activity_with(s.workers()), Activity::Running);
    assert_eq!(s.status().turn_id(), Some(&"two".into()));
    assert!(s.status().failure.is_none());
}

#[test]
fn cancelled_and_failed_turns_keep_independent_tasks_without_counting_them_as_agents() {
    for outcome in [TurnOutcome::Interrupted, TurnOutcome::Failed { message: "Network error".into() }] {
        let mut s = state();
        turn(&mut s, "parent");
        feed(&mut s, AgentEvent::WorkerUpserted(worker("server", WorkerStatus::Running)));
        feed(&mut s, AgentEvent::TurnEnded { turn: "parent".into(), outcome: outcome.clone() });
        assert_eq!(s.status().activity_with(s.workers()), Activity::Quiet);
        assert_eq!(s.status().failure.is_some(), outcome != TurnOutcome::Interrupted);
        assert_eq!(s.status().last_outcome.as_ref(), Some(&outcome));
        assert_eq!(s.workers().active().tasks, 1);
    }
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
            assert!(matches!(&s.transcript().block(p.block).unwrap().body, Body::Approval { answers: None, request, worker, resolution: None } if request == &p.request && worker == &p.worker));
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
    assert_eq!(blocks.len(), 2);
    for (index, expected) in [(0, "command-1"), (1, "command-2")] {
        let Body::Work(group) = &blocks[index].body else { panic!() };
        assert_eq!(group.operations.len(), 1);
        assert_eq!(group.operations[0].key.as_str(), expected);
    }
    let Body::Work(group) = &blocks[1].body else { panic!() };
    use crate::transcript::WorkItem;
    assert_eq!(group.order, [WorkItem::Operation, WorkItem::Agent, WorkItem::Agent]);
    assert_eq!(group.agents.iter().map(|a| a.status).collect::<Vec<_>>(), [WorkerStatus::Running, WorkerStatus::Completed]);
    assert!(group.agents.iter().all(|a| a.id.as_str() == "worker" && a.at_ms == 5 && a.name == "Reviewer"));
}

#[test]
fn context_is_invalidated_by_foreground_model_changes_compaction_and_reconnection() {
    let mut state = state();
    let settings = |model: &str| ProviderSettings { model: Some(model.into()), ..Default::default() };
    let usage = ContextUsage { used_tokens: 82, window_tokens: Some(100) };
    feed(&mut state, AgentEvent::SettingsApplied(settings("a")));
    feed(&mut state, AgentEvent::EffectiveModel("a".into()));
    feed(&mut state, AgentEvent::Context(usage));
    feed(&mut state, AgentEvent::SettingsApplied(ProviderSettings { effort: Some("high".into()), ..settings("a") }));
    feed(&mut state, AgentEvent::EffectiveModel("a".into()));
    let compact = AgentEvent::HistoryBoundary { compacted: true, automatic: true };
    for event in [compact.clone(), AgentEvent::EffectiveModel("b".into()), AgentEvent::Context(ContextUsage { used_tokens: 1, window_tokens: None })] {
        assert!(state.apply(event_on(LINK, Scope::Worker("child".into()), event)));
    }
    assert_eq!(state.status().context, Some(usage));
    state.take_batch();
    feed(&mut state, compact);
    assert!(state.status().context.is_none());
    assert!(state.take_batch().unwrap().changes.iter().any(|change| matches!(change, Change::Status(s) if s.context.is_none())));
    feed(&mut state, AgentEvent::Context(usage));
    feed(&mut state, AgentEvent::SettingsApplied(settings("b")));
    assert!(state.status().context.is_none() && state.status().effective_model.is_none());
    feed(&mut state, AgentEvent::Context(usage));
    feed(&mut state, AgentEvent::EffectiveModel("c".into()));
    assert!(state.status().context.is_none());
    feed(&mut state, AgentEvent::Context(usage));
    state.connecting(ConnectionId(9));
    assert!(state.status().context.is_none());
}

fn edit_start(id: &str, kind: OperationKind, background: bool) -> AgentEvent {
    AgentEvent::OperationStarted { key: id.into(), operation: Operation { invocation: None, kind, paths: vec!["requested".into()], ..command(background) } }
}

fn edit_end(id: &str, status: OperationStatus, paths: &[&str]) -> AgentEvent {
    let changes = paths.iter().map(|path| FileChange { path: (*path).into(), moved_to: None, kind: ChangeKind::Modify, added: 0, removed: 0, diff: None }).collect();
    AgentEvent::OperationFinished { key: id.into(), result: OperationResult { status, changes, ..OperationResult::running() } }
}

#[test]
fn turn_files_require_matching_successful_writes_and_ignore_background_operations() {
    let mut s = state();
    turn(&mut s, "first");
    feed(&mut s, edit_start("late", OperationKind::Edit, false));
    feed(&mut s, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    turn(&mut s, "second");
    for id in ["late", "missing"] {
        feed(&mut s, edit_end(id, OperationStatus::Succeeded, &["wrong"]));
    }
    for (id, kind, status, background) in [
        ("read", OperationKind::Read, OperationStatus::Succeeded, false),
        ("shell", OperationKind::Command, OperationStatus::Succeeded, false),
        ("bg", OperationKind::Edit, OperationStatus::Succeeded, true),
        ("failed", OperationKind::Edit, OperationStatus::Failed, false),
        ("rejected", OperationKind::Delete, OperationStatus::Denied, false),
        ("unknown", OperationKind::Create, OperationStatus::Unknown, false),
    ] {
        feed(&mut s, edit_start(id, kind, background));
        feed(&mut s, edit_end(id, status, &["wrong"]));
    }
    for event in [AgentEvent::TurnStarted { turn: "second".into(), origin: TurnOrigin::Unknown }, edit_start("edit", OperationKind::Edit, false), edit_end("edit", OperationStatus::Succeeded, &["child"])] {
        assert!(s.apply(event_on(LINK, Scope::Worker("child".into()), event)));
    }
    feed(&mut s, edit_start("edit", OperationKind::Edit, false));
    assert!(s.status().turn_files.is_none());
    feed(&mut s, edit_end("edit", OperationStatus::Succeeded, &["shared", "shared", "one"]));
    feed(&mut s, edit_end("edit", OperationStatus::Succeeded, &["duplicate"]));
    let before = s.status().turn_files.clone().unwrap();
    assert_eq!(before.files.len(), 2);
    let first = before.files["shared"];
    feed(&mut s, AgentEvent::TextFinished { key: "message".into(), text: "summary".into() });
    feed(&mut s, edit_start("again", OperationKind::Create, false));
    feed(&mut s, edit_end("again", OperationStatus::Succeeded, &["shared", "two"]));
    feed(&mut s, AgentEvent::TurnEnded { turn: "second".into(), outcome: TurnOutcome::Completed });
    let files = s.status().turn_files.as_ref().unwrap();
    assert_eq!(files.files.keys().map(AsRef::as_ref).collect::<Vec<&str>>(), ["one", "shared", "two"]);
    assert!(!files.partial && files.files["shared"] > first);
    assert_eq!(before.files["shared"], first);
    assert!(matches!(s.transcript().block(files.files["two"]).unwrap().body, Body::Work(_)));
    turn(&mut s, "third");
    assert!(s.status().turn_files.is_none());
}

#[test]
fn a_finished_edit_closes_at_once_and_accepts_its_changes_later_only_once() {
    let change = |path: &str| FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added: 2, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) };
    let edit = |s: &SessionState| {
        let Body::Work(group) = &s.transcript().block(BlockId(0)).unwrap().body else { unreachable!() };
        group.operations[0].result.clone()
    };
    let mut s = state();
    turn(&mut s, "turn");
    feed(&mut s, edit_start("edit", OperationKind::Edit, false));
    feed(&mut s, AgentEvent::EditChanges { key: "edit".into(), changes: vec![change("early")] });
    assert!(edit(&s).changes.is_empty() && s.status().turn_files.is_none());
    feed(&mut s, AgentEvent::EditFinished { key: "edit".into(), result: OperationResult { status: OperationStatus::Succeeded, duration_ms: Some(4), ..OperationResult::running() } });
    assert_eq!(edit(&s).status, OperationStatus::Succeeded);
    assert!(s.status().turn_files.is_none());
    feed(&mut s, AgentEvent::EditChanges { key: "edit".into(), changes: vec![change("file")] });
    feed(&mut s, AgentEvent::EditChanges { key: "edit".into(), changes: vec![change("again")] });
    assert_eq!((edit(&s).changes, edit(&s).duration_ms), (vec![change("file")], Some(4)));
    let files = s.status().turn_files.as_ref().unwrap();
    assert!(!files.partial && files.files.keys().map(AsRef::as_ref).eq(["file"]));
}

#[test]
fn turn_files_are_bounded_and_do_not_hold_diffs_or_accept_empty_paths() {
    let mut s = state();
    turn(&mut s, "turn");
    feed(&mut s, edit_start("bad", OperationKind::Edit, false));
    feed(&mut s, edit_end("bad", OperationStatus::Succeeded, &["", " ", "a\nb", &"x".repeat(4097)]));
    assert!(s.status().turn_files.as_ref().unwrap().files.is_empty());
    let paths = (0..256).map(|id| format!("file-{id}")).collect::<Vec<_>>();
    feed(&mut s, edit_start("add", OperationKind::Create, false));
    feed(&mut s, edit_end("add", OperationStatus::Succeeded, &paths.iter().map(String::as_str).collect::<Vec<_>>()));
    let files = s.status().turn_files.as_ref().unwrap();
    assert!(files.partial && files.files.len() == 128);
    s.connecting(ConnectionId(9));
    assert!(s.status().turn_files.is_none());
}

#[test]
fn file_review_is_bounded_to_the_original_turn_and_a_complete_chain_of_changes() {
    let mut s = state();
    turn(&mut s, "first");
    let base = Arc::new(GitStats { baseline: Some("a".repeat(40)), worktree: "/root".into(), ..GitStats::default() });
    s.capture_git(base.clone());
    for (id, path, patch) in [("initial", "src/a", Some("first")), ("unknown", "src/b", None), ("attempt", "src/b", Some("later")), ("second", "src/a", Some("second")), ("other", "src/c", Some("independent"))] {
        feed(&mut s, edit_start(id, OperationKind::Edit, false));
        let changes = vec![FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: patch.map(Arc::from) }];
        feed(&mut s, AgentEvent::OperationFinished { key: id.into(), result: OperationResult { status: OperationStatus::Succeeded, changes, ..OperationResult::running() } });
    }
    let id = NativeId::from("first");
    assert!(s.agent_edit(LINK, &id, "src/a").is_none());
    feed(&mut s, AgentEvent::TurnEnded { turn: id.clone(), outcome: TurnOutcome::Completed });
    assert!(s.agent_edit(ConnectionId(90), &id, "src/a").is_none());
    assert!(s.agent_edit(LINK, &"next".into(), "src/a").is_none());
    assert!(s.agent_edit(LINK, &id, "src/b").is_none());
    let review = s.agent_edit(LINK, &id, "src/a").unwrap();
    assert_eq!(review.patches, [Arc::from("first"), Arc::from("second")]);
    assert_eq!(review.head, base.baseline.as_deref().unwrap());
    let _ = s.take_batch();
    s.reviewed(LINK, &id, "src/a", EditDecision::Accept);
    assert!(s.take_batch().is_some());
    assert!(s.agent_edit(LINK, &id, "src/a").is_none());
    assert!(s.agent_edit(LINK, &id, "src/c").is_some());
    s.reviewed(LINK, &id, "src/a", EditDecision::Reject);
    assert_eq!(s.status().turn_files.as_ref().unwrap().review["src/a"], Some(EditDecision::Accept));
    turn(&mut s, "next");
    assert!(s.agent_edit(LINK, &id, "src/c").is_none());
}

#[test]
fn file_review_requires_completed_local_modifications_but_not_line_counts() {
    use crate::git::{GitFile, GitFileKind};
    use ChangeKind::{Add, Delete, Modify};
    use TurnOutcome::{Completed, Failed, Interrupted};
    for (outcome, kind, moved, dir, allowed) in [
        (Interrupted, Modify, false, "/root", false),
        (Failed { message: "failed".into() }, Modify, false, "/root", false),
        (Completed, Add, false, "/root", false),
        (Completed, Delete, false, "/root", false),
        (Completed, Modify, true, "/root", false),
        (Completed, Modify, false, "/other", false),
        (Completed, Modify, false, "/root", true),
    ] {
        let mut s = state();
        turn(&mut s, "test");
        let files = vec![GitFile { path: "other".into(), status: "??".into(), kind: GitFileKind::Unreadable, ..Default::default() }];
        s.capture_git(Arc::new(GitStats { baseline: Some("a".repeat(40)), worktree: "/root".into(), files, changed: 1, untracked: 1, coverage: GitCoverage::IncompleteCounts, ..Default::default() }));
        let operation = Operation { kind: OperationKind::Edit, cwd: Some(dir.into()), ..command(false) };
        feed(&mut s, AgentEvent::OperationStarted { key: "edit".into(), operation });
        let changes = vec![FileChange { path: "f".into(), moved_to: moved.then(|| "moved".to_owned()), kind, added: 1, removed: 1, diff: Some("patch".into()) }];
        feed(&mut s, AgentEvent::OperationFinished { key: "edit".into(), result: OperationResult { status: OperationStatus::Succeeded, changes, ..OperationResult::running() } });
        feed(&mut s, AgentEvent::TurnEnded { turn: "test".into(), outcome });
        assert_eq!(s.agent_edit(LINK, &"test".into(), "f").is_some(), allowed);
        assert!(s.agent_edit(LINK, &"test".into(), "moved").is_none());
    }
}

#[test]
fn file_review_requires_a_full_prior_snapshot_and_a_small_patch() {
    for scenario in 0..5 {
        let mut s = state();
        turn(&mut s, "test");
        let mut base = GitStats { baseline: Some("a".repeat(40)), worktree: "/root".into(), ..GitStats::default() };
        match scenario {
            0 => base.baseline = Some("a".repeat(10)),
            1 => base.coverage = GitCoverage::IncompleteList,
            2 => base.changed = 1,
            _ => {}
        }
        if scenario != 3 {
            s.capture_git(Arc::new(base));
        }
        feed(&mut s, edit_start("initial", OperationKind::Edit, false));
        let bytes = if scenario == 4 { MAX_PATCH_BYTES + 1 } else { 42 };
        let changes = vec![FileChange { path: "f".into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("x".repeat(bytes).into()) }];
        feed(&mut s, AgentEvent::OperationFinished { key: "initial".into(), result: OperationResult { status: OperationStatus::Succeeded, changes, ..OperationResult::running() } });
        feed(&mut s, AgentEvent::TurnEnded { turn: "test".into(), outcome: TurnOutcome::Completed });
        assert!(s.status().turn_files.as_ref().unwrap().review.is_empty());
        assert!(s.agent_edit(LINK, &"test".into(), "f").is_none());
    }
}

#[test]
fn finished_worker_history_leaves_memory_only_after_it_is_saved() {
    let mut s = state();
    let agent = |id: &str, run, status| AgentEvent::WorkerUpserted(Worker { kind: WorkerKind::Agent, run, ..worker(id, status) });
    let scoped = |s: &mut SessionState, id: &str, event| assert!(s.apply(event_on(LINK, Scope::Worker(id.into()), event)));
    let names: Vec<String> = (0..1100).map(|index| format!("agent-{index}")).collect();
    for id in &names {
        feed(&mut s, agent(id, 1, WorkerStatus::Running));
        scoped(&mut s, id, AgentEvent::TurnStarted { turn: "t".into(), origin: TurnOrigin::Unknown });
        scoped(&mut s, id, AgentEvent::TextFinished { key: "text".into(), text: "result".repeat(100).into() });
        scoped(&mut s, id, AgentEvent::Plan { key: "plan".into(), steps: vec![] });
        if id != "agent-7" {
            scoped(&mut s, id, AgentEvent::TurnEnded { turn: "t".into(), outcome: TurnOutcome::Completed });
            feed(&mut s, agent(id, 1, WorkerStatus::Completed));
        }
    }
    let held = |s: &SessionState| names.iter().filter(|id| s.stream(&id.as_str().into()).unwrap().live().next().is_some()).count();
    s.release_saved(u64::MAX);
    assert_eq!(held(&s), 1100);
    let saved = s.take_batch().unwrap().through;
    s.release_saved(saved - 1);
    assert_eq!(held(&s), 1100);
    let next = s.stream(&"agent-3".into()).unwrap().len();
    scoped(&mut s, "agent-3", AgentEvent::Notice { severity: Severity::Info, text: "later".into(), detail: None });
    s.release_saved(saved);
    assert_eq!(held(&s), 2);
    assert_eq!(s.stream(&"agent-3".into()).unwrap().len(), next + 1);
    scoped(&mut s, "agent-5", AgentEvent::TextFinished { key: "text".into(), text: "result".into() });
    assert!(!s.stream(&"agent-5".into()).unwrap().is_dirty());
    feed(&mut s, agent("agent-5", 2, WorkerStatus::Running));
    scoped(&mut s, "agent-5", AgentEvent::TurnStarted { turn: "u".into(), origin: TurnOrigin::Unknown });
    scoped(&mut s, "agent-5", AgentEvent::TextFinished { key: "again".into(), text: "second".into() });
    let ids: Vec<_> = s.stream(&"agent-5".into()).unwrap().live().map(|block| block.id).collect();
    assert_eq!(ids, [BlockId(next as u32)]);
}

#[test]
fn every_failed_reply_is_visible_in_the_status() {
    let mut s = state();
    feed(&mut s, AgentEvent::ApprovalRequested(request(1)));
    let id = request(1).id;
    for attempt in 1..=2 {
        s.take_batch();
        feed(&mut s, AgentEvent::ApprovalReplyFailed { id, retryable: true });
        assert_eq!((s.status().approvals[0].answered, s.status().approvals[0].failures), (false, attempt));
        assert!(s.has_changes() && s.answered(id));
    }
}

fn unfinished_agent(s: &mut SessionState, id: &str, input: usize) {
    let scope = || Scope::Worker(id.into());
    let operation = Operation { kind: OperationKind::Command, invocation: None, title: "run".into(), input: Some("i".repeat(input).into()), cwd: None, paths: vec![], background: false };
    feed(s, AgentEvent::WorkerUpserted(Worker { kind: WorkerKind::Agent, ..worker(id, WorkerStatus::Running) }));
    for event in [
        AgentEvent::TurnStarted { turn: "t".into(), origin: TurnOrigin::Unknown },
        AgentEvent::TextFinished { key: "first".into(), text: "done".into() },
        AgentEvent::OperationStarted { key: "op".into(), operation },
        AgentEvent::TextDelta { key: "answer".into(), text: "par".into() },
        AgentEvent::TurnEnded { turn: "t".into(), outcome: TurnOutcome::Completed },
    ] {
        assert!(s.apply(event_on(LINK, scope(), event)));
    }
}

fn save(s: &mut SessionState) -> Vec<Arc<Block>> {
    let batch = s.take_batch().unwrap();
    s.release_saved(batch.through);
    batch.changes.iter().filter_map(|change| if let Change::Block { patch: Patch::Put { block, .. }, .. } = change { Some(block.clone()) } else { None }).collect()
}

fn held(s: &SessionState, id: &str) -> Vec<u32> {
    s.stream(&id.into()).unwrap().live().map(|block| block.id.0).collect()
}

fn finish_late(s: &mut SessionState, id: &str) {
    let result = OperationResult { status: OperationStatus::Succeeded, ..OperationResult::running() };
    for event in [AgentEvent::OperationFinished { key: "op".into(), result }, AgentEvent::TextFinished { key: "answer".into(), text: "partial and the rest".into() }] {
        assert!(s.apply(event_on(LINK, Scope::Worker(id.into()), event)));
    }
}

#[test]
fn late_results_update_saved_worker_blocks_within_one_byte_budget() {
    let mut s = state();
    let names: Vec<String> = (0..24).map(|index| format!("agent-{index}")).collect();
    let mut texts = Vec::new();
    for id in &names {
        unfinished_agent(&mut s, id, 600 << 10);
        texts.push(save(&mut s).into_iter().find(|block| block.id.0 == 2).unwrap());
    }
    let bytes: usize = names.iter().flat_map(|id| s.stream(&id.as_str().into()).unwrap().live()).map(Block::weight).sum();
    assert!(bytes <= UNFINISHED_BYTES && bytes > UNFINISHED_BYTES / 2, "{bytes}");
    assert_eq!((held(&s, "agent-0"), held(&s, "agent-23")), (vec![], vec![1]));
    feed(&mut s, AgentEvent::Notice { severity: Severity::Info, text: "next".into(), detail: None });
    save(&mut s);
    assert_eq!(held(&s, "agent-23"), [1]);
    for (id, before, blocks) in [("agent-23", &texts[23], vec![1, 2]), ("agent-0", &texts[0], vec![2])] {
        finish_late(&mut s, id);
        let saved = save(&mut s);
        assert_eq!(saved.iter().map(|block| block.id.0).collect::<Vec<_>>(), blocks);
        assert!(saved.iter().all(|block| !matches!(&block.body, Body::Work(group) if group.operations.iter().any(|record| record.result.status != OperationStatus::Succeeded))));
        let answer = saved.last().unwrap();
        assert!(matches!(&answer.body, Body::Assistant { key, text, complete: true, .. } if key.as_str() == "answer" && text == "partial and the rest"));
        assert!(answer.revision > before.revision && answer.at_ms == before.at_ms);
        assert!(held(&s, id).is_empty());
        finish_late(&mut s, id);
        assert!(!s.has_changes());
    }
}

#[test]
fn unfinished_worker_blocks_are_released_once_saved_without_a_connection() {
    for saved_before in [true, false] {
        let mut s = state();
        unfinished_agent(&mut s, "agent", 10);
        if saved_before {
            save(&mut s);
            assert!(held(&s, "agent").contains(&1));
        }
        feed(&mut s, AgentEvent::Disconnected { reason: DisconnectReason::ProcessExited, detail: "gone".into(), resumable: true });
        let through = s.take_batch().unwrap().through;
        s.release_saved(through - 1);
        assert_eq!(held(&s, "agent").is_empty(), saved_before);
        s.release_saved(through);
        assert!(held(&s, "agent").is_empty());
    }
}

#[test]
fn a_disconnect_records_an_open_turn_once_with_its_usage() {
    for reason in [DisconnectReason::ProcessExited, DisconnectReason::TargetLost, DisconnectReason::StopUnconfirmed, DisconnectReason::Requested] {
        for ended in [false, true] {
            let mut s = state();
            turn(&mut s, "t1");
            let usage = TurnUsage { input: Some(70), output: Some(7), ..Default::default() };
            feed(&mut s, AgentEvent::TurnUsage { turn: "t1".into(), usage });
            feed(&mut s, AgentEvent::OperationStarted { key: "op".into(), operation: command(false) });
            if ended {
                feed(&mut s, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Completed });
            }
            let gone = AgentEvent::Disconnected { reason, detail: "CLI exited".into(), resumable: true };
            feed(&mut s, gone.clone());
            assert!(!s.apply(event_on(LINK, Scope::Foreground, gone)));
            assert!(!s.apply(event_on(LINK, Scope::Foreground, AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Unknown })));
            let batch = s.take_batch().unwrap();
            let turns: Vec<_> = batch.changes.iter().filter_map(|change| if let Change::Turn(turn) = change { Some(turn) } else { None }).collect();
            assert_eq!(turns.len(), 1);
            assert_eq!((turns[0].usage, turns[0].completed, turns[0].failed, turns[0].interrupted), (Some(usage), ended, false, false));
            assert_eq!(turns[0].summary.as_ref().unwrap().commands, 1);
            let notes: Vec<_> = s.transcript().live().filter(|block| matches!(&block.body, Body::Notice { .. })).map(|block| block.id.0).collect();
            assert_eq!(notes, if ended { Vec::new() } else { vec![turns[0].end - 1] });
            assert_eq!(s.status().last_outcome, Some(if ended { TurnOutcome::Completed } else { TurnOutcome::Unknown }));
            assert_eq!(s.status().finished_turns, u32::from(ended));
            assert_eq!(s.status().failure.is_none(), reason == DisconnectReason::Requested);
            s.connecting(ConnectionId(8));
            assert!(s.take_batch().unwrap().changes.iter().all(|change| !matches!(change, Change::Turn(_))));
        }
    }
}

#[test]
fn a_requested_disconnect_is_not_reported_as_a_lost_connection() {
    for (reason, expected) in [
        (DisconnectReason::Requested, ("Interrupted: Syntra closed the connection. Nothing was sent again.", "Прервано: Syntra закрыла подключение. Повторной отправки не было.")),
        (DisconnectReason::ProcessExited, ("Interrupted: the connection was lost", "Прервано: связь потеряна")),
    ] {
        let mut state = state();
        turn(&mut state, "t1");
        feed(&mut state, AgentEvent::Disconnected { reason, detail: String::new(), resumable: true });
        let notes: Vec<_> = state.transcript().live().filter_map(|b| if let Body::Notice { text, .. } = &b.body { Some(text.to_string()) } else { None }).collect();
        assert_eq!(notes, [format!("\u{1e}{}\u{1f}{}\u{1e}", expected.0, expected.1)]);
    }
}

#[test]
fn direct_choice_questions_exclude_lists_code_quotes_and_rhetorical_prompts() {
    for yes in ["Какой вариант выбрать?\n\n- А\n- Б", "Summary\n**What should I do next?**\n* A\n* B"] {
        assert!(asks_for_choice(yes));
    }
    for no in ["Things to do\n- A\n- B", "Who knows?\n- A\n- B", "> Which one?\n> - A\n> - B", "    Which one?\n    - A\n    - B", "~~~\nWhich one?\n- A\n- B", "Which one?\n- A", "Which one?\n- A\n- B\nDone."] {
        assert!(!asks_for_choice(no));
    }
}

#[test]
fn input_receipt_requires_host_write_and_matching_server_resolution_in_either_order() {
    let id = ApprovalId { connection: ConnectionId(12), serial: 42 };
    for first_write in [true, false] {
        let mut state = SessionState::new(SessionId(5), Resume::default());
        state.unwritten_replies.insert(id);
        state.input_receipts.insert(id, false);
        state.confirm_input(ApprovalId { serial: 43, ..id });
        if first_write {
            state.approval_written(id)
        } else {
            state.confirm_input(id)
        }
        assert!(!state.has_changes());
        if first_write {
            state.confirm_input(id)
        } else {
            state.approval_written(id)
        }
        assert!(matches!(state.take_batch().unwrap().changes.as_slice(),[Change::Question(QuestionChange::Confirmed(key))] if *key==id));
        state.confirm_input(id);
        state.approval_written(id);
        assert!(!state.has_changes());
    }
}
