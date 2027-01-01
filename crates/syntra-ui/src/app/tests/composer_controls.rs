use super::*;

#[test]
fn worker_indicators_center_the_ink_between_the_dot_and_chevron() {
    use syntra_gfx::render::kind;
    for (kind, count) in [(WorkerKind::Agent, 2), (WorkerKind::Task, 9), (WorkerKind::Agent, 12)] {
        let mut a = scene(0);
        let id = a.current().unwrap();
        a.settings.sidebar_open = false;
        for i in 0..count {
            a.chats.get_mut(&id).unwrap().workers.upsert(worker(&format!("job-{i}"), "worker", kind, None));
        }
        let mut gfx = Gfx::new(TestText, 1024);
        for language in [Language::Russian, Language::English] {
            a.settings.language = language;
            for scale in [1., 1.25, 1.5] {
                for width in [1150., 370.] {
                    a.frame(&mut gfx, FrameInfo { scale, ..info(width * scale, 720. * scale) });
                    let r = button(&a, &Action::Open(Panel::Workers(id, None)));
                    let parts = || gfx.dl.instances.iter().filter(|i| r.contains(i.rect[0] + i.rect[2] / 2., i.rect[1] + i.rect[3] / 2.));
                    let dot = parts().find(|i| i.kind == kind::SOLID && i.rect[2] == 8. * scale).unwrap().rect;
                    let bounds = |glyph: bool| {
                        let mut edges = [r.right(), r.bottom(), r.x, r.y];
                        for i in parts().filter(|i| if glyph { i.kind == kind::GLYPH } else { i.kind == kind::SOLID && i.rect[2] < 2. * scale }) {
                            let [x, y, w, h] = i.rect;
                            edges = [edges[0].min(x), edges[1].min(y), edges[2].max(x + w), edges[3].max(y + h)];
                        }
                        assert!(edges[0] < edges[2]);
                        edges
                    };
                    let [left, top, right, bottom] = bounds(true);
                    let [start, up, end, down] = bounds(false);
                    let center = (r.y + r.h / 2.).round();
                    assert_eq!(dot[1] + dot[3] / 2., center);
                    assert!(((up + down) / 2. - center).abs() < 0.01);
                    assert!(((top + bottom) / 2. - center).abs() <= 0.5);
                    assert!(((dot[0] - r.x) - (r.right() - end)).abs() < 0.01);
                    let gap = left - dot[0] - dot[2];
                    assert!(gap > 0. && (gap - (start - right)).abs() <= 1.5);
                }
            }
        }
    }
}

#[test]
fn compact_footer_keeps_access_and_model_in_place_as_tasks_arrive() {
    for width in [320., 360., 418., 480.] {
        let mut a = scene(0);
        let id = a.current().unwrap();
        a.settings.sidebar_open = false;
        a.settings.language = Language::Russian;
        a.chats.get_mut(&id).unwrap().meta.settings.permissions = PermissionMode::Full;
        let mut expected = None;
        let mut previous = 0;
        for count in [0, 2, 39, 101] {
            for n in previous..count {
                a.chats.get_mut(&id).unwrap().workers.upsert(worker(&format!("job-{n}"), "worker", WorkerKind::Agent, None));
            }
            previous = count;
            frame(&mut a, width);
            let slots = [Selector::Permission, Selector::Effort].map(|s| button(&a, &Action::Open(Panel::Select(id, s))));
            assert_eq!(slots, *expected.get_or_insert(slots), "{width}, {count}");
            if count > 0 {
                let area = button(&a, &Action::Open(Panel::Workers(id, None)));
                let node = a.surface.tree.nodes.iter().find(|n| n.bounds == area && n.role == Role::Button).unwrap();
                assert!(node.help.as_ref().is_some_and(|s| s.contains(&count.to_string())));
                assert!(area.right() <= slots[1].x);
            }
        }
    }
}

#[test]
fn footer_preserves_groups_and_target_context_across_widths() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.settings.sidebar_open = false;
    a.chats.get_mut(&id).unwrap().meta.root.target = Target::wsl("guid", "Ubuntu", "dev");
    let root = a.chats[&id].meta.root.clone();
    a.navigation.stats.insert(root.clone(), Arc::new(syntra_core::git::GitStats { branch: "main".into(), ..Default::default() }));
    let mut height = None;
    for width in [1180., 800., 600., 450., 400., 350., 300., 250., 225.] {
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
        assert_eq!(target.y, model.y);
        assert_eq!(model.y, permissions.y);
        assert_eq!(model.h, *height.get_or_insert(model.h));
        assert_eq!(model.y, field.bottom() + 3.);
        assert!(project.right() <= target.x && model.right() <= permissions.x);
        assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains("WSL · dev@Ubuntu")));
        assert!(target.right() <= model.x);
        assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains("main") && n.bounds.x >= target.right() && n.bounds.right() <= model.x));
    }
}

#[test]
fn narrow_footer_preserves_operations_counts_and_full_model_name() {
    let mut a = scene(0);
    a.settings.sidebar_open = false;
    a.settings.codex_ui.statusline = "context".into();
    let id = a.current().unwrap();
    let target = Target::wsl("guid", "Ubuntu-24.04-development", "dev");
    let project = "Исходники проекта с длинным именем / production";
    a.projects[0].name = project.into();
    let model = "GPT-6.3 Astra long custom model version";
    let mut setup = model_setup(model);
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].supports_fast = true;
    }
    a.setup.insert((ProviderKind::Codex, target.clone(), None), setup);
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.project = a.projects[0].id;
    c.meta.provider = ProviderKind::Codex;
    c.meta.root.target = target;
    c.meta.settings = ProviderSettings { permissions: PermissionMode::Full, fast: true, effort: Some("high".into()), ..Default::default() };
    for i in 0..123 {
        c.workers.upsert(worker(&format!("job-{i}"), "worker", WorkerKind::Agent, None));
    }
    let mut gfx = Gfx::new(TestText, 1024);
    let select = |s| Action::Open(Panel::Select(id, s));
    let controls = [select(Selector::Project), select(Selector::Target), Action::Open(Panel::Workers(id, None)), select(Selector::Effort), suggestions::Report::Context.open(id), select(Selector::Permission)];
    let more = select(Selector::Composer);
    let mut cx = Window::default();
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        for scale in [1_f32, 1.25, 1.5, 1.75, 2.] {
            for text in [1., 1.35] {
                a.settings.text_scale = text;
                let mut baseline = None;
                for width in [800., 600., 450., 400., 350., 300., 250., 225.] {
                    let frame = FrameInfo { scale, ..info((width * scale).round(), 720. * scale) };
                    a.frame(&mut gfx, frame);
                    let input = button(&a, &Action::Field(Field::Composer(id)));
                    let row = a.surface.hits.iter().filter(|h| controls.contains(&a.surface.actions[h.action].1) || a.surface.actions[h.action].1 == more).collect::<Vec<_>>();
                    let mut x = input.x;
                    for hit in &row {
                        let r = hit.area;
                        assert!(r.x >= x - 0.01 && r.right() <= input.right() + 0.01 && r.w >= 24. * scale, "{width} {scale} {input:?} {r:?}");
                        assert!((r.y - input.bottom() - 3. * scale).abs() < 0.01);
                        assert_eq!(r.h, *baseline.get_or_insert(r.h));
                        let action = &a.surface.actions[hit.action].1;
                        assert_eq!(a.surface.at(r.x + 0.5 * r.w, r.y + 0.5 * r.h).unwrap().0, *action);
                        let node = a.surface.tree.nodes.iter().find(|n| n.bounds == r && n.role == Role::Button).unwrap();
                        assert!(node.enabled && node.focusable);
                        if r.w <= 26. * scale + 0.01 {
                            assert!(node.help.is_some(), "{}", node.name);
                        }
                        x = r.right();
                    }
                    for operation in [&controls[2], &controls[3], &controls[5]] {
                        assert!(row.iter().any(|h| &a.surface.actions[h.action].1 == operation));
                    }
                    let name = |i: usize| &a.surface.tree.nodes.iter().find(|n| n.bounds == button(&a, &controls[i])).unwrap().name;
                    assert!(name(2).contains("123"));
                    assert!(name(3).contains(model) && name(3).contains("Fast"));
                    assert!(name(5).contains(a.lang().t(L::Full)));
                    if row.len() < controls.len() {
                        let anchor = button(&a, &more);
                        click_tuning(&mut a, &mut cx, anchor);
                        let popup = a.popup.as_ref().unwrap();
                        assert_eq!(popup.kind, Panel::Select(id, Selector::Composer));
                        for action in &controls {
                            assert!(popup.entries.iter().any(|item| &item.action == action));
                        }
                        assert!(popup.entries.iter().any(|item| item.name.contains(project)));
                        assert!(popup.entries.iter().any(|item| item.name.contains("dev@Ubuntu-24.04-development")));
                        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
                    }
                }
            }
        }
    }
}

#[test]
fn footer_waits_for_spare_room_before_restoring_labels() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.settings.sidebar_open = false;
    let mut gfx = Gfx::new(TestText, 1024);
    let mut layout = |width| {
        a.frame(&mut gfx, info(width, 720.));
        (a.chats[&id].footer_mode, button(&a, &Action::Field(Field::Composer(id))).w)
    };
    let full = layout(800.).0;
    let threshold = (225..800).rev().find(|width| layout(*width as f32).0 != full).unwrap() as f32;
    let (compact, available) = layout(threshold);
    for dx in [1., 0., 1., 0., 1.] {
        assert_eq!(layout(threshold + dx).0, compact);
    }
    let restored = (1..20).map(|growth| layout(threshold + growth as f32)).find(|(_, width)| *width >= available + 7.).unwrap();
    assert_eq!(restored.0, full);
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
    let update = Batch { session: id, from: c.revision, through: c.revision + 1, changes: Arc::new(vec![Change::Status(Box::new(c.status.clone()))]) };
    a.update(Update::Session(update));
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
    a.setup.insert((ProviderKind::Claude, Target::Local, None), ProviderSetup::Checking);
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
    let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: now_ms(), pointer: None, russian: false, animate: false, next_frame: None };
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
    let cases = [
        (ProviderKind::Claude, "claude-sonnet-4-5-20250929", "Sonnet 4.5"),
        (ProviderKind::Claude, "claude-3-5-haiku-20241022", "Haiku 3.5"),
        (ProviderKind::Claude, "Claude Opus 4.5", "Opus 4.5"),
        (ProviderKind::Antigravity, "Claude Opus 4.5", "Claude Opus 4.5"),
        (ProviderKind::Antigravity, "claude-sonnet-4-5", "Claude Sonnet 4.5"),
        (ProviderKind::Codex, "gpt-5.3-codex", "GPT-5.3 Codex"),
        (ProviderKind::Claude, "acme-test-3", "acme-test-3"),
    ];
    for (provider, model, expected) in cases {
        let settings = ProviderSettings { model: Some(model.into()), ..Default::default() };
        assert_eq!(models::names(Lang(false), provider, &[], &settings).0, expected);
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
    a.setup.insert((ProviderKind::Claude, Target::Local, None), setup);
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
    a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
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
    assert_eq!(closed.iter().filter(|row| matches!(row.action, Action::WorkerControl(workers::Op::Fold { active: false, .. }))).count(), 2);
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
    a.setup.insert((ProviderKind::Codex, Target::Local, None), setup.clone());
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
        a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: ProviderSetup::Checking });
        frame(&mut a, 1100.);
        assert_eq!(button(&a, &low), stop);
        a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: setup.clone() });
        frame(&mut a, 1100.);
        let pop = a.popup.as_ref().unwrap();
        assert_eq!((pop.field, pop.anchor, pop.scroll.offset(), pop.selected), (field, anchor, 0., 0));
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
    a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: model_setup("GPT") });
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
    a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("A"));
    a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("B"));
    a.settings.provider_defaults.insert(ProviderKind::Claude, ProviderDefaults { model: DefaultModel::Id("id2".into()), effort: Some("low".into()) });
    a.choose(id, Choice::Permission(PermissionMode::Plan));
    frame(&mut a, 1100.);
    a.show(Panel::Select(id, Selector::Effort), Rect::default());
    let open = Action::Open(Panel::Select(id, Selector::Model));
    a.run(open.clone(), Rect::default(), &mut cx);
    frame(&mut a, 1100.);
    let header = button(&a, &Action::Provider(id, ProviderKind::Codex));
    a.popup.as_mut().unwrap().scroll.jump(154.);
    a.switch_provider(id, ProviderKind::Codex);
    frame(&mut a, 1100.);
    assert_eq!(button(&a, &Action::Provider(id, ProviderKind::Claude)).y, header.y);
    a.popup.as_mut().unwrap().scroll.jump(110.);
    a.switch_provider(id, ProviderKind::Claude);
    frame(&mut a, 1100.);
    assert_eq!(a.popup.as_ref().unwrap().scroll.offset(), 154.);
    assert_eq!(button(&a, &Action::Provider(id, ProviderKind::Codex)), header);
    a.run(Action::Pick(id, Choice::Model(ProviderKind::Claude, Some("id5".into()))), Rect::default(), &mut cx);
    let p = a.popup.as_ref().unwrap();
    assert_eq!(p.entries[p.selected].action, open);
    a.run(open, Rect::default(), &mut cx);
    frame(&mut a, 1100.);
    assert_eq!(a.popup.as_ref().unwrap().scroll.offset(), 154.);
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
    a.setup.insert((c.meta.provider, c.meta.root.target.clone(), c.meta.history.login), setup);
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

fn toggle_footer(a: &mut App) {
    for s in [Setting::FooterProject, Setting::FooterTarget, Setting::FooterWorkers, Setting::FooterModel, Setting::FooterEffort, Setting::FooterContext, Setting::FooterPermissions, Setting::FooterStatus, Setting::FooterPet] {
        a.setting(s);
    }
}

#[test]
fn footer_single_items_persist_and_switch_live_without_empty_space() {
    let mut a = scene(2);
    a.settings.language = Language::English;
    a.settings.reduce_motion = true;
    let id = a.current().unwrap();
    let field = Action::Field(Field::Composer(id));
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Codex;
    c.status.context = Some(ContextUsage { used_tokens: 757, window_tokens: Some(1000) });
    a.settings.codex_ui.pet = "owl".into();
    a.settings.codex_ui.statusline = "all".into();
    let default = a.settings.footer;
    assert_eq!(serde_json::from_str::<Settings>("{}").unwrap().footer, default);
    frame(&mut a, 1660.);
    let before = button(&a, &field);
    let doc = a.chats[&id].current().unwrap().bounds;
    toggle_footer(&mut a);
    frame(&mut a, 1660.);
    let empty = button(&a, &field);
    let space = empty.y - before.y;
    assert!(space >= 60.);
    assert_eq!(a.chats[&id].current().unwrap().bounds.h, doc.h + space);
    let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&a.settings).unwrap()).unwrap();
    assert_eq!(restored.footer, a.settings.footer);
    let footer_nodes = |a: &App| {
        let r = button(a, &field);
        a.surface.tree.nodes.iter().filter(|n| n.bounds.y >= r.bottom() && n.bounds.x >= r.x && n.bounds.right() <= r.right() && matches!(n.role, Role::Button | Role::Status)).map(|n| n.name.clone()).collect::<Vec<_>>()
    };
    assert!(footer_nodes(&a).is_empty());
    for (s, name) in [
        (Setting::FooterProject, "Project"),
        (Setting::FooterTarget, "Target"),
        (Setting::FooterWorkers, "agents"),
        (Setting::FooterModel, "Model"),
        (Setting::FooterEffort, "Effort"),
        (Setting::FooterContext, "24.3%"),
        (Setting::FooterPermissions, "Permissions"),
        (Setting::FooterPet, "companion"),
    ] {
        a.setting(s);
        frame(&mut a, 1660.);
        let nodes = footer_nodes(&a);
        assert!(nodes.len() == 1 && nodes[0].contains(name), "{s:?} {nodes:?}");
        if matches!(s, Setting::FooterModel | Setting::FooterEffort) {
            assert_ne!(nodes[0].contains("Model"), nodes[0].contains("Effort"));
        }
        a.setting(s);
    }
    a.setting(Setting::FooterEffort);
    a.setting(Setting::FooterStatus);
    frame(&mut a, 1660.);
    assert_eq!(footer_nodes(&a).len(), 2);
    a.setting(Setting::FooterEffort);
    a.setting(Setting::FooterStatus);
    toggle_footer(&mut a);
    frame(&mut a, 1660.);
    assert_eq!(button(&a, &field), before);
}

#[test]
fn expansion_is_continuous_across_reversals_resize_and_split_with_no_footer() {
    for follow in [true, false] {
        let mut a = scene(2);
        let id = a.current().unwrap();
        let mut cx = Window::default();
        toggle_footer(&mut a);
        let c = a.chats.get_mut(&id).unwrap();
        c.editor.insert(&"Long draft · test\n".repeat(75), false);
        c.editor.draft.attachments.push(Attachment { source: c.meta.root.clone(), image: false, media_type: "text/plain".into() });
        c.editor.select(66, true);
        let draft = c.editor.draft.clone();
        let selected = c.editor.selection();
        if !follow {
            c.current_mut().unwrap().view.reveal(BlockId(0));
        }
        let mut gfx = Gfx::new(TestText, 1024);
        let now = Instant::now();
        let mut draw = |app: &mut App, elapsed, width| {
            app.frame(&mut gfx, FrameInfo { now: now + Duration::from_millis(elapsed), ..info(width, 820.) });
            button(app, &Action::Field(Field::Composer(id)))
        };
        let normal = draw(&mut a, 0, 1640.);
        let toggle = Action::ExpandComposer(id);
        a.run(toggle.clone(), Rect::default(), &mut cx);
        assert_eq!(draw(&mut a, 5, 1640.), normal);
        let middle = draw(&mut a, 68, 1640.);
        assert!(middle.h > normal.h && middle.h < 760.);
        a.run(toggle.clone(), Rect::default(), &mut cx);
        assert_eq!(draw(&mut a, 68, 1640.), middle);
        let back = draw(&mut a, 110, 1640.);
        assert!(back.h > normal.h && back.h < middle.h);
        a.run(toggle, Rect::default(), &mut cx);
        assert_eq!(draw(&mut a, 110, 1640.), back);
        let resized = draw(&mut a, 142, 1280.);
        assert!(resized.h > back.h && resized.w < middle.w);
        let full = draw(&mut a, 330, 1280.);
        assert!(full.h > resized.h);
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        assert_eq!(draw(&mut a, 350, 1280.), full);
        assert!(draw(&mut a, 425, 1280.).h < full.h);
        assert_eq!(draw(&mut a, 550, 1640.), normal);
        assert_eq!(a.chats[&id].editor.draft, draft);
        assert_eq!(a.chats[&id].editor.selection(), selected);
        assert_eq!(a.chats[&id].current().unwrap().view.following(), follow);
        assert_eq!(a.current(), Some(id));
        assert_eq!(a.focus, Region::Composer);
    }
}

#[test]
fn lifecycle_buttons_follow_connection_turn_and_billing_state() {
    for width in [360., 1100.] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        let (conn, turn) = a.chats[&id].live().unwrap();
        let chat = a.chats.get_mut(&id).unwrap();
        chat.interrupt = chat.live();
        chat.status.turn.as_mut().unwrap().interrupting = true;
        frame(&mut a, width);
        assert!(!a.surface.actions.iter().any(|(_, action, _)| matches!(action, Action::Stop(..))));
        let chat = &a.chats[&id];
        let mut status = chat.status.clone();
        status.interrupt_rejections += 1;
        status.turn.as_mut().unwrap().interrupting = false;
        a.update(Update::Session(Batch { session: id, from: chat.revision, through: chat.revision + 1, changes: Arc::new(vec![Change::Status(Box::new(status))]) }));
        frame(&mut a, width);
        button(&a, &Action::Stop(id, conn, turn));
        let chat = a.chats.get_mut(&id).unwrap();
        chat.status.turn = None;
        chat.meta.provider = ProviderKind::Claude;
        chat.status.ready.as_mut().unwrap().capabilities.api_key_billing = true;
        frame(&mut a, width);
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.contains("API-ключ, оплата по расходу")));
        let chat = a.chats.get_mut(&id).unwrap();
        chat.status.wakeup_ms = Some(900000);
        frame(&mut a, width);
        button(&a, &Action::CancelWakeupWait(id, conn, 900000));
    }
}

#[test]
fn reopening_failed_chat_refreshes_history_and_preserves_draft() {
    let mut a = scene(1);
    frame(&mut a, 960.);
    let id = a.current().unwrap();
    a.update(Update::HistoryFailed(id));
    a.drain();
    let chat = a.chats.get_mut(&id).unwrap();
    chat.editor.draft.text = "unsent draft".into();
    chat.hide(&mut a.effects);
    a.effects.clear();
    chat.show(&mut a.effects);
    assert!(matches!(a.effects.as_slice(), [Effect::OpenSession { meta, .. }] if meta.id == id));
    let stored = StoredSession { meta: chat.meta.clone(), revision: 3, blocks: 1, workers: Workers::default(), draft: Draft::default(), view: ViewState::default() };
    a.effects.clear();
    a.update(Update::HistoryReloaded { stored: Box::new(stored), streams: Vec::new(), failure: None });
    a.drain();
    let chat = &a.chats[&id];
    assert!(chat.opened && !chat.history_failed);
    assert_eq!(chat.revision, 3);
    assert_eq!(chat.editor.draft.text.as_str(), "unsent draft");
    assert!(a.effects.iter().any(|e| matches!(e, Effect::LoadIndex { session, stream: Scope::Foreground } if *session == id)));
    assert!(!a.effects.iter().any(|e| matches!(e, Effect::Submit(_))));
}

#[test]
fn review_api_key_is_visible_before_first_send_for_the_selected_profile() {
    for width in [360., 1100.] {
        let mut a = scene(0);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.meta.provider = ProviderKind::Claude;
        c.meta.history = Default::default();
        assert!(!c.started && c.status.ready.is_none());
        let target = c.meta.root.target.clone();
        let mut setup = model_setup("Sonnet");
        let ProviderSetup::Ready { capabilities, .. } = &mut setup else { panic!() };
        capabilities.api_key_billing = true;
        a.setup.insert((ProviderKind::Claude, target.clone(), None), setup);
        frame(&mut a, width);
        let label = "API key, pay per use";
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Status && n.name.contains(label)));
        assert!(a.account_rows(Some(id)).iter().any(|row| row.name.contains(label)));
        a.setup.remove(&(ProviderKind::Claude, target, None));
        frame(&mut a, width);
        assert!(!a.surface.tree.nodes.iter().any(|n| n.name.contains(label)));
    }
}

#[test]
fn escape_releases_focus_tab_restores_selection_and_ctrl_space_opens_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.focus_field(Field::Composer(id));
    a.event(Event::Text("draft line\nsecond".into()), &mut cx);
    key(&mut a, &mut cx, Key::Home, Mods::CTRL);
    key(&mut a, &mut cx, Key::End, Mods::CTRL_SHIFT);
    let original = a.chats[&id].editor.selection();
    assert_eq!(original, 0.."draft line\nsecond".len());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.field(), None);
    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    assert_eq!(a.field(), Some(Field::Composer(id)));
    assert_eq!(a.chats[&id].editor.selection(), original);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Space, Mods::CTRL);
    assert_ne!(a.current(), Some(id));
    assert_eq!(a.chats[&id].editor.selection(), original);
}

#[test]
fn slash_suggestions_follow_deletion_and_caret_without_refocusing() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.focus_field(Field::Composer(id));
    a.chats.get_mut(&id).unwrap().editor.select_all();
    a.event(Event::Text("/clear".into()), &mut cx);
    for suffix in ["x", " "] {
        assert!(a.suggestions.is_some());
        a.event(Event::Text(suffix.into()), &mut cx);
        key(&mut a, &mut cx, Key::Backspace, Mods::NONE);
        assert!(a.suggestions.is_some());
    }
    key(&mut a, &mut cx, Key::Home, Mods::CTRL);
    assert!(a.suggestions.is_none());
    key(&mut a, &mut cx, Key::End, Mods::CTRL);
    assert!(a.suggestions.is_some());
}

#[test]
fn waiting_dots_stagger_inside_a_stable_disabled_button_and_settle() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().attaching = 1;
    let mut gfx = Gfx::new(TestText, 1024);
    let start = Instant::now();
    let mut bounds = None;
    for ms in [0, 180, 300, 420, 600, 960, 1140] {
        a.settings.reduce_motion = ms == 1140;
        a.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(ms), ..info(720., 720.) });
        let name = a.lang().t(L::Attaching);
        let mut nodes = a.surface.tree.nodes.iter().filter(|n| n.role == Role::Button && n.name == name);
        let r = nodes.next().unwrap().bounds;
        assert!(nodes.next().is_none());
        assert_eq!(r, *bounds.get_or_insert(r));
        let dots = gfx.dl.instances.iter().filter(|i| i.rect[2] == 3. && i.rect[3] == 3. && r.contains(i.rect[0], i.rect[1])).collect::<Vec<_>>();
        assert_eq!(dots.len(), 3);
        for (i, dot) in dots.iter().enumerate() {
            let rise = r.y + r.h * 0.5 - dot.rect[1] - 1.5;
            if ms == 180 + i as u64 * 120 {
                assert_eq!(rise, 3.);
            } else if ms >= 600 || ms == 0 {
                assert_eq!(rise, 0.);
            }
            assert!((0. ..=3.).contains(&rise));
        }
    }
    a.settings.reduce_motion = false;
    frame(&mut a, 720.);
    assert!(a.chats[&id].wait_since.is_some());
    a.chats.get_mut(&id).unwrap().attaching = 0;
    frame(&mut a, 720.);
    assert!(a.chats[&id].wait_since.is_none());
}

#[test]
fn wrapped_and_scrolled_cyrillic_paste_keeps_symmetric_insets() {
    for width in [320., 460., 1280.] {
        let mut a = scene(1);
        let id = a.current().unwrap();
        a.settings.reduce_motion = true;
        a.settings.sidebar_open = false;
        let editor = &mut a.chats.get_mut(&id).unwrap().editor;
        editor.insert(&"Привет".repeat(900), false);
        editor.select_all();
        for expanded in [false, true] {
            let editor = &mut a.chats.get_mut(&id).unwrap().editor;
            if expanded {
                editor.toggle_expansion();
            }
            editor.push(-72., Feel::Direct);
            frame(&mut a, width);
            let area = button(&a, &Action::Field(Field::Composer(id)));
            let view = a.chats[&id].editor.viewport;
            assert_eq!(view.x - area.x, 12.);
            assert_eq!(area.right() - view.right(), 12.);
            assert!(view.bottom() <= button(&a, &Action::Attach(id)).y);
            let editor = &mut a.chats.get_mut(&id).unwrap().editor;
            assert!(editor.push(72., Feel::Direct) || editor.push(-72., Feel::Direct));
        }
    }
}
