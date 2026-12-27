#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git").current_dir(root).args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Syntra", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn connect_an_existing_worktree_and_keep_the_original_chat_in_place() {
    let git_dir = std::env::split_paths(&std::env::var_os("PATH").unwrap()).find(|dir| dir.is_absolute() && dir.join(format!("git{}", std::env::consts::EXE_SUFFIX)).is_file()).unwrap();
    let shop = Workshop::new();
    let path = std::env::join_paths([shop.0.join(".local/bin"), git_dir]).unwrap();
    // SAFETY: This binary runs one test and prepares its isolated environment before the shell starts.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", shop.0.join("gitconfig"));
    }
    let root = shop.0.join("Orchard");
    let other = shop.0.join("Orchard review");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    git(&root, &["init", "-b", "main"]);
    git(&root, &["add", "src/main.rs"]);
    git(&root, &["commit", "-m", "fixture"]);
    git(&root, &["worktree", "add", "-b", "review", other.to_str().unwrap()]);
    std::fs::write(other.join("src/main.rs"), "pending edits\n").unwrap();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.text("Keep this draft");
    let project = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(project, MouseButton::Right);
    s.release(project, MouseButton::Right);
    s.click(Role::MenuItem, "Git worktrees");
    s.wait("existing worktree", |tree| has(tree, Role::MenuItem, "Orchard review"));
    s.shot("git-worktrees");
    s.click(Role::MenuItem, "Orchard review");
    s.shot("git-worktree-confirm");
    s.click(Role::MenuItem, "Connect existing worktree");
    s.wait_text("Connected");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Keep this draft"));
    s.press(project, MouseButton::Right);
    s.release(project, MouseButton::Right);
    s.wait("both folders in the project menu", |t| has(t, Role::MenuItem, "New chat · Orchard review"));
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(std::fs::read_to_string(other.join("src/main.rs")).unwrap(), "pending edits\n");
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let project = snapshot.projects.iter().find(|p| p.name == "Orchard").unwrap();
    assert_eq!(project.workspaces.len(), 2);
    assert!(project.workspaces.iter().any(|w| w.root.target.is_local() && Path::new(w.root.path.as_ref()) == other));
}
