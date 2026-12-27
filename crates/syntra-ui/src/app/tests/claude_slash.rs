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
    a.confirm_claude_slash(id, conn, "orchard:check", &mut Window::default());
    let p = a.popup.as_ref().unwrap();
    assert!(matches!(p.kind, Panel::ClaudeSlash(_)));
    assert_eq!(p.entries[p.selected].action, Action::Dismiss);
    assert!(p.entries.iter().any(|e| e.name.contains("Выполнить один раз")));
    let confirm = p.entries.last().unwrap().action.clone();
    (a, id, confirm)
}

#[test]
fn command_refusal_reports_the_specific_blocker_and_preserves_input() {
    for russian in [false, true] {
        for (case, en, ru) in [(0, "connection changed", "Подключение"), (1, "command list", "список команд"), (2, "message queue", "очередь сообщений"), (3, "selecting or pasting", "выбор или вставку")] {
            let (mut a, id, _) = review();
            a.popup = None;
            a.settings.language = if russian { Language::Russian } else { Language::English };
            let chat = a.chats.get_mut(&id).unwrap();
            let conn = chat.status.connection.unwrap();
            match case {
                0 => chat.status.connection = Some(ConnectionId::fresh()),
                1 => chat.commands = None,
                2 => chat.outbox.state.busy = true,
                _ => chat.attaching = 1,
            }
            a.confirm_claude_slash(id, conn, "orchard:check", &mut Window::default());
            let text = &a.toast.as_ref().unwrap().0;
            assert!(text.contains(if russian { ru } else { en }), "{text}");
            assert!(!text.contains("--local") && a.popup.is_none());
            assert_eq!(a.chats[&id].editor.draft.text, TEXT);
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ClaudeSlash { .. })));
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
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::ClaudeSlash { .. } | Effect::Enqueue { .. })));
    }
}

#[test]
fn confirmation_can_be_consumed_once_and_storage_alone_does_not_clear_draft() {
    let (mut a, id, confirm) = review();
    for _ in 0..2 {
        a.run(confirm.clone(), Rect::default(), &mut Window::default());
    }
    let effects = a.take_effects();
    let [Effect::ClaudeSlash { connection, submission }] = effects.as_slice() else { panic!() };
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
