#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

#[test]
fn codex_samples_idle_and_busy_without_turning_side_text_into_main_input() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1540, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "text parent-only-315");
    s.answer("parent-only-315");
    s.say(0, "/side question");
    s.wait("first answer", |t| nodes(t, Role::List).iter().any(|e| shows(e, "Orchard sample")));
    s.text("follow up");
    s.key(Key::Enter, Mods::NONE);
    s.wait("follow-up", |t| nodes(t, Role::List).iter().any(|e| shows(e, "Follow-up sample")));
    s.shot("codex-side");
    s.click(Role::Button, "Insert last answer");
    s.click(Role::Button, "Back to main draft");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Follow-up sample"));
    s.ctrl('a');
    s.text("slow 30");
    s.key(Key::Enter, Mods::NONE);
    s.wait_text("streaming");
    s.say(0, "/btw live question");
    s.shot("codex-side-consent");
    s.click(Role::Button, "Ask with unfinished turn");
    s.wait("independent sample", |t| nodes(t, Role::List).iter().any(|e| shows(e, "Follow-up sample")) && count(t, Role::Button, "Stop") == 1);
    s.click(Role::Button, "Back to main draft");
    s.click(Role::Button, "Stop");
    s.wait("stopped", |t| !has(t, Role::Button, "Stop"));
    s.say(0, "/btw attempt tool");
    s.wait("tool rejected and draft restored", |t| nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some("attempt tool")) && !has(t, Role::Button, "Stop"));
    s.click(Role::Button, "Clear side thread");
    s.text("hold sample");
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::Button, "Stop");
    assert_eq!(s.node(Role::Edit, "Ask about this chat").value.as_deref(), Some("hold sample"));
    s.click(Role::Button, "Back to main draft");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(""));
    assert!(!has(&s.tree(), Role::Text, "Orchard sample"));
    s.close();
}
