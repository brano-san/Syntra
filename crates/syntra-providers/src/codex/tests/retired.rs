use super::*;

fn spawn(a: &mut CodexAdapter, o: &mut Outbox, id: &str) {
    feed(a, o, json!({"method":"thread/started","params":{"thread":{"id":id,"parentThreadId":"main"}}}));
    feed(a, o, turn(id, &format!("{id}-turn"), "inProgress"));
}

fn crowded() -> (CodexAdapter, Outbox) {
    let (mut a, mut o) = ready();
    a.terminals_unavailable = true;
    for index in 0..1100 {
        let id = format!("agent-{index:04}");
        spawn(&mut a, &mut o, &id);
        a.line(1000 + index, &serde_json::to_vec(&turn(&id, &format!("{id}-turn"), "completed")).unwrap(), &mut o);
        if index < 1099 {
            o.events.clear();
        }
    }
    (a, o)
}

fn command(thread: &str, turn: &str, id: i64) -> Value {
    json!({"method":"item/commandExecution/requestApproval","id":id,"params":{"threadId":thread,"turnId":turn,"itemId":"i","command":"git status"}})
}

#[test]
fn finished_agents_make_room_for_new_ones_and_their_approvals() {
    let (mut a, mut o) = crowded();
    assert!(a.streams.len() <= 1025 && a.retired.len() < 200);
    assert!(o.events.iter().any(|r| matches!(&r.event, AgentEvent::WorkerUpserted(w) if w.id.as_str() == "agent-1099")));
    o.events.clear();
    feed(&mut a, &mut o, command("early", "early-turn", 900));
    assert!(o.events.is_empty());
    spawn(&mut a, &mut o, "early");
    assert_eq!(o.events.iter().find(|r| matches!(r.event, AgentEvent::ApprovalRequested(_))).unwrap().scope, Scope::Worker("early".into()));
    assert_eq!(a.diagnostics.dropped, 0);
}

#[test]
fn evicted_agent_ignores_late_events_and_returns_with_the_next_run() {
    let (mut a, mut o) = crowded();
    o.events.clear();
    o.lines.clear();
    for event in [turn("agent-0000", "agent-0000-turn", "inProgress"), item("agent-0000", "agent-0000-turn", true, json!({"type":"agentMessage","id":"late","text":"late"}))] {
        feed(&mut a, &mut o, event);
    }
    feed(&mut a, &mut o, command("agent-0000", "agent-0000-turn", 901));
    assert!(o.events.is_empty() && a.buffered.is_empty());
    assert!(parse(&o.lines[0])["error"].is_object());
    feed(&mut a, &mut o, turn("agent-0000", "again", "inProgress"));
    let runs: Vec<_> = o.events.iter().filter_map(|r| if let AgentEvent::WorkerUpserted(w) = &r.event { Some((w.id.as_str().to_owned(), w.run, w.status)) } else { None }).collect();
    assert_eq!(runs, [("agent-0000".to_owned(), 2, WorkerStatus::Running)]);
    feed(&mut a, &mut o, command("agent-0000", "again", 902));
    assert_eq!(o.events.last().unwrap().scope, Scope::Worker("agent-0000".into()));
    a.detach(SID, &mut o);
    assert!(a.retired.is_empty() && a.streams.is_empty());
    assert!(a.detached.iter().any(|id| id.as_ref() == "agent-0001"));
}

#[test]
fn busy_agents_are_never_evicted() {
    let (mut a, mut o) = ready();
    a.terminals_unavailable = true;
    for index in 0..1024 {
        spawn(&mut a, &mut o, &format!("busy-{index}"));
    }
    feed(&mut a, &mut o, turn("busy-7", "busy-7-turn", "completed"));
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"next","parentThreadId":"main"}}}));
    assert!(a.streams.contains_key("next") && !a.streams.contains_key("busy-7"));
    feed(&mut a, &mut o, json!({"method":"thread/started","params":{"thread":{"id":"extra","parentThreadId":"main"}}}));
    assert!(!a.streams.contains_key("extra"));
    assert_eq!(a.diagnostics.dropped, 1);
}

#[test]
fn evicted_agent_remembers_every_closed_turn() {
    let (mut a, mut o) = ready();
    a.terminals_unavailable = true;
    spawn(&mut a, &mut o, "worker");
    feed(&mut a, &mut o, turn("worker", "worker-turn", "completed"));
    for index in 0..30 {
        for status in ["inProgress", "completed"] {
            feed(&mut a, &mut o, turn("worker", &format!("turn-{index}"), status));
        }
    }
    for index in 0..1024 {
        spawn(&mut a, &mut o, &format!("busy-{index}"));
    }
    assert!(!a.streams.contains_key("worker"));
    feed(&mut a, &mut o, turn("busy-0", "busy-0-turn", "completed"));
    o.events.clear();
    for id in ["worker-turn", "turn-0", "turn-29"] {
        feed(&mut a, &mut o, turn("worker", id, "inProgress"));
        feed(&mut a, &mut o, command("worker", id, 950));
    }
    assert!(o.events.is_empty() && !a.streams.contains_key("worker"));
}
