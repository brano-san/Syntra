use super::*;

fn key(name: &str) -> NativeId {
    name.into()
}

fn operation(kind: OperationKind, title: &str) -> Operation {
    Operation { kind, title: title.into(), input: None, cwd: None, paths: Vec::new(), background: false }
}

fn done(status: OperationStatus) -> OperationResult {
    OperationResult { status, exit_code: Some(0), duration_ms: Some(5), output: None, changes: Vec::new(), error: None }
}

fn change(path: &str, added: u32, removed: u32) -> FileChange {
    FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added, removed, diff: None }
}

fn shape(transcript: &Transcript) -> String {
    transcript
        .tail()
        .iter()
        .map(|block| match &block.body {
            Body::User { .. } => "U".to_owned(),
            Body::Assistant { .. } => "A".to_owned(),
            Body::Work(group) => format!("W{}", group.operations.len()),
            Body::Plan { .. } => "P".to_owned(),
            Body::Approval { .. } => "?".to_owned(),
            Body::Image { .. } => "I".to_owned(),
            Body::Notice { .. } => "N".to_owned(),
            Body::Boundary { .. } => "B".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn group(transcript: &Transcript, id: u32) -> &WorkGroup {
    match &transcript.block(BlockId(id)).unwrap().body {
        Body::Work(group) => group,
        other => panic!("{other:?}"),
    }
}

#[test]
fn operations_between_messages_share_one_row() {
    let mut t = Transcript::default();
    t.text_delta(1, &key("m1"), "Looking.");
    for name in ["a", "b", "c"] {
        t.operation_started(2, &key(name), operation(OperationKind::Command, name));
        t.operation_finished(3, &key(name), done(OperationStatus::Succeeded));
    }
    t.text_finished(4, &key("m2"), "Found it.");
    t.operation_started(5, &key("d"), operation(OperationKind::Edit, "d"));
    assert_eq!(shape(&t), "A W3 A W1");
}

#[test]
fn late_completion_updates_its_own_row() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("slow"), operation(OperationKind::Command, "slow"));
    t.text_finished(2, &key("m"), "Meanwhile");
    t.operation_started(3, &key("fast"), operation(OperationKind::Command, "fast"));
    let touched = t.operation_finished(9, &key("slow"), done(OperationStatus::Failed));
    assert_eq!(touched.blocks.as_slice(), [BlockId(0)]);
    assert_eq!(shape(&t), "W1 A W1");
    assert_eq!(group(&t, 0).summary().failed, 1);
    assert_eq!(group(&t, 2).summary().active, Some(0));
}

#[test]
fn duplicates_and_reordering_count_once() {
    let mut t = Transcript::default();
    t.operation_finished(1, &key("x"), done(OperationStatus::Succeeded));
    assert!(t.is_empty());
    for _ in 0..3 {
        t.operation_started(2, &key("x"), operation(OperationKind::Command, "x"));
        t.operation_finished(3, &key("x"), done(OperationStatus::Failed));
    }
    let summary = group(&t, 0).summary();
    assert_eq!((summary.parts.as_slice(), summary.failed), ([SummaryPart { kind: OperationKind::Command, count: 1, running: false }].as_slice(), 0));
}

#[test]
fn blank_text_is_not_an_anchor() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("a"), operation(OperationKind::Read, "a"));
    t.text_delta(2, &key("m"), "\n");
    t.text_finished(3, &key("m"), "\n");
    t.reasoning(3, &key("r"), "thinking".into());
    t.operation_started(4, &key("b"), operation(OperationKind::Read, "b"));
    assert_eq!(shape(&t), "W2");
    t.text_delta(5, &key("n"), "  ");
    t.text_delta(5, &key("n"), "real");
    assert_eq!(shape(&t), "W2 A");
    assert!(matches!(&t.tail()[1].body, Body::Assistant { text, .. } if text == "  real"));
}

#[test]
fn final_text_replaces_deltas_and_later_deltas_are_ignored() {
    let mut t = Transcript::default();
    t.text_delta(1, &key("m"), "Hel");
    t.text_finished(2, &key("m"), "Hello");
    assert!(t.text_delta(3, &key("m"), "lo").blocks.is_empty());
    assert!(t.text_finished(3, &key("m"), "Hello").blocks.is_empty());
    assert!(matches!(&t.tail()[0].body, Body::Assistant { text, complete: true, .. } if text == "Hello"));
}

#[test]
fn plan_does_not_split_work_and_updates_in_place() {
    let mut t = Transcript::default();
    let step = |status| vec![PlanStep { text: "one".into(), status }];
    t.operation_started(1, &key("a"), operation(OperationKind::Command, "a"));
    t.plan(2, key("p"), step(PlanStatus::Active));
    t.operation_started(3, &key("b"), operation(OperationKind::Command, "b"));
    t.plan(4, key("p2"), step(PlanStatus::Done));
    assert_eq!(shape(&t), "W2 P");
    t.begin_turn();
    t.plan(5, key("p3"), step(PlanStatus::Pending));
    assert_eq!(shape(&t), "W2 P P");
}

#[test]
fn edits_count_unique_files_and_latest_kind_is_last() {
    let mut t = Transcript::default();
    for (name, path) in [("e1", "a.rs"), ("e2", "a.rs"), ("e3", "b.rs")] {
        t.operation_started(1, &key(name), operation(OperationKind::Edit, name));
        t.operation_finished(2, &key(name), OperationResult { changes: vec![change(path, 7, 1)], ..done(OperationStatus::Succeeded) });
        if name == "e1" {
            t.operation_started(1, &key("c"), operation(OperationKind::Command, "test"));
        }
    }
    let summary = group(&t, 0).summary();
    let parts: Vec<_> = summary.parts.iter().map(|p| (p.kind, p.count, p.running)).collect();
    assert_eq!(parts, [(OperationKind::Command, 1, true), (OperationKind::Edit, 2, false)]);
    assert_eq!((summary.added, summary.removed), (21, 3));
}

#[test]
fn disconnect_leaves_unknown_not_success() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("a"), operation(OperationKind::Command, "a"));
    t.operation_started(1, &key("bg"), Operation { background: true, ..operation(OperationKind::Command, "bg") });
    t.settle(OperationStatus::Cancelled, None);
    assert_eq!(group(&t, 0).operations.iter().map(|r| r.result.status).collect::<Vec<_>>(), [OperationStatus::Cancelled, OperationStatus::Running]);
    t.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
    assert_eq!(group(&t, 0).operations[1].result.status, OperationStatus::Unknown);
}

#[test]
fn sealing_keeps_ids_and_reports_the_evicted_owner() {
    let mut t = Transcript::default();
    for n in 0..10 {
        t.operation_started(n, &key(&format!("op{n}")), operation(OperationKind::Command, "x"));
        if n != 3 {
            t.operation_finished(n, &key(&format!("op{n}")), done(OperationStatus::Succeeded));
        }
        t.text_finished(n, &key(&format!("m{n}")), "text");
    }
    let sealed = t.seal(2);
    assert_eq!(sealed.len(), 6);
    assert_eq!((t.len(), t.first_in_memory()), (20, BlockId(6)));
    let late = AgentEvent::OperationFinished { key: key("op1"), scope: Scope::Foreground, result: done(OperationStatus::Failed) };
    assert_eq!(t.evicted_owner(&late), Some(BlockId(2)));
    assert!(t.restore(sealed.into_iter().next_back().unwrap()));
    assert_eq!(t.first_in_memory(), BlockId(5));
}

#[test]
fn output_tail_is_bounded_on_character_boundaries() {
    let mut tail = OutputTail::default();
    let chunk = "ж".repeat(50_000);
    for _ in 0..20 {
        tail.push(&chunk);
    }
    assert!(tail.text.len() <= OUTPUT_TAIL_LIMIT * 2);
    assert_eq!(tail.dropped as usize + tail.text.len(), 20 * chunk.len());
}
