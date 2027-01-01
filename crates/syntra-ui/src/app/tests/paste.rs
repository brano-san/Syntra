use super::*;

fn fail_paste(a: &mut App, cx: &mut Window) {
    key(a, cx, Key::Char('v'), Mods::CTRL);
    assert_ne!(cx.token, 0);
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { failed: true, ..Default::default() } }, cx);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
    cx.held_after_failed_paste = true;
}

#[test]
fn failed_paste_keeps_line_breaks_and_requires_a_new_send() {
    for enter_sends in [true, false] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        a.settings.enter_sends = enter_sends;
        a.chats.get_mut(&id).unwrap().status.turn = None;
        let (newline, send) = if enter_sends { (Mods::SHIFT, Mods::NONE) } else { (Mods::NONE, Mods::SHIFT) };
        a.event(Event::Text("first".into()), &mut cx);
        fail_paste(&mut a, &mut cx);
        key(&mut a, &mut cx, Key::Enter, newline);
        a.event(Event::Text("second".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, send);
        assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
        assert_eq!(a.chats[&id].editor.draft.text, "first\nsecond");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
        cx.held_after_failed_paste = false;
        key(&mut a, &mut cx, Key::Enter, send);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if &*s.text == "first\nsecond")));
    }
}

#[test]
fn failed_paste_click_routes_typing_to_the_other_chat_but_blocks_submission() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let original = a.current().unwrap();
    a.event(Event::Text("original".into()), &mut cx);
    frame(&mut a, 1600.);
    let other = a.visible_session_ids().find(|&id| id != original).unwrap();
    a.chats.get_mut(&other).unwrap().status.turn = None;
    let r = button(&a, &Action::Field(Field::Composer(other)));
    fail_paste(&mut a, &mut cx);
    let (x, y) = (r.x + 5., r.y + 5.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    a.event(Event::Text("other".into()), &mut cx);
    assert_eq!(a.current(), Some(other));
    assert_eq!(a.chats[&original].editor.draft.text, "original");
    assert_eq!(a.chats[&other].editor.draft.text, "other");
    frame(&mut a, 1600.);
    let node = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Submit(other, None)).unwrap().0;
    a.event(Event::A11yInvoke(node), &mut cx);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
    cx.held_after_failed_paste = false;
    a.event(Event::A11yInvoke(node), &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if s.session == other && &*s.text == "other")));
}

#[test]
fn failed_paste_preserves_side_queue_and_dialog_text() {
    for target in 0..3 {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        match target {
            0 => assert!(a.open_side(id, "")),
            1 => {
                a.update(Update::QueueEditStarted { session: id, item: Arc::new(QueueItem { message: "one".into(), draft: Draft::default(), answers: None }) });
                a.drain();
            }
            _ => a.show(Panel::Rename(id), Rect::default()),
        }
        let field = a.field().unwrap();
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        a.event(Event::Text("keep".into()), &mut cx);
        fail_paste(&mut a, &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
        assert_eq!(a.field(), Some(field));
        let text = match field {
            Field::Side(_) => &a.sides[&id].editor.draft.text,
            Field::Queue(_, generation) => &a.chats.get_mut(&id).unwrap().outbox.editor(generation).unwrap().draft.text,
            Field::Dialog(_) => &a.popup.as_ref().unwrap().editor.draft.text,
            _ => panic!(),
        };
        assert_eq!(text, "keep");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::EditSession { .. } | Effect::SideAsk { .. } | Effect::Queue { action: QueueAction::Finish(_), .. })));
    }
}

#[test]
fn pending_paste_refuses_side_send_without_losing_text() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    assert!(a.open_side(id, ""));
    a.event(Event::Text("ask: ".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert_ne!(cx.token, 0);
    a.run(Action::Side(id, side::Op::Send), Rect::default(), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SideAsk { .. })));
    assert!(a.notification_host.toast.is_some());
    assert_eq!(a.sides[&id].editor.draft.text, "ask: ");
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some("why".into()), ..Default::default() } }, &mut cx);
    assert_eq!(a.sides[&id].editor.draft.text, "ask: why");
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SideAsk { .. })));
    a.run(Action::Side(id, side::Op::Send), Rect::default(), &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SideAsk { prompt, .. } if prompt.contains("ask: why"))));
}

#[test]
fn pending_paste_refuses_queue_finish_without_losing_text() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.update(Update::QueueEditStarted { session: id, item: Arc::new(QueueItem { message: "one".into(), draft: Draft::default(), answers: None }) });
    a.drain();
    a.event(Event::Text("fix: ".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert_ne!(cx.token, 0);
    let save = finish_edit(&a, id, true);
    a.run(save, Rect::default(), &mut cx);
    let finished = |e: &Effect| matches!(e, Effect::Queue { action: QueueAction::Finish(_), .. });
    assert!(!a.take_effects().iter().any(finished));
    assert!(a.notification_host.toast.is_some());
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some("this".into()), ..Default::default() } }, &mut cx);
    assert!(!a.take_effects().iter().any(finished));
    let save = finish_edit(&a, id, true);
    a.run(save, Rect::default(), &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Finish(Some((text, _))), .. } if &**text == "fix: this")));
}

#[test]
fn pending_paste_refuses_rename_and_keeps_dialog_open() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.show(Panel::Rename(id), Rect::default());
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    a.event(Event::Text("title".into()), &mut cx);
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    assert_ne!(cx.token, 0);
    a.run(Action::Save, Rect::default(), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::EditSession { .. })));
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "title");
    assert!(a.notification_host.toast.is_some());
}

#[test]
fn a_failed_paste_holds_its_own_chat_after_the_focus_moved_and_survives_wakeups() {
    let mut a = scene(2);
    let mut cx = Window::default();
    frame(&mut a, 1600.);
    let original = a.current().unwrap();
    let other = a.visible_session_ids().find(|&id| id != original).unwrap();
    for id in [original, other] {
        a.chats.get_mut(&id).unwrap().status.turn = None;
    }
    a.event(Event::Text("original".into()), &mut cx);
    frame(&mut a, 1600.);
    let node = a.surface.actions.iter().find(|(_, action, _)| *action == Action::Submit(original, None)).unwrap().0;
    let r = button(&a, &Action::Field(Field::Composer(other)));
    fail_paste(&mut a, &mut cx);
    a.event(Event::MouseDown { x: r.x + 5., y: r.y + 5., button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
    cx.held_after_failed_paste = false;
    a.event(Event::Wake, &mut cx);
    cx.held_after_failed_paste = true;
    assert_eq!(a.current(), Some(other));
    a.event(Event::A11yInvoke(node), &mut cx);
    assert_eq!(a.notification_host.toast.take().unwrap().0, a.lang().t(L::ClipboardRead));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
    cx.held_after_failed_paste = false;
    a.event(Event::A11yInvoke(node), &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if s.session == original)));
}
