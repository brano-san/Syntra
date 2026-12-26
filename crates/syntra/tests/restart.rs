#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use syntra_gfx::input::{Key, Mods};

#[test]
fn restore_workspace_and_reading_position() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.pair();
    s.say(1, "text hidden");
    s.answer("hidden");
    s.say(1, "text compass");
    s.answer("compass");
    s.ctrl('t');
    s.say(1, "text notebook");
    s.answer("notebook");
    s.text("Сохранить набросок 🦀");
    for i in 0..11 {
        let text = format!("orchard row {i}");
        s.say(0, &format!("text {text}"));
        s.answer(&text);
    }
    let list = s.in_pane(0, Role::List, "");
    s.wheel(list.bounds, 9.5);
    s.wait_text("Jump to latest");
    let anchor = s.node(Role::Text, "text orchard row 5");
    let tabs = nodes(&s.tree(), Role::Tab).iter().map(|n| (n.name.clone(), n.selected)).collect::<Vec<_>>();
    s.shot("before-restart");
    let mut s = s.restart(false, 1.);
    s.wait("both histories", |t| has(t, Role::Text, "notebook") && has(t, Role::Text, "orchard row"));
    s.shot("after-restart");

    assert_eq!(nodes(&s.tree(), Role::Tab).iter().map(|n| (n.name.clone(), n.selected)).collect::<Vec<_>>(), tabs);
    assert_eq!(s.in_pane(1, Role::Edit, "").value.as_deref(), Some("Сохранить набросок 🦀"));
    assert!((s.node(Role::Text, "text orchard row 5").bounds.y - anchor.bounds.y).abs() < anchor.bounds.h / 2.);
    s.text("focus");
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("focus"));
    let from = s.node(Role::Text, "orchard row 4").bounds;
    let to = s.node(Role::Text, "text orchard row 6").bounds;
    s.drag((from.x + 1., center(from).1), (to.right() - 1., center(to).1));
    s.shot("selection");
    s.ctrl('c');
    let deadline = std::time::Instant::now() + PATIENCE;
    while s.desk.clipboard.is_none() {
        assert!(std::time::Instant::now() < deadline, "clipboard remains empty");
        s.step(std::time::Duration::from_millis(15));
    }
    let copy = s.desk.clipboard.as_deref().unwrap();
    let mut rest = copy;
    for part in ["text orchard row 5", "orchard row 5", "text orchard row 6"] {
        rest = rest.split_once(part).unwrap_or_else(|| panic!("missing {part} in {copy:?}")).1;
    }
    s.ctrl('f');
    s.text("row 1");
    s.wait("matches", |t| has(t, Role::MenuItem, "row 1"));
    s.key(Key::Enter, Mods::NONE);
    let hit = s.node(Role::Text, "text orchard row 1");
    assert!(list.bounds.contains(center(hit.bounds).0, center(hit.bounds).1));
    s.ctrl('k');
    s.text("compass");
    s.wait("global search", |t| has(t, Role::MenuItem, "text hidden ·"));
    s.shot("search");
    s.click(Role::MenuItem, "hidden");
    s.answer("compass");
    s.close();
}
