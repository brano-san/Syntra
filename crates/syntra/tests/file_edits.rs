#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use std::fs;
use std::process::Command;

fn verify(s: &mut Stage, name: &str) {
    s.click(Role::MenuItem, "sample.txt");
    s.wait("verified file", |t| has(t, Role::MenuItem, "Accept edits") && has(t, Role::Text, "-beta") && has(t, Role::Text, "+gamma"));
    s.shot(name);
}

#[test]
fn verify_cancel_reject_and_accept_edits_across_both_providers() {
    let git_dir = std::env::split_paths(&std::env::var_os("PATH").unwrap()).find(|dir| dir.is_absolute() && dir.join(format!("git{}", std::env::consts::EXE_SUFFIX)).is_file()).unwrap();
    let shop = Workshop::new();
    let path = std::env::join_paths([shop.0.join(".local/bin"), git_dir]).unwrap();
    // SAFETY: This test configures its isolated process before starting the shell.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", shop.0.join("gitconfig"));
    }
    let root = shop.0.join("Orchard");
    let file = root.join("sample.txt");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(&file, "alpha\nbeta\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    for args in [&["init", "-b", "main"][..], &["add", "."], &["commit", "-m", "fixture"]] {
        let output = Command::new("git").current_dir(&root).args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Syntra", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
    }
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.pair();
    for (index, answer) in [(0, "done"), (1, "edited")] {
        s.say(index, "/diff");
        s.wait("initial Git snapshot", |tree| has(tree, Role::Heading, "Folder · 0 files"));
        s.key(Key::Escape, Mods::NONE);
        s.say(index, "edit");
        s.answer(answer);
        fs::write(&file, "alpha\ngamma\n").unwrap();
        s.say(index, "/diff");
        s.wait("last turn", |tree| has(tree, Role::MenuItem, "Review file edits"));
        s.click(Role::MenuItem, "Review file edits");
        s.shot("edit-files");
        verify(&mut s, "edit-preview");
        if index == 0 {
            s.click(Role::MenuItem, "Reject edits");
            s.shot("edit-confirm");
            s.key(Key::Enter, Mods::NONE);
            assert!(has(&s.tree(), Role::MenuItem, "Accept edits"));
            assert_eq!(fs::read_to_string(&file).unwrap(), "alpha\ngamma\n");
            s.click(Role::MenuItem, "Reject edits");
            fs::write(&file, "manual\ngamma\n").unwrap();
            s.click(Role::MenuItem, "Confirm rejection");
            s.wait("conflict", |tree| has(tree, Role::Heading, "Conflict"));
            s.shot("edit-conflict");
            assert_eq!(fs::read_to_string(&file).unwrap(), "manual\ngamma\n");
            fs::write(&file, "alpha\ngamma\n").unwrap();
            s.click(Role::MenuItem, "Back to files");
            verify(&mut s, "edit-fresh");
            s.click(Role::MenuItem, "Reject edits");
            s.click(Role::MenuItem, "Confirm rejection");
            s.wait("rejected", |tree| has(tree, Role::Heading, "Edits rejected"));
            assert_eq!(fs::read_to_string(&file).unwrap(), "alpha\nbeta\n");
        } else {
            s.resize(360, 480, 1.);
            s.shot("edit-narrow");
            s.resize(1280, 800, 1.);
            s.click(Role::MenuItem, "Accept edits");
            s.wait("accepted", |tree| has(tree, Role::Heading, "Edits accepted"));
            assert_eq!(fs::read_to_string(&file).unwrap(), "alpha\ngamma\n");
        }
        s.click(Role::MenuItem, "Back to files");
        s.wait("already reviewed", |tree| has(tree, Role::Text, "sample.txt") && !has(tree, Role::MenuItem, "sample.txt"));
        s.shot(if index == 0 { "edit-rejected" } else { "edit-accepted" });
        s.key(Key::Escape, Mods::NONE);
    }
    s.close();
}
