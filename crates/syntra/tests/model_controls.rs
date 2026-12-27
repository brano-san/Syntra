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
    s.click(Role::Button, "Choose model");
    s.wait("Claude catalogue", |t| has(t, Role::MenuItem, "Haiku"));
    let anchor = s.node(Role::Button, "Model ·").bounds;
    assert!(s.node(Role::Menu, "").bounds.bottom() <= anchor.y);
    assert!(!has(&s.tree(), Role::MenuItem, "Fast ·"));
    s.click(Role::MenuItem, "Codex");
    s.wait("Codex catalogue", |t| has(t, Role::MenuItem, "Provider default · GPT"));
    s.shot("codex-picker");
    s.key(Key::Escape, Mods::NONE);
    s.wait("Fast availability", |t| t.nodes.iter().any(|n| n.role == Role::ToggleButton && n.name.starts_with("Fast ·") && n.enabled));
    let anchor = s.node(Role::Button, "Model · Codex").bounds;
    let shell = s.node(Role::Menu, "");
    assert!(shell.bounds.bottom() <= anchor.y);
    let fast = s.node(Role::ToggleButton, "Fast ·");
    assert_eq!(fast.value.as_deref(), Some("Off"));
    let start = std::time::Instant::now();
    for i in 0..20 {
        s.hit(fast.bounds);
        let on = i % 2 == 0;
        let current = s.node(Role::Menu, "");
        assert_eq!((current.id, current.bounds), (shell.id, shell.bounds));
        assert_eq!(s.node(Role::ToggleButton, "Fast ·").selected, Some(on));
        if i < 4 {
            s.shot(&format!("v4-fast-{i}-{}ms", start.elapsed().as_millis()));
        }
    }
    s.hit(fast.bounds);
    assert!(has(&s.tree(), Role::Button, "· Fast"));
    assert_eq!(s.node(Role::ToggleButton, "Effort · High").selected, Some(true));
    s.click(Role::ToggleButton, "Effort · Low");
    s.shot("v4-fast-low");
    assert_eq!(s.node(Role::ToggleButton, "Effort · Low").selected, Some(true));
    s.click(Role::ToggleButton, "Effort · High");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Permissions · Ask");
    s.shot("permissions");
    s.click(Role::MenuItem, "Full access");
    s.node(Role::Dialog, "Full access");
    s.shot("full-access");
    s.key(Key::Enter, Mods::NONE);
    s.click(Role::Button, "Permissions · Ask");
    s.click(Role::MenuItem, "Full access");
    s.click(Role::Button, "Enable for this chat");
    s.node(Role::Button, "Permissions · Full access");
    s.say(0, "report-settings");
    s.answer("effort high tier priority");
    s.node(Role::Button, "· Fast · High");
    s.shot("fast-enabled");
    s.click(Role::Button, "Model · Codex");
    assert_eq!(s.node(Role::ToggleButton, "Fast ·").value.as_deref(), Some("On"));
    s.click(Role::ToggleButton, "Fast ·");
    s.key(Key::Home, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    assert!(!has(&s.tree(), Role::Button, "· Fast"));
    s.click(Role::Button, "Permissions · Full access");
    s.click(Role::MenuItem, "Ask");
    s.say(0, "report-settings");
    s.answer("effort low tier default");
    s.ctrl('t');
    s.node(Role::Button, "Permissions · Ask");
    assert!(!has(&s.tree(), Role::Button, "· Fast"));
    s.close();
}

#[test]
fn project_model_applies_to_the_next_tab_and_can_be_removed() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1080, 740, 1.);
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.wait("Claude catalogue", |t| has(t, Role::MenuItem, "Haiku"));
    s.click(Role::MenuItem, "Haiku");
    s.click(Role::ToggleButton, "Effort · Low");
    s.click(Role::Button, "Choose model");
    s.shot("project-model-save");
    s.click(Role::MenuItem, "Use for new project chats");
    s.ctrl('t');
    s.wait("inherited model", |t| has(t, Role::Button, "Haiku") && has(t, Role::Button, "· Low"));
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.shot("project-model-clear");
    s.click(Role::MenuItem, "Remove project default");
    s.node(Role::Button, "· Low");
    s.ctrl('t');
    s.wait("global default", |t| !has(t, Role::Button, "· Low"));
    s.close();
}
