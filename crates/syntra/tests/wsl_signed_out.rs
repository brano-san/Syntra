#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;

use syntra_gfx::a11y::{Role, Tree};
use stage::*;
use std::time::{Duration, Instant};

fn settings(s: &mut Stage, ready: impl Fn(&Tree) -> bool) -> Tree {
    let end = Instant::now() + PATIENCE;
    loop {
        s.step(Duration::from_millis(20));
        let tree = s.tree();
        if ready(&tree) {
            return tree;
        }
        if let Some(menu) = tree.nodes.iter().find(|n| matches!(n.role, Role::Menu | Role::Dialog)) {
            s.wheel(menu.bounds, -12.);
        }
        if Instant::now() > end {
            s.shot("wsl-setup-timeout");
            panic!("WSL setup did not reach the expected state");
        }
    }
}

#[test]
#[ignore = "needs SYNTRA_WSL=<distribution> and real signed-out programs there"]
fn real_programs_without_an_account_explain_the_next_step() {
    let distro = std::env::var("SYNTRA_WSL").unwrap();
    let _shop = Workshop::new();
    let mut s = Stage::open(false, 1366, 768, 1.0);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    let check = |tree: &Tree| tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name == "Check installation" && shows(n, &distro)).map(|n| n.bounds);
    let initial = settings(&mut s, |tree| check(tree).is_some());
    s.hit(check(&initial).unwrap());
    let details = |tree: &Tree| tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name.contains(&distro) && n.value.as_deref() == Some("How to sign in")).map(|n| n.bounds);
    let collapsed = settings(&mut s, |tree| details(tree).is_some());
    s.hit(details(&collapsed).unwrap());
    let commands = ["claude auth login", "codex login"];
    let signed_out = |tree: &Tree| commands.iter().all(|command| tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name == *command && n.value.as_deref() == Some("Copy for PowerShell")));
    settings(&mut s, signed_out);
    s.shot("wsl-sign-in");
    for command in commands {
        let result = s.tree();
        let n = result.nodes.iter().find(|n| n.name == command && n.value.as_deref() == Some("Copy for PowerShell")).unwrap();
        let line = n.help.as_deref().unwrap();
        assert!(line.starts_with(&format!("wsl.exe -d '{}' -u '", distro.replace('\'', "''"))));
        assert!(line.contains("' --exec '/"));
        assert!(line.ends_with(if command == commands[0] { "' auth login" } else { "' login" }));
        s.hit(n.bounds);
        assert_eq!(s.desk.clipboard.as_deref(), Some(line));
    }
    let refresh = |tree: &Tree| tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name == "Check sign-in" && shows(n, &distro)).map(|n| n.bounds);
    let result = settings(&mut s, |tree| refresh(tree).is_some());
    s.hit(refresh(&result).unwrap());
    settings(&mut s, signed_out);
    assert_eq!(nodes(&s.tree(), Role::TreeItem).len(), 0);
    s.close();
}
