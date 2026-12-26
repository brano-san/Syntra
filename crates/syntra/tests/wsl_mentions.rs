#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[path = "stage/wsl.rs"]
mod wsl;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, MouseButton};
use stage::*;

#[test]
#[ignore = "needs SYNTRA_WSL, SYNTRA_WSL_FAKES, and a private build with SYNTRA_HOSTD pointing to stage/wsl-host.sh"]
fn mentions_and_links_belong_to_the_linux_folder() {
    let remote = wsl::Project::new(
        "Orchard",
        &format!(
            r#"
from pathlib import Path
assert Path.home() == Path.cwd().parent
logs = Path.home() / ".codex/sessions/2026/01/01"
logs.mkdir(parents=True)
(logs / "rollout-2026-01-01T10-00-00-12345678-1000-4000-8000-000000000001.jsonl").write_text({:?})
Path(".gitignore").write_text("*.tmp\n")
for file in ("src/Case/one.rs", "src/case/one.rs", "src/Мой файл.rs", "src/skip.tmp", "target/built.rs"):
    Path(file).parent.mkdir(parents=True, exist_ok=True)
    Path(file).touch()
Path("src/main.rs").write_text("fn linux() {{}}\n")
"#,
            include_str!("../../syntra-providers/fixtures/codex/history.jsonl")
        ),
    );
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.0);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("the WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    let project = s.in_pane(0, Role::Button, "Project");
    s.hit(project.bounds);
    let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds;
    s.hit(entry);
    s.text("@one.rs");
    s.wait("both cases", |t| has(t, Role::ListItem, "src/Case/one.rs") && has(t, Role::ListItem, "src/case/one.rs"));
    s.shot("wsl-mentions");
    s.ctrl('a');
    s.text("@s");
    s.wait("all files", |t| has(t, Role::ListItem, "main.rs"));
    assert!(!has(&s.tree(), Role::ListItem, "skip.tmp") && !has(&s.tree(), Role::ListItem, "built.rs"));
    s.ctrl('a');
    s.text("@Мой");
    s.wait("a name with a space", |t| has(t, Role::ListItem, "Мой файл.rs"));
    s.key(Key::Tab, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("@\"src/Мой файл.rs\" "));
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "text [source](src/main.rs:1)");
    s.wait("the link", |t| has(t, Role::Link, "source") && !has(t, Role::Button, "Stop"));
    s.click(Role::Link, "source");
    s.wait_text("Copy path");
    s.click(Role::MenuItem, "Open at line 1");
    s.wait_text("fn linux() {}");
    s.shot("wsl-preview");
    s.key(Key::Escape, Mods::NONE);
    let point = center(nodes(&s.tree(), Role::TreeItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Import conversations");
    s.click(Role::MenuItem, "Codex");
    s.wait_text("**Hello**");
    s.click(Role::MenuItem, "Select filtered");
    s.shot("wsl-import");
    s.click(Role::MenuItem, "Import selected");
    s.wait_text("1 imported");
    s.key(Key::Escape, Mods::NONE);
    let processes = remote.processes(false);
    s.close();
    remote.check_exit(&processes);
}
