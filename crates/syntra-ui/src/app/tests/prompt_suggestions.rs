use super::*;

const TEXT: &str = "Проверь восстановление после потери соединения";

fn running(provider: ProviderKind) -> (App, SessionId, ConnectionId) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = provider;
    let connection = chat.status.connection.unwrap();
    (a, id, connection)
}

fn publish(a: &mut App, session: SessionId, update: impl FnOnce(&mut SessionStatus)) {
    let chat = &a.chats[&session];
    let mut status = chat.status.clone();
    update(&mut status);
    let from = chat.revision;
    a.update(Update::Session(Batch { session, from, through: from + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
    a.drain();
}

fn finish(a: &mut App, id: SessionId, turn: &str) {
    publish(a, id, |s| {
        s.turn = None;
        s.last_outcome = Some(TurnOutcome::Completed);
        s.finished_turns += 1;
        s.last_finished_turn = Some(turn.into());
    });
}

fn offer(a: &mut App, session: SessionId, connection: ConnectionId, turn: &str) {
    a.update(Update::PromptSuggestion { session, connection, turn: turn.into(), text: TEXT.into() });
    a.drain();
}

fn shown(a: &App) -> bool {
    a.surface.tree.nodes.iter().any(|n| n.role == Role::Edit && n.value.as_deref() == Some("") && n.help.as_deref().is_some_and(|s| s.contains(TEXT) && s.contains("Tab") && s.contains("Esc")))
}

#[test]
fn claude_suggestion_waits_for_the_turn_while_the_index_is_loading() {
    let (mut a, id, connection) = running(ProviderKind::Claude);
    let c = a.chats.get_mut(&id).unwrap();
    c.streams.get_mut(&Scope::Foreground).unwrap().loading = true;
    let through = c.revision + 1;
    finish(&mut a, id, "loaded");
    offer(&mut a, id, connection, "loaded");
    assert!(a.chats[&id].held_prompt.is_some());
    a.update(Update::Index { session: id, stream: Scope::Foreground, through, metas: vec![] });
    frame(&mut a, 1080.);
    assert!(shown(&a));
    assert!(a.chats[&id].held_prompt.is_none());
}

#[test]
fn both_providers_offer_an_editable_draft_only_once_and_only_codex_needs_a_request() {
    for provider in ProviderKind::ALL {
        let (mut a, id, connection) = running(provider);
        let mut cx = Window::default();
        finish(&mut a, id, "turn-1");
        publish(&mut a, id, |_| {});
        let requests = a.take_effects().into_iter().filter(|e| matches!(e, Effect::SuggestPrompt { session, connection: c, turn } if *session == id && *c == connection && turn.as_str() == "turn-1")).count();
        assert_eq!(requests, usize::from(provider == ProviderKind::Codex));
        offer(&mut a, id, connection, "turn-1");
        for width in [340., 1240.] {
            frame(&mut a, width);
            assert!(shown(&a));
            assert!(!a.surface.actions.iter().any(|(_, act, _)| *act == Action::Submit(id, None)));
        }
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(a.chats[&id].editor.draft, Draft::default());
        key(&mut a, &mut cx, Key::Tab, Mods::NONE);
        let editor = &a.chats[&id].editor;
        assert_eq!(editor.draft.text, TEXT);
        assert_eq!(editor.draft.cursor, TEXT.len());
        assert!(editor.due.is_some());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::Enqueue { .. })));
        key(&mut a, &mut cx, Key::Char('z'), Mods::CTRL);
        offer(&mut a, id, connection, "turn-1");
        frame(&mut a, 960.);
        assert!(!shown(&a));
        assert!(a.chats[&id].editor.draft.text.is_empty());
    }
}

#[test]
fn typing_preedit_attachment_dismissal_and_queued_messages_suppress_delayed_suggestions() {
    for case in 0..5 {
        let (mut a, id, connection) = running(ProviderKind::Codex);
        let mut cx = Window::default();
        finish(&mut a, id, "turn-1");
        match case {
            0 => {
                a.event(Event::Text("x".into()), &mut cx);
                key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
            }
            1 => {
                a.event(Event::Preedit(Preedit { text: "あ".into(), ..Default::default() }), &mut cx);
                a.event(Event::Preedit(Preedit::default()), &mut cx);
            }
            2 => {
                frame(&mut a, 1080.);
                a.event(Event::Files { x: 880., y: 430., phase: DropPhase::Drop, paths: vec!["a.png".into()] }, &mut cx);
                assert_eq!(a.chats[&id].attaching, 1);
                a.update(Update::Attached { session: id, attachments: vec![] });
            }
            3 => {
                offer(&mut a, id, connection, "turn-1");
                key(&mut a, &mut cx, Key::Escape, Mods::NONE);
            }
            _ => {
                let item = Arc::new(QueueItem { message: "next".into(), draft: Draft::default() });
                a.update(Update::Queue { session: id, state: QueueView { items: vec![item], ..Default::default() } });
                a.update(Update::Queue { session: id, state: QueueView::default() });
            }
        }
        offer(&mut a, id, connection, "turn-1");
        frame(&mut a, 980.);
        assert!(!shown(&a), "{case}");
        assert!(a.chats[&id].editor.draft.text.is_empty());
    }
}

#[test]
fn stale_connection_session_and_turn_are_ignored_and_menu_keeps_its_keys() {
    let (mut a, id, connection) = running(ProviderKind::Claude);
    let mut cx = Window::default();
    finish(&mut a, id, "turn-1");
    finish(&mut a, id, "turn-2");
    offer(&mut a, id, ConnectionId::fresh(), "turn-2");
    offer(&mut a, SessionId::fresh(), connection, "turn-2");
    offer(&mut a, id, connection, "turn-1");
    frame(&mut a, 980.);
    assert!(!shown(&a));
    offer(&mut a, id, connection, "turn-2");
    a.show(Panel::Chat(id), Rect::default());
    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 980.);
    assert!(shown(&a));
    key(&mut a, &mut cx, Key::Tab, Mods::SHIFT);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    a.focus_field(Field::Composer(id));
    publish(&mut a, id, |s| s.connection = Some(ConnectionId::fresh()));
    frame(&mut a, 980.);
    assert!(!shown(&a));
}

#[test]
fn suggestions_default_on_explain_usage_and_only_request_for_idle_empty_composers() {
    assert!(Settings::default().prompt_suggestions);
    for lang in [Language::Russian, Language::English] {
        let (mut a, id, connection) = running(ProviderKind::Codex);
        a.settings.language = lang;
        finish(&mut a, id, "turn-1");
        offer(&mut a, id, connection, "turn-1");
        a.show(Panel::Settings, Rect::default());
        a.category(preferences::Page::Chat);
        let row = a.popup.as_ref().unwrap().entries.iter().find(|r| r.action == Action::Setting(Setting::PromptSuggestions)).unwrap();
        assert!(row.detail.contains(if lang == Language::Russian { "лимит" } else { "usage limits" }));
        a.setting(Setting::PromptSuggestions);
        a.popup = None;
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SaveSettings(s) if !s.prompt_suggestions)));
        finish(&mut a, id, "turn-2");
        a.setting(Setting::PromptSuggestions);
        offer(&mut a, id, connection, "turn-2");
        frame(&mut a, 1120.);
        assert!(!shown(&a));
        a.event(Event::Text("draft".into()), &mut Window::default());
        finish(&mut a, id, "turn-3");
        offer(&mut a, id, connection, "turn-3");
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SuggestPrompt { .. })));
    }
}
