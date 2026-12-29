#![cfg(windows)]
#![allow(clippy::unwrap_used)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn missing_claude_offers_local_installers_and_switches_to_ready_codex() {
    let shop = Workshop::new();
    let bin = shop.0.join(".local/bin");
    std::fs::remove_file(bin.join("claude.exe")).unwrap();
    for tool in ["node.exe", "npm.cmd", "winget.exe"] {
        std::fs::write(bin.join(tool), []).unwrap();
    }
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    s.click(Role::MenuItem, "Check installation");
    s.wait("missing Claude and ready Codex", |tree| tree.nodes.iter().any(|n| n.name == "Local computer" && n.help.as_deref().is_some_and(|text| text.contains("Not found") && text.contains("Codex · Ready"))));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "CLI not found");
    s.shot("cli-setup");
    let command = "npm install -g @anthropic-ai/claude-code@latest";
    s.click(Role::MenuItem, command);
    assert_eq!(s.desk.clipboard.as_deref(), Some(command));
    s.resize(450, 640, 1.25);
    s.shot("cli-setup-narrow");
    s.resize(1280, 800, 1.);
    s.click(Role::MenuItem, "Execution environments");
    s.node(Role::MenuItem, "winget install --id Anthropic.ClaudeCode -e");
    s.shot("cli-environment");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "CLI not found");
    s.click(Role::MenuItem, "Switch to Codex");
    s.node(Role::Button, "Model · Codex");
    s.close();
}
