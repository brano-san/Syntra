#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn process_usage_four_panes_background_task_visibility_and_preferences() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.25);
    s.event(Event::ReducedMotion(true));
    s.pair();
    s.say(0, "tasks 1");
    s.answer("started");
    s.say(1, "text ready");
    s.answer("ready");
    for i in [1, 0] {
        let field = s.in_pane(i, Role::Edit, "");
        s.hit(field.bounds);
        s.ctrl('\\');
    }
    for i in [1, 3] {
        let marker = format!("column {i}");
        s.say(i, &format!("text {marker}"));
        s.answer(&marker);
    }
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 4);
    s.click(Role::Button, "Process usage");
    s.wait("one process row per provider, with warm deltas", |tree| ["Total", "Syntra", "Claude Code", "Codex · 2 chats"].iter().all(|label| nodes(tree, Role::Text).iter().filter(|n| n.name == *label && shows(n, "MB") && shows(n, "%")).count() == 1));
    let measured = nodes(&s.tree(), Role::Text).into_iter().filter(|n| shows(n, "RAM")).map(|n| (n.name.clone(), n.value.clone())).collect::<Vec<_>>();
    println!("process rows: {measured:?}");
    assert_eq!(measured.len(), 6);
    let menu = s.node(Role::Menu, "Process usage").bounds;
    assert!(menu.y >= s.node(Role::Button, "Process usage").bounds.bottom());
    s.shot("process-usage-four");
    s.key(Key::Escape, Mods::NONE);
    s.event(Event::Visible(false));
    s.event(Event::Visible(true));
    s.settle();
    assert!(shows(&s.node(Role::Button, "Process usage"), "CPU —"));
    s.resize(1280, 960, 2.);
    assert!(s.node(Role::Button, "Process usage").bounds.w <= 72.);
    s.click(Role::Button, "Process usage");
    s.wait("fresh measurements after restore", |tree| nodes(tree, Role::Text).iter().any(|n| n.name == "Total" && shows(n, "%")));
    s.shot("process-usage-compact");
    s.click_at(100., 500.);
    assert!(s.find(Role::Menu, "Process usage").is_none());
    s.resize(1920, 1080, 1.25);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Appearance");
    s.click(Role::MenuItem, "Process usage");
    s.key(Key::Escape, Mods::NONE);
    assert!(s.find(Role::Button, "Process usage").is_none());
    assert!(s.find(Role::Button, "Usage limits").is_some());
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    assert!(!db.snapshot().unwrap().wait().unwrap().settings.show_process_usage);
}
