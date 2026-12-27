#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn errors_use_only_the_active_language() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "fail");
    s.wait("failed turn", |t| has(t, Role::Text, "request failed"));
    assert_eq!(s.node(Role::Text, "request failed").name, "Claude Code request failed. Check the last action before retrying.");
    s.close();
}
