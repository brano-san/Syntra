#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use stage::*;

use stage::icons::*;

#[test]
#[ignore = "Corrupt icon clears last good image until restart"]
fn invalid_replacement_keeps_last_icon() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    pair(&mut s, &shop);
    assign(&mut s, &shop, "Meadow", "corrupt.png", b"\x89PNG\r\n\x1a\nbroken");
    s.wait("invalid icon reported", |t| has(t, Role::Alert, ""));
    let preserved = icons(&mut s, "Meadow", "text two", PINK);
    s.shot("projects-corrupt");
    let mut s = s.restart(false, 1.);
    s.wait("restored tabs", |t| has(t, Role::Tab, "text two") && has(t, Role::Tab, "text one"));
    wait_icon(&mut s, "Orchard", "text one", BLUE);
    wait_icon(&mut s, "Meadow", "text two", PINK);
    s.answer("two");
    s.shot("projects-after-corrupt-restart");
    s.close();
    assert!(preserved, "a corrupt replacement must leave the PNG in both locations");
}
