#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn claude_steering_requires_opt_in_and_restores_unread_text_on_stop() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1150, 850, 1.);
    s.say(0, "slow 60");
    s.wait_text("streaming");
    s.click(Role::Edit, "Write");
    s.text("course correction");
    if cfg!(feature = "experimental-claude-steer") {
        s.click(Role::Button, "Steer");
        s.wait_text("Steered: course correction");
        assert_eq!(count(&s.tree(), Role::Text, "course correction"), 1);
        s.click(Role::Edit, "Write");
        s.text("hold until stop");
        s.click(Role::Button, "Steer");
        s.wait_text("Waiting to be read");
        s.shot("claude-awaiting-read");
        s.click(Role::Button, "Stop");
        s.wait("unconfirmed clarification restored", |tree| !has(tree, Role::Button, "Stop") && nodes(tree, Role::Edit).iter().any(|n| n.value.as_deref() == Some("hold until stop")));
        assert!(!has(&s.tree(), Role::Text, "Steered: hold until stop"));
    } else {
        assert!(!has(&s.tree(), Role::Button, "Steer"));
        s.click(Role::Button, "Stop");
    }
    s.close();
}
