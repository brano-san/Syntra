#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn a_clean_profile_sends_from_every_new_chat_without_the_recommended_model() {
    let shop = Workshop::new();
    let mut s = Stage::open(false, 1280, 720, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    for answer in ["first", "second"] {
        s.wait("substituted model", |t| has(t, Role::Button, "Recommended model not listed"));
        s.shot(&format!("first-run-{answer}"));
        s.say(0, &format!("text {answer}"));
        s.answer(answer);
        s.ctrl('t');
    }
    s.close();
}
