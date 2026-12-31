use super::*;
use super::super::statistics::{Menu, Op};
use preferences::{Page, Select};
use syntra_core::statistics::{Dimension, Report, Totals};
use syntra_core::session::Turn;
use syntra_gfx::a11y::Mark;

fn named(a: &App, role: Role, name: &str) -> Node {
    let nodes = &a.surface.tree.nodes;
    nodes.iter().find(|n| n.role == role && n.name.contains(name)).unwrap_or_else(|| panic!("no {role:?} {name:?}")).clone()
}

fn type_key(a: &mut App, cx: &mut Window, code: Key, text: &str) {
    key(a, cx, code, Mods::NONE);
    a.event(Event::Text(text.into()), cx);
}

fn dashboard(a: &mut App, menu: Option<Menu>) {
    a.settings.language = Language::Russian;
    frame(a, 1280.);
    a.stats_action(Op::Toggle, Rect::default(), &mut Window::default());
    let request = a
        .take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Statistics { request, .. } => Some(request),
            _ => None,
        })
        .unwrap();
    let day = Totals { turns: 2, tokens: Some(12_345), ..Default::default() };
    let report = Report {
        from: "2026-01-05".into(),
        to: "2026-01-06".into(),
        first: "2026-01-05".into(),
        today: "2026-01-06".into(),
        total: day.clone(),
        days: [("2026-01-05".to_owned(), day), ("2026-01-06".to_owned(), Totals::default())].into(),
        choices: [(Dimension::Model, ["Opus 5", "Sonnet 5", "Haiku"].map(String::from).into())].into(),
        ..Default::default()
    };
    a.update(Update::Statistics { request, report: Some(Arc::new(report)) });
    if let Some(menu) = menu {
        a.stats_action(Op::Menu(menu), Rect::new(300., 100., 90., 28.), &mut Window::default());
    }
    frame(a, 1280.);
}

#[test]
fn settings_switches_and_lists_expose_their_state_apart_from_the_cursor() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Appearance);
    frame(&mut a, 1280.);
    let index = a.popup.as_ref().unwrap().entries.iter().position(|row| row.checked.is_some()).unwrap();
    let name = a.popup.as_ref().unwrap().entries[index].name.clone();
    a.popup.as_mut().unwrap().selected = index;
    a.popup.as_mut().unwrap().reveal = true;
    frame(&mut a, 1280.);
    let before = named(&a, Role::MenuItem, &name);
    assert_eq!(before.selected, Some(true));
    let Some(Mark::Toggle(on)) = before.mark else { panic!("{before:?}") };
    a.event(Event::A11yInvoke(before.id), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(named(&a, Role::MenuItem, &name).mark, Some(Mark::Toggle(!on)));
    a.setting(Setting::Menu(Select::Theme));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    frame(&mut a, 1280.);
    let options: Vec<_> = a.surface.tree.nodes.iter().filter_map(|n| if let Some(Mark::Choice(on)) = n.mark { Some((on, n.selected)) } else { None }).collect();
    assert_eq!(options.len(), 3);
    assert_eq!(options.iter().filter(|(on, _)| *on).count(), 1);
    assert_eq!(options.iter().filter(|(_, cursor)| *cursor == Some(true)).count(), 1);
    assert!(options.iter().any(|(on, cursor)| *on && *cursor == Some(false)));
}

fn contrast(a: Color, b: Color) -> f32 {
    let light = |color: Color| {
        let channel = |shift: u32| {
            let v = (color.0 >> shift & 255) as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let [first, second, third] = [0, 8, 16].map(channel);
        0.2126 * first + 0.7152 * second + 0.0722 * third
    };
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    a.max(b) / a.min(b)
}

#[test]
fn keyboard_selection_of_a_settings_card_has_a_visible_focus_ring() {
    for (theme, p) in [(ThemeChoice::Dark, DARK), (ThemeChoice::Light, LIGHT)] {
        let mut a = scene(1);
        let mut cx = Window::default();
        a.settings.theme = theme;
        a.settings.reduce_motion = true;
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Appearance);
        frame(&mut a, 1280.);
        key(&mut a, &mut cx, Key::Down, Mods::NONE);
        let g = frame(&mut a, 1280.);
        let pop = a.popup.as_ref().unwrap();
        let bounds = named(&a, Role::MenuItem, &pop.entries[pop.selected].name).bounds.snap();
        let ring = |g: &Gfx<TestText>, color: Color, bounds: Rect| g.dl.instances.iter().any(|i| i.color == color.0 && i.border > 0. && (i.rect[1] - bounds.y).abs() < 1. && (i.rect[2] - bounds.w).abs() < 1.);
        assert!(ring(&g, p.focus, bounds));
        for surface in [p.input, p.window, p.sidebar] {
            assert!(contrast(p.focus, surface) >= 3., "{theme:?}");
        }
        let (x, y, other) = {
            let next = a.popup.as_ref().unwrap().selected + 1;
            let bounds = named(&a, Role::MenuItem, &a.popup.as_ref().unwrap().entries[next].name).bounds;
            (bounds.x + 20., bounds.y + bounds.h / 2., bounds.snap())
        };
        a.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut cx);
        let g = frame(&mut a, 1280.);
        assert!(!ring(&g, p.focus, other) && !ring(&g, p.focus, bounds));
    }
}

#[test]
fn a_long_draft_is_readable_in_full_and_never_replaced_from_a_truncated_copy() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let text = "я".repeat(2500);
    a.insert(Field::Composer(id), &text, false);
    frame(&mut a, 1280.);
    let field = |a: &App| a.surface.tree.nodes.iter().find(|n| n.role == Role::Edit).unwrap().clone();
    let node = field(&a);
    assert_eq!(node.value.as_deref(), Some(text.as_str()));
    assert_eq!(node.text_selection.unwrap().caret_byte, text.len());
    a.event(Event::A11ySetValue { id: node.id, value: format!("{text}!") }, &mut cx);
    assert_eq!(a.chats[&id].editor.draft.text, format!("{text}!"));
    let huge = "z".repeat(composer::EXPOSED_DRAFT + 1);
    a.chats.get_mut(&id).unwrap().editor.select_all();
    a.insert(Field::Composer(id), &huge, false);
    frame(&mut a, 1280.);
    let node = field(&a);
    assert_eq!(node.value.as_ref().map(String::len), Some(composer::EXPOSED_DRAFT));
    assert!(node.help.unwrap().contains(a.lang().t(L::DraftTooLong)));
    a.event(Event::A11ySetValue { id: node.id, value: node.value.unwrap() }, &mut cx);
    assert_eq!(a.chats[&id].editor.draft.text.len(), huge.len());
}

#[test]
fn an_unrelated_control_does_not_rename_the_focused_menu_item() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.show(Panel::Chat(id), Rect::new(400., 100., 20., 20.));
    frame(&mut a, 1280.);
    let focus = a.surface.tree.focus.unwrap();
    let before = a.surface.actions.len();
    let menu = |a: &App| a.surface.actions.iter().filter(|(_, _, region)| *region == Region::Menu).map(|(id, ..)| *id).collect::<Vec<_>>();
    let items = menu(&a);
    let mut state = SessionState::new(id, Resume { through: a.chats[&id].revision, next_block: a.chats[&id].blocks, ..Default::default() });
    let connection = ConnectionId::fresh();
    state.connecting(connection);
    state.apply(SessionEvent { session: id, connection, at_ms: 2000, scope: Scope::Foreground, event: AgentEvent::TextFinished { key: "link".into(), text: "[Документация](https://example.com/docs)".into() } });
    a.update(Update::Session(state.take_batch().unwrap()));
    frame(&mut a, 1280.);
    frame(&mut a, 1280.);
    assert!(a.surface.actions.len() > before);
    assert_eq!(a.surface.tree.focus, Some(focus));
    assert_eq!(menu(&a), items);
    let ids: HashSet<_> = a.surface.tree.nodes.iter().map(|n| n.id).collect();
    assert_eq!(ids.len(), a.surface.tree.nodes.len());
}

#[test]
fn statistics_period_is_an_editable_field_and_calendar_days_name_their_value() {
    let mut a = scene(1);
    let mut cx = Window::default();
    dashboard(&mut a, None);
    for _ in 0..60 {
        if a.surface.tree.nodes.iter().any(|n| n.name.contains("05.01.2026")) {
            break;
        }
        a.event(Event::Wheel { x: 800., y: 500., dx: 0., dy: -1., precise: false, mods: Mods::NONE }, &mut cx);
        frame(&mut a, 1280.);
    }
    assert!(named(&a, Role::Button, "05.01.2026").name.contains("Токены   12 345"));
    a.stats_action(Op::Menu(Menu::Custom), Rect::new(300., 100., 90., 28.), &mut cx);
    frame(&mut a, 1280.);
    named(&a, Role::Menu, "Период");
    a.event(Event::Text("2026-01-01 2026-01-31".into()), &mut cx);
    frame(&mut a, 1280.);
    let field = named(&a, Role::Edit, "Период");
    assert!(field.enabled && field.focusable);
    assert_eq!(field.value.as_deref(), Some("2026-01-01 2026-01-31"));
    assert_eq!(a.surface.tree.focus, Some(field.id));
    a.event(Event::A11yFocus(field.id), &mut cx);
    a.event(Event::A11ySetValue { id: field.id, value: "2026-02-01 2026-02-28".into() }, &mut cx);
    frame(&mut a, 1280.);
    let field = named(&a, Role::Edit, "Период");
    assert_eq!(field.value.as_deref(), Some("2026-02-01 2026-02-28"));
    a.event(Event::A11yInvoke(field.id), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(named(&a, Role::Edit, "Период").value, field.value);
    a.event(Event::A11ySetValue { id: field.id, value: "9".repeat(300) }, &mut cx);
    frame(&mut a, 1280.);
    assert!(a.popup.as_ref().unwrap().entries.iter().all(|row| row.action == Action::Disabled));
    let mut a = scene(1);
    dashboard(&mut a, Some(Menu::Clear));
    assert!(!a.surface.tree.nodes.iter().any(|n| n.role == Role::Edit));
    named(&a, Role::Text, "История чатов сохранится");
}

#[test]
fn space_toggles_a_statistics_filter_without_typing_into_its_search() {
    let mut a = scene(1);
    let mut cx = Window::default();
    dashboard(&mut a, Some(Menu::Values(Dimension::Model)));
    let rows = |a: &App| a.surface.tree.nodes.iter().filter(|n| n.role == Role::MenuItem && n.name.contains(['5', 'H'])).map(|n| (n.name.clone(), n.mark)).collect::<Vec<_>>();
    let query = |a: &App| named(a, Role::Edit, "Модель").value.unwrap();
    assert_eq!(rows(&a).len(), 3);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    frame(&mut a, 1280.);
    type_key(&mut a, &mut cx, Key::Space, " ");
    frame(&mut a, 1280.);
    assert_eq!(rows(&a), [("Haiku".into(), Some(Mark::Toggle(false))), ("Opus 5".into(), Some(Mark::Toggle(true))), ("Sonnet 5".into(), Some(Mark::Toggle(false)))]);
    assert_eq!(query(&a), "");
    for (code, text) in [(Key::Char('s'), "s"), (Key::Space, " "), (Key::Char('5'), "5")] {
        type_key(&mut a, &mut cx, code, text);
        frame(&mut a, 1280.);
    }
    assert_eq!(query(&a), "s 5");
    assert_eq!(rows(&a).len(), 1);
    assert_eq!(a.surface.tree.nodes.iter().filter(|n| n.role == Role::Edit).count(), 1);
}

#[test]
fn space_that_opens_the_statistics_search_keeps_the_previous_query() {
    let mut a = scene(1);
    let mut cx = Window::default();
    dashboard(&mut a, None);
    a.stats_action(Op::Menu(Menu::Search), Rect::default(), &mut cx);
    a.event(Event::Text("atlas".into()), &mut cx);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    frame(&mut a, 1280.);
    a.focused = Some(Action::Stats(Op::Menu(Menu::Search)));
    type_key(&mut a, &mut cx, Key::Space, " ");
    frame(&mut a, 1280.);
    assert_eq!(named(&a, Role::Edit, "Поиск").value.as_deref(), Some("atlas"));
}

fn invoke(a: &mut App, cx: &mut Window, id: u64) -> Vec<Effect> {
    a.take_effects();
    a.event(Event::A11yInvoke(id), cx);
    a.take_effects()
}

fn action_id(a: &App, action: &Action) -> u64 {
    a.surface.actions.iter().find(|(_, shown, _)| shown == action).unwrap_or_else(|| panic!("{action:?} is not shown")).0
}

#[test]
fn a_permission_item_of_an_earlier_turn_never_changes_a_newer_one() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let begin = |a: &mut App, turn: &str| {
        let connection = ConnectionId::fresh();
        let chat = a.chats.get_mut(&id).unwrap();
        chat.meta.provider = ProviderKind::Claude;
        chat.status.connection = Some(connection);
        chat.status.turn = Some(Turn { id: turn.into(), ..chat.status.turn.clone().unwrap() });
        frame(a, 1280.);
        Action::LiveMode(id, connection, turn.into(), PermissionMode::AcceptEdits)
    };
    a.show(Panel::Select(id, Selector::Permission), Rect::new(400., 400., 20., 20.));
    let first = begin(&mut a, "first");
    let old = action_id(&a, &first);
    let second = begin(&mut a, "second");
    let new = action_id(&a, &second);
    assert_ne!(old, new);
    let changes = |effects: Vec<Effect>| effects.iter().filter(|e| matches!(e, Effect::Agent(CommandEnvelope { command: AgentCommand::ChangePermission { .. }, .. }))).count();
    assert_eq!(changes(invoke(&mut a, &mut cx, old)), 0);
    assert!(a.chats[&id].changing_mode.is_none());
    assert_eq!(changes(invoke(&mut a, &mut cx, new)), 1);
}

#[test]
fn repeating_the_call_that_opened_a_provider_card_does_not_disable_the_provider() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    frame(&mut a, 1280.);
    let card = action_id(&a, &Action::Setting(Setting::Inspect(ProviderKind::Claude)));
    invoke(&mut a, &mut cx, card);
    frame(&mut a, 1280.);
    let switch = action_id(&a, &Action::Setting(Setting::Provider(ProviderKind::Claude)));
    assert_ne!(card, switch);
    invoke(&mut a, &mut cx, card);
    assert!(a.settings.enabled(ProviderKind::Claude));
    invoke(&mut a, &mut cx, switch);
    assert!(!a.settings.enabled(ProviderKind::Claude));
}

#[test]
fn controls_with_one_name_and_different_targets_have_different_ids() {
    let id = SessionId(1);
    let (first, second) = (ConnectionId::fresh(), ConnectionId::fresh());
    let run = |n: u32| WorkerRun { id: "worker".into(), run: n };
    let confirm = |connection| Action::Open(Panel::Confirm(id, connection, WorkerKind::Task, vec![run(1)]));
    let groups: Vec<Vec<Action>> = vec![
        [(first, "a", PermissionMode::Ask), (second, "a", PermissionMode::Ask), (first, "b", PermissionMode::Ask), (first, "a", PermissionMode::Plan)].map(|(c, turn, mode)| Action::LiveMode(id, c, turn.into(), mode)).into(),
        [(first, 1), (second, 1), (first, 2)].map(|(c, n)| Action::StopVisible(id, c, WorkerKind::Task, run(n))).into(),
        [(first, 1), (second, 1), (first, 2)].map(|(c, n)| Action::ReadVisible(id, c, run(n))).into(),
        [(1, Some(first), None), (2, Some(first), None), (1, Some(second), None), (1, Some(first), Some("a"))].map(|(revision, c, turn)| Action::Clear(id, revision, c, turn.map(NativeId::from))).into(),
        [(first, true), (second, true), (first, false)].map(|(c, on)| Action::ApplySandbox(id, c, on)).into(),
        [("a", LimitChoice::Resume), ("b", LimitChoice::Resume), ("a", LimitChoice::Schedule)].map(|(turn, choice)| Action::LimitChoice(id, turn.into(), choice)).into(),
        [first, second].map(confirm).into(),
        [1, 2].map(|request| Action::Side(id, side::Op::Stop(request))).into(),
        [(1, true), (2, true), (1, false)].map(|(generation, save)| Action::QueueFinish(id, generation, save)).into(),
        [1, 2].map(|revision| Action::Side(id, side::Op::Insert(revision))).into(),
        [1, 2].map(|listing| Action::Import(import::Choice::Select(listing, 0))).into(),
        [1, 2].map(Action::RunSlash).into(),
        [SessionId(1), SessionId(2)].map(Action::Delete).into(),
        [Setting::Inspect(ProviderKind::Claude), Setting::Provider(ProviderKind::Claude), Setting::CheckVersion(ProviderKind::Claude)].map(Action::Setting).into(),
    ];
    for group in groups {
        let mut surface = Surface { parent: 7, ..Default::default() };
        let mut only = |action: &Action| {
            surface.actions.clear();
            surface.repeated_names.clear();
            surface.put(Rect::new(0., 0., 10., 10.), action.clone(), Role::MenuItem, "Name").unwrap().id
        };
        let ids: HashSet<_> = group.iter().map(&mut only).collect();
        assert_eq!(ids.len(), group.len(), "{group:?}");
        assert_eq!(only(&group[0]), only(&group[0].clone()));
    }
}

#[test]
fn a_side_question_is_not_stopped_through_the_button_of_an_earlier_one() {
    let mut a = scene(2);
    let id = *a.chats.iter().find(|(_, c)| c.status.connection.is_some()).unwrap().0;
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    assert!(a.open_side(id, "Question"));
    let asked = |a: &mut App| a.take_effects().iter().find_map(|e| if let Effect::SideAsk { request, .. } = e { Some(*request) } else { None }).unwrap();
    let first = asked(&mut a);
    a.side_action(id, side::Op::Stop(first));
    assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::SideCancel { request, .. } if *request == first)).count(), 1);
    a.side_action(id, side::Op::Send);
    let second = asked(&mut a);
    a.side_action(id, side::Op::Stop(first));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SideCancel { .. })));
    a.side_action(id, side::Op::Stop(second));
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SideCancel { .. })));
}

#[test]
fn assistive_focus_on_a_message_button_is_reported_on_that_button() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    frame(&mut a, 1280.);
    let feed = action_id(&a, &Action::Doc(id));
    let copy = named(&a, Role::Button, "Копировать сообщение").id;
    a.event(Event::A11yFocus(copy), &mut cx);
    for _ in 0..2 {
        frame(&mut a, 1280.);
        assert_eq!(a.surface.tree.focus, Some(copy));
    }
    let message = a.surface.tree.nodes.iter().find(|n| n.role == Role::ListItem && n.focusable && a.doc_nodes.contains_key(&n.id)).unwrap().id;
    a.event(Event::A11yFocus(message), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(message));
    a.event(Event::A11yFocus(copy), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(feed));
    a.event(Event::A11yFocus(copy), &mut cx);
    a.focus_field(Field::Composer(id));
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(action_id(&a, &Action::Field(Field::Composer(id)))));
}

#[test]
fn work_filters_expose_checked_state_apart_from_the_cursor() {
    use workers::Op;
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![worker("busy", "build", WorkerKind::Agent, None)]);
    a.show(Panel::Workers(id, None), Rect::default());
    frame(&mut a, 1100.);
    a.run(Action::WorkerControl(Op::Filter), Rect::default(), &mut cx);
    let marks = |a: &mut App| {
        frame(a, 1100.);
        let shown = a.surface.actions.iter().filter(|(_, act, _)| matches!(act, Action::WorkerControl(Op::Type(_) | Op::Status(_) | Op::Reset)));
        shown.map(|(id, act, _)| (act.clone(), a.surface.tree.nodes.iter().find(|n| n.id == *id).map(|n| (n.mark, n.selected)).unwrap())).collect::<Vec<_>>()
    };
    let shown = marks(&mut a);
    type State = (Option<Mark>, Option<bool>);
    let of = |rows: &[(Action, State)], op: Op| rows.iter().find(|(act, _)| *act == Action::WorkerControl(op.clone())).unwrap().1;
    assert_eq!(of(&shown, Op::Type(None)), (Some(Mark::Choice(true)), Some(true)));
    assert_eq!(of(&shown, Op::Type(Some(WorkerKind::Agent))), (Some(Mark::Choice(false)), Some(false)));
    assert_eq!(of(&shown, Op::Status(None)), (Some(Mark::Choice(true)), Some(false)));
    assert_eq!(of(&shown, Op::Reset), (None, Some(false)));
    let Some(Action::WorkerControl(state)) = shown.iter().map(|(act, _)| act.clone()).find(|act| matches!(act, Action::WorkerControl(Op::Status(Some(_))))) else { panic!("{shown:?}") };
    assert_eq!(of(&shown, state.clone()).0, Some(Mark::Toggle(false)));
    a.run(Action::WorkerControl(state.clone()), Rect::default(), &mut cx);
    let shown = marks(&mut a);
    assert_eq!(of(&shown, state).0, Some(Mark::Toggle(true)));
    assert_eq!(of(&shown, Op::Status(None)).0, Some(Mark::Choice(false)));
}

#[test]
fn only_a_draft_that_is_too_long_is_read_only() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    a.insert(Field::Composer(id), "short", false);
    frame(&mut a, 1280.);
    let field = action_id(&a, &Action::Field(Field::Composer(id)));
    let locked = |a: &App| a.surface.tree.nodes.iter().find(|n| n.id == field).unwrap().read_only;
    assert!(!locked(&a));
    a.insert(Field::Composer(id), &"z".repeat(composer::EXPOSED_DRAFT), false);
    frame(&mut a, 1280.);
    assert!(locked(&a));
}

#[test]
fn a_file_preview_is_announced_as_a_document() {
    let mut a = scene(1);
    a.show(Panel::Preview(71, TargetPath { target: Target::Local, path: "D:/Projects/Syntra/readme.md".into() }, None), Rect::default());
    a.popup.as_mut().unwrap().viewer.as_mut().unwrap().loaded(71, FilePreview::Text { text: "# Intro".into(), truncated: false });
    frame(&mut a, 1280.);
    let last = a.surface.tree.nodes.iter().rfind(|n| n.role == Role::ListItem).unwrap();
    assert_eq!(last.name, "Документ");
}

#[test]
fn a_save_button_of_a_finished_queue_edit_does_not_save_the_next_one() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let edit = |a: &mut App, message: &str| {
        let item = syntra_core::records::QueueItem { message: message.into(), draft: Draft { text: message.into(), ..Default::default() }, answers: None };
        a.update(Update::QueueEditStarted { session: id, item: Arc::new(item) });
        frame(a, 1280.);
        a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::QueueFinish(_, _, true))).unwrap().clone()
    };
    let first = edit(&mut a, "first");
    a.update(Update::QueueEditFinished { session: id, message: "first".into(), success: true });
    let second = edit(&mut a, "second");
    let finished = |effects: Vec<Effect>| effects.iter().any(|e| matches!(e, Effect::Queue { action: QueueAction::Finish(_), .. }));
    assert_ne!(first.0, second.0);
    assert!(!finished(invoke(&mut a, &mut cx, first.0)));
    a.take_effects();
    a.run(first.1, Rect::default(), &mut cx);
    assert!(!finished(a.take_effects()));
    assert!(finished(invoke(&mut a, &mut cx, second.0)));
}

#[test]
fn an_insert_button_from_before_a_clear_does_not_insert_the_next_answer() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let id = *a.chats.iter().find(|(_, c)| c.status.connection.is_some()).unwrap().0;
    a.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
    let answered = |a: &mut App, answer: &str| {
        a.take_effects();
        assert!(a.open_side(id, "Question"));
        let request = a.take_effects().iter().find_map(|e| if let Effect::SideAsk { request, .. } = e { Some(*request) } else { None }).unwrap();
        a.side_reply(id, request, answer.into(), true, false);
        frame(a, 1280.);
        a.surface.actions.iter().find(|(_, act, _)| matches!(act, Action::Side(_, side::Op::Insert(_)))).unwrap().clone()
    };
    let old = answered(&mut a, "first answer");
    a.side_action(id, side::Op::Clear);
    let new = answered(&mut a, "second answer");
    assert_ne!(old.0, new.0);
    invoke(&mut a, &mut cx, old.0);
    a.run(old.1, Rect::default(), &mut cx);
    assert_eq!(a.chats[&id].editor.draft.text, "");
    invoke(&mut a, &mut cx, new.0);
    assert_eq!(a.chats[&id].editor.draft.text, "second answer");
}

fn with_prompts(a: &mut App) -> SessionId {
    let id = a.current().unwrap();
    let blocks: Vec<_> = (0..4)
        .map(|i| {
            let body = if i % 2 == 0 {
                Body::User { key: format!("q{i}").as_str().into(), text: "Question".into(), attachments: vec![], steering: false, delivery: Delivery::Accepted, answers: None }
            } else {
                Body::Assistant { key: format!("a{i}").as_str().into(), text: "Answer".into(), complete: true, summary: None, duration_ms: None }
            };
            Arc::new(syntra_core::transcript::Block { id: BlockId(i), at_ms: 0, revision: 1, body })
        })
        .collect();
    let stream = a.chats.get_mut(&id).unwrap().current_mut().unwrap();
    stream.document = Document::new(blocks.iter().map(|b| syntra_core::document::BlockMeta::of(b)).collect());
    stream.document.supply(blocks);
    a.refresh_docs = true;
    frame(a, 1280.);
    id
}

#[test]
fn focus_on_the_feed_itself_leaves_the_message_button() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = with_prompts(&mut a);
    let feed = action_id(&a, &Action::Doc(id));
    let copy = named(&a, Role::Button, "Копировать сообщение").id;
    let up = Mods { alt: true, ..Mods::NONE };
    for inner in [Some(copy), None] {
        match inner {
            Some(copy) => a.event(Event::A11yFocus(copy), &mut cx),
            None => key(&mut a, &mut cx, Key::Up, up),
        }
        frame(&mut a, 1280.);
        assert_ne!(a.surface.tree.focus, Some(feed));
        a.event(Event::A11yFocus(feed), &mut cx);
        for _ in 0..2 {
            frame(&mut a, 1280.);
            assert_eq!(a.surface.tree.focus, Some(feed));
        }
    }
    key(&mut a, &mut cx, Key::Up, up);
    let composer = action_id(&a, &Action::Field(Field::Composer(id)));
    a.event(Event::A11yFocus(composer), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(composer));
}

#[test]
fn focus_on_the_feed_of_another_pane_is_reported_there() {
    let mut a = scene(2);
    let mut cx = Window::default();
    let id = with_prompts(&mut a);
    let copy = named(&a, Role::Button, "Копировать сообщение").id;
    a.event(Event::A11yFocus(copy), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(copy));
    let (feed, other) = a.surface.actions.iter().find_map(|(node, act, _)| if let Action::Doc(s) = act { (*s != id).then_some((*node, *s)) } else { None }).unwrap();
    a.event(Event::A11yFocus(feed), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(feed));
    assert_eq!(a.current(), Some(other));
}

#[test]
fn focus_on_a_message_button_leaves_the_prompt_navigator() {
    let mut a = scene(1);
    let mut cx = Window::default();
    let id = with_prompts(&mut a);
    let feed = action_id(&a, &Action::Doc(id));
    let copy = named(&a, Role::Button, "Копировать сообщение").id;
    let up = Mods { alt: true, ..Mods::NONE };
    key(&mut a, &mut cx, Key::Up, up);
    frame(&mut a, 1280.);
    let prompt = a.surface.tree.focus.unwrap();
    assert!(![feed, copy].contains(&prompt));
    a.event(Event::A11yReveal(copy), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(prompt));
    a.event(Event::A11yFocus(copy), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(copy));
    a.event(Event::A11yFocus(prompt), &mut cx);
    frame(&mut a, 1280.);
    assert_eq!(a.surface.tree.focus, Some(prompt));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    frame(&mut a, 1280.);
    assert_ne!(a.surface.tree.focus, Some(copy));
}
