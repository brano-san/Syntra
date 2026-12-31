#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use stage::*;

fn themes(s: &mut Stage, size: &str) {
    for (theme, dark) in [("dark", true), ("light", false)] {
        s.event(Event::ThemeChanged { dark });
        s.settle();
        s.shot(&format!("attention-{theme}-{size}"));
    }
}

fn marked(s: &mut Stage, title: &str, state: &str) {
    let name = format!("{title} · {state}");
    s.wait(&name, |t| has(t, Role::TreeItem, &name) && has(t, Role::Tab, &name));
}

#[test]
fn background_priority_focus_and_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.select(0, "Claude");
    s.key(Key::F(1), Mods::NONE);
    assert_eq!(s.node(Role::Text, "Next chat needing attention").value.as_deref(), Some("F8"));
    s.key(Key::Escape, Mods::NONE);
    for (title, state) in [("text Ready", "Finished"), ("fail", "Failed"), ("approve", "Needs approval")] {
        s.text(title);
        s.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed: true, repeat: false });
        s.event(Event::Focus(false));
        s.event(Event::Visible(false));
        marked(&mut s, title, state);
        s.event(Event::Visible(true));
        s.ctrl('t');
        s.event(Event::Focus(true));
        s.settle();
        marked(&mut s, title, state);
    }
    assert_eq!(s.node(Role::TreeItem, "Orchard").expanded, Some(true));
    assert!(!has(&s.tree(), Role::TreeItem, "Orchard · Needs a decision"));
    s.shot("projects-expanded");
    themes(&mut s, "1280x720");
    s.click(Role::TreeItem, "Orchard");
    s.node(Role::TreeItem, "Orchard · Needs a decision");
    s.shot("projects-collapsed");
    assert!(!has(&s.tree(), Role::TreeItem, "approve"));
    s.key(Key::F(8), Mods::NONE);
    s.wait_text("Allow once");
    s.node(Role::Tab, "approve · Needs approval");
    s.node(Role::TreeItem, "Orchard · Needs a decision");
    s.click(Role::Button, "Allow once");
    s.answer("approved");
    s.wait("next in line", |t| has(t, Role::TreeItem, "Orchard · Failed"));
    s.ctrl('k');
    s.click(Role::MenuItem, "Next chat needing attention");
    s.wait_text("request failed");
    s.node(Role::TreeItem, "Orchard · Failed");
    s.node(Role::Tab, "text Ready · Finished");
    s.key(Key::F(8), Mods::NONE);
    s.wait("finished chat", |t| count(t, Role::Text, "Ready") == 1 && count(t, Role::TreeItem, "Orchard · Failed") == 1);
    s.ctrl('t');
    assert!(!has(&s.tree(), Role::Tab, " · Finished"));
    s.click(Role::TreeItem, "Orchard");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Notifications");
    let preference = "Highlight the window";
    assert_eq!(s.node(Role::MenuItem, preference).value.as_deref(), Some("On"));
    s.click(Role::MenuItem, preference);
    assert_eq!(s.node(Role::MenuItem, preference).value.as_deref(), Some("Off"));
    s.key(Key::Escape, Mods::NONE);
    for _ in 0..4 {
        s.ctrl('w');
    }
    s.resize(1920, 1080, 1.);
    for _ in 0..3 {
        s.ctrl('\\');
    }
    s.event(Event::Focus(false));
    s.say(1, "text Tests passed");
    s.say(2, "fail");
    s.say(3, "question");
    marked(&mut s, "text Tests passed", "Finished");
    marked(&mut s, "fail", "Failed");
    marked(&mut s, "question", "Needs an answer");
    s.wait("question enters Working", |t| has(t, Role::Button, "question · Needs an answer"));
    themes(&mut s, "four-panes");
    s.resize(1280, 720, 1.);
    themes(&mut s, "four-panes-1280x720");
    let other = s.in_pane(0, Role::Edit, "");
    s.hit(other.bounds);
    s.event(Event::Focus(true));
    s.wait("inactive pane retains completion, failure unresolved", |t| has(t, Role::Tab, "text Tests passed · Finished") && has(t, Role::Tab, "fail · Failed") && has(t, Role::Tab, "question · Needs an answer"));
    s.key(Key::F(8), Mods::NONE);
    s.settle();
    s.text("typed next to the question");
    s.node(Role::Tab, "question · Needs an answer");
    let edit = s.in_pane(3, Role::Edit, "");
    assert!(shows(&edit, "typed next to the question"), "{edit:?}");
    s.ctrl('a');
    s.key(Key::Delete, Mods::NONE);
    s.resize(1920, 1080, 1.);
    s.event(Event::Focus(false));
    s.say(1, "text Before restart");
    marked(&mut s, "text Tests passed", "Finished");
    let mut s = s.restart(true, 1.);
    s.wait_text("Before restart");
    assert!(!has(&s.tree(), Role::TreeItem, " · Завершено"));
    assert!(has(&s.tree(), Role::Tab, "fail · Ошибка"));
    assert!(!has(&s.tree(), Role::Tab, " · Нужен ответ"));
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "Уведомления");
    assert_eq!(s.node(Role::MenuItem, "Подсвечивать окно").value.as_deref(), Some("Выкл"));
    s.close();
}
