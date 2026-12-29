use super::*;
use super::super::statistics::{Menu, Op};
use preferences::{Page, Select};
use syntra_core::statistics::{Dimension, Report, Totals};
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
    for _ in 0..12 {
        a.event(Event::Wheel { x: 800., y: 500., dx: 0., dy: -10., precise: false, mods: Mods::NONE }, &mut cx);
        frame(&mut a, 1280.);
    }
    assert!(named(&a, Role::Button, "2026-01-05").name.ends_with("Токены 12 345"));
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
    assert_eq!(named(&a, Role::Edit, "Период").value, field.value);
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
    let rows = |a: &App| a.surface.tree.nodes.iter().filter(|n| n.role == Role::ToggleButton && n.name.contains(['5', 'H'])).map(|n| (n.name.clone(), n.selected)).collect::<Vec<_>>();
    let query = |a: &App| named(a, Role::Edit, "Модель").value.unwrap();
    assert_eq!(rows(&a).len(), 3);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    frame(&mut a, 1280.);
    type_key(&mut a, &mut cx, Key::Space, " ");
    frame(&mut a, 1280.);
    assert_eq!(rows(&a), [("Haiku".into(), Some(true)), ("Opus 5".into(), Some(false)), ("Sonnet 5".into(), Some(false))]);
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
