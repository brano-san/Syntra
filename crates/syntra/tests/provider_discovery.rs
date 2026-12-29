#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn desktop_is_not_a_cli_and_installing_a_separate_cli_needs_no_restart() {
    let shop = Workshop::new();
    let desktop = shop.0.join("AnthropicClaude");
    std::fs::create_dir(&desktop).unwrap();
    let saved = shop.0.join("download.exe");
    std::fs::rename(shop.0.join(".local/bin/claude.exe"), &saved).unwrap();
    std::fs::write(desktop.join("Claude.exe"), b"desktop").unwrap();
    let search = std::env::join_paths([desktop, shop.0.join(".local/bin")]).unwrap();
    // SAFETY: This integration binary runs one test and has not started the shell or any worker yet.
    unsafe { std::env::set_var("PATH", search) };
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.wait("desktop detection", |t| has(t, Role::MenuItem, "Install Claude Code") && t.nodes.iter().any(|n| n.name == "Check installation" && n.help.as_deref().is_some_and(|h| h.contains("Claude Code CLI") && h.contains("stream-json"))));
    s.shot("desktop-only");
    let bin = shop.0.join("Microsoft/WinGet/Links");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::rename(saved, bin.join("claude.exe")).unwrap();
    s.click(Role::MenuItem, "Check installation");
    s.wait("compatible CLI takes precedence", |t| t.nodes.iter().any(|n| n.name == "Claude Code" && n.help.as_deref().is_some_and(|h| h.contains("Ready"))));
    assert!(!has(&s.tree(), Role::MenuItem, "Install Claude Code"));
    s.shot("desktop-with-cli");
    s.key(Key::Escape, Mods::NONE);
    if has(&s.tree(), Role::Dialog, "Settings") {
        s.key(Key::Escape, Mods::NONE);
    }
    s.say(0, "text ready");
    s.answer("ready");
    s.close();
}
