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
#[ignore = "needs MELRO_WSL=<distribution> with the Linux fakes installed as claude and codex in ~/.local/bin"]
fn a_lost_wsl_host_leaves_local_work_alone_and_reconnects_by_hand() {
    let distro = std::env::var("MELRO_WSL").unwrap();
    let home = linux(&distro, "printf %s \"$HOME\"");
    let folder = format!("{home}/melro-lost/Meadow");
    linux(&distro, &format!("mkdir -p '{folder}'"));
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 900, 1.0);
    s.click(Role::Button, "Settings");
    s.wait("the distribution", |t| t.nodes.iter().any(|n| shows(n, &distro)));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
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
    linux(&distro, "pkill -KILL -f 'melro-hostd serve'");
    s.wait("only the WSL chat stops", |t| count(t, Role::Button, "Stop") == 1 && t.nodes.iter().any(|n| n.name.contains("Reconnect")));
    s.shot("lost");
    println!("{}", describe(&s.tree()));
    s.wait("the local answer ends", |t| count(t, Role::Button, "Stop") == 0);
    let left = linux(&distro, "sleep 1; pgrep -af '\\.local/bin/(claude|codex)' | grep -v -E 'bash|pgrep'");
    assert_eq!(left, "", "providers outlived their host");
    s.say(1, "text again");
    s.wait("the answer after the loss", |t| t.nodes.iter().any(|n| n.role == Role::Text && n.name == "again"));
    s.shot("lost-recovered");
    s.close();
    linux(&distro, "rm -r \"$HOME/melro-lost\"");
}
