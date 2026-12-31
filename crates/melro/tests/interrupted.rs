#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use stage::*;

#[test]
#[ignore = "Restart omits interruption notice"]
fn restart_does_not_repeat_an_interrupted_turn() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "slow 20");
    s.wait_text("streaming");
    let mut s = s.restart(false, 1.);
    s.wait_text("streaming");
    let restored = s.tree();
    assert!(!has(&restored, Role::Button, "Stop"));
    let marked = nodes(&restored, Role::Text).iter().any(|n| n.name.to_lowercase().contains("interrupted"));
    s.shot("interrupted");
    s.say(0, "text fresh");
    s.answer("fresh");
    let tree = s.tree();
    assert_eq!(count(&tree, Role::Text, "slow 20"), 1);
    assert_eq!(count(&tree, Role::Text, "fresh"), 1);

    assert!(marked, "the restored partial answer is not marked interrupted");
    s.close();
}
