#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::{Role, Tree};
use melro_gfx::input::{Key, Mods};
use stage::*;
use std::time::{Duration, Instant};

fn until(s: &mut Stage, what: &str, limit: Duration, mut done: impl FnMut(&Tree) -> bool) {
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(30));
        let tree = s.tree();
        if done(&tree) {
            println!("{what}: {:.1} s", start.elapsed().as_secs_f32());
            return;
        }
        if let Some(allow) = tree.nodes.iter().find(|n| n.role == Role::Button && n.name == "Allow once") {
            println!("{what}: approval shown after {:.1} s", start.elapsed().as_secs_f32());
            s.shot(&format!("work-approval-{}", what.replace(' ', "-")));
            let bounds = allow.bounds;
            s.hit(bounds);
            s.settle();
        }
        assert!(start.elapsed() < limit, "timed out: {what}\n{}", describe(&tree));
    }
}

fn working(tree: &Tree) -> bool {
    has(tree, Role::Button, "Stop")
}

#[test]
#[ignore = "spends a few small turns of the signed-in Claude Code and Codex"]
fn real_providers_edit_stop_and_resume() {
    let root = std::env::temp_dir().join(format!("melro-live-work-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Orchard")).unwrap();
    // SAFETY: The single test starts here, before the app spawns its threads.
    unsafe {
        std::env::set_var("MELRO_DATA", root.join("data"));
        std::env::set_var("MELRO_HOST", env!("CARGO_BIN_EXE_melro"));
    }
    let minute = Duration::from_secs(90);
    let mut s = Stage::open(false, 1600, 900, 1.0);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.click(Role::Button, "Add project");
    s.pick(vec![root.join("Orchard")]);
    s.wait("project", |t| has(t, Role::Button, "Orchard"));
    for provider in ["Claude", "Codex"] {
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
        let file = format!("{}.txt", provider.to_lowercase());
        s.say(0, &format!("Create the file {file} in the current folder with the single word apple, using your file editing tool. Then reply with exactly: saved"));
        until(&mut s, &format!("{provider} edit"), minute, |t| t.nodes.iter().any(|n| n.role == Role::Text && n.name.trim().trim_end_matches('.').eq_ignore_ascii_case("saved")) && !working(t));
        assert_eq!(std::fs::read_to_string(root.join("Orchard").join(&file)).unwrap().trim(), "apple");
        s.shot(&format!("work-{provider}-edited"));
        s.say(0, "Count from 1 to 300, one number per line, without tools.");
        until(&mut s, &format!("{provider} count"), minute, |t| t.nodes.iter().any(|n| n.role == Role::Text && n.name.contains("12")) && working(t));
        s.click(Role::Button, "Stop");
        until(&mut s, &format!("{provider} stopped"), minute, |t| !working(t));
        s.shot(&format!("work-{provider}-stopped"));
        println!("{}", describe(&s.tree()));
    }
    s = s.restart(false, 1.0);
    s.settle();
    s.shot("work-restored");
    println!("{}", describe(&s.tree()));
    for provider in ["claude", "codex"] {
        let tree = s.tree();
        let tab = nodes(&tree, Role::TreeItem).into_iter().find(|n| n.name.contains(&format!("{provider}.txt"))).unwrap().bounds;
        s.hit(tab);
        s.settle();
        let question = "Which file did you create in this chat? Reply with only its name.";
        s.say(0, question);
        until(&mut s, &format!("{provider} resume"), minute, |t| {
            let after = t.nodes.iter().skip_while(|n| n.role != Role::Text || n.name != question).skip(1);
            !working(t) && after.filter(|n| n.role == Role::Text).any(|n| n.name.trim().trim_matches('`') == format!("{provider}.txt"))
        });
        s.shot(&format!("work-{provider}-resumed"));
    }
    s.key(Key::Escape, Mods::NONE);
    s.close();
    std::fs::remove_dir_all(root).unwrap();
}
