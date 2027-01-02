use super::*;
use syntra_core::transcript::{AgentActivity, ViewedImage};
use syntra_core::records::ActivityDetail;
use syntra_core::transcript::WorkItem;

fn mixed() -> WorkGroup {
    let mut group = group(8);
    for (i, op) in group.operations.iter_mut().enumerate() {
        let r = Arc::make_mut(op);
        r.operation.invocation = Some(Invocation::CommandLine);
        r.operation.input = Some(format!("sh -c 'echo {i}'").into());
        r.operation.title = format!("echo {i}");
        if i == 2 {
            r.result.status = OperationStatus::Failed;
            r.result.exit_code = Some(1);
        } else if (4..7).contains(&i) {
            let path = ["src/lib.rs", "/work/src/lib.rs", "src/main.rs"][i - 4];
            r.operation.kind = OperationKind::Edit;
            r.operation.input = None;
            r.operation.invocation = None;
            r.result.changes.push(FileChange { path: path.into(), kind: ChangeKind::Modify, moved_to: None, added: if i == 4 { 2 } else { 3 }, removed: u32::from(i != 4), diff: Some("@@ -1 +1 @@\n-old\n+new".into()) });
        } else if i == 7 {
            r.result = OperationResult::running();
            r.started_ms = 25;
        }
        group.order.push(WorkItem::Operation);
        if i < 2 {
            let name = format!("plot-{i}.png");
            group.images.push(ViewedImage { at_ms: 0, key: name.clone().into(), image: ImageSource::Path(name.clone()), alt: name, operation: None });
            group.order.push(WorkItem::Image);
        }
    }
    group
}

fn toggles(test: &Test) -> Vec<&str> {
    test.view.interact.nodes.iter().filter(|n| n.role == Role::ToggleButton && n.focusable).map(|n| n.name.as_str()).collect()
}

#[test]
fn timeline_modes_preserve_history_live_command_and_reading_anchor() {
    let original = block(0, Body::Work(mixed()));
    let mut test = Test::new(vec![original.clone(), prose(1, &"The same response. ".repeat(512))]);
    test.area = Rect::new(0., 0., 960., 430.);
    test.ru = true;
    test.view.reveal(BlockId(0));
    for (mode, count) in [(ActivityDetail::Compact, 2), (ActivityDetail::Standard, 4), (ActivityDetail::Detailed, 10)] {
        test.detail = mode;
        test.render_at(1., true, 7507025, false, &[]);
        let names = toggles(&test);
        assert_eq!(names.len(), count, "{names:?}");
        assert!(names.last().unwrap().starts_with("Выполняет echo 7 · 2 ч 5 мин"), "{names:?}");
        match mode {
            ActivityDetail::Compact => assert_eq!(names[0], "Выполнил 4 команды · Просмотрел 2 изображения · Изменил 2 файла +8 −2"),
            ActivityDetail::Standard => assert_eq!(&names[..3], ["Выполнил 4 команды", "Просмотрел 2 изображения", "Изменил 2 файла +8 −2"]),
            ActivityDetail::Detailed => {
                for (i, needle) in ["echo 0", "plot-0.png", "echo 1", "plot-1.png", "Выполнил echo 2", "echo 3", "src/lib.rs", "src/lib.rs", "src/main.rs"].iter().enumerate() {
                    assert!(names[i].contains(needle), "{names:?}");
                }
            }
        }
        assert_eq!(test.doc.block(BlockId(0)), Some(&original));
    }
    test.view.reveal(BlockId(1));
    test.frame();
    replay_scroll(&mut test, -1., true);
    test.frame();
    let anchor = test.view.state.scroll;
    assert!(matches!(anchor, Scroll::Reading { at: TextPosition { block: BlockId(1), .. }, .. }));
    let first = test.view.interact.texts.iter().find(|t| t.block == BlockId(1)).unwrap().rect;
    for mode in [ActivityDetail::Compact, ActivityDetail::Standard, ActivityDetail::Detailed] {
        test.detail = mode;
        test.frame();
        assert_eq!(test.view.state.scroll, anchor);
        assert_eq!(test.view.interact.texts.iter().find(|t| t.block == BlockId(1)).unwrap().rect, first);
    }
}

#[test]
fn collapsing_a_tall_list_keeps_the_current_operation_as_the_reading_anchor() {
    let mut test = Test::new(vec![block(0, Body::Work(group(50))), prose(1, &"Additional content ".repeat(100))]);
    test.detail = ActivityDetail::Detailed;
    test.view.reveal(BlockId(0));
    test.frame();
    replay_scroll(&mut test, -2.25, true);
    test.frame();
    let current = test.view.state.scroll;
    let top = test.view.scroll.top;
    assert!(matches!(current, Scroll::Reading { at: TextPosition { block: BlockId(0), leaf: Leaf::Operation { index: 5, .. }, .. }, .. }), "{current:?}");
    test.detail = ActivityDetail::Compact;
    test.frame();
    assert_eq!(current, test.view.state.scroll);
    assert!(test.contains("Ran 50 commands"));
    test.detail = ActivityDetail::Detailed;
    test.frame();
    assert_eq!(current, test.view.state.scroll);
    assert_eq!(test.view.scroll.top, top);
}

#[test]
fn compact_summary_keeps_git_counts_and_a_reachable_target_on_narrow_panes() {
    let mut test = Test::new(vec![block(0, Body::Work(mixed()))]);
    test.detail = ActivityDetail::Compact;
    test.ru = true;
    for (width, scale) in [(190., 1.), (385., 1.5), (490., 2.)] {
        test.area.w = width;
        test.render_at(scale, true, 1_000, false, &[]);
        let summary = test.view.interact.nodes.iter().find(|n| n.role == Role::ToggleButton && n.name.ends_with("+8 −2")).unwrap();
        let removed = test.view.interact.nodes.iter().find(|n| n.role == Role::Text && n.name == "−2").unwrap();
        assert!(summary.focusable && summary.bounds.h <= 52. * scale);
        assert!(removed.bounds.right() <= summary.bounds.right());
        assert!(!test.contains("ошиб"));
    }
}

#[test]
fn compact_replay_expands_in_event_order_without_reindexing_images_commands_and_diffs() {
    let mut group = mixed();
    group.operations.push(group.operations[2].clone());
    group.order.push(WorkItem::Operation);
    group.images.push(group.images[1].clone());
    group.order.push(WorkItem::Image);
    let mut test = Test::new(vec![block(0, Body::Work(group))]);
    test.area = Rect::new(0., 0., 960., 1250.);
    test.detail = ActivityDetail::Compact;
    test.frame();
    assert_eq!(toggles(&test)[0], "Ran 4 commands · Viewed 2 images · Edited 2 files +8 −2");
    let group = test.action(|a| matches!(a, Action::Expand(Expanded { operation: None, .. })));
    test.event(Event::A11yInvoke(group));
    test.frame();
    assert!(test.contains("Failed") && test.contains("exit 1"));
    let nodes = &test.view.interact.nodes;
    let rows = ["echo 0", "plot-0.png", "echo 1", "plot-1.png", "echo 2", "echo 3", "src/lib.rs"].map(|name| nodes.iter().find(|n| n.name == name).unwrap().bounds.y);
    assert!(rows.windows(2).all(|pair| pair[0] < pair[1]), "{rows:?}");
    let pic = test.action(|a| matches!(a, Action::Picture(pic) if pic.alt == "plot-1.png"));
    assert_eq!(test.event(Event::A11yInvoke(pic)).gallery.unwrap().location.index, 1);
    let cmd = test.action(|a| matches!(a, Action::Expand(Expanded { operation: Some(2), .. })));
    test.event(Event::A11yInvoke(cmd));
    test.frame();
    assert!(test.contains("Exit code 1"));
    let copy = test.action(|a| matches!(a, Action::Copy(TextPosition { leaf: Leaf::Operation { index: 2, field: OperationField::Input, .. }, .. }, _)));
    assert_eq!(test.event(Event::A11yInvoke(copy)).clipboard.unwrap(), "sh -c 'echo 2'");
    let copy = test.action(|a| matches!(a, Action::Copy(TextPosition { leaf: Leaf::Operation { index: 6, field: OperationField::Diff, .. }, .. }, _)));
    assert_eq!(test.event(Event::A11yInvoke(copy)).clipboard.unwrap(), "@@ -1 +1 @@\n-old\n+new");
}

#[test]
fn failed_commands_stay_quiet_until_opened_and_keep_their_diagnostics() {
    for (invocation, ru) in [(Invocation::CommandLine, false), (Invocation::Bash, true)] {
        let mut work = group(1);
        let op = Arc::make_mut(&mut work.operations[0]);
        op.operation.invocation = Some(invocation);
        op.result.status = OperationStatus::Failed;
        op.result.error = Some("probe diagnostic".into());
        op.result.exit_code = Some(17);
        op.output.text = "result\nmissing file".into();
        if invocation == Invocation::Bash {
            op.result.streams = Some(CommandStreams { stdout_end: 6, stderr_start: 7 });
        }
        let mut test = Test::new(vec![block(0, Body::Work(work))]);
        test.ru = ru;
        test.area.h = 800.;
        let (ran, failed, code, palette) = if ru { ("Выполнил", "Ошибка", "Код выхода 17", LIGHT) } else { ("Ran", "Failed", "Exit code 17", DARK) };
        test.frame();
        assert!(toggles(&test)[0].starts_with(&format!("{ran} cargo test")));
        assert!(!test.contains(failed) && !test.contains("probe diagnostic"));
        assert!(!test.gfx.dl.instances.iter().any(|i| i.color == palette.red.0));
        let command = test.action(|a| matches!(a, Action::Expand(_)));
        test.event(Event::A11yInvoke(command));
        test.frame();
        assert!(test.contains(failed) && test.contains(code));
        assert!(test.contains("missing file") && test.contains("probe diagnostic"));
        test.event(key(Key::Char('A')));
        let copied = test.event(key(Key::Char('C'))).clipboard.unwrap();
        assert!(copied.contains("missing file") && copied.contains("probe diagnostic"));
    }
}

#[test]
fn failed_tools_in_all_activity_modes_keep_a_neutral_closed_row() {
    for detail in [ActivityDetail::Compact, ActivityDetail::Standard, ActivityDetail::Detailed] {
        let mut work = group(2);
        for op in &mut work.operations {
            let op = Arc::make_mut(op);
            op.operation.kind = OperationKind::Tool;
            op.operation.title = "files/inspect".into();
            op.result.status = OperationStatus::Failed;
            op.result.error = Some("Target unavailable".into());
            op.result.exit_code = Some(63);
        }
        let mut test = Test::new(vec![block(0, Body::Work(work))]);
        test.detail = detail;
        test.frame();
        for text in ["Failed", "failed", "×", "exit 63", "Target unavailable"] {
            assert!(!test.contains(text), "{text}");
        }
        assert!(!test.gfx.dl.instances.iter().any(|i| i.color == DARK.red.0));
        if detail != ActivityDetail::Detailed {
            let section = test.action(|a| matches!(a, Action::Expand(Expanded { operation: None, .. })));
            test.event(Event::A11yInvoke(section));
            test.frame();
            assert!(test.contains("Failed") && test.contains("exit 63"));
        }
        let tool = test.action(|a| matches!(a, Action::Expand(Expanded { operation: Some(0), .. })));
        test.event(Event::A11yInvoke(tool));
        test.frame();
        assert!(test.contains("Failed") && test.contains("Exit code 63") && test.contains("Target unavailable"));
    }
}

#[test]
fn image_read_is_not_also_a_file_and_parallel_commands_remain_individual() {
    let mut g = mixed();
    Arc::make_mut(&mut g.operations[0]).operation.kind = OperationKind::Read;
    g.images[0].operation = Some(g.operations[0].key.clone());
    Arc::make_mut(&mut g.operations[3]).result = OperationResult::running();
    let mut test = Test::new(vec![block(0, Body::Work(g))]);
    test.area.w = 800.;
    for detail in [ActivityDetail::Compact, ActivityDetail::Standard, ActivityDetail::Detailed] {
        test.detail = detail;
        test.frame();
        let labels = toggles(&test);
        assert!(labels.iter().any(|s| s.starts_with("Running echo 3")));
        assert!(labels.iter().any(|s| s.starts_with("Running echo 7")));
        assert!(!labels.iter().any(|s| s.contains("Read 1 file")));
        if detail != ActivityDetail::Detailed {
            assert!(labels.iter().any(|s| s.contains("Viewed 2 images")));
        }
    }
}

#[test]
fn stored_gallery_keeps_order_and_geometry_with_two_failures_and_one_valid_image() {
    let mut group = group(0);
    for i in 0..3 {
        let key = NativeId::from(format!("view-{i}"));
        let image = ImageSource::Stored { session: SessionId(1), key: key.clone(), path: Some(format!("outside/{i}.png")) };
        group.images.push(ViewedImage { at_ms: i, key, image, alt: format!("{i}.png"), operation: None });
    }
    let mut test = Test::new(vec![block(0, Body::Work(group))]);
    test.area.w = 900.;
    test.view.state.expanded.push(Expanded::new(BlockId(0), None));
    test.frame();
    let keys = test
        .out
        .iter()
        .filter_map(|effect| match effect {
            Effect::DecodeImage { key, source: ImageSource::Stored { .. }, max_side: 480, .. } => Some(*key),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 3);
    test.view.image_changed(keys[1]);
    test.frame();
    assert_eq!(test.out.len(), 4);
    assert!(matches!(test.out.last(), Some(Effect::DecodeImage { key, .. }) if *key == keys[1]));
    let reason = syntra_core::phrase!("Image unavailable.", "Изображение недоступно.");
    let images: Vec<_> = keys.iter().enumerate().map(|(i, &key)| ImageInfo { key, width: 120, height: 60, error: (i != 1).then(|| reason.to_string()) }).collect();
    test.render_at(1., true, 0, false, &images);
    assert!(test.contains("Could not load 2 images"));
    assert!(!test.contains("Image unavailable."));
    let image = test.action(|a| matches!(a, Action::Picture(_)));
    let picture = test.event(Event::A11yInvoke(image)).gallery.unwrap();
    assert_eq!(picture.location.index, 1);
    assert!(matches!(picture.action(crate::effect::OpenAction::Save), Some(Effect::StoredImage { session: SessionId(1), key, .. }) if key.as_str() == "view-1"));
    let details = test.action(|a| matches!(a, Action::ImageDetails(_)));
    test.event(Event::A11yInvoke(details));
    test.render_at(1., true, 0, false, &images);
    let locate = test.action(|a| matches!(a, Action::LocateImage(k) if k.as_str() == "view-2"));
    assert_eq!(test.event(Event::A11yInvoke(locate)).locate_image.unwrap().as_str(), "view-2");
    assert!(!test.contains("outside/"));
}

#[test]
fn large_agent_group_counts_latest_runs_and_expands_into_individual_links() {
    let mut group = group(0);
    for status in [WorkerStatus::Running, WorkerStatus::Completed] {
        for i in 0..50 {
            group.agents.push(AgentActivity { id: format!("agent-{i}").into(), run: 1, operation: None, at_ms: 42, name: format!("Worker {i}"), status });
        }
    }
    let mut test = Test::new(vec![block(0, Body::Work(group))]);
    test.frame();
    assert!(test.contains("Agents · 50/50 done"));
    let id = test.action(|a| matches!(a, Action::Expand(_)));
    test.event(Event::A11yInvoke(id));
    test.frame();
    let id = test.action(|a| matches!(a, Action::Agent(_)));
    assert!(test.event(Event::A11yInvoke(id)).worker.is_some());
}

#[test]
fn click_names_in_mixed_status_activity_by_id() {
    let mut g = group(0);
    for (name, status) in [("Children4", WorkerStatus::Running), ("Quota4", WorkerStatus::Running), ("Composer4", WorkerStatus::Completed)] {
        g.agents.push(AgentActivity { id: format!("agent-{name}").into(), run: 1, operation: None, at_ms: 42, name: name.into(), status });
    }
    let mut test = Test::new(vec![block(0, Body::Work(g))]);
    test.ru = true;
    test.area.w = 980.;
    test.frame();
    assert!(test.contains("Children4 и Quota4 начали работу · Composer4 завершил работу"));
    for name in ["Children4", "Quota4", "Composer4"] {
        let target = NativeId::from(format!("agent-{name}"));
        let id = test.action(|a| matches!(a, Action::Agent(id) if *id == target));
        assert_eq!(test.event(Event::A11yInvoke(id)).worker, Some(target));
        assert!(test.view.state.expanded.is_empty());
    }
}

#[test]
fn thumbnails_wrap_keep_original_sources_and_are_lazy() {
    let mut g = group(0);
    for i in 0..2 {
        let name = format!("chart-{i}.png");
        g.images.push(ViewedImage { at_ms: i, key: name.clone().into(), image: ImageSource::Path(name.clone()), alt: name, operation: None });
    }
    let mut test = Test::new(vec![block(0, Body::Work(g))]);
    test.frame();
    assert!(test.contains("Viewed 2 images"));
    assert!(test.out.is_empty());
    let id = test.action(|a| matches!(a, Action::Expand(_)));
    test.event(Event::A11yInvoke(id));
    for (w, side_by_side) in [(650., true), (272., false)] {
        test.area.w = w;
        test.frame();
        let thumbnails = test.view.interact.nodes.iter().filter(|n| n.role == Role::Image).collect::<Vec<_>>();
        assert_eq!(thumbnails.len(), 2);
        let (a, b) = (thumbnails[0].bounds, thumbnails[1].bounds);
        assert_eq!(a.right() < b.x, side_by_side);
        assert_eq!(a.bottom() < b.y, !side_by_side);
        let id = thumbnails[1].id;
        let picture = test.event(Event::A11yInvoke(id)).gallery.unwrap();
        assert_eq!(picture.location.index, 1);
        assert_eq!(picture.source, ImageSource::Path("chart-1.png".into()));
    }
}

#[test]
fn services_edits_and_repeated_commands_share_a_summary() {
    let mut g = group(7);
    for r in &mut g.operations[..2] {
        let op = &mut Arc::make_mut(r).operation;
        op.kind = OperationKind::Tool;
        op.title = "search_service/web_run".into();
    }
    for (r, path) in g.operations[2..5].iter_mut().zip(["one", "two", "one"]) {
        let op = &mut Arc::make_mut(r).operation;
        op.kind = OperationKind::Edit;
        op.paths = vec![path.into()];
    }
    let mut test = Test::new(vec![]);
    assert_eq!(work::summary(&mut test.ui(), &g, 1200.), "Used Search Service × 2 · Ran 2 commands · Edited 2 files");
    test.ru = true;
    assert_eq!(work::summary(&mut test.ui(), &g, 1200.), "Использовал Search Service × 2 · Выполнил 2 команды · Изменил 2 файла");
}

#[test]
fn a_command_sent_as_json_shows_its_text_and_keeps_the_raw_input() {
    let raw = r#"{"command":"cargo test --locked","cwd":".","timeout":30}"#;
    let mut work = group(1);
    let op = Arc::make_mut(&mut work.operations[0]);
    op.operation.invocation = Some(Invocation::CommandLine);
    op.operation.input = Some(raw.into());
    op.operation.title = "Run tests".into();
    assert_eq!(work::title(&op.operation, "/work", false), "cargo test --locked");
    let mut plain = op.operation.clone();
    for command in ["{ echo one; }", "cargo test"] {
        plain.input = Some(command.into());
        assert_eq!(work::input(&plain, "/work", false), command);
    }
    let mut test = Test::new(vec![block(0, Body::Work(work))]);
    test.area.h = 800.;
    test.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    test.frame();
    assert!(test.contains("cargo test --locked") && !test.contains("timeout"));
    let copy = test.action(|a| matches!(a, Action::RawInput(..)));
    assert_eq!(test.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some(raw));
}
