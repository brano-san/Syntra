#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

#[test]
fn providers_preferences_popover_and_scope_confirmations() {
    let shop = Workshop::new();
    let mut s = Stage::open(false, 1280, 800, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.wait("unverified model before sending", |t| has(t, Role::Button, "Model not verified"));
    s.shot("v3-model-unverified");
    s.click(Role::Button, "Model not verified");
    s.node(Role::Heading, "Claude");
    s.node(Role::MenuItem, "Check installation");
    s.shot("v3-model-diagnosis");
    s.click(Role::MenuItem, "Choose an available model or effort");
    s.wait("Claude catalogue", |t| has(t, Role::MenuItem, "Haiku"));
    s.wait_text("Choose an available");
    let shell = s.node(Role::Menu, "").bounds;
    let claude = s.node(Role::MenuItem, "Claude").bounds;
    let codex = s.node(Role::MenuItem, "Codex").bounds;
    s.shot("v3-picker-claude");
    let mut trace = String::from("switch,provider,time_us,elapsed_us,menu_x,menu_y,width,height,claude_x,claude_y,codex_x,codex_y\n");
    let opened = std::time::Instant::now();
    for i in 0..20 {
        let start = std::time::Instant::now();
        s.hit(if i % 2 == 0 { codex } else { claude });
        assert_eq!(s.node(Role::Menu, "").bounds, shell);
        assert_eq!(s.node(Role::MenuItem, "Claude").bounds, claude);
        assert_eq!(s.node(Role::MenuItem, "Codex").bounds, codex);
        assert!(has(&s.tree(), Role::Button, if i % 2 == 0 { "Model · Codex" } else { "Model · Claude" }));
        let provider = if i % 2 == 0 { "Codex" } else { "Claude" };
        trace.push_str(&format!("{i},{provider},{},{},{},{},{},{},{},{},{},{}\n", opened.elapsed().as_micros(), start.elapsed().as_micros(), shell.x, shell.y, shell.w, shell.h, claude.x, claude.y, codex.x, codex.y));
        if i < 4 {
            s.shot(&format!("v3-picker-switch-{i}"));
        }
    }
    if let Some(path) = std::env::var_os("SYNTRA_SHOTS") {
        std::fs::write(std::path::PathBuf::from(path).join("v3-provider-switches.csv"), trace).unwrap();
    }
    s.click(Role::MenuItem, "Haiku");
    s.key(Key::Escape, Mods::NONE);
    assert!(!has(&s.tree(), Role::Button, "Model not verified"));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.shot("v3-providers");
    s.click(Role::MenuItem, "Preferred provider");
    s.key(Key::Down, Mods::NONE);
    s.key(Key::Enter, Mods::NONE);
    if s.find(Role::MenuItem, "Codex · Default model").is_none() {
        let list = s.node(Role::MenuItem, "Preferred provider").bounds;
        s.wheel(list, -160.);
    }
    s.click(Role::MenuItem, "Codex · Default model");
    s.click(Role::MenuItem, "Provider default");
    s.click(Role::Tab, "Permissions");
    s.shot("v3-default-access");
    s.click(Role::MenuItem, "Default access");
    s.key(Key::Up, Mods::NONE);
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Dialog, "Full access by default");
    s.shot("v3-access-global-confirm");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('t');
    s.node(Role::Button, "Model · Codex");
    s.click(Role::Button, "Permissions · Ask");
    s.click(Role::MenuItem, "Full access");
    s.shot("v3-access-chat-confirm");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Button, "Permissions · Ask");
    s.say(0, "text ready");
    s.answer("ready");
    let pt = center(s.node(Role::TreeItem, "text ready").bounds);
    s.press(pt, MouseButton::Right);
    s.release(pt, MouseButton::Right);
    s.click(Role::MenuItem, "Delete");
    s.shot("v3-delete-chat");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::TreeItem, "text ready");
    let mut s = s.restart(true, 1.);
    s.wait("restore", |t| has(t, Role::TreeItem, "text ready"));
    s.ctrl('t');
    s.node(Role::Button, "Модель · Codex");
    s.resize(720, 780, 1.5);
    s.event(Event::ThemeChanged { dark: false });
    s.click(Role::Button, "Разрешения");
    s.click(Role::MenuItem, "Полный доступ");
    s.shot("v3-access-chat-confirm-ru-narrow");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1280, 800, 1.);
    let mut s = s.restart(false, 1.);
    s.wait("restore for provider toggles", |t| has(t, Role::TreeItem, "text ready"));
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Codex");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('t');
    s.node(Role::Button, "Model · Claude");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.shot("v3-providers-disabled");
    assert!(!has(&s.tree(), Role::MenuItem, "Import conversations"));
    let mut s = s.restart(false, 1.);
    s.wait("restored history and provider switches", |t| has(t, Role::TreeItem, "text ready") && has(t, Role::Button, "Enable a provider"));
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Enable a provider");
    s.click(Role::MenuItem, "Codex");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('t');
    s.node(Role::Button, "Model · Codex");
    s.close();
}
