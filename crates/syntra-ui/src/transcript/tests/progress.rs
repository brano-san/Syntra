use super::*;

fn running() -> Test {
    let mut group = group(1);
    let command = Arc::make_mut(&mut group.operations[0]);
    command.result = OperationResult::running();
    command.operation.invocation = Some(Invocation::CommandLine);
    let mut test = Test::new(vec![block(0, Body::Work(group))]);
    test.status.turn = Some(syntra_core::session::Turn { id: "turn".into(), origin: TurnOrigin::Unknown, started_ms: 0, interrupting: false });
    test
}

fn status(test: &Test) -> &Node {
    test.view.interact.nodes.iter().find(|n| n.role == Role::Status).unwrap()
}

fn color(test: &Test) -> u32 {
    let row = status(test).bounds;
    test.gfx.dl.instances.iter().find(|i| i.rect[0] == row.x && i.rect[2] == 6. && i.rect[1] > row.y && i.rect[1] < row.bottom()).unwrap().color
}

#[test]
fn long_turns_and_commands_use_localized_hours_minutes_and_seconds() {
    for (ms, ru, en) in [(59_999, "59 с", "59s"), (60_000, "1 мин", "1m"), (1_897_000, "31 мин 37 с", "31m 37s"), (3_600_000, "1 ч", "1h"), (7_507_000, "2 ч 5 мин", "2h 5m"), (97200000, "1 д 3 ч", "1d 3h"), (2342000, "39 мин 2 с", "39m 2s")] {
        for (russian, clock) in [(true, ru), (false, en)] {
            let mut active = running();
            active.ru = russian;
            active.render_at(1., true, ms, false, &[]);
            assert!(status(&active).name.contains(clock));
            let mut completed = group(1);
            let command = Arc::make_mut(&mut completed.operations[0]);
            command.operation.invocation = Some(Invocation::CommandLine);
            command.result.duration_ms = Some(ms as u64);
            let reply = Body::Assistant { key: "answer".into(), text: "OK".into(), complete: true, summary: None, duration_ms: Some(ms as u64) };
            let mut end = Test::new(vec![block(0, Body::Work(completed)), block(1, reply)]);
            end.ru = russian;
            end.frame();
            let label = if russian { "Время работы" } else { "Worked for" };
            assert!(end.contains(&format!("{label} {clock}")));
            if ms >= 60_000 {
                assert!(end.view.interact.nodes.iter().any(|n| n.role == Role::ToggleButton && n.name.contains(clock)));
            }
        }
    }
}

#[test]
fn a_recent_tool_failure_keeps_the_active_turn_indicator_neutral() {
    let mut work = group(1);
    Arc::make_mut(&mut work.operations[0]).result.status = OperationStatus::Failed;
    let mut test = Test::new(vec![block(0, Body::Work(work))]);
    test.status.turn = Some(syntra_core::session::Turn { id: "turn".into(), origin: TurnOrigin::Unknown, started_ms: 0, interrupting: false });
    test.render_at(1., true, 600, false, &[]);
    assert!(status(&test).name.contains("Action failed"));
    assert_eq!(color(&test), DARK.secondary.0);
}

#[test]
fn pulse_tracks_elapsed_time_and_activity_survives_output_and_approval() {
    let mut t = running();
    let start = Instant::now();
    for (ms, expected) in [(0, 255), (400, 166), (800, 77), (1200, 166), (1600, 255)] {
        let (_, next) = t.render_time(1., true, 12_000 + ms, true, &[], start + Duration::from_millis(ms as u64));
        assert_eq!(next, Some(Duration::ZERO));
        assert_eq!(status(&t).name, format!("Working · {}s · Running a command", 12 + ms / 1000));
        assert_eq!(color(&t) & 0x00ff_ffff, DARK.blue.0 & 0x00ff_ffff);
        assert!(((color(&t) >> 24) as i32 - expected).abs() <= 1);
    }
    let row = status(&t).bounds;
    t.view.sync(Applied::Output { block: BlockId(0), index: 0 }, &t.doc);
    t.status.approvals.push(syntra_core::session::PendingApproval { request: pending(), block: BlockId(1), answered: false, worker: None });
    t.ru = true;
    let (_, next) = t.render_at(1., true, 65_200, false, &[]);
    assert_eq!(status(&t).name, "Работаю · 1 мин 5 с · Жду разрешения");
    assert_eq!(color(&t), DARK.amber.0);
    assert_eq!(status(&t).bounds, row);
    assert_eq!(next, Some(Duration::from_millis(800)));
    t.status.approvals.clear();
    t.status.turn.as_mut().unwrap().interrupting = true;
    t.render_at(1., true, 65_210, false, &[]);
    assert_eq!(color(&t), DARK.neutral.0);
    assert!(t.contains("Останавливаю работу"));
}

#[test]
fn short_operations_do_not_flash_and_folding_is_anchored() {
    let mut t = running();
    let start = Instant::now();
    let render = |t: &mut Test, ms: u64| t.render_time(1., true, ms as i64, true, &[], start + Duration::from_millis(ms));
    render(&mut t, 0);
    let update = |t: &mut Test, kind, revision| {
        let mut group = group(1);
        let op = Arc::make_mut(&mut group.operations[0]);
        op.operation.kind = kind;
        op.result = OperationResult::running();
        let mut b = block(0, Body::Work(group));
        Arc::make_mut(&mut b).revision = revision;
        let change = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
        t.view.sync(change, &t.doc);
    };
    update(&mut t, OperationKind::Read, 2);
    render(&mut t, 50);
    update(&mut t, OperationKind::Search, 3);
    render(&mut t, 150);
    assert!(status(&t).name.contains("Running a command"));
    render(&mut t, 380);
    assert!(status(&t).name.contains("Searching files"));
    let mut t = running();
    t.frame();
    let header = t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Expand(_))).unwrap().rect;
    t.click(header.x + 2., header.y + 2., 1);
    let (_, start) = t.view.interact.disclosure.unwrap();
    let mut previous = 0.;
    for ms in [0, 40, 90, 160] {
        t.render_time(1., true, ms as i64, true, &[], start + Duration::from_millis(ms));
        let height = t.view.heights.height(0);
        assert!(height > previous);
        previous = height;
        assert_eq!(t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Expand(_))).unwrap().rect, header);
    }
    t.click(header.x + 2., header.y + 2., 1);
    t.frame();
    assert!(!t.contains("running tests"));
}

#[test]
fn claude_streams_have_independent_copy_ranges_and_unmodified_command() {
    let mut group = group(1);
    let op = Arc::make_mut(&mut group.operations[0]);
    op.operation.invocation = Some(Invocation::Bash);
    op.operation.input = Some(r#"{"command":"bash -lc 'echo hello && test -f foo'","description":"check"}"#.into());
    op.output.text = "output\nwarning".into();
    op.result.streams = Some(CommandStreams { stdout_end: 6, stderr_start: 7 });
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.frame();
    assert!(t.contains("Ran echo hello && test -f foo") && t.contains("stdout") && t.contains("stderr"));
    let buttons: Vec<_> = t.view.interact.hits.iter().filter_map(|h| matches!(h.action, Action::Copy(..)).then_some(h.id)).collect();
    let output: Vec<_> = buttons.into_iter().map(|id| t.event(Event::A11yInvoke(id)).clipboard.unwrap()).collect();
    assert_eq!(output, ["bash -lc 'echo hello && test -f foo'", "output", "warning"]);
}

#[test]
fn nested_ambiguous_commands_keep_the_original_and_precise_duration_in_details() {
    let mut group = group(1);
    let op = Arc::make_mut(&mut group.operations[0]);
    let raw = "wsl --exec bash -c 'echo ok' arg\nnext";
    op.operation.invocation = Some(Invocation::CommandLine);
    op.operation.title = "short".into();
    op.operation.input = Some(raw.into());
    op.result.duration_ms = Some(7_507_213);
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    for (russian, clock) in [(true, "2 ч 5 мин (7507213 мс)"), (false, "2h 5m (7507213 ms)")] {
        t.ru = russian;
        t.frame();
        assert!(t.contains("wsl --exec bash -c 'echo ok' arg ↵ next"));
        assert!(t.contains(clock));
        let id = t.action(|a| matches!(a, Action::Copy(..)));
        assert_eq!(t.event(Event::A11yInvoke(id)).clipboard.unwrap(), raw);
    }
}
