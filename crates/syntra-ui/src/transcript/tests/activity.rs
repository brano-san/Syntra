use super::*;
use syntra_core::transcript::{AgentActivity, ViewedImage};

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
    assert_eq!(work::summary(&mut test.ui(), &g, 1200.), "Used Search Service · Edited 2 files · Ran 2 commands");
    test.ru = true;
    assert_eq!(work::summary(&mut test.ui(), &g, 1200.), "Использовал Search Service · Изменил 2 файла · Выполнил 2 команды");
}
