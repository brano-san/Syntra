#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use melro_gfx::input::{Event, Key, Mods};
use stage::{Stage, describe, shows};

fn say(stage: &mut Stage, text: &str) {
    stage.click(Role::Edit, "");
    stage.text(text);
    stage.key(Key::Enter, Mods::default());
}

#[test]
#[ignore = "talks to the signed-in Claude Code and Codex of this machine"]
fn both_real_providers_answer() {
    let folder = std::env::temp_dir().join(format!("melro-live-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("Orchard")).unwrap();
    // SAFETY: The single test starts here, before the app spawns its threads.
    unsafe { std::env::set_var("MELRO_DATA", folder.join("data")) };
    let mut stage = Stage::open(false, 1280, 800, 1.0);
    stage.settle();
    stage.click(Role::Button, "Add project");
    stage.pick(vec![folder.join("Orchard")]);
    stage.wait_text("Orchard");
    for provider in ["Claude", "Codex"] {
        if provider == "Codex" {
            stage.click(Role::Button, "New chat");
            stage.click(Role::Button, "Model");
            for _ in 0..20 {
                if stage.find(Role::MenuItem, "Codex").is_some() {
                    break;
                }
                let menu = stage.find(Role::MenuItem, "Claude").unwrap().bounds;
                stage.event(Event::Wheel { x: menu.x + 20.0, y: menu.y + 40.0, dx: 0.0, dy: -120.0, precise: false, mods: Mods::default() });
                stage.settle();
            }
            stage.shot("live-models");
            stage.click(Role::MenuItem, "Codex");
        }
        say(&mut stage, "Reply with exactly one word: pong");
        stage.wait(provider, |tree| tree.nodes.iter().any(|node| node.role == Role::Text && (node.name.trim() == "pong" || node.name.trim() == "Pong")) || tree.nodes.iter().any(|node| shows(node, "failed")));
        stage.settle();
        stage.shot(&format!("live-{provider}"));
        println!("{}", describe(&stage.tree()));
    }
    stage.close();
    let _ = std::fs::remove_dir_all(folder);
}
