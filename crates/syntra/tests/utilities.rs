#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn commands_run_in_the_current_host_without_a_chat_turn() {
    let shop = Workshop::new();
    let home = shop.0.join("fixture-codex");
    std::fs::create_dir_all(home.join("prompts")).unwrap();
    std::fs::write(home.join("prompts/fixture.md"), "Read $1 in $WORK").unwrap();
    // SAFETY: This test configures its isolated provider home before launching the application.
    unsafe { std::env::set_var("CODEX_HOME", &home) }
    let mut s = shop.start(false, 1280, 850, 1.);
    s.select(0, "Codex");
    s.wait("Codex usage profile", |t| nodes(t, Role::Button).iter().any(|e| e.name.contains("Usage limits") && e.value.as_ref().is_some_and(|s| s.contains("Source Codex"))));
    s.say(0, "/cloud-environment test-env");
    s.click(Role::MenuItem, "Set environment");
    s.say(0, "/cloud Check fixture");
    s.shot("cloud-confirm");
    s.click(Role::MenuItem, "Run in cloud");
    s.wait_text("Cloud fixture answer");
    s.shot("cloud-answer");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/daemon");
    s.wait_text("fixture-1");
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "/worktree");
    s.shot("tree");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "/prompts:");
    s.wait_text("/prompts:fixture");
    s.click(Role::MenuItem, "/prompts:fixture");
    s.text("\"file one\" WORK=workspace");
    s.key(Key::Enter, Mods::NONE);
    s.wait("expanded draft", |t| nodes(t, Role::Edit).iter().any(|e| e.value.as_deref() == Some("Read file one in workspace")));
    s.shot("prompt");
    s.close();
}
