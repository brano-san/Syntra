#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn missing_cli_is_installed_only_after_confirmation_and_then_rechecked_using_isolated_winget() {
    let shop = Workshop::new();
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        assert_eq!(std::env::var_os(var).as_deref(), Some(shop.0.as_os_str()));
    }
    let alias = shop.0.join("Microsoft/WindowsApps");
    std::fs::create_dir_all(&alias).unwrap();
    std::fs::rename(shop.0.join(".local/bin/claude.exe"), alias.join("winget.exe")).unwrap();
    let installed = shop.0.join("Microsoft/WinGet/Links/claude.exe");
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.wait("install option", |t| has(t, Role::MenuItem, "Install Claude Code"));
    s.shot("missing-cli");
    s.click(Role::MenuItem, "Install Claude Code");
    s.shot("install-methods");
    s.click(Role::MenuItem, "WinGet");
    s.shot("confirm-install");
    assert!(s.tree().nodes.iter().any(|n| n.name == "Command" && n.help.as_deref().is_some_and(|h| h.starts_with("winget install --id Anthropic.ClaudeCode"))));
    s.key(Key::Escape, Mods::NONE);
    assert!(!installed.exists());
    s.click(Role::MenuItem, "Install Claude Code");
    s.click(Role::MenuItem, "WinGet");
    s.click(Role::MenuItem, "Install and verify CLI");
    s.wait("verified CLI", |t| t.nodes.iter().any(|n| n.name.contains("CLI version") && n.help.as_deref().is_some_and(|h| h.contains("2.1.347") && h.contains("Installed and verified"))));
    assert!(installed.exists());
    assert!(!has(&s.tree(), Role::MenuItem, "Install Claude Code"));
    s.wait("rechecked provider", |t| t.nodes.iter().any(|n| n.name == "Claude Code" && n.help.as_deref().is_some_and(|h| h.contains("Ready"))));
    s.shot("installed-cli");
    s.close();
}
