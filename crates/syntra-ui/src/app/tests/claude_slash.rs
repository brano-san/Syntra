use super::*;

#[test]
fn qwen_review_requires_confirmation_and_rejects_unscoped_options() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.settings.acp.insert(AcpAgent::Qwen);
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Qwen;
    chat.status.turn = None;
    let conn = chat.status.connection.unwrap();
    chat.commands = Some((conn, vec!["review".into()]));
    chat.editor.insert("/review", false);
    a.confirm_slash(id, conn, "review", &mut Window::default());
    let p = a.popup.as_ref().unwrap();
    assert!(matches!(p.kind, Panel::ConfirmedSlash(_)));
    assert_eq!(p.entries[p.selected].action, Action::Dismiss);
    assert!(syntra_core::command::confirmed_slash_invocation(ProviderKind::Qwen, "/review --fix").is_none());
}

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
                    a.setup.insert((ProviderKind::Claude, chat.meta.root.target.clone(), None), ProviderSetup::SignedOut { executable: "cli".into(), command: "claude auth login".into(), version: None });
                }
            }
            a.confirm_slash(id, conn, "orchard:check", &mut Window::default());
            let text = &a.notification_host.toast.as_ref().unwrap().0;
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
        a.update(Update::ProviderCommands { session: id, connection, revision, names, help: vec![] });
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
    assert!(app.notification_host.toast.is_some() && app.chats[&id].pending.is_none());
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

fn claude_app(text: &str, busy: bool) -> (App, SessionId) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    let ready = c.status.ready.as_mut().unwrap();
    ready.external_id = c.meta.external_id.clone().unwrap();
    ready.provider_version = Some("2.1.358".into());
    ready.capabilities.resume = true;
    if !busy {
        c.status.turn = None;
    }
    c.commands = Some((c.status.connection.unwrap(), vec!["autocompact".into(), "compact".into()]));
    c.editor.insert(text, false);
    a.take_effects();
    (a, id)
}

fn finish(a: &mut App, id: SessionId, outcome: TurnOutcome) {
    let c = &a.chats[&id];
    let mut status = c.status.clone();
    status.last_finished_turn = Some(status.turn.take().unwrap().id);
    status.last_outcome = Some(outcome);
    status.finished_turns += 1;
    let from = c.revision;
    a.update(Update::Session(Batch { session: id, from, through: from + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
    while !a.queue.is_empty() {
        a.drain();
    }
}

#[test]
fn claude_autocompact_editor_and_native_scope_confirmation() {
    let (mut a, id) = claude_app("/autocompact", false);
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().status.auto_compact = Some((400000, Some(367000)));
    assert!(a.dispatch_slash(id, &mut cx));
    frame(&mut a, 1100.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("367000")));
    assert!(matches!(a.field(), Some(Field::AutoCompact(..))));
    a.event(Event::Text("99k".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.chats[&id].editor.draft.text, "/autocompact");
    key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
    a.event(Event::Text("0.4M".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let popup = a.popup.as_ref().unwrap();
    assert!(popup.entries.iter().any(|row| row.name.contains("других чатов")));
    let confirm = popup.entries.last().unwrap().action.clone();
    a.run(confirm, Rect::default(), &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::ConfirmedSlash{submission,..} if submission.text.as_ref()=="/autocompact 400000")));
}

#[test]
fn claude_commands_queue_once_cancel_or_pause_on_failed_stop_and_identity_change() {
    for text in ["/autocompact 400000", "/compact"] {
        for case in 0..7 {
            let (mut a, id) = claude_app(text, true);
            let mut cx = Window::default();
            assert!(a.dispatch_slash(id, &mut cx));
            let confirm = a.popup.as_ref().unwrap().entries.last().unwrap();
            assert!(confirm.name.contains("после текущего хода"));
            a.run(confirm.action.clone(), Rect::default(), &mut cx);
            let generation = a.chats[&id].outbox.claude.as_ref().unwrap().generation;
            assert!(a.take_effects().is_empty());
            match case {
                1 => a.run(Action::ClaudePanel(id, generation, claude_panel::Op::Cancel), Rect::default(), &mut cx),
                2 => a.chats.get_mut(&id).unwrap().meta.settings.model = Some("new".into()),
                3 => a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId::fresh()),
                4 => a.chats.get_mut(&id).unwrap().command_revision += 1,
                _ => {}
            }
            finish(
                &mut a,
                id,
                match case {
                    5 => TurnOutcome::Interrupted,
                    6 => TurnOutcome::Failed { message: "failed".into() },
                    _ => TurnOutcome::Completed,
                },
            );
            a.advance_claude_queue(id);
            let effects = a.take_effects();
            assert_eq!(effects.iter().filter(|e| matches!(e, Effect::ConfirmedSlash { .. } | Effect::Agent(CommandEnvelope { command: AgentCommand::Compact, .. }))).count(), usize::from(case == 0), "{text} {case}");
            assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
            if case >= 2 {
                assert!(a.chats[&id].outbox.claude.as_ref().unwrap().paused);
            }
        }
    }
}

#[test]
fn claude_idle_resumes_existing_chat_once_and_only_after_review() {
    for external in [true, false] {
        let (mut a, id) = claude_app("/autocompact 400000", false);
        let c = a.chats.get_mut(&id).unwrap();
        c.status.connection = None;
        c.status.link = Link::Idle;
        c.opened = false;
        if !external {
            c.meta.external_id = None;
        }
        let mut cx = Window::default();
        for _ in 0..2 {
            assert!(a.dispatch_slash(id, &mut cx));
        }
        let effects = a.take_effects();
        assert_eq!(effects.iter().filter(|e| matches!(e,Effect::OpenSession{open:Open::Resume(key),..} if Some(key)==a.chats[&id].meta.external_id.as_ref())).count(), usize::from(external));
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Reconnect { .. })).count(), usize::from(external));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::ConfirmedSlash { .. } | Effect::OpenSession { open: Open::New { .. }, .. })));
        if external {
            let c = a.chats.get_mut(&id).unwrap();
            let conn = ConnectionId::fresh();
            c.status.connection = Some(conn);
            c.status.link = Link::Ready;
            c.commands = Some((conn, vec!["autocompact".into()]));
            let generation = c.outbox.claude.as_ref().unwrap().generation;
            a.run(Action::ClaudePanel(id, generation, claude_panel::Op::Resume), Rect::default(), &mut cx);
            assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::ConfirmedSlash(_)));
        }
    }
}

#[test]
fn claude_override_is_an_explicit_chat_edit_and_auto_removes_it() {
    let (mut a, id) = claude_app("/autocompact 400000", false);
    a.chats.get_mut(&id).unwrap().commands = None;
    let mut cx = Window::default();
    for value in [AutoCompact::Tokens(400000), AutoCompact::Auto] {
        let c = a.chats.get_mut(&id).unwrap();
        c.editor.select_all();
        c.editor.insert(&format!("/autocompact {}", value.argument()), false);
        assert!(a.dispatch_slash(id, &mut cx));
        let p = a.chats[&id].outbox.claude.as_ref().unwrap();
        assert_eq!(p.action, Some(claude_panel::Op::Apply(value)));
        a.run(Action::ClaudePanel(id, p.generation, p.action.unwrap()), Rect::default(), &mut cx);
        let effects = a.take_effects();
        assert!(matches!(effects.as_slice(), [Effect::EditSession { edit: SessionEdit::Settings(_), .. }]));
        let settings = a.chats[&id].meta.settings.clone();
        assert_eq!(settings.resume_window.is_some(), value != AutoCompact::Auto);
        a.update(Update::SettingsSaved { session: id, success: true, settled: Some(settings) });
        a.drain();
    }
}

#[test]
fn terminal_and_unknown_commands_stay_inline_and_local_help_runs_while_busy() {
    for text in ["/terminal-setup", "/mispelled", "/help"] {
        let (mut a, id) = claude_app(text, true);
        a.chats.get_mut(&id).unwrap().status.terminal_commands = vec!["terminal-setup".into()].into();
        assert!(a.dispatch_slash(id, &mut Window::default()));
        if text == "/help" {
            assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::Commands(_, suggestions::Listing::Help)));
        } else {
            frame(&mut a, 1200.);
            let reason = if text.contains("terminal") { "терминале" } else { "Неизвестная" };
            assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains(reason)));
            assert_eq!(a.chats[&id].editor.draft.text, text);
            assert!(a.popup.is_none());
        }
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::ConfirmedSlash { .. } | Effect::Enqueue { .. })));
    }
}
