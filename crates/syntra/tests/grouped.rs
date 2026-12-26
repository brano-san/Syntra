#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn multiple_operations_collapse_as_one() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "tools 5");
    s.answer("done");
    let summary = s.node(Role::ToggleButton, "5 commands");
    assert_eq!(summary.expanded, Some(false));
    s.hit(summary.bounds);
    assert_eq!(count(&s.tree(), Role::ToggleButton, "Check Git version"), 5);
    s.shot("five-commands");
    s.click(Role::ToggleButton, "5 commands");
    assert_eq!(count(&s.tree(), Role::ToggleButton, "Check Git version"), 0);
    s.close();
}
