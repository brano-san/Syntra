#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use std::time::{Duration, Instant};

fn settled_shot(s: &mut Stage, name: &str) {
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        let start = Instant::now();
        s.wait("disclosure animation", |_| start.elapsed() >= Duration::from_millis(200));
        s.shot(name);
    }
}

#[test]
fn sidebar_and_statistics_disclosures_follow_their_content() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1360, 850, 1.);
    s.click(Role::Button, "Orchard");
    settled_shot(&mut s, "project-up");
    s.click(Role::MenuItem, "Chat without a project");
    s.wait("isolated workspace", |t| has(t, Role::Button, "Chat without a project"));
    s.say(0, "text review");
    s.answer("review");
    s.wait("projectless chat", |t| has(t, Role::TreeItem, "No project"));
    for open in [false, true] {
        let row = s.node(Role::TreeItem, "No project");
        if row.expanded != Some(open) {
            s.hit(row.bounds);
        }
        assert_eq!(s.node(Role::TreeItem, "No project").expanded, Some(open));
        settled_shot(&mut s, if open { "sidebar-down" } else { "sidebar-right" });
    }
    s.click(Role::Button, "Statistics");
    s.wait("date picker", |t| has(t, Role::Button, "Last 30 days"));
    let dates = s.node(Role::Button, "Last 30 days");
    assert_eq!(dates.expanded, Some(false));
    s.hit(dates.bounds);
    assert_eq!(s.node(Role::Button, "Last 30 days").expanded, Some(true));
    assert!(s.node(Role::MenuItem, "Today").bounds.y >= dates.bounds.bottom());
    settled_shot(&mut s, "statistics-down");
    s.close();
}
