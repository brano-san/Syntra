use super::*;

#[test]
fn workers_finish_in_place_and_reopen_above_the_composer() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let mut workers = Workers::default();
    for i in 0..3 {
        workers.upsert(worker(&format!("w{i}"), &"Multi-language worker • Проверка ".repeat(12), WorkerKind::Agent, None));
    }
    a.chats.get_mut(&id).unwrap().workers = workers;
    a.show(Panel::Workers(id, None), Rect::default());
    let frame = info(1100., 720.);
    a.frame(&mut gfx, frame);
    let selected = Action::Stream(id, Some("w0".into()));
    let initial = button(&a, &selected);
    for i in 0..3 {
        let mut w = worker(&format!("w{i}"), "Done", WorkerKind::Agent, None);
        w.status = WorkerStatus::Completed;
        a.chats.get_mut(&id).unwrap().workers.upsert(w);
        a.popup.as_mut().unwrap().workers_changed = true;
        a.frame(&mut gfx, frame);
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.entries[popup.selected].action, selected);
        assert_eq!(button(&a, &selected).right(), initial.right());
    }
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
    a.show(Panel::Workers(id, None), Rect::default());
    a.frame(&mut gfx, frame);
    let items = &a.popup.as_ref().unwrap().entries;
    assert_eq!(items.len(), 4);
    assert!(items.iter().all(|i| !matches!(i.decor, Decor::Header(_) | Decor::Stop)));
    let input = button(&a, &Action::Field(Field::Composer(id)));
    assert!(matches!(a.surface.at(input.x + 10., input.y + 15.), Some((Action::Dismiss, ..))));
    let toggle = items[0].action.clone();
    a.run(toggle, Rect::default(), &mut cx);
    a.frame(&mut gfx, frame);
    assert_eq!(a.popup.as_ref().unwrap().entries.len(), 1);
}

#[test]
fn workers_short_split_scrolls_without_covering_multiline_input() {
    let mut a = scene(2);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().editor = Editor::from_draft(Draft { text: "draft\n".repeat(12), ..Draft::default() });
    let mut gfx = Gfx::new(TestText, 1024);
    for count in [0, 1, 80] {
        let mut workers = Workers::default();
        for i in 0..count {
            workers.upsert(worker(&format!("agent{i}"), "Build", WorkerKind::Agent, None));
        }
        a.chats.get_mut(&id).unwrap().workers = workers;
        a.show(Panel::Workers(id, None), Rect::default());
        for scale in [1., 1.25, 1.5, 2.] {
            let frame = FrameInfo { scale, ..info(960. * scale, 278. * scale) };
            a.frame(&mut gfx, frame);
            let area = a.surface.worker_space[&id];
            let menu = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap();
            let input = button(&a, &Action::Field(Field::Composer(id)));
            assert!(menu.bounds.bottom() <= input.y + 0.1 && menu.bounds.x >= area.x && menu.bounds.right() <= area.right() + 0.1);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name == a.lang().t(L::Back)));
            if count > 1 {
                let pop = a.popup.as_mut().unwrap();
                pop.selected = pop.entries.len() - 1;
                pop.reveal = true;
                a.frame(&mut gfx, frame);
                assert!(a.popup.as_ref().unwrap().scroll > 0.);
            }
        }
    }
}
