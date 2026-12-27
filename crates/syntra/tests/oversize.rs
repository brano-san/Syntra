#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn reject_oversize_response_and_keep_other_pane_usable() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.pair();
    s.say(0, "long-line 33");
    s.say(1, "text intact");
    s.wait_text("Reconnect");
    s.answer("intact");
    s.shot("oversize");
    let alert = s.node(Role::Alert, "provider response");
    assert!(alert.name.contains("32 MiB") && alert.name.contains("Reconnect and request a shorter result."), "{}", alert.name);
    assert_eq!(count(&s.tree(), Role::Text, "long-line 33"), 1);
    s.close();
}
