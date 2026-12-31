#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};
use std::time::{Duration, Instant};

fn pin(s: &mut Stage, title: &str) {
    let point = center(s.node(Role::TreeItem, title).bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Pin");
}

#[test]
fn projects_pins_history_and_section_preferences_survive_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Review deployment");
    s.answer("Review deployment");
    pin(&mut s, "text Review deployment");
    s.ctrl('t');
    s.say(0, "text Check backups");
    s.answer("Check backups");
    shop.add(&mut s, "Meadow");
    s.say(0, "text Release notes");
    s.answer("Release notes");
    pin(&mut s, "text Release notes");
    s.text("Keep this draft");
    let from = s.node(Role::TreeItem, "Meadow").bounds;
    let to = s.node(Role::TreeItem, "Orchard").bounds;
    assert!(from.y > to.y);
    s.move_to(center(from));
    s.node(Role::Button, "New chat · Meadow");
    s.shot("sidebar-project-hover");
    s.hit(from);
    s.shot("sidebar-toggle");
    s.hit(from);
    let point = (to.x + 52., to.y + 2.);
    s.press(center(from), MouseButton::Left);
    s.move_to(point);
    s.shot("sidebar-project-drag");
    s.release(point, MouseButton::Left);
    assert!(s.node(Role::TreeItem, "Meadow").bounds.y < s.node(Role::TreeItem, "Orchard").bounds.y);
    let from = s.node(Role::ListItem, "text Release notes").bounds;
    let to = s.node(Role::ListItem, "text Review deployment").bounds;
    assert!(from.y > to.y);
    s.drag(center(from), (to.x + 52., to.y + 2.));
    assert!(s.node(Role::ListItem, "text Release notes").bounds.y < s.node(Role::ListItem, "text Review deployment").bounds.y);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Keep this draft"));
    s.click(Role::Button, "Pinned");
    s.click(Role::Button, "Projects");
    s.click(Role::Button, "Recent");
    let mut s = s.restart(true, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("restored sidebar", |t| has(t, Role::Button, "Закреплённые") && has(t, Role::Edit, ""));
    for title in ["Закреплённые", "Проекты", "Недавние"] {
        assert_eq!(s.node(Role::Button, title).expanded, Some(false));
        s.click(Role::Button, title);
    }
    assert!(s.node(Role::TreeItem, "Meadow").bounds.y < s.node(Role::TreeItem, "Orchard").bounds.y);
    assert!(s.node(Role::ListItem, "text Release notes").bounds.y < s.node(Role::ListItem, "text Review deployment").bounds.y);
    s.event(Event::ThemeChanged { dark: false });
    s.resize(1540, 1140, 1.25);
    s.shot("sidebar-restored-ru");
    s.click(Role::ListItem, "text Review deployment");
    s.ctrl('t');
    s.say(0, "slow 8");
    s.wait("operation in the working section", |tree| nodes(tree, Role::Button).iter().any(|n| n.name.starts_with("slow 8 ·") && n.help.as_deref().is_some_and(|text| text.contains("Пишет ответ"))));
    s.shot("sidebar-running-ru");
    s.click(Role::Button, "Остановить");
    s.wait("interrupted turn", |tree| !has(tree, Role::Button, "Остановить"));
    s.ctrl('t');
    s.say(0, "approve");
    s.wait("approval card", |t| has(t, Role::Button, "approve · Нужно разрешение"));
    s.ctrl('t');
    let card = s.node(Role::Button, "approve · Нужно разрешение");
    assert!(card.help.as_deref().is_some_and(|text| text.contains("Разрешения 1") && text.contains("Усилие")));
    s.move_to(center(card.bounds));
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(650) {
            s.step(Duration::from_millis(60));
        }
        s.shot("sidebar-work-tooltip");
    }
    s.hit(card.bounds);
    s.wait("approval in the reopened conversation", |t| has(t, Role::Button, "Разрешить один раз"));
    s.resize(520, 900, 1.);
    s.node(Role::Button, "Разрешить один раз");
    s.shot("approval-narrow-ru");
    s.key(Key::Escape, Mods::NONE);
    s.close();
    for folder in ["Orchard", "Meadow"] {
        assert_eq!(std::fs::read_to_string(shop.0.join(folder).join("src/main.rs")).unwrap(), "fn main() {}\n");
    }
}
