#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, MouseButton};

#[test]
fn separate_review_keeps_the_source_transcript_and_survives_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "text parent only");
    s.answer("parent only");
    s.say(0, "/review");
    s.wait_text("Review separately");
    s.shot("codex-review-options");
    s.click(Role::Button, "Review separately");
    s.answer("Review complete");
    assert_eq!(nodes(&s.tree(), Role::Tab).len(), 2);
    assert_eq!(count(&s.tree(), Role::Text, "parent only"), 0);
    s.node(Role::Button, "Permissions · Read only");
    s.shot("codex-review-child");
    s.click(Role::Button, "Back to source chat");
    s.wait_text("parent only");
    assert_eq!(count(&s.tree(), Role::Text, "Review complete"), 0);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(""));
    s.close();
    // Reopen the stored layout without adding the project a second time.
    // The review title also contains the name of the source tab.
    let mut s = Stage::open(false, 960, 680, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("restored tabs", |t| count(t, Role::Tab, "text parent only") == 1 && count(t, Role::Tab, "Review · text parent only") == 1);
    let source_tab = |s: &mut Stage| s.tree().nodes.into_iter().find(|n| n.role == Role::Tab && n.name == "text parent only").unwrap().bounds;
    let bounds = source_tab(&mut s);
    s.hit(bounds);
    s.wait("source restored", |t| count(t, Role::Text, "parent only") == 1);
    let source = center(source_tab(&mut s));
    s.press(source, MouseButton::Right);
    s.release(source, MouseButton::Right);
    s.wait_text("Open code review");
    s.shot("codex-review-source");
    s.click(Role::MenuItem, "Open code review");
    s.wait("review restored", |t| count(t, Role::Text, "Review complete") == 1);
    assert_eq!(count(&s.tree(), Role::Text, "parent only"), 0);
    s.click(Role::Button, "Back to source chat");
    s.wait("back to source", |t| count(t, Role::Text, "parent only") == 1);
    s.close();
}
