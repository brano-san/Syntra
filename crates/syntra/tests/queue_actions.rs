#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::{a11y::Role, input::MouseButton};
use std::time::{Duration, Instant};

fn settle(s: &mut Stage, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        s.step(Duration::from_millis(16))
    }
}

fn point_until(s: &mut Stage, button: &str, preview: &str) {
    let end = Instant::now() + PATIENCE;
    loop {
        let target = s.in_pane(1, Role::Button, button);
        s.move_to(center(target.bounds));
        s.step(Duration::from_millis(15));
        if has(&s.tree(), Role::Text, preview) {
            return;
        }
        assert!(Instant::now() < end, "no preview {preview:?} over {button:?}\n{}", describe(&s.tree()));
    }
}

#[test]
fn active_steer_and_durable_queue_edit_are_independent() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.pair();
    s.say(0, "slow 60");
    s.wait_text("streaming");
    s.say(0, "text Hold this for Claude");
    s.wait("Claude queue", |t| has(t, Role::Button, "Edit queued message · 1 · text Hold"));
    s.wait("Claude live input from queue", |t| has(t, Role::Button, "Send now"));
    settle(&mut s, 320);
    let edit = s.in_pane(0, Role::Button, "Edit queued message · 1");
    s.move_to(center(edit.bounds));
    settle(&mut s, 650);
    assert!(!has(&s.tree(), Role::Text, "text Hold this for Claude"));
    let remove = s.in_pane(0, Role::Button, "Remove from queue");
    s.hit(remove.bounds);
    s.wait("undo available for the only item", |t| has(t, Role::Button, "Undo removal"));
    s.click(Role::Button, "Undo removal");
    s.wait("same turn keeps live input after undo", |t| has(t, Role::Button, "Send now") && !has(t, Role::Text, "Steered: text Hold this"));
    settle(&mut s, 250);
    let send = s.in_pane(0, Role::Button, "Send now");
    s.press(center(send.bounds), MouseButton::Left);
    settle(&mut s, 80);
    assert_eq!(s.in_pane(0, Role::Button, "Send now").bounds, send.bounds);
    s.shot("queue-pressed");
    s.release(center(send.bounds), MouseButton::Left);
    s.wait("Claude reads the follow-up in the active turn", |t| has(t, Role::Text, "Steered: text Hold this for Claude") && !has(t, Role::Button, "Edit queued message · 1 · text Hold"));
    assert_eq!(count(&s.tree(), Role::Button, "Stop"), 1);
    assert_eq!(nodes(&s.tree(), Role::Text).iter().map(|n| n.name.matches("Steered: text Hold this for Claude").count()).sum::<usize>(), 1);
    s.say(1, "slow 60");
    s.wait("two active turns", |t| count(t, Role::Button, "Stop") == 2);
    s.ctrl('o');
    s.pick(vec![shop.0.join("Orchard/src/main.rs")]);
    s.wait_text("main.rs");
    for text in ["text Save this for the next turn", "First line\nSecond line — прямая речь 🦀"] {
        s.say(1, text);
        s.wait("Codex queue", |t| has(t, Role::Button, &format!("· {}", text.lines().next().unwrap())));
    }
    s.wait("Steer both Codex queued messages", |t| nodes(t, Role::Button).iter().filter(|n| n.name.starts_with("Send now")).count() == 2);
    settle(&mut s, 200);
    point_until(&mut s, "Attachments · 1", "main.rs");
    s.shot("queue-files");
    point_until(&mut s, "Edit queued message · 2", "Second line");
    s.shot("queue-preview");
    let send = nodes(&s.tree(), Role::Button).into_iter().filter(|n| n.name.starts_with("Send now")).max_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y)).unwrap().bounds;
    s.hit(send);
    s.wait("steer", |t| has(t, Role::Text, "Steered: First line") && !has(t, Role::Button, "Edit queued message · 2"));
    assert_eq!(count(&s.tree(), Role::Button, "Stop"), 2);
    assert_eq!(nodes(&s.tree(), Role::Text).iter().map(|n| n.name.matches("Steered: First line").count()).sum::<usize>(), 1);
    settle(&mut s, 200);
    let remove = s.in_pane(1, Role::Button, "Remove from queue");
    s.hit(remove.bounds);
    s.wait("undo available", |t| nodes(t, Role::Button).iter().any(|n| n.name.contains("Undo removal") && n.enabled));
    s.click(Role::Button, "Undo removal");
    s.wait("restored", |t| has(t, Role::Button, "Edit queued message · 1 · text Save"));
    s.shot("queue-undo");
    let collapse = s.in_pane(1, Role::Button, "Collapse queue");
    s.hit(collapse.bounds);
    s.wait("collapsed", |t| has(t, Role::Button, "Expand queue") && !has(t, Role::Button, "Edit queued message · 1 · text Save"));
    s.click(Role::Button, "Expand queue");
    settle(&mut s, 200);
    let prompt = s.in_pane(1, Role::Edit, "");
    s.hit(prompt.bounds);
    s.text("keep this composer draft");
    let edit = s.in_pane(1, Role::Button, "Edit queued message · 1 · text Save");
    s.hit(edit.bounds);
    s.wait("editing", |t| has(t, Role::Edit, "Edit queued message"));
    s.ctrl('a');
    s.text("text Updated only this item");
    let edits = s.tree();
    assert!(nodes(&edits, Role::Edit).iter().any(|e| e.value.as_deref() == Some("text Updated only this item")));
    assert!(nodes(&edits, Role::Edit).iter().any(|e| e.value.as_deref() == Some("keep this composer draft")));
    s.shot("queue-edit");
    s = s.restart(false, 1.);
    s.wait("both drafts restored", |t| {
        let edits = nodes(t, Role::Edit);
        edits.iter().any(|e| e.value.as_deref() == Some("text Updated only this item")) && edits.iter().any(|e| e.value.as_deref() == Some("keep this composer draft"))
    });
    let save = s.in_pane(1, Role::Button, "Save");
    s.hit(save.bounds);
    s.wait("edited after restart", |t| has(t, Role::Button, "Edit queued message · 1 · text Updated") && nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some("keep this composer draft")));
    assert!(!has(&s.tree(), Role::Button, "Send now"));
    assert!(has(&s.tree(), Role::Button, "Attachments · 1"));
    s.close();
}
