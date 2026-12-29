use super::*;
use syntra_core::transcript::Patch;

fn output_view(output: OutputTail) -> Test {
    let mut work = group(2);
    let op = Arc::make_mut(&mut work.operations[0]);
    op.operation.input = None;
    op.output = output;
    let mut t = Test::new(vec![block(0, Body::Work(work))]);
    t.area.h = 850.;
    t.view.state.expanded = [None, Some(0)].map(|op| Expanded::new(BlockId(0), op)).to_vec();
    t.frame();
    t
}

fn put_work(t: &mut Test, change: impl FnOnce(&mut WorkGroup)) {
    let mut b = t.doc.block(BlockId(0)).unwrap().clone();
    let updated = Arc::make_mut(&mut b);
    updated.revision += 1;
    let Body::Work(group) = &mut updated.body else { unreachable!() };
    change(group);
    let applied = t.doc.apply(Patch::Put { meta: BlockMeta::of(&b), block: b });
    t.view.sync(applied, &t.doc);
}

fn first_output(t: &Test) -> (&str, f32) {
    let hit = t.view.interact.texts.iter().find(|h| h.leaf == operation(0, OperationField::Output, 0) && h.rect.bottom() > h.clip.y && h.rect.y < h.clip.bottom()).unwrap();
    (&hit.laid.rich.text, hit.rect.y - hit.clip.y)
}

#[test]
fn open_output_remains_until_a_new_generation_replaces_it() {
    let mut t = output_view(OutputTail { text: "tail\n".repeat(300), dropped: 70000, generation: 1 });
    let leaf = operation(0, OperationField::Output, 0);
    let page = |revision| LeafPage { block: BlockId(0), leaf, revision, from: 0, text: "page 000000\n".repeat(100).into(), total: 71500 };
    let button = t.action(|a| matches!(a, Action::Page(_, _, 0)));
    t.event(Event::A11yInvoke(button));
    t.frame_with_leaves(&[page(1)]);
    assert_eq!(first_output(&t).0, "page 000000");
    t.out.clear();
    put_work(&mut t, |g| g.operations.push(group(3).operations.pop().unwrap()));
    t.frame_with_leaves(&[page(1)]);
    assert_eq!(first_output(&t).0, "page 000000");
    assert!(matches!(t.out.as_slice(), [Effect::LoadLeaf { from: 0, .. }]));
    t.frame_with_leaves(&[page(2)]);
    assert_eq!(first_output(&t).0, "page 000000");
    assert!(!t.view.nodes().iter().any(|n| n.name == "Show all"));
    put_work(&mut t, |g| Arc::make_mut(&mut g.operations[0]).output.generation += 1);
    t.frame_with_leaves(&[page(2)]);
    assert_eq!(first_output(&t).0, "tail");
    assert!(t.view.interact.pages.is_empty());
}

#[test]
fn output_keeps_absolute_line_through_rollover_and_finish() {
    let rows = |range: Range<usize>| range.map(|i| format!("id {i:06}\n")).collect::<String>();
    for finish in [false, true] {
        let mut t = output_view(OutputTail { text: rows(0..12000), ..Default::default() });
        let bar = *t.view.interact.bars.iter().find(|b| !b.horizontal && b.region.is_some()).unwrap();
        t.event(Event::Wheel { x: bar.area.x + 24., y: bar.area.y + 44., dx: 0., dy: 35.5, precise: true, mods: Mods::NONE });
        t.frame();
        let (first, y) = first_output(&t);
        let first = first.to_owned();
        if finish {
            put_work(&mut t, |g| {
                let output = &mut Arc::make_mut(&mut g.operations[0]).output;
                output.dropped = output.end() - 4096;
                output.text.drain(..output.dropped as usize);
            });
        } else {
            let applied = t.doc.apply(Patch::Output { block: BlockId(0), index: 0, operation: "0".into(), generation: 0, at: 120000, text: rows(12000..14000).into() });
            t.view.sync(applied, &t.doc);
        }
        t.frame();
        assert_eq!(first_output(&t).0, first);
        assert!((first_output(&t).1 - y).abs() <= 0.5);
        put_work(&mut t, |g| {
            let output = &mut Arc::make_mut(&mut g.operations[0]).output;
            output.dropped = 200000;
            output.text = rows(20000..20100);
        });
        t.frame();
        assert_eq!(first_output(&t).0, "id 020000");
    }
}

#[test]
fn missing_top_anchors_the_first_visible_loaded_line() {
    let work = block(0, Body::Work(group(12)));
    let blocks = vec![work.clone(), prose(1, "Visible line"), prose(2, &"next\n".repeat(100))];
    let mut t = Test::new(blocks);
    t.doc.shed(0, 1..3);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.view.state.scroll = Scroll::Reading { at: first(BlockId(0)), offset: 10. };
    t.frame();
    let visible = |t: &Test| t.view.interact.texts.iter().find(|h| h.laid.rich.text == "Visible line").unwrap().rect.y;
    let y = visible(&t);
    assert!(matches!(t.view.state.scroll, Scroll::Reading { at, offset } if at.block == BlockId(1) && offset < 0.));
    t.doc.supply([work]);
    t.view.sync(Applied::Changed(BlockId(0)), &t.doc);
    t.frame();
    assert!((visible(&t) - y).abs() <= 0.5);
}

#[test]
fn failed_history_and_leaf_reads_wait_for_manual_retry() {
    let mut t = Test::new(vec![prose(0, "recovered")]);
    t.doc.shed(0, 0..0);
    t.frame();
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { .. }]));
    t.out.clear();
    t.view.blocks_failed(0..1);
    for _ in 0..5 {
        t.frame();
    }
    assert!(t.out.is_empty());
    let button = t.action(|a| matches!(a, Action::RetryLoad(_)));
    t.event(Event::A11yInvoke(button));
    t.frame();
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { blocks, .. }] if blocks == &(0..1)));
    t.doc.supply([prose(0, "recovered")]);
    t.view.loaded(0..1);
    t.frame();
    assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "recovered"));

    let mut t = output_view(OutputTail { text: "tail\n".repeat(100), dropped: 80000, generation: 0 });
    let button = t.action(|a| matches!(a, Action::Page(_, _, 0)));
    t.event(Event::A11yInvoke(button));
    t.out.clear();
    let leaf = operation(0, OperationField::Output, 0);
    t.view.leaf_failed(BlockId(0), leaf, 0);
    for _ in 0..5 {
        t.frame();
    }
    assert!(t.out.is_empty());
    let retry = t.action(|a| matches!(a, Action::Page(_, _, 0)));
    t.event(Event::A11yInvoke(retry));
    assert!(matches!(t.out.as_slice(), [Effect::LoadLeaf { from: 0, .. }]));
    t.frame_with_leaves(&[LeafPage { block: BlockId(0), leaf, revision: 1, from: 0, text: "recovered".into(), total: 80500 }]);
    assert_eq!(first_output(&t).0, "recovered");
}

#[test]
fn diff_headers_inside_hunks_consume_lines_and_color_changes() {
    let mut t = Test::new(vec![prose(0, "~~~diff\n@@ -10,3 +30,3 @@\n a\n--- old note\n+++ new note\n b\n--- old.sql\n+++ new.sql\n~~~")]);
    t.frame();
    for (name, number, color) in [("--- old note", "11", DARK.removed), ("+++ new note", "31", DARK.added)] {
        let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text == name).unwrap();
        assert!(t.view.nodes().iter().any(|n| n.name == number));
        assert!(t.gfx.dl.instances.iter().any(|d| d.color == color.0 && (d.rect[1] - hit.rect.y).abs() <= 1.));
    }
    for n in ["10", "12", "30", "32"] {
        assert!(t.view.nodes().iter().any(|node| node.name == n));
    }
    assert!(!t.view.nodes().iter().any(|node| node.name == "13" || node.name == "33"));
}

#[test]
fn diff_continuation_numbers_begin_at_first_known_hunk() {
    let numbers = |t: &Test| t.view.nodes().iter().filter(|n| n.name.bytes().all(|b| b.is_ascii_digit())).filter_map(|n| n.name.parse::<u32>().ok()).collect::<Vec<_>>();
    let source = "fragment\n-old\n+new\n@@ -19 +52 @@\n-a\n+b\n";
    let mut t = Test::new(vec![block(0, Body::Plan { key: "page".into(), steps: vec![], proposal: Some(source.into()) })]);
    t.view.expand_page(&ContentType::Diff("test".into()), false, true);
    t.frame();
    assert_eq!(numbers(&t), [19, 52]);

    let mut group = group(1);
    let r = Arc::make_mut(&mut group.operations[0]);
    r.operation.input = None;
    r.output = OutputTail::default();
    r.result.changes.push(FileChange { path: "test".into(), kind: ChangeKind::Modify, moved_to: None, added: 2, removed: 2, diff: Some("a".repeat(65536).into()) });
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.area.h = 850.;
    t.view.state.expanded = [None, Some(0)].map(|op| Expanded::new(BlockId(0), op)).to_vec();
    t.frame();
    let leaf = operation(0, OperationField::Diff, 0);
    let open = t.action(|a| matches!(a, Action::Page(_, l, 0) if *l == leaf));
    t.event(Event::A11yInvoke(open));
    let page = |from, text| LeafPage { block: BlockId(0), leaf, revision: 1, from, text, total: 70000 };
    t.frame_with_leaves(&[page(0, "a".repeat(65536).into())]);
    let next = t.action(|a| matches!(a, Action::Page(_, _, 65536)));
    t.event(Event::A11yInvoke(next));
    t.frame_with_leaves(&[page(65536, source.into())]);
    assert_eq!(numbers(&t), [19, 52]);
}

#[test]
fn sparse_diff_never_uses_listing_ordinals_for_file_numbers() {
    let source = format!("~~~diff\n@@ -1,0 +700001,12000 @@\n{}~~~", "+hello\n".repeat(12000));
    let mut t = Test::new(vec![prose(0, &source)]);
    t.frame();
    let toggle = t.action(|a| matches!(a, Action::Diff(_)));
    t.event(Event::A11yInvoke(toggle));
    t.event(key(Key::End));
    t.frame();
    assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "+hello" && h.laid.rich.origin().unwrap() > 83000));
    assert!(t.view.nodes().iter().filter_map(|n| n.name.parse::<u32>().ok()).all(|n| n >= 700001));
}

#[test]
fn changed_word_uses_the_shaped_caret_after_tab_and_wide_text() {
    let mut t = Test::new(vec![prose(0, "~~~diff\n-\t🌏 return a\n+\t🌏 return b\n~~~")]);
    t.frame();
    let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text.ends_with("return b")).unwrap();
    let caret = hit.laid.layout.caret(hit.laid.rich.text.len() - 1, false);
    let highlight = t.gfx.dl.instances.iter().find(|d| d.color == DARK.added.alpha(70).0).unwrap();
    assert!((highlight.rect[0] - hit.rect.x - caret.x).abs() < 1.);
}

#[test]
fn long_mixed_markdown_preserves_code_across_pages_and_short_fences_close() {
    let python = "    # comment\n    def __init__(self):\n        a * b * c\n";
    let source = format!("{}\n\n~~~python\n{}~~~\n\n**result**", "words ".repeat(1000), python.repeat(1300));
    let mut t = Test::new(vec![prose(0, &source)]);
    t.view.document_anchor(Scroll::Reading { at: pos(BlockId(0), Leaf::Text, 44000), offset: 0. });
    t.frame();
    let page = t.view.interact.texts.iter().find(|h| h.laid.rich.text.contains("def ")).unwrap();
    assert!(page.laid.rich.text.contains(python));
    assert!(page.laid.rich.text.contains("    def __init__(self):"));
    let source = format!("~~~sh\necho hi\n~~~\n\n{}\n\n**result**", "report ".repeat(10500));
    let mut t = Test::new(vec![prose(0, &source)]);
    assert_eq!(t.frame().code_lines, 0);
    assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text.ends_with("result")));
}

#[test]
fn streaming_mixed_fences_close_across_chunks() {
    let mut cache = cache::Cache::default();
    let mut text = "prose\n~~~~python\n# comment\n    def __init__():\n~~~".to_owned();
    cache.fences.scan(&text);
    text.push_str("~\n\n**result**");
    cache.fences.scan(&text);
    let start = text.find('#').unwrap();
    let rich = cache.fragment(&text, start..text.len());
    assert_eq!(rich.text, "# comment\n    def __init__():\nresult");
    assert_eq!(rich.source(0, false), start);
    assert_eq!(rich.source(rich.text.find("result").unwrap(), false), text.find("result").unwrap());
}

#[test]
fn nested_fences_render_copy_expand_and_select_source_bytes() {
    for source in ["1. Run:\n\n   ~~~bash\n   npm ci\n   npm test\n   ~~~", "> ~~~bash\n> npm ci\n> npm test\n> ~~~", "~~~bash\r\nnpm ci\r\nnpm test\r\n~~~"] {
        let mut t = Test::new(vec![prose(0, source)]);
        t.frame();
        let copy = t.action(|a| matches!(a, Action::Copy(..)));
        assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some("npm ci\nnpm test\n"));
        let expand = t.action(|a| matches!(a, Action::Enlarge(..)));
        let content = t.event(Event::A11yInvoke(expand)).content.unwrap();
        assert_eq!(content.kind, ContentType::Code("bash".into()));
        assert_eq!(&*content.source, "npm ci\nnpm test\n");
        let second = source.find("npm test").unwrap();
        let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text == "npm test").unwrap();
        assert_eq!(hit.laid.rich.origin(), Some(second));
        let wrap = t.action(|a| matches!(a, Action::CodeOption(_, code::OptionKind::Wrap)));
        t.event(Event::A11yInvoke(wrap));
        t.frame();
        let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text == "npm ci\nnpm test").unwrap();
        assert_eq!(hit.laid.rich.source(7, false), second);
        let at = |i| pos(BlockId(0), Leaf::Text, i as u64);
        t.view.state.selection = Some((at(second), at(second + 8)));
        assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("npm test".into()));
    }
    let mut t = Test::new(vec![prose(0, "- YAML\n\n  ~~~yaml\n  - name: test\n    ok: true\n  ~~~")]);
    t.frame();
    assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "- name: test"));
}

#[test]
fn nested_tables_copy_and_expand_without_container_prefixes() {
    for (before, prefix) in [("", "> "), ("- outer\n  - inner\n\n", "    "), ("10. item\n\n", "    ")] {
        let table = "|a|b|\n|---|---|\n|1|2|";
        let source = format!("{before}{prefix}{}", table.replace('\n', &format!("\n{prefix}")));
        let mut t = Test::new(vec![prose(0, &source)]);
        t.frame();
        for (tsv, expected) in [(true, "a\tb\n1\t2"), (false, table)] {
            let copy = t.action(|a| matches!(a, Action::CopyTable(_, _, _, b) if *b == tsv));
            assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some(expected));
        }
        let expand = t.action(|a| matches!(a, Action::Enlarge(..)));
        let content = t.event(Event::A11yInvoke(expand)).content.unwrap();
        assert_eq!(content.copy(true), "a\tb\n1\t2");
        assert_eq!(Markdown::parse(&content.source).parts.iter().filter(|p| matches!(p.kind, Kind::Cell { .. })).count(), 4);
    }
}

#[test]
fn spreadsheet_copy_guards_formulas_but_preserves_numbers_and_markdown() {
    let source = "| a | b | c | d |\n|---|---|---|---|\n| =1+1 | @SUM(1) | --locked | +1-2 |\n| -5 | +10% | -1,5 | =\"x\" |";
    let mut t = Test::new(vec![prose(0, source)]);
    t.frame();
    let expected = "a\tb\tc\td\n'=1+1\t'@SUM(1)\t'--locked\t'+1-2\n-5\t+10%\t-1,5\t\"'=\"\"x\"\"\"";
    let copy = t.action(|a| matches!(a, Action::CopyTable(_, _, _, true)));
    assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some(expected));
    let expand = t.action(|a| matches!(a, Action::Enlarge(..)));
    let content = t.event(Event::A11yInvoke(expand)).content.unwrap();
    assert_eq!(content.copy(true), expected);
    assert_eq!(&*content.source, source);
}

#[test]
fn prices_and_environment_paths_remain_literal() {
    for source in ["Costs $5-$10 per month", "$20/$30", "$5/US$10", "Set $HOME/bin:$PATH first", "$x/$"] {
        let mut t = Test::new(vec![prose(0, source)]);
        t.frame();
        let line = &t.view.interact.texts[0].laid;
        assert_eq!(line.rich.text, source);
        assert!(line.formulas.is_empty(), "{source}");
    }
    for source in ["$x^2$", "$x$-axis"] {
        let mut t = Test::new(vec![prose(0, source)]);
        t.frame();
        assert_eq!(t.view.interact.texts[0].laid.formulas.len(), 1);
    }
}

#[test]
fn selected_nested_lines_keep_consistent_prefixes() {
    let src = "> first\n> second\n\n- outer\n  - inner\n\n    ~~~python\n    if ok:\n        run()\n    ~~~";
    let mut result = String::new();
    copy::markdown_text(&Markdown::parse(src), src, 0..u64::MAX, &mut result);
    assert_eq!(result, "> first\n> second\n- outer\n  - inner\nif ok:\n    run()\n");
}

#[test]
fn wrapped_cell_aligns_ink_hits_and_selection_per_line() {
    for (alignment, scale) in [("---:", 1.), (":---:", 0.5)] {
        let text = "1 383 теста пройдено успешно";
        let mut t = Test::new(vec![prose(0, &format!("| Name | Result |\n|---|{alignment}|\n| Windows CI and Linux | {text} |"))]);
        t.area.w = 320.;
        t.frame();
        let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text == text).unwrap();
        let layout = &hit.laid.layout;
        assert!(layout.lines().len() >= 2);
        for line in layout.lines() {
            let end = line.range.start + text[line.range.clone()].trim_end().len();
            let region = layout.selection(line.range.start..end)[0];
            assert!((region.x - (hit.rect.w - region.w) * scale).abs() <= 1.);
            assert_eq!(layout.hit(text, region.x + 0.1, region.y + 1.).0, line.range.start);
            assert!((layout.caret(end, true).x - region.right()).abs() < 0.1);
        }
    }
}
