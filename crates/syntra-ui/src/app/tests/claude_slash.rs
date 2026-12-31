use super::*;

const TEXT: &str = "/orchard:check  \"имя файла\" --local\nстрока 2";

fn review() -> (App, SessionId, Action) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.status.turn = None;
    let conn = c.status.connection.unwrap();
    c.commands = Some((conn, vec!["orchard:check".into()]));
    c.editor.insert(TEXT, false);
    a.take_effects();
    a.confirm_slash(id, conn, "orchard:check", &mut Window::default());
    let p = a.popup.as_ref().unwrap();
    assert!(matches!(p.kind, Panel::ConfirmedSlash(_)));
    assert_eq!(p.entries[p.selected].action, Action::Dismiss);
    assert!(p.entries.iter().any(|e| e.name.contains("Выполнить один раз")));
    let confirm = p.entries.last().unwrap().action.clone();
    (a, id, confirm)
}

#[test]
fn command_refusal_reports_the_specific_blocker_and_preserves_input() {
    for russian in [false, true] {
        for (case, en, ru) in [(0, "connection changed", "Подключение"), (1, "command list", "список команд"), (2, "message queue", "очередь сообщений"), (3, "selecting or pasting", "выбор или вставку"), (4, "Sign-in required", "Требуется вход")]
        {
            let (mut a, id, _) = review();
            a.popup = None;
            a.settings.language = if russian { Language::Russian } else { Language::English };
            let chat = a.chats.get_mut(&id).unwrap();
            let conn = chat.status.connection.unwrap();
            match case {
                0 => chat.status.connection = Some(ConnectionId::fresh()),
                1 => chat.commands = None,
                2 => chat.outbox.state.busy = true,
                3 => chat.attaching = 1,
                _ => {
                    a.setup.insert((ProviderKind::Claude, chat.meta.root.target.clone(), None), ProviderSetup::SignedOut { executable: "cli".into(), command: "claude auth login".into() });
                }
            }
            a.confirm_slash(id, conn, "orchard:check", &mut Window::default());
            let text = &a.toast.as_ref().unwrap().0;
            assert!(text.contains(if russian { ru } else { en }), "{text}");
            assert!(!text.contains("--local") && a.popup.is_none());
            assert_eq!(a.chats[&id].editor.draft.text, TEXT);
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ConfirmedSlash { .. })));
        }
    }
}

#[test]
fn slash_confirmation_expires_on_content_or_session_change() {
    for change in 0..8 {
        let (mut a, id, confirm) = review();
        let c = a.chats.get_mut(&id).unwrap();
        match change {
            0 => c.status.connection = Some(ConnectionId::fresh()),
            1 => c.commands = None,
            2 => c.meta.settings.permissions = PermissionMode::Full,
            3 => c.editor.insert("!", false),
            4 => c.outbox.state.busy = true,
            5 => c.meta.root.path = "D:/Other".into(),
            6 => a.quota = QuotaCache::default(),
            _ => a.popup = None,
        }
        a.run(confirm, Rect::default(), &mut Window::default());
        assert!(a.chats[&id].editor.draft.text.starts_with(TEXT));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::ConfirmedSlash { .. } | Effect::Enqueue { .. })));
    }
}

#[test]
fn confirmation_can_be_consumed_once_and_storage_alone_does_not_clear_draft() {
    let (mut a, id, confirm) = review();
    for _ in 0..2 {
        a.run(confirm.clone(), Rect::default(), &mut Window::default());
    }
    let effects = a.take_effects();
    let [Effect::ConfirmedSlash { connection, submission, .. }] = effects.as_slice() else { panic!() };
    assert_eq!(a.chats[&id].status.connection, Some(*connection));
    assert_eq!(submission.text.as_ref(), TEXT);
    assert_eq!(submission.session, id);
    a.update(Update::SubmissionResult { session: id, message: submission.message.clone(), stored: true });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft.text, TEXT);
    assert!(a.chats[&id].pending.is_some());
    a.update(Update::SubmissionResult { session: id, message: submission.message.clone(), stored: false });
    a.drain();
    assert_eq!(a.chats[&id].editor.draft.text, TEXT);
    assert!(a.chats[&id].pending.is_none());
}

#[test]
fn restored_catalog_does_not_restore_consent() {
    let (mut a, id, confirm) = review();
    let connection = a.chats[&id].status.connection.unwrap();
    for (revision, names) in [(1, vec![]), (2, vec!["orchard:check".into()])] {
        a.update(Update::ProviderCommands { session: id, connection, revision, names });
        a.drain();
    }
    a.run(confirm, Rect::default(), &mut Window::default());
    assert_eq!(a.chats[&id].editor.draft.text, TEXT);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ConfirmedSlash { .. })));
}

#[test]
fn acp_slash_with_leading_whitespace_never_reaches_submission() {
    let mut app = scene(1);
    let id = app.current().unwrap();
    let c = app.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Acp(syntra_core::event::AcpAgent::Qwen);
    c.editor.insert("  /review", false);
    app.take_effects();
    assert!(app.dispatch_slash(id, &mut Window::default()));
    assert_eq!(app.chats[&id].editor.draft.text, "  /review");
    assert!(app.toast.is_some() && app.chats[&id].pending.is_none());
}

#[test]
fn loop_review_warns_about_the_idle_timeout() {
    for russian in [true, false] {
        let mut a = scene(1);
        a.settings.language = if russian { Language::Russian } else { Language::English };
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Claude;
        c.status.turn = None;
        let conn = c.status.connection.unwrap();
        c.commands = Some((conn, vec!["loop".into()]));
        c.editor.insert("/loop 30m check", false);
        a.confirm_slash(id, conn, "loop", &mut Window::default());
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|item| item.name.contains(if russian { "10 минут" } else { "10 idle minutes" })));
    }
}
