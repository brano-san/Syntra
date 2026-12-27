#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, MouseButton};

#[test]
fn quote_from_transcript_keeps_clipboard_and_can_be_undone() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Rebuild the index before retrying");
    s.answer("Rebuild the index before retrying");
    s.text("Which files are affected?");
    let before = s.desk.clipboard.clone();
    let response = "Rebuild the index before retrying";
    let tree = s.wait("assistant response", |tree| nodes(tree, Role::Text).iter().any(|node| node.name == response));
    let r = nodes(&tree, Role::Text).into_iter().find(|node| node.name == response).unwrap().bounds;
    let y = r.y + r.h * 0.5;
    s.drag((r.x + 1., y), (r.right() - 1., y));
    let inside = (r.x + 18., y);
    s.press(inside, MouseButton::Right);
    s.release(inside, MouseButton::Right);
    s.shot("quote-menu");
    s.click(Role::MenuItem, "Quote in reply");
    s.shot("quote-draft");
    let draft = s.node(Role::Edit, "Write").value.unwrap();
    assert!(draft.contains("> Rebuild the index"));
    assert!(draft.contains("Which files are affected?"));
    assert_eq!(s.desk.clipboard, before);
    s.ctrl('z');
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Which files are affected?"));
    assert!(!has(&s.tree(), Role::Button, "Stop"));
    s.close();
}
