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
fn connect_an_existing_worktree_and_discuss_changes_in_the_original_chat() {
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
    shop.use_provider_defaults();
    {
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let mut settings = db.snapshot().unwrap().wait().unwrap().settings;
        settings.git_turns = true;
        db.save_settings(settings).unwrap().wait().unwrap();
    }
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
    let file = root.join("src/main.rs");
    std::fs::write(&file, "fn main() { run(); }\n").unwrap();
    git(&root, &["add", "src/main.rs"]);
    std::fs::write(&file, "fn main() {\n    run();\n}\n").unwrap();
    let badge = "Orchard · Git changes +3 −1";
    s.wait("sidebar Git summary with both kinds of change", |t| nodes(t, Role::Button).iter().any(|n| n.name == badge && n.help.as_deref().is_some_and(|text| text.contains("Staged 1 · unstaged 1") && text.contains("HEAD "))));
    let changes = center(s.node(Role::Button, badge).bounds);
    s.move_to(changes);
    s.shot("sidebar-git");
    s.click(Role::Button, badge);
    s.wait("staging status on a modified file", |tree| nodes(tree, Role::MenuItem).iter().any(|n| n.name == "src/main.rs" && shows(n, "Staged and unstaged")));
    s.shot("sidebar-git-details");
    s.click(Role::MenuItem, "src/main.rs");
    s.wait("patch opened directly from the sidebar", |t| has(t, Role::MenuItem, "run();"));
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Keep this draft"));
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "/diff");
    s.click(Role::MenuItem, "Discuss a line");
    s.wait("diff files", |t| has(t, Role::MenuItem, "src/main.rs"));
    s.click(Role::MenuItem, "src/main.rs");
    s.wait("changed lines", |t| has(t, Role::MenuItem, "run();"));
    s.shot("git-diff-lines");
    s.click(Role::MenuItem, "run();");
    std::fs::write(&file, "use app::run;\nfn main() {\n    run();\n}\n").unwrap();
    s.click(Role::MenuItem, "Add and continue");
    s.wait_text("File or HEAD changed");
    s.shot("git-diff-stale");
    s.click(Role::MenuItem, "Reload changes");
    s.wait("reloaded files", |t| has(t, Role::MenuItem, "src/main.rs"));
    s.click(Role::MenuItem, "src/main.rs");
    s.wait("reloaded lines", |t| has(t, Role::MenuItem, "run();"));
    s.click(Role::MenuItem, "run();");
    s.shot("git-diff-confirm");
    s.resize(360, 480, 1.);
    s.shot("git-diff-narrow");
    s.click(Role::MenuItem, "Add and continue");
    s.wait_text("Draft quotes · 1/8");
    s.shot("git-diff-continue");
    s.click(Role::MenuItem, "use app::run;");
    s.click(Role::MenuItem, "Add and continue");
    s.wait_text("Draft quotes · 2/8");
    std::fs::write(root.join("notes.txt"), "review note\n").unwrap();
    s.click(Role::MenuItem, "Back to files");
    s.wait("second file", |t| has(t, Role::MenuItem, "notes.txt"));
    s.click(Role::MenuItem, "notes.txt");
    s.wait("another file in same review", |t| has(t, Role::MenuItem, "review note"));
    s.click(Role::MenuItem, "review note");
    s.click(Role::MenuItem, "Add to draft");
    s.resize(1280, 800, 1.);
    s.wait("last quote in draft", |t| nodes(t, Role::Edit).iter().any(|node| shows(node, "review note")));
    let draft = s.node(Role::Edit, "Write").value.unwrap();
    assert!(draft.contains("src/main.rs") && draft.contains("After · 3") && draft.contains("notes.txt"));
    assert_eq!(draft.matches("HEAD ").count(), 3);
    assert!(draft.find("run();").unwrap() < draft.find("use app::run;").unwrap());
    assert!(draft.find("use app::run;").unwrap() < draft.find("review note").unwrap());
    assert!(!has(&s.tree(), Role::Button, "Stop"));
    s.shot("git-diff-draft");
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    inspect_earlier_turn(&mut s, &root);
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let project = snapshot.projects.iter().find(|p| p.name == "Orchard").unwrap();
    assert_eq!(project.workspaces.len(), 2);
    assert!(project.workspaces.iter().any(|w| w.root.target.is_local() && Path::new(w.root.path.as_ref()) == other));
}

fn inspect_earlier_turn(s: &mut Stage, root: &Path) {
    s.say(0, "text First answer");
    s.answer("First answer");
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "first turn"]);
    std::fs::write(root.join("notes.txt"), "review note\nmanual change\n").unwrap();
    s.wait("dirty start of second turn", |t| has(t, Role::Button, "Orchard · Git changes +1 −0"));
    s.say(0, "text Second answer");
    s.answer("Second answer");
    git(root, &["commit", "-am", "second turn"]);
    std::fs::write(root.join("third.txt"), "third\nlast\n").unwrap();
    s.wait("next turn", |t| has(t, Role::Button, "Orchard · Git changes +2 −0"));
    s.say(0, "text Third answer");
    s.answer("Third answer");
    git(root, &["add", "third.txt"]);
    git(root, &["commit", "-m", "third turn"]);
    let index = std::fs::read(root.join(".git/index")).unwrap();
    let tree = s.tree();
    let response = nodes(&tree, Role::Text).into_iter().find(|n| n.name == "Second answer").unwrap().bounds;
    let inside = (response.x + 10., response.y + response.h / 2.);
    s.press(inside, MouseButton::Right);
    s.release(inside, MouseButton::Right);
    s.click(Role::MenuItem, "Changes since turn start");
    let list = s.wait("historical comparison", |t| has(t, Role::MenuItem, "third.txt"));
    assert!(has(&list, Role::MenuItem, "notes.txt"));
    assert!(!has(&list, Role::MenuItem, "src/main.rs"));
    s.wait_text("worktree was dirty");
    s.shot("git-turn-files");
    s.click(Role::MenuItem, "notes.txt");
    s.wait_text("manual change");
    s.resize(410, 620, 1.);
    s.shot("git-turn-read-only");
    s.key(Key::Escape, Mods::NONE);
    assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(std::fs::read_to_string(root.join("notes.txt")).unwrap(), "review note\nmanual change\n");
}
