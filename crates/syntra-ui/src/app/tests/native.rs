use super::*;
use suggestions::Listing;

fn invoke(app: &mut App, command: &str) {
    invoke_with(app, command, &mut Window::default());
}

fn invoke_with(app: &mut App, command: &str, cx: &mut Window) {
    app.popup = None;
    let id = app.current().unwrap();
    let chat = app.chats.get_mut(&id).unwrap();
    chat.editor.select_all();
    chat.editor.insert(command, false);
    assert!(app.dispatch_slash(id, cx));
    assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::SideAsk { .. })));
}

#[test]
fn slash_choices_open_the_requested_settings_page() {
    use preferences::Page;
    for language in [Language::Russian, Language::English] {
        for (command, page) in [("/theme", Page::Appearance), ("/notifications", Page::Alerts), ("/doctor", Page::Hosts), ("/checkup", Page::Hosts), ("/config", Page::General)] {
            let mut a = scene(1);
            a.settings.language = language;
            let mut cx = Window::default();
            let id = a.current().unwrap();
            a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
            frame(&mut a, 1280.);
            a.event(Event::Text(command.into()), &mut cx);
            assert!(a.suggestions.is_some(), "{command}");
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            frame(&mut a, 1280.);
            assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
            let tab = button(&a, &Action::Setting(Setting::Page(page)));
            let selected = a.surface.tree.nodes.iter().find(|n| n.role == Role::Tab && n.bounds == tab).unwrap();
            assert_eq!(selected.selected, Some(true), "{command}");
            if page == Page::Hosts && language == Language::English {
                let registry = include_str!("../../../../../docs/providers/slash-commands.tsv");
                let row = registry.lines().map(|line| line.split('\t').collect::<Vec<_>>()).find(|r| r[0] == "claude" && r[5] == command).unwrap();
                assert_eq!(row[6], selected.name, "{command}");
            }
        }
    }
}

#[test]
fn export_copies_only_dialogue_and_refuses_partial_history_or_clipboard_failure() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().meta.provider = provider;
        let mut cx = Window::default();
        invoke_with(&mut a, "/export", &mut cx);
        assert!(cx.copied.starts_with("## Вы\n\nПроверь, что осталось"));
        assert!(cx.copied.contains(&format!("## {}\n\n**Что уже проверено**", provider.label())));
        assert!(!cx.copied.contains("cargo test"));
        assert!(!cx.copied.contains("Tests passed"));
        assert!(a.chats[&id].editor.draft.text.is_empty());
        cx.copied = "previous".into();
        cx.clipboard_failed = true;
        invoke_with(&mut a, "/export", &mut cx);
        assert_eq!(a.chats[&id].editor.draft.text, "/export");
        assert_eq!(cx.copied, "previous");
        cx.clipboard_failed = false;
        let chat = a.chats.get_mut(&id).unwrap();
        let doc = &mut chat.current_mut().unwrap().document;
        doc.shed(0, 1..doc.len() as u32);
        for cmd in ["/export", "/export filename.md"] {
            invoke_with(&mut a, cmd, &mut cx);
            assert_eq!(a.chats[&id].editor.draft.text, cmd);
            assert_eq!(cx.copied, "previous");
        }
    }
}

#[test]
fn an_unavailable_file_dialog_is_reported_and_a_cancelled_one_is_not() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Picked { token: cx.token, paths: Vec::new() }, &mut cx);
    assert!(a.notification_host.toast.is_none() && a.requests.is_empty());
    a.run(Action::Add(None), Rect::default(), &mut cx);
    let token = cx.token;
    a.event(Event::PickFailed { token: token + 1 }, &mut cx);
    assert!(a.notification_host.toast.is_none() && !a.requests.is_empty());
    a.event(Event::PickFailed { token }, &mut cx);
    assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::NoSystemDialog));
    assert!(a.requests.is_empty());
}

#[test]
fn export_cancellation_targets_only_the_active_file_and_preserves_input() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    invoke_with(&mut a, "/export file", &mut cx);
    a.run(Action::PickExport(id), Rect::default(), &mut cx);
    let token = cx.token;
    a.event(Event::Picked { token, paths: vec!["chat.md".into()] }, &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::ExportChat { request, .. } if *request == token)));
    a.update(Update::Exported { request: token + 1, result: ExportResult::Failed });
    frame(&mut a, 1280.);
    assert!(matches!(a.exporting, Some((owner, request, _)) if owner == id && request == token));
    a.run(Action::CancelExport(token + 1), Rect::default(), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::CancelExport(_))));
    a.run(Action::CancelExport(token), Rect::default(), &mut cx);
    assert!(a.take_effects().contains(&Effect::CancelExport(token)));
    a.update(Update::Exported { request: token, result: ExportResult::Cancelled });
    frame(&mut a, 1280.);
    assert!(a.exporting.is_none());
    assert_eq!(a.chats[&id].editor.draft.text, "/export file");
}

#[test]
fn raw_preserves_markdown_and_never_uses_an_older_answer_in_place_of_missing_text() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    let doc = &chat.current().unwrap().document;
    let latest = doc.metas().iter().rposition(|meta| meta.kind == syntra_core::transcript::BlockKind::Assistant).unwrap() as u32;
    let Body::Assistant { text, .. } = &doc.block(BlockId(latest)).unwrap().body else { panic!() };
    let original = text.clone();
    invoke_with(&mut a, "/raw", &mut cx);
    assert_eq!(cx.copied, original);
    assert!(a.chats[&id].editor.draft.text.is_empty());
    cx.copied = "previous".into();
    a.chats.get_mut(&id).unwrap().current_mut().unwrap().document.shed(0, 0..latest);
    invoke_with(&mut a, "/raw", &mut cx);
    assert_eq!(cx.copied, "previous");
    assert_eq!(a.chats[&id].editor.draft.text, "/raw");
}

#[test]
fn cd_uses_a_unique_workspace_on_the_same_target_and_keeps_rejected_input() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let mut a = scene(0);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = provider;
        c.meta.root.target = Target::wsl("guid", "Ubuntu", "dev");
        let path = "/home/dev/рабочая папка";
        a.projects[1].workspaces[1].root.path = path.into();
        a.projects[2].workspaces[0].root.path = path.into();
        invoke(&mut a, "/cd");
        let options: Vec<_> = a
            .popup
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .filter_map(|row| match row.action {
                Action::Pick(_, Choice::Workspace(_, workspace)) => Some(workspace),
                _ => None,
            })
            .collect();
        assert_eq!(options, [WorkspaceId(11), WorkspaceId(12), WorkspaceId(13)]);
        let valid = format!("/cd \"{path}\"");
        invoke(&mut a, &valid);
        assert_eq!(a.chats[&id].meta.workspace, WorkspaceId(12));
        assert_eq!(a.chats[&id].meta.root, a.projects[1].workspaces[1].root);
        assert!(a.chats[&id].editor.draft.text.is_empty());
        a.projects[2].workspaces[1].root.path = path.into();
        for rejected in ["/cd D:/Projects/Syntra", "/cd /tmp/missing", &valid] {
            invoke(&mut a, rejected);
            assert_eq!(a.chats[&id].editor.draft.text, rejected);
            assert_eq!(a.chats[&id].meta.workspace, WorkspaceId(12));
        }
        let c = a.chats.get_mut(&id).unwrap();
        c.started = true;
        for denied in ["/cd /home/dev/Syntra", "/cd", "/project", "/local"] {
            invoke(&mut a, denied);
            assert!(a.popup.is_none());
            assert_eq!(a.chats[&id].editor.draft.text, denied);
            assert_eq!(a.chats[&id].meta.workspace, WorkspaceId(12));
        }
    }
}

#[test]
fn workspace_and_sign_in_pickers_remain_explicit_and_target_scoped() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.meta.root.target = Target::wsl("guid", "Ubuntu", "dev");
    invoke(&mut a, "/login");
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.kind, Panel::Setup(id));
    assert!(popup.entries.iter().any(|i| i.action == Action::Check(a.chats[&id].meta.root.target.clone())));
    invoke(&mut a, "/project");
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Codex;
    a.projects[0].archived = true;
    invoke(&mut a, "/local");
    let workspaces = a
        .popup
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .filter_map(|item| match item.action {
            Action::Pick(_, Choice::Workspace(_, workspace)) => Some(workspace),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(workspaces, [WorkspaceId(2), WorkspaceId(3)]);
    assert!(!a.chats[&id].meta.root.target.is_local());
}

#[test]
fn stop_and_clean_only_confirm_current_codex_terminals() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    let connection = chat.status.connection.unwrap();
    let turn = chat.live().unwrap();
    chat.workers.upsert(worker("child-term", "child terminal", WorkerKind::Task, Some("builder")));
    let mut provisional = worker("pending", "provisional", WorkerKind::Task, None);
    provisional.can_stop = false;
    chat.workers.upsert(provisional);
    for cmd in ["/stop", "/clean"] {
        invoke(&mut a, cmd);
        let runs = vec![WorkerRun { id: "test".into(), run: 1 }];
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.kind, Panel::Confirm(id, connection, WorkerKind::Task, runs.clone()));
        assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
        let action = popup.entries[1].action.clone();
        assert_eq!(action, Action::StopGroup(id, connection, WorkerKind::Task, runs.clone()));
        a.run(action, Rect::default(), &mut Window::default());
        let effects = a.take_effects();
        assert!(matches!(effects.as_slice(), [Effect::Agent(CommandEnvelope { session, connection: conn, command: AgentCommand::StopWorkers { kind: WorkerKind::Task, confirmed } })] if (*session, *conn) == (id, connection) && confirmed == &runs));
        assert_eq!(a.chats[&id].live().unwrap(), turn);
    }
    for (provider, link, can_stop) in [(ProviderKind::Claude, Link::Ready, true), (ProviderKind::Codex, Link::Connecting, true), (ProviderKind::Codex, Link::Ready, false)] {
        let chat = a.chats.get_mut(&id).unwrap();
        chat.meta.provider = provider;
        chat.status.link = link;
        chat.status.ready.as_mut().unwrap().capabilities.stop_worker = can_stop;
        for command in ["/stop", "/clean"] {
            if provider == ProviderKind::Claude && command == "/stop" {
                continue;
            }
            invoke(&mut a, command);
            assert!(a.popup.is_none());
            assert_eq!(a.chats[&id].editor.draft.text, command);
        }
    }
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.status.turn = None;
    invoke(&mut a, "/stop");
    assert!(a.popup.is_none());
    assert_eq!(a.chats[&id].editor.draft.text, "/stop");
}

#[test]
fn native_reports_render_local_context_activity_and_diagnostics_without_model_calls() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.status.context = Some(ContextUsage { used_tokens: 32, window_tokens: Some(128) });
    let doc = &mut chat.current_mut().unwrap().document;
    let warning = BlockId(doc.len() as u32);
    let block = Arc::new(syntra_core::transcript::Block { id: warning, at_ms: 0, revision: 1, body: Body::Notice { text: "Disconnected from tooling".into(), severity: Severity::Warning, detail: None } });
    doc.apply(Patch::Put { meta: syntra_core::document::BlockMeta::of(&block), block });
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
        invoke(&mut a, "/context all");
        for width in [420., 1200.] {
            frame(&mut a, width);
            assert!(a.surface.tree.nodes.iter().any(|node| node.name == a.lang().t(L::SlashTokens) && node.value.as_deref() == Some("32 / 128")));
            assert!(a.surface.tree.nodes.iter().any(|node| node.value.as_deref() == Some(if language == Language::Russian { "96 · 75,0%" } else { "96 · 75.0%" })));
        }
        for provider in [ProviderKind::Claude, ProviderKind::Codex] {
            a.chats.get_mut(&id).unwrap().meta.provider = provider;
            invoke(&mut a, "/recap");
            assert!(a.popup.as_ref().unwrap().entries.iter().any(|item| matches!(item.action, Action::Reveal(s, Some(_)) if s == id)));
        }
        invoke(&mut a, "/agents");
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|item| item.action == Action::Stream(id, Some("builder".into()))));
        assert!(rows.iter().all(|item| item.action != Action::Stream(id, Some("test".into()))));
        invoke(&mut a, "/warnings");
        frame(&mut a, 660.);
        assert!(a.surface.tree.nodes.iter().any(|node| node.name == "Disconnected from tooling"));
        assert_eq!(a.popup.as_ref().unwrap().entries[0].action, Action::Reveal(id, Some(warning)));
        invoke(&mut a, "/debug-config");
        frame(&mut a, 700.);
        assert!(a.surface.tree.nodes.iter().any(|node| node.name == a.lang().t(L::Applied)));
        assert!(a.surface.tree.nodes.iter().any(|node| node.name == a.lang().t(L::SlashSavedConfig)));
    }
}

#[test]
fn context_button_opens_the_same_local_report_by_mouse_keyboard_and_slash() {
    for language in [Language::Russian, Language::English] {
        for provider in ProviderKind::ALL {
            let mut a = scene(1);
            a.settings.zcode = provider == ProviderKind::ZCode;
            a.settings.antigravity = provider == ProviderKind::Antigravity;
            if let ProviderKind::Acp(agent) = provider {
                a.settings.acp.insert(agent);
            }
            a.settings.language = language;
            let id = a.current().unwrap();
            let c = a.chats.get_mut(&id).unwrap();
            c.meta.provider = provider;
            c.status.context = Some(ContextUsage { used_tokens: 82, window_tokens: Some(100) });
            c.editor.insert("draft", false);
            let mut cx = Window::default();
            let action = suggestions::Report::Context.open(id);
            let label = if language == Language::Russian { "Свободно 18%" } else { "18% free" };
            for keyboard in [false, true] {
                frame(&mut a, 1460.);
                let r = button(&a, &action);
                assert!(r.w > 30.);
                assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.bounds == r && n.focusable && n.name.contains(label)));
                assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.bounds == r && n.help.as_deref().is_some_and(|s| s.contains("82%") && s.contains("82 / 100"))));
                assert!(button(&a, &Action::Open(Panel::Select(id, Selector::Effort))).right() <= r.x);
                assert!(button(&a, &Action::Open(Panel::Select(id, Selector::Permission))).x >= r.right());
                if keyboard {
                    a.focus = Region::Composer;
                    a.focused = Some(Action::Open(Panel::Select(id, Selector::Effort)));
                    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
                    assert_eq!(a.focused.as_ref(), Some(&action));
                    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
                } else {
                    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
                    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
                    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
                }
                let popup = a.popup.as_ref().unwrap();
                assert_eq!(Action::Open(popup.kind.clone()), action);
                assert_eq!(popup.entries[0].value.as_deref(), Some("82 / 100"));
                assert_eq!(popup.entries[1].value.as_deref(), Some(if language == Language::Russian { "18 · 18,0%" } else { "18 · 18.0%" }));
                assert_eq!(a.chats[&id].editor.draft.text, "draft");
                assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::RefreshQuota { .. } | Effect::RefreshSetup { .. })));
                key(&mut a, &mut cx, Key::Escape, Mods::NONE);
            }
            invoke(&mut a, "/context");
            assert_eq!(Action::Open(a.popup.as_ref().unwrap().kind.clone()), action);
        }
    }
}

#[test]
fn context_handles_unknown_zero_overflow_pending_and_reported_models() {
    for provider in ProviderKind::ALL {
        let mut a = scene(1);
        a.settings.zcode = provider == ProviderKind::ZCode;
        a.settings.antigravity = provider == ProviderKind::Antigravity;
        if let ProviderKind::Acp(agent) = provider {
            a.settings.acp.insert(agent);
        }
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().meta.provider = provider;
        let action = suggestions::Report::Context.open(id);
        for (window, percent) in [(None, None), (Some(0), None), (Some(50), Some("0.0%")), (Some(120), Some("31.7%"))] {
            a.chats.get_mut(&id).unwrap().status.context = Some(ContextUsage { used_tokens: 82, window_tokens: window });
            frame(&mut a, 1150.);
            let rect = button(&a, &action);
            let name = &a.surface.tree.nodes.iter().find(|n| n.bounds == rect && n.role == Role::Button).unwrap().name;
            let rows = a.command_entries(id, Listing::Native(suggestions::Report::Context));
            if let Some(percent) = percent {
                let compact = percent.replace(".0%", "%");
                let compact = if a.lang().0 { compact.replace('.', ",") } else { compact };
                assert!(name.contains(&compact));
                let localized = if a.lang().0 { percent.replace('.', ",") } else { percent.into() };
                assert!(rows[1].value.as_ref().unwrap().ends_with(&localized));
            } else {
                assert!(name.contains("82") && !name.contains('%'));
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].value.as_deref(), Some("82"));
            }
        }
        let c = a.chats.get_mut(&id).unwrap();
        let initial = c.meta.settings.model.replace("other".to_owned());
        assert!(c.context_usage(&[]).is_none());
        c.meta.settings.model = initial;
        c.status.effective_model = Some("different".to_owned());
        assert!(c.context_usage(&[]).is_none());
        frame(&mut a, 1150.);
        let meter = button(&a, &action);
        let name = &a.surface.tree.nodes.iter().find(|n| n.bounds == meter && n.role == Role::Button).unwrap().name;
        assert!(name.contains(a.lang().t(L::NoData)) && !name.contains('%'));
        let rows = a.command_entries(id, Listing::Native(suggestions::Report::Context));
        assert_eq!(rows[0].value.as_deref(), Some(a.lang().t(L::NoData)));
        assert_eq!(rows.len(), 2);
    }
}

#[test]
fn context_panel_tracks_its_own_pane_and_returns_focus_across_scales() {
    let mut a = scene(3);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let action = suggestions::Report::Context.open(id);
    let mut gfx = Gfx::new(TestText, 1024);
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        a.chats.get_mut(&id).unwrap().status.context = Some(ContextUsage { used_tokens: 12345, window_tokens: Some(200000) });
        frame(&mut a, 1780.);
        let anchor = button(&a, &action);
        a.run(action.clone(), anchor, &mut cx);
        for (scale, width) in [(1., 1780.), (1.25, 1150.), (1.5, 1470.), (2., 1720.)] {
            a.event(Event::ScaleChanged(scale), &mut cx);
            a.frame(&mut gfx, FrameInfo { scale, ..info(width * scale, 780. * scale) });
            let anchor = button(&a, &action);
            let pane = rect(a.solved.area(a.layout.focused()).unwrap());
            let menu = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu && n.name == a.lang().t(L::ChatContext)).unwrap().bounds;
            assert!(menu.x >= pane.x + 8. * scale - 0.1 && menu.right() <= pane.right() - 8. * scale + 0.1);
            assert!((menu.w - (320. * scale).min(pane.w - 16. * scale)).abs() < 0.1);
            assert!((anchor.y - menu.bottom() - 6. * scale).abs() < 0.1);
            let counts = if language == Language::Russian { "12\u{a0}345 / 200\u{a0}000" } else { "12,345 / 200,000" };
            assert_eq!(a.popup.as_ref().unwrap().entries[0].value.as_deref(), Some(counts));
        }
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert!(a.popup.is_none());
        assert_eq!(a.focused.as_ref(), Some(&action));
        frame(&mut a, 1500.);
        a.run(action.clone(), button(&a, &action), &mut cx);
        a.settings.footer.context = false;
        frame(&mut a, 1500.);
        assert!(a.popup.is_none());
        a.settings.footer.context = true;
    }
}

#[test]
fn native_compaction_does_not_depend_on_a_context_reading() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = provider;
        c.status.turn = None;
        c.status.context = None;
        let connection = c.status.connection.unwrap();
        c.commands = Some((connection, vec!["compact".into()]));
        c.editor.insert("/compact", false);
        assert!(a.dispatch_slash(id, &mut Window::default()));
        let effects = a.take_effects();
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Agent(CommandEnvelope { session, connection: current, command: AgentCommand::Compact }) if *session == id && *current == connection)).count(), 1);
        assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
        assert!(a.chats[&id].editor.draft.text.is_empty());
    }
}

#[test]
fn stop_recovery_needs_confirmation_and_keeps_the_draft() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.editor.insert("draft", false);
    chat.status.turn.as_mut().unwrap().interrupting = true;
    chat.status.stop_unconfirmed = true;
    let (conn, turn) = chat.live().unwrap();
    let mut cx = Window::default();
    let end = Action::EndUnconfirmed(id, conn, turn.clone());
    let show = Action::Open(Panel::EndUnconfirmed(id, conn, turn));
    for width in [340., 1240.] {
        frame(&mut a, width);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name == "Остановка не подтверждена"));
        let anchor = button(&a, &show);
        a.run(end.clone(), anchor, &mut cx);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::EndUnconfirmed { .. })));
        a.run(show.clone(), anchor, &mut cx);
        let popup = a.popup.as_ref().unwrap();
        assert!(popup.confirmation());
        assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert!(a.popup.is_none());
        assert_eq!(a.chats[&id].editor.draft.text, "draft");
    }
    a.run(show.clone(), button(&a, &show), &mut cx);
    a.run(end, Rect::default(), &mut cx);
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::EndUnconfirmed { .. })).count(), 1);
}

#[test]
fn context_in_four_narrow_panes_retains_accessible_names_without_overlapping_controls() {
    let mut a = scene(3);
    for c in a.chats.values_mut() {
        c.status.context = Some(ContextUsage { used_tokens: 82, window_tokens: Some(100) });
    }
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        frame(&mut a, 1080.);
        let name = a.lang().t(L::SlashTokens);
        let buttons = a.surface.tree.nodes.iter().filter(|n| n.role == Role::Button && n.name.starts_with(name)).collect::<Vec<_>>();
        assert_eq!(buttons.len(), 4);
        for node in buttons {
            assert!(node.focusable && node.name.contains("18%") && node.bounds.w > 30.1);
            assert!(a.surface.tree.nodes.iter().filter(|n| n.role == Role::Button && n.id != node.id).all(|n| overlap(n.bounds, node.bounds).w < 0.1 || overlap(n.bounds, node.bounds).h < 0.1));
        }
    }
}

#[test]
fn copy_distinguishes_invalid_numbers_missing_replies_and_failed_clipboard_writes() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        let mut cx = Window { copied: "sentinel".into(), ..Window::default() };
        for (command, hint) in [("/copy 0", "/copy 2"), ("/copy nope", "/copy 2"), ("/copy 999", "256"), ("/context wrong", "/context all"), ("/export wrong", "/export file")] {
            invoke_with(&mut a, command, &mut cx);
            assert_eq!(cx.copied, "sentinel");
            assert!(cx.announcement.is_empty());
            let message = &a.notification_host.toast.as_ref().unwrap().0;
            assert!(message.contains(hint), "{command}: {message}");
            assert_ne!(message, a.lang().t(L::Clipboard));
            assert_eq!(a.chats[&id].editor.draft.text, command);
        }
        cx.clipboard_failed = true;
        invoke_with(&mut a, "/copy", &mut cx);
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::Clipboard));
        assert_eq!(cx.copied, "sentinel");
        assert_eq!(a.chats[&id].editor.draft.text, "/copy");
    }
}

#[test]
fn export_failures_announce_the_cause_in_the_selected_language_and_preserve_the_draft() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
        let draft = a.chats[&id].editor.draft.clone();
        for (result, en, ru) in [
            (ExportResult::InvalidPath, ".md", ".md"),
            (ExportResult::MissingDirectory, "missing", "не найдена"),
            (ExportResult::Denied, "write access", "прав на запись"),
            (ExportResult::DiskFull, "space", "места"),
            (ExportResult::UnsupportedDestination, "hard links", "жёсткие ссылки"),
            (ExportResult::HistoryRead, "chat history", "историю"),
            (ExportResult::Busy, "queue", "Очередь"),
        ] {
            a.exporting = Some((id, 100, draft.revision));
            a.update(Update::Exported { request: 100, result });
            let expected = if a.lang().0 { ru } else { en };
            for width in [460., 1280.] {
                frame(&mut a, width);
                assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert && n.name.contains(expected) && n.bounds.w <= width));
            }
            assert!(a.exporting.is_none());
            assert_eq!(a.chats[&id].editor.draft, draft);
        }
    }
}
