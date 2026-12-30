#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

fn enqueue(s: &mut Stage, pane: usize, text: &str) {
    s.say(pane, text);
    s.wait(text, |t| nodes(t, Role::Button).iter().any(|n| n.name.starts_with("Edit queued") && n.name.contains(text)));
}

fn shots(s: &mut Stage, name: &str) {
    for (theme, dark) in [("dark", true), ("light", false)] {
        s.event(Event::ThemeChanged { dark });
        s.settle();
        s.shot(&format!("{name}-{theme}-1280x720"));
    }
}

#[test]
fn two_providers_queue_and_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.pair();
    for i in 0..2 {
        s.say(i, "approve");
        s.wait("approval", |t| count(t, Role::Button, "Allow once") == i + 1);
        enqueue(&mut s, i, &format!("text first-{i}"));
        enqueue(&mut s, i, &format!("text second-{i}"));
    }
    assert_eq!(count(&s.tree(), Role::Text, "Queue · 2"), 2);
    for i in 0..2 {
        let button = s.in_pane(i, Role::Button, "Allow once");
        s.hit(button.bounds);
    }
    let tree = s.wait("each fake responded once", |t| count(t, Role::Text, "second-0") == 1 && count(t, Role::Text, "second-1") == 1 && !has(t, Role::Button, "Stop"));
    for i in 0..2 {
        for prefix in ["first", "second"] {
            let reply = format!("{prefix}-{i}");
            assert_eq!(count(&tree, Role::Text, &reply), 1);
            assert_eq!(count(&tree, Role::Text, &format!("text {reply}")), 1);
        }
    }
    s.say(1, "slow 60");
    s.wait_text("streaming");
    enqueue(&mut s, 1, "text Review the changes");
    enqueue(&mut s, 1, "text Check the migration");
    s.settle();
    let from = s.node(Role::Button, "Drag to reorder · Alt+↑/↓ · 2");
    let to = s.node(Role::Button, "Drag to reorder · Alt+↑/↓ · 1");
    s.drag(center(from.bounds), center(to.bounds));
    s.wait("moved", |t| has(t, Role::Button, "Edit queued message · 1 · text Check"));
    s.click(Role::Button, "Stop");
    s.wait("paused", |t| has(t, Role::Button, "Continue") && has(t, Role::Text, "Paused · stopped"));
    shots(&mut s, "pair");
    s = s.restart(false, 1.);
    s.wait("restart paused", |t| has(t, Role::Text, "Paused · restart") && has(t, Role::Button, "Continue"));
    assert_eq!(count(&s.tree(), Role::Text, "Check the migration"), 0);
    s.click(Role::Button, "Continue");
    s.answer("Review the changes");
    assert_eq!(count(&s.tree(), Role::Text, "Check the migration"), 1);
    s.ctrl('\\');
    s.ctrl('\\');
    s.wait("four", |t| nodes(t, Role::TabList).len() == 4);
    s.say(3, "slow 60");
    s.wait("new turn", |t| has(t, Role::Button, "Stop") && nodes(t, Role::Edit).iter().all(|n| n.value.as_deref() != Some("slow 60")));
    for name in ["Read the project notes", "Check release builds", "Update the changelog"] {
        enqueue(&mut s, 3, name);
    }
    s.say(3, "Run the tests");
    s.wait("latest submission is visible", |t| has(t, Role::Button, "Edit queued message · 4"));
    s.click(Role::Button, "Earlier messages");
    s.wait("scroll back", |t| has(t, Role::Button, "Later messages"));
    s.click(Role::Button, "Later messages");
    s.wait("scroll", |t| has(t, Role::Button, "Edit queued message · 4"));
    s.click(Role::Button, "Stop");
    s.wait("continue", |t| has(t, Role::Button, "Continue"));
    shots(&mut s, "four");
    s.click(Role::Button, "Remove from queue · 4");
    s.wait("removed", |t| has(t, Role::Text, "Paused · stopped · 3"));
    s.click(Role::Button, "Edit queued message · 2");
    s.wait("taken", |t| nodes(t, Role::Edit).iter().any(|n| n.value.as_deref() == Some("Check release builds")));
    s.key(Key::Escape, Mods::NONE);
    s = s.restart(true, 1.);
    s.wait("Russian queue and restored history", |t| {
        has(t, Role::Button, "Продолжить") && has(t, Role::Button, "Изменить сообщение") && has(t, Role::Text, "Пауза · перезапуск") && has(t, Role::Text, "Review the changes") && has(t, Role::Text, "second-0") && has(t, Role::Text, "slow 60")
    });
    shots(&mut s, "four-ru");
    s.close();
}
