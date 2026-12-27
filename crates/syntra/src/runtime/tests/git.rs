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
        let operation = Operation { kind, title: "op".into(), input: None, cwd: None, paths: vec!["shared.rs".into()], background: false };
        event(&mut e, id, AgentEvent::OperationStarted { key: "key".into(), operation });
        let changes = ["shared.rs", name].map(|path| FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 0, diff: None }).to_vec();
        let result = OperationResult { status: OperationStatus::Succeeded, exit_code: Some(0), duration_ms: None, output: None, changes, error: None };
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
