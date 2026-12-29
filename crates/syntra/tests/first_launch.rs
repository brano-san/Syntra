#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

const DRAFT: &str = "Explain the build";

#[test]
fn first_launch_without_programs_or_a_folder_keeps_the_draft_and_offers_setup() {
    let shop = Workshop::new();
    std::fs::remove_dir_all(shop.0.join(".local")).unwrap();
    #[cfg(windows)]
    // SAFETY: Each integration binary runs one test and configures its environment before starting the shell.
    unsafe {
        std::env::set_var("LOCALAPPDATA", &shop.0)
    };
    #[cfg(unix)]
    std::fs::write(shop.0.join(".profile"), "PATH=\"$HOME/.local/bin\"\n").unwrap();
    assert!(!shop.0.join("data").exists());
    let mut s = Stage::open(false, 1280, 720, 1.);
    s.wait("editor", |t| has(t, Role::Edit, "Write"));
    s.click(Role::Edit, "Write");
    s.text(DRAFT);
    s.key(Key::Enter, Mods::NONE);
    let tree = s.wait("missing program", |t| has(t, Role::Button, "Claude · Local · CLI not found"));
    assert!(has(&tree, Role::MenuItem, "Add folder") && has(&tree, Role::MenuItem, "Chat without a project"));
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(DRAFT));
    s.shot("first-launch");
    s.click(Role::MenuItem, "Chat without a project");
    s.click(Role::Button, "CLI not found");
    let tree = s.wait_text("Check installation");
    assert!(nodes(&tree, Role::Edit).iter().any(|edit| edit.value.as_deref() == Some(DRAFT)));
    assert!(!has(&tree, Role::Text, DRAFT));
    s.shot("first-launch-setup");
    s.close();
}
