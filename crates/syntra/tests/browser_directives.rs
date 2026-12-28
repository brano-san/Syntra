#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::input::Event;
use syntra_gfx::a11y::Role;

#[test]
fn codex_browser_completion_survives_restart_without_syntax() {
    let workshop = Workshop::new();
    if let Some(shots) = std::env::var_os("SYNTRA_SHOTS") {
        let page = std::path::Path::new(&shots).join("browser-page.png");
        if page.is_file() {
            std::fs::create_dir_all(workshop.0.join("Orchard")).unwrap();
            std::fs::copy(page, workshop.0.join("Orchard/browser-page.png")).unwrap();
        }
    }
    let mut s = workshop.start(false, 1240, 880, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "browser-host");
    s.answer("Подключиться к браузеру не удалось.");
    let title = "Обнаружил недоступность браузерного подключения";
    let tree = s.wait_text(title);
    assert_eq!(count(&tree, Role::Text, title), 1);
    assert!(!describe(&tree).contains("::browser-complete"));
    s.shot("codex-unavailable");
    s.say(0, "browser-probe");
    s.wait_text("Received Syntra");
    s.settle();
    s.shot("codex-browser");
    if workshop.0.join("Orchard/browser-page.png").is_file() {
        s.click(Role::ToggleButton, "Viewed 1 image");
        s.wait("decoded controlled page", |t| nodes(t, Role::Image).iter().any(|n| n.focusable && (n.bounds.h - 72.8).abs() < 2.));
        s.shot("codex-screenshot");
        s.click(Role::Image, "Image 1");
        s.wait("controlled page viewer", |t| has(t, Role::Dialog, "Image viewer") && nodes(t, Role::Image).iter().any(|n| n.bounds.w > 500.));
        s.settle();
        s.shot("codex-screenshot-open");
        s.key(syntra_gfx::input::Key::Escape, syntra_gfx::input::Mods::NONE);
    }
    let mut s = s.restart(true, 1.25);
    let tree = s.wait_text("Checked the local form");
    assert!(!describe(&tree).contains("::browser-complete"));
    s.shot("codex-restored");
    s.event(Event::ThemeChanged { dark: false });
    for percent in [150, 175, 200] {
        s.resize(1680, 1200, percent as f32 / 100.);
        let tree = s.wait_text("Checked the local form");
        assert!(!describe(&tree).contains("::browser-complete"));
        s.shot(&format!("codex-light-{percent}"));
    }
    s.close();
}
