#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use stage::icons::*;

#[test]
fn project_icons_persist() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    pair(&mut s, &shop);
    s.shot("projects");
    let mut s = s.restart(false, 1.);
    s.wait("restored tabs", |t| has(t, Role::Tab, "text two") && has(t, Role::Tab, "text one"));
    wait_icon(&mut s, "Orchard", "text one", BLUE);
    wait_icon(&mut s, "Meadow", "text two", PINK);
    s.answer("two");
    s.shot("projects-restored");
    s.close();
}
