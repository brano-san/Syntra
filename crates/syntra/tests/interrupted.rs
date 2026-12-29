#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn restart_does_not_repeat_an_interrupted_turn() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "slow 20");
    s.wait_text("streaming");
    let mut s = s.restart(false, 1.);
    s.wait_text("streaming");
    let restored = s.tree();
    assert!(!has(&restored, Role::Button, "Stop"));
    assert_eq!(count(&restored, Role::Text, "Interrupted: Syntra closed the connection. Nothing was sent again."), 1, "{}", describe(&restored));
    s.shot("interrupted");
    let mut s = s.restart(true, 1.);
    s.wait_text("Прервано: Syntra закрыла подключение. Повторной отправки не было.");
    let mut s = s.restart(false, 1.);
    s.wait_text("streaming");
    s.say(0, "text fresh");
    s.answer("fresh");
    let tree = s.tree();
    assert_eq!(count(&tree, Role::Text, "slow 20"), 1);
    assert_eq!(count(&tree, Role::Text, "fresh"), 1);
    s.close();
}
