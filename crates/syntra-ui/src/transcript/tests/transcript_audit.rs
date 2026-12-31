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
    for source in ["Costs $5-$10 per month", "$20/$30", "$5/US$10", "Set $HOME/bin:$PATH first", "$x/$", "$n$th", "$k$NN"] {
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
fn fences_follow_markdown_containers_and_indentation() {
    use pulldown_cmark::{CodeBlockKind, Event as Md, Options, Parser, Tag};
    let options = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_GFM | Options::ENABLE_MATH;
    let tail = "\n\n**bold** text\n\nmore `x`\n\n```rust\nfn a() {}\n```\n\nend\n";
    for (name, head) in [
        ("plain", "```sh\nx\n```"),
        ("tilde", "~~~sh\n```\nx\n~~~"),
        ("four", "````md\n```rust\nx\n```\n````"),
        ("list-indented", "1. a\n\n   ```sh\n   x\n   ```"),
        ("tabbed list", "1. a\n\n\t```sh\n\tx\n\t```"),
        ("tabbed body", "1. Edit:\n   ```make\n\tgcc x\n   ```"),
        ("mixed indentation", "- ```go\n \tx\n\t```"),
        ("nested lists with tabs", "- a\n  - ```go\n\tx\n\t```"),
        ("star rule", "* * *\n\n  ```sh\nx\n  ```"),
        ("dash rule", "- - -\n\n   ```sh\nx\n   ```"),
        ("deep list", "- a\n  - b\n\n    ```sh\n    x\n    ```"),
        ("bullet same line", "- ```sh\n  x\n  ```"),
        ("number same line", "1. ```sh\n   x\n   ```"),
        ("quote", "> ```sh\n> x\n> ```"),
        ("alert", "> [!NOTE]\n> ```sh\n> x\n> ```"),
        ("quote unclosed", "> ```sh\n> x"),
        ("quote depth", "> > ```sh\n> > echo a\n> plain"),
        ("ordered inside quote", "> 10) ~~~sh\n>     x\n>     ~~~"),
        ("quote inside list", "- > ~~~sh\n  > x\n  > ~~~"),
        ("list dedent", "1. ```sh\n   x\noutside"),
        ("indented code shows fence", "text\n\n    ```sh\n    x\n    more"),
        ("list unclosed", "- a\n  ```sh\n  x\n\ntext"),
        ("closer indented 4 inside", "```sh\nx\n    ```\ny\n```"),
        ("quote fence in fence", "```sh\n> ```\nx\n```"),
        ("inline triple", "text ```x``` text"),
        ("crlf", "```sh\r\nx\r\n```\r"),
    ] {
        let t = format!("{head}{tail}");
        let ranges: Vec<_> = Parser::new_ext(&t, options).into_offset_iter().filter_map(|(e, r)| matches!(e, Md::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))).then_some(r)).collect();
        let mut fences = code::Fences::default();
        let mut complete = code::Fences::default();
        complete.scan(&t);
        for (i, _) in t.char_indices() {
            fences.scan(&t[..i]);
        }
        fences.scan(&t);
        for (i, _) in t.match_indices('\n') {
            let at = i + 1;
            assert_eq!(fences.continuation(at), complete.continuation(at), "{name} at {at}");
            assert_eq!(fences.continuation(at).is_some(), ranges.iter().any(|r| r.start < at && at < r.end), "{name} at {at}");
        }
    }
}

#[test]
fn implicit_fence_end_keeps_the_last_code_line() {
    let text = "> ~~~sh\n> echo __value__\n**result**";
    let mut cache = cache::Cache::default();
    cache.fences.scan(text);
    let start = text.find("echo").unwrap();
    let rich = cache.fragment(text, start..text.len());
    assert_eq!(rich.text, "echo __value__\nresult");
    assert_eq!(rich.source(0, false), start);
    let mut fences = code::Fences::default();
    fences.scan("~~~sh\nx\n~~~");
    assert_eq!(fences.continuation(6), Some(8..11));
    fences.scan("~~~sh\nx\n~~~oops");
    assert_eq!(fences.continuation(6), Some(usize::MAX..usize::MAX));
    fences.scan("~~~sh\nx\n~~~oops\n~~~\nend");
    assert_eq!(fences.continuation(6), Some(16..20));
}

#[test]
fn markdown_after_list_fence_renders_on_later_pages() {
    let body = "Paragraph with **bold** and `code_x` here.\n\n".repeat(1700);
    let mut raw = Vec::new();
    for head in ["1. ```bash\n   npm ci\n   ```", "1. Edit:\n   ```make\n\tgcc x\n   ```", "* * *\n\n  ```sh\nx\n  ```", "- - -\n\n   ```sh\nx\n   ```"] {
        let src = format!("Intro\n\n{head}\n\n{body}");
        let mut t = Test::new(vec![prose(0, &src)]);
        t.view.document_anchor(Scroll::Reading { at: pos(BlockId(0), Leaf::Text, 40000), offset: 0. });
        t.frame();
        if !t.view.interact.texts.iter().any(|h| h.laid.rich.text.contains("Paragraph with bold and code_x here.")) {
            raw.push(head);
        }
    }
    assert!(raw.is_empty(), "{raw:?}");
}

#[test]
fn reveal_keeps_unloaded_target_at_the_top() {
    let body = "# Head\n\n".repeat(6);
    let blocks: Vec<_> = (0..12).map(|i| prose(i, &format!("Start {i}\n\n{}", if i == 3 { body.as_str() } else { "line\n\nline\n\nline\n\n" }))).collect();
    let target = blocks[3].clone();
    let mut t = Test::new(blocks);
    t.doc.shed(0, 4..12);
    t.view.reveal(BlockId(3));
    for _ in 0..3 {
        t.frame();
    }
    t.doc.supply([target]);
    t.view.sync(Applied::Changed(BlockId(3)), &t.doc);
    t.frame();
    let y = t.view.interact.texts.iter().find(|h| h.laid.rich.text == "Start 3").map(|h| h.rect.y);
    assert!(y.is_some_and(|y| y.abs() <= 0.5), "{y:?}");
}

#[test]
fn new_file_resets_incomplete_diff_hunk() {
    let src = "~~~diff\ndiff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,9 +1,9 @@\n x\n-y\n+z\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-q\n+w\n~~~";
    let mut t = Test::new(vec![prose(0, src)]);
    t.area.h = 900.;
    t.frame();
    let toggles: Vec<_> = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Diff(_))).map(|h| h.id).collect();
    for id in toggles {
        t.event(Event::A11yInvoke(id));
    }
    t.frame();
    for name in ["--- a/b", "+++ b/b"] {
        let h = t.view.interact.texts.iter().find(|h| h.laid.rich.text == name).unwrap();
        let bg = t.gfx.dl.instances.iter().any(|d| (d.color == DARK.removed.0 || d.color == DARK.added.0) && (d.rect[1] - h.rect.y).abs() < 1.);
        assert!(!bg, "{name}");
    }
}

#[test]
fn open_operation_pages_survive_sibling_changes() {
    for field in [OperationField::Input, OperationField::Diff, OperationField::Error] {
        let mut g = group(1);
        let r = Arc::make_mut(&mut g.operations[0]);
        r.operation.input = None;
        r.output = OutputTail::default();
        let content = "a".repeat(65536);
        match field {
            OperationField::Input => r.operation.input = Some(content.into()),
            OperationField::Error => r.result.error = Some(content),
            OperationField::Diff => r.result.changes.push(FileChange { path: "test".into(), kind: ChangeKind::Modify, moved_to: None, added: 2, removed: 2, diff: Some(content.into()) }),
            _ => unreachable!(),
        }
        let mut t = Test::new(vec![block(0, Body::Work(g))]);
        t.area.h = 850.;
        t.view.state.expanded = [None, Some(0)].map(|op| Expanded::new(BlockId(0), op)).to_vec();
        t.frame();
        let leaf = operation(0, field, 0);
        let open = t.action(|a| matches!(a, Action::Page(_, l, 0) if *l == leaf));
        t.event(Event::A11yInvoke(open));
        let page = LeafPage { block: BlockId(0), leaf, revision: 1, from: 0, text: "+old page".into(), total: 70000 };
        t.frame_with_leaves(std::slice::from_ref(&page));
        assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "+old page"));
        let applied = t.doc.apply(Patch::Output { block: BlockId(0), index: 0, operation: "0".into(), generation: 0, at: 0, text: "one line\n".into() });
        assert!(matches!(applied, Applied::Output { .. }));
        t.view.sync(applied, &t.doc);
        t.frame_with_leaves(std::slice::from_ref(&page));
        assert!(t.view.interact.pages.contains_key(&(BlockId(0), leaf)), "{field:?}");
        assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "+old page"));
        put_work(&mut t, |g| g.operations.push(group(3).operations.pop().unwrap()));
        t.out.clear();
        t.frame_with_leaves(&[page]);
        assert!(t.view.interact.pages.contains_key(&(BlockId(0), leaf)));
        assert!(t.view.interact.texts.iter().any(|h| h.laid.rich.text == "+old page"));
        assert!(matches!(t.out.as_slice(), [Effect::LoadLeaf { from: 0, .. }]));
        put_work(&mut t, |g| {
            let r = Arc::make_mut(&mut g.operations[0]);
            match field {
                OperationField::Input => r.operation.input = Some("b".repeat(65536).into()),
                OperationField::Diff => r.result.changes[0].diff = Some("b".repeat(65536).into()),
                OperationField::Error => r.result.error = Some("b".repeat(65536)),
                _ => unreachable!(),
            }
        });
        assert!(t.view.interact.pages.is_empty());
    }
}

#[test]
fn retry_button_spans_the_visible_failed_range() {
    let mut t = Test::new((0..60).map(|i| prose(i, "body\n\nbody\n\nbody")).collect());
    t.doc.shed(0, 0..0);
    t.view.reveal(BlockId(20));
    t.frame();
    t.view.blocks_failed(0..60);
    t.frame();
    t.event(Event::Wheel { x: 300., y: 200., dx: 0., dy: -7., precise: true, mods: Mods::NONE });
    t.frame();
    let mut buttons = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::RetryLoad(_)));
    let rect = buttons.next().unwrap().rect;
    assert!(buttons.next().is_none());
    assert_eq!(rect.y, t.area.y);
    assert_eq!(rect.h, 26.);
    let mut canvas = Canvas::new(t.area.w as u32, t.area.h as u32);
    canvas.render(&mut t.gfx);
    let pixels = canvas.rgba.as_chunks::<4>().0;
    let x = (rect.right() - 10.) as usize;
    for row in 1..25 {
        assert_ne!(pixels[row * canvas.width as usize + x], t.gfx.dl.clear.0.to_le_bytes());
    }
}

#[test]
fn retry_load_recovers_a_contiguous_failed_range() {
    let mut t = Test::new((0..11).map(|i| prose(i, "body")).collect());
    t.area.h = 2400.;
    t.doc.shed(0, 0..0);
    t.frame();
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { blocks, .. }] if blocks == &(0..11)));
    t.out.clear();
    t.view.blocks_failed(0..11);
    t.frame();
    assert!(t.out.is_empty());
    let buttons: Vec<_> = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::RetryLoad(_))).map(|h| h.id).collect();
    t.event(Event::A11yInvoke(buttons[0]));
    t.frame();
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { blocks, .. }] if blocks == &(0..11)), "{} buttons, {:?}", buttons.len(), t.out);
    assert_eq!(buttons.len(), 1);
    t.out.clear();
    t.view.blocks_failed(0..11);
    t.doc.supply([prose(5, "loaded")]);
    t.view.loaded(5..6);
    t.frame();
    let retry = t.action(|a| matches!(a, Action::RetryLoad(BlockId(6))));
    t.event(Event::A11yInvoke(retry));
    t.frame();
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { blocks, .. }] if blocks == &(6..11)));
    assert!(t.view.interact.hits.iter().any(|h| matches!(h.action, Action::RetryLoad(BlockId(0)))));
}

#[test]
fn spreadsheet_copy_keeps_grouped_numbers_and_lone_signs() {
    let mut t = Test::new(vec![prose(0, "| a | b | c | d |\n|---|---|---|---|\n| - | -1,234.56 | -1 234 | + |\n| -1.234,56 | +1 234 567,8% | -1,234+5 | +1 234=5 |")]);
    t.frame();
    let copy = t.action(|a| matches!(a, Action::CopyTable(_, _, _, true)));
    assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some("a\tb\tc\td\n-\t-1,234.56\t-1 234\t+\n-1.234,56\t+1 234 567,8%\t'-1,234+5\t'+1 234=5"));
}

#[test]
fn inline_formulas_can_end_in_operators() {
    for s in ["$|x|$", "$|V|$", "$\\|x\\|$", "$A^*$", "$x^+$", "$\\mathbb{R}^+$", "$f^-$", "$\\Sigma^*$", "$<$", "$=$", "$f_-$"] {
        let mut t = Test::new(vec![prose(0, &format!("value {s} here"))]);
        t.frame();
        assert_eq!(t.view.interact.texts.iter().map(|h| h.laid.formulas.len()).sum::<usize>(), 1, "{s}");
    }
}

#[test]
fn initials_and_methods_require_explicit_file_context() {
    let linked = |src: &str| Markdown::parse(src).parts[0].rich.runs.iter().any(|r| r.style.link.is_some());
    let words = ["U.S.", "P.S.", "J.R.", "array.map", "items.sum", "values.map", "totals.sum", "a.map", "x.sum", "console.log", "Array.prototype.map"];
    let false_links: Vec<_> = words.into_iter().filter(|word| linked(&format!("see {word} now"))).collect();
    assert!(false_links.is_empty(), "{false_links:?}");
    for name in ["U.S", "P.S", "J.R", "array.map", "items.sum", "a.map", "x.sum", "console.log"] {
        assert!(linked(&format!("src/{name}")), "{name}");
        assert!(linked(&format!("`{name}`")), "{name}");
    }
}

#[test]
fn numeric_paths_and_common_filenames_are_links() {
    let linked = |src: &str| Markdown::parse(src).parts[0].rich.runs.iter().any(|r| r.style.link.is_some());
    let words = "Cargo.toml package.json main.py app.tsx a.jsx a.mjs a.cjs a.vue a.svelte a.go a.mod go.sum a.java a.kt a.swift a.rb a.php a.c a.h a.cpp a.hpp a.cc a.cs a.html a.htm a.css a.scss a.less a.sql a.sh a.bash a.zsh a.fish a.ps1 a.psm1 a.bat a.cmd a.xml a.yml a.yaml a.cfg a.properties a.gradle a.sln a.csproj a.ipynb a.proto a.graphql a.tf a.lua a.zig a.dart a.scala a.ex a.exs a.erl a.hs a.r a.jl a.pl a.m a.mm a.docx a.xlsx a.pptx a.rst a.tex a.patch a.diff a.db a.sqlite a.wasm a.so a.dylib a.bin a.mp4 a.mp3 a.wav a.woff2 a.ttf a.tar a.tgz a.7z a.msi a.deb a.rpm a.jsonl a.json5 app.js.map a.snap a.lnk a.iml a.mdx a.markdown a.cmake CMakeLists.txt a.plist a.service a.pem a.crt a.asm a.s a.glsl a.wgsl a.hlsl a.out a.dockerignore docs/2024.md logs/1.log src/1.rs evidence/12.png C:\\x\\1.log ./1.md /a/1.md docs/a.md";
    for w in words.split_ascii_whitespace() {
        assert!(linked(&format!("see {w} now")), "{w}");
    }
    for w in ["2024.md", "01.txt"] {
        assert!(!linked(w));
        assert!(linked(&format!("`{w}`")));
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

#[test]
fn a_failed_refresh_keeps_the_preview_and_offers_a_retry() {
    let id = BlockId(0);
    let work = group(1);
    let previous = block(0, Body::Work(work.clone()));
    let mut t = Test::new(vec![previous.clone()]);
    t.doc.shed(0, 0..0);
    let at = work.operations[0].output.end();
    let change = t.doc.apply(syntra_core::transcript::Patch::Output { block: id, operation: "0".into(), index: 0, generation: 0, at, text: "more".into() });
    t.view.sync(change, &t.doc);
    for _ in 0..3 {
        t.frame();
        t.view.loaded(0..1);
        assert!(!t.doc.supply([previous.clone()]));
        t.view.sync(Applied::Changed(id), &t.doc);
    }
    t.out.clear();
    let refresh = t.doc.output_refresh(id).unwrap();
    t.frame_at(refresh);
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { .. }]));
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::RetryLoad(_))));
    t.out.clear();
    t.view.blocks_failed(0..1);
    t.frame_at(refresh + Duration::from_secs(1));
    assert!(t.out.is_empty());
    assert!(t.doc.block(id).is_some());
    let button = t.action(|a| matches!(a, Action::RetryLoad(BlockId(0))));
    t.event(Event::A11yInvoke(button));
    t.frame_at(refresh + Duration::from_secs(2));
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { blocks, .. }] if blocks == &(0..1)));
    assert!(t.doc.block(id).is_some());
}
