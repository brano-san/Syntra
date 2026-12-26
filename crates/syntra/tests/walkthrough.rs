#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn conversation() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.shot("02-project");
    s.say(0, "text Hello from the orchard");
    s.answer("Hello from the orchard");
    s.shot("03-answer");
    s.say(0, "mixed");
    s.wait_text("value = 42");
    s.shot("04-mixed");
    assert_eq!(count(&s.tree(), Role::Text, "Build"), 1);
    s.close();
}
