#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;

use melro_gfx::a11y::Role;
use melro_gfx::input::{Key, Mods};
use stage::*;
use std::path::PathBuf;
use std::process::Command;

fn linux(distro: &str, script: &str) -> String {
    let output = Command::new(r"C:\Windows\System32\wsl.exe").args(["-d", distro, "--exec", "bash", "-c", script]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
#[ignore = "needs MELRO_WSL=<distribution>"]
fn mentions_and_links_belong_to_the_linux_folder() {
    let distro = std::env::var("MELRO_WSL").unwrap();
    let home = linux(&distro, "printf %s \"$HOME\"");
    let folder = format!("{home}/melro-mentions/Orchard");
    linux(
        &distro,
        &format!(
            "mkdir -p '{folder}/src/Case' '{folder}/src/case' '{folder}/target' && cd '{folder}' && printf '*.tmp\\n' > .gitignore && printf 'fn linux() {{}}\\n' > src/main.rs && touch 'src/Case/one.rs' 'src/case/one.rs' 'src/Мой файл.rs' src/skip.tmp target/built.rs"
        ),
    );
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.0);
    s.click(Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
    s.wait("the WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    let project = s.in_pane(0, Role::Button, "Project");
    s.hit(project.bounds);
    let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&distro)).unwrap().bounds;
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
    s.click(Role::MenuItem, "Preview");
    s.wait_text("fn linux() {}");
    s.shot("wsl-preview");
    s.key(Key::Escape, Mods::NONE);
    s.close();
    linux(&distro, "rm -r \"$HOME/melro-mentions\"");
}
