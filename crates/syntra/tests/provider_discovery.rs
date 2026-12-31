#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn desktop_is_not_a_cli_and_installing_a_separate_cli_needs_no_restart() {
    let shop = Workshop::new();
    let codex_desktop = shop.0.join("Programs/OpenAI/Codex");
    std::fs::create_dir_all(&codex_desktop).unwrap();
    std::fs::write(codex_desktop.join("Codex.exe"), b"desktop").unwrap();
    let codex_cli = shop.0.join("codex-download.exe");
    std::fs::rename(shop.0.join(".local/bin/codex.exe"), &codex_cli).unwrap();
    let desktop = shop.0.join("AnthropicClaude");
    std::fs::create_dir(&desktop).unwrap();
    let saved = shop.0.join("download.exe");
    std::fs::rename(shop.0.join(".local/bin/claude.exe"), &saved).unwrap();
    std::fs::write(desktop.join("Claude.exe"), b"desktop").unwrap();
    let search = std::env::join_paths([desktop, shop.0.join(".local/bin")]).unwrap();
    // SAFETY: This integration binary runs one test and has not started the shell or any worker yet.
    unsafe {
        std::env::set_var("PATH", search);
        std::env::remove_var("SYNTRA_PATH_ONLY");
    }
    let mut s = shop.start(false, 1280, 900, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait_text("Desktop detected");
    s.click(Role::Button, "Desktop detected");
    s.wait_text("Configure provider");
    let body = s.node(Role::Text, "stream-json");
    assert!(!body.focusable);
    s.shot("desktop-diagnosis");
    s.drag((body.bounds.x + 1., body.bounds.y + 4.), (body.bounds.right() - 1., body.bounds.bottom() - 1.));
    s.ctrl('c');
    assert!(s.desk.clipboard.as_deref().is_some_and(|text| text.contains("stream-json")));
    s.click(Role::MenuItem, "Configure provider");
    s.wait("desktop detection", |t| has(t, Role::MenuItem, "Install Claude Code") && t.nodes.iter().any(|n| n.value.as_deref() == Some("Check again") && n.help.as_deref().is_some_and(|h| h.contains("Claude Code CLI") && h.contains("stream-json"))));
    s.shot("desktop-only");
    let bin = shop.0.join("Microsoft/WinGet/Links");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::rename(saved, bin.join("claude.exe")).unwrap();
    let check = s.tree().nodes.into_iter().find(|n| n.value.as_deref() == Some("Check again")).unwrap();
    s.hit(check.bounds);
    s.wait("compatible CLI takes precedence", |t| t.nodes.iter().any(|n| n.name == "Claude Code" && n.help.as_deref().is_some_and(|h| h.contains("Ready"))));
    assert!(!has(&s.tree(), Role::MenuItem, "Install Claude Code"));
    s.shot("desktop-with-cli");
    let alternative = shop.0.join("custom CLI");
    std::fs::create_dir(&alternative).unwrap();
    let cli = alternative.join("claude.exe");
    std::fs::copy(bin.join("claude.exe"), &cli).unwrap();
    s.click(Role::MenuItem, "Choose executable");
    s.pick(vec![cli]);
    s.wait("selected CLI", |tree| tree.nodes.iter().any(|n| n.name == "Selected executable" && n.help.as_deref().is_some_and(|h| h.contains("custom CLI"))) && tree.nodes.iter().any(|n| n.name.starts_with("Ready · ")));
    s.click(Role::MenuItem, "Choose executable");
    s.pick(vec![shop.0.join("AnthropicClaude/Claude.exe")]);
    s.wait_text("Incompatible CLI");
    s.shot("invalid-override");
    s.click(Role::MenuItem, "Selected executable");
    s.wait("restored CLI", |tree| tree.nodes.iter().any(|n| n.name.starts_with("Ready · ") && n.role == Role::MenuItem));
    s.key(Key::Escape, Mods::NONE);
    if has(&s.tree(), Role::Dialog, "Settings") {
        s.key(Key::Escape, Mods::NONE);
    }
    s.resize(1440, 1200, 1.);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Codex");
    s.wait("only Codex GUI", |t| has(t, Role::MenuItem, "Install Codex") && t.nodes.iter().any(|n| n.name.starts_with("Desktop detected") && n.help.as_deref().is_some_and(|h| h.contains("app-server"))));
    s.click(Role::MenuItem, "Install Codex");
    s.click(Role::MenuItem, "Desktop app · Official website");
    s.shot("codex-desktop");
    s.resize(1800, 1500, 1.25);
    s.shot("codex-desktop-125");
    s.resize(2160, 1800, 1.5);
    s.shot("codex-desktop-150");
    s.click(Role::MenuItem, "Open official website");
    assert_eq!(s.desk.urls, ["https://developers.openai.com/codex/app/"]);
    s.event(Event::Focus(false));
    std::fs::rename(codex_cli, bin.join("codex.exe")).unwrap();
    s.event(Event::Focus(true));
    s.wait("Codex CLI after handoff", |t| t.nodes.iter().any(|n| n.name.starts_with("Ready · ")) && !has(t, Role::MenuItem, "Waiting for installation"));
    s.shot("codex-desktop-plus-cli");
    s.key(Key::Escape, Mods::NONE);
    if has(&s.tree(), Role::Dialog, "Settings") {
        s.key(Key::Escape, Mods::NONE);
    }
    s.resize(1280, 900, 1.);
    s.say(0, "text ready");
    s.answer("ready");
    s.close();
}
