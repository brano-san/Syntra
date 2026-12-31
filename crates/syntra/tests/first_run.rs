#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn a_clean_profile_sends_from_every_new_chat_without_the_recommended_model() {
    let shop = Workshop::new();
    let mut s = Stage::open(false, 1280, 720, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.wait("single model without a default", |t| has(t, Role::Button, "Model not verified"));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Preferred provider");
    s.key(Key::Down, Mods::NONE);
    s.key(Key::Enter, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    for answer in ["first", "second"] {
        s.ctrl('t');
        s.wait("substituted model", |t| has(t, Role::Button, "Model · Codex") && has(t, Role::Button, "Recommended model not listed"));
        s.shot(&format!("first-run-{answer}"));
        s.say(0, &format!("text {answer}"));
        s.answer(answer);
    }
    s.close();
}
