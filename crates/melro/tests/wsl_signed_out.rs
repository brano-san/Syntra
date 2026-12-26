#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;

use melro_gfx::a11y::Role;
use melro_gfx::input::{Key, Mods};
use stage::*;
use std::path::PathBuf;

#[test]
#[ignore = "needs MELRO_WSL=<distribution> and real signed-out programs there"]
fn real_programs_without_an_account_explain_the_next_step() {
    let distro = std::env::var("MELRO_WSL").unwrap();
    let folder = std::env::var("MELRO_WSL_FOLDER").unwrap();
    let shop = Workshop::new();
    let mut s = Stage::open(false, 1920, 1080, 1.0);
    let _ = &shop;
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.click(Role::Button, "Settings");
    s.wait("the distribution", |t| t.nodes.iter().any(|n| shows(n, &distro)));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
    s.wait_text("Meadow");
    s.pair();
    s.say(0, "Reply with exactly one word: pong");
    s.say(1, "Reply with exactly one word: pong");
    s.wait("sign-in help for both WSL providers", |tree| ["claude auth login", "codex login"].iter().all(|command| tree.nodes.iter().any(|node| shows(node, command))));
    s.shot("signed-out");
    s.click(Role::Button, "Settings");
    s.settle();
    s.shot("signed-out-settings");
    s.close();
}
