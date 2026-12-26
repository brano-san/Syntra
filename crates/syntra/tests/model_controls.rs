#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::*;

#[test]
fn providers_share_the_picker_and_only_explicitly_enable_fast_and_full_access() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Model ·");
    s.wait("Claude catalogue", |t| has(t, Role::MenuItem, "Haiku"));
    let anchor = s.node(Role::Button, "Model ·").bounds;
    assert!(s.node(Role::Menu, "").bounds.bottom() <= anchor.y);
    assert!(!has(&s.tree(), Role::MenuItem, "Fast ·"));
    s.click(Role::MenuItem, "Codex");
    s.wait("Fast availability", |t| has(t, Role::MenuItem, "Fast · Higher usage"));
    let anchor = s.node(Role::Button, "Model · Codex").bounds;
    assert!(s.node(Role::Menu, "").bounds.bottom() <= anchor.y);
    assert_eq!(s.node(Role::MenuItem, "Fast ·").value.as_deref(), Some("Off"));
    s.shot("codex-picker");
    s.click(Role::MenuItem, "Fast ·");
    assert!(has(&s.tree(), Role::Button, "· Fast"));
    s.click(Role::Button, "Effort · High");
    assert_eq!(s.node(Role::MenuItem, "Recommended · High").selected, Some(true));
    s.click(Role::MenuItem, "Low");
    s.click(Role::Button, "Effort · Low");
    s.click(Role::MenuItem, "Recommended · High");
    s.click(Role::Button, "Permissions · Ask");
    s.shot("permissions");
    s.click(Role::MenuItem, "Full access");
    s.node(Role::Dialog, "Full access");
    s.shot("full-access");
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::Button, "Permissions · Ask");
    s.click(Role::MenuItem, "Full access");
    s.click(Role::MenuItem, "Enable for this chat");
    s.node(Role::Button, "Permissions · Full access");
    s.say(0, "text ready");
    s.answer("ready");
    s.node(Role::Button, "Effort · High");
    s.shot("fast-enabled");
    s.click(Role::Button, "Model · Codex");
    assert_eq!(s.node(Role::MenuItem, "Fast ·").value.as_deref(), Some("On"));
    s.click(Role::MenuItem, "Fast ·");
    assert!(!has(&s.tree(), Role::Button, "· Fast"));
    s.click(Role::Button, "Permissions · Full access");
    s.click(Role::MenuItem, "Ask");
    s.say(0, "text done");
    s.answer("done");
    s.ctrl('t');
    s.node(Role::Button, "Permissions · Ask");
    assert!(!has(&s.tree(), Role::Button, "· Fast"));
    s.close();
}
