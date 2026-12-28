use super::*;

#[test]
fn inline_image_links_do_not_split_or_miscount_a_table_on_later_frames() {
    let source = "| Preview | Name |\n| -- | -- |\n| ![cap](cap.png) | one |\n| ![](other.png) | two |";
    let mut t = Test::new(vec![prose(0, source)]);
    for _ in 0..3 {
        t.frame();
        let geometry = cache::table_geometry(t.view.id).unwrap();
        assert_eq!(geometry.cells(), 6);
        assert!(t.view.interact.texts.iter().any(|text| text.laid.rich.text == "cap" && text.laid.rich.runs[0].style.link.as_deref() == Some("cap.png")));
    }
}

#[test]
fn expand_table_copies_exact_source_or_display_cells_without_changing_original() {
    let source = "| Name | Size | Build |\n| :-- | --: | :-: |\n| [file](demo.md) | 42 | `release` |\n| a | | b |";
    let mut t = Test::new(vec![prose(0, &format!("Before\n\n{source}\n\nAfter"))]);
    t.frame();
    let origin = t.view.state();
    let target = t.action(|a| matches!(a, Action::Enlarge(_, _, expanded::Source::Table(..))));
    let content = t.event(Event::A11yInvoke(target)).content.unwrap();
    assert_eq!(content.kind, ContentType::Table);
    assert_eq!(content.source.trim_end(), source);
    assert_eq!(content.copy(true), "Name\tSize\tBuild\nfile\t42\trelease\na\t\tb");
    assert_eq!(content.copy(false), "Name  |  Size  |  Build\nfile  |  42  |  release\na  |    |  b");
    assert_eq!(t.view.state(), origin);
}

#[test]
fn expanded_code_selection_keeps_markdown_punctuation_literal() {
    let source = "# test\n**literal**\nlet name = \"[hello](world)\";";
    let mut t = Test::new(vec![block(0, Body::Plan { key: "document".into(), steps: vec![], proposal: Some(source.into()) })]);
    t.view.expand_content(&ContentType::Code("rust".into()), false);
    t.frame();
    t.event(key(Key::Char('a')));
    assert_eq!(t.event(key(Key::Char('c'))).clipboard.as_deref(), Some(source));
    t.view.state.selection = Some((pos(BlockId(0), Leaf::Text, 7), pos(BlockId(0), Leaf::Text, 18)));
    assert_eq!(t.event(key(Key::Char('c'))).clipboard.as_deref(), Some("**literal**"));
}

#[test]
fn long_table_reuses_measurement_and_reveals_far_row_with_sticky_heading() {
    let mut source = String::from("| Name | Description | Code |\n|---|---|---|\n");
    for i in 0..2500 {
        writeln!(source, "| Task {i} | Inspect a table with a wide column and a link | `cargo test` |").unwrap();
    }
    let mut t = Test::new(vec![prose(0, &source)]);
    t.view.document_anchor(Scroll::Reading { at: first(BlockId(0)), offset: 0. });
    t.frame();
    let geometry = cache::table_geometry(t.view.id).unwrap();
    assert!(t.view.interact.texts.len() < 200);
    let at = t.view.interact.bars.iter().find(|bar| bar.horizontal).unwrap().area;
    t.event(Event::Wheel { x: at.x + 2., y: at.y + 2., mods: Mods::SHIFT, dx: 0., dy: -2., precise: false });
    t.frame();
    assert!(Rc::ptr_eq(&geometry, &cache::table_geometry(t.view.id).unwrap()));
    let mut t = Test::new(vec![block(0, Body::Plan { key: "document".into(), steps: vec![], proposal: Some(source.clone().into()) })]);
    t.view.expand_content(&ContentType::Table, false);
    t.view.document_anchor(Scroll::Reading { at: first(BlockId(0)), offset: 0. });
    t.frame();
    let jump = t.view.table_anchor(source.find("Task 2496").unwrap(), t.area).unwrap();
    t.view.document_anchor(jump);
    t.frame();
    t.frame();
    for label in ["Task 2496", "Name"] {
        assert!(t.view.interact.texts.iter().any(|text| text.laid.rich.text == label && text.rect.y >= 0. && text.rect.y <= t.area.h), "{label}");
    }
}

#[test]
fn operation_overlay_uses_exact_stream_ranges_and_preserves_sibling_diffs() {
    let mut group = group(1);
    let first = Arc::make_mut(&mut group.operations[0]);
    first.result.changes = ["one.rs", "two.rs"].map(|file| FileChange { path: file.into(), moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-a\n+b\n".into()) }).into();
    let t = Test::new(vec![block(0, Body::Work(group))]);
    let context = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: "", images: &[], leaves: &[] };
    let block = t.doc.block(BlockId(0)).unwrap();
    let stream = expanded::Source::Field(operation(0, OperationField::Output, 0), Some(14..30));
    assert_eq!(&*stream.resolve(block, &context, &t.view).unwrap().source, "all tests passed");
    let field = expanded::Source::Field(operation(0, OperationField::Diff, 1), None);
    let diff = field.resolve(block, &context, &t.view).unwrap();
    assert_eq!(diff.position, 1);
    assert_eq!(diff.files.len(), 2);
    assert_eq!(diff.kind, ContentType::Diff("two.rs".into()));
}
