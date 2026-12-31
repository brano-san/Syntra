#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::{Role, Tree};
use stage::*;
use std::time::{Duration, Instant};

fn labels(tree: &Tree) -> Vec<String> {
    tree.nodes.iter().filter(|n| n.role == Role::Button && (n.name.contains("agent") || n.name.contains("task"))).map(|n| format!("{} | {:?}", n.name, n.help)).collect()
}

#[test]
#[ignore = "spends one small turn of the signed-in Claude Code and Codex"]
fn real_agents_and_background_tasks_are_counted() {
    let root = std::env::temp_dir().join(format!("melro-live-workers-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Orchard")).unwrap();
    // SAFETY: The single test starts here, before the app spawns its threads.
    unsafe {
        std::env::set_var("MELRO_DATA", root.join("data"));
        std::env::set_var("MELRO_HOST", env!("CARGO_BIN_EXE_melro"));
    }
    let mut s = Stage::open(false, 1600, 900, 1.0);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.click(Role::Button, "Add project");
    s.pick(vec![root.join("Orchard")]);
    s.wait("project", |t| has(t, Role::Button, "Orchard"));
    let prompts = [
        ("Claude", "First run the shell command `sleep 25` in the background with run_in_background. Then start one subagent whose whole job is to run `sleep 10` in the foreground and reply ok, in the background if you can. Then reply: started"),
        ("Codex", "Spawn one sub-agent whose whole job is to reply ok. Also start the shell command `ping -n 20 127.0.0.1` and leave it running in the background without waiting for it. Then reply: started"),
    ];
    for (provider, prompt) in prompts {
        if provider == "Codex" {
            s.click(Role::Button, "New chat");
            s.settle();
            let model = s.node(Role::Button, "Model ·").bounds;
            s.hit(model);
            for _ in 0..20 {
                if s.find(Role::MenuItem, "Codex").is_some() {
                    break;
                }
                let menu = s.node(Role::MenuItem, "Claude").bounds;
                s.wheel(menu, -120.0);
            }
            s.click(Role::MenuItem, "Codex");
        }
        s.say(0, prompt);
        let start = Instant::now();
        let mut last = Vec::new();
        let mut opened = false;
        while start.elapsed() < Duration::from_secs(75) {
            s.step(Duration::from_millis(50));
            let tree = s.tree();
            let now = labels(&tree);
            if now != last {
                println!("{provider} {:.1} s {now:?}", start.elapsed().as_secs_f32());
                last.clone_from(&now);
                if !now.is_empty() && !opened && now.iter().any(|label| label.contains("agent")) {
                    opened = true;
                    let button = tree.nodes.iter().find(|n| n.role == Role::Button && n.name.contains("agent")).unwrap().bounds;
                    s.hit(button);
                    s.settle();
                    s.shot(&format!("workers-{provider}"));
                    println!("{}", describe(&s.tree()).lines().filter(|l| l.contains("MenuItem") || l.contains("Heading")).collect::<Vec<_>>().join("\n"));
                    s.key(melro_gfx::input::Key::Escape, melro_gfx::input::Mods::NONE);
                }
            }
            if let Some(allow) = tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Allow once") {
                let bounds = allow.bounds;
                s.hit(bounds);
                s.settle();
            }
            if start.elapsed() > Duration::from_secs(25) && now.is_empty() && !has(&tree, Role::Button, "Stop") {
                break;
            }
        }
        s.shot(&format!("workers-{provider}-end"));
        println!("{}", describe(&s.tree()));
    }
    s.close();
    std::fs::remove_dir_all(root).unwrap();
}
