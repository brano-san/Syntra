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
fn four_panes_two_providers_two_hosts() {
    let distro = std::env::var("MELRO_WSL").unwrap();
    let home = linux(&distro, "printf %s \"$HOME\"");
    let folder = format!("{home}/melro-matrix/Orchard");
    linux(&distro, &format!("mkdir -p '{folder}/src' && printf 'fn main() {{ linux }}' > '{folder}/src/main.rs'"));
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.0);
    s.click(Role::Button, "Settings");
    s.wait("the distribution", |t| t.nodes.iter().any(|n| shows(n, &distro)));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
    s.wait("the WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    s.ctrl('\\');
    s.ctrl('\\');
    s.ctrl('\\');
    assert_eq!(nodes(&s.tree(), Role::TabList).len(), 4);
    for (pane, provider, host) in [(0, "Claude", "Local"), (1, "Codex", "Local"), (2, "Claude", distro.as_str()), (3, "Codex", distro.as_str())] {
        let project = s.in_pane(pane, Role::Button, "Project");
        s.hit(project.bounds);
        s.shot("matrix-menu");
        let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(host)).unwrap().bounds;
        s.hit(entry);
        s.select(pane, provider);
        s.say(pane, &format!("text answer {provider} {host}"));
    }
    for host in ["Local", distro.as_str()] {
        for provider in ["Claude", "Codex"] {
            s.answer(&format!("answer {provider} {host}"));
        }
    }
    s.shot("matrix-answers");
    println!("{}", linux(&distro, "ps -eo pid,ppid,args | grep -E 'melro-host|\\.local/bin/(claude|codex)' | grep -v grep"));
    for pane in 0..4 {
        s.say(pane, "slow 2");
    }
    s.wait("all four stream", |t| count(t, Role::Button, "Stop") == 4);
    s.shot("matrix-streams");
    s.wait("all four finish", |t| count(t, Role::Button, "Stop") == 0);
    for pane in 0..4 {
        s.say(pane, "approve");
        s.wait("approval", |t| has(t, Role::Button, "Allow once"));
        s.click(Role::Button, "Allow once");
        s.wait("approved", |t| count(t, Role::Text, "approved") == pane + 1 && count(t, Role::Button, "Stop") == 0);
    }
    s.shot("matrix-approved");
    s.key(Key::Escape, Mods::NONE);
    println!("{}", describe(&s.tree()));
    s.close();
    let left = linux(&distro, "for i in $(seq 50); do n=$(pgrep -fc '\\.local/bin/(claude|codex)|melro-hostd'); [ \"$n\" -le 1 ] && break; sleep 0.1; done; ps -eo pid,args | grep -E 'melro-host|\\.local/bin/(claude|codex)' | grep -v -E 'grep|bash'");
    linux(&distro, "rm -r \"$HOME/melro-matrix\"");
    assert_eq!(left, "", "processes left in WSL");
}
