#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn open_command_receives_output_during_the_next_turn() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.select(0, "Codex");
    s.say(0, "late");
    s.answer("started");
    s.click(Role::ToggleButton, "Show operations");
    s.click(Role::ToggleButton, "git --version");
    assert!(!has(&s.tree(), Role::Text, "git version 2.50.0"));
    s.say(0, "slow 20");
    s.wait("late output during live reply", |t| has(t, Role::Text, "git version 2.50.0") && has(t, Role::Text, "streaming") && has(t, Role::Button, "Stop"));
    s.shot("live-command");
    s.close();
}
