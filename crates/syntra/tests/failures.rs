#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use std::process::Command;

fn process(pid: u32) -> Option<u32> {
    let output = Command::new(lab_dir().join(format!("syntra-lab{}", std::env::consts::EXE_SUFFIX))).arg("procstat").arg(pid.to_string()).output().unwrap();
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        assert!(reason.contains(&format!("process {pid} not found")), "{reason}");
        return None;
    }
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["pid"], pid);
    Some(row["parent_pid"].as_u64().unwrap() as u32)
}

#[test]
fn closing_stalled_processes_reaps_both_families() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let mut s = Stage::open(false, 1366, 768, 1.);
    s.wait("first tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Мой проект с пробелами");
    s.pair();
    for i in [0, 1] {
        s.say(i, "child");
    }
    s.wait("two child processes", |t| nodes(t, Role::Text).iter().filter(|n| n.name.starts_with("child pid ")).count() == 2 && !has(t, Role::Button, "Stop"));
    let mut pids = std::collections::BTreeSet::new();
    for i in [0, 1] {
        let child = s.in_pane(i, Role::Text, "child pid ").name.strip_prefix("child pid ").unwrap().parse().unwrap();
        let parent = process(child).unwrap();
        let owner = process(parent).unwrap();
        assert!(owner == std::process::id() || process(process(owner).unwrap()) == Some(std::process::id()), "{owner} is not ours");
        pids.extend([parent, child]);
    }
    assert_eq!(pids.len(), 4);
    for i in [0, 1] {
        s.say(i, "ignore-stdin");
    }
    s.wait("both providers stalled", |t| count(t, Role::Text, "ignoring stdin") == 2 && count(t, Role::Button, "Stop") == 2);
    s.shot("ignore-stdin");
    s.close();
    for pid in pids {
        assert_eq!(process(pid), None, "surviving PID {pid}");
    }
}
