use super::*;

#[test]
fn normal_enter_keeps_text_until_the_matching_commit() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    a.event(Event::Text("first".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let [Effect::Submit(sub)] = effects.as_slice() else { panic!() };
    assert_eq!(a.chats[&id].editor.draft.text, "first");
    a.update(Update::SubmissionResult { session: id, message: "wrong".into(), stored: true });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft.text, "first");
    a.event(Event::Text("next".into()), &mut cx);
    a.update(Update::SubmissionResult { session: id, message: sub.message.clone(), stored: true });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft.text, "next");
}

#[test]
fn refused_queue_add_leaves_composer_and_attachments() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.draft.attachments.push(Attachment { source: c.meta.root.clone(), image: false, media_type: "text/plain".into() });
    a.event(Event::Text("first\nsecond".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    let [Effect::Enqueue { item, .. }] = effects.as_slice() else { panic!() };
    assert_eq!(a.chats[&id].editor.draft, item.draft);
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: false });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft, item.draft);
    assert!(a.chats[&id].outbox.adding.is_none());
}

#[test]
fn keyboard_reaches_last_page_and_returns_draft_by_id() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let state = QueueView { items: (0..5).map(|i| Arc::new(QueueItem { message: i.to_string().into(), draft: Draft { text: format!("visible {i}\nhidden line"), ..Draft::default() } })).collect(), ..Default::default() };
    a.update(Update::Queue { session: id, state });
    frame(&mut a, 1280.);
    for _ in 0..2 {
        let n = a.surface.actions.len();
        for _ in 0..n {
            key(&mut a, &mut cx, Key::Tab, Mods::NONE);
            if a.focused == Some(Action::ScrollQueue(id, true)) {
                break;
            }
        }
        assert_eq!(a.focused, Some(Action::ScrollQueue(id, true)));
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        frame(&mut a, 1280.);
    }
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("visible 4") && !n.name.contains("hidden line") && n.focusable));
    let n = a.surface.actions.len();
    for _ in 0..n {
        key(&mut a, &mut cx, Key::Tab, Mods::NONE);
        if matches!(&a.focused,Some(Action::Queue(_,m,QueueAction::Take(_))) if m.as_str()=="4") {
            break;
        }
    }
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::Queue{message,action:QueueAction::Take(_),..} if message.as_str()=="4")));
}
