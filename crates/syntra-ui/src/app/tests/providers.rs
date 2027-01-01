use super::*;
use preferences::{Page, Select};
use syntra_core::command::PermissionMode;

fn discovery(kind: ProviderKind) -> ProviderSetup {
    let mut setup = model_setup("Other");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[1].id = format!("verified-{}", kind.label());
        models[1].label = kind.suggested_model().into();
    }
    setup
}

fn new_chat(a: &mut App, cx: &mut Window, p: ProviderKind) -> SessionId {
    a.settings.provider_defaults.clear();
    a.settings.zcode |= p == ProviderKind::ZCode;
    a.settings.preferred = p;
    key(a, cx, Key::Char('t'), Mods::CTRL);
    a.current().unwrap()
}

#[test]
fn unavailable_suggestions_hold_drafts_until_explicit_choice_or_real_discovery() {
    for kind in ProviderKind::ALL.into_iter().filter(|p| !p.suggested_model().is_empty()) {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = new_chat(&mut a, &mut cx, kind);
        assert!(a.chats[&id].meta.settings.awaiting_catalog);
        assert!(a.model_names(&a.chats[&id]).0.contains(kind.suggested_model()));
        a.event(Event::Text("held".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
        assert_eq!(a.chats[&id].editor.draft.text, "held");
        let setup = |target, setup| Update::Setup { login: None, provider: kind, target, setup };
        a.update(setup(Target::wsl("guid", "Ubuntu", "dev"), discovery(kind)));
        let mut other = model_setup("Other");
        if let ProviderSetup::Ready { models, .. } = &mut other {
            models.remove(0);
        }
        a.update(setup(Target::Local, other));
        frame(&mut a, 1280.);
        assert!(a.chats[&id].meta.settings.awaiting_catalog);
        a.choose(id, Choice::Model(kind, Some("id2".into())));
        a.choose(id, Choice::Effort(Some("low".into())));
        a.update(setup(Target::Local, discovery(kind)));
        frame(&mut a, 1280.);
        assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("id2"));
        assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("low"));
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        let new = new_chat(&mut a, &mut cx, kind);
        let settings = a.chats[&new].meta.settings.clone();
        assert_eq!(settings.model, Some(format!("verified-{}", kind.label())));
        assert_eq!(settings.effort.as_deref(), Some("high"));
        a.event(Event::Text("once".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Submit(s) if s.session == new && s.settings == settings)));
    }
}

#[test]
fn discovery_rejects_lookalikes_ambiguous_names_and_unsupported_effort() {
    for kind in ProviderKind::ALL.into_iter().filter(|p| !p.suggested_model().is_empty()) {
        let ProviderSetup::Ready { mut models, .. } = discovery(kind) else { panic!() };
        models[2].label = format!("{} Mini", kind.suggested_model());
        assert_eq!(kind.suggestion(&models), Some(&models[1]));
        models[1].efforts = vec!["low".into()];
        models[1].default_effort = None;
        assert!(!Settings::default().for_new_chat(kind, &models).available(&models));
        models[2].label = kind.suggested_model().into();
        assert!(kind.suggestion(&models).is_none());
    }
}

#[test]
fn stable_model_tabs_scroll_and_async_status() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("Opus"));
    frame(&mut a, 1280.);
    a.show(Panel::Select(id, Selector::Model), Rect::default());
    let bounds = |a: &App| {
        let menu = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap();
        let tab = |name| a.surface.tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name == name).unwrap().bounds;
        (menu.bounds, tab("Claude"), tab("Codex"))
    };
    frame(&mut a, 1280.);
    let original = bounds(&a);
    a.popup.as_mut().unwrap().scroll = 66.;
    a.update(Update::Setup { login: None, provider: ProviderKind::Claude, target: Target::Local, setup: ProviderSetup::Checking });
    frame(&mut a, 1280.);
    assert_eq!(bounds(&a), original);
    a.update(Update::Setup { login: None, provider: ProviderKind::Claude, target: Target::Local, setup: model_setup("Opus") });
    frame(&mut a, 1280.);
    assert_eq!(a.popup.as_ref().unwrap().scroll, 66.);
    for i in 0..20 {
        let setup = match i % 3 {
            0 => ProviderSetup::Checking,
            1 => ProviderSetup::Failed { reason: "fixture".into() },
            _ => ProviderSetup::Missing { searched: "test".into(), tools: None },
        };
        a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
        key(&mut a, &mut cx, if i % 2 == 0 { Key::Right } else { Key::Left }, Mods::NONE);
        frame(&mut a, 1280.);
        assert_eq!(bounds(&a), original);
        assert_eq!(a.popup.as_ref().unwrap().scroll, if i % 2 == 0 { 0. } else { 66. });
    }
}

#[test]
fn disabling_preferred_preserves_running_work_and_reenabling_restores_preference() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let (conn, turn) = a.chats[&id].live().unwrap();
    a.setting(Setting::Provider(ProviderKind::Claude));
    assert_eq!(a.settings.preferred_provider(), Some(ProviderKind::Codex));
    a.run(Action::Stop(id, conn, turn), Rect::default(), &mut cx);
    assert!(a.take_effects().iter().any(|effect| matches!(effect, Effect::Agent(CommandEnvelope { command: AgentCommand::Interrupt { .. }, .. }))));
    a.setting(Setting::Provider(ProviderKind::Codex));
    let before = a.current();
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    assert_eq!(a.current(), before);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|item| matches!(item.action, Action::OpenImport(_))));
    a.setting(Setting::Provider(ProviderKind::Claude));
    assert_eq!(a.settings.preferred_provider(), Some(ProviderKind::Claude));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::RefreshSetup { target: Target::Local })));
}

#[test]
fn provider_discovery_between_arrow_and_enter_preserves_the_highlight() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.settings.preferred = ProviderKind::Claude;
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    frame(&mut a, 1280.);
    let Action::Setting(Setting::Menu(field @ Select::Provider(_))) = a.popup.as_ref().unwrap().entries[0].action else { panic!() };
    a.setting(Setting::Menu(field));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: discovery(ProviderKind::Codex) });
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.preferred_provider(), Some(ProviderKind::Codex));
}

#[test]
fn refreshing_a_reordered_catalogue_keeps_the_highlight_on_the_same_model() {
    use syntra_core::records::DefaultModel;
    let mut a = scene(0);
    let mut cx = Window::default();
    let provider = ProviderKind::Codex;
    a.settings.provider_defaults.entry(provider).or_default().model = DefaultModel::Provider;
    let mut setup = model_setup("Demo");
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: setup.clone() });
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::Inspect(provider));
    frame(&mut a, 1280.);
    let item = a.popup.as_ref().unwrap().entries.iter().find(|i| i.name == "Codex · Default model").unwrap();
    let Action::Setting(Setting::Menu(field)) = item.action else { panic!() };
    a.setting(Setting::Menu(field));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models.swap(1, 3);
    }
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup });
    frame(&mut a, 1280.);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.defaults(provider).model, DefaultModel::Id("id0".into()));
}

#[test]
fn workspace_controls_use_the_sidebar_working_section_name() {
    let mut a = scene(1);
    a.settings.language = Language::English;
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Workspace);
    let items = &a.popup.as_ref().unwrap().entries;
    let name = items.iter().find(|i| i.action == Action::Setting(Setting::Working)).unwrap();
    assert_eq!(name.name, "Working");
    let limit = items.iter().find(|i| i.action == Action::Setting(Setting::Menu(Select::WorkLimit))).unwrap();
    assert!(limit.name.contains(&name.name));
}

#[test]
fn provider_default_values_fit_the_combo_in_both_languages() {
    for (language, expected) in [(Language::Russian, "Автоматически"), (Language::English, "Provider default")] {
        let mut a = scene(1);
        a.settings.language = language;
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Providers);
        a.setting(Setting::Inspect(ProviderKind::Claude));
        let mut g = frame(&mut a, 1280.);
        let ui = &mut Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut g, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: a.lang().0, animate: false, next_frame: None };
        let rows = &a.popup.as_ref().unwrap().entries;
        for (field, label) in [(preferences::FieldKind::Model(ProviderKind::Claude), expected), (preferences::FieldKind::Effort(ProviderKind::Claude), a.lang().t(L::DefaultEffort))] {
            let item = rows.iter().find(|i| i.action == Action::Setting(Setting::Menu(Select::Provider(field)))).unwrap();
            assert_eq!(item.value.as_deref(), Some(label));
            assert!(ui.measure(label, Style::Control) <= 220. - 37.);
        }
    }
}

#[test]
fn permission_modes_explain_their_scope_before_selection() {
    for language in [Language::Russian, Language::English] {
        let mut a = scene(1);
        a.settings.language = language;
        let id = a.current().unwrap();
        for provider in [ProviderKind::Claude, ProviderKind::Codex] {
            a.chats.get_mut(&id).unwrap().meta.provider = provider;
            a.show(Panel::Select(id, Selector::Permission), Rect::default());
            frame(&mut a, 340.);
            for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits, PermissionMode::Plan, PermissionMode::ReadOnly, PermissionMode::Full] {
                if provider.supports_permission(mode) {
                    let label = a.lang().permission(mode);
                    assert!(a.surface.tree.nodes.iter().any(|n| n.name == label && n.show_help && n.help.as_deref() == Some(a.lang().permission_help(mode))), "{label}");
                }
            }
        }
    }
}

#[test]
fn default_access_is_explicit_scoped_and_reversible() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let prior = a.current().unwrap();
    a.run(Action::ConfirmDefaultAccess, Rect::default(), &mut cx);
    assert_eq!(a.settings.default_access, DefaultAccess::Ask);
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Permissions);
    let Action::Setting(Setting::Menu(field @ Select::Provider(_))) = a.popup.as_ref().unwrap().entries[0].action else { panic!() };
    a.setting(Setting::Menu(field));
    a.setting(Setting::Pick(field, 3));
    frame(&mut a, 520.);
    let pop = a.popup.as_ref().unwrap();
    assert_eq!(pop.kind, Panel::FullDefault);
    assert_eq!(pop.entries[pop.selected].action, Action::Dismiss);
    let confirm = button(&a, &Action::ConfirmDefaultAccess);
    a.event(Event::MouseMove { x: confirm.x + 8., y: confirm.y + 8., mods: Mods::NONE }, &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.settings.default_access, DefaultAccess::Ask);
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Permissions);
    a.setting(Setting::Menu(field));
    a.setting(Setting::Pick(field, 3));
    a.run(Action::ConfirmDefaultAccess, Rect::default(), &mut cx);
    assert_eq!(a.settings.default_access, DefaultAccess::Full);
    assert_eq!(a.chats[&prior].meta.settings.permissions, PermissionMode::Ask);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.run(Action::NewIn(ProjectId(1), WorkspaceId(11)), Rect::default(), &mut cx);
    let wsl = a.current().unwrap();
    assert_eq!(a.chats[&wsl].meta.settings.permissions, PermissionMode::Full);
    assert!(!a.chats[&wsl].meta.root.target.is_local());
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Permissions);
    a.setting(Setting::Menu(field));
    a.setting(Setting::Pick(field, 0));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    a.run(Action::Split(Side::Right), Rect::default(), &mut cx);
    assert_ne!(a.current(), Some(wsl));
    assert_eq!(a.chats[&a.current().unwrap()].meta.settings.permissions, PermissionMode::Ask);
}

#[test]
fn switching_disabled_provider_does_not_elevate_an_existing_chat() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = new_chat(&mut a, &mut cx, ProviderKind::Codex);
    a.choose(id, Choice::Permission(PermissionMode::ReadOnly));
    a.settings.default_access = DefaultAccess::Full;
    a.setting(Setting::Provider(ProviderKind::Codex));
    assert_eq!(a.chats[&id].meta.provider, ProviderKind::Claude);
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Plan);
    a.update(Update::Setup { login: None, provider: ProviderKind::Codex, target: Target::Local, setup: discovery(ProviderKind::Codex) });
    assert!(a.chats[&id].meta.settings.awaiting_catalog);
}

#[test]
fn unavailable_suggested_model_remains_in_the_settings_menu() {
    let mut a = scene(1);
    a.settings.provider_defaults.clear();
    let mut setup = model_setup("Opus 5.5");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models.remove(0);
        models.truncate(3);
        for (m, name) in models.iter_mut().zip(["Opus 5.5", "Fable 5.2", "Sonnet 5.5"]) {
            m.label = name.into();
        }
    }
    a.update(Update::Setup { login: None, provider: ProviderKind::Claude, target: Target::Local, setup });
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::Inspect(ProviderKind::Claude));
    frame(&mut a, 1280.);
    let item = a.popup.as_ref().unwrap().entries.iter().find(|i| i.value.as_deref() == Some("Opus 5.6")).unwrap().clone();
    let Action::Setting(Setting::Menu(field)) = item.action else { panic!() };
    a.setting(Setting::Menu(field));
    frame(&mut a, 1280.);
    let options: Vec<_> = a.surface.tree.nodes.iter().filter(|n| n.role == Role::MenuItem).map(|n| (&n.name, n.mark)).collect();
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Heading && n.name == "Выбор модели"));
    assert!(options.iter().any(|(s, _)| s.contains("Не удалось проверить")));
    assert_eq!(options.iter().filter(|(s, checked)| s.contains("Opus 5.6") && *checked == Some(syntra_gfx::a11y::Mark::Choice(true))).count(), 1);
}

#[test]
fn offline_alias_survives_restore_then_resolves_once_and_unknown_model_is_selectable() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let p = ProviderKind::Claude;
    let settings = &mut a.chats.get_mut(&id).unwrap().meta.settings;
    settings.model = Some("opus".into());
    let update = |setup| Update::Setup { login: None, provider: p, target: Target::Local, setup };
    a.update(update(ProviderSetup::Failed { reason: "offline".into() }));
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("opus"));
    assert!(a.model_names(&a.chats[&id]).0.contains("⚠"));
    let mut setup = discovery(p);
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[1].aliases.push("opus".into());
        models[2].id = "unknown".into();
        models[2].label = "New family".into();
        models[3].unavailable = true;
    }
    a.update(update(setup));
    frame(&mut a, 1280.);
    let chat = &a.chats[&id];
    assert_eq!(chat.meta.settings.model.as_deref(), Some("verified-Claude"));
    let rows = a.model_choices(chat, Selector::Model);
    assert_eq!(rows.iter().filter(|i| i.checked == Some(true) && i.name == "Opus 5.6").count(), 1);
    assert!(!rows.iter().any(|i| i.action == Action::Pick(id, Choice::Model(p, Some("id2".into())))));
    a.show(Panel::Select(id, Selector::Model), Rect::default());
    assert!(a.tuning_action(&rows.iter().find(|i| i.name == "New family").unwrap().action));
    assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("unknown"));
}

#[test]
fn effort_preview_commits_once_and_cancels_on_loss_or_model_change() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().meta.settings.model = Some("id1".into());
    a.setup.insert((ProviderKind::Claude, Target::Local, None), model_setup("Lab"));
    a.show(Panel::Select(id, Selector::Effort), Rect::default());
    frame(&mut a, 1280.);
    let low = button(&a, &Action::Pick(id, Choice::Effort(Some("low".into()))));
    let (x, y) = (low.x + 20., low.y + 12.);
    let press = Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE };
    let release = Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE };
    let changes = |a: &mut App| a.take_effects().iter().filter(|e| matches!(e, Effect::EditSession { edit: SessionEdit::Settings(_), .. })).count();
    a.take_effects();
    a.event(press.clone(), &mut cx);
    for dx in [190., 20., 85., 160., 0.] {
        a.event(Event::MouseMove { x: x + dx, y, mods: Mods::NONE }, &mut cx);
        frame(&mut a, 1280.);
        assert_eq!(changes(&mut a), 0);
    }
    a.event(Event::CaptureLost, &mut cx);
    a.event(release.clone(), &mut cx);
    assert_eq!(changes(&mut a), 0);
    a.event(press.clone(), &mut cx);
    a.event(release.clone(), &mut cx);
    assert_eq!(changes(&mut a), 1);
    assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("low"));
    a.event(press, &mut cx);
    a.choose(id, Choice::Model(ProviderKind::Claude, Some("id3".into())));
    a.event(release, &mut cx);
    assert_eq!(changes(&mut a), 1);
    assert_eq!(a.chats[&id].meta.settings.effort, None);
}

#[test]
fn rejected_effort_restores_only_the_matching_request() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = &a.chats[&id];
    let requested = chat.meta.settings.clone();
    let accepted = ProviderSettings { effort: Some("low".into()), ..requested.clone() };
    let update = Update::TuningRejected { session: id, connection: chat.status.connection.unwrap(), requested, accepted };
    a.update(update.clone());
    frame(&mut a, 1100.);
    assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("low"));
    a.choose(id, Choice::Effort(Some("medium".into())));
    a.update(update);
    frame(&mut a, 1100.);
    assert_eq!(a.chats[&id].meta.settings.effort.as_deref(), Some("medium"));
}

#[test]
fn project_model_only_affects_new_chats_for_the_same_provider_project_and_target() {
    for provider in ProviderKind::ALL {
        let mut a = scene(0);
        let mut cx = Window::default();
        let other = if provider == ProviderKind::Codex { ProviderKind::Claude } else { ProviderKind::Codex };
        let wsl = Target::wsl("guid", "Ubuntu", "dev");
        for target in [Target::Local, wsl.clone()] {
            for p in ProviderKind::ALL {
                a.setup.insert((p, target.clone(), None), discovery(p));
            }
        }
        let source = new_chat(&mut a, &mut cx, provider);
        a.choose(source, Choice::Model(provider, Some("id2".into())));
        a.choose(source, Choice::Effort(Some("low".into())));
        a.choose(source, Choice::Permission(PermissionMode::Full));
        let original = a.chats[&source].meta.clone();
        let entries = a.model_choices(&a.chats[&source], Selector::Model);
        let save = entries.into_iter().find(|r| matches!(r.action, Action::ProjectModel(_, _, true))).unwrap().action;
        a.take_effects();
        a.run(save.clone(), Rect::default(), &mut cx);
        assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SaveSettings(s) if s.project_models.len() == 1)));
        assert_eq!(a.chats[&source].meta, original);
        let new = new_chat(&mut a, &mut cx, provider);
        let settings = &a.chats[&new].meta.settings;
        assert_eq!(settings.model.as_deref(), Some("id2"));
        assert_eq!(settings.effort.as_deref(), Some("low"));
        assert!(!settings.fast && settings.permissions == PermissionMode::Ask);
        let rule = &a.settings.project_models[0];
        let mut changed = original.clone();
        changed.root.target = Target::wsl("guid", "Ubuntu", "dev");
        assert!(!rule.applies_to(&changed));
        let mut remote = rule.clone();
        remote.target = wsl;
        changed.root.target = Target::wsl("guid", "Renamed", "dev");
        assert!(remote.applies_to(&changed));
        changed.root.target = Target::wsl("other", "Ubuntu", "dev");
        assert!(!remote.applies_to(&changed));
        changed.root.target = Target::wsl("guid", "Ubuntu", "test");
        assert!(!remote.applies_to(&changed));
        a.choose(new, Choice::Workspace(ProjectId(1), WorkspaceId(11)));
        assert_ne!(a.chats[&new].meta.settings.model.as_deref(), Some("id2"));
        assert_eq!(a.chats[&new].meta.settings.effort, a.settings.defaults(provider).effort);
        a.choose(new, Choice::Workspace(ProjectId(2), WorkspaceId(2)));
        assert_ne!(a.chats[&new].meta.settings.model.as_deref(), Some("id2"));
        a.choose(new, Choice::Workspace(ProjectId(1), WorkspaceId(1)));
        assert_eq!(a.chats[&new].meta.settings.model.as_deref(), Some("id2"));
        a.choose(new, Choice::Model(other, None));
        assert_ne!(a.chats[&new].meta.settings.model.as_deref(), Some("id2"));
        a.choose(new, Choice::Model(provider, None));
        let entries = a.model_choices(&a.chats[&new], Selector::Model);
        let clear = entries.into_iter().find(|r| matches!(r.action, Action::ProjectModel(_, _, false))).unwrap().action;
        a.run(clear, Rect::default(), &mut cx);
        assert!(a.settings.project_models.is_empty());
        assert_eq!(a.chats[&new].meta.settings.model.as_deref(), Some("id2"));
        a.setup.remove(&(provider, Target::Local, None));
        a.run(save, Rect::default(), &mut cx);
        assert!(a.settings.project_models.is_empty());
    }
}

#[test]
fn missing_project_model_or_effort_holds_the_draft_until_a_user_selection() {
    for removed in [true, false] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let provider = ProviderKind::Codex;
        let mut setup = discovery(provider);
        if let ProviderSetup::Ready { models, .. } = &mut setup {
            if removed {
                models.retain(|m| m.id != "id2");
            } else {
                models.iter_mut().for_each(|m| m.efforts.retain(|v| v != "low"));
            }
        }
        a.setup.insert((provider, Target::Local, None), setup);
        a.settings.project_models.push(ProjectModel { project: ProjectId(1), target: Target::Local, provider, model: "id2".into(), effort: Some("low".into()) });
        let id = new_chat(&mut a, &mut cx, provider);
        assert_eq!(a.chats[&id].meta.settings.model.as_deref(), Some("id2"));
        a.event(Event::Text("keep the draft".into()), &mut cx);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Submit(_))));
        assert_eq!(a.chats[&id].editor.draft.text, "keep the draft");
        assert!(a.popup.is_some());
        a.choose(id, Choice::Model(provider, Some("id3".into())));
        assert!(a.model_available(id));
        assert_eq!(a.settings.project_models[0].model, "id2");
    }
}

fn begin_npm_download() -> (App, u64, syntra_core::maintenance::Ticket) {
    use syntra_core::maintenance::{Method, Report, Ticket};
    let mut a = scene(0);
    let provider = ProviderKind::Codex;
    a.take_effects();
    a.setting(Setting::CheckVersion(provider));
    a.setting(Setting::CheckVersion(provider));
    let effects = a.take_effects();
    let [Effect::Maintain { request, target: Target::Local, install: None, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    let ticket = Ticket { executable: "C:/Program Files/CLI".into(), provider, method: Method::Npm, installed: "1.0.0".into(), latest: "2.0.0".into(), channel: "latest".into() };
    let report = Report { executable: ticket.executable.clone(), installed: Some(ticket.installed.clone()), latest: Some(ticket.latest.clone()), method: Method::Npm, channel: Some("latest".into()), ticket: Some(ticket.clone()), issue: None };
    a.update(Update::Maintenance { request: *request, result: Ok(Box::new(report)) });
    a.drain();
    let field = Select::Provider(preferences::FieldKind::Application(provider));
    a.setting(Setting::Menu(field));
    assert!(a.take_effects().is_empty());
    a.setting(Setting::Pick(field, 0));
    let effects = a.take_effects();
    let [Effect::DownloadNpm { request, ticket: confirmed, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(**confirmed, ticket);
    assert!(!a.maintenance.installing());
    (a, *request, ticket)
}

#[test]
fn review_provider_install_requires_explicit_selection_and_blocks_only_during_install() {
    use crate::effect::MaintenanceFailure;
    let (mut a, download, ticket) = begin_npm_download();
    let mut cx = Window::default();
    a.update(Update::NpmDownloaded { request: download, prefix: "tools folder".into() });
    a.drain();
    let effects = a.take_effects();
    let [Effect::SaveSettings(saved), Effect::Maintain { request, install: Some(syntra_core::maintenance::Operation::Update(confirmed)), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(saved.npm_repairs[0].prefix, "tools folder");
    assert_eq!(**confirmed, ticket);
    assert_ne!(*request, download);
    a.setting(Setting::CancelDownload(download));
    assert!(a.take_effects().is_empty());
    a.update(Update::Maintenance { request: request + 1, result: Err(MaintenanceFailure::Interrupted) });
    a.drain();
    assert!(a.maintenance.installing() && a.update_busy());
    a.event(Event::CloseRequested, &mut cx);
    assert!(!a.closing);
    a.update(Update::Maintenance { request: *request, result: Err(MaintenanceFailure::InUse) });
    a.drain();
    assert!(!a.maintenance.installing());
    assert!(a.settings.npm_repairs.is_empty());
    a.event(Event::CloseRequested, &mut cx);
    assert!(a.closing);
}

#[test]
fn review_npm_cancel_close_and_download_error_never_start_install() {
    use syntra_core::maintenance::{Issue, Method, Report};
    for mode in ["cancel", "close", "failed"] {
        let (mut a, request, ticket) = begin_npm_download();
        a.show(Panel::Settings, Rect::default());
        a.category(preferences::Page::Providers);
        a.setting(Setting::Inspect(ticket.provider));
        frame(&mut a, 1280.);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|r| r.action == Action::Setting(Setting::CancelDownload(request))));
        if mode == "cancel" {
            a.setting(Setting::CancelDownload(request));
            assert!(a.take_effects().contains(&Effect::CancelNpmDownload(request)));
        } else if mode == "close" {
            a.shutdown();
            assert!(a.closing);
        } else {
            let report = Report { executable: ticket.executable, installed: Some(ticket.installed), latest: Some(ticket.latest), method: Method::Npm, channel: None, issue: Some(Issue::NpmDownload), ticket: None };
            a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
            a.drain();
        }
        a.update(Update::NpmDownloaded { request, prefix: "tools folder".into() });
        a.drain();
        assert!(a.settings.npm_repairs.is_empty());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Maintain { .. })));
    }
}

#[test]
fn choosing_another_executable_cancels_the_running_npm_download() {
    let (mut a, request, ticket) = begin_npm_download();
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Providers);
    a.setting(Setting::Inspect(ticket.provider));
    a.take_effects();
    let path = std::env::temp_dir().join("codex.exe");
    a.provider_path(ticket.provider, Target::Local, Some(&path));
    let effects = a.take_effects();
    assert!(effects.contains(&Effect::CancelNpmDownload(request)));
    assert!(effects.iter().any(|e| matches!(e, Effect::RecheckProvider { provider, target: Target::Local } if *provider == ticket.provider)));
    a.update(Update::NpmDownloaded { request, prefix: "tools folder".into() });
    a.drain();
    assert!(a.settings.npm_repairs.is_empty());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Maintain { install: Some(syntra_core::maintenance::Operation::Update(_)), .. })));
}

#[test]
fn saved_npm_repair_replaces_the_plain_npm_installer() {
    use syntra_core::maintenance::{Installer, Inventory, NpmRepair, Operation};
    let mut a = scene(0);
    let provider = ProviderKind::Codex;
    a.settings.npm_repairs.push(NpmRepair { provider, target: Target::Local, prefix: "tools folder".into(), version: "2.0.0".into() });
    a.setup.insert((provider, Target::Local, None), ProviderSetup::Missing { searched: "PATH".into(), tools: None });
    a.show(Panel::Settings, Rect::default());
    a.category(preferences::Page::Providers);
    a.setting(Setting::Inspect(provider));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Inspect), .. } = e { Some(request) } else { None }).unwrap();
    a.update(Update::Inventory { request, inventory: Inventory { commands: vec![(Installer::Npm, "npm install".into())], ..Default::default() } });
    a.drain();
    let repair = Action::CopyCommand("npm install -g @openai/codex@2.0.0 --prefix 'tools folder'".into());
    for expanded in [false, true] {
        if expanded {
            a.setting(Setting::ExpandInstall);
        }
        frame(&mut a, 1280.);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert_eq!(rows.iter().filter(|r| r.action == repair).count(), 1);
        assert!(!rows.iter().any(|r| matches!(r.action, Action::Setting(Setting::ConfirmInstall | Setting::SelectInstaller(Some(_))))));
    }
    a.setting(Setting::ConfirmInstall);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Maintain { .. })));
    assert!(!a.maintenance.installing());
}

#[test]
fn review_npm_repair_survives_missing_check_and_restart_until_cli_works() {
    use syntra_core::maintenance::{Issue, Method, Report};
    for language in [Language::English, Language::Russian] {
        let mut a = scene(0);
        a.settings.language = language;
        let provider = ProviderKind::Codex;
        a.take_effects();
        a.setting(Setting::CheckVersion(provider));
        let effects = a.take_effects();
        let [Effect::Maintain { request, .. }] = effects.as_slice() else { panic!() };
        let report = Report { executable: "cli".into(), installed: None, latest: Some("2.0.0".into()), method: Method::Npm, channel: None, issue: Some(Issue::NpmTimeout { prefix: "tools folder".into() }), ticket: None };
        a.update(Update::Maintenance { request: *request, result: Ok(Box::new(report)) });
        a.drain();
        a.show(Panel::Settings, Rect::default());
        a.category(preferences::Page::Providers);
        a.setting(Setting::Inspect(provider));
        frame(&mut a, 1280.);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert!(rows.iter().any(|r| r.detail.contains(if a.lang().0 { "Время установки npm истекло" } else { "npm timed out" })));
        let command = "npm install -g @openai/codex@2.0.0 --prefix 'tools folder'";
        assert!(rows.iter().any(|row| row.action == Action::CopyCommand(command.into())));
        assert!(!a.maintenance.installing());
        let installs: Vec<_> = a.take_effects().into_iter().filter_map(|e| if let Effect::Maintain { request, install, .. } = e { Some((request, install)) } else { None }).collect();
        let [(request, Some(syntra_core::maintenance::Operation::Inspect))] = installs.as_slice() else { panic!("{installs:?}") };
        a.update(Update::Inventory { request: *request, inventory: Default::default() });
        a.drain();
        a.setting(Setting::CheckVersion(provider));
        let effects = a.take_effects();
        let [Effect::Maintain { request, .. }] = effects.as_slice() else { panic!("{effects:?}") };
        a.update(Update::Maintenance { request: *request, result: Err(crate::effect::MaintenanceFailure::Missing) });
        a.drain();
        frame(&mut a, 1280.);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.action == Action::CopyCommand(command.into())));
        let mut restarted = scene(0);
        restarted.settings = serde_json::from_slice(&serde_json::to_vec(&a.settings).unwrap()).unwrap();
        restarted.show(Panel::Settings, Rect::default());
        restarted.category(preferences::Page::Providers);
        restarted.setting(Setting::Inspect(provider));
        frame(&mut restarted, 1280.);
        assert!(restarted.popup.as_ref().unwrap().entries.iter().any(|row| row.action == Action::CopyCommand(command.into())));
        restarted.update(Update::Setup { login: None, provider, target: Target::Local, setup: model_setup("GPT") });
        restarted.drain();
        frame(&mut restarted, 1280.);
        assert!(!restarted.popup.as_ref().unwrap().entries.iter().any(|row| row.action == Action::CopyCommand(command.into())));
    }
}

#[test]
fn acp_opt_in_keeps_stored_effort_and_uses_conservative_access() {
    let mut s: Settings = serde_json::from_str("{}").unwrap();
    for &agent in syntra_core::event::AcpAgent::ALL {
        let p = ProviderKind::Acp(agent);
        assert!(!s.enabled(p));
        s.toggle_provider(p);
        let mut defaults = s.defaults(p);
        assert!(defaults.effort.is_none());
        defaults.effort = Some("medium".into());
        s.provider_defaults.insert(p, defaults);
        s.preferred = p;
        let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.preferred_provider(), Some(p));
        assert_eq!(restored.quota_providers().any(|q| q == p), p == ProviderKind::ANTIGRAVITY);
        assert_eq!(restored.for_new_chat(p, &[]).effort.as_deref(), Some("medium"));
        assert_eq!(p.switched_access(PermissionMode::Full, true), PermissionMode::Ask);
    }
}

#[test]
fn followup_acp_popup_separates_tool_details() {
    let mut a = scene(3);
    let chat = a.chats.values_mut().find(|c| !c.status.approvals.is_empty()).unwrap();
    chat.meta.provider = ProviderKind::Acp(syntra_core::event::AcpAgent::Qwen);
    let id = chat.meta.id;
    let request = &mut chat.status.approvals[0].request;
    let approval = request.id;
    request.subject = ApprovalSubject::Tool { name: "Delete".into(), input: "{\"recursive\":true}\na.txt\nb.txt\nRemove files".into() };
    a.show(Panel::Approval(id, approval), Rect::default());
    frame(&mut a, 850.);
    let entries = &a.popup.as_ref().unwrap().entries;
    for (i, s) in ["Delete", "{\"recursive\":true}", "a.txt", "b.txt", "Remove files"].into_iter().enumerate() {
        assert_eq!(entries[i].name, s);
        assert!(matches!(entries[i].action, Action::Reveal(..) | Action::Disabled));
    }
    let subject = &mut a.chats.get_mut(&id).unwrap().status.approvals[0].request.subject;
    *subject = ApprovalSubject::Tool { name: "Delete".into(), input: (0..40).map(|i| format!("f{i}.txt")).collect::<Vec<_>>().join("\n") };
    a.show(Panel::Approval(id, approval), Rect::default());
    frame(&mut a, 850.);
    let entries = &a.popup.as_ref().unwrap().entries;
    assert!(entries.iter().any(|entry| entry.name == if a.lang().0 { "Открыть запрос полностью" } else { "Open the full request" } && matches!(entry.action, Action::Reveal(..))));
    assert!(!entries.iter().any(|entry| matches!(entry.action, Action::Answer(..))));
}

#[test]
fn review_acp_popup_separates_command_details() {
    let mut a = scene(3);
    let chat = a.chats.values_mut().find(|c| !c.status.approvals.is_empty()).unwrap();
    chat.meta.provider = ProviderKind::Acp(syntra_core::event::AcpAgent::Qwen);
    let id = chat.meta.id;
    let request = &mut chat.status.approvals[0].request;
    let approval = request.id;
    request.subject = ApprovalSubject::Command { command: "make clean".into(), cwd: Some("/srv/other".into()), kind: CommandRequest::Run, extra: vec!["is_background: true".into(), "args: [\"clean\"]".into()] };
    a.show(Panel::Approval(id, approval), Rect::default());
    frame(&mut a, 850.);
    let entries = &a.popup.as_ref().unwrap().entries;
    for (i, s) in ["make clean", "/srv/other", "is_background: true", "args: [\"clean\"]"].into_iter().enumerate() {
        assert_eq!(entries[i].name, s);
        assert!(matches!(entries[i].action, Action::Reveal(..) | Action::Disabled));
    }
}

#[test]
fn acp_permissions_explain_cli_policy_before_and_during_turns() {
    let agent = syntra_core::event::AcpAgent::Qwen;
    for (language, label, warning) in [(Language::Russian, "По правилам CLI", "CLI может действовать без запроса"), (Language::English, "CLI policy", "The CLI may act without asking")] {
        for provider in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::ZCode, ProviderKind::Acp(agent)] {
            for (scene_id, width) in [(0, 360.), (1, 960.)] {
                let mut a = scene(scene_id);
                a.settings.zcode = provider == ProviderKind::ZCode;
                a.settings.language = language;
                a.settings.sidebar_open = false;
                a.settings.acp.insert(agent);
                let id = a.current().unwrap();
                let chat = a.chats.get_mut(&id).unwrap();
                chat.meta.provider = provider;
                chat.status.acp_mode = provider.is_acp().then(|| "build".to_owned());
                frame(&mut a, width);
                let panel = Panel::Select(id, Selector::Permission);
                let anchor = button(&a, &Action::Open(panel.clone()));
                a.show(panel, anchor);
                frame(&mut a, width);
                let entries = &a.popup.as_ref().unwrap().entries;
                let expected = if provider.is_acp() { label } else { a.lang().permission(PermissionMode::Ask) };
                assert!(entries.iter().any(|e| e.name == expected && e.checked == Some(true)));
                assert_eq!(entries.iter().any(|e| e.name == warning), provider.is_acp());
                assert_eq!(entries.iter().any(|e| e.name.contains("build")), provider.is_acp());
                if provider.is_acp() {
                    assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains(warning)));
                }
            }
        }
    }
}

#[test]
fn antigravity_permissions_use_one_name_for_the_cli_policy() {
    use syntra_core::event::AcpAgent;
    for (language, label, other) in [(Language::Russian, "По правилам CLI", "По умолчанию"), (Language::English, "CLI policy", "Default")] {
        for mode in ["default", "plan"] {
            let mut a = scene(0);
            a.settings.language = language;
            a.settings.acp.insert(AcpAgent::Antigravity);
            let id = a.current().unwrap();
            let chat = a.chats.get_mut(&id).unwrap();
            chat.meta.provider = ProviderKind::ANTIGRAVITY;
            chat.status.acp_mode = Some(mode.into());
            chat.status.acp_modes = vec![PermissionMode::Ask, PermissionMode::Plan];
            a.show(Panel::Select(id, Selector::Permission), Rect::default());
            frame(&mut a, 960.);
            let entries = &a.popup.as_ref().unwrap().entries;
            assert!(entries.iter().any(|e| e.name == label && e.checked.is_some()));
            assert!(!entries.iter().any(|e| e.name == other || e.name.ends_with("· default")));
            assert_eq!(entries.iter().any(|e| e.name.ends_with("· plan")), mode == "plan");
        }
    }
}

#[test]
fn disabling_acp_releases_pending_check_and_rebinds_blank_chat() {
    let mut a = scene(0);
    let p = ProviderKind::Acp(syntra_core::event::AcpAgent::Qwen);
    a.settings.codex = false;
    a.settings.claude = false;
    a.setting(Setting::Provider(p));
    assert!(a.settings.enabled(p));
    a.setup.insert((p, Target::Local, None), ProviderSetup::Checking);
    a.setting(Setting::Provider(p));
    a.setting(Setting::Provider(p));
    assert!(!a.setup.contains_key(&(p, Target::Local, None)));
}

#[test]
fn fresh_install_is_bound_to_the_selected_target_and_requires_confirmation() {
    use crate::effect::MaintenanceFailure;
    use syntra_core::maintenance::{Installer, Operation};
    let mut a = scene(0);
    let provider = ProviderKind::Claude;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setup.insert((provider, target.clone(), None), ProviderSetup::Foreign { found: "Windows".into(), tools: None });
    a.setting(Setting::InspectHost(provider, 1));
    let jobs = a.take_effects();
    let request = jobs.iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Inspect), .. } = e { Some(*request) } else { None }).unwrap();
    let inventory = syntra_core::maintenance::Inventory { commands: vec![(Installer::Official, "curl https://claude.ai/install.sh".into()), (Installer::Npm, "npm".into())], ..Default::default() };
    a.update(Update::Inventory { request, inventory });
    a.drain();
    a.setting(Setting::ExpandInstall);
    frame(&mut a, 1280.);
    let p = a.popup.as_ref().unwrap();
    assert!(p.entries.iter().any(|i| i.name.contains("Ubuntu")));
    assert!(p.entries.iter().any(|i| i.detail.contains("claude.ai/install.sh")));
    assert!(a.take_effects().iter().all(|e| !matches!(e, Effect::Maintain { .. })));
    a.targets.retain(Target::is_local);
    a.setting(Setting::ConfirmInstall);
    assert!(!a.maintenance.installing());
    a.targets.push(target.clone());
    a.setting(Setting::ConfirmInstall);
    a.setting(Setting::ConfirmInstall);
    let effects = a.take_effects();
    let [Effect::Maintain { request, target: actual, install: Some(Operation::Install(Installer::Official, _)), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(*actual, target);
    assert!(a.maintenance.installing());
    a.setting(Setting::CancelInstall(provider, request + 1));
    assert!(a.take_effects().is_empty());
    a.setting(Setting::CancelInstall(provider, *request));
    a.setting(Setting::CancelInstall(provider, *request));
    assert!(matches!(a.take_effects().as_slice(), [Effect::Maintain { request: r, install: Some(Operation::Cancel), .. }] if r == request));
    a.update(Update::Maintenance { request: *request, result: Err(MaintenanceFailure::Cancelled) });
    a.drain();
    frame(&mut a, 410.);
    assert!(!a.maintenance.installing());
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::ConfirmInstall)));
}

#[test]
fn installer_does_not_invent_steps_before_launch_or_after_failure() {
    use crate::effect::MaintenanceFailure;
    use syntra_core::maintenance::{InstallError, InstallProgress, Installer, Inventory, Operation};
    let mut a = scene(0);
    let provider = ProviderKind::Claude;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setup.insert((provider, target.clone(), None), ProviderSetup::Missing { searched: "CLI".into(), tools: None });
    a.setting(Setting::InspectHost(provider, 1));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Inspect), .. } = e { Some(request) } else { None }).unwrap();
    a.update(Update::Inventory { request, inventory: Inventory { commands: vec![(Installer::Official, "install".into())], ..Default::default() } });
    a.drain();
    a.setting(Setting::ExpandInstall);
    a.setting(Setting::InstallLog);
    for failure in [MaintenanceFailure::InUse, MaintenanceFailure::Busy, MaintenanceFailure::Install(InstallError::Changed), MaintenanceFailure::Install(InstallError::Launch(Some(5)))] {
        a.setting(Setting::ConfirmInstall);
        let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Install(..)), .. } = e { Some(request) } else { None }).unwrap();
        a.update(Update::Installing { request: request + 1, event: InstallProgress::Started });
        a.drain();
        frame(&mut a, 1100.);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|e| e.name.starts_with("Preparing…")));
        a.update(Update::Maintenance { request, result: Err(failure) });
        a.update(Update::Installing { request, event: InstallProgress::Started });
        a.drain();
        frame(&mut a, 1100.);
        let log = &a.popup.as_ref().unwrap().entries.iter().find(|e| e.detail.starts_with("Preparing\n")).unwrap().detail;
        assert!(!log.contains("Installer started") && !log.contains("Verifying") && !log.contains("Exit code"));
        assert_eq!(log.contains("Launch error 5"), matches!(failure, MaintenanceFailure::Install(InstallError::Launch(_))));
    }
}

#[test]
fn installer_waits_for_same_environment_protocol_and_authentication() {
    use syntra_core::maintenance::{Installer, Inventory, Method, Operation, Report};
    let provider = ProviderKind::Claude;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    for (signed_out, quit) in [(false, false), (true, false), (false, true)] {
        let mut a = scene(0);
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Providers);
        a.setup.insert((provider, target.clone(), None), ProviderSetup::Missing { searched: "CLI".into(), tools: None });
        a.setting(Setting::InspectHost(provider, 1));
        let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Inspect), .. } = e { Some(request) } else { None }).unwrap();
        a.update(Update::Inventory { request, inventory: Inventory { commands: vec![(Installer::Official, "install".into())], ..Default::default() } });
        a.drain();
        a.setting(Setting::ExpandInstall);
        a.setting(Setting::ConfirmInstall);
        let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: Some(Operation::Install(..)), .. } = e { Some(request) } else { None }).unwrap();
        if quit {
            let mut cx = Window::default();
            a.event(Event::CloseRequested, &mut cx);
            assert!(!a.closing);
            a.show(Panel::QuitAll, Rect::default());
            frame(&mut a, 1100.);
            assert!(a.popup.as_ref().unwrap().entries.iter().any(|e| e.name.contains("external installer")));
            a.run(Action::QuitAll, Rect::default(), &mut cx);
            assert!(a.closing);
            assert!(a.take_effects().iter().any(|e| matches!(e, Effect::Shutdown)));
            continue;
        }
        let report = Report { executable: "/usr/bin/claude".into(), installed: Some("2.0.0".into()), latest: None, method: Method::Other, channel: None, ticket: None, issue: None };
        a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup: discovery(provider) });
        a.drain();
        assert!(a.maintenance.installing() && a.update_busy());
        assert!(a.maintenance.installing_at(provider, target.clone()));
        assert!(!a.maintenance.installing_at(ProviderKind::Codex, target.clone()));
        assert!(!a.maintenance.installing_at(provider, Target::Local));
        if signed_out {
            a.maintenance.verification_timeout(Instant::now() + Duration::from_secs(46));
            a.update(Update::Setup { login: None, provider, target: target.clone(), setup: ProviderSetup::SignedOut { version: None, executable: "/usr/bin/claude".into(), command: "claude auth login".into() } });
            a.drain();
            frame(&mut a, 1100.);
            let p = a.popup.as_ref().unwrap();
            assert!(p.entries.iter().any(|e| e.detail.contains("2.0.0 CLI installed. Sign in")));
            assert!(!p.entries.iter().any(|e| e.action == Action::Setting(Setting::ConfirmInstall)));
        } else {
            a.maintenance.verification_timeout(Instant::now() + Duration::from_secs(46));
        }
        assert!(!a.maintenance.installing());
        a.update(Update::Setup { login: None, provider, target: target.clone(), setup: discovery(provider) });
        a.drain();
        frame(&mut a, 1100.);
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|e| e.detail.contains("Installed and verified")));
    }
}

#[test]
fn ready_shortcut_opens_settings_for_the_chat_environment() {
    let mut a = scene(2);
    let id = a.chats.iter().find(|(_, chat)| !chat.meta.root.target.is_local()).map(|(id, _)| *id).unwrap();
    let provider = a.chats[&id].meta.provider;
    a.show(Panel::Setup(id), Rect::default());
    a.setting(Setting::Inspect(provider));
    frame(&mut a, 1280.);
    let p = a.popup.unwrap();
    assert_eq!(p.kind, Panel::Settings);
    assert!(p.entries.iter().any(|i| i.action == Action::Setting(Setting::Provider(provider)) && i.detail.contains("Ubuntu")));
}

#[test]
fn the_official_site_opens_in_the_background_and_a_return_checks_the_cli() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let provider = ProviderKind::Claude;
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setup.insert((provider, Target::Local, None), ProviderSetup::Missing { searched: "CLI".into(), tools: None });
    a.setting(Setting::InspectHost(provider, 0));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, .. } = e { Some(request) } else { None }).unwrap();
    a.update(Update::Inventory { request, inventory: Default::default() });
    a.drain();
    a.setting(Setting::ExpandInstall);
    a.setting(Setting::SelectInstaller(None));
    a.take_effects();
    let mut visit = |a: &mut App| {
        a.run(Action::ConfigureProvider(provider, true), Rect::default(), &mut cx);
        a.take_effects().into_iter().filter(|e| matches!(e, Effect::OpenUrl { url } if url == "https://claude.com/download")).count()
    };
    assert_eq!([visit(&mut a), visit(&mut a)], [1, 0]);
    a.update(Update::Failure { session: None, message: "The browser did not open.".into() });
    a.drain();
    assert_eq!([visit(&mut a), visit(&mut a)], [1, 0]);
    a.event(Event::Focus(false), &mut Window::default());
    a.event(Event::Focus(true), &mut Window::default());
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::RecheckProvider { target: Target::Local, provider: ProviderKind::Claude })).count(), 1);
}

#[test]
fn antigravity_keeps_plan_and_offers_a_way_back_before_it_connects() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.settings.default_access = DefaultAccess::Plan;
    a.settings.toggle_provider(ProviderKind::ANTIGRAVITY);
    let id = new_chat(&mut a, &mut cx, ProviderKind::Claude);
    a.choose(id, Choice::Model(ProviderKind::ANTIGRAVITY, None));
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Plan);
    a.show(Panel::Select(id, Selector::Permission), Rect::default());
    frame(&mut a, 1280.);
    let offered = |a: &App| a.popup.as_ref().unwrap().entries.iter().filter_map(|i| if let Action::Pick(_, Choice::Permission(mode)) = i.action { Some((mode, i.checked)) } else { None }).collect::<Vec<_>>();
    assert_eq!(offered(&a), [(PermissionMode::Ask, Some(false)), (PermissionMode::Plan, Some(true))]);
    a.choose(id, Choice::Permission(PermissionMode::Ask));
    assert_eq!(a.chats[&id].meta.settings.permissions, PermissionMode::Ask);
}

#[test]
fn enabling_a_provider_inspects_its_installers_and_reads_checking_until_they_answer() {
    use syntra_core::maintenance::{Installer, Inventory, Operation};
    for (language, checking, unavailable) in [(Language::Russian, "Проверка…", "Недоступно"), (Language::English, "Checking…", "Unavailable")] {
        let mut a = scene(0);
        a.settings.language = language;
        let provider = ProviderKind::ANTIGRAVITY;
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Providers);
        a.setting(Setting::Inspect(provider));
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Maintain { .. })));
        a.setting(Setting::Provider(provider));
        let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, provider: ProviderKind::ANTIGRAVITY, install: Some(Operation::Inspect), .. } = e { Some(request) } else { None }).unwrap();
        a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Missing { searched: "PATH".into(), tools: None } });
        a.setting(Setting::ExpandInstall);
        frame(&mut a, 1120.);
        let detail = |a: &App| a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.decor, Decor::InstallRadio)).unwrap().detail.clone();
        assert!(detail(&a).starts_with(checking) && !detail(&a).contains(unavailable));
        a.update(Update::Inventory { request, inventory: Inventory { commands: vec![(Installer::Npm, "npm".into())], ..Default::default() } });
        frame(&mut a, 1120.);
        assert!(detail(&a).starts_with(unavailable));
    }
}

#[test]
fn an_old_antigravity_page_offers_a_version_check_and_an_update() {
    use syntra_core::maintenance::{Method, Report, Ticket};
    let mut a = scene(0);
    a.settings.language = Language::English;
    let provider = ProviderKind::ANTIGRAVITY;
    a.settings.acp.insert(AcpAgent::Antigravity);
    a.update(Update::Setup { login: None, provider, target: Target::Local, setup: ProviderSetup::Incompatible { reason: "Antigravity CLI 1.0.3 has no ACP mode".into() } });
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::Inspect(provider));
    let inspect = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, .. } = e { Some(request) } else { None }).unwrap();
    a.update(Update::Inventory { request: inspect, inventory: Default::default() });
    frame(&mut a, 1120.);
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(rows.iter().any(|r| r.detail.contains("1.0.3 has no ACP mode")));
    let check = Action::Setting(Setting::CheckVersion(provider));
    assert!(rows.iter().any(|r| r.action == check));
    a.setting(Setting::CheckVersion(provider));
    let request = a.take_effects().into_iter().find_map(|e| if let Effect::Maintain { request, install: None, .. } = e { Some(request) } else { None }).unwrap();
    let ticket = Ticket { executable: "agy".into(), provider, method: Method::Native, installed: "1.0.3".into(), latest: "1.6.7".into(), channel: "latest".into() };
    let report = Report { executable: "agy".into(), installed: Some("1.0.3".into()), latest: Some("1.6.7".into()), method: Method::Native, channel: Some("latest".into()), ticket: Some(ticket), issue: None };
    a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
    frame(&mut a, 1120.);
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(rows.iter().any(|r| r.detail.contains("1.0.3") && r.value.as_deref().is_some_and(|v| v.starts_with("Update"))), "{:?}", rows.iter().map(|r| (&r.name, &r.detail, &r.value)).collect::<Vec<_>>());
}

#[test]
fn a_reopened_antigravity_chat_shows_its_last_known_model_and_context() {
    use syntra_core::event::ContextUsage;
    use syntra_core::records::SavedContext;
    for (provider, shown) in [(ProviderKind::ANTIGRAVITY, true), (ProviderKind::Claude, false)] {
        for (language, mark) in [(Language::Russian, "последняя"), (Language::English, "last known")] {
            let mut a = scene(0);
            a.settings.language = language;
            let mut meta = a.chats[&a.current().unwrap()].meta.clone();
            let external = NativeId::unique();
            let usage = ContextUsage { used_tokens: 9000, window_tokens: Some(10_000) };
            meta.provider = provider;
            meta.settings = ProviderSettings::default();
            meta.external_id = Some(external.clone());
            Arc::make_mut(&mut meta.history).context = Some(SavedContext { external, model: Some("gemini-3-flash".into()), effective_model: None, usage });
            let chat = Chat::stored(StoredSession { meta, revision: 1, blocks: 2, workers: Default::default(), draft: Default::default(), view: Default::default() });
            assert_eq!(chat.context_usage(&[]), shown.then_some(usage));
            assert_eq!(a.model_names(&chat).0 == format!("gemini-3-flash · {mark}"), shown);
            let listed = [ModelInfo { id: "gemini-3-flash".into(), label: "Gemini 3 Flash".into(), description: String::new(), aliases: Vec::new(), unavailable: false, efforts: Vec::new(), default_effort: None, supports_fast: false, is_default: false }];
            assert_eq!(chat.context_usage(&listed), shown.then_some(usage));
            assert_eq!(a.model_names_for(&chat, &listed, &chat.next_settings(&listed)).0 == format!("Gemini 3 Flash · {mark}"), shown);
            assert_eq!(chat.meta.settings.model, None);
        }
    }
}
