#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn old_cli_warns_even_with_online_checks_off_and_keeps_settings_accessible() {
    let shop = Workshop::new();
    std::fs::write(shop.0.join(".local/bin/.syntra-lab-old-codex"), []).unwrap();
    let mut s = shop.start(true, 1120, 770, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("CLI compatibility notice", |tree| has(tree, Role::Alert, "Codex CLI") && has(tree, Role::Text, "0.176.0") && has(tree, Role::Text, "0.177.4"));
    s.shot("provider-compatibility");
    s.click(Role::Button, "Открыть настройки");
    s.wait("CLI version requirement in settings", |t| t.nodes.iter().any(|n| n.name == "Codex · Версия CLI" && n.help.as_deref().is_some_and(|h| h.contains("0.176.0") && h.contains("0.177.4"))));
    assert!(s.tree().nodes.iter().any(|n| n.name.starts_with("Ограниченная поддержка")));
    s.shot("provider-compatibility-settings");
    s.close();
}
