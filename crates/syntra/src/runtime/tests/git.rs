use super::*;
use syntra_core::git::{GitCoverage, GitData, GitQuery, GitStats};

#[derive(Clone)]
pub(super) struct GitReads {
    requests: Sender<GitQuery>,
    replies: Receiver<GitStats>,
}

impl GitReads {
    pub(super) fn read(&self, query: GitQuery) -> Result<Reply> {
        self.requests.send(query).map_err(|_| Error::Closed)?;
        let stats = self.replies.recv_timeout(GRACE).map_err(|_| Error::Closed)?;
        Ok(Reply::GitData(GitData::Files(Box::new(stats))))
    }
}

fn hold_git(log: &Log) -> (Receiver<GitQuery>, Sender<GitStats>) {
    let (requests, rx) = bounded(4);
    let (tx, replies) = bounded(4);
    *log.git_reads.lock().unwrap() = Some(GitReads { requests, replies });
    (rx, tx)
}

fn submit_with_turn_git(e: &mut Engine, log: &Log) {
    e.settings.git_turns = true;
    e.effect(Effect::Submit(submit(A)));
    ack(e, log.ticket(|w| matches!(w, Write::Submit { .. })));
}

#[test]
fn hung_turn_git_times_out_and_a_late_head_is_ignored() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, replies) = hold_git(&log);
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    assert_eq!(e.git_deadline(), Some(e.now + Duration::from_secs(1)));
    advance(&mut e, 999);
    assert!(log.lines().is_empty());
    advance(&mut e, 1);
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
    replies.send(GitStats { baseline: Some("b".repeat(40)), ..Default::default() }).unwrap();
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert!(e.sessions[&A].turn_git.is_none());
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn turn_head_ready_after_the_deadline_cannot_win_the_timer_race() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, replies) = hold_git(&log);
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    replies.send(GitStats { baseline: Some("c".repeat(40)), ..Default::default() }).unwrap();
    let job = e.pool.results.recv_timeout(GRACE).unwrap();
    e.now += Duration::from_secs(1);
    e.completed(job);
    e.tick();
    assert!(e.sessions[&A].turn_git.is_none());
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
}

#[test]
fn turn_git_bypasses_both_busy_shared_workers() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, replies) = hold_git(&log);
    for request in 1..=2 {
        e.effect(Effect::ReadGit { request, root: e.sessions[&A].meta.root.clone(), query: GitQuery::Worktrees });
        assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::Worktrees);
    }
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(Duration::from_secs(1)).unwrap(), GitQuery::TurnStart);
    for _ in 0..3 {
        replies.send(GitStats::default()).unwrap();
    }
    for _ in 0..3 {
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    }
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn disabling_turn_git_releases_the_waiting_submission() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, _replies) = hold_git(&log);
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    let mut settings = e.settings.clone();
    settings.git_turns = false;
    e.effect(Effect::SaveSettings(Box::new(settings)));
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
}

#[test]
fn background_turn_and_notice_during_git_do_not_reject_the_submission() {
    for background in [true, false] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Codex);
        let (requests, replies) = hold_git(&log);
        submit_with_turn_git(&mut e, &log);
        assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
        if background {
            event(&mut e, A, AgentEvent::TurnStarted { turn: "worker".into(), origin: TurnOrigin::Worker { id: "worker".into() } });
        } else {
            event(&mut e, A, AgentEvent::Notice { severity: Severity::Error, text: "background error".into(), detail: None });
        }
        assert_ne!(sent(&e, A), Delivery::Rejected);
        replies.send(GitStats { baseline: Some("b".repeat(40)), ..Default::default() }).unwrap();
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        if background {
            assert!(log.lines().is_empty());
            event(&mut e, A, AgentEvent::TurnEnded { turn: "worker".into(), outcome: TurnOutcome::Completed });
            assert!(e.sessions[&A].turn_git.is_none());
        }
        assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
    }
}

#[test]
fn repeated_start_of_closed_turn_cannot_strand_a_git_waiter() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, _replies) = hold_git(&log);
    let automatic = || AgentEvent::TurnStarted { turn: "old".into(), origin: TurnOrigin::Worker { id: "worker".into() } };
    event(&mut e, A, automatic());
    event(&mut e, A, AgentEvent::TurnEnded { turn: "old".into(), outcome: TurnOutcome::Completed });
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    event(&mut e, A, automatic());
    assert!(e.sessions[&A].state.status().turn.is_none());
    advance(&mut e, 1000);
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
}

#[test]
fn queued_message_survives_an_automatic_turn_during_head_read() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, replies) = hold_git(&log);
    e.settings.git_turns = true;
    event(&mut e, A, AgentEvent::TurnStarted { turn: "first".into(), origin: TurnOrigin::User { message: "user".into() } });
    queue::committed(&mut e, &log, A, "queued");
    queue::committed(&mut e, &log, A, "later");
    event(&mut e, A, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "automatic".into(), origin: TurnOrigin::Unknown });
    advance(&mut e, 1000);
    assert!(log.lines().is_empty());
    event(&mut e, A, AgentEvent::TurnEnded { turn: "automatic".into(), outcome: TurnOutcome::Completed });
    replies.send(GitStats { baseline: Some("b".repeat(40)), ..Default::default() }).unwrap();
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
    let state = queue::view(&log, A);
    assert_eq!(state.pause, None);
    assert_eq!(state.items.len(), 1);
    assert_eq!(state.items[0].message.as_str(), "later");
}

fn minute(streaming: bool) -> usize {
    let (mut e, log) = engine();
    let reader = SessionId(3);
    for (id, provider) in [(A, ProviderKind::Codex), (B, ProviderKind::Claude), (reader, ProviderKind::Codex)] {
        start(&mut e, &log, id, provider);
        e.visible.insert(id);
        event(&mut e, id, AgentEvent::TurnStarted { turn: "shared-turn-name".into(), origin: TurnOrigin::Unknown });
    }
    let roots = [A, B, reader].map(|id| e.sessions[&id].meta.root.clone());
    assert!(roots.iter().all(|r| r == &roots[0]));
    e.effect(Effect::WatchGit { roots: roots.to_vec(), include_untracked: true });
    for (id, name) in [(A, "first.rs"), (B, "second.rs"), (reader, "manual.rs")] {
        let kind = if id == reader { OperationKind::Read } else { OperationKind::Edit };
        let operation = Operation { invocation: None, kind, title: "op".into(), input: None, cwd: None, paths: vec!["shared.rs".into()], background: false };
        event(&mut e, id, AgentEvent::OperationStarted { key: "key".into(), operation });
        let changes = ["shared.rs", name].map(|path| FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 0, diff: None }).to_vec();
        let result = OperationResult { streams: None, status: OperationStatus::Succeeded, exit_code: Some(0), duration_ms: None, output: None, changes, error: None };
        event(&mut e, id, AgentEvent::OperationFinished { key: "key".into(), result });
    }
    for ms in (0..60_000).step_by(10) {
        if streaming && ms % 50 == 0 {
            for id in [A, B, reader] {
                event(&mut e, id, AgentEvent::TextDelta { key: "answer".into(), text: "x".into() });
            }
        }
        let due = e.git_deadline().is_some_and(|at| at <= e.now + Duration::from_millis(10));
        advance(&mut e, 10);
        if due {
            e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        }
    }
    for (id, name) in [(A, "first.rs"), (B, "second.rs")] {
        let files = &e.sessions[&id].state.status().turn_files.as_ref().unwrap().files;
        assert_eq!(files.len(), 2);
        assert!(files.contains_key(name) && files.contains_key("shared.rs"));
    }
    assert!(e.sessions[&reader].state.status().turn_files.is_none());
    let updates = log.ui.lock().unwrap();
    assert_eq!(updates.iter().filter(|u| matches!(u, Update::Git { stats: Some(_), root } if root == &roots[0])).count(), 1);
    if streaming {
        assert!(updates.iter().filter(|u| matches!(u, Update::Session(_))).count() >= 3600);
    }
    log.git.load(Ordering::Relaxed)
}

#[test]
fn shared_worktree_streams_keep_git_polling_at_the_idle_rate_for_a_minute() {
    let idle = minute(false);
    assert_eq!(idle, 81);
    assert_eq!(minute(true), idle);
}

#[test]
fn turn_without_fresh_head_never_saves_the_last_poll() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    e.settings.git_turns = true;
    let root = e.sessions[&A].meta.root.clone();
    e.effect(Effect::WatchGit { roots: vec![root.clone()], include_untracked: true });
    advance(&mut e, 150);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(e.pool.git_base(&root).unwrap().baseline, Some("a".repeat(40)));
    e.effect(Effect::Submit(submit(A)));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    event(&mut e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "msg".into() } });
    event(&mut e, A, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
    e.publish_one(A);
    let updates = log.ui.lock().unwrap();
    let record = updates
        .iter()
        .find_map(|update| {
            let Update::Session(batch) = update else { return None };
            batch.changes.iter().find_map(|change| match change {
                syntra_core::session::Change::Turn(record) => Some(record),
                _ => None,
            })
        })
        .unwrap();
    assert_eq!(record.git, None);
}

#[test]
fn turn_git_failure_or_cancellation_never_repeats_a_submission() {
    for cancel in [false, true] {
        let (mut e, log) = engine();
        let connection = start(&mut e, &log, A, ProviderKind::Codex);
        e.settings.git_turns = true;
        e.effect(Effect::Submit(submit(A)));
        ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
        e.dispatch(A);
        assert!(log.lines().is_empty());
        let job = e.pool.results.recv_timeout(GRACE).unwrap();
        if cancel {
            e.cancel_unwritten(A);
        }
        e.completed(job);
        e.dispatch(A);
        if cancel {
            assert!(log.lines().is_empty());
        } else {
            assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
        }
        assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::GitData { .. })));
    }
}

#[test]
fn turn_boundaries_request_fresh_git_even_during_a_poll() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let root = e.sessions[&A].meta.root.clone();
    e.effect(Effect::WatchGit { roots: vec![root], include_untracked: true });
    advance(&mut e, 150);
    for (count, boundary) in [(2, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown }), (3, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed })] {
        event(&mut e, A, boundary);
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        advance(&mut e, 750);
        e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
        assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::Git { stats: Some(_), .. })).count(), count);
        advance(&mut e, 750);
    }
}

#[test]
fn turn_head_does_not_replace_the_polled_base_for_file_review() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let root = e.sessions[&A].meta.root.clone();
    e.effect(Effect::WatchGit { roots: vec![root], include_untracked: false });
    advance(&mut e, 150);
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    let (requests, replies) = hold_git(&log);
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    replies.send(GitStats { worktree: "/".into(), baseline: Some("a".repeat(40)), changed: 129, untracked: 129, coverage: GitCoverage::IncompleteList, ..Default::default() }).unwrap();
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    let turn = NativeId::from("edit");
    let path = "src/file.rs".to_owned();
    event(&mut e, A, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::User { message: "msg".into() } });
    finish_edit(&mut e, &turn, &path);
    let edit = e.sessions[&A].state.agent_edit(connection, &turn, &path).unwrap();
    assert_eq!(edit.head, "a".repeat(40));
    assert!(edit.dirty.is_empty());
}

fn finish_edit(e: &mut Engine, turn: &NativeId, path: &str) {
    let operation = Operation { invocation: None, kind: OperationKind::Edit, title: "edit".into(), input: None, cwd: None, paths: vec![path.into()], background: false };
    event(e, A, AgentEvent::OperationStarted { key: "key".into(), operation });
    let change = FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) };
    let result = OperationResult { status: OperationStatus::Succeeded, changes: vec![change], ..OperationResult::running() };
    event(e, A, AgentEvent::OperationFinished { key: "key".into(), result });
    event(e, A, AgentEvent::TurnEnded { turn: turn.clone(), outcome: TurnOutcome::Completed });
}

#[test]
fn file_review_requires_the_exact_preview_and_consumes_it_once() {
    use syntra_core::git::{EditAction, EditDecision, EditVersion, GitStats};
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let turn = NativeId::from("edit");
    let path = "src/file.rs".to_owned();
    let head = "a".repeat(40);
    event(&mut e, A, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown });
    e.sessions.get_mut(&A).unwrap().state.capture_git(Arc::new(GitStats { baseline: Some(head.clone()), worktree: "/root".into(), ..GitStats::default() }));
    finish_edit(&mut e, &turn, &path);
    let evidence = EditVersion { path: path.clone(), head, blob: "b".repeat(40), identity: [2, 1], modified_ns: 7 };
    let decide = |request, version| Effect::ReviewEdit { request, session: A, connection, turn: turn.clone(), path: path.clone(), action: EditAction::Decide(EditDecision::Reject, Box::new(version)) };
    e.effect(decide(1, evidence.clone()));
    assert_eq!(e.pool.depths(), [0; 4]);
    e.sessions.get_mut(&A).unwrap().edit_preview = Some((connection, turn.clone(), path.clone(), evidence.clone()));
    e.effect(decide(2, EditVersion { modified_ns: 9, ..evidence.clone() }));
    assert_eq!(e.pool.depths(), [0; 4]);
    e.effect(decide(3, evidence.clone()));
    assert_eq!(e.pool.depths(), [0; 4]);
    assert_eq!(log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::GitData { data: Err(detail), .. } if !detail.is_empty())).count(), 3);
    e.sessions.get_mut(&A).unwrap().edit_preview = Some((connection, turn.clone(), path.clone(), evidence.clone()));
    e.effect(decide(4, evidence.clone()));
    assert!(e.sessions[&A].edit_preview.is_none());
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    e.effect(decide(5, evidence));
    assert_eq!(e.pool.depths(), [0; 4]);
}

#[test]
fn a_message_queued_in_a_background_turn_waits_for_the_one_being_prepared() {
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let (requests, replies) = hold_git(&log);
    submit_with_turn_git(&mut e, &log);
    assert_eq!(requests.recv_timeout(GRACE).unwrap(), GitQuery::TurnStart);
    let submits = |log: &Log| log.store.lock().unwrap().iter().filter(|(_, w)| matches!(w, Write::Submit { .. })).count();
    let before = submits(&log);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "worker".into(), origin: TurnOrigin::Worker { id: "worker".into() } });
    queue::committed(&mut e, &log, A, "later");
    event(&mut e, A, AgentEvent::TurnEnded { turn: "worker".into(), outcome: TurnOutcome::Completed });
    assert_eq!(submits(&log), before);
    assert_ne!(sent(&e, A), Delivery::Rejected);
    replies.send(GitStats { baseline: Some("b".repeat(40)), ..Default::default() }).unwrap();
    e.completed(e.pool.results.recv_timeout(GRACE).unwrap());
    assert_eq!(log.lines(), vec![(connection, b"send".to_vec())]);
    assert_eq!(submits(&log), before);
    let message = submit(A).message;
    event(&mut e, A, AgentEvent::TurnStarted { turn: "first".into(), origin: TurnOrigin::User { message } });
    event(&mut e, A, AgentEvent::TurnEnded { turn: "first".into(), outcome: TurnOutcome::Completed });
    assert_eq!(submits(&log), before + 1);
}
