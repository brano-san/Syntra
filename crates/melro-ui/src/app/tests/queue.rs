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

#[test]
fn review_close_with_pending_receipt_saves_only_new_input() {
    for active in [true, false] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let mut cx = Window::default();
        if !active {
            a.chats.get_mut(&id).unwrap().status.turn = None;
        }
        a.event(Event::Text("first".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        let effects = a.take_effects();
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Enqueue { .. } | Effect::Submit(_))).count(), 1);
        a.event(Event::Text("next".into()), &mut cx);
        a.event(Event::CloseRequested, &mut cx);
        let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveDraft { draft, .. } = e { Some(draft) } else { None }).unwrap();
        assert_eq!(saved.text, "next");
        assert_eq!(saved.cursor, 4);
    }
}

#[test]
fn review_take_then_type_and_close_preserves_both_parts() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(item.clone());
    a.queue_action(id, item.message.clone(), QueueAction::Take(1));
    a.event(Event::Text("next".into()), &mut cx);
    a.event(Event::CloseRequested, &mut cx);
    let saved = a.take_effects().into_iter().find_map(|e| if let Effect::SaveDraft { draft, .. } = e { Some(draft) } else { None }).unwrap();
    assert!(saved.revision > 1, "SQLite already has the taken draft at revision 1");
    assert_eq!(saved.text, "queued\nnext");
}

#[test]
fn review_take_with_nonempty_draft_is_declined() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let item = Arc::new(QueueItem { message: "one".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(item.clone());
    a.event(Event::Text("keep".into()), &mut cx);
    a.queue_action(id, item.message.clone(), QueueAction::Take(2));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Queue { .. })));
    assert_eq!(a.chats[&id].editor.draft.text, "keep");
}

#[test]
fn review_stale_metadata_does_not_restore_old_permissions() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let old = a.chats[&id].meta.clone();
    a.choose(id, Choice::Permission(PermissionMode::Plan));
    a.update(Update::SessionMeta(old));
    a.drain();
    assert_eq!(a.chats[&id].next_settings().permissions, PermissionMode::Plan);
}

#[test]
fn review_codex_default_choices_override_previous_values_even_after_report() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut setup = model_setup("gpt");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].id = "base".into();
    }
    a.setup.insert((ProviderKind::Codex, Target::Local), setup);
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Codex;
    c.status.turn = None;
    let mut status = c.status.clone();
    status.applied = Some(ProviderSettings { model: Some("id3".into()), effort: Some("low".into()), ..Default::default() });
    let from = c.revision;
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    a.choose(id, Choice::Effort(None));
    a.update(Update::Session(Batch { session: id, from, through: from + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
    a.drain();
    a.event(Event::Text("send".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let sub = a.take_effects().into_iter().find_map(|e| if let Effect::Submit(sub) = e { Some(sub) } else { None }).unwrap();
    assert_eq!(sub.settings.model.as_deref(), Some("base"));
    assert_eq!(sub.settings.effort.as_deref(), Some("high"));
    assert_eq!(a.chats[&id].next_settings(), sub.settings);
}

#[test]
fn review_claude_selector_shows_what_send_will_set() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.meta.settings = ProviderSettings::default();
    c.status.turn = None;
    c.status.applied = Some(ProviderSettings { model: Some("other".into()), effort: Some("low".into()), ..Default::default() });
    let mut cx = Window::default();
    a.event(Event::Text("send".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let sub = a.take_effects().into_iter().find_map(|e| if let Effect::Submit(sub) = e { Some(sub) } else { None }).unwrap();
    assert_eq!(a.chats[&id].next_settings(), sub.settings);
}

#[test]
fn review_scrolled_away_result_stays_unseen_until_f8() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.current_mut().unwrap().view.reveal(BlockId(0));
    c.notice.fail();
    a.acknowledge(id);
    assert!(a.next_attention().is_some());
    key(&mut a, &mut Window::default(), Key::F(8), Mods::NONE);
    assert!(a.chats[&id].current().unwrap().view.following());
}

#[test]
fn review_answered_question_stops_winning_f8_immediately() {
    let mut a = scene(3);
    let (session, _) = a.next_attention().unwrap();
    let request = a.chats[&session].status.approvals[0].request.clone();
    a.run(Action::Answer(session, request.id, request.options[0].id.clone()), Rect::default(), &mut Window::default());
    assert!(a.chats[&session].status.approvals[0].answered);
    assert_eq!(a.next_attention(), None);
}

#[test]
fn review_late_title_ack_cannot_recreate_deleted_chat() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let meta = a.chats[&id].meta.clone();
    a.show(Panel::Delete(id), Rect::default());
    a.run(Action::Delete(id), Rect::default(), &mut Window::default());
    assert!(!a.chats.contains_key(&id));
    a.update(Update::SessionMeta(meta));
    a.drain();
    assert!(!a.chats.contains_key(&id));
}

#[test]
fn codex_effort_menu_tracks_reported_model_and_persists_explicit_choices() {
    for permission_first in [false, true] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let mut setup = model_setup("gpt");
        if let ProviderSetup::Ready { models, .. } = &mut setup {
            models[1].efforts = vec!["medium".into(), "xhigh".into()];
            models[1].default_effort = Some("medium".into());
        }
        a.setup.insert((ProviderKind::Codex, Target::Local), setup);
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Codex;
        c.meta.settings = ProviderSettings::default();
        c.status.applied = Some(ProviderSettings { model: Some("id0".into()), effort: Some("medium".into()), ..Default::default() });
        let rows = a.model_choices(&a.chats[&id], Selector::Effort);
        assert!(rows.iter().any(|r| r.action == Action::Pick(id, Choice::Effort(Some("xhigh".into())))));
        assert!(!rows.iter().any(|r| r.action == Action::Pick(id, Choice::Effort(Some("low".into())))));
        let permission = Choice::Permission(PermissionMode::ReadOnly);
        if permission_first {
            a.choose(id, permission.clone());
        }
        a.choose(id, Choice::Effort(Some("xhigh".into())));
        if !permission_first {
            a.choose(id, permission);
        }
        let mut meta = a.chats[&id].meta.clone();
        let desired = ProviderSettings { model: Some("id0".into()), effort: Some("xhigh".into()), permissions: PermissionMode::ReadOnly };
        assert_eq!(a.chats[&id].next_settings(), desired);
        meta.settings = a.take_effects().into_iter().rev().find_map(|e| if let Effect::EditSession { edit: SessionEdit::Settings(s), .. } = e { Some(s) } else { None }).unwrap();
        let restored = Chat::stored(StoredSession { meta, revision: 1, blocks: 1, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() });
        assert_eq!(restored.next_settings(), desired);
    }
}
