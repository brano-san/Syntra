use super::*;
use super::super::import::Choice as Pick;
use syntra_core::history::{Listing, Preview};
use syntra_core::records::HistorySource;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

#[test]
fn focus_discovery_is_opt_in_and_discards_late_results_after_opt_out() {
    let mut app = scene(1);
    let mut window = Window::default();
    let focus = |app: &mut App, window: &mut Window| {
        app.event(Event::Focus(false), window);
        app.event(Event::Focus(true), window);
        app.take_effects().into_iter().find_map(|effect| match effect {
            Effect::DiscoverHistory { request, workspaces } => Some((request, workspaces)),
            _ => None,
        })
    };
    assert!(focus(&mut app, &mut window).is_none());
    app.setting(preferences::Setting::DiscoverHistory);
    app.projects[1].archived = true;
    app.hosts.clear();
    let (request, workspaces) = focus(&mut app, &mut window).unwrap();
    assert_eq!(focus(&mut app, &mut window).unwrap().0, request);
    assert_eq!(workspaces.len(), 2);
    assert!(workspaces.iter().all(|w| w.root.target.is_local()));
    app.setting(preferences::Setting::DiscoverHistory);
    let workspace = workspaces[0].clone();
    let mut listing = Listing::default();
    listing.rows.push(Arc::new(Preview {
        lineage: Default::default(),
        provider: ProviderKind::Claude,
        file: TargetPath { target: Target::Local, path: "history.jsonl".into() },
        source: HistorySource { session: "test".into(), profile: 1, directory: workspace.root.path.to_string(), agent: None },
        size: 1,
        title: "Test conversation".into(),
        model: None,
        date: None,
        at_ms: 0,
        last_activity_ms: 0,
        count: Some(1),
        damaged: false,
    }));
    let groups = vec![crate::effect::CliHistory { provider: ProviderKind::Claude, workspace, listing }];
    app.update(Update::DiscoveredHistory { request, groups, cut: Vec::new() });
    app.drain();
    assert!(app.discovery_label().is_none());
    assert!(focus(&mut app, &mut window).is_none());
    app.setting(preferences::Setting::DiscoverHistory);
    assert!(app.discovery_label().is_none());
}

#[test]
fn found_chats_open_on_the_import_page_and_go_to_the_folder_they_were_found_in() {
    let mut app = scene(1);
    let mut cx = Window::default();
    app.setting(preferences::Setting::DiscoverHistory);
    app.projects[1].archived = true;
    app.hosts.clear();
    app.event(Event::Focus(false), &mut cx);
    app.event(Event::Focus(true), &mut cx);
    let (request, workspaces) = app.take_effects().into_iter().find_map(|e| if let Effect::DiscoverHistory { request, workspaces } = e { Some((request, workspaces)) } else { None }).unwrap();
    let groups = workspaces
        .iter()
        .map(|workspace| {
            let nested = format!("{}/nested", workspace.root.path);
            crate::effect::CliHistory { provider: ProviderKind::Codex, workspace: workspace.clone(), listing: import_listing_rows(&["", &nested]) }
        })
        .collect();
    app.update(Update::DiscoveredHistory { request, groups, cut: Vec::new() });
    app.drain();
    app.run(Action::OpenDiscovered, Rect::default(), &mut cx);
    assert!(app.import_active());
    assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::BrowseImport { .. })));
    for width in [1200., 520.] {
        frame(&mut app, width);
        assert!(app.surface.actions.iter().any(|(_, action, _)| *action == Action::Import(Pick::Menu(import::Menu::Discovered))), "{width}");
    }
    app.choose_import(Pick::Menu(import::Menu::Discovered));
    frame(&mut app, 1200.);
    assert!(app.surface.actions.iter().any(|(_, action, _)| *action == Action::Import(Pick::Discovered(1))));
    app.choose_import(Pick::Discovered(1));
    app.choose_import(Pick::SelectAll);
    app.choose_import(Pick::Import);
    let owner = app.projects.iter().find(|p| p.workspaces.contains(&workspaces[1])).unwrap().id;
    assert_ne!(owner, app.projects.iter().find(|p| p.workspaces.contains(&workspaces[0])).unwrap().id);
    for source in ["key-0", "key-1"] {
        let request = next_archive(&mut app, source, owner.0);
        app.imported(request, None, 0);
    }
    app.choose_import(Pick::Refresh);
    assert!(app.take_effects().iter().any(|e| matches!(e, Effect::BrowseImport { provider: ProviderKind::Codex, .. })));
    frame(&mut app, 1200.);
    assert!(!app.surface.actions.iter().any(|(_, action, _)| *action == Action::Import(Pick::Menu(import::Menu::Discovered))));
}

#[test]
fn found_chats_of_a_folder_in_two_projects_wait_for_a_choice_and_the_last_group_stays_reachable() {
    let mut app = scene(1);
    let mut cx = Window::default();
    app.setting(preferences::Setting::DiscoverHistory);
    app.hosts.clear();
    let mut twin = app.projects.iter().find(|p| !p.archived && p.workspaces.iter().any(|w| w.root.target.is_local())).unwrap().clone();
    let shared = twin.workspaces.iter().find(|w| w.root.target.is_local()).unwrap().clone();
    twin.id = ProjectId(9_001);
    twin.workspaces = vec![Workspace { id: WorkspaceId(9_001), ..shared.clone() }];
    app.projects.push(twin);
    app.event(Event::Focus(false), &mut cx);
    app.event(Event::Focus(true), &mut cx);
    let request = app.take_effects().into_iter().find_map(|e| if let Effect::DiscoverHistory { request, .. } = e { Some(request) } else { None }).unwrap();
    let other = app.projects.iter().filter(|p| !p.archived).flat_map(|p| &p.workspaces).find(|w| w.root.target.is_local() && w.root.path != shared.root.path).unwrap().clone();
    let groups = [&shared, &other].map(|workspace| crate::effect::CliHistory { provider: ProviderKind::Codex, workspace: workspace.clone(), listing: import_listing_rows(&[&workspace.root.path]) });
    let mut groups = groups;
    Arc::make_mut(&mut groups[1].listing.rows[0]).source.session = "other".into();
    app.update(Update::DiscoveredHistory { request, groups: groups.into(), cut: Vec::new() });
    app.drain();
    app.run(Action::OpenDiscovered, Rect::default(), &mut cx);
    frame(&mut app, 1200.);
    assert!(app.surface.tree.nodes.iter().any(|n| n.name.contains("Несколько совпадений")));
    let switcher = |app: &App| app.surface.actions.iter().any(|(_, action, _)| *action == Action::Import(Pick::Menu(import::Menu::Discovered)));
    assert!(switcher(&app));
    let mut imported = app.chats.values().next().unwrap().meta.clone();
    imported.provider = ProviderKind::Codex;
    imported.root = shared.root.clone();
    Arc::make_mut(&mut imported.history).source = Some(HistorySource { session: "key-0".into(), profile: 8, directory: shared.root.path.to_string(), agent: None });
    app.discovered.remove(&imported);
    frame(&mut app, 1200.);
    assert!(switcher(&app));
    app.choose_import(Pick::Discovered(0));
    frame(&mut app, 1200.);
    assert!(!switcher(&app));
    assert!(!app.surface.tree.nodes.iter().any(|n| n.name.contains("Несколько совпадений")));
}

#[test]
fn import_paging_selected_filter_cancel_and_late_results() {
    let mut a = scene(1);
    a.settings.claude = false;
    a.open_import(None);
    a.take_effects();
    let choose = |app: &mut App, pick| {
        app.choose_import(pick);
        frame(app, 800.);
    };
    choose(&mut a, Pick::Provider(ProviderKind::Claude));
    assert!(a.take_effects().iter().all(|e| !matches!(e, Effect::BrowseImport { .. })));
    choose(&mut a, Pick::Provider(ProviderKind::Codex));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::BrowseImport { request, .. } = e { Some(request) } else { None }).unwrap();
    let mut listing = Listing::default();
    for i in 0..22 {
        listing.rows.push(Arc::new(Preview {
            lineage: Default::default(),
            provider: ProviderKind::Codex,
            file: TargetPath { target: Target::Local, path: format!("file{i}").into() },
            source: HistorySource { session: format!("{i}").into(), profile: 0, directory: "work".into(), agent: None },
            size: 1,
            title: if i == 21 { "unrelated".into() } else { "item".into() },
            model: None,
            date: None,
            at_ms: 0,
            last_activity_ms: 0,
            count: Some(1),
            damaged: false,
        }));
    }
    a.update(Update::ImportListing { request, listing });
    frame(&mut a, 800.);
    let mut cx = Window::default();
    a.event(Event::Text("item".into()), &mut cx);
    frame(&mut a, 800.);
    choose(&mut a, Pick::SelectAll);
    choose(&mut a, Pick::Page(1));
    let entries = &a.surface.tree.nodes;
    assert_eq!(entries.iter().filter(|n| n.role == Role::ToggleButton && n.name == "item" && n.selected == Some(true)).count(), 1);
    assert!(entries.iter().any(|n| n.name.ends_with("(21)") && n.role == Role::Button));
    choose(&mut a, Pick::Import);
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::ImportOne { request, .. } = e { Some(request) } else { None }).unwrap();
    choose(&mut a, Pick::Cancel);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::CancelImport{request:id} if *id == request)));
    a.update(Update::ImportFailed { request, message: "stale".into() });
    frame(&mut a, 800.);
    assert!(a.popup.as_ref().unwrap().entries.iter().all(|entry| entry.name != "stale"));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
    let remaining = |app: &App, n: usize| app.surface.tree.nodes.iter().any(|e| e.name.ends_with(&format!("({n})")) && e.role == Role::Button);
    assert!(remaining(&a, 21));
    choose(&mut a, Pick::Import);
    let next = |app: &mut App, wanted: &str| {
        app.take_effects()
            .into_iter()
            .find_map(|e| match e {
                Effect::ImportOne { request, entry, .. } if entry.source.session.as_str() == wanted => Some(request),
                _ => None,
            })
            .unwrap()
    };
    let first = next(&mut a, "0");
    a.update(Update::Imported { request: first, session: None, warnings: 0 });
    frame(&mut a, 800.);
    let second = next(&mut a, "1");
    choose(&mut a, Pick::Cancel);
    assert!(remaining(&a, 20));
    a.imported(second, Some(SessionId(91)), 0);
    frame(&mut a, 800.);
    assert!(remaining(&a, 19));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
    choose(&mut a, Pick::Import);
    assert_ne!(next(&mut a, "2"), second);
}

#[test]
fn reviewed_context_preserves_draft_and_never_sends_on_double_click() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.status = SessionStatus::default();
    Arc::make_mut(&mut chat.meta.history).issue = Some(DisconnectReason::MissingHistory);
    chat.editor.insert("draft", false);
    a.show(Panel::Context(id), Rect::default());
    let mut cx = Window::default();
    a.event(Event::Text("reviewed".into()), &mut cx);
    frame(&mut a, 800.);
    a.take_effects();
    for _ in 0..2 {
        a.run(Action::Recover(id, true), Rect::default(), &mut cx);
    }
    let effects = a.take_effects();
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Recover { restart: true, .. })).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Enqueue { .. })));
    assert_eq!(a.chats[&id].editor.draft.text, "reviewed\n\ndraft");
}

fn imported() -> (App, SessionId) {
    let mut a = scene(1);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.external_id = None;
    c.meta.history = Arc::new(SessionHistory { source: Some(HistorySource { session: "old-thread".into(), profile: 77, directory: "private".into(), agent: None }), ..Default::default() });
    c.status = SessionStatus::default();
    c.opened = false;
    c.editor.insert("draft", false);
    let attachment = Attachment { source: TargetPath { target: Target::Local, path: "D:/private.png".into() }, media_type: "image/png".into(), image: true };
    let blocks: Vec<_> = [
        Body::Assistant { key: "missing".into(), text: "unloaded".into(), complete: true, summary: None, duration_ms: None },
        Body::User { answers: None, key: "first".into(), text: "проверка".into(), attachments: vec![attachment], steering: false, delivery: Delivery::Accepted },
        Body::Notice { text: "private notice".into(), detail: Some("private detail".into()), severity: Severity::Info },
        Body::User { answers: None, key: "failed".into(), text: "rejected".into(), attachments: vec![], steering: false, delivery: Delivery::Rejected },
        Body::Assistant { key: "partial".into(), text: "unfinished".into(), complete: false, summary: None, duration_ms: None },
        Body::Assistant { key: "last".into(), text: "ответ".into(), complete: true, summary: None, duration_ms: None },
    ]
    .into_iter()
    .enumerate()
    .map(|(i, body)| Arc::new(Block { id: BlockId(i as u32), at_ms: 0, revision: 1, body }))
    .collect();
    c.blocks = blocks.len() as u32;
    let s = c.current_mut().unwrap();
    s.document = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
    s.document.supply(blocks.into_iter().skip(1));
    s.visible = 1..6;
    (a, id)
}

#[test]
fn import_context_includes_only_reviewed_completed_text_and_saves_locally() {
    let (mut a, id) = imported();
    let mut cx = Window::default();
    a.show(Panel::Context(id), Rect::default());
    let p = a.popup.as_ref().unwrap();
    assert!(p.entries.iter().any(|i| i.name.contains("не загружена")));
    assert!(p.entries.iter().any(|i| i.name.contains("Пропущено блоков 4")));
    let buttons: Vec<_> = p.entries.iter().filter(|i| matches!(i.action, Action::Include(..))).map(|i| i.action.clone()).collect();
    assert_eq!(buttons.len(), 2);
    a.take_effects();
    for button in buttons {
        a.run(button, Rect::default(), &mut cx);
    }
    a.event(Event::Text("!".into()), &mut cx);
    a.refresh_choices();
    let p = a.popup.as_ref().unwrap();
    let text = "Вы\nпроверка\n\nClaude\nответ!";
    assert_eq!(p.editor.draft.text, text);
    let add = p.entries.iter().find(|i| matches!(i.action, Action::AddContext(..))).unwrap();
    assert_eq!(add.value.as_ref().unwrap(), &format!("{} Б / 64 КиБ", text.len()));
    let action = add.action.clone();
    for _ in 0..2 {
        a.run(action.clone(), Rect::default(), &mut cx)
    }
    let expected = format!("{text}\n\ndraft");
    assert!(matches!(&a.take_effects()[..], [Effect::SaveDraft { session, draft }] if *session == id && draft.text == expected && draft.attachments.is_empty()));
    assert_eq!(a.field(), Some(Field::Composer(id)));
    assert!(a.chats[&id].meta.external_id.is_none());
    key(&mut a, &mut cx, Key::Char('z'), Mods::CTRL);
    assert_eq!(a.chats[&id].editor.draft.text, "draft");
    key(&mut a, &mut cx, Key::Char('y'), Mods::CTRL);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let effects = a.take_effects();
    assert!(effects.iter().any(|e| matches!(e, Effect::OpenSession { open: Open::New { wanted }, .. } if wanted.as_str() != "old-thread")));
    assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Submit(s) if s.text.as_ref() == expected)).count(), 1);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Recover { .. } | Effect::OpenSession { open: Open::Resume(_) | Open::Fork { .. }, .. })));
}

#[test]
fn import_context_invalidates_review_on_recipient_profile_or_draft_changes() {
    for case in 0..6 {
        let (mut a, id) = imported();
        let mut cx = Window::default();
        a.show(Panel::Context(id), Rect::default());
        a.event(Event::Text("reviewed".into()), &mut cx);
        a.refresh_choices();
        let confirm = a.popup.as_ref().unwrap().entries.iter().find(|i| matches!(i.action, Action::AddContext(..))).unwrap().action.clone();
        let chat = a.chats.get_mut(&id).unwrap();
        match case {
            0 => chat.editor.insert("new draft", false),
            1 => chat.meta.external_id = Some("already-bound".into()),
            2 => chat.meta.root.target = Target::wsl("other", "Other", "user"),
            3 => chat.meta.provider = ProviderKind::Codex,
            4 => a.quota = QuotaCache::default(),
            _ => Arc::make_mut(&mut chat.meta.history).issue = Some(DisconnectReason::AccountMismatch),
        }
        let before = chat.editor.draft.clone();
        a.take_effects();
        a.run(confirm, Rect::default(), &mut cx);
        assert!(a.take_effects().is_empty());
        assert_eq!(a.chats[&id].editor.draft, before);
        assert_eq!(a.notification_host.toast.as_ref().unwrap().0, a.lang().t(L::ContextChanged));
    }
}

fn reviewed_transfer(a: &mut App, id: SessionId, cx: &mut Window) -> Action {
    a.show(Panel::Chat(id), Rect::default());
    let provider = if a.chats[&id].meta.provider == ProviderKind::Claude { ProviderKind::Codex } else { ProviderKind::Claude };
    reviewed_transfer_to(a, id, QuotaScope { login: None, provider, target: a.chats[&id].meta.root.target.clone() }, cx)
}

fn reviewed_transfer_to(a: &mut App, id: SessionId, scope: QuotaScope, cx: &mut Window) -> Action {
    if a.popup.is_none() {
        a.show(Panel::Chat(id), Rect::default());
    }
    let open = Action::Open(Panel::Transfer(id, scope));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|entry| entry.action == open));
    a.run(open, Rect::default(), cx);
    let list = a.popup.as_ref().unwrap();
    let buttons: Vec<_> = list.entries.iter().filter(|i| matches!(i.action, Action::Include(..))).map(|i| i.action.clone()).collect();
    assert_eq!(buttons.len(), 2);
    for button in buttons {
        a.run(button, Rect::default(), cx);
    }
    a.event(Event::Text("!".into()), cx);
    a.refresh_choices();
    let p = a.popup.as_ref().unwrap();
    let confirm = p.entries.iter().find(|i| matches!(i.action, Action::AddContext(..))).unwrap();
    assert!(confirm.value.as_ref().unwrap().starts_with(&p.editor.draft.text.len().to_string()));
    confirm.action.clone()
}

#[test]
fn transfer_creates_an_isolated_draft_only_with_the_confirmed_text() {
    for (provider, dest, width, panes) in [(ProviderKind::Claude, ProviderKind::Codex, 1280., 2), (ProviderKind::Codex, ProviderKind::Claude, 420., 1)] {
        let (mut a, id) = imported();
        let mut cx = Window::default();
        a.settings.default_access = DefaultAccess::Full;
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = provider;
        c.meta.settings.permissions = PermissionMode::Full;
        c.meta.external_id = Some("original".into());
        c.editor.draft.attachments.push(Attachment { source: TargetPath { target: Target::Local, path: "private.png".into() }, media_type: "image/png".into(), image: true });
        let original = c.editor.draft.clone();
        a.settings.project_models.push(ProjectModel { project: c.meta.project, target: c.meta.root.target.clone(), provider: dest, model: "id2".into(), effort: Some("low".into()) });
        a.setup.insert((dest, c.meta.root.target.clone(), c.meta.history.login), model_setup("Recipient"));
        frame(&mut a, width);
        let confirm = reviewed_transfer(&mut a, id, &mut cx);
        let expected = format!("Вы\nпроверка\n\n{}\nответ!", provider.label());
        assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, expected);
        assert!(a.popup.as_ref().unwrap().entries[0].name.contains(dest.label()));
        a.take_effects();
        for _ in 0..2 {
            a.run(confirm.clone(), Rect::default(), &mut cx);
        }
        let new = a.current().unwrap();
        assert_ne!(id, new);
        assert_eq!(a.layout.focus_history().len(), panes);
        let c = &a.chats[&new];
        assert!(!c.started && !c.inherited_access && c.meta.external_id.is_none());
        assert_eq!(*c.meta.history, SessionHistory::default());
        assert_eq!(c.meta.provider, dest);
        assert_eq!(c.meta.settings.model.as_deref(), Some("id2"));
        assert_eq!(c.meta.settings.effort.as_deref(), Some("low"));
        assert_eq!(c.meta.root, a.chats[&id].meta.root);
        assert_eq!(c.meta.settings.permissions, PermissionMode::Ask);
        assert_eq!(c.editor.draft.text, expected);
        assert!(c.editor.draft.attachments.is_empty());
        assert_eq!(a.chats[&id].editor.draft, original);
        assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Recover { .. } | Effect::OpenSession { .. })));
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Submit(s) if s.session == new && s.text.as_ref() == expected && s.settings.permissions == PermissionMode::Ask && s.attachments.is_empty())).count(), 1);
    }
}

#[test]
fn transfer_never_opens_on_cancel_changed_account_or_unavailable_destination() {
    for case in 0..6 {
        let (mut a, id) = imported();
        let mut cx = Window::default();
        let confirm = reviewed_transfer(&mut a, id, &mut cx);
        match case {
            0 => key(&mut a, &mut cx, Key::Escape, Mods::NONE),
            1 => a.settings.codex = false,
            2 => a.quota = QuotaCache::default(),
            3 => a.chats.get_mut(&id).unwrap().editor.insert("extra", false),
            4 => a.projects[0].archived = true,
            _ => a.event(Event::Text("more".into()), &mut cx),
        }
        a.take_effects();
        a.run(confirm, Rect::default(), &mut cx);
        assert!(a.take_effects().is_empty());
        assert_eq!(a.current(), Some(id));
        if case == 1 {
            assert_eq!(a.transfer_items(id)[0].action, Action::Disabled);
        }
    }
}

#[test]
fn transfer_prefills_only_the_selected_range_of_a_completed_message() {
    let (mut a, id) = imported();
    for (i, expected) in [(1, Some("про")), (2, None), (3, None), (4, None)] {
        let at = |byte| TextPosition { block: BlockId(i), leaf: Leaf::Text, byte, after: false };
        let selection = Some((at(6), at(0)));
        a.chats.get_mut(&id).unwrap().current_mut().unwrap().view = TranscriptView::new(id, ViewState { selection, ..Default::default() });
        let scope = QuotaScope { login: None, provider: ProviderKind::Codex, target: a.chats[&id].meta.root.target.clone() };
        assert_eq!(a.selected_transfer(id, &scope).as_deref(), expected);
    }
}

#[test]
fn comparison_rejects_late_reports_and_hides_text_when_the_account_changes() {
    use syntra_core::history::{ComparedMessage, Comparison, Difference};
    let (mut a, id) = imported();
    let mut cx = Window::default();
    let original = a.chats[&id].editor.draft.clone();
    let preview = |request| Update::Compared {
        request,
        result: Ok(Comparison {
            difference: Difference::Appended,
            size: 125,
            modified_ms: now_ms(),
            account_verified: true,
            messages: vec![ComparedMessage { user: false, text: syntra_core::phrase!("Separate result", "Отдельный результат").into() }],
            truncated: false,
            warnings: 0,
        }),
    };
    let open = |app: &mut App, cx: &mut Window| {
        let action = app.comparison_item(id).unwrap().action;
        app.take_effects();
        app.run(action, Rect::default(), cx);
        let popup = app.popup.as_ref().unwrap();
        let request = popup.field;
        assert!(matches!(app.take_effects().as_slice(), [Effect::CompareHistory { session, request: r, .. }] if *session == id && *r == request));
        request
    };
    let first = open(&mut a, &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::CancelImport { request } if *request == first)));
    let second = open(&mut a, &mut cx);
    a.update(preview(first));
    frame(&mut a, 1280.);
    assert!(a.popup.as_ref().unwrap().editor.draft.text.is_empty());
    a.update(preview(second));
    frame(&mut a, 1280.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Text && n.name.contains("Отдельный результат")));
    let body = &a.popup.as_ref().unwrap().editor.draft.text;
    assert!(!body.contains("Separate result"));
    assert!(!body.contains(['\u{1e}', '\u{1f}']));
    a.event(Event::Text("Не в черновик".into()), &mut cx);
    let account = (a.chats[&id].meta.provider, a.chats[&id].meta.root.target.clone(), None);
    let setup = a.setup.insert(account.clone(), ProviderSetup::SignedOut { version: None, executable: "mock".into(), command: "login".into() });
    frame(&mut a, 380.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("Перед сверкой войдите")));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains("Отдельный результат")));
    a.setup.remove(&account);
    if let Some(setup) = setup {
        a.setup.insert(account, setup);
    }
    a.update(Update::Quota(QuotaCache::default()));
    frame(&mut a, 380.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("Аккаунт провайдера изменился")));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains("Отдельный результат")));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.chats[&id].editor.draft, original);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::Recover { .. } | Effect::OpenSession { .. } | Effect::ImportOne { .. })));
}

#[test]
fn import_context_button_fits_narrow_panes_and_disappears_after_binding() {
    let (mut a, id) = imported();
    let mut g = Gfx::new(TestText, 1024);
    for (width, height) in [(380., 320.), (1100., 768.)] {
        a.frame(&mut g, info(width, height));
        let button = a.surface.tree.nodes.iter().find(|n| n.name == a.lang().t(L::ImportMessages)).unwrap().bounds;
        let editor = a.surface.tree.nodes.iter().find(|n| n.role == Role::Edit && n.name == a.lang().t(L::Prompt)).unwrap().bounds;
        assert!(button.x >= 0. && button.right() <= width && button.h > 0. && button.bottom() <= editor.y);
    }
    a.chats.get_mut(&id).unwrap().meta.external_id = Some("new-thread".into());
    a.frame(&mut g, info(1100., 768.));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.name == a.lang().t(L::ImportMessages)));
}

#[test]
fn feedback35_source_scoped_listing_mapping_and_projectless_retry() {
    let mut a = scene(1);
    let linux = Target::wsl("guid", "Ubuntu", "dev");
    let provider = ProviderKind::Codex;
    let mut linux_only = project(42, "Работа");
    linux_only.workspaces.retain(|w| w.root.target == linux);
    let project_id = linux_only.id;
    a.projects.push(linux_only);
    a.open_import(Some(project_id));
    assert!(a.import_active());
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::BrowseImport { target: Target::Local, .. })));
    a.projects.clear();
    a.take_effects();
    a.open_import(None);
    let choose = |app: &mut App, pick| {
        app.choose_import(pick);
        frame(app, 1100.);
    };
    let has = |app: &App, choice: Pick| app.surface.actions.iter().any(|(_, action, _)| action == &Action::Import(choice.clone()));
    let browse = |app: &mut App, wanted: &Target| {
        choose(app, Pick::Provider(provider));
        let request = app
            .take_effects()
            .into_iter()
            .rev()
            .find_map(|e| match e {
                Effect::BrowseImport { request, target, .. } if &target == wanted => Some(request),
                _ => None,
            })
            .unwrap();
        let mut listing = Listing::default();
        for target in [linux.clone(), Target::Local] {
            listing.rows.push(Arc::new(Preview {
                lineage: Default::default(),
                provider,
                file: TargetPath { target, path: "folder/история чатов.jsonl".into() },
                source: HistorySource { session: "same".into(), profile: 0, directory: "/home/dev/Проект с пробелами".into(), agent: None },
                size: 11,
                title: "Разбор".into(),
                model: None,
                date: None,
                at_ms: 0,
                last_activity_ms: 0,
                count: Some(1),
                damaged: false,
            }));
        }
        app.update(Update::ImportListing { request, listing });
        frame(app, 1100.);
        assert!(has(app, Pick::Select(request, 0)));
        assert!(!has(app, Pick::Select(request, 1)));
        choose(app, Pick::Select(request, 0));
        request
    };
    choose(&mut a, Pick::Source(linux.clone()));
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::BrowseImport{target,..} if target==&linux)));
    let earlier = browse(&mut a, &linux);
    assert!(!has(&a, Pick::Import));
    let p = project(7, "Пример");
    let w = p.workspaces[1].clone();
    let id = p.id;
    a.projects.push(p);
    choose(&mut a, Pick::Set(None, import::Destination::Folder(id, w.id)));
    assert!(!has(&a, Pick::Import));
    choose(&mut a, Pick::Import);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
    a.hosts.insert(linux.clone(), HostStatus::Ready(syntra_core::target::TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() }));
    choose(&mut a, Pick::Import);
    assert!(a.take_effects().into_iter().any(|e| matches!(e,Effect::ImportOne { workspace,entry,.. } if entry.file.target==linux && workspace.id==w.id)));
    choose(&mut a, Pick::Cancel);
    choose(&mut a, Pick::Source(Target::Local));
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|item| matches!(item.action, Action::Import(Pick::Select(..)))));
    a.projects.clear();
    let current = browse(&mut a, &Target::Local);
    assert_ne!(earlier, current);
    a.choose_import(Pick::Select(earlier, 0));
    frame(&mut a, 1100.);
    assert!(has(&a, Pick::Import));
    let import = |app: &mut App| {
        choose(app, Pick::Import);
        app.take_effects()
            .into_iter()
            .find_map(|e| match e {
                Effect::ImportOne { request, project, workspace, entry } => {
                    assert!(entry.file.target.is_local());
                    assert!(workspace.root.path.is_empty());
                    assert_eq!(project.0, 0);
                    assert_ne!(workspace.id.0, 0);
                    Some(request)
                }
                _ => None,
            })
            .unwrap()
    };
    let request = import(&mut a);
    a.update(Update::ImportFailed { request, message: "retry".into() });
    frame(&mut a, 1100.);
    assert!(has(&a, Pick::Import));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
    let retry = import(&mut a);
    assert_ne!(request, retry);
    a.update(Update::Imported { request: retry, session: None, warnings: 0 });
    frame(&mut a, 1100.);
    assert!(!has(&a, Pick::Import));
}

#[test]
fn peer_review_opens_an_editable_request_and_never_sends_it() {
    use syntra_core::git::{GitData, GitQuery, ReviewBase};
    let commit = "c".repeat(40);
    for case in 0..4 {
        let (mut a, id) = imported();
        a.settings.language = Language::English;
        let mut cx = Window::default();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Codex;
        c.meta.settings.permissions = PermissionMode::Full;
        let root = c.meta.root.clone();
        let panel = Panel::Transfer(id, QuotaScope { login: None, provider: ProviderKind::Claude, target: root.target.clone() });
        a.setup.insert((ProviderKind::Claude, root.target.clone(), None), model_setup("Recipient"));
        a.show(Panel::Chat(id), Rect::default());
        let item = a.popup.as_ref().unwrap().entries.iter().find(|entry| entry.action == Action::PeerReview(id, ProviderKind::Claude)).unwrap();
        assert!(item.name.contains("Check with another agent: Claude"));
        a.take_effects();
        a.run(Action::PeerReview(id, ProviderKind::Claude), Rect::default(), &mut cx);
        let effects = a.take_effects();
        let [Effect::ReadGit { request, root: asked, query: GitQuery::ReviewBase }] = effects.as_slice() else { panic!("{effects:?}") };
        assert_eq!(asked, &root);
        let base = || Ok(GitData::ReviewBase(ReviewBase { commit: commit.clone(), against: "origin/main".into() }));
        match case {
            0 => a.update(Update::GitData { request: *request, data: base() }),
            1 => a.update(Update::GitData { request: *request, data: Err("No base".into()) }),
            2 => {
                a.settings.claude = false;
                a.update(Update::GitData { request: *request, data: base() });
            }
            _ => {
                a.show(Panel::Settings, Rect::default());
                a.update(Update::GitData { request: *request, data: base() });
            }
        }
        a.drain();
        if case != 0 {
            assert!(!a.popup.as_ref().is_some_and(|p| p.kind == panel));
            assert_eq!(a.notification_host.toast.is_some(), case != 3);
            continue;
        }
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.kind, panel);
        let text = popup.editor.draft.text.clone();
        assert!(text.contains(&format!("Base commit: {commit} (shared with origin/main)")) && text.contains(&format!("git diff {commit}")) && text.contains("do not edit"));
        assert!(popup.entries.iter().any(|entry| entry.name.contains("no read-only guarantee")));
        let confirm = popup.entries.iter().find(|entry| matches!(entry.action, Action::AddContext(..))).unwrap();
        assert!(confirm.name.contains("Ask for approval"));
        let confirm = confirm.action.clone();
        a.run(confirm, Rect::default(), &mut cx);
        let new = a.current().unwrap();
        assert_ne!(new, id);
        assert_eq!((a.chats[&new].meta.provider, a.chats[&new].meta.settings.permissions), (ProviderKind::Claude, PermissionMode::Ask));
        assert_eq!(a.chats[&new].editor.draft.text, text);
        assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::OpenSession { .. })));
    }
}

pub(super) fn import_listing_rows(dirs: &[&str]) -> Listing {
    let mut listing = Listing::default();
    for (i, &directory) in dirs.iter().enumerate() {
        listing.rows.push(Arc::new(Preview {
            lineage: Default::default(),
            provider: ProviderKind::Codex,
            file: TargetPath { target: Target::Local, path: format!("file{i}").into() },
            source: HistorySource { session: format!("key-{i}").into(), profile: 8, directory: directory.into(), agent: None },
            title: if i == 0 { "<system-reminder>internal".into() } else { format!("Row {i}") },
            at_ms: 0,
            last_activity_ms: 0,
            date: None,
            count: None,
            size: 0,
            model: None,
            damaged: false,
        }));
    }
    listing
}
pub(super) fn browse_import(app: &mut App, listing: Listing) -> u64 {
    app.choose_import(Pick::Provider(ProviderKind::Codex));
    let request = app.take_effects().into_iter().rev().find_map(|e| if let Effect::BrowseImport { request, .. } = e { Some(request) } else { None }).unwrap();
    app.import_listing(request, listing);
    request
}
fn next_archive(app: &mut App, source: &str, project: u64) -> u64 {
    let (request, id, entry) = app
        .take_effects()
        .into_iter()
        .find_map(|e| match e {
            Effect::ImportOne { request, project, entry, .. } => Some((request, project, entry)),
            _ => None,
        })
        .unwrap();
    assert_eq!(entry.source.session.as_str(), source);
    assert_eq!(id, ProjectId(project));
    assert!(!entry.title.contains("system-reminder"));
    request
}
#[test]
fn import_exact_paths_manual_reset_refresh_and_removed_destination_retry() {
    use import::Destination as D;
    let mut app = scene(1);
    app.open_import(None);
    let mut other = project(7, "Atlas");
    other.workspaces[0].root.path = "D:/another/Atlas".into();
    app.projects.push(other);
    let listing = import_listing_rows(&["D:/Projects/Syntra/", "D:/Projects/Atlas", "D:/another/Atlas/", "D:/Projects/Atlas/child", "D:/Projects/Atlas-New", "", "/home/dev/Atlas", "D:/Projects/Studio"]);
    app.projects.push(project(9, "Studio"));
    browse_import(&mut app, listing.clone());
    app.choose_import(Pick::SelectAll);
    app.choose_import(Pick::Set(None, D::None));
    app.choose_import(Pick::Set(None, D::Automatic));
    app.choose_import(Pick::Set(Some(1), D::None));
    app.choose_import(Pick::Set(Some(5), D::Folder(ProjectId(7), WorkspaceId(7))));
    app.projects.retain(|p| p.id != ProjectId(1));
    let mut changed = listing;
    changed.rows.reverse();
    let listed = browse_import(&mut app, changed);
    app.choose_import(Pick::Sort(true));
    app.choose_import(Pick::Import);
    assert!(!app.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
    app.choose_import(Pick::Set(Some(0), D::None));
    app.choose_import(Pick::Import);
    app.choose_import(Pick::Import);
    for (i, p) in [(7, 0), (6, 0), (5, 7), (4, 0), (3, 0), (2, 7), (1, 0)] {
        let request = next_archive(&mut app, &format!("key-{i}"), p);
        if i == 5 {
            app.import_failed(request, "unavailable".into());
        } else {
            app.imported(request, Some(SessionId(100 + i)), 0);
        }
    }
    assert!(app.take_effects().is_empty());
    app.choose_import(Pick::Set(Some(7), D::Folder(ProjectId(2), WorkspaceId(2))));
    app.choose_import(Pick::Retry);
    let request = next_archive(&mut app, "key-5", 7);
    app.imported(request, None, 0);
    let request = next_archive(&mut app, "key-0", 2);
    app.imported(request, Some(SessionId(201)), 0);
    app.choose_import(Pick::Select(listed, 2));
    app.choose_import(Pick::Import);
    next_archive(&mut app, "key-5", 0);
}

#[test]
fn import_large_source_selection_survives_back_forward_and_late_results() {
    let mut app = scene(1);
    app.open_import(None);
    let stale = app.take_effects().into_iter().find_map(|e| if let Effect::BrowseImport { request, .. } = e { Some(request) } else { None }).unwrap();
    let mut listing = import_listing_rows(&vec!["D:/Projects/Atlas"; 8192]);
    listing.unreadable = 2;
    let listed = browse_import(&mut app, listing);
    app.import_listing(stale, Listing::default());
    app.choose_import(Pick::Page(407));
    app.choose_import(Pick::SelectPage);
    app.choose_import(Pick::Select(listed, 0));
    app.category(preferences::Page::General);
    assert!(app.settings_history(true));
    assert!(app.import_active());
    frame(&mut app, 1200.);
    assert!(app.surface.tree.nodes.iter().any(|n| n.name == "Row 8140" && n.selected == Some(true)));
    assert!(app.settings_history(false));
    assert!(app.settings_history(true));
    app.choose_import(Pick::Import);
    let request = next_archive(&mut app, "key-0", 2);
    app.imported(request, None, 0);
    for i in 8140..8160 {
        let request = next_archive(&mut app, &format!("key-{i}"), 2);
        app.imported(request, None, 0);
    }
    assert!(app.take_effects().is_empty());
}

#[test]
fn import_settings_search_slash_and_category_preserve_the_active_chat() {
    for mode in 0..3 {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let mut cx = Window::default();
        match mode {
            0 => {
                a.show(Panel::Settings, Rect::default());
                a.event(Event::Text("импорт".into()), &mut cx);
                frame(&mut a, 1200.);
                let action = a.popup.as_ref().unwrap().entries.iter().find(|row| matches!(row.action, Action::OpenImport(_))).unwrap().action.clone();
                a.run(action, Rect::default(), &mut cx);
            }
            1 => {
                let chat = a.chats.get_mut(&id).unwrap();
                chat.editor.select_all();
                chat.editor.insert("/import", false);
                assert!(a.dispatch_slash(id, &mut cx));
            }
            _ => {
                a.show(Panel::Settings, Rect::default());
                a.category(preferences::Page::Import);
            }
        }
        frame(&mut a, 1200.);
        assert!(a.import_active());
        assert_eq!(a.current(), Some(id));
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Импорт" && n.role == Role::Tab && n.selected == Some(true)));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_) | Effect::Agent(_) | Effect::ImportOne { .. })));
    }
}

#[test]
fn a_draft_for_another_account_names_it_before_sending_and_leaves_the_source_alone() {
    let (mut a, id) = imported();
    let mut cx = Window::default();
    a.settings.language = Language::English;
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.meta.external_id = Some("original".into());
    let target = c.meta.root.target.clone();
    let source = c.meta.clone();
    let draft = c.editor.draft.clone();
    let scope = |login| QuotaScope { login: Some(login), provider: ProviderKind::Claude, target: target.clone() };
    for (login, name) in [(71, "Work"), (72, "Signed out"), (73, "Unchecked")] {
        a.settings.logins.push(SavedLogin { scope: scope(login), name: name.into(), preferred: false });
    }
    a.setup.insert((ProviderKind::Claude, target.clone(), Some(71)), model_setup("Recipient"));
    a.setup.insert((ProviderKind::Claude, target.clone(), Some(72)), ProviderSetup::SignedOut { executable: "claude".into(), command: "claude".into(), version: None });
    let names: Vec<_> = a.transfer_items(id).into_iter().filter(|item| item.action != Action::Disabled).map(|item| item.name).collect();
    assert!(names.iter().any(|name| name == "Draft for Claude · Work…"), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("Signed out") || name.contains("Unchecked") || name.contains("CLI profile")), "{names:?}");
    frame(&mut a, 1280.);
    let confirm = reviewed_transfer_to(&mut a, id, scope(71), &mut cx);
    let popup = a.popup.as_ref().unwrap();
    assert!(popup.entries[0].name.starts_with("Claude · Work · "), "{}", popup.entries[0].name);
    assert!(popup.entries.iter().any(|item| item.name.contains("full context stays with the original account")));
    let expected = popup.editor.draft.text.clone();
    a.take_effects();
    a.run(confirm, Rect::default(), &mut cx);
    let new = a.current().unwrap();
    assert_ne!(new, id);
    let c = &a.chats[&new];
    assert_eq!(c.meta.quota_scope(), scope(71));
    assert_eq!(c.editor.draft.text, expected);
    assert_eq!(c.meta.settings.permissions, PermissionMode::Ask);
    assert!(!c.started && c.meta.external_id.is_none());
    assert_eq!(a.chats[&id].meta, source);
    assert_eq!(a.chats[&id].editor.draft, draft);
    assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Agent(_) | Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Recover { .. } | Effect::OpenSession { .. })));
    a.settings.reduce_motion = true;
    for width in [1280., 420.] {
        frame(&mut a, width);
        assert!(a.surface.tree.nodes.iter().any(|node| node.role == Role::Button && node.name == "Account · Work"), "{width}");
    }
}

#[test]
fn import_path_rules_keep_case_sensitive_and_windows_roots_distinct() {
    let mut a = scene(1);
    a.open_import(None);
    let list = import_listing_rows(&[r"d:\PROJECTS\AtLaS\\", "D:/Projects/Atlas///", "D:/Projects"]);
    browse_import(&mut a, list);
    a.choose_import(Pick::SelectAll);
    a.choose_import(Pick::Import);
    for (n, p) in [if cfg!(windows) { 2 } else { 0 }, 2, 0].into_iter().enumerate() {
        let req = next_archive(&mut a, &format!("key-{n}"), p);
        a.imported(req, None, 0);
    }
}

#[test]
fn a_chat_without_a_project_offers_a_draft_for_another_account() {
    let (mut a, id) = imported();
    let mut cx = Window::default();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.meta.external_id = Some("original".into());
    c.meta.project = ProjectId(0);
    c.meta.workspace = WorkspaceId(77);
    c.meta.root = TargetPath { target: Target::Local, path: std::path::Path::new("base").join("chats").join("77").to_string_lossy().into_owned().into() };
    let source = c.meta.clone();
    let scope = QuotaScope { login: Some(71), provider: ProviderKind::Claude, target: Target::Local };
    a.settings.logins.push(SavedLogin { scope: scope.clone(), name: "Work".into(), preferred: false });
    a.setup.insert((ProviderKind::Claude, Target::Local, Some(71)), model_setup("Recipient"));
    frame(&mut a, 1280.);
    let confirm = reviewed_transfer_to(&mut a, id, scope.clone(), &mut cx);
    a.run(confirm, Rect::default(), &mut cx);
    let new = a.current().unwrap();
    assert_ne!(new, id);
    let meta = &a.chats[&new].meta;
    assert_eq!(meta.quota_scope(), scope);
    assert!(meta.projectless() && meta.isolated_root());
    assert_eq!((&meta.root, meta.workspace), (&source.root, source.workspace));
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if s.session == new)));
    a.chats.get_mut(&id).unwrap().meta.project = ProjectId(500);
    assert!(a.transfer_recipient(id, &scope).is_none());
}

#[test]
fn import_sorts_by_last_activity_and_filters_by_display_date() {
    let mut app = scene(1);
    app.open_import(None);
    let mut listing = import_listing_rows(&["D:/Projects/Syntra", "D:/Projects/Atlas"]);
    for (i, (start, end)) in [(1767261600123, 1767434400123), (1767348000123, 1767348000123)].into_iter().enumerate() {
        let row = Arc::make_mut(&mut listing.rows[i]);
        row.at_ms = start;
        row.last_activity_ms = end;
        row.title = format!("activity-{i}");
    }
    browse_import(&mut app, listing);
    frame(&mut app, 1200.);
    let top = |a: &App| a.surface.tree.nodes.iter().find(|n| n.role == Role::ListItem && n.name.starts_with("activity-")).unwrap().name.clone();
    assert_eq!(top(&app), "activity-0");
    app.choose_import(Pick::Sort(true));
    frame(&mut app, 1200.);
    assert_eq!(top(&app), "activity-1");
    let mut cx = Window::default();
    key(&mut app, &mut cx, Key::Char('f'), Mods::CTRL);
    app.event(Event::Text("03.01.2026".into()), &mut cx);
    frame(&mut app, 1200.);
    assert_eq!(top(&app), "activity-0");
}

#[test]
fn import_disambiguates_identical_titles_and_tracks_wsl_and_local_sources() {
    for (provider, target, count, unreadable) in [(ProviderKind::Claude, Target::Local, 99, 2), (ProviderKind::Codex, Target::wsl("guid", "Ubuntu", "dev"), 3, 1)] {
        let mut a = scene(0);
        a.open_import(None);
        a.choose_import(Pick::Source(target.clone()));
        a.choose_import(Pick::Provider(provider));
        let request = a.take_effects().iter().rev().find_map(|e| if let Effect::BrowseImport { request, .. } = e { Some(*request) } else { None }).unwrap();
        let mut listing = import_listing_rows(&vec!["/work"; count]);
        listing.unreadable = unreadable;
        for row in &mut listing.rows {
            let item = Arc::make_mut(row);
            item.file.target = target.clone();
            item.title = "Two conversations".into();
            item.provider = provider;
        }
        a.import_listing(request, listing);
        frame(&mut a, 1280.);
        let has = |a: &App, s: &str| a.surface.tree.nodes.iter().any(|n| n.name.contains(s));
        assert!(has(&a, &format!("{count} of {count} conversations")));
        assert!(has(&a, "key-0 · work") && has(&a, "key-1 · work"));
        assert!(!has(&a, "Clear selection"));
        assert_eq!(has(&a, "Next page"), count > 20);
        for pick in [Pick::Details, Pick::Page(1)] {
            a.choose_import(pick);
            frame(&mut a, 1280.);
            for (i, action) in a.importing.order.iter().enumerate() {
                assert!(!a.importing.order[..i].contains(action), "{action:?}");
            }
        }
        a.choose_import(Pick::Page(0));
        a.choose_import(Pick::Select(request, 1));
        frame(&mut a, 1280.);
        assert!(has(&a, "Clear selection"));
    }
}

#[test]
fn a_partly_checked_history_is_announced_until_it_is_opened() {
    let mut app = scene(1);
    let mut cx = Window::default();
    app.setting(preferences::Setting::DiscoverHistory);
    app.hosts.clear();
    let mut check = |app: &mut App| {
        app.event(Event::Focus(false), &mut cx);
        app.event(Event::Focus(true), &mut cx);
        let request = app.take_effects().into_iter().find_map(|effect| if let Effect::DiscoverHistory { request, .. } = effect { Some(request) } else { None }).unwrap();
        app.update(Update::DiscoveredHistory { request, groups: Vec::new(), cut: vec![(ProviderKind::Codex, Target::Local)] });
        app.drain();
    };
    check(&mut app);
    assert_eq!(app.discovery_label().unwrap(), "История CLI проверена не полностью");
    app.run(Action::OpenDiscovered, Rect::default(), &mut Window::default());
    assert!(app.import_active());
    assert!(app.take_effects().iter().any(|effect| matches!(effect, Effect::BrowseImport { provider: ProviderKind::Codex, target: Target::Local, .. })));
    app.popup = None;
    app.importing = Default::default();
    check(&mut app);
    assert_eq!(app.discovery_label(), None);
}

#[test]
fn an_unavailable_reviewer_stays_listed_with_the_reason() {
    let (mut a, id) = imported();
    a.settings.language = Language::English;
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Codex;
    let reviewer = |a: &App| a.peer_review_items(id).into_iter().find(|r| r.name == "Check with another agent: Claude…").unwrap();
    assert_eq!(reviewer(&a).action, Action::PeerReview(id, ProviderKind::Claude));
    a.settings.claude = false;
    let row = reviewer(&a);
    assert_eq!((row.action, row.value.as_deref()), (Action::Disabled, Some("Turned off")));
    assert!(row.detail.contains("Settings → Providers"));
    a.settings.claude = true;
    a.projects[0].archived = true;
    let row = reviewer(&a);
    assert_eq!((row.action, row.value.as_deref()), (Action::Disabled, Some("Project unavailable")));
}
