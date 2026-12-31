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
fn four_panes_two_providers_two_hosts() {
    let remote = wsl::Project::new("Orchard", "from pathlib import Path\n(Path.home() / '.local/bin/.syntra-lab-verified-user').touch()\nPath('src').mkdir()\nPath('src/main.rs').write_text('fn main() { linux }')");
    let shop = Workshop::new();
    std::fs::write(shop.0.join(".local/bin/.syntra-lab-verified-user"), "").unwrap();
    let distro = &remote.distro;
    let mut s = shop.start(false, 1920, 1080, 1.0);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    s.wait("the distribution", |t| t.nodes.iter().any(|n| shows(n, distro)));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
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
    let processes = remote.processes(true);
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
    s.click(Role::Button, "Usage limits");
    s.wait("one confirmed Codex pool for both hosts", |tree| nodes(tree, Role::Heading).iter().any(|node| node.name.starts_with("Codex ·") && node.name.contains("Local") && node.name.contains(distro)));
    assert_eq!(nodes(&s.tree(), Role::Heading).iter().filter(|n| n.name.starts_with("Codex ·")).count(), 1);
    s.settle();
    s.shot("feedback31-wsl-pool");
    let tree = s.tree();
    let codex = nodes(&tree, Role::Heading).into_iter().find(|n| n.name.starts_with("Codex ·")).unwrap();
    let alias = codex.name.split(" · ").find(|part| part.starts_with('#')).unwrap();
    let pin = format!("Pin {alias}");
    assert_eq!(count(&tree, Role::MenuItem, &pin), 1);
    s.click(Role::MenuItem, &pin);
    s.wait("only the shared Codex quota is pinned", |tree| {
        nodes(tree, Role::MenuItem).iter().filter(|n| n.name.starts_with("Unpin #")).count() == 1
            && count(tree, Role::MenuItem, &format!("Unpin {alias}")) == 1
            && nodes(tree, Role::Heading).iter().any(|n| n.name.starts_with("Codex ·") && n.name.contains(alias) && n.name.contains("Pinned"))
    });
    s.settle();
    s.shot("feedback31-wsl-pinned");
    s.key(Key::Escape, Mods::NONE);
    println!("{}", describe(&s.tree()));
    s.close();
    remote.check_exit(&processes);
}
