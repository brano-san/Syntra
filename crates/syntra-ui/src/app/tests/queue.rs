use super::*;

#[test]
fn altgr_characters_preserve_side_and_queue_text_without_clipboard_commands() {
    for queue in [true, false] {
        let mut a = scene(1);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        if queue {
            let item = Arc::new(QueueItem { message: "one".into(), draft: Draft::default(), answers: None });
            a.update(Update::QueueEditStarted { session: id, item });
            a.drain();
            assert!(matches!(a.field(), Some(Field::Queue(..))));
        } else {
            assert!(a.open_side(id, ""));
            assert_eq!(a.field(), Some(Field::Side(id)));
        }
        a.event(Event::Text("zdanie s".into()), &mut cx);
        for ch in ['a', 'z', 'y', 'x', 'v', 'c'] {
            key(&mut a, &mut cx, Key::Char(ch), Mods { alt: true, ..Mods::CTRL });
            if ch == 'a' {
                a.event(Event::Text("ą".into()), &mut cx);
            }
        }
        let draft = if let Some(Field::Queue(_, generation)) = a.field() { &a.chats.get_mut(&id).unwrap().outbox.editor(generation).unwrap().draft } else { &a.sides[&id].editor.draft };
        assert_eq!(draft.text, "zdanie są");
        assert_eq!(cx.token, 0);
    }
}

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
fn keyboard_reaches_last_page_and_edits_by_id() {
    let mut a = scene(3);
    a.motion = false;
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let state = QueueView { items: (0..5).map(|i| Arc::new(QueueItem { answers: None, message: i.to_string().into(), draft: Draft { text: format!("visible {i}\nhidden line"), ..Draft::default() } })).collect(), ..Default::default() };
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
        if matches!(&a.focused,Some(Action::Queue(_,m,QueueAction::Edit)) if m.as_str()=="4") {
            break;
        }
    }
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name.contains("hidden line")));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::Queue{message,action:QueueAction::Edit,..} if message.as_str()=="4")));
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
        let (saved, fallback) = a.take_effects().into_iter().find_map(|e| if let Effect::SavePendingDraft { operation: DraftOperation::Submit(_), stored, fallback, .. } = e { Some((stored, fallback)) } else { None }).unwrap();
        assert_eq!(fallback.text, "firstnext");
        assert!(saved.queued.is_empty() && fallback.queued.is_empty());
        assert_eq!(saved.text, "next");
        assert_eq!(saved.cursor, 4);
    }
}

#[test]
fn review_take_then_type_and_close_preserves_both_parts() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(item.clone());
    a.queue_action(id, item.message.clone(), QueueAction::Take(1));
    a.event(Event::Text("next".into()), &mut cx);
    a.event(Event::CloseRequested, &mut cx);
    let (saved, fallback) = a.take_effects().into_iter().find_map(|e| if let Effect::SavePendingDraft { operation: DraftOperation::Take(_), stored, fallback, .. } = e { Some((stored, fallback)) } else { None }).unwrap();
    assert_eq!(fallback.text, "next");
    assert!(saved.queued.is_empty() && fallback.queued.is_empty());
    assert!(saved.revision > 1, "SQLite already has the taken draft at revision 1");
    assert_eq!(saved.text, "queued\nnext");
}

#[test]
fn pending_take_ignores_unrelated_failures_and_unlocks_on_matching_refusal() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(item.clone());
    a.queue_action(id, item.message.clone(), QueueAction::Take(1));
    a.event(Event::Text("next".into()), &mut cx);
    a.update(Update::Failure { session: Some(id), message: "other error".into() });
    a.update(Update::SubmissionResult { session: id, message: "two".into(), stored: false });
    apply_all(&mut a);
    assert!(a.chats[&id].outbox.taking.is_some());
    a.update(Update::Queue { session: id, state: QueueView { busy: true, items: vec![item.clone()], ..Default::default() } });
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: false });
    apply_all(&mut a);
    assert!(a.chats[&id].outbox.taking.is_none());
    assert_eq!(a.chats[&id].editor.draft.text, "next");
    assert!(matches!(a.chats[&id].save_draft(), Effect::SaveDraft { draft, .. } if draft.text == "next"));
}

#[test]
fn take_with_attachments_has_the_same_draft_before_and_after_ack() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let file = Attachment { source: a.chats[&id].meta.root.clone(), image: false, media_type: "text/plain".into() };
    let draft = Draft { text: "из очереди".into(), attachments: vec![file.clone()], ..Default::default() };
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: draft.clone() });
    a.chats.get_mut(&id).unwrap().outbox.state.items.push(item.clone());
    a.queue_action(id, item.message.clone(), QueueAction::Take(1));
    let edit = &mut a.chats.get_mut(&id).unwrap().editor;
    edit.insert("далее", true);
    edit.select("да".len(), false);
    edit.draft.attachments.push(file);
    edit.changed();
    let Effect::SavePendingDraft { stored, fallback, .. } = a.chats[&id].save_draft() else { panic!() };
    assert_eq!(fallback, a.chats[&id].editor.draft);
    a.update(Update::Taken { session: id, draft: Draft { revision: 1, ..draft } });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft, stored);
    assert_eq!(stored.text, "из очереди\nдалее");
    assert_eq!(stored.cursor, "из очереди\nда".len());
    assert_eq!(stored.attachments.len(), 2);
}

#[test]
fn review_take_with_nonempty_draft_is_declined() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let item = Arc::new(QueueItem { answers: None, message: "one".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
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
    assert_eq!(a.chats[&id].next_settings(&[]).permissions, PermissionMode::Plan);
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
    a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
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
    assert_eq!(a.chats[&id].next_settings(models::catalogue(&a.setup, &a.chats[&id].meta)), sub.settings);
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
    assert_eq!(a.chats[&id].next_settings(&[]), sub.settings);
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
    a.update(Update::DeleteResult { session: id, deleted: true });
    a.update(Update::SessionMeta(meta));
    a.update(Update::DeleteResult { session: id, deleted: false });
    apply_all(&mut a);
    assert!(!a.chats.contains_key(&id));
    assert!(!a.deleting.contains_key(&id));
}

#[test]
fn failed_delete_restores_editor_and_accepts_late_queue_receipt_without_resending() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.event(Event::Text("first".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let item = a.chats[&id].outbox.adding.clone().unwrap();
    a.take_effects();
    a.event(Event::Text("next".into()), &mut cx);
    a.show(Panel::Delete(id), Rect::default());
    a.run(Action::Delete(id), Rect::default(), &mut cx);
    let effects = a.take_effects();
    let save = effects.iter().position(|e| matches!(e, Effect::SavePendingDraft { stored, fallback, .. } if stored.text=="next" && fallback.text=="firstnext")).unwrap();
    let delete = effects.iter().position(|e| matches!(e, Effect::DeleteSession { session } if *session==id)).unwrap();
    assert!(save < delete);
    assert!(!a.chats.contains_key(&id));
    a.update(Update::SubmissionResult { session: id, message: item.message.clone(), stored: true });
    a.update(Update::Queue { session: id, state: QueueView { items: vec![item], pause: Some(QueuePause::Connection), ..Default::default() } });
    a.update(Update::Failure { session: Some(id), message: "SQLite abort".into() });
    a.update(Update::DeleteResult { session: id, deleted: false });
    apply_all(&mut a);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.chats[&id].editor.draft.text, "next");
    assert_eq!(a.chats[&id].outbox.state.items[0].draft.text, "first");
    assert_eq!(a.chats[&id].outbox.state.pause, Some(QueuePause::Connection));
    assert!(!a.chats[&id].opened);
    assert!(!a.deleting.contains_key(&id));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Reconnect { .. } | Effect::DeleteSession { .. })));
}

#[test]
fn failed_delete_does_not_redirect_typing_from_the_next_editor() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.event(Event::Text("old draft".into()), &mut cx);
    a.show(Panel::Delete(id), Rect::default());
    a.run(Action::Delete(id), Rect::default(), &mut cx);
    let next = a.current().unwrap();
    assert_ne!(id, next);
    a.event(Event::Text("new".into()), &mut cx);
    a.update(Update::DeleteResult { session: id, deleted: false });
    a.drain();
    a.event(Event::Text(" draft".into()), &mut cx);
    assert_eq!(a.current(), Some(next));
    assert_eq!(a.chats[&next].editor.draft.text, "new draft");
    assert_eq!(a.chats[&id].editor.draft.text, "old draft");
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
        a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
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
        let desired = ProviderSettings { opencode_agent: None, resume_window: None, awaiting_catalog: false, model: Some("id0".into()), effort: Some("xhigh".into()), permissions: PermissionMode::ReadOnly, fast: false };
        assert_eq!(a.chats[&id].next_settings(&[]), desired);
        meta.settings = a.take_effects().into_iter().rev().find_map(|e| if let Effect::EditSession { edit: SessionEdit::Settings(s), .. } = e { Some(s) } else { None }).unwrap();
        let restored = Chat::stored(StoredSession { meta, revision: 1, blocks: 1, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() });
        assert_eq!(restored.next_settings(&[]), desired);
    }
}

#[test]
fn a_queue_without_a_codex_reply_explains_the_wait_and_offers_a_way_out() {
    for russian in [false, true] {
        let mut a = scene(1);
        a.settings.language = if russian { syntra_core::records::Language::Russian } else { syntra_core::records::Language::English };
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().status.turn = None;
        let items = vec![Arc::new(QueueItem { answers: None, message: "next".into(), draft: Draft { text: "queued".into(), ..Default::default() } })];
        let mut show = |waiting, pause| {
            a.update(Update::Queue { session: id, state: QueueView { items: items.clone(), waiting, pause, ..Default::default() } });
            frame(&mut a, 1280.);
            let has = |action: Action| a.surface.actions.iter().any(|(_, shown, _)| *shown == action);
            let queue = |action| Action::Queue(id, "next".into(), action);
            let alert = a.surface.tree.nodes.iter().find(|n| n.role == Role::Alert).map(|n| n.name.to_string());
            let titled = |name: &str| a.surface.tree.nodes.iter().any(|n| n.name == format!("{name} · 1"));
            let title = titled(if waiting {
                a.lang().t(L::QueueWaiting)
            } else if pause.is_some() {
                a.lang().t(L::QueueUnanswered)
            } else {
                a.lang().t(L::QueueTitle)
            });
            (has(queue(QueueAction::Stop)), has(queue(QueueAction::Continue)), has(Action::Reconnect(id)), alert, title)
        };
        let (stop, resume, reconnect, alert, title) = show(true, None);
        assert_eq!((stop, resume, reconnect, title), (true, false, true, true));
        assert!(alert.unwrap().contains(if russian { "Codex не подтвердил сообщение" } else { "Codex has not confirmed the message" }));
        let (stop, resume, reconnect, alert, title) = show(false, Some(QueuePause::Unanswered));
        assert_eq!((stop, resume, reconnect, title), (false, true, true, true));
        assert!(alert.unwrap().contains(if russian { "Codex не подтвердил предыдущее" } else { "Codex did not confirm the previous" }));
        assert_eq!(show(false, None), (false, false, false, None, true));

        a.take_effects();
        a.update(Update::Queue { session: id, state: QueueView { items: items.clone(), waiting: true, ..Default::default() } });
        frame(&mut a, 1280.);
        let mut cx = Window::default();
        a.run(Action::Queue(id, "next".into(), QueueAction::Stop), Rect::default(), &mut cx);
        a.run(Action::Reconnect(id), Rect::default(), &mut cx);
        let effects = a.take_effects();
        assert!(effects.iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Stop, .. })));
        assert!(effects.iter().any(|e| matches!(e, Effect::Reconnect { session } if *session == id)));
    }
}

#[test]
fn stop_reaches_the_runtime_while_the_queue_is_saved_or_edited() {
    for state in ["busy", "editing", "taking", "sent"] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().status.turn = None;
        let item = Arc::new(QueueItem { answers: None, message: "next".into(), draft: Draft { text: "queued".into(), ..Default::default() } });
        a.update(Update::Queue { session: id, state: QueueView { items: vec![item.clone()], waiting: true, busy: state == "busy", ..Default::default() } });
        frame(&mut a, 1280.);
        let stop = Action::Queue(id, "next".into(), QueueAction::Stop);
        assert!(a.surface.actions.iter().any(|(_, shown, _)| *shown == stop));
        let outbox = &mut a.chats.get_mut(&id).unwrap().outbox;
        match state {
            "editing" => {
                outbox.start(&item);
            }
            "taking" => outbox.taking = Some((item.clone(), 1)),
            "sent" => outbox.state = QueueView::default(),
            _ => {}
        }
        a.take_effects();
        a.run(stop, Rect::default(), &mut Window::default());
        assert!(matches!(&a.take_effects()[..], [Effect::Queue { session, message, action: QueueAction::Stop, .. }] if *session == id && message.as_str() == "next"), "{state}");
    }
}

#[test]
fn replies_are_separate_from_composer_and_restored_once_on_failure() {
    use crate::transcript::ReplyMode;
    for mode in [ReplyMode::Queue, ReplyMode::Send] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.status.turn = None;
        c.editor.insert("draft", false);
        a.send_answer(id, mode, "Italian".into(), None).unwrap();
        let message = a.chats[&id].pending_reply.clone().unwrap();
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
        assert!(a.send_answer(id, mode, "French".into(), None).is_err());
        for _ in 0..2 {
            a.update(Update::SubmissionResult { session: id, message: message.clone(), stored: false });
            a.drain();
        }
        assert_eq!(a.chats[&id].editor.draft.text, "draft\nItalian");
    }
}

#[test]
fn live_queue_follows_the_bound_session_during_catalog_refresh() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    let provider = c.meta.provider;
    c.outbox.state.items.push(Arc::new(QueueItem { answers: None, message: "queued".into(), draft: Draft { text: "next".into(), ..Default::default() } }));
    c.status.applied = Some(c.meta.settings.clone());
    let live = c.live().unwrap();
    let facts = syntra_core::target::TargetFacts { os: "linux".into(), registration: None, distro: None, user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() };
    a.hosts.insert(Target::Local, HostStatus::Ready(facts));
    a.setup.insert((provider, Target::Local, None), ProviderSetup::Checking);
    assert_eq!(a.queue_steer(&a.chats[&id]), Some(live));
    a.hosts.remove(&Target::Local);
    assert!(a.queue_steer(&a.chats[&id]).is_none());
}

#[test]
fn stop_and_send_is_offered_only_for_an_answer_that_can_be_stopped() {
    for (index, label) in [(1, "Прервать и отправить"), (0, "Stop and send")] {
        let mut a = scene(1);
        a.settings.language = if index == 1 { Language::Russian } else { Language::English };
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.outbox.state.items.push(Arc::new(QueueItem { answers: None, message: "queued".into(), draft: Draft { text: "next".into(), ..Default::default() } }));
        c.status.applied = Some(c.meta.settings.clone());
        let live = c.live().unwrap();
        c.status.turn.as_mut().unwrap().origin = TurnOrigin::User { message: "request".into() };
        let facts = syntra_core::target::TargetFacts { os: "linux".into(), registration: None, distro: None, user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() };
        a.hosts.insert(Target::Local, HostStatus::Ready(facts));
        let offered = |a: &App| a.surface.tree.nodes.iter().any(|n| n.name == label);
        frame(&mut a, 1280.);
        assert!(offered(&a), "{label}");
        a.take_effects();
        a.queue_action(id, "queued".into(), QueueAction::Now(live.0, live.1.clone()));
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Now(conn, turn), .. } if (*conn, turn.clone()) == live)));
        let change = |a: &mut App, edit: &dyn Fn(&mut Chat)| edit(a.chats.get_mut(&id).unwrap());
        change(&mut a, &|c| c.status.turn.as_mut().unwrap().interrupting = true);
        frame(&mut a, 1280.);
        assert!(!offered(&a));
        a.queue_action(id, "queued".into(), QueueAction::Now(live.0, live.1.clone()));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Queue { .. })));
        change(&mut a, &|c| c.status.turn.as_mut().unwrap().interrupting = false);
        change(&mut a, &|c| c.status.turn.as_mut().unwrap().origin = TurnOrigin::Worker { id: "worker".into() });
        frame(&mut a, 1280.);
        assert!(!offered(&a));
    }
}
