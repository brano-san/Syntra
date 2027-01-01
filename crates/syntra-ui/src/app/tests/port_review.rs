use super::history::{browse_import, import_listing_rows};
use super::input_audit::{answer_fields, ask_with, button, compose, middle, press, release, sent, text, write};
use super::usage::interruption;
use super::*;
use super::super::import::{self, Choice as Pick, Destination as Folder};
use super::super::statistics::{Menu, Op};
use crate::app::notifications::Destination;

fn tab_to_answer(a: &mut App, cx: &mut Window, id: SessionId) {
    for _ in 0..200 {
        key(a, cx, Key::Tab, Mods::NONE);
        frame(a, 1280.);
        if a.chats[&id].current().unwrap().view.answering().is_some() {
            return;
        }
    }
    panic!("Tab never reached the answer");
}

#[test]
fn a_secret_answer_reached_by_tab_is_never_copied_or_exposed() {
    for secret in [true, false] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        ask_with(&mut a, id, &["Token?"], secret);
        tab_to_answer(&mut a, &mut cx, id);
        write(&mut a, &mut cx, "hunter2");
        frame(&mut a, 1280.);
        let typed = |a: &App| a.chats[&id].current().unwrap().view.typed_answer();
        assert_eq!(typed(&a), "hunter2");
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Char('c'), Mods::CTRL);
        assert_eq!(cx.copied == "hunter2", !secret);
        frame(&mut a, 1280.);
        assert_eq!(a.surface.tree.nodes.iter().any(|n| n.name.contains("hunter2") || n.value.as_deref().is_some_and(|v| v.contains("hunter2"))), !secret);
        cx.copied.clear();
        let (x, y) = answer_fields(&a, id)[0];
        press(&mut a, &mut cx, (x, y), MouseButton::Left, 3);
        a.event(Event::MouseMove { x: x + 40., y, mods: Mods::NONE }, &mut cx);
        release(&mut a, &mut cx, (x + 40., y), MouseButton::Left);
        key(&mut a, &mut cx, Key::Char('c'), Mods::CTRL);
        assert_eq!(cx.copied == "hunter2", !secret);
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Char('x'), Mods::CTRL);
        assert_eq!(cx.copied == "hunter2", !secret);
        assert_eq!(typed(&a).is_empty(), !secret);
    }
}

#[test]
fn input_held_by_a_paste_stays_in_its_chat_when_a_notification_is_clicked() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let dest = a.chats.values().find(|c| c.meta.id != id).map(|c| Destination { session: c.meta.id, project: c.meta.project, block: None }).unwrap();
    a.chats.get_mut(&id).unwrap().status.turn = None;
    key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
    cx.input_held = true;
    a.activate_notification(dest, &mut cx);
    a.flush_window(&mut cx);
    frame(&mut a, 1280.);
    assert_eq!((a.current(), cx.marks), (Some(id), 1));
    cx.input_held = false;
    a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some("pasted ".into()), ..Default::default() } }, &mut cx);
    a.flush_window(&mut cx);
    frame(&mut a, 1280.);
    write(&mut a, &mut cx, "typed");
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    a.flush_window(&mut cx);
    frame(&mut a, 1280.);
    assert_eq!(sent(&mut a), [(id, "pasted typed".into())]);
    a.event(Event::InputCaughtUp, &mut cx);
    assert_eq!(a.current(), Some(dest.session));
    write(&mut a, &mut cx, "later");
    assert_eq!((text(&a, id), text(&a, dest.session)), ("pasted typed", "later"));
}

#[test]
fn a_notification_without_held_input_opens_its_chat_at_once() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    let dest = a.chats.values().find(|c| c.meta.id != id).map(|c| Destination { session: c.meta.id, project: c.meta.project, block: None }).unwrap();
    a.activate_notification(dest, &mut cx);
    assert_eq!((a.current(), cx.marks), (Some(dest.session), 0));
}

fn node(a: &App, action: &Action) -> u64 {
    a.surface.actions.iter().find(|(_, shown, _)| shown == action).unwrap_or_else(|| panic!("{action:?}")).0
}

fn unfinished_text(a: &mut App, cx: &mut Window, composing: bool) {
    if composing {
        compose(a, cx, "ni");
    } else {
        key(a, cx, Key::Char('v'), Mods::CTRL);
    }
    a.notification_host.toast = None;
}

#[test]
fn statistics_menus_wait_for_an_unfinished_paste_or_composition() {
    for composing in [false, true] {
        for menu in [Menu::Search, Menu::Custom, Menu::Page, Menu::Values(syntra_core::statistics::Dimension::Provider)] {
            let mut a = scene(1);
            let mut cx = Window::default();
            let choices = [(syntra_core::statistics::Dimension::Provider, ["codex".to_owned()].into())].into();
            a.stats.open = true;
            a.receive_stats(0, Some(Arc::new(syntra_core::statistics::Report { history_count: 800, from: "2026-01-01".into(), to: "2026-01-02".into(), choices, ..Default::default() })));
            a.stats_action(Op::Menu(menu.clone()), Rect::default(), &mut cx);
            frame(&mut a, 1280.);
            if menu == Menu::Search {
                write(&mut a, &mut cx, "old");
            }
            unfinished_text(&mut a, &mut cx, composing);
            a.take_effects();
            key(&mut a, &mut cx, Key::Enter, Mods::NONE);
            assert!(a.popup.is_some() && a.notification_host.toast.is_some(), "{menu:?} {composing}");
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Statistics { .. })));
        }
    }
}

#[test]
fn import_fields_wait_for_an_unfinished_paste_or_composition() {
    for composing in [false, true] {
        let mut a = scene(1);
        let mut cx = Window::default();
        a.open_import(None);
        browse_import(&mut a, import_listing_rows(&["D:/a", "D:/b"]));
        a.choose_import(Pick::SelectAll);
        a.choose_import(Pick::Menu(import::Menu::Destination(None)));
        frame(&mut a, 1280.);
        unfinished_text(&mut a, &mut cx, composing);
        key(&mut a, &mut cx, Key::Down, Mods::NONE);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        frame(&mut a, 1280.);
        assert!(a.notification_host.toast.is_some());
        node(&a, &Action::Import(Pick::Set(None, Folder::None)));
    }
}

#[test]
fn assistive_focus_moves_the_row_that_enter_chooses() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.open_import(None);
    browse_import(&mut a, import_listing_rows(&["D:/a"]));
    for menu in [import::Menu::Destination(Some(0)), import::Menu::Sort] {
        a.choose_import(Pick::Menu(menu));
        frame(&mut a, 1280.);
        let project = a.projects.iter().find(|p| p.workspaces.iter().any(|w| w.root.target.is_local())).unwrap();
        let wanted = match menu {
            import::Menu::Sort => Action::Import(Pick::Sort(true)),
            _ => Action::Import(Pick::Set(Some(0), Folder::Folder(project.id, project.workspaces[0].id))),
        };
        let id = node(&a, &wanted);
        a.event(Event::A11yFocus(id), &mut cx);
        frame(&mut a, 1280.);
        assert_eq!(a.surface.tree.focus, Some(id));
        assert_eq!(a.surface.tree.nodes.iter().filter(|n| n.role == Role::MenuItem && n.selected == Some(true)).map(|n| n.id).collect::<Vec<_>>(), [id]);
        key(&mut a, &mut cx, Key::Enter, Mods::NONE);
        frame(&mut a, 1280.);
        assert!(a.surface.actions.iter().all(|(_, shown, _)| *shown != wanted));
        let label = if menu == import::Menu::Sort { "Сначала старые".to_owned() } else { a.projects.iter().find(|p| p.workspaces.iter().any(|w| w.root.target.is_local())).unwrap().name.to_string() };
        assert!(a.surface.tree.nodes.iter().any(|n| n.name == label), "{label}");
    }
}

#[test]
fn assistive_selection_reaches_only_a_live_visible_answer() {
    for secret in [false, true] {
        let mut a = scene(0);
        let mut cx = Window::default();
        let id = a.current().unwrap();
        ask_with(&mut a, id, &["Which?"], secret);
        tab_to_answer(&mut a, &mut cx, id);
        write(&mut a, &mut cx, "abcdef");
        frame(&mut a, 1280.);
        let field = a.chats[&id].current().unwrap().view.question_editor().unwrap().0;
        key(&mut a, &mut cx, Key::Escape, Mods::NONE);
        a.focus_field(Field::Composer(id));
        a.event(Event::A11yScrollText { id: field, at: 0, top: true }, &mut cx);
        assert_eq!(a.field(), Some(Field::Composer(id)));
        a.event(Event::A11ySelect { id: field, start: 1, end: 9 }, &mut cx);
        a.event(Event::A11ySelect { id: field, start: 1, end: 3 }, &mut cx);
        frame(&mut a, 1280.);
        write(&mut a, &mut cx, "X");
        let answer = a.chats[&id].current().unwrap().view.typed_answer();
        assert_eq!((answer.as_str(), text(&a, id)), if secret { ("abcdef", "X") } else { ("aXdef", "") });
        let chat = a.chats.get_mut(&id).unwrap();
        chat.status.approvals[0].answered = true;
        a.focus_field(Field::Composer(id));
        a.event(Event::A11ySelect { id: field, start: 0, end: 1 }, &mut cx);
        assert_eq!(a.field(), Some(Field::Composer(id)));
    }
}

#[test]
fn waiting_continuations_count_towards_the_update_budget() {
    let mut a = scene(1);
    let meta = a.chats.values().next().unwrap().meta.clone();
    let mut wait = interruption(&meta, LimitPhase::Question, None, true);
    wait.model = Some("m".repeat(1000));
    wait.limit.blocking_ids = vec!["b".repeat(1000); 4];
    wait.applied.effort = Some("e".repeat(1000));
    let mut quota = a.quota.clone();
    let before = a.queued_bytes;
    a.update(Update::Quota(quota.clone()));
    let empty = a.queued_bytes - before;
    quota.continuations = vec![wait; 100];
    a.update(Update::Quota(quota));
    assert!(a.queued_bytes - before - empty >= empty + 100 * (6000 + size_of::<Interruption>()));
}

#[test]
fn a_chat_from_a_folder_of_two_projects_is_imported_only_after_a_choice() {
    for russian in [false, true] {
        for project in [false, true] {
            let mut a = scene(usize::from(russian));
            a.open_import(None);
            let shared = a.projects.iter().find(|p| p.workspaces.iter().any(|w| w.root.target.is_local())).unwrap().clone();
            let folder = shared.workspaces.iter().find(|w| w.root.target.is_local()).unwrap().clone();
            a.projects.push(Project { id: ProjectId(9_001), workspaces: vec![Workspace { id: WorkspaceId(9_001), ..folder.clone() }], ..shared.clone() });
            browse_import(&mut a, import_listing_rows(&[&folder.root.path, "D:/unknown"]));
            a.choose_import(Pick::SelectAll);
            a.take_effects();
            a.choose_import(Pick::Import);
            assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::ImportOne { .. })));
            let notice = a.notification_host.toast.take().unwrap().0;
            assert!(notice.contains(if russian { "Без проекта" } else { "No project" }), "{notice}");
            frame(&mut a, 1280.);
            assert!(a.surface.tree.nodes.iter().any(|n| n.name.contains(if russian { "Несколько совпадений" } else { "Several matches" })));
            a.choose_import(Pick::Set(Some(0), if project { Folder::Folder(ProjectId(9_001), WorkspaceId(9_001)) } else { Folder::None }));
            a.choose_import(Pick::Import);
            let to = a.take_effects().into_iter().find_map(|e| if let Effect::ImportOne { project, .. } = e { Some(project) } else { None });
            assert_eq!(to, Some(ProjectId(if project { 9_001 } else { 0 })));
        }
    }
}

#[test]
fn a_held_click_on_find_searches_for_the_pasted_text() {
    let mut a = scene(1);
    let mut cx = Window::default();
    a.stats.open = true;
    for (menu, before, pasted, expected) in [(Menu::Search, "old", "new", Op::Search("new".into())), (Menu::Page, "1", "3", Op::Page(2))] {
        a.receive_stats(0, Some(Arc::new(syntra_core::statistics::Report { history_count: 800, ..Default::default() })));
        a.stats_action(Op::Menu(menu.clone()), Rect::default(), &mut cx);
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        write(&mut a, &mut cx, before);
        frame(&mut a, 1280.);
        let row = a.popup.as_ref().unwrap().entries[0].action.clone();
        assert_ne!(row, Action::Stats(expected.clone()));
        let at = middle(button(&a, &row));
        key(&mut a, &mut cx, Key::Char('a'), Mods::CTRL);
        key(&mut a, &mut cx, Key::Char('v'), Mods::CTRL);
        a.take_effects();
        a.event(Event::Clipboard { token: cx.token, content: ClipboardContent { text: Some(pasted.into()), ..Default::default() } }, &mut cx);
        press(&mut a, &mut cx, at, MouseButton::Left, 1);
        release(&mut a, &mut cx, at, MouseButton::Left);
        let query = a.take_effects().into_iter().find_map(|e| if let Effect::Statistics { query, .. } = e { Some(query) } else { None }).unwrap();
        let (search, page) = if menu == Menu::Search { ("new", 0) } else { ("new", 2) };
        assert_eq!((query.search.as_str(), query.page), (search, page));
        assert!(a.popup.is_none());
    }
}

#[test]
fn a_stale_assistive_selection_leaves_the_focus_alone() {
    let mut a = scene(0);
    let mut cx = Window::default();
    let id = a.current().unwrap();
    ask_with(&mut a, id, &["Which?"], false);
    tab_to_answer(&mut a, &mut cx, id);
    write(&mut a, &mut cx, "ab");
    frame(&mut a, 1280.);
    let field = a.chats[&id].current().unwrap().view.question_editor().unwrap().0;
    a.focus_field(Field::Composer(id));
    for (start, end) in [(1, 9), (2, 1)] {
        a.event(Event::A11ySelect { id: field, start, end }, &mut cx);
        assert_eq!(a.field(), Some(Field::Composer(id)));
    }
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    frame(&mut a, 1280.);
    let other = a.current().unwrap();
    a.doc_nodes.insert(field, id);
    a.event(Event::A11ySelect { id: field, start: 1, end: 9 }, &mut cx);
    assert_eq!((a.current(), a.field()), (Some(other), Some(Field::Composer(other))));
}

#[test]
fn leaving_a_field_after_its_composition_ended_restarts_the_input_method_once() {
    let mut a = scene(0);
    let mut cx = Window::default();
    compose(&mut a, &mut cx, "ni");
    a.event(Event::Preedit(Preedit::default()), &mut cx);
    assert_eq!(cx.compositions_cancelled, 0);
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    write(&mut a, &mut cx, "ab");
    assert_eq!(cx.compositions_cancelled, 1);
}
