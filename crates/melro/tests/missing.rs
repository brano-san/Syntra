#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use stage::*;

#[test]
fn missing_provider_is_reported() {
    let shop = Workshop::new();
    std::fs::remove_file(shop.0.join(".local/bin/claude.exe")).unwrap();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "text unavailable");
    s.wait_text("Reconnect");
    s.shot("missing-provider");
    assert_eq!(s.node(Role::Button, "Reconnect").help.as_deref(), Some("claude not found on PATH"));
    assert_eq!(count(&s.tree(), Role::Text, "Unconfirmed"), 1);
    s.close();
}
