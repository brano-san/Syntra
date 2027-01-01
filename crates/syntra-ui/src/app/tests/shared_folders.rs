use super::*;

fn pair(provider: ProviderKind) -> (App, Window, SessionId, SessionId) {
    let mut a = scene(1);
    let mut cx = Window::default();
    let owner = a.current().unwrap();
    a.settings.preferred = provider;
    a.settings.zcode = provider == ProviderKind::ZCode;
    a.settings.antigravity = provider == ProviderKind::Antigravity;
    if let ProviderKind::Acp(agent) = provider {
        a.settings.acp.insert(agent);
    }
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let id = a.current().unwrap();
    if provider.requires_model() {
        a.setup.insert((provider, Target::Local, None), model_setup("GLM"));
        a.choose(id, Choice::Model(provider, Some("id1".into())));
    }
    assert_ne!(id, owner);
    assert_eq!(a.chats[&id].meta.provider, provider);
    assert_eq!(a.chats[&id].meta.root, a.chats[&owner].meta.root);
    a.event(Event::Text("Привет, проверим папку".into()), &mut cx);
    a.take_effects();
    (a, cx, id, owner)
}

fn send_action(a: &App) -> Action {
    a.surface.actions.iter().find(|(_, action, _)| matches!(action, Action::SendShared(..))).unwrap().1.clone()
}

fn no_send(a: &mut App) {
    assert!(a.take_effects().iter().all(|effect| !matches!(effect, Effect::Submit(_) | Effect::Enqueue { .. } | Effect::Agent(_) | Effect::OpenSession { .. } | Effect::Utility { .. } | Effect::AddWorkspace { .. })));
}

#[test]
fn shared_folder_warns_before_the_first_send_without_blocking_keyboard_or_pointer() {
    for provider in ProviderKind::ALL {
        for method in 0..3 {
            let (mut a, mut cx, id, owner) = pair(provider);
            let draft = a.chats[&id].editor.draft.clone();
            let root = a.chats[&id].meta.root.clone();
            frame(&mut a, 1280.);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert && n.name.contains("В этой папке работает ещё один чат") && n.name.contains(root.path.as_ref())));
            assert!(a.surface.actions.iter().any(|(_, action, region)| *region == Region::Composer && *action == Action::Reveal(owner, None)));
            let explicit = send_action(&a);
            no_send(&mut a);
            if method == 0 {
                key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            } else {
                let r = if method == 1 { button(&a, &explicit) } else { button(&a, &Action::Submit(id, None)) };
                let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
                a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
                a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
            }
            assert!(a.popup.is_none());
            a.run(explicit, Rect::default(), &mut cx);
            let messages: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).collect();
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].session, id);
            assert_eq!(messages[0].text.as_ref(), draft.text);
            assert_eq!(a.chats[&id].meta.root, root);
            assert!(a.shared_folder(&a.chats[&id]).is_none());
        }
    }
}

#[test]
fn the_folder_menu_lists_every_active_owner_and_cancel_keeps_the_draft() {
    let (mut a, mut cx, id, first) = pair(ProviderKind::Codex);
    let next = a.chats.values().find(|c| c.meta.id != first && c.meta.id != id && c.meta.root == a.chats[&id].meta.root).unwrap().meta.id;
    a.chats.get_mut(&next).unwrap().workers = Workers::restore(vec![worker("task", "Build", WorkerKind::Task, None)]);
    let draft = a.chats[&id].editor.draft.clone();
    frame(&mut a, 1280.);
    let list = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Open(Panel::SharedFolder(_)))).unwrap().1.clone();
    a.run(list, Rect::default(), &mut cx);
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
    for owner in [first, next] {
        assert!(popup.entries.iter().any(|i| i.action == Action::Reveal(owner, None)));
    }
    assert!(popup.entries.iter().any(|i| i.action == Action::NewCopy(id)));
    assert!(popup.entries.iter().any(|i| i.action == Action::Open(Panel::Select(id, Selector::Project))));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.chats[&id].editor.draft, draft);
    no_send(&mut a);
}
#[test]
fn compares_target_registration_user_and_exact_folder_across_projects() {
    let (mut a, _, id, owner) = pair(ProviderKind::Codex);
    let root = |target, path: &str| TargetPath { target, path: path.into() };
    let ubuntu = Target::wsl("first", "Ubuntu", "dev");
    let path = "/home/dev/project";
    a.chats.get_mut(&owner).unwrap().meta.root = root(ubuntu.clone(), path);
    let candidates = [
        (root(Target::Local, path), false),
        (root(Target::wsl("second", "Ubuntu", "dev"), path), false),
        (root(Target::wsl("first", "Ubuntu", "other"), path), false),
        (root(ubuntu.clone(), "/home/dev/project/subfolder"), false),
        (root(ubuntu.clone(), "/home/dev/project-copy"), false),
        (root(Target::wsl("first", "New name", "dev"), path), true),
        (root(ubuntu, path), true),
    ];
    for (candidate, expected) in candidates {
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.root = candidate;
        c.meta.project = ProjectId(2);
        assert_eq!(a.shared_folder(&a.chats[&id]).is_some(), expected);
    }
    a.chats.get_mut(&owner).unwrap().status.turn = None;
    assert!(a.shared_folder(&a.chats[&id]).is_some());
    a.chats.get_mut(&owner).unwrap().workers = Workers::default();
    assert!(a.shared_folder(&a.chats[&id]).is_none());
}

#[test]
fn a_changed_draft_or_departing_chat_invalidates_the_old_continue_action() {
    let (mut a, mut cx, id, owner) = pair(ProviderKind::Claude);
    frame(&mut a, 1280.);
    let stale = send_action(&a);
    a.chats.get_mut(&id).unwrap().editor.insert("!", false);
    a.run(stale, Rect::default(), &mut cx);
    no_send(&mut a);
    frame(&mut a, 1280.);
    let stale = send_action(&a);
    let from = a.chats[&owner].revision;
    let changes = vec![Change::Workers(Workers::default()), Change::Status(Box::default())];
    a.update(Update::Session(Batch { session: owner, from, through: from + 1, changes: Arc::new(changes) }));
    frame(&mut a, 1280.);
    a.run(stale, Rect::default(), &mut cx);
    assert!(a.chats[&id].editor.draft.text.ends_with('!'));
    no_send(&mut a);
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|(_, action, _)| matches!(action, Action::SendShared(_))));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::Submit(_))).count(), 1);
}

#[test]
fn continue_cannot_send_a_hidden_tab_or_a_new_draft_from_an_old_accessibility_node() {
    let (mut a, mut cx, id, owner) = pair(ProviderKind::Codex);
    let tab = a.active().unwrap();
    let node = |app: &App| app.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::SendShared(_))).unwrap().0;
    frame(&mut a, 1280.);
    let original = a.chats[&id].editor.draft.clone();
    let old = node(&a);
    a.run(Action::Reveal(owner, None), Rect::default(), &mut cx);
    assert_eq!(a.current(), Some(owner));
    a.take_effects();
    a.event(Event::A11yInvoke(old), &mut cx);
    assert_eq!(a.chats[&id].editor.draft, original);
    assert!(!a.chats[&id].started);
    no_send(&mut a);

    a.run(Action::Tab(tab), Rect::default(), &mut cx);
    assert_eq!(a.current(), Some(id));
    frame(&mut a, 1280.);
    let old = node(&a);
    a.event(Event::Text("!".into()), &mut cx);
    frame(&mut a, 1280.);
    let new = node(&a);
    assert_ne!(old, new);
    let edited = a.chats[&id].editor.draft.clone();
    assert!(edited.text.ends_with('!'));
    a.take_effects();
    a.event(Event::A11yInvoke(old), &mut cx);
    no_send(&mut a);
    a.event(Event::A11yInvoke(new), &mut cx);
    a.event(Event::A11yInvoke(new), &mut cx);
    let messages: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).collect();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].session, id);
    assert_eq!(messages[0].text.as_ref(), edited.text);
}

#[test]
fn invoking_continue_in_another_visible_pane_sends_only_its_draft() {
    let (mut a, mut cx, id, _) = pair(ProviderKind::Claude);
    let draft = a.chats[&id].editor.draft.clone();
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    let other = a.current().unwrap();
    assert_ne!(other, id);
    a.event(Event::Text("Оставить здесь".into()), &mut cx);
    frame(&mut a, 1800.);
    let node = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::SendShared(review) if review.session == id)).unwrap().0;
    a.take_effects();
    a.event(Event::A11yInvoke(node), &mut cx);
    assert_eq!(a.current(), Some(id));
    assert_eq!(a.chats[&other].editor.draft.text, "Оставить здесь");
    assert!(!a.chats[&other].started);
    let messages: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s) } else { None }).collect();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].session, id);
    assert_eq!(messages[0].text.as_ref(), draft.text);
}

#[test]
fn folder_picker_cancel_failure_and_manual_rebinding_preserve_the_draft() {
    let (mut a, mut cx, id, owner) = pair(ProviderKind::Claude);
    let draft = a.chats[&id].editor.draft.clone();
    let original = a.chats[&id].meta.root.clone();
    let picker = Action::Open(Panel::Select(id, Selector::Project));
    frame(&mut a, 1280.);
    let draft_tab = a.active().unwrap();
    a.run(Action::Reveal(owner, None), Rect::default(), &mut cx);
    assert_eq!(a.current(), Some(owner));
    a.run(Action::Tab(draft_tab), Rect::default(), &mut cx);
    assert_eq!(a.current(), Some(id));
    a.run(picker.clone(), Rect::default(), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    no_send(&mut a);
    a.run(picker.clone(), Rect::default(), &mut cx);
    a.run(Action::Add(None), Rect::default(), &mut cx);
    a.event(Event::Picked { token: cx.token, paths: vec!["D:/Projects/Missing".into()] }, &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::AddWorkspace { .. })));
    a.update(Update::Failure { session: None, message: "Failed to add folder".into() });
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].meta.root, original);
    assert_eq!(a.chats[&id].editor.draft, draft);
    a.run(picker, Rect::default(), &mut cx);
    let choice = Action::Pick(id, Choice::Workspace(ProjectId(2), WorkspaceId(2)));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == choice));
    a.run(choice, Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].meta.root, a.projects[1].workspaces[0].root);
    assert_eq!(a.chats[&id].editor.draft, draft);
    assert!(a.shared_folder(&a.chats[&id]).is_none());
    no_send(&mut a);
}

#[test]
fn compact_warning_stays_above_the_composer_and_opens_the_same_choices() {
    for (w, h) in [(280., 260.), (300., 320.)] {
        let (mut a, mut cx, id, _) = pair(ProviderKind::Codex);
        a.settings.sidebar_open = false;
        a.settings.language = Language::English;
        let mut gfx = Gfx::new(TestText, 1024);
        a.frame(&mut gfx, info(w, h));
        let input = button(&a, &Action::Field(Field::Composer(id)));
        let review = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Open(Panel::SharedFolder(_)))).unwrap().1.clone();
        let r = button(&a, &review);
        assert!(r.bottom() <= input.y && r.h > 0. && r.x >= 0. && r.right() <= w);
        let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
        a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
        a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
        a.frame(&mut gfx, info(w, h));
        key(&mut a, &mut cx, Key::Down, Mods::NONE);
        a.frame(&mut gfx, info(w, h));
        let confirm = button(&a, &send_action(&a));
        assert!(confirm.h >= 28. && confirm.bottom() <= h);
        no_send(&mut a);
    }
}

#[test]
fn conflict_has_one_picker_and_the_chat_menu_works_when_it_is_hidden() {
    let (mut a, mut cx, id, owner) = pair(ProviderKind::Claude);
    let picker = Action::Open(Panel::Select(id, Selector::Project));
    let input = Action::Field(Field::Composer(id));
    a.settings.reduce_motion = true;
    for session in [id, owner] {
        a.chats.get_mut(&session).unwrap().meta.root.path = format!("C:/projects/{}/Orchard", "very-long-name/".repeat(26)).into();
    }
    for width in [1280., 450.] {
        frame(&mut a, width);
        assert_eq!(a.surface.hits.iter().filter(|h| a.surface.actions[h.action].1 == picker).count(), 1);
        let hit = button(&a, &picker);
        assert_eq!(hit.x, button(&a, &input).x);
        assert!(hit.y > button(&a, &input).bottom());
        let (x, y) = (hit.x + hit.w * 0.5, hit.y + hit.h * 0.5);
        a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut cx);
        a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut cx);
        frame(&mut a, width);
        assert_eq!(a.popup.as_ref().unwrap().anchor, hit);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    }
    a.setting(Setting::FooterProject);
    frame(&mut a, 1280.);
    assert!(!a.surface.actions.iter().any(|(_, action, _)| *action == picker));
    let r = button(&a, &input);
    a.show(Panel::Edit(Field::Composer(id)), r);
    let settings = Action::Open(Panel::Select(id, Selector::Composer));
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|item| item.action == settings));
    a.run(settings, Rect::default(), &mut cx);
    let selected = a.popup.as_ref().unwrap().entries.iter().position(|row| row.action == picker).unwrap();
    a.popup.as_mut().unwrap().selected = selected;
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Select(id, Selector::Project));
    assert_eq!(a.popup.as_ref().unwrap().anchor, r);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    no_send(&mut a);
}

#[test]
fn a_narrow_warning_opens_the_menu_that_creates_a_copy() {
    let (mut a, mut cx, id, _) = pair(ProviderKind::Codex);
    for width in [360., 480., 1280.] {
        frame(&mut a, width);
        let direct = a.surface.actions.iter().any(|(_, action, _)| *action == Action::NewCopy(id));
        let menu = a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Open(Panel::SharedFolder(_)))).map(|(_, act, _)| act.clone());
        if let Some(menu) = menu.filter(|_| !direct) {
            a.run(menu, Rect::default(), &mut cx);
            assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::NewCopy(id)));
            a.run(Action::Dismiss, Rect::default(), &mut cx);
        } else {
            assert!(direct, "{width}");
        }
    }
}
