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
    while start.elapsed() < Duration::from_secs(8) {
        s.step(Duration::from_millis(100));
    }
    assert!(!has(&s.tree(), Role::Button, "Stop session"));
    s.wait("unconfirmed stop", |tree| has(tree, Role::Button, "Stop session") && has(tree, Role::Button, "Retry"));
    s.click(Role::Button, "Stop session");
    s.node(Role::Text, "chats will keep running");
    s.shot("force-stop-confirm");
    let confirm = nodes(&s.tree(), Role::Button).into_iter().find(|n| n.name == "Stop session").unwrap().bounds;
    s.hit(confirm);
    s.wait_text("Interrupted: Syntra closed the connection. Nothing was sent again.");
    s.shot("force-stop-unknown");
    s.say(0, "text resumed");
    s.answer("resumed");
    assert_eq!(count(&s.tree(), Role::Text, "ignore-stdin"), 1);
    s.close();
}
