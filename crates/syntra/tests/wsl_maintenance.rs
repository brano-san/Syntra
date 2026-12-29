#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[path = "stage/wsl.rs"]
mod wsl;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
#[ignore = "requires the isolated WSL stage with test providers and SYNTRA_HOSTD"]
fn checks_a_selected_wsl_installation_without_polluting_the_local_version() {
    let remote = wsl::Project::new("Orchard", "");
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 930, 1.);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    s.click(Role::Button, "Project ·");
    let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds;
    s.hit(entry);
    s.select(0, "Codex");
    s.say(0, "text ready");
    s.answer("ready");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Check availability in");
    s.click(Role::MenuItem, &remote.distro);
    s.click(Role::MenuItem, "Codex");
    let name = "Codex · CLI version";
    s.click(Role::MenuItem, name);
    s.wait("version in the selected environment", |t| t.nodes.iter().any(|n| n.name == name && n.help.as_ref().is_some_and(|h| h.contains(&remote.distro) && h.contains("0.177.4"))));
    s.shot("applications-wsl");
    s.click(Role::MenuItem, "Check availability in");
    s.click(Role::MenuItem, "Local");
    let row = s.node(Role::MenuItem, name);
    assert!(!row.help.unwrap().contains(&remote.distro));
    let processes = remote.processes(false);
    s.close();
    remote.check_exit(&processes);
}
