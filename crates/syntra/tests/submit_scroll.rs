#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::time::{SystemTime, UNIX_EPOCH};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn send_paints_the_prompt_before_the_first_token_and_respects_manual_reading() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    for n in 0..10 {
        let line = format!("line {n}");
        s.say(0, &format!("text {line}"));
        s.answer(&line);
    }
    let edit = s.in_pane(0, Role::Edit, "");
    s.hit(edit.bounds);
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() + 20000;
    let prompt = format!("replay 500 0 {epoch}\nFirst line\nSecond line\nThird line\nEnd of draft");
    s.text(&prompt);
    let area = s.node(Role::List, "").bounds;
    s.wheel(area, 0.07);
    s.click(Role::Button, "Send");
    let t = s.wait("prompt before the first token", |t| has(t, Role::Button, "Stop") && has(t, Role::Text, "End of draft"));
    assert!(!has(&t, Role::Text, "c00w0000"));
    assert!(!has(&t, Role::Button, "Jump to latest"));
    let expanded = s.node(Role::List, "").bounds;
    assert!(expanded.h > area.h);
    assert!(s.node(Role::Text, "End of draft").bounds.bottom() <= expanded.bottom() + 0.5);
    s.shot("awaiting-response");
    s.wheel(expanded, 6.);
    s.wait_text("Jump to latest");
    let reading = s.node(Role::Text, "text line 6").bounds;
    s.click(Role::Button, "Stop");
    s.wait("interrupted", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "fail");
    s.wait("failed reply", |t| has(t, Role::Tab, "Failed"));
    assert_eq!(s.node(Role::Text, "text line 6").bounds.y, reading.y);
    s.shot("reading-after-failure");
    s.click(Role::Button, "Jump to latest");
    s.say(0, "slow 60");
    let streaming = s.wait_text("streaming…");
    assert!(!has(&streaming, Role::Button, "Jump to latest"));
    s.wheel(expanded, 6.);
    s.wait_text("Jump to latest");
    s.click(Role::Button, "Stop");
    s.close();
}
