use super::*;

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
fn file_review_requires_the_exact_preview_and_consumes_it_once() {
    use syntra_core::git::{EditAction, EditDecision, EditVersion, GitStats};
    let (mut e, log) = engine();
    let connection = start(&mut e, &log, A, ProviderKind::Codex);
    let turn = NativeId::from("edit");
    let path = "src/file.rs".to_owned();
    let head = "a".repeat(40);
    event(&mut e, A, AgentEvent::TurnStarted { turn: turn.clone(), origin: TurnOrigin::Unknown });
    e.sessions.get_mut(&A).unwrap().state.capture_git(Arc::new(GitStats { baseline: Some(head.clone()), worktree: "/root".into(), ..GitStats::default() }));
    let operation = Operation { invocation: None, kind: OperationKind::Edit, title: "edit".into(), input: None, cwd: None, paths: vec![path.clone()], background: false };
    event(&mut e, A, AgentEvent::OperationStarted { key: "key".into(), operation });
    let change = FileChange { path: path.clone(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) };
    let result = OperationResult { status: OperationStatus::Succeeded, changes: vec![change], ..OperationResult::running() };
    event(&mut e, A, AgentEvent::OperationFinished { key: "key".into(), result });
    event(&mut e, A, AgentEvent::TurnEnded { turn: turn.clone(), outcome: TurnOutcome::Completed });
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
