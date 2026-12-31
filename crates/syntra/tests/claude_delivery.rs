#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn claude_stop_releases_the_wait_without_resending() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1050, 750, 1.);
    s.say(0, "hold before turn");
    s.wait("waiting for Claude", |t| has(t, Role::Button, "Stop") && has(t, Role::Text, "Sent"));
    s.shot("claude-delivery-wait");
    s.click(Role::Button, "Stop");
    s.wait_text("Delivery unconfirmed");
    s.shot("claude-delivery-stopped");
    s.say(0, "text ready again");
    s.answer("ready again");
    assert_eq!(count(&s.tree(), Role::Text, "hold before turn"), 1);
    s.close();
}
