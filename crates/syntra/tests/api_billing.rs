#![allow(clippy::unwrap_used)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn api_key_warning_precedes_first_send_and_never_blocks_it() {
    let shop = Workshop::new();
    std::fs::write(shop.0.join(".local/bin/.syntra-lab-claude-api-billing"), []).unwrap();
    let mut s = shop.start(false, 960, 720, 1.);
    s.event(syntra_gfx::input::Event::ReducedMotion(true));
    let warning = "API key, pay per use";
    s.wait(warning, |tree| has(tree, Role::Status, warning));
    s.shot("api-before-send");
    s.click(Role::Status, warning);
    s.wait_text("CLI profile · API key, pay per use");
    s.shot("api-profile");
    let close = s.tree().nodes.into_iter().rev().find(|n| n.role == Role::Button && n.name == "Close").unwrap();
    s.hit(close.bounds);
    s.wait("settings closed", |tree| !has(tree, Role::Dialog, "Settings"));
    s.resize(420, 620, 1.);
    s.wait(warning, |tree| has(tree, Role::Status, warning));
    s.shot("api-narrow");
    s.say(0, "text delivered");
    s.answer("delivered");
    assert_eq!(count(&s.tree(), Role::Text, "text delivered"), 1);
    s.close();
}
