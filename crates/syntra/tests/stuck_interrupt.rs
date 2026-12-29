mod stage;

use stage::*;
use std::time::{Duration, Instant};
use syntra_gfx::a11y::Role;

#[test]
fn hung_claude_can_be_stopped_without_deleting_or_replaying_the_turn() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 960, 720, 1.);
    s.say(0, "ignore-stdin");
    s.wait_text("ignoring stdin");
    s.click(Role::Button, "Stop");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        s.step(Duration::from_millis(100));
    }
    assert!(!has(&s.tree(), Role::Button, "Stop chat process"));
    s.wait("force stop", |tree| has(tree, Role::Button, "Stop chat process"));
    s.click(Role::Button, "Stop chat process");
    s.node(Role::Dialog, "Stop chat process?");
    s.shot("force-stop-confirm");
    s.click(Role::Button, "Stop process");
    s.wait_text("result is unknown");
    s.shot("force-stop-unknown");
    s.say(0, "text resumed");
    s.answer("resumed");
    assert_eq!(count(&s.tree(), Role::Text, "ignore-stdin"), 1);
    s.close();
}
