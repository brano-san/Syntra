use super::*;

#[test]
fn refresh_is_scoped_and_expires_without_accepting_late_replies() {
    use quota::Check;
    let mut a = scene(1);
    a.take_effects();
    let codex = ProviderKind::Codex;
    let scope = QuotaScope { login: None, provider: codex, target: Target::Local };
    a.request_usage(codex, Target::Local);
    a.request_usage(codex, Target::Local);
    let Check::Pending(first, start) = a.checks[&scope] else { panic!() };
    assert_eq!(a.take_effects(), vec![Effect::RefreshQuota { login: None, provider: codex, target: Target::Local, profile: a.quota.profile(&scope), request: first }]);
    let remote = Target::wsl("guid", "Test", "fixture");
    a.hosts.insert(
        remote.clone(),
        HostStatus::Ready(syntra_core::target::TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Test".into()), user: "fixture".into(), uid: Some(1000), home: "/home/fixture".into(), helper_version: "1".into() }),
    );
    a.request_usage(codex, remote.clone());
    a.quota = quotas();
    frame(&mut a, 1600.);
    a.usage_tick(start + Duration::from_secs(17));
    frame(&mut a, 1600.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.value.as_deref().is_some_and(|s| s.contains("данные устарели"))));
    assert_eq!(a.checks[&scope], Check::Failed);
    a.request_usage(codex, Target::Local);
    let Check::Pending(second, _) = a.checks[&scope] else { panic!() };
    a.update(Update::QuotaChecked { request: first, success: true });
    a.drain();
    assert!(matches!(a.checks[&scope],Check::Pending(id,_) if id==second));
    a.update(Update::QuotaChecked { request: second, success: true });
    a.drain();
    assert!(matches!(a.checks[&scope], Check::Done(_)));
    assert_eq!(a.checks[&QuotaScope { login: None, provider: codex, target: remote }], Check::Failed);
    a.usage_tick(Instant::now() + Duration::from_secs(2));
    assert!(!a.checks.contains_key(&scope));
}

#[test]
fn link_at_each_window_corner_flips_and_dismisses_without_navigation() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let first = a.current();
    for x in [9., 1271.] {
        for y in [9., 711.] {
            frame(&mut a, 1280.);
            let url = "https://example.invalid/docs".to_owned();
            a.show(Panel::Link(Target::Local, ResolvedLink::Url(url.clone())), Rect::new(x, y, 0., 0.));
            frame(&mut a, 1280.);
            let r = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap().bounds;
            assert_eq!(r.w, 296.);
            assert_eq!(if x < 640. { r.x - x } else { x - r.right() }, 8.);
            assert_eq!(if y < 360. { r.y - y } else { y - r.bottom() }, 8.);
            assert!(a.surface.tree.nodes.iter().any(|n| n.name == url));
            key(&mut a, &mut cx, Key::Escape, Mods::NONE);
            assert!(a.popup.is_none());
            assert_eq!(a.current(), first);
        }
    }
}

#[test]
fn duplicate_chat_titles_and_projects_are_distinct_in_navigation_and_delete() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let other = a.chats.values().find(|c| c.meta.title == "История сообщений").unwrap().meta.id;
    let title = "A long shared title ".repeat(20);
    let mut meta = a.chats[&id].meta.clone();
    meta.title.clone_from(&title);
    a.chats.get_mut(&id).unwrap().meta = meta.clone();
    meta.id = other;
    a.chats.get_mut(&other).unwrap().meta = meta;
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    for prefix in ["#1 · A long", "#2 · A long"] {
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::TreeItem && n.name.starts_with(prefix) && n.help.as_deref().is_some_and(|s| s.starts_with(prefix))));
    }
    a.show(Panel::Palette, Rect::default());
    let rows = &a.popup.as_ref().unwrap().entries;
    let label = |session| rows.iter().find(|i| i.action == Action::Reveal(session, None)).unwrap().name.clone();
    let names = [label(id), label(other)];
    assert_ne!(names[0], names[1]);
    a.chat_placed(syntra_core::records::ChatPlacement { session: other, project: a.chats[&id].meta.project, anchor: Some((id, false)) });
    a.rebuild_sidebar();
    for (session, name) in [id, other].into_iter().zip(names) {
        a.show(Panel::Delete(session), Rect::default());
        let items = &a.popup.as_ref().unwrap().entries;
        assert_eq!(items[0].name, name);
        assert_eq!(items.last().unwrap().action, Action::Delete(session));
        assert_eq!(a.chats[&session].meta.title, title);
    }
    a.projects[1].name = a.projects[0].name.clone();
    a.chats.get_mut(&other).unwrap().meta.project = a.projects[1].id;
    a.rebuild_sidebar();
    assert_eq!(a.navigation_title(&a.chats[&id]), title);
    assert_ne!(a.working_location(&a.chats[&id]), a.working_location(&a.chats[&other]));
}

#[test]
fn context_menu_keeps_its_duplicate_title_target_after_reordering() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let other = *a.chats.keys().find(|other| **other != id && a.chats[other].persisted).unwrap();
    a.chats.get_mut(&other).unwrap().meta.title = a.chats[&id].meta.title.clone();
    a.chats.get_mut(&id).unwrap().editor.draft.text = "retain".into();
    frame(&mut a, 1280.);
    a.show(Panel::Chat(other), Rect::new(44., 192., 1., 1.));
    a.chats.get_mut(&other).unwrap().meta.pinned = true;
    frame(&mut a, 1280.);
    assert!(a.surface.actions.iter().any(|v| v.1 == Action::Open(Panel::Delete(other))));
    assert_eq!(a.current(), Some(id));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
    assert_eq!(a.chats[&id].editor.draft.text, "retain");
}
