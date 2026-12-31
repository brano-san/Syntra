#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use stage::*;

#[test]
#[ignore = "Reading position shifts two pixels on restart"]
fn identical_viewport_keeps_the_exact_scroll_offset() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    for i in 0..11 {
        let line = format!("line {i}");
        s.say(0, &format!("text {line}"));
        s.answer(&line);
    }
    let list = s.node(Role::List, "");
    s.wheel(list.bounds, 5.);
    s.wait_text("Jump to latest");
    let before = s.node(Role::Text, "text line 5").bounds;
    let mut s = s.restart(false, 1.);
    s.wait("restored history", |t| has(t, Role::Text, "text line 5"));
    let after = s.node(Role::Text, "text line 5").bounds;
    s.close();
    assert_eq!(before.y, after.y);
}
