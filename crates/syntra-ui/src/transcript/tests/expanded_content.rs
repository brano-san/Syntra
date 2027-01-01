use super::*;

#[test]
fn narrow_comparisons_fit_and_wrap_without_hiding_results_or_header_actions() {
    let source = "| Проверка | Результат |\n|---|---:|\n| Сборка и публикация | Успешно |\n| Windows CI | 1 383 теста пройдено |\n| Перенос между дисками | ✅ Пройдено |\n| 10 000 изменений | 43,29 → 24,66 мс |";
    let mut t = Test::new(vec![prose(0, source)]);
    for (width, scale) in [(418., 1.), (480., 1.), (360., 1.5), (320., 1.25), (640., 1.)] {
        t.area = Rect::new(0., 0., width * scale, 800. * scale);
        t.render_at(scale, true, 0, false, &[]);
        assert!(!t.view.interact.bars.iter().any(|b| b.horizontal));
        let button = t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Enlarge(_, _, expanded::Source::Table(..)))).unwrap();
        for value in ["Результат", "Успешно", "1 383 теста пройдено", "✅ Пройдено", "43,29 → 24,66 мс"] {
            let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.text == value).unwrap();
            let lines = hit.laid.layout.lines();
            let end = hit.rect.x + lines.iter().map(|line| line.width).fold(0., f32::max);
            assert!(end <= hit.clip.right() + 1., "{width}: {value}");
            if value == "Результат" {
                assert!(hit.rect.y >= button.rect.bottom());
            } else if width >= 418. {
                assert_eq!(lines.len(), 1, "{width}: {value}");
            }
        }
        let copied = t.event(Event::A11yInvoke(button.id)).content.unwrap();
        assert_eq!(copied.source.trim_end(), source);
    }
}

#[test]
fn reading_column_reclaims_the_rail_continuously_at_split_widths() {
    let mut t = Test::new(vec![]);
    let ui = t.ui();
    let mut previous = 0.;
    for w in 320..=640 {
        let area = Rect::new(0., 0., w as f32, 800.);
        let column = ui.reading_column(area);
        let rail = ui.prompt_rail(area);
        assert!(rail.inset + rail.length + 4. <= column.x);
        let free_left = column.x - rail.inset - rail.length;
        let free_right = area.right() - column.right() - 6.;
        assert!((free_left - free_right).abs() <= 1.001);
        assert!(column.w >= previous && (previous == 0. || column.w - previous < 1.1));
        previous = column.w;
    }
    assert_eq!(ui.reading_column(Rect::new(0., 0., 1440., 800.)).w, 760.);
}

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
    let context = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: "", images: &[], leaves: &[], wheel: Default::default() };
    let block = t.doc.block(BlockId(0)).unwrap();
    let stream = expanded::Source::Field(operation(0, OperationField::Output, 0), Some(14..30));
    assert_eq!(&*stream.resolve(block, &context, &t.view).unwrap().source, "all tests passed");
    let field = expanded::Source::Field(operation(0, OperationField::Diff, 1), None);
    let diff = field.resolve(block, &context, &t.view).unwrap();
    assert_eq!(diff.position, 1);
    assert_eq!(diff.files.len(), 2);
    assert_eq!(diff.kind, ContentType::Diff("two.rs".into()));
}

#[test]
fn feedback07_table_toolbar_copies_original_markdown_and_sheet_cells() {
    let literal = "| File  | Result |\r\n|:---|---:|\r\n| a\\|b |  \x60OK\x60 |";
    let mut t = Test::new(vec![prose(0, &format!("Before\n\n{literal}"))]);
    t.frame();
    for (tsv, expected) in [(false, literal), (true, "File\tResult\na|b\tOK")] {
        let button = t.action(|a| matches!(a,Action::CopyTable(_,_,_,b) if *b==tsv));
        assert_eq!(t.event(Event::A11yInvoke(button)).clipboard.as_deref(), Some(expected));
    }
}

#[test]
fn feedback14_short_expanded_table_stays_centered_at_multiple_scales() {
    let source = "| Шаг | ms | GB |\n|---|---:|---:|\n| Сборка | 21 | 1 |";
    let mut t = Test::new(vec![block(0, Body::Plan { key: "page".into(), steps: vec![], proposal: Some(source.into()) })]);
    t.view.expand_content(&ContentType::Table, true);
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        t.area = Rect::new(0., 0., 1920. * scale, 1024. * scale);
        t.render_at(scale, true, 0, false, &[]);
        let clip = t.view.interact.texts.first().unwrap().clip;
        assert!(clip.w < 620. * scale);
        assert!((clip.x + clip.w * 0.5 - (t.area.w + (38. - 6.) * scale) * 0.5).abs() < 2. * scale);
    }
}

#[test]
fn feedback23_horizontal_grab_includes_scaled_slop_and_retains_capture_above_text() {
    let source = format!("| File | Result | Revision |\n|---|---|---|\n| {} | yes | main |", "record".repeat(90));
    for expanded in [false, true] {
        let mut t = Test::new(vec![if expanded { block(0, Body::Plan { key: "document".into(), steps: vec![], proposal: Some(source.clone().into()) }) } else { prose(0, &source) }]);
        if expanded {
            t.view.expand_content(&ContentType::Table, false);
        }
        t.area = Rect::new(0., 0., 780., 900.);
        t.render_at(2., true, 0, false, &[]);
        let bar = *t.view.interact.bars.iter().find(|b| b.horizontal).unwrap();
        let x = bar.thumb.x + 5.;
        let y = bar.thumb.y - 5.;
        assert!(t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
        t.event(Event::MouseMove { x: x + 50., y: -50., mods: Mods::NONE });
        assert!(t.view.interact.pan[&bar.region.unwrap()].0 > 0.);
        assert!(t.view.state.selection.is_none());
        t.event(Event::MouseUp { x: x + 50., y: -50., button: MouseButton::Left, mods: Mods::NONE });
        assert!(t.view.interact.drag.is_none());
    }
}

#[test]
fn feedback08_markdown_restore_preserves_unicode_paths_and_decodes_url_escapes_once() {
    let source = "![Главное окно JEMU](docs/%D0%9E%D0%BA%D0%BD%D0%BE%20%2520.png)";
    let mut t = Test::new(vec![prose(0, source)]);
    t.frame();
    assert!(t.out.iter().any(|e| matches!(e,Effect::DecodeImage{source:ImageSource::Path(s),..} if s=="docs/Окно %20.png")));
    let mut paths = Vec::new();
    pictures::visit(&prose(0, source), true, |_, s| paths.push(s));
    assert_eq!(paths, [ImageSource::Path("docs/Окно %20.png".into())]);
}
