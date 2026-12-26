use super::*;

#[test]
fn footer_preserves_groups_and_target_context_across_widths() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.settings.sidebar_open = false;
    a.chats.get_mut(&id).unwrap().meta.root.target = Target::wsl("guid", "Ubuntu", "dev");
    let root = a.chats[&id].meta.root.clone();
    a.navigation.stats.insert(root.clone(), Arc::new(syntra_core::git::GitStats { branch: "main".into(), ..Default::default() }));
    for (width, split) in [(1180., false), (348., true)] {
        frame(&mut a, width);
        let zone = |s| button(&a, &Action::Open(Panel::Select(id, s)));
        let field = button(&a, &Action::Field(Field::Composer(id)));
        let project = zone(Selector::Project);
        let target = zone(Selector::Target);
        let model = zone(Selector::Effort);
        assert!(!a.surface.actions.iter().any(|(_, act, _)| *act == Action::Open(Panel::Select(id, Selector::Model))));
        let permissions = zone(Selector::Permission);
        assert_eq!(field.x, project.x);
        assert!((permissions.right() - field.right()).abs() < 0.1);
        assert_eq!(project.y, target.y);
        assert_eq!(target.y < model.y, split);
        assert_eq!(model.y, permissions.y);
        assert!(project.right() <= target.x && model.right() <= permissions.x);
        assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("WSL · dev@Ubuntu")));
        if !split {
            assert!(target.right() <= model.x);
            assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains("main") && n.bounds.x >= target.right() && n.bounds.right() <= model.x));
        }
    }
}

#[test]
fn empty_composer_grows_then_scrolls_and_sending_is_disabled_without_content() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let field = Action::Field(Field::Composer(id));
    frame(&mut a, 1100.);
    let empty = button(&a, &field);
    assert!((78.0..=90.0).contains(&empty.h));
    assert!(!a.surface.actions.iter().any(|(_, act, _)| *act == Action::Submit(id, None)));
    a.chats.get_mut(&id).unwrap().editor.insert(&"Привет 🌱\n".repeat(7), false);
    frame(&mut a, 1100.);
    let expanded = button(&a, &field);
    assert!(expanded.h > empty.h);
    assert!(button(&a, &Action::Submit(id, None)).y > expanded.y);
    a.chats.get_mut(&id).unwrap().editor.insert(&"山\n".repeat(80), false);
    frame(&mut a, 1100.);
    let full = button(&a, &field);
    assert!(full.h <= 248.1, "{full:?}");
    let quota = button(&a, &Action::Open(Panel::Quota));
    let greeting = a.surface.tree.nodes.iter().find(|n| n.role == Role::Heading && n.name == a.lang().t(L::Greeting)).unwrap();
    assert!(quota.bottom() <= greeting.bounds.y && greeting.bounds.bottom() <= full.y);
    a.settings.show_limits = false;
    frame(&mut a, 1100.);
    assert_eq!(button(&a, &field), full);
}

#[test]
fn stop_is_busy_until_confirmation_and_cannot_be_submitted_twice() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.interrupt = c.live();
    frame(&mut a, 1100.);
    let stop = a.surface.tree.nodes.iter().find(|n| n.role == Role::Button && n.name == a.lang().t(L::Stop)).unwrap();
    assert!(!stop.enabled);
    assert!(stop.help.is_some());
    assert!(!a.surface.actions.iter().any(|(_, act, _)| matches!(act, Action::Stop(..) | Action::Submit(..))));
}

#[test]
fn quota_toolbar_handles_startup_and_providers_without_readings() {
    let mut a = scene(0);
    a.quota = QuotaCache::default();
    a.hold(Some(String::new()));
    frame(&mut a, 960.);
    assert!(!a.surface.actions.iter().any(|v| v.1 == Action::Open(Panel::Quota)));
    a.hold(None);
    a.setup.insert((ProviderKind::Claude, Target::Local), ProviderSetup::Checking);
    frame(&mut a, 960.);
    let n = a.surface.tree.nodes.iter().find(|n| n.name == "Usage limits").unwrap();
    assert!(n.enabled && n.focusable);
    let help = n.help.as_deref().unwrap();
    assert!(help.lines().any(|line| line.starts_with("Claude") && line.ends_with("Checking…")));
    assert!(help.lines().any(|line| line.starts_with("Codex") && line.ends_with("No data yet")));
}

#[test]
fn quota_settings_keep_cached_detail_but_remove_the_strip_and_countdowns() {
    let mut a = scene(0);
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = Ui { gfx: &mut gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: now_ms(), pointer: None, russian: false, animate: false, next_frame: None };
    let mut render = |a: &mut App| {
        a.surface = Surface::default();
        ui.gfx.begin(DARK.background);
        a.quota_toolbar(&mut ui, Rect::new(0., 0., 920., 36.));
        (ui.gfx.dl.instances.len(), a.surface.tree.nodes.clone())
    };
    let (all, visible) = render(&mut a);
    assert_eq!(visible.len(), 1);
    a.settings.reset_times = false;
    let (compact, small) = render(&mut a);
    assert!(all > compact);
    assert_eq!(small[0].help, visible[0].help);
    a.settings.show_limits = false;
    let (_, hidden) = render(&mut a);
    assert!(hidden.is_empty());
    assert!(a.quotas().iter().any(|i| matches!(i.decor, Decor::Meter { .. })));
}

#[test]
fn layout_uses_display_names_but_preserves_original_model_ids() {
    for (model, expected) in [("claude-sonnet-4-5-20250929", "Sonnet 4.5"), ("claude-3-5-haiku-20241022", "Haiku 3.5"), ("gpt-5.3-codex", "GPT-5.3 Codex"), ("acme-test-3", "acme-test-3")] {
        let settings = ProviderSettings { model: Some(model.into()), ..Default::default() };
        assert_eq!(models::names(Lang(false), &[], &settings).0, expected);
        assert_eq!(settings.model.as_deref(), Some(model));
    }
}

#[test]
fn only_available_model_exposes_efforts_without_overriding_default() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut setup = model_setup("Haiku");
    let ProviderSetup::Ready { models, .. } = &mut setup else { panic!() };
    models.truncate(1);
    models[0].is_default = false;
    models[0].id = "claude-haiku-4-5".into();
    models[0].label = "claude-haiku-4-5".into();
    a.setup.insert((ProviderKind::Claude, Target::Local), setup);
    frame(&mut a, 1100.);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Model · Claude · Haiku 4.5 · High"));
    let c = &a.chats[&id];
    assert!(a.model_choices(c, Selector::Effort).iter().any(|item| item.name == "Low"));
    assert_eq!(c.meta.settings.model, None);
}

#[test]
fn full_access_requires_confirmation_and_cannot_follow_a_workspace_change() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let full = Action::Pick(id, Choice::Permission(PermissionMode::Full));
    a.run(full.clone(), Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Ask);
    a.show(Panel::Select(id, Selector::Permission), Rect::default());
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|e| e.action == Action::Pick(id, Choice::Permission(PermissionMode::ReadOnly))));
    a.run(Action::Open(Panel::FullAccess(id)), Rect::default(), &mut cx);
    let pop = a.popup.as_ref().unwrap();
    assert_eq!(pop.entries[pop.selected].action, Action::Dismiss);
    a.run(full, Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Full);
    a.choose(id, Choice::Workspace(ProjectId(1), WorkspaceId(11)));
    assert!(!a.chats[&id].meta.root.target.is_local());
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Ask);
}

#[test]
fn fast_and_recommended_effort_follow_the_selected_model() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut setup = model_setup("GPT");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].supports_fast = true;
        models[1].default_effort = Some("low".into());
    }
    a.setup.insert((ProviderKind::Codex, Target::Local), setup);
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    a.choose(id, Choice::Fast(true));
    let next = |a: &App| {
        let c = &a.chats[&id];
        c.next_settings(models::catalogue(&a.setup, &c.meta))
    };
    assert!(next(&a).fast);
    assert_eq!(next(&a).effort.as_deref(), Some("high"));
    a.choose(id, Choice::Effort(Some("high".into())));
    a.choose(id, Choice::Model(ProviderKind::Codex, Some("id0".into())));
    assert!(!next(&a).fast);
    assert_eq!(next(&a).effort.as_deref(), Some("low"));
    a.choose(id, Choice::Fast(true));
    assert!(!next(&a).fast);
    a.choose(id, Choice::Effort(Some("high".into())));
    assert_eq!(next(&a).effort.as_deref(), Some("high"));
    a.choose(id, Choice::Effort(None));
    assert_eq!(next(&a).effort.as_deref(), Some("low"));
}

#[test]
fn caption_buttons_stay_reachable_above_menus_and_settings() {
    for panel in [Panel::Settings, Panel::Quota] {
        let mut a = scene(0);
        let mut g = Gfx::new(TestText, 1024);
        for scale in [1., 1.5, 2.] {
            let frame = FrameInfo { scale, ..info(640. * scale, 480. * scale) };
            a.frame(&mut g, frame);
            a.show(panel.clone(), Rect::default());
            a.frame(&mut g, frame);
            for area in [HitArea::Minimize, HitArea::Maximize, HitArea::Close] {
                let r = button(&a, &Action::Window(area));
                assert_eq!(a.hit_area(r.x + 0.5 * r.w, r.y + 0.5 * r.h), area);
            }
        }
    }
}

#[test]
fn workers_keep_results_separate_and_hide_unsupported_stops() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    for (id, kind) in [("builder", WorkerKind::Agent), ("test", WorkerKind::Task)] {
        let mut w = worker(id, id, kind, None);
        w.status = WorkerStatus::Failed;
        w.summary = Some("Failed test".into());
        c.workers.upsert(w);
    }
    c.status.ready.as_mut().unwrap().capabilities.stop_worker = false;
    let closed = a.workers(id, None);
    assert_eq!(closed.iter().filter(|row| matches!(row.action, Action::Open(Panel::Workers(_, Some(_))))).count(), 2);
    assert!(closed.iter().all(|row| !matches!(row.action, Action::StopGroup(..) | Action::Open(Panel::Confirm(..)))));
    let agents = a.workers(id, Some(WorkerKind::Agent));
    assert!(agents.iter().any(|row| row.name == "builder" && row.detail.contains("Failed test")));
    assert!(agents.iter().all(|row| row.name != "test"));
}

fn click_tuning(a: &mut App, cx: &mut Window, r: Rect) {
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
}

#[test]
fn fast_twenty_toggles_keep_the_same_anchor_focus_and_effort() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut setup = model_setup("GPT");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].supports_fast = true;
    }
    a.setup.insert((ProviderKind::Codex, Target::Local), setup.clone());
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    frame(&mut a, 1100.);
    let anchor = button(&a, &Action::Open(Panel::Select(id, Selector::Effort)));
    click_tuning(&mut a, &mut cx, anchor);
    frame(&mut a, 1100.);
    let field = a.popup.as_ref().unwrap().field;
    let fast = button(&a, &Action::Pick(id, Choice::Fast(true)));
    let low = Action::Pick(id, Choice::Effort(Some("low".into())));
    let stop = button(&a, &low);
    key(&mut a, &mut cx, Key::Home, Mods::NONE);
    for i in 0..20 {
        click_tuning(&mut a, &mut cx, fast);
        a.update(Update::Setup { provider: ProviderKind::Codex, target: Target::Local, setup: ProviderSetup::Checking });
        frame(&mut a, 1100.);
        assert_eq!(button(&a, &low), stop);
        a.update(Update::Setup { provider: ProviderKind::Codex, target: Target::Local, setup: setup.clone() });
        frame(&mut a, 1100.);
        let pop = a.popup.as_ref().unwrap();
        assert_eq!((pop.field, pop.anchor, pop.scroll, pop.selected), (field, anchor, 0., 0));
        assert_eq!(a.chats[&id].meta.settings.fast, i % 2 == 0);
        assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("low"));
        assert_eq!(button(&a, &low), stop);
        assert_eq!(button(&a, &Action::Pick(id, Choice::Fast(i % 2 != 0))), fast);
    }
    drag(&mut a, &mut cx, low, stop.right() + 80., stop.y + 8., None);
    assert_eq!(a.model_names(&a.chats[&id]).1, "High");
    for (k, name) in [(Key::Left, "Low"), (Key::Right, "High"), (Key::Home, "Low"), (Key::End, "High")] {
        key(&mut a, &mut cx, k, Mods::NONE);
        assert_eq!(a.model_names(&a.chats[&id]).1, name);
    }
    key(&mut a, &mut cx, Key::Home, Mods::NONE);
    a.update(Update::Setup { provider: ProviderKind::Codex, target: Target::Local, setup: model_setup("GPT") });
    frame(&mut a, 1100.);
    click_tuning(&mut a, &mut cx, fast);
    assert!(!a.chats[&id].meta.settings.fast);
    assert_eq!(a.popup.as_ref().unwrap().field, field);
    click_tuning(&mut a, &mut cx, Rect::new(20., 100., 8., 8.));
    assert!(a.popup.is_none());
    a.event(Event::Text("dispatch once".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    let submitted: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Submit(s) = e { Some(s.settings) } else { None }).collect();
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0].effort.as_deref(), Some("low"));
}

#[test]
fn model_picker_roundtrip_retains_scroll_and_restores_saved_defaults_without_changing_permissions() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.setup.insert((ProviderKind::Claude, Target::Local), model_setup("A"));
    a.setup.insert((ProviderKind::Codex, Target::Local), model_setup("B"));
    a.settings.provider_defaults.insert(ProviderKind::Claude, ProviderDefaults { model: DefaultModel::Id("id2".into()), effort: Some("low".into()) });
    a.choose(id, Choice::Permission(PermissionMode::Plan));
    frame(&mut a, 1100.);
    a.show(Panel::Select(id, Selector::Effort), Rect::default());
    let open = Action::Open(Panel::Select(id, Selector::Model));
    a.run(open.clone(), Rect::default(), &mut cx);
    frame(&mut a, 1100.);
    let header = button(&a, &Action::Provider(id, ProviderKind::Codex));
    a.popup.as_mut().unwrap().scroll = 154.;
    a.switch_provider(id, ProviderKind::Codex);
    frame(&mut a, 1100.);
    assert_eq!(button(&a, &Action::Provider(id, ProviderKind::Claude)).y, header.y);
    a.popup.as_mut().unwrap().scroll = 110.;
    a.switch_provider(id, ProviderKind::Claude);
    frame(&mut a, 1100.);
    assert_eq!(a.popup.as_ref().unwrap().scroll, 154.);
    assert_eq!(button(&a, &Action::Provider(id, ProviderKind::Codex)), header);
    a.run(Action::Pick(id, Choice::Model(ProviderKind::Claude, Some("id5".into()))), Rect::default(), &mut cx);
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.entries[p.selected].action, open);
    a.run(open, Rect::default(), &mut cx);
    frame(&mut a, 1100.);
    assert_eq!(a.popup.as_ref().unwrap().scroll, 154.);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.choose(id, Choice::Permission(PermissionMode::Plan));
    a.run(Action::Pick(id, Choice::ResetModel), Rect::default(), &mut cx);
    let s = &a.chats[&id].meta.settings;
    assert_eq!((s.model.as_deref(), s.effort.as_deref(), s.permissions), (Some("id2"), Some("low"), PermissionMode::Plan));
}

#[test]
fn settings_failure_rolls_back_fast_inside_open_popup() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut setup = model_setup("Claude");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].supports_fast = true;
    }
    let c = a.chats.get_mut(&id).unwrap();
    let applied = c.status.applied.clone();
    c.meta.settings = ProviderSettings::default();
    a.setup.insert((c.meta.provider, c.meta.root.target.clone()), setup);
    a.show(Panel::Select(id, Selector::Effort), Rect::default());
    let field = a.popup.as_ref().unwrap().field;
    a.tuning_action(&Action::Pick(id, Choice::Fast(true)));
    assert!(a.chats[&id].meta.settings.fast);
    assert_eq!(a.chats[&id].saving_settings, 1);
    assert_eq!(a.chats[&id].status.applied, applied);
    a.update(Update::SettingsSaved { session: id, settled: Some(ProviderSettings::default()), success: false });
    frame(&mut a, 1100.);
    assert!(!a.chats[&id].meta.settings.fast);
    assert_eq!(a.popup.as_ref().unwrap().field, field);
    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("Ошибка сохранения")));
}

#[test]
fn workers_pill_below_input_follows_its_anchor_and_exposes_active_counts() {
    let mut a = scene(1);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    let action = Action::Open(Panel::Workers(id, None));
    let mut g = Gfx::new(TestText, 1024);
    for (width, scale) in [(1180., 1.), (360., 1.25), (500., 2.)] {
        let info = FrameInfo { scale, ..info(width * scale, 720. * scale) };
        a.frame(&mut g, info);
        let pill = button(&a, &action);
        let field = button(&a, &Action::Field(Field::Composer(id)));
        assert!(pill.y >= field.bottom() && pill.x >= field.x && pill.right() <= field.right() + 0.1);
        assert!(a.surface.tree.nodes.iter().any(|n| n.bounds == pill && n.name.contains("2 агента") && n.name.contains("1 задача")));
        if a.popup.is_none() {
            a.show(Panel::Workers(id, None), pill);
        }
        a.frame(&mut g, info);
        assert_eq!(a.popup.as_ref().unwrap().anchor, pill);
        let menu = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap();
        assert!((field.y - menu.bounds.bottom() - 10. * scale).abs() < 0.1);
        assert!(menu.bounds.x >= 12. * scale && menu.bounds.right() <= (width - 12.) * scale + 0.1);
    }
}
