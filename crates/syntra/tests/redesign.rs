#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::*;

#[test]
#[ignore = "renders native settings, tabs, models and split panes with SYNTRA_SHOTS and fake providers"]
fn review() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let mut s = Stage::open(false, 1280, 720, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.shot("empty");
    shop.add(&mut s, "Atlas");
    s.wait("local providers", |t| t.nodes.iter().any(|n| n.name == "Usage limits" && shows(n, "Source Claude") && shows(n, "11%")));
    s.shot("new-chat");
    s.resize(1600, 900, 1.25);
    s.click(Role::Button, "Model ·");
    s.shot("models");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1280, 720, 1.);
    s.settle();
    s.click(Role::Button, "Settings");
    for (name, file) in [
        ("General", "general"),
        ("Appearance", "appearance"),
        ("Chat", "chat"),
        ("Tabs and workspace", "workspace"),
        ("Providers", "providers"),
        ("Execution environments", "hosts"),
        ("Usage and limits", "limits"),
        ("Git", "git"),
        ("Notifications", "notifications"),
        ("Keyboard shortcuts", "keys"),
        ("About Syntra", "about"),
    ] {
        s.click(Role::Tab, name);
        s.shot(&format!("settings-{file}"));
    }
    s.click(Role::Tab, "Appearance");
    s.click(Role::MenuItem, "Theme");
    s.shot("theme-picker");
    s.click(Role::MenuItem, "Light");
    s.shot("settings-light");
    s.ctrl('f');
    s.text("Git");
    s.shot("settings-search");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1280, 720, 2.);
    assert!(has(&s.tree(), Role::Dialog, "Settings"));
    s.shot("settings-narrow");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1366, 768, 1.);
    s.say(0, "text The tile cache is ready. Indexing now takes 72 ms.");
    s.answer("The tile cache is ready. Indexing now takes 72 ms.");
    s.shot("one-chat");
    s.click(Role::Button, "Usage limits");
    s.shot("usage");
    s.key(Key::Escape, Mods::NONE);
    let project = s.node(Role::TreeItem, "Atlas");
    s.press(center(project.bounds), MouseButton::Right);
    s.release(center(project.bounds), MouseButton::Right);
    s.shot("project-menu");
    s.key(Key::Escape, Mods::NONE);
    s.settle();
    for _ in 0..11 {
        s.ctrl('t');
    }
    s.shot("tabs");
    s.ctrl('b');
    s.ctrl('d');
    s.shot("two-panes");
    s.ctrl('d');
    s.ctrl('d');
    s.shot("four-panes-light");
    s.resize(1920, 1440, 1.5);
    s.shot("four-panes-150");
    s.resize(2560, 1440, 1.75);
    s.shot("four-panes-175");
    s.close();
}
