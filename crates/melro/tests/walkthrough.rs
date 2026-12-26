#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use melro_gfx::a11y::Role;
use melro_gfx::input::{Key, Mods};
use stage::{Stage, describe, fake_providers};
use std::path::PathBuf;

struct Workshop(PathBuf);

impl Workshop {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("melro-stage-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Orchard/src")).unwrap();
        std::fs::write(folder.join("Orchard/src/main.rs"), "fn main() {}\n").unwrap();
        fake_providers(&folder.join("bin"));
        // SAFETY: The single test starts here, before the app spawns its threads.
        unsafe {
            std::env::set_var("MELRO_DATA", folder.join("data"));
            std::env::set_var("MELRO_HOST", env!("CARGO_BIN_EXE_melro"));
        }
        Self(folder)
    }

    fn project(&self) -> PathBuf {
        self.0.join("Orchard")
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn say(stage: &mut Stage, text: &str) {
    stage.click(Role::Edit, "");
    stage.text(text);
    stage.key(Key::Enter, Mods::default());
}

#[test]
fn a_day_with_both_providers() {
    let shop = Workshop::new();
    let mut stage = Stage::open(false, 1280, 800, 1.0);
    stage.settle();
    stage.click(Role::Button, "Add project");
    stage.pick(vec![shop.project()]);
    stage.wait_text("Orchard");
    stage.shot("02-project");
    say(&mut stage, "text Hello from the orchard");
    stage.wait("the answer", |tree| tree.nodes.iter().any(|node| node.role == Role::Text && node.name == "Hello from the orchard"));
    stage.settle();
    stage.shot("03-answer");
    say(&mut stage, "mixed");
    stage.wait("the table", |tree| tree.nodes.iter().any(|node| node.role == Role::Text && node.name == "Build") && !tree.nodes.iter().any(|node| node.role == Role::Button && node.name == "Stop"));
    stage.settle();
    stage.shot("04-mixed");
    println!("{}", describe(&stage.tree()));
    stage.close();
}
