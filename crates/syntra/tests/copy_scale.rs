#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn prompt_actions_preserve_draft_at_multiple_scales() {
    for percent in [100, 125, 150, 200] {
        let shop = Workshop::new();
        let mut s = shop.start(false, 1280, 720, 1.);
        s.event(Event::ReducedMotion(true));
        s.say(0, "text garden-154");
        s.answer("garden-154");
        s.text("draft");

        s.resize(1280, 840, percent as f32 / 100.);
        s.settle();
        let copy = s.node(Role::Button, "Copy message");
        let resend = s.node(Role::Button, "Send again");
        assert_eq!(copy.bounds.h, resend.bounds.h);
        assert!(copy.bounds.right() <= resend.bounds.x || resend.bounds.right() <= copy.bounds.x);
        s.hit(copy.bounds);
        s.shot(&format!("v4-buttons-{percent}"));
        s.hit(resend.bounds);
        s.wait("one more answer", |t| count(t, Role::Text, "garden-154") == 2 && !has(t, Role::Button, "Stop"));
        assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("draft"));
        s.close();
    }
}
