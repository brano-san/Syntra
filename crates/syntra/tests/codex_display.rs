#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

#[test]
fn codex_display_and_presets_work_inside_the_chat() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1152, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "quota 70 35");
    s.answer("quota updated");
    let context = s.node(Role::Button, "Context tokens");
    assert!(context.name.ends_with("100% free"));
    s.shot("codex-context");
    s.hit(context.bounds);
    s.wait("context report", |t| t.nodes.iter().any(|n| n.name == "Context tokens" && n.value.as_deref() == Some("15 / 258,400")));
    s.shot("codex-context-report");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "edit");
    s.answer("edited");
    s.say(0, "/diff");
    s.wait("turn edits", |t| has(t, Role::Heading, "Last turn · 1 confirmed file") && has(t, Role::MenuItem, "sample.txt"));
    s.shot("codex-turn-files");
    s.click(Role::MenuItem, "sample.txt");
    assert!(!has(&s.tree(), Role::Heading, "Last turn"));
    s.say(0, "/pet cat");
    s.say(0, "/statusline all");
    s.say(0, "/title target");
    s.say(0, "/vim on");
    s.wait("status line", |t| has(t, Role::Status, "Vim INSERT") && has(t, Role::Button, "Context tokens") && has(t, Role::Button, "Choose a companion"));
    s.shot("codex-display");
    s.click(Role::Button, "Choose a companion");
    s.shot("codex-pet");
    s.click(Role::MenuItem, "Owl");
    s.resize(520, 540, 1.);
    s.shot("codex-display-small");
    s.say(0, "/voice");
    s.shot("codex-voice");
    s.key(Key::Escape, Mods::NONE);
    if !cfg!(windows) {
        assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/voice"));
        s.click(Role::Edit, "Write");
        s.ctrl('a');
        s.key(Key::Backspace, Mods::NONE);
        assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(""));
    }
    s.say(0, "/presets save check Check tests");
    s.wait("presets", |t| has(t, Role::MenuItem, "check"));
    s.shot("codex-presets");
    s.click(Role::MenuItem, "check");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Check tests"));
    s.key(Key::Escape, Mods::NONE);
    s.text("h");
    s.text("x");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Check test"));
    s.close();
}
