use super::*;

fn key(name: &str) -> NativeId {
    name.into()
}

#[test]
fn superseding_evicted_content_emits_a_new_empty_snapshot_for_the_current_turn_only() {
    let mut transcript = Transcript::default();
    transcript.text_finished(1, &key("old"), "earlier");
    transcript.begin_turn();
    transcript.text_finished(2, &key("stale"), "superseded");
    transcript.take_patches();
    transcript.evict(0, 0);
    transcript.supersede(&key("old"));
    transcript.supersede(&key("stale"));
    let patches = transcript.take_patches();
    assert!(matches!(&patches[..], [Patch::Put { block, meta }] if block.id == BlockId(1) && block.revision == 1 && meta.bytes == 0));
}

fn operation(kind: OperationKind, title: &str) -> Operation {
    Operation { invocation: None, kind, title: title.into(), input: None, cwd: None, paths: Vec::new(), background: false }
}

fn done(status: OperationStatus) -> OperationResult {
    OperationResult { streams: None, status, exit_code: Some(0), duration_ms: Some(5), output: None, changes: Vec::new(), error: None }
}

fn change(path: &str, added: u32, removed: u32) -> FileChange {
    FileChange { path: path.into(), moved_to: None, kind: ChangeKind::Modify, added, removed, diff: None }
}

fn shape(transcript: &Transcript) -> String {
    transcript
        .live()
        .map(|block| match &block.body {
            Body::User { .. } => "U".to_owned(),
            Body::Assistant { .. } => "A".to_owned(),
            Body::Work(group) => format!("W{}", group.operations.len()),
            Body::Plan { .. } => "P".to_owned(),
            Body::Approval { .. } => "?".to_owned(),
            Body::Image { .. } => "I".to_owned(),
            Body::Notice { .. } | Body::Cybersecurity { .. } => "N".to_owned(),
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
fn reply_metadata_counts_each_successful_file_and_command_once_after_replay() {
    let mut t = Transcript::default();
    t.begin_turn();
    t.turn_cwd("/work");
    t.text_finished(2, &key("mid"), "progress");
    for (name, path) in [("edit1", "src/lib.rs"), ("edit2", "/work/src/lib.rs"), ("edit3", "src/main.rs")] {
        t.operation_started(3, &key(name), operation(OperationKind::Edit, "edit"));
        let mut result = done(OperationStatus::Succeeded);
        result.changes.push(change(path, 2, 1));
        t.operation_finished(4, &key(name), result.clone());
        t.operation_finished(4, &key(name), result);
    }
    for _ in 0..2 {
        t.operation_started(5, &key("test"), operation(OperationKind::Command, "cargo test"));
        t.operation_finished(6, &key("test"), done(OperationStatus::Failed));
    }
    t.text_finished(7, &key("reply"), "done");
    t.close_turn();
    let summary = t.turn_summary(72000, TurnSummary { started_ms: 1, ended_ms: 72001, ..Default::default() });
    t.finish_reply(0, 72000, summary);
    t.begin_turn();
    assert!(matches!(&t.block(BlockId(0)).unwrap().body, Body::Assistant { summary: None, .. }));
    assert!(matches!(&t.block(BlockId(2)).unwrap().body,Body::Assistant{summary:Some(stats),duration_ms:Some(72000),..} if stats.files==Some(2) && stats.added==6 && stats.removed==3 && stats.commands==1 && stats.failed==1));
}

#[test]
fn metrics_merge_parallel_tools_and_ignore_duplicate_images_and_results() {
    let mut t = Transcript::default();
    t.begin_turn();
    t.turn_cwd("/repo");
    for (at, id, path) in [(5, "a", "file.txt"), (12, "b", "/repo/file.txt")] {
        let mut read = operation(OperationKind::Read, "file");
        read.paths.push(path.into());
        t.operation_started(at, &key(id), read);
    }
    for (at, id) in [(21, "a"), (23, "a"), (25, "b")] {
        t.operation_finished(at, &key(id), done(OperationStatus::Succeeded));
    }
    for at in 31..33 {
        t.viewed(at, key("shot"), ImageSource::Path("example.png".into()), String::new(), None);
    }
    let s = t.turn_summary(45, TurnSummary::default());
    assert_eq!((s.tool_ms, s.reads, s.images, s.tools), (Some(20), Some(1), Some(1), Some(2)));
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
fn commands_stay_ordered_across_folders_failures_approvals_and_turns() {
    let mut t = Transcript::default();
    let run = |t: &mut Transcript, name: &str, cwd: &str, status| {
        t.operation_started(1, &key(name), Operation { cwd: Some(cwd.into()), ..operation(OperationKind::Command, name) });
        t.operation_finished(2, &key(name), done(status));
    };
    run(&mut t, "a", "/a", OperationStatus::Succeeded);
    run(&mut t, "b", "/a", OperationStatus::Failed);
    run(&mut t, "c", "/a", OperationStatus::Succeeded);
    run(&mut t, "d", "/b", OperationStatus::Succeeded);
    let request = ApprovalRequest { id: ApprovalId { connection: crate::ids::ConnectionId(1), serial: 1 }, operation: None, blocking: true, subject: ApprovalSubject::Questions(Vec::new()), reason: None, options: Vec::new() };
    t.approval(3, request, None);
    run(&mut t, "e", "/b", OperationStatus::Succeeded);
    t.begin_turn();
    run(&mut t, "f", "/b", OperationStatus::Succeeded);
    assert_eq!(shape(&t), "W4 ? W1 W1");
    assert_eq!(group(&t, 0).summary().failed, 1);
}

#[test]
fn late_completion_updates_its_own_row() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("slow"), operation(OperationKind::Command, "slow"));
    t.text_finished(2, &key("m"), "Meanwhile");
    t.operation_started(3, &key("fast"), operation(OperationKind::Command, "fast"));
    t.take_patches();
    t.operation_finished(9, &key("slow"), done(OperationStatus::Failed));
    assert_eq!(t.take_patches().iter().map(Patch::block).collect::<Vec<_>>(), [BlockId(0)]);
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
    assert!(matches!(&t.block(BlockId(1)).unwrap().body, Body::Assistant { text, .. } if text == "  real"));
}

#[test]
fn final_text_replaces_deltas_and_later_deltas_are_ignored() {
    let mut t = Transcript::default();
    t.text_delta(1, &key("m"), "Hel");
    t.text_finished(2, &key("m"), "Hello");
    t.take_patches();
    t.text_delta(3, &key("m"), "lo");
    t.text_finished(3, &key("m"), "Hello");
    assert!(!t.is_dirty());
    assert!(matches!(&t.block(BlockId(0)).unwrap().body, Body::Assistant { text, complete: true, .. } if text == "Hello"));
}

#[test]
fn plan_retains_its_place_between_activities_and_updates_in_place() {
    let mut t = Transcript::default();
    let step = |status| vec![PlanStep { text: "one".into(), status }];
    t.operation_started(1, &key("a"), operation(OperationKind::Command, "a"));
    t.plan(2, key("p"), step(PlanStatus::Active));
    t.operation_started(3, &key("b"), operation(OperationKind::Command, "b"));
    t.plan(4, key("p2"), step(PlanStatus::Done));
    assert_eq!(shape(&t), "W1 P W1");
    t.begin_turn();
    t.plan(5, key("p3"), step(PlanStatus::Pending));
    assert_eq!(shape(&t), "W1 P W1 P");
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
fn output_tail_is_bounded_on_character_boundaries() {
    let mut tail = OutputTail::default();
    let chunk = "ж".repeat(50_000);
    for _ in 0..20 {
        tail.push(&chunk);
    }
    assert!(tail.text.len() <= OUTPUT_TAIL_LIMIT * 2);
    assert_eq!(tail.dropped as usize + tail.text.len(), 20 * chunk.len());
}

#[test]
fn output_rolls_in_place_preserving_utf8_and_the_capacity_limit() {
    let mut tail = OutputTail::default();
    let mut full = "界".repeat(25_000);
    tail.push(&full);
    let next = "🦀".repeat(10_000);
    tail.push(&next);
    full.push_str(&next);
    assert!(tail.text.capacity() <= OUTPUT_TAIL_LIMIT * 2);
    let storage = tail.text.as_ptr();
    for chunk in ["💻".repeat(21_000), "a".repeat(40_000), "я".repeat(180_000), "b".repeat(70_000)] {
        full.push_str(&chunk);
        tail.push(&chunk);
        let start = (full.len() / OUTPUT_TAIL_LIMIT - 1) * OUTPUT_TAIL_LIMIT;
        assert_eq!(tail.text, &full[full.ceil_char_boundary(start)..]);
        assert_eq!(tail.end(), full.len() as u64);
        assert_eq!(tail.text.as_ptr(), storage);
    }
}

#[test]
fn eviction_skips_a_long_background_operation_and_ignores_repeats() {
    let mut t = Transcript::default();
    t.operation_started(0, &key("server"), Operation { background: true, ..operation(OperationKind::Command, "server") });
    for n in 0..10 {
        t.text_finished(n, &key(&format!("m{n}")), "text");
        t.operation_started(n, &key(&format!("op{n}")), operation(OperationKind::Command, "x"));
        t.operation_finished(n, &key(&format!("op{n}")), done(OperationStatus::Succeeded));
    }
    t.evict(2, usize::MAX);
    assert_eq!(t.live().count(), 21, "nothing leaves before it was handed over");
    t.take_patches();
    t.evict(2, usize::MAX);
    assert_eq!(t.live().map(|b| b.id.0).collect::<Vec<_>>(), [0, 19, 20]);
    t.text_finished(20, &key("m1"), "text");
    t.operation_started(20, &key("op1"), operation(OperationKind::Command, "x"));
    assert_eq!((t.len(), t.is_dirty()), (21, false));
    t.operation_output(&key("server"), "ready\n");
    t.operation_finished(30, &key("server"), done(OperationStatus::Failed));
    assert_eq!(group(&t, 0).operations[0].result.status, OperationStatus::Failed);
}

#[test]
fn many_deltas_become_one_patch_with_the_right_offset() {
    let mut t = Transcript::default();
    t.text_delta(1, &key("m"), "При");
    t.operation_started(1, &key("c"), operation(OperationKind::Command, "c"));
    t.take_patches();
    for part in ["вет", ", ", "мир"] {
        t.text_delta(2, &key("m"), part);
        t.operation_output(&key("c"), part);
    }
    let patches = t.take_patches();
    assert_eq!(patches, [Patch::AppendText { block: BlockId(0), revision: 3, at: 6, text: "вет, мир".into(), lines: 0 }, Patch::Output { block: BlockId(1), index: 0, operation: key("c"), generation: 0, at: 0, text: "вет, мир".into() },]);
    assert!(t.take_patches().is_empty());
}

#[test]
fn a_proposal_and_the_steps_share_the_plan_block() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("a"), operation(OperationKind::Read, "a"));
    t.plan_proposed(2, key("p"), "First read, then write".into());
    t.plan(3, key("p"), vec![PlanStep { text: "read".into(), status: PlanStatus::Active }]);
    t.operation_started(4, &key("b"), operation(OperationKind::Read, "b"));
    assert_eq!(shape(&t), "W1 P W1");
    assert!(matches!(&t.block(BlockId(1)).unwrap().body, Body::Plan { steps, proposal: Some(_), .. } if steps.len() == 1));
}

#[test]
fn delivery_only_moves_forward() {
    let mut t = Transcript::default();
    t.user_message(1, key("u"), "hi".into(), Vec::new(), false, Delivery::Queued);
    t.delivered(&key("u"), Delivery::Sent);
    t.delivered(&key("u"), Delivery::Accepted);
    t.delivered(&key("u"), Delivery::Sent);
    t.settle(OperationStatus::Unknown, Some(OperationStatus::Unknown));
    assert!(matches!(t.block(BlockId(0)).unwrap().body, Body::User { delivery: Delivery::Accepted, .. }));
}

fn outputs(patches: &[Patch]) -> Vec<(u32, u64, usize)> {
    patches.iter().filter_map(|patch| if let Patch::Output { generation, at, text, .. } = patch { Some((*generation, *at, text.len())) } else { None }).collect()
}

#[test]
fn every_output_byte_is_handed_over_before_the_tail_is_cut() {
    let mut t = Transcript::default();
    t.operation_started(1, &key("c"), operation(OperationKind::Command, "c"));
    for _ in 0..16 {
        t.operation_output(&key("c"), &"a".repeat(64 << 10));
    }
    assert_eq!(t.spooled_bytes(), 1 << 20);
    t.operation_finished(2, &key("c"), done(OperationStatus::Succeeded));
    assert_eq!(outputs(&t.take_patches()), [(0, 0, 1 << 20)]);
    assert_eq!(t.spooled_bytes(), 0);
    let tail = &group(&t, 0).operations[0].output;
    assert_eq!((tail.end(), tail.text.len()), (1 << 20, FINISHED_TAIL_LIMIT));
}

#[test]
fn a_differing_final_output_starts_a_new_generation() {
    let mut t = Transcript::default();
    for (name, full, expected) in [("same", "one two", vec![]), ("other", "one", vec![(1, 0, 3)]), ("empty", "", vec![(1, 0, 0)])] {
        t.operation_started(1, &key(name), operation(OperationKind::Command, name));
        t.operation_output(&key(name), "one two");
        t.take_patches();
        t.operation_finished(2, &key(name), OperationResult { output: Some(full.into()), ..done(OperationStatus::Succeeded) });
        assert_eq!(outputs(&t.take_patches()), expected, "{name}");
    }
}

#[test]
fn a_result_that_came_first_keeps_its_output() {
    let mut t = Transcript::default();
    t.operation_finished(1, &key("c"), OperationResult { output: Some("whole".into()), ..done(OperationStatus::Succeeded) });
    t.operation_started(2, &key("c"), operation(OperationKind::Command, "c"));
    assert_eq!(outputs(&t.take_patches()), [(1, 0, 5)]);
    assert_eq!(group(&t, 0).operations[0].output.text, "whole");
}

#[test]
fn an_empty_final_text_replaces_the_draft_and_closing_keeps_it() {
    let mut t = Transcript::default();
    t.text_delta(1, &key("a"), "draft");
    t.text_delta(1, &key("b"), "kept");
    t.text_finished(2, &key("a"), "");
    t.text_closed(&key("b"));
    let texts: Vec<_> = t.live().map(|block| if let Body::Assistant { text, complete: true, .. } = &block.body { text.as_str() } else { panic!() }).collect();
    assert_eq!(texts, ["", "kept"]);
}

#[test]
fn the_plan_of_a_long_turn_stays_one_block() {
    let mut t = Transcript::default();
    let step = |status| vec![PlanStep { text: "one".into(), status }];
    t.plan(1, key("p"), step(PlanStatus::Active));
    for n in 0..100 {
        t.text_finished(2, &key(&format!("m{n}")), "text");
        t.take_patches();
        t.evict(4, usize::MAX);
    }
    t.plan(3, key("p"), step(PlanStatus::Done));
    assert_eq!(t.len(), 101);
}

#[test]
fn activity_boundaries_and_path_only_edits() {
    let mut t = Transcript::default();
    for (id, path) in [("edit-a", "one"), ("edit-b", "two"), ("edit-c", "one")] {
        let mut op = operation(OperationKind::Edit, "edit");
        op.paths = vec![path.into()];
        t.operation_started(1, &key(id), op);
        t.operation_finished(2, &key(id), done(OperationStatus::Succeeded));
    }
    assert_eq!(group(&t, 0).summary().parts[0].count, 2);
    t.begin_turn();
    t.operation_started(3, &key("bad"), operation(OperationKind::Command, "test"));
    t.operation_finished(4, &key("bad"), done(OperationStatus::Failed));
    t.operation_started(5, &key("next"), operation(OperationKind::Command, "test"));
    for id in ["one", "one", "two"] {
        t.viewed(6, key(id), ImageSource::Path(id.into()), id.into(), None);
    }
    t.text_finished(7, &key("message"), "Checked.");
    assert_eq!(shape(&t), "W3 W2 A");
    assert_eq!(group(&t, 1).images.len(), 2);
    assert_eq!(group(&t, 1).images[1].key, key("two"));
    assert_eq!(group(&t, 1).order, [WorkItem::Operation, WorkItem::Operation, WorkItem::Image, WorkItem::Image]);
}

#[test]
fn interrupted_reply_replaces_the_partial_block_once_and_skips_finished_text() {
    let mut t = Transcript::resume(BlockId(7));
    for (id, complete) in [(5, true), (6, false)] {
        let key = key(&format!("oc:ses_a:msg_a:prt_{id}"));
        t.index_interrupted_reply(&crate::records::OpenCodeReply { key: key.clone(), block: BlockId(id), at_ms: 9, revision: 2, complete });
        t.text_finished(42, &key, "restored");
        t.text_finished(43, &key, "restored");
    }
    let changes = t.take_patches();
    assert!(matches!(&changes[..],[Patch::Put{block,..}] if block.id==BlockId(6) && block.revision==3 && block.at_ms==9));
    assert_eq!(t.next, 7);
}
