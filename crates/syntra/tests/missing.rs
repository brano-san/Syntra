#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn missing_provider_is_reported() {
    let shop = Workshop::new();
    std::fs::remove_file(shop.0.join(".local/bin/claude.exe")).unwrap();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "text unavailable");
    s.wait_text("Reconnect");
    s.shot("missing-provider");
    let alert = s.node(Role::Alert, "Claude Code was not found");
    assert_eq!(alert.name, "Claude Code was not found. Install it in the selected environment and check PATH.");
    s.resize(400, 540, 1.);
    let narrow = s.node(Role::Alert, "Claude Code was not found");
    assert!(narrow.bounds.h > alert.bounds.h && narrow.bounds.bottom() <= s.node(Role::Edit, "Write a message").bounds.y);
    s.shot("missing-provider-narrow");
    assert_eq!(count(&s.tree(), Role::Text, "Not sent"), 1);
    s.close();
}
