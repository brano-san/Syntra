#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[path = "stage/wsl.rs"]
mod wsl;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use stage::*;

#[test]
#[ignore = "needs SYNTRA_WSL, SYNTRA_WSL_FAKES, and a private build with SYNTRA_HOSTD pointing to stage/wsl-host.sh"]
fn a_lost_wsl_host_leaves_local_work_alone_and_reconnects_by_hand() {
    let remote = wsl::Project::new("Meadow", "");
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.0);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    s.wait("the distribution", |t| t.nodes.iter().any(|n| shows(n, &remote.distro)));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("the WSL project", |t| has(t, Role::TreeItem, "Meadow"));
    s.ctrl('\\');
    for (pane, project) in [(0, "Orchard"), (1, "Meadow")] {
        let button = s.in_pane(pane, Role::Button, "Project").bounds;
        s.hit(button);
        s.click(Role::MenuItem, project);
        s.say(pane, "text ready");
        s.wait("ready", |t| count(t, Role::Text, "ready") == pane + 1 && !has(t, Role::Button, "Stop"));
    }
    s.say(0, "slow 3");
    s.say(1, "slow 20");
    s.wait("both stream", |t| count(t, Role::Button, "Stop") == 2 && t.nodes.iter().filter(|n| n.role == Role::Text && n.name.contains("streaming")).count() == 2);
    let processes = remote.stop_test_host();
    s.wait("only the WSL chat stops", |t| count(t, Role::Button, "Stop") == 1 && t.nodes.iter().any(|n| n.name.contains("Reconnect")));
    s.shot("lost");
    println!("{}", describe(&s.tree()));
    s.wait("the local answer ends", |t| count(t, Role::Button, "Stop") == 0);
    remote.check_exit(&processes);
    s.say(1, "text again");
    s.wait("the answer after the loss", |t| t.nodes.iter().any(|n| n.role == Role::Text && n.name == "again"));
    s.shot("lost-recovered");
    let recovered = remote.processes(false);
    s.close();
    remote.check_exit(&recovered);
}
