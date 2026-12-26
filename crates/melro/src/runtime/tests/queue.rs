use super::*;
use melro_core::records::{QueueEdit, QueueItem, Draft};

fn begin(e: &mut Engine, id: SessionId, turn: &str, message: &str) {
    event(e, id, AgentEvent::TurnStarted { turn: turn.into(), origin: TurnOrigin::User { message: message.into() } });
}

fn finish(e: &mut Engine, id: SessionId, turn: &str, outcome: TurnOutcome) {
    event(e, id, AgentEvent::TurnEnded { turn: turn.into(), outcome });
}

fn enqueue(e: &mut Engine, log: &Log, id: SessionId, name: &str) -> u64 {
    let item = Arc::new(QueueItem { message: name.into(), draft: Draft { revision: 1, text: name.into(), ..Default::default() } });
    let s = &e.sessions[&id];
    e.effect(Effect::Enqueue { session: id, item, during: Some((s.connection().unwrap(), s.state.status().turn.as_ref().unwrap().id.clone())) });
    log.ticket(|w| matches!(w,Write::Save(Effect::EditSession{session,edit:SessionEdit::Queue(QueueEdit::Add(_))}) if *session==id))
}

fn view(log: &Log, id: SessionId) -> QueueView {
    log.ui
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|u| match u {
            Update::Queue { session, state } if *session == id => Some(state.clone()),
            _ => None,
        })
        .unwrap()
}

fn committed(e: &mut Engine, log: &Log, id: SessionId, name: &str) {
    let ticket = enqueue(e, log, id, name);
    ack(e, ticket);
}

#[test]
fn ack_order_and_exactly_one_send_in_each_chat() {
    let (mut e, log) = engine();
    let mut tickets = Vec::new();
    for id in [A, B] {
        start(&mut e, &log, id, ProviderKind::Codex);
        begin(&mut e, id, "turn", "request");
        let ticket = enqueue(&mut e, &log, id, "first");
        assert!(view(&log, id).items.is_empty());
        finish(&mut e, id, "turn", TurnOutcome::Completed);
        assert!(log.commands.lock().unwrap().is_empty());
        ack(&mut e, ticket);
        ack(&mut e, ticket);
        tickets.push(log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id)));
    }
    assert!(log.lines().is_empty());
    for ticket in tickets.into_iter().rev() {
        ack(&mut e, ticket);
        ack(&mut e, ticket);
    }
    let conn = e.sessions[&A].connection().unwrap();
    e.written(conn, Some("first".into()));
    e.written(conn, Some("first".into()));
    for id in [B, A] {
        begin(&mut e, id, "second", "first");
        committed(&mut e, &log, id, "next");
        committed(&mut e, &log, id, "last");
        finish(&mut e, id, "turn", TurnOutcome::Completed);
        assert_eq!(view(&log, id).items.len(), 2);
        finish(&mut e, id, "second", TurnOutcome::Completed);
        let t = log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id));
        ack(&mut e, t);
        ack(&mut e, t);
        e.written(conn, Some("next".into()));
        begin(&mut e, id, "third", "next");
        finish(&mut e, id, "third", TurnOutcome::Completed);
        let t = log.ticket(|w| matches!(w,Write::Submit{batch,..} if batch.session==id));
        ack(&mut e, t);
        e.written(conn, Some("last".into()));
        assert!(view(&log, id).items.is_empty());
        let commands = log.commands.lock().unwrap();
        let delivered: Vec<_> = commands
            .iter()
            .filter(|(s, _)| *s == id)
            .map(|(_, cmd)| match cmd {
                AgentCommand::Send { message, .. } => message.as_str(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(delivered, ["first", "next", "last"]);
    }
    assert_eq!(log.lines().len(), 6);
}

#[test]
fn every_abnormal_end_latches_a_pause() {
    for reason in [QueuePause::Stop, QueuePause::Error, QueuePause::Rejected, QueuePause::Settings, QueuePause::Connection, QueuePause::Approval, QueuePause::Archive] {
        let (mut e, log) = engine();
        let conn = start(&mut e, &log, A, ProviderKind::Claude);
        begin(&mut e, A, "turn", "request");
        committed(&mut e, &log, A, "one");
        let mut outcome = TurnOutcome::Completed;
        match reason {
            QueuePause::Stop => e.command(CommandEnvelope { session: A, connection: conn, command: AgentCommand::Interrupt { turn: "turn".into() } }),
            QueuePause::Error => outcome = TurnOutcome::Failed { message: "failed".into() },
            QueuePause::Rejected => event(&mut e, A, AgentEvent::CommandRejected { message: Some("request".into()), reason: RejectReason::Refused, detail: None }),
            QueuePause::Settings => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Settings(ProviderSettings { model: Some("changed".into()), ..Default::default() }) }),
            QueuePause::Connection => exit(&mut e, conn),
            QueuePause::Approval => event(&mut e, A, AgentEvent::ApprovalRequested(question(conn))),
            QueuePause::Archive => e.effect(Effect::EditSession { session: A, edit: SessionEdit::Archived(true) }),
            _ => panic!(),
        }
        if reason != QueuePause::Connection {
            finish(&mut e, A, "turn", outcome);
        }
        assert_eq!(view(&log, A).pause, Some(reason));
        assert_eq!(view(&log, A).items.len(), 1);
        assert!(!log.store.lock().unwrap().iter().any(|(_, w)| matches!(w, Write::Submit { .. })));
    }
}

#[test]
fn validating_target_journals_before_wait_and_never_resumes_by_itself() {
    let (mut e, log) = engine();
    let mut m = meta(A, ProviderKind::Codex);
    m.root.target = Target::wsl("guid", "distro", "user");
    let target = m.root.target.clone();
    e.open(m, Open::New { wanted: "ignored".into() });
    e.effect(Effect::Submit(submit(A)));
    assert!(e.queues[&A].validating());
    let ticket = log.ticket(|w| matches!(w,Write::Save(Effect::EditSession{session:A,edit:SessionEdit::Queue(QueueEdit::Add(item))}) if item.draft.text=="hello"));
    assert!(!log.ui.lock().unwrap().iter().any(|u| matches!(u, Update::SubmissionResult { stored: true, .. })));
    ack(&mut e, ticket);
    let generation = e.hosts[&target].generation;
    e.lost(generation, DisconnectReason::TargetLost, "lost".into());
    assert_eq!(view(&log, A).pause, Some(QueuePause::Connection));
    assert!(log.lines().is_empty());
    assert_eq!(view(&log, A).items[0].draft.text, "hello");
}

#[test]
fn failed_commit_preserves_queue_and_never_publishes_a_phantom_message() {
    let (mut e, log) = engine();
    start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    committed(&mut e, &log, A, "one");
    finish(&mut e, A, "turn", TurnOutcome::Completed);
    let ticket = log.ticket(|w| matches!(w, Write::Submit { .. }));
    e.ack(Ack { ticket, result: Err(Error::Service("disk full".into())) });
    assert_eq!(view(&log, A).pause, Some(QueuePause::Storage));
    assert_eq!(view(&log, A).items.len(), 1);
    assert!(log.lines().is_empty());
    assert!(!log
        .ui
        .lock()
        .unwrap()
        .iter()
        .any(|u| matches!(u,Update::Session(b) if b.changes.iter().any(|c|matches!(c,melro_core::session::Change::Block{patch:melro_core::transcript::Patch::Put{block,..},..} if matches!(&block.body,Body::User{key,..} if key.as_str()=="one"))))));
}

#[test]
fn limit_refusal_leaves_the_queue_unchanged() {
    let (mut e, log) = engine();
    let conn = start(&mut e, &log, A, ProviderKind::Codex);
    begin(&mut e, A, "turn", "request");
    for i in 0..32 {
        committed(&mut e, &log, A, &format!("item-{i}"));
    }
    let item = Arc::new(QueueItem { message: "overflow".into(), draft: Draft { text: "refused".into(), ..Default::default() } });
    e.effect(Effect::Enqueue { session: A, item, during: Some((conn, "turn".into())) });
    assert_eq!(view(&log, A).items.len(), 32);
    let updates = log.ui.lock().unwrap();
    assert!(updates.iter().any(|u| matches!(u,Update::SubmissionResult{stored:false,message,..} if message.as_str()=="overflow")));
    assert!(updates.iter().any(|u| matches!(u,Update::Failure{message,..} if message.contains("32"))));
}
