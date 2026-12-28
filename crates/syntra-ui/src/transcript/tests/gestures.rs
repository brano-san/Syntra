use super::*;

fn point(test: &Test, text: &str) -> (f32, f32) {
    let hit = test.view.interact.texts.iter().rev().find(|h| h.laid.rich.text.contains(text)).unwrap_or_else(|| panic!("{text:?} missing in {:?}", test.view.interact.texts.iter().map(|h| &h.laid.rich.text).collect::<Vec<_>>()));
    let start = hit.laid.rich.text.find(text).unwrap();
    let rect = hit.laid.layout.selection(start..start + text.len())[0];
    (hit.rect.x + rect.x + 0.5, hit.rect.y + rect.y + rect.h * 0.5)
}

fn press(t: &mut Test, text: &str, clicks: u8) {
    let (x, y) = point(t, text);
    assert!(t.event(Event::MouseDown { x, y, clicks, button: MouseButton::Left, mods: Mods::NONE }).capture);
}

fn drag(t: &mut Test, text: &str) {
    let (x, y) = point(t, text);
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
}

fn copied(t: &mut Test, expected: &str) {
    assert_eq!(t.event(key(Key::Char('c'))).clipboard.as_deref(), Some(expected));
}

#[test]
fn word_boundaries_keep_unicode_clusters_identifiers_and_numeric_versions() {
    for (text, expected) in [
        ("Привет, мир!", "Привет"),
        ("a 👨‍👩‍👧‍👦!", "👨‍👩‍👧‍👦"),
        ("вот 👍🏽 тут", "👍🏽"),
        ("тест cafe\u{301}...", "cafe\u{301}"),
        ("update_chat_status()", "update_chat_status"),
        ("provider.session.active_count", "active_count"),
        ("provider.session.active_count", "session"),
        (r"C:\Users\demo\folder_name\file.rs:42", "file"),
        ("https://example.org/a_b?key=1", "example"),
        ("https://example.org/a_b?key=1", "a_b"),
        ("v1.23.456-beta", "v1.23.456"),
        ("23.75%", "23.75"),
    ] {
        let start = text.find(expected).unwrap();
        for i in [start, start + expected.len()] {
            let range = selection::word(text, i, i != start);
            assert_eq!(&text[range], expected, "{text} at {i}");
        }
    }
}

#[test]
fn word_drag_reverses_across_runs_blocks_and_links_without_navigating() {
    let mut t = Test::new(vec![prose(0, "Раньше, *здесь*"), prose(1, "**Uni**code text [jump](link.md)"), prose(2, "one two")]);
    t.frame();
    press(&mut t, "code", 2);
    copied(&mut t, "Unicode");
    drag(&mut t, "two");
    copied(&mut t, "Unicode text jump\none two");
    drag(&mut t, "здесь");
    copied(&mut t, "здесь\nUnicode");
    drag(&mut t, "jump");
    copied(&mut t, "Unicode text jump");
    let (x, y) = point(&t, "jump");
    t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    t.click(x, y, 2);
    copied(&mut t, "jump");
    press(&mut t, "jump", 1);
    drag(&mut t, "Раньше");
    t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    assert!(!t.out.iter().any(|e| matches!(e, Effect::ResolveLink { .. })));
}

#[test]
fn triple_click_uses_source_lines_cells_and_paragraphs_across_reflow() {
    let mut t = Test::new(vec![prose(0, "> Много слов в этом абзаце, очень много слов для нескольких строк.\n\n| State | Count |\n| --- | --- |\n| Ready now | 42 |")]);
    t.area.w = 260.;
    t.frame();
    let (x, y) = point(&t, "Много");
    t.click(x, y, 2);
    copied(&mut t, "Много");
    t.click(x, y, 3);
    t.area.w = 480.;
    t.frame();
    copied(&mut t, "Много слов в этом абзаце, очень много слов для нескольких строк.");
    let (x, y) = point(&t, "now");
    t.click(x, y, 3);
    copied(&mut t, "Ready now");
    let line = "let result = update_chat_status(provider.session.active_count);";
    let mut t = Test::new(vec![block(0, Body::Plan { key: "document".into(), steps: vec![], proposal: Some(format!("before\r\n{line}\r\nafter").into()) })]);
    t.area.w = 240.;
    t.view.expand_content(&ContentType::Code("rust".into()), true);
    t.frame();
    let (x, y) = point(&t, "active_count");
    t.click(x, y, 2);
    copied(&mut t, "active_count");
    t.click(x, y, 3);
    copied(&mut t, line);
}

#[test]
fn command_output_and_error_copy_only_the_selected_text() {
    let mut work = group(1);
    let record = Arc::make_mut(&mut work.operations[0]);
    record.result.status = OperationStatus::Failed;
    record.result.exit_code = Some(2);
    record.result.error = Some("Ошибка записи".into());
    let mut t = Test::new(vec![block(0, Body::Work(work))]);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.frame();
    for (text, count, expected) in [("passed", 2, "passed"), ("running", 3, "running tests"), ("записи", 2, "записи")] {
        let (x, y) = point(&t, text);
        t.click(x, y, count);
        copied(&mut t, expected);
    }
}

#[test]
fn word_drag_between_output_and_reasoning_uses_the_rendered_order() {
    use syntra_core::transcript::WorkItem;
    let b = BlockId(0);
    let mut group = group(1);
    Arc::make_mut(&mut group.operations[0]).output.text = "left omega".into();
    group.reasoning.push("мысль следующая".into());
    group.order = vec![WorkItem::Operation, WorkItem::Reasoning];
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.area.h = 720.;
    t.detail = syntra_core::records::ActivityDetail::Detailed;
    t.view.state.expanded = vec![Expanded::new(b, Some(0)), Expanded { section: Some(1), ..Expanded::new(b, None) }];
    t.frame();
    assert!(point(&t, "omega").1 < point(&t, "мысль").1);
    for (from, to) in [("omega", "мысль"), ("мысль", "omega")] {
        press(&mut t, from, 2);
        drag(&mut t, to);
        copied(&mut t, "omega\nмысль");
        drag(&mut t, from);
        copied(&mut t, from);
        let (x, y) = point(&t, to);
        t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
        copied(&mut t, "omega\nмысль");
    }
}

#[test]
fn grouped_operations_select_the_outer_edges_of_both_words() {
    let b = BlockId(0);
    let mut group = group(3);
    for (record, (kind, title)) in group.operations.iter_mut().zip([(OperationKind::Tool, "first row"), (OperationKind::Read, "third row"), (OperationKind::Tool, "second middle")]) {
        let record = Arc::make_mut(record);
        record.operation.kind = kind;
        record.operation.title = title.into();
        record.operation.input = None;
    }
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.view.state.expanded = vec![Expanded::new(b, None), Expanded { section: Some(1), ..Expanded::new(b, None) }];
    t.frame();
    assert!(point(&t, "middle").1 < point(&t, "third").1);
    press(&mut t, "middle", 2);
    drag(&mut t, "third");
    copied(&mut t, "middle\nthird");
    drag(&mut t, "first");
    copied(&mut t, "first row\nsecond middle");
    drag(&mut t, "third");
    copied(&mut t, "middle\nthird");
    t.event(Event::CaptureLost);
    press(&mut t, "third", 2);
    cache::discard(t.view.id, b);
    drag(&mut t, "middle");
    copied(&mut t, "middle\nthird");
}

#[test]
fn empty_code_rows_keep_their_source_offset_during_character_and_word_drags() {
    let source = "intro\n\n~~~\nleft middle\n\nright\n~~~";
    let mut t = Test::new(vec![prose(0, source)]);
    t.frame();
    let at = (source.find("\n\nright").unwrap() + 1) as u64;
    let empty = t.view.interact.texts.iter().find(|h| h.laid.rich.text.is_empty()).unwrap().rect;
    let (x, y) = (empty.x + 3., empty.y + empty.h * 0.5);
    for clicks in [1, 2] {
        press(&mut t, "middle", clicks);
        t.event(Event::MouseMove { x, y, mods: Mods::NONE });
        assert_eq!(t.view.state.selection.unwrap().1.byte, at);
        t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
        copied(&mut t, "middle\n");
    }
}

#[test]
fn double_click_looks_beyond_the_horizontal_code_window() {
    let identifier = "giant_identifier".repeat(350);
    let mut t = Test::new(vec![prose(0, &format!("~~~\n{identifier}();\n~~~"))]);
    t.frame();
    let (x, y) = point(&t, "giant");
    assert!(t.view.interact.texts.iter().all(|h| h.laid.rich.text.len() < identifier.len()));
    t.click(x, y, 2);
    copied(&mut t, &identifier);
}

#[test]
fn nested_output_drag_scrolls_the_listing_and_preserves_the_anchor_word() {
    let mut group = group(1);
    let record = Arc::make_mut(&mut group.operations[0]);
    record.operation.input = None;
    record.output.text = "running tests and checks\n".repeat(90);
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.area.h = 560.;
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.frame();
    let nested = |t: &Test| *t.view.interact.bars.iter().find(|b| !b.horizontal && b.region.is_some()).unwrap();
    let before = nested(&t);
    let (x, _) = point(&t, "tests");
    press(&mut t, "tests", 2);
    let (_, anchor) = t.view.state.selection.unwrap();
    let y = before.area.y + 1.;
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    for _ in 0..10 {
        t.view.scroll.last_tick = Some(Instant::now() - Duration::from_millis(32));
        t.frame();
    }
    let (a, b) = t.view.state.selection.unwrap();
    assert_eq!(a, anchor);
    assert!(nested(&t).position < before.position);
    assert_eq!(b.byte % "running tests and checks\n".len() as u64, 8);
}

#[test]
fn streaming_does_not_extend_a_finished_word_or_change_the_drag_origin() {
    let mut text = String::from("first выбранное");
    let mut t = Test::new(vec![prose(0, &text)]);
    t.frame();
    press(&mut t, "выбранное", 2);
    append(&mut t, &mut text, 2, " и продолжение");
    copied(&mut t, "выбранное");
    drag(&mut t, "продолжение");
    copied(&mut t, "выбранное и продолжение");
    drag(&mut t, "first");
    copied(&mut t, "first выбранное");
}

#[test]
fn word_drag_at_the_edge_extends_until_capture_is_lost() {
    let mut t = Test::new((0..60).map(|i| prose(i, "one two three")).collect());
    t.frame();
    press(&mut t, "two", 2);
    let (_, anchor) = t.view.state.selection.unwrap();
    let (x, _) = point(&t, "two");
    let y = t.area.y - 85.;
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    let (_, end) = t.view.state.selection.unwrap();
    for _ in 0..15 {
        t.view.scroll.last_tick = Some(Instant::now() - Duration::from_millis(32));
        t.frame();
    }
    let (a, b) = t.view.state.selection.unwrap();
    assert_eq!(a, anchor);
    assert!(b.block < end.block);
    assert_eq!(b.byte, 4);
    t.event(Event::CaptureLost);
    assert!(t.view.interact.drag.is_none());
    t.frame();
    assert_eq!(t.view.state.selection, Some((a, b)));
}
