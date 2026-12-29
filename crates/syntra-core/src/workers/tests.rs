use super::*;

fn worker(id: &str, kind: WorkerKind, status: WorkerStatus) -> Worker {
    Worker { id: id.into(), run: 1, kind, parent: None, operation: None, title: id.into(), role: None, status, started_ms: Some(1), ended_ms: None, summary: None, output_path: None, can_stop: true, can_message: false }
}

fn with(agents: usize, tasks: usize) -> Workers {
    let mut workers = Workers::default();
    for n in 0..agents {
        workers.upsert(worker(&format!("a{n}"), WorkerKind::Agent, WorkerStatus::Running));
    }
    for n in 0..tasks {
        workers.upsert(worker(&format!("t{n}"), WorkerKind::Task, WorkerStatus::Running));
    }
    workers
}

#[test]
fn label_precedence_follows_the_table() {
    let cases = [(0, 0, None), (0, 1, Some(Indicator::Tasks(1))), (0, 3, Some(Indicator::Tasks(3))), (1, 0, Some(Indicator::Agents(1))), (1, 5, Some(Indicator::Agents(1))), (2, 4, Some(Indicator::Agents(2)))];
    for (agents, tasks, expected) in cases {
        assert_eq!(with(agents, tasks).active().indicator(), expected, "{agents} agents, {tasks} tasks");
    }
}

#[test]
fn completion_is_final_and_a_late_start_does_not_revive() {
    let mut workers = with(1, 0);
    workers.upsert(Worker { ended_ms: Some(9), ..worker("a0", WorkerKind::Agent, WorkerStatus::Completed) });
    assert!(!workers.upsert(worker("a0", WorkerKind::Agent, WorkerStatus::Running)));
    assert_eq!(workers.active(), Active::default());
    assert!(!workers.upsert(Worker { started_ms: Some(20), ended_ms: None, ..worker("a0", WorkerKind::Agent, WorkerStatus::Running) }));
    workers.upsert(Worker { run: 2, ..worker("a0", WorkerKind::Agent, WorkerStatus::Running) });
    assert_eq!(workers.active().agents, 1);
    assert!(!workers.upsert(worker("a0", WorkerKind::Agent, WorkerStatus::Completed)), "the end of the first run does not end the second");
    assert!(workers.is_running(&WorkerRun { id: "a0".into(), run: 2 }));
    assert!(!workers.is_running(&WorkerRun { id: "a0".into(), run: 1 }));
}

#[test]
fn a_list_of_tasks_says_nothing_about_agents() {
    let mut workers = with(1, 1);
    workers.reconcile(Some(WorkerKind::Task), Vec::new(), 7);
    assert_eq!(workers.active(), Active { agents: 1, tasks: 0 });
}

#[test]
fn one_provider_operation_is_never_an_agent_and_a_task() {
    let mut workers = Workers::default();
    workers.upsert(Worker { operation: Some("tool".into()), ..worker("task", WorkerKind::Task, WorkerStatus::Running) });
    workers.upsert(Worker { operation: Some("tool".into()), ..worker("agent", WorkerKind::Agent, WorkerStatus::Running) });
    workers.upsert(Worker { operation: Some("tool".into()), ..worker("task", WorkerKind::Task, WorkerStatus::Running) });
    assert_eq!(workers.active(), Active { agents: 1, tasks: 0 });
}

#[test]
fn missing_from_the_running_list_means_lost() {
    let mut workers = with(1, 1);
    assert!(workers.reconcile(None, vec![worker("t0", WorkerKind::Task, WorkerStatus::Running), worker("t9", WorkerKind::Task, WorkerStatus::Running)], 7));
    assert_eq!(workers.get(&"a0".into()).unwrap().status, WorkerStatus::Lost);
    assert_eq!(workers.active(), Active { agents: 0, tasks: 2 });
    workers.upsert(Worker { ended_ms: Some(8), ..worker("a0", WorkerKind::Agent, WorkerStatus::Completed) });
    assert_eq!(workers.get(&"a0".into()).unwrap().status, WorkerStatus::Completed);
    assert_eq!(workers.get(&"a0".into()).unwrap().ended_ms, Some(8));
}

#[test]
fn parent_cycles_terminate() {
    let mut workers = Workers::default();
    workers.upsert(Worker { parent: Some("b".into()), ..worker("a", WorkerKind::Agent, WorkerStatus::Running) });
    workers.upsert(Worker { parent: Some("a".into()), ..worker("b", WorkerKind::Agent, WorkerStatus::Running) });
    assert!(workers.depth(&"a".into()) <= 2);
    assert_eq!(workers.children(&"a".into()).count(), 1);
}

#[test]
fn only_same_operation_and_generation_replace_a_lost_placeholder() {
    let old = Worker { operation: Some("c2/t/op/tmp".into()), ..worker("tmp", WorkerKind::Agent, WorkerStatus::Lost) };
    let actual = Worker { id: "agent".into(), status: WorkerStatus::Completed, ..old.clone() };
    let retry = Worker { run: 2, id: "retry".into(), ..actual.clone() };
    let other = Worker { id: "another".into(), operation: Some("c2/t/op/other".into()), ..actual.clone() };
    let mut list = Workers::restore(vec![old.clone(), retry, other]);
    list.reconcile_placeholders();
    assert_eq!(list.all().len(), 3);
    let mut restored = list.clone();
    restored.entries.push(actual.clone());
    restored.reconcile_placeholders();
    assert!(list.upsert(actual));
    assert!(!list.upsert(old));
    assert_eq!(list, restored);
    assert_eq!(list.all().len(), 3);
}
