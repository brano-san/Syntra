use super::input_audit::{answer_fields, ask_with, press, release, sent, text, write};
use super::*;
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
