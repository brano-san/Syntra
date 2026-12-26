use super::*;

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
fn raw_preserves_markdown_and_never_uses_an_older_answer_in_place_of_missing_text() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Codex;
    let doc = &chat.current().unwrap().document;
    let latest = doc.len() as u32 - 1;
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
        let action = popup.entries[0].action.clone();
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
            invoke(&mut a, command);
            assert!(a.popup.is_none());
            assert_eq!(a.chats[&id].editor.draft.text, command);
        }
    }
    let chat = a.chats.get_mut(&id).unwrap();
    chat.meta.provider = ProviderKind::Claude;
    chat.status.turn = None;
    invoke(&mut a, "/stop");
    let popup = a.popup.as_ref().unwrap();
    assert!(matches!(popup.kind, Panel::Commands(_, suggestions::Listing::External(_))));
    assert!(popup.entries.iter().all(|i| matches!(i.action, Action::Disabled | Action::Dismiss | Action::CopyCommand(_))));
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
            assert!(a.surface.tree.nodes.iter().any(|node| node.value.as_deref() == Some("96 · 75.0%")));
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
