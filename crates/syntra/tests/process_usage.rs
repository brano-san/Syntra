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
    s.wait("one process row per provider, with warm deltas", |tree| ["Total", "Syntra", "Claude Code", "Codex · 1 chat"].iter().all(|label| nodes(tree, Role::Text).iter().filter(|n| n.name == *label && shows(n, "MB") && shows(n, "%")).count() == 1));
    let tree = s.tree();
    let rows: Vec<_> = nodes(&tree, Role::Text).into_iter().filter_map(|n| Some((n.name.as_str(), n.value.as_deref()?.split("RAM ").nth(1)?.strip_suffix(" MB")?.parse::<u64>().ok()?))).collect();
    let named: Vec<_> = rows.iter().map(|row| row.0).filter(|name| *name != "No chat").collect();
    assert_eq!(named, ["Syntra", "Claude Code", "tasks 1", "text column 1", "text column 3", "Codex · 1 chat", "Total"]);
    let total = rows.len() - 1;
    let codex = total - 1;
    let chats: u64 = rows[2..codex].iter().map(|row| row.1).sum();
    assert!((rows[1].1..rows[1].1 + 4).contains(&chats), "{rows:?}");
    assert!((rows[total].1..rows[total].1 + 3).contains(&(rows[0].1 + rows[1].1 + rows[codex].1)), "{rows:?}");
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
