#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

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
fn stop_and_send_replaces_the_running_turn_with_the_queued_message() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.pair();
    for i in 0..2 {
        s.say(i, "slow 60");
        s.wait("running", |t| has(t, Role::Button, "Stop"));
        enqueue(&mut s, i, &format!("text urgent-{i}"));
        enqueue(&mut s, i, &format!("text later-{i}"));
        if i == 0 {
            shots(&mut s, "stop-and-send");
        }
        s.click(Role::Button, "Stop and send");
        let tree = s.wait("both answered", |t| count(t, Role::Text, &format!("urgent-{i}")) == 1 && count(t, Role::Text, &format!("later-{i}")) == 1 && !has(t, Role::Button, "Stop"));
        assert!(!has(&tree, Role::Button, "Continue"), "{i}\n{}", describe(&tree));
        assert_eq!(count(&tree, Role::Text, &format!("text urgent-{i}")), 1);
    }
    s.close();
}
