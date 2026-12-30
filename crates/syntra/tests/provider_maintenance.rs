#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn cli_versions_are_localized_and_retained_when_leaving_settings() {
    let shop = Workshop::new();
    for russian in [false, true] {
        let mut s = shop.start(russian, 1280, 900, 1.);
        s.event(Event::ReducedMotion(true));
        let (settings, providers, general, name) = if russian { ("Настройки", "Провайдеры", "Общие", "Codex · Версия CLI") } else { ("Settings", "Providers", "General", "Codex · CLI version") };
        s.click(Role::Button, settings);
        s.click(Role::Tab, providers);
        let locale = if russian { "ru" } else { "en" };
        let status = if russian { "Готово" } else { "Ready" };
        s.wait("provider availability", |tree| tree.nodes.iter().any(|n| n.name == "Codex" && n.value.as_deref() == Some(status)));
        s.shot(&format!("provider-states-{locale}"));
        s.click(Role::MenuItem, "Codex");
        s.wait("package manager ready", |tree| has(tree, Role::MenuItem, name));
        s.click(Role::MenuItem, name);
        s.click(Role::Tab, general);
        s.click(Role::Tab, providers);
        s.click(Role::MenuItem, "Codex");
        s.wait("version and package management guidance", |tree| tree.nodes.iter().any(|n| n.name == name && n.help.as_ref().is_some_and(|text| text.contains("0.177.4") && text.contains(if russian { "установщик" } else { "installer" }))));
        s.shot(&format!("applications-{locale}"));
        s.event(Event::ThemeChanged { dark: false });
        for percent in [125, 150, 175, 200] {
            s.resize(8 * percent, 8 * percent, percent as f32 / 100.);
            s.settle();
            assert!(s.find(Role::MenuItem, name).is_some());
            s.shot(&format!("applications-{locale}-{percent}"));
        }
        s.close();
    }
}
