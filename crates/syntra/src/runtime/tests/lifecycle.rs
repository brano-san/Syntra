use super::*;
use syntra_core::session::Change;
use syntra_providers::claude::ClaudeAdapter;

fn turn(e: &mut Engine, id: SessionId, name: &str) {
    event(e, id, AgentEvent::TurnStarted { turn: name.into(), origin: TurnOrigin::Unknown });
}

fn interrupt(e: &mut Engine, connection: ConnectionId) {
    e.effect(Effect::Agent(CommandEnvelope { session: A, connection, command: AgentCommand::Interrupt { turn: "turn".into() } }));
}

fn end(e: &mut Engine, connection: ConnectionId) {
    e.effect(Effect::EndUnconfirmed { session: A, connection, turn: "turn".into() });
}

fn worker(id: &str, status: WorkerStatus) -> AgentEvent {
    AgentEvent::WorkerUpserted(Worker { id: id.into(), run: 1, kind: WorkerKind::Agent, parent: None, operation: None, title: id.into(), role: None, status, started_ms: Some(0), ended_ms: None, summary: None, output_path: None, can_stop: false, can_message: false })
}

#[test]
fn first_spawn_failure_reuses_reserved_uuid_until_stdin_delivery() {
    use syntra_host::proto::{HostError, HostErrorKind};
    let (mut e, log) = engine();
    open(&mut e, A, ProviderKind::Claude);
    e.submit(submit(A));
    let conn = e.sessions[&A].connection().unwrap();
    ready(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
    e.host_event(HostEvent::SpawnFailed { connection: conn, error: HostError { kind: HostErrorKind::NotFound, message: "missing".into() } });
    assert_eq!(sent(&e, A), Delivery::Rejected);
    assert!(e.sessions[&A].meta.history.issue.is_none());
    e.release(A);
    open(&mut e, A, ProviderKind::Claude);
    e.reconnect(A);
    let next = e.sessions[&A].connection().unwrap();
    let launch = ClaudeAdapter::new(next, A, e.sessions[&A].spec()).launch();
    assert!(launch.args.windows(2).any(|w| w == ["--session-id", "wanted-1"]));
    assert!(!launch.args.iter().any(|a| a == "--resume"));
    e.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
    assert!(log.lines().is_empty());
    e.submit(Submission { message: "resend".into(), ..submit(A) });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.written(next, Some("resend".into()));
    exit(&mut e, next);
    assert_eq!(e.sessions[&A].open, Open::Resume("wanted-1".into()));
    assert!(!e.sessions[&A].meta.history.deferred_creation);
}

#[test]
fn stale_interrupt_with_live_codex_process_is_rejected_before_adapter() {
    let (mut e, log) = engine();
    let old = start(&mut e, &log, A, ProviderKind::Codex);
    assert_eq!(start(&mut e, &log, B, ProviderKind::Codex), old);
    e.disconnect(A, DisconnectReason::Requested, String::new());
    let retained = e.processes.remove(&old).unwrap();
    e.reconnect(A);
    let current = e.sessions[&A].connection().unwrap();
    e.processes.insert(old, retained);
    e.host_event(HostEvent::Spawned { connection: current, executable: "cli".into() });
    assert_ne!(old, current);
    assert_eq!(e.sessions[&B].connection(), Some(old));
    turn(&mut e, A, "turn");
    interrupt(&mut e, old);
    assert!(log.commands.lock().unwrap().is_empty());
    assert!(!e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
    assert!(e.sessions[&A].state.transcript().live().any(|b| matches!(&b.body,Body::Notice { text,.. } if text.contains("chat connection changed"))));
    interrupt(&mut e, current);
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn terminal_before_timeout_wins_once_and_blocks_stale_recovery() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    event(&mut e, A, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
    interrupt(&mut e, conn);
    advance(&mut e, 2999);
    assert!(log.turn_probes.lock().unwrap().is_empty());
    advance(&mut e, 1);
    assert_eq!(*log.turn_probes.lock().unwrap(), [(A, "turn".into())]);
    advance(&mut e, 6999);
    assert!(!e.sessions[&A].state.status().stop_unconfirmed);
    for _ in 0..2 {
        event(&mut e, A, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
    }
    advance(&mut e, 1);
    interrupt(&mut e, conn);
    end(&mut e, conn);
    let status = e.sessions[&A].state.status();
    assert_eq!(status.finished_turns, 1);
    assert!(status.turn.is_none() && !status.stop_unconfirmed);
    assert_eq!(status.last_outcome, Some(TurnOutcome::Completed));
    assert_eq!(status.connection, Some(conn));
    assert_eq!(log.commands.lock().unwrap().len(), 1);
}

#[test]
fn rejected_stop_unlocks_only_matching_turn_and_keeps_queue_paused() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, provider);
        turn(&mut e, A, "turn");
        queue::committed(&mut e, &log, A, "next");
        interrupt(&mut e, conn);
        interrupt(&mut e, conn);
        assert_eq!(log.commands.lock().unwrap().len(), 1);
        let rejected = |turn: &str| AgentEvent::InterruptRejected { turn: turn.into(), detail: "rejected".into() };
        event(&mut e, A, rejected("prior"));
        assert!(e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
        event(&mut e, A, rejected("turn"));
        assert!(!e.sessions[&A].state.status().turn.as_ref().unwrap().interrupting);
        assert_eq!(e.sessions[&A].state.status().interrupt_rejections, 1);
        assert_eq!(queue::view(&log, A).pause, Some(QueuePause::Stop));
        advance(&mut e, 16000);
        assert!(!e.sessions[&A].state.status().stop_unconfirmed);
        interrupt(&mut e, conn);
        assert_eq!(log.commands.lock().unwrap().len(), 2);
    }
}

#[test]
fn missing_ack_allows_one_retry_and_only_ends_the_affected_session() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, provider);
        let other = start(&mut e, &log, B, provider);
        for id in [A, B] {
            event(&mut e, id, AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::Unknown });
        }
        interrupt(&mut e, conn);
        interrupt(&mut e, conn);
        advance(&mut e, 3000);
        event(&mut e, A, AgentEvent::TextDelta { key: "late".into(), text: "partial".into() });
        end(&mut e, conn);
        advance(&mut e, 7000);
        assert!(e.sessions[&A].state.status().stop_unconfirmed);
        assert!(e.sessions[&A].during(&"turn".into()));
        assert_eq!(log.commands.lock().unwrap().len(), 1);
        interrupt(&mut e, conn);
        assert_eq!(log.commands.lock().unwrap().len(), 2);
        assert!(!e.sessions[&A].state.status().stop_unconfirmed);
        advance(&mut e, 3000);
        advance(&mut e, 7000);
        end(&mut e, conn);
        let session = &e.sessions[&A];
        assert_eq!(session.connection(), None);
        assert!(!session.state.status().stop_unconfirmed);
        assert_eq!(session.meta.history.issue, (provider == ProviderKind::Codex).then_some(DisconnectReason::StopUnconfirmed));
        assert_eq!(e.sessions[&B].connection(), Some(other));
        assert!(e.sessions[&B].during(&"turn".into()));
        assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Kill { connection, .. } if *connection == conn)).count(), usize::from(provider == ProviderKind::Claude));
        let before = e.sessions[&A].state.revision();
        let mut stale = Outbox::default();
        stale.emit(A, Scope::Foreground, AgentEvent::TurnEnded { turn: "turn".into(), outcome: TurnOutcome::Completed });
        e.route(conn, stale);
        assert_eq!(e.sessions[&A].state.revision(), before);
    }
}

#[test]
fn stuck_stop_ends_only_the_chosen_chat_and_never_replays() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, provider);
        let shared = provider == ProviderKind::Codex;
        let other = start(&mut e, &log, B, provider);
        assert_eq!(other == conn, shared);
        turn(&mut e, A, "turn");
        interrupt(&mut e, conn);
        e.written(conn, None);
        advance(&mut e, 3000);
        advance(&mut e, 6999);
        end(&mut e, conn);
        assert!(!e.sessions[&A].state.status().stop_unconfirmed);
        advance(&mut e, 1);
        assert!(e.sessions[&A].state.status().stop_unconfirmed);
        end(&mut e, ConnectionId::fresh());
        e.effect(Effect::EndUnconfirmed { session: A, connection: conn, turn: "other".into() });
        e.effect(Effect::EndUnconfirmed { session: B, connection: other, turn: "turn".into() });
        assert_eq!(e.sessions[&A].connection(), Some(conn));
        end(&mut e, conn);
        assert_eq!(e.sessions[&A].state.status().last_outcome, Some(TurnOutcome::Unknown));
        assert_eq!(e.sessions[&B].connection(), Some(other));
        assert_eq!(e.processes.contains_key(&conn), shared);
        assert_eq!(log.host.lock().unwrap().iter().filter(|h| matches!(h,HostCommand::Kill {connection,..} if *connection == conn)).count(), usize::from(!shared));
        e.reconnect(A);
        assert!(e.sessions[&A].connection() != Some(conn));
        assert_eq!(e.sessions[&A].connection().is_some(), !shared);
        assert_eq!(log.commands.lock().unwrap().len(), 1);
    }
}

#[test]
fn manual_restart_times_out_without_overlapping_or_replaying() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    e.effect(Effect::RestartClaude { session: A, connection: conn });
    e.reconnect(A);
    e.effect(Effect::Submit(submit(A)));
    assert!(e.sessions[&A].resuming.is_some());
    advance(&mut e, 5000);
    assert!(e.sessions[&A].resuming.is_none());
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SubmissionResult { session: A, stored: false, .. })));
    exit(&mut e, conn);
    assert_eq!(e.sessions[&A].connection(), None);
    assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd, HostCommand::Spawn { .. })).count(), 1);
}

#[test]
fn shutdown_counts_only_drain_and_ignores_earlier_cleanup() {
    for earlier in [Cleanup::Unknown, Cleanup::Left(1)] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, ProviderKind::Claude);
        let generation = e.hosts[&Target::Local].generation;
        e.host_event(HostEvent::Exited { connection: conn, code: Some(0), signal: None, stderr_tail: String::new(), truncated: false, cleanup: earlier });
        assert_eq!(e.report.left_running, Some(0));
        e.shutdown();
        e.host_event(HostEvent::Drained { generation, cleanup: Cleanup::Left(1) });
        assert_eq!(e.report.left_running, Some(1));
    }
}

#[test]
fn settings_cancel_before_submit_receipt_explains_change() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.submit(submit(A));
    e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ProviderSettings { model: Some("other".into()), ..Default::default() }) });
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(sent(&e, A), Delivery::Rejected);
    assert!(e.sessions[&A].state.transcript().live().any(|b| matches!(&b.body,Body::Notice { text,.. } if text.contains("settings changed"))));
    assert!(log.lines().is_empty());
}

#[test]
fn resumable_acp_only_stops_when_quiet() {
    for (resume, active) in [(true, false), (false, false), (true, true)] {
        let (mut e, log) = engine();
        let provider = ProviderKind::Acp(AcpAgent::Qwen);
        e.settings.toggle_provider(provider);
        log.limit_account.store(usize::from(resume), Ordering::Release);
        let conn = start(&mut e, &log, A, provider);
        ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
        if active {
            turn(&mut e, A, "turn");
        }
        e.tick();
        advance(&mut e, 601000);
        assert_eq!(log.host.lock().unwrap().iter().filter(|cmd| matches!(cmd,HostCommand::Kill{connection,..} if *connection==conn)).count(), usize::from(resume && !active));
    }
}

#[test]
fn utility_workers_never_starve_transcript_reads() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    let (started, waiting) = bounded(2);
    let (release, blocked) = bounded(2);
    *log.utility.lock().unwrap() = Some((started, blocked));
    let scope = e.sessions[&A].scope();
    for request in [1, 2] {
        e.effect(Effect::Utility { request, root: e.sessions[&A].meta.root.clone(), provider: ProviderKind::Codex, profile: e.quota.profile(&scope), operation: syntra_core::command::Utility::Cloud { environment: "test-env".into(), prompt: "fixture".into() } });
    }
    for _ in 0..2 {
        waiting.recv_timeout(Duration::from_secs(3)).unwrap();
    }
    e.job(Effect::LoadIndex { session: A, stream: Scope::Foreground });
    let job = e.pool.results.recv_timeout(Duration::from_secs(3)).unwrap();
    e.completed(job);
    assert!(log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::Index { session: A, .. })));
    release.send(()).unwrap();
    release.send(()).unwrap();
}

#[test]
fn hidden_sessions_release_workers_after_durable_commit_and_reuse_block_numbers() {
    let (mut e, log) = engine();
    e.visible.insert(A);
    for n in 1..=50 {
        let id = SessionId(n);
        start(&mut e, &log, id, ProviderKind::Codex);
        for i in 0..5 {
            let key = NativeId::from(format!("w{i}"));
            event(&mut e, id, worker(key.as_str(), WorkerStatus::Running));
            e.apply(id, Scope::Worker(key.clone()), AgentEvent::TextFinished { key: "text".into(), text: "result".into() });
            event(&mut e, id, worker(key.as_str(), WorkerStatus::Completed));
        }
        e.disconnect(id, DisconnectReason::Requested, String::new());
    }
    e.publish(true);
    e.commit();
    e.park_hidden();
    assert_eq!(e.sessions.len(), 50);
    let tickets = log.store.lock().unwrap().iter().map(|(ticket, _)| *ticket).collect::<Vec<_>>();
    for ticket in tickets {
        ack(&mut e, ticket);
    }
    let through = e.sessions[&B].published;
    let next = e.sessions[&B].state.transcript().len() as u32;
    e.park_hidden();
    assert_eq!(e.sessions.len(), 1);
    assert_eq!(e.saved[&B].1.streams.len(), 5);
    e.effect(Effect::Reconnect { session: B });
    let conn = e.sessions[&B].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: conn, executable: "cli".into() });
    e.apply(B, Scope::Worker("w0".into()), AgentEvent::TextFinished { key: "second".into(), text: "second".into() });
    e.apply(B, Scope::Foreground, AgentEvent::TextFinished { key: "new".into(), text: "new".into() });
    let batch = e.sessions.get_mut(&B).unwrap().state.take_batch().unwrap();
    assert_eq!(batch.from, through);
    for (scope, expected) in [(Scope::Foreground, next), (Scope::Worker("w0".into()), 1)] {
        assert!(batch.changes.iter().any(|change| matches!(change,Change::Block {stream,patch:syntra_core::transcript::Patch::Put {block,..}} if stream==&scope && block.id.0==expected)));
    }
}

#[test]
fn failed_shared_sqlite_commit_isolates_bad_revision_then_reloads() {
    use syntra_store::{Project, Store, Workspace};
    let folder = std::env::temp_dir().join(format!("syntra-reload-{}", NativeId::unique().as_str()));
    std::fs::create_dir(&folder).unwrap();
    let db = Arc::new(Store::open(folder.join("history.db")).unwrap());
    let workspace = Workspace { id: WorkspaceId(1), root: meta(A, ProviderKind::Codex).root };
    let project = Project { id: ProjectId(1), archived: false, name: "test".into(), workspaces: vec![workspace], collapsed: false, order: 0, icon_revision: 0, has_icon: false };
    db.create_project(project.clone()).unwrap().wait().unwrap();
    let (mut e, log) = engine();
    let (send, receive) = bounded(16);
    e.ports.store = Box::new(crate::library::Library::new(db.clone(), &[project], send).unwrap());
    let receipt = || receive.recv_timeout(Duration::from_secs(5)).unwrap();
    for id in [A, B] {
        open(&mut e, id, ProviderKind::Codex);
        e.ack(receipt());
        e.sessions.get_mut(&id).unwrap().state.note(1, "saved");
    }
    let mut stale = e.sessions.get_mut(&A).unwrap().state.take_batch().unwrap();
    stale.from = 42;
    let valid = e.sessions.get_mut(&B).unwrap().state.take_batch().unwrap();
    e.write(Write::Commit(vec![stale, valid]));
    e.ack(receipt());
    assert!(e.sessions[&A].failed);
    assert!(!e.sessions[&B].failed);
    assert_eq!(db.load(B).unwrap().wait().unwrap().blocks, 1);
    open(&mut e, A, ProviderKind::Codex);
    e.effect(Effect::Reconnect { session: A });
    e.after_commit(A, Effect::LoadIndex { session: A, stream: Scope::Foreground });
    e.ack(receipt());
    assert!(!e.sessions[&A].failed);
    assert_eq!(e.sessions[&A].published, 0);
    assert!(e.sessions[&A].connection().is_some());
    e.completed(e.pool.results.recv_timeout(Duration::from_secs(3)).unwrap());
    assert_eq!(log.reads.load(Ordering::Relaxed), 1);
    assert!(log.lines().is_empty());
    e.write(Write::Flush);
    e.ack(receipt());
    assert!(e.report.store_flushed);
    drop(e);
    drop(db);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn experimental_idle_cap_keeps_visible_drafts_and_busy_processes() {
    let (mut e, log) = engine();
    e.claude_idle_limit = None;
    let mut connections = Vec::new();
    for i in 1..=12 {
        let id = SessionId(i);
        connections.push(start(&mut e, &log, id, ProviderKind::Claude));
        e.tick();
        advance(&mut e, 100);
    }
    e.visible.insert(A);
    e.drafts.insert(B);
    turn(&mut e, SessionId(3), "running");
    event(&mut e, SessionId(4), AgentEvent::ApprovalRequested(question(connections[3])));
    event(&mut e, SessionId(5), worker("background", WorkerStatus::Running));
    assert_eq!(e.processes.len(), 12);
    e.claude_idle_limit = Some(4);
    e.tick();
    for (index, conn) in connections.iter().enumerate() {
        assert_eq!(e.processes.contains_key(conn), !(5..10).contains(&index));
    }
}

#[test]
fn wakeup_keeps_claude_alive_until_due_or_manual_cancel() {
    for cancel in ["local", "stop", "due"] {
        let (mut e, log) = engine();
        e.wakeups = true;
        let conn = start(&mut e, &log, A, ProviderKind::Claude);
        let mut adapter = ClaudeAdapter::new(conn, A, e.sessions[&A].spec());
        let mut out = Outbox::default();
        adapter.set_prompt_suggestions(e.settings.prompt_suggestions);
        adapter.started(e.ms, &mut out);
        adapter.line(e.ms, br#"{"type":"control_response","response":{"request_id":"init","subtype":"success","response":{}}}"#, &mut out);
        e.processes.get_mut(&conn).unwrap().adapter = Box::new(adapter);
        let feed = |e: &mut Engine, bytes: &[u8]| e.host_event(HostEvent::Line { connection: conn, bytes: bytes.to_vec() });
        feed(&mut e, br#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"w","name":"ScheduleWakeup","input":{"delaySeconds":900}}]}}"#);
        let due = e.ms + 900000;
        let response = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w","content":"ok"}]},"tool_use_result":{"scheduledFor":due}});
        feed(&mut e, response.to_string().as_bytes());
        feed(&mut e, br#"{"type":"result","subtype":"success"}"#);
        assert_eq!(e.sessions[&A].state.status().wakeup_ms, Some(due));
        e.tick();
        advance(&mut e, 660000);
        assert!(e.processes.contains_key(&conn));
        if cancel == "local" {
            e.effect(Effect::CancelWakeupWait { session: A, connection: conn, at_ms: due });
        } else if cancel == "stop" {
            feed(&mut e, br#"{"type":"assistant","message":{"id":"m2","content":[{"type":"tool_use","id":"s","name":"ScheduleWakeup","input":{"stop":true}}]}}"#);
            feed(&mut e, br#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"s","content":"ok"}]}}"#);
            feed(&mut e, br#"{"type":"result","subtype":"success"}"#);
        } else {
            advance(&mut e, 240000);
            feed(&mut e, br#"{"type":"assistant","message":{"id":"later","content":[{"type":"text","text":"awake"}]}}"#);
            assert!(e.sessions[&A].state.status().turn.is_some());
            feed(&mut e, br#"{"type":"result","subtype":"success"}"#);
        }
        for _ in 0..4 {
            e.tick();
            e.written(conn, None);
        }
        for request in log.requests().iter().filter(|v| v["request"]["subtype"] == "get_context_usage") {
            let answer = serde_json::json!({"type":"control_response","response":{"request_id":request["request_id"],"subtype":"error","error":"unsupported"}});
            feed(&mut e, answer.to_string().as_bytes());
        }
        e.tick();
        assert_eq!(e.sessions[&A].state.status().wakeup_ms, None);
        advance(&mut e, 599999);
        assert!(e.processes.contains_key(&conn));
        advance(&mut e, 1);
        assert!(!e.processes.contains_key(&conn));
        assert!(log.requests().iter().all(|v| v["type"] == "control_request"));
    }
}

#[test]
fn review_local_branch_keeps_its_uuid_after_failed_spawn() {
    use syntra_host::proto::{HostError, HostErrorKind};
    let (mut e, log) = engine();
    let mut branch = meta(A, ProviderKind::Claude);
    let history = Arc::make_mut(&mut branch.history);
    history.forked_from = Some("parent".into());
    history.branch = Some(syntra_core::records::BranchPoint { parent: B, turn: "point".into(), through: 2, messages: 1, native: false });
    e.open(branch, Open::New { wanted: NativeId::unique() });
    let Open::New { wanted } = e.sessions[&A].open.clone() else { panic!() };
    e.reconnect(A);
    ready(&mut e);
    ack(&mut e, log.ticket(|w| matches!(w, Write::BindExternal { .. })));
    let connection = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::SpawnFailed { connection, error: HostError { kind: HostErrorKind::NotFound, message: "missing".into() } });
    e.reconnect(A);
    let next = e.sessions[&A].connection().unwrap();
    let launch = ClaudeAdapter::new(next, A, e.sessions[&A].spec()).launch();
    assert!(launch.args.windows(2).any(|w| w == ["--session-id", wanted.as_str()]));
    assert!(!launch.args.iter().any(|a| a == "--resume"));
    assert!(e.sessions[&A].meta.history.issue.is_none());
}

#[test]
fn review_lost_during_first_write_resumes_without_replay() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    e.submit(submit(A));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(e.processes[&conn].writing, Some((Some(A), Some("msg".into()), None)));
    e.host_event(HostEvent::Lost { generation: e.hosts[&Target::Local].generation, reason: "lost".into() });
    assert_eq!(sent(&e, A), Delivery::Unconfirmed);
    assert_eq!(e.sessions[&A].open, Open::Resume("wanted-1".into()));
    assert!(log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::History { meta, .. } if meta.id == A && !meta.history.deferred_creation)));
    e.release(A);
    open(&mut e, A, ProviderKind::Claude);
    e.reconnect(A);
    assert_eq!(e.sessions[&A].open, Open::Resume("wanted-1".into()));
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn review_hidden_session_outcomes_survive_parking() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    turn(&mut e, A, "done");
    event(&mut e, A, AgentEvent::TurnEnded { turn: "done".into(), outcome: TurnOutcome::Completed });
    e.disconnect(A, DisconnectReason::Requested, String::new());
    let conn = start(&mut e, &log, B, ProviderKind::Claude);
    exit(&mut e, conn);
    assert!(e.sessions[&B].state.status().failure.is_some());
    assert_eq!(e.sessions[&A].state.status().last_outcome, Some(TurnOutcome::Completed));
    e.publish(true);
    e.commit();
    let tickets = log.store.lock().unwrap().iter().map(|(ticket, _)| *ticket).collect::<Vec<_>>();
    for ticket in tickets {
        ack(&mut e, ticket);
    }
    e.park_hidden();
    assert!(e.sessions.is_empty());
    assert_eq!(e.session_summaries().count(), 2);
    assert!(e.session_summaries().any(|s| s.meta.id == A && s.last_outcome == Some(&TurnOutcome::Completed)));
    assert!(e.session_summaries().any(|s| s.meta.id == B && s.failure.is_some()));
    e.unpark(A);
    e.unpark(B);
    assert_eq!(e.sessions[&A].state.status().last_outcome, Some(TurnOutcome::Completed));
    assert!(e.sessions[&B].state.status().failure.is_some());
}

#[test]
fn review_api_key_sends_once_after_durable_receipt_without_consent() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    let mut ready = e.sessions[&A].state.status().ready.clone().unwrap();
    ready.capabilities.api_key_billing = true;
    e.apply(A, Scope::Foreground, AgentEvent::Ready(ready));
    e.effect(Effect::Submit(submit(A)));
    assert!(log.lines().is_empty());
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    assert_eq!(log.lines().len(), 1);
    assert!(e.sessions[&A].pending.is_none());
}

#[test]
fn review_reload_preserves_requested_claude_sandbox() {
    use syntra_ui::effect::StoredSession;
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.sessions.get_mut(&A).unwrap().enforce_sandbox = true;
    e.publish(true);
    e.commit();
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Commit(_))), result: Err(Error::Busy) });
    assert!(e.sessions[&A].failed);
    let stored = StoredSession { meta: e.sessions[&A].meta.clone(), revision: 1, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() };
    e.reconnect(A);
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Reload(A))), result: Ok(vec![Update::HistoryReloaded { stored: Box::new(stored), streams: Vec::new(), failure: None }]) });
    let next = e.sessions[&A].connection().unwrap();
    assert!(e.sessions[&A].enforce_sandbox);
    assert!(log.host.lock().unwrap().iter().any(|cmd| matches!(cmd,HostCommand::Spawn{connection,launch,..} if *connection==next && launch.args.iter().any(|s|s.contains("allowUnsandboxedCommands")))));
}

#[test]
fn reload_after_failed_first_write_marker_preserves_uncertain_delivery() {
    use syntra_ui::effect::StoredSession;
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    let meta = e.sessions[&A].meta.clone();
    assert!(meta.history.deferred_creation);
    e.submit(submit(A));
    ack(&mut e, log.ticket(|w| matches!(w, Write::Submit { .. })));
    e.sessions.get_mut(&A).unwrap().state.note(1, "pending");
    e.publish(true);
    e.commit();
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Commit(_))), result: Err(Error::Busy) });
    let marker = log.ticket(|w| matches!(w, Write::History { meta, .. } if !meta.history.deferred_creation));
    e.ack(Ack { ticket: marker, result: Err(Error::Busy) });
    e.reconnect(A);
    let stored = StoredSession { meta, revision: 1, blocks: 1, workers: Default::default(), draft: Default::default(), view: Default::default() };
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Reload(A))), result: Ok(vec![Update::HistoryReloaded { stored: Box::new(stored), streams: Vec::new(), failure: None }]) });
    assert_eq!(e.sessions[&A].open, Open::Resume("wanted-1".into()));
    assert!(log.ticket(|w| matches!(w, Write::History { meta, .. } if !meta.history.deferred_creation)) > marker);
    assert_eq!(log.lines().len(), 1);
}

#[test]
fn wakeup_events_are_ignored_by_default() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let at_ms = e.ms + 900000;
    event(&mut e, A, AgentEvent::WakeupScheduled { at_ms });
    assert!(e.sessions[&A].state.status().wakeup_ms.is_none());
    e.tick();
    advance(&mut e, 601000);
    assert!(!e.processes.contains_key(&conn));
}

#[test]
fn persisted_context_is_scoped_to_the_verified_thread_and_cleared_on_compaction() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Claude);
    let usage = ContextUsage { used_tokens: 17, window_tokens: Some(50) };
    event(&mut e, A, AgentEvent::Context(usage));
    e.publish(true);
    assert_eq!(e.sessions[&A].meta.history.context.as_ref().unwrap().usage, usage);
    exit(&mut e, conn);
    e.reconnect(A);
    let next = e.sessions[&A].connection().unwrap();
    e.host_event(HostEvent::Spawned { connection: next, executable: "cli".into() });
    assert_eq!(e.sessions[&A].state.status().context, Some(usage));
    event(&mut e, A, AgentEvent::HistoryBoundary { compacted: true, automatic: true });
    e.publish(true);
    assert!(e.sessions[&A].state.status().context.is_none());
    assert!(e.sessions[&A].meta.history.context.is_none());
}

#[test]
fn a_failed_reload_ends_every_read_that_waited_for_it() {
    use syntra_core::transcript::BlockId;
    use syntra_ui::model::Leaf;
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Claude);
    e.sessions.get_mut(&A).unwrap().state.note(1, "pending");
    e.publish(true);
    e.commit();
    e.ack(Ack { ticket: log.ticket(|w| matches!(w, Write::Commit(_))), result: Err(Error::Busy) });
    e.reconnect(A);
    let reload = log.ticket(|w| matches!(w, Write::Reload(A)));
    e.effect(Effect::LoadBlocks { session: A, stream: Scope::Foreground, blocks: 0..1 });
    e.effect(Effect::LoadLeaf { session: A, stream: Scope::Foreground, block: BlockId(3), leaf: Leaf::Text, from: 7, limit: 9 });
    e.effect(Effect::LoadTurnGit { session: A, block: BlockId(3), request: 42 });
    let ended = |log: &Log| log.ui.lock().unwrap().iter().filter(|u| matches!(u, Update::BlocksFailed { .. } | Update::LeafFailed { .. } | Update::TurnGit { .. })).count();
    assert_eq!(ended(&log), 0);
    e.ack(Ack { ticket: reload, result: Err(Error::Busy) });
    assert_eq!(ended(&log), 3);
    let ui = log.ui.lock().unwrap();
    assert!(ui.iter().any(|u| matches!(u, Update::BlocksFailed { session: A, requested, .. } if *requested == (0..1))));
    assert!(ui.iter().any(|u| matches!(u, Update::LeafFailed { session: A, block: BlockId(3), from: 7, .. })));
    assert!(ui.iter().any(|u| matches!(u, Update::TurnGit { request: 42, git: None })));
}

#[test]
fn losing_the_host_records_every_open_turn_once() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::Acp(AcpAgent::Qwen), ProviderKind::ZCode] {
        let (mut e, log) = engine();
        e.settings.acp.insert(AcpAgent::Qwen);
        start(&mut e, &log, A, provider);
        turn(&mut e, A, "turn");
        event(&mut e, A, AgentEvent::TextDelta { key: "reply".into(), text: "partial".into() });
        e.publish(true);
        let generation = e.hosts[&Target::Local].generation;
        e.lost(generation, DisconnectReason::TargetLost, "offline".into());
        e.publish(true);
        let updates = log.ui.lock().unwrap();
        let turns: Vec<_> = updates.iter().filter_map(|update| if let Update::Session(batch) = update { Some(batch) } else { None }).flat_map(|batch| batch.changes.iter()).filter_map(|change| if let Change::Turn(turn) = change { Some(turn) } else { None }).collect();
        assert_eq!(turns.len(), 1, "{provider:?}");
        assert!(!turns[0].completed && !turns[0].failed && !turns[0].interrupted);
        let status = e.sessions[&A].state.status();
        assert!(status.turn.is_none() && matches!(status.link, Link::Lost { .. }));
        assert_eq!(status.last_outcome, Some(TurnOutcome::Unknown));
    }
}
