#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use syntra_gfx::input::{Key, Mods};
use std::time::{SystemTime, UNIX_EPOCH};

fn minute() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 60
}

fn verify(info: &str, short: bool, start: u64, end: u64) {
    for (minutes, window) in [(300, "5h · used 70%, left 30%"), (10080, "7d · used 35%, left 65%")] {
        if short && minutes == 10080 {
            assert!(!info.contains("7d") && !info.contains("35%"), "{info}");
        } else {
            assert!(
                (start..=end).any(|at| {
                    let reset = (at + minutes).strict_add_signed(syntra::locale::utc_offset_seconds() / 60);
                    let line = info.lines().find(|line| line.contains(window)).unwrap_or_default();
                    line.ends_with(&format!("{:02}:{:02}", (reset / 60) % 24, reset % 60)) && !line.contains("UTC")
                }),
                "{info}"
            );
        }
    }
}

#[test]
fn both_usage_windows() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    s.pair();
    let start = minute();
    s.say(0, "text first");
    s.answer("first");
    s.wait("Claude limits before any question about them", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Claude · Usage limits" && shows(n, "11%")));
    assert_eq!(s.node(Role::Button, "Codex · Usage limits").value.as_deref(), Some("No data yet"));
    s.shot("limits-unknown");
    for i in [0, 1] {
        s.say(i, "quota 70 35");
    }
    s.wait("both updated", |t| count(t, Role::Text, "quota updated") == 2 && nodes(t, Role::Button).iter().filter(|n| n.name.contains("Usage limits") && shows(n, "70%")).count() == 4);
    let end = minute();
    for i in 0..2 {
        for provider in ["Claude", "Codex"] {
            let n = s.in_pane(i, Role::Button, &format!("{provider} · Usage limits"));
            verify(n.value.as_deref().unwrap(), false, start, end);
        }
    }
    s.shot("limits-wide");
    s.ctrl('b');
    s.resize(1366, 768, 1.);
    for i in [1, 0] {
        let field = s.in_pane(i, Role::Edit, "");
        s.hit(field.bounds);
        s.ctrl('\\');
    }
    for i in [1, 3] {
        let marker = format!("column {i}");
        s.say(i, &format!("text {marker}"));
        s.answer(&marker);
    }
    s.shot("limits-four");
    for i in 0..4 {
        assert!(s.pane(i).w < 400.);
        for provider in ["Claude", "Codex"] {
            let n = s.in_pane(i, Role::Button, &format!("{provider} · Usage limits"));
            verify(n.value.as_deref().unwrap(), true, start, end);
        }
    }
    s.click(Role::Button, "Usage limits");
    let tree = s.tree();
    assert!(count(&tree, Role::MenuItem, "Refresh") >= 2);
    for provider in ["Claude", "Codex"] {
        let rows = nodes(&tree, Role::Text).iter().filter_map(|n| n.help.as_deref()).filter(|h| h.contains(&format!("Source {provider}"))).collect::<Vec<_>>().join("\n");
        verify(&rows, false, start, end);
    }
    s.shot("limits-menu");
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
