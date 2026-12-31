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
    for tool in ["node.exe", "npm.cmd"] {
        std::fs::write(bin.join(tool), []).unwrap();
    }
    let apps = shop.0.join("Microsoft/WindowsApps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("winget.exe"), []).unwrap();
    {
        let data = shop.0.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let store = syntra_store::Store::open(data.join("syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.npm_repairs.push(syntra_core::maintenance::NpmRepair { provider: syntra_core::event::ProviderKind::Claude, target: syntra_core::target::Target::Local, prefix: r"C:\CLI Tools".into(), version: "2.1.0".into() });
        store.save_settings(settings).unwrap().wait().unwrap();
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
    let repair = r"npm install -g @anthropic-ai/claude-code@2.1.0 --prefix 'C:\CLI Tools'";
    s.click(Role::MenuItem, repair);
    assert_eq!(s.desk.clipboard.as_deref(), Some(repair));
    s.resize(450, 640, 1.25);
    s.shot("cli-setup-narrow");
    s.resize(1280, 800, 1.);
    s.click(Role::MenuItem, "Execution environments");
    s.node(Role::MenuItem, "winget install --id Anthropic.ClaudeCode -e");
    s.shot("cli-environment");
    s.desk.clipboard = None;
    s.click(Role::MenuItem, repair);
    assert_eq!(s.desk.clipboard.as_deref(), Some(repair));
    s.click(Role::MenuItem, "Check installation");
    s.wait("recheck complete with repair still available", |tree| tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name.contains("Check installation")) && tree.nodes.iter().any(|n| n.name.contains(repair)));
    s.key(Key::Escape, Mods::NONE);
    s.wait("missing Claude after the recheck", |tree| has(tree, Role::Button, "CLI not found"));
    s.click(Role::Button, "CLI not found");
    s.wait("ready Codex after the recheck", |tree| has(tree, Role::MenuItem, "Switch to Codex"));
    s.click(Role::MenuItem, "Switch to Codex");
    s.node(Role::Button, "Model · Codex");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.wait("installers inspected", |tree| has(tree, Role::MenuItem, "CLI version"));
    s.click(Role::MenuItem, "CLI version");
    s.wait("missing after npm interruption", |tree| tree.nodes.iter().any(|n| n.name.contains("CLI version") && n.help.as_deref().is_some_and(|text| text.contains("CLI not found"))));
    s.shot("cli-repair");
    s.click(Role::MenuItem, repair);
    assert_eq!(s.desk.clipboard.as_deref(), Some(repair));
    s.resize(450, 640, 1.25);
    s.shot("cli-repair-narrow");
    s.close();
}
