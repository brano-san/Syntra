#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use syntra_gfx::input::{Key, Mods};
use std::time::{SystemTime, UNIX_EPOCH};

fn minute() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 60
}

fn verify(info: &str, start: u64, end: u64) {
    for (minutes, window) in [(300, "5h · used 70%, left 30%"), (10080, "7d · used 35%, left 65%")] {
        assert!(
            (start..=end).any(|at| {
                let reset = at + minutes;
                let reset = reset.strict_add_signed(syntra::locale::utc_offset_ms(reset as i64 * 60_000) / 60_000);
                let line = info.lines().find(|line| line.contains(window)).unwrap_or_default();
                line.ends_with(&format!("{:02}:{:02}", (reset / 60) % 24, reset % 60)) && !line.contains("UTC")
            }),
            "{info}"
        );
    }
}

fn verify_toolbar(s: &mut Stage, start: u64, end: u64) {
    let tree = s.tree();
    assert_eq!(count(&tree, Role::Button, "Usage limits"), 1);
    let n = s.node(Role::Button, "Usage limits");
    assert!(n.bounds.bottom() <= s.pane(0).y);
    let info = n.value.as_deref().unwrap();
    for provider in ["Claude", "Codex"] {
        let rows = info.lines().zip(info.lines().skip(1)).filter_map(|(usage, source)| source.contains(&format!("Source {provider}")).then_some(usage)).collect::<Vec<_>>().join("\n");
        verify(&rows, start, end);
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
    s.wait("Claude limits before any question about them", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Usage limits" && shows(n, "Source Claude") && shows(n, "11%")));
    s.wait("initial usage from both providers", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Usage limits" && n.value.as_deref().is_some_and(|s| s.matches("used 11%").count() == 2)));
    s.shot("limits-initial");
    for i in [0, 1] {
        s.say(i, "quota 70 35");
    }
    s.wait("both updated", |t| count(t, Role::Text, "quota updated") == 2 && nodes(t, Role::Button).iter().any(|n| n.name == "Usage limits" && n.value.as_deref().is_some_and(|v| v.matches("used 70%").count() == 2)));
    let end = minute();
    verify_toolbar(&mut s, start, end);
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
    for i in [1, 3] {
        s.say(i, "quota 70 35");
    }
    s.wait("all four sessions share the same usage", |t| count(t, Role::Text, "quota updated") == 4 && nodes(t, Role::Button).iter().any(|n| n.name == "Usage limits" && n.value.as_deref().is_some_and(|v| v.matches("used 70%").count() == 2)));
    let end = minute();
    s.shot("limits-four");
    for i in 0..4 {
        assert!(s.pane(i).w < 400.);
    }
    verify_toolbar(&mut s, start, end);
    let button = s.node(Role::Button, "Usage limits").bounds;
    let mid = center(button).1;
    let background = |s: &mut Stage| {
        let pixels = s.pixels();
        [s.sample(&pixels, button.x + 5., mid), s.sample(&pixels, button.right() - 5., mid)]
    };
    let idle = background(&mut s);
    s.move_to((button.x + 5., mid));
    let hovered = background(&mut s);
    assert!(idle[0] != hovered[0] && idle[1] != hovered[1]);
    s.shot("limits-hover");
    s.move_to((button.right() - 5., mid));
    assert_eq!(background(&mut s), hovered);
    s.click_at(button.right() - 5., mid);
    let menu = s.node(Role::Menu, "Usage limits").bounds;
    assert!(menu.y >= button.bottom());
    assert!((center(menu).0 - center(button).0).abs() <= 1.);
    let tree = s.tree();
    assert!(count(&tree, Role::MenuItem, "Refresh") >= 2);
    for provider in ["Claude", "Codex"] {
        let rows = nodes(&tree, Role::MenuItem).iter().filter_map(|n| n.help.as_deref()).filter(|h| h.contains(&format!("Source {provider}"))).collect::<Vec<_>>().join("\n");
        verify(&rows, start, end);
    }
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(220) {
            s.step(std::time::Duration::from_millis(10));
        }
    }
    s.shot("limits-menu");
    let remind = "Remind me at reset while Syntra is open";
    s.click(Role::MenuItem, remind);
    assert_eq!(nodes(&s.tree(), Role::MenuItem).iter().filter(|n| n.name.starts_with("Cancel reset reminder")).count(), 1);
    s.shot("limits-reminder");
    s.click(Role::MenuItem, "Cancel reset reminder");
    assert!(!has(&s.tree(), Role::MenuItem, "Cancel reset reminder"));
    let codex = nodes(&tree, Role::MenuItem).into_iter().find(|n| n.name == "Refresh" && n.help.as_deref().is_some_and(|s| s.contains("Codex"))).unwrap();
    let bin = shop.0.join(".local/bin");
    std::fs::write(bin.join(".syntra-lab-delay-usage"), []).unwrap();
    s.hit(codex.bounds);
    let checking = s.wait("only Codex is refreshing", |t| nodes(t, Role::MenuItem).iter().any(|n| n.help.as_deref().is_some_and(|s| s.contains("Checking") && s.contains("Codex"))));
    assert!(!nodes(&checking, Role::MenuItem).iter().any(|n| n.help.as_deref().is_some_and(|s| s.contains("Checking") && s.contains("Claude"))));
    s.shot("limits-codex-only");
    s.wait("same percentage confirmed", |t| nodes(t, Role::MenuItem).iter().any(|n| n.help.as_deref().is_some_and(|s| s.contains("Checked") && s.contains("Codex"))));
    s.shot("limits-codex-checked");
    s.key(Key::Escape, Mods::NONE);
    s.click_at(button.x + 5., mid);
    assert_eq!(s.node(Role::Menu, "Usage limits").bounds, menu);
    s.key(Key::Escape, Mods::NONE);
    s.resize(1280, 960, 2.);
    let narrow = s.node(Role::Button, "Usage limits").bounds;
    s.hit(narrow);
    let menu = s.node(Role::Menu, "Usage limits").bounds;
    assert!(menu.y >= narrow.bottom() && menu.bottom() <= 960.);
    assert!((center(menu).0 - center(narrow).0).abs() <= 1.);
    s.shot("limits-narrow");
    std::fs::write(bin.join(".syntra-lab-fail-usage"), []).unwrap();
    s.wait("success feedback expired", |t| !nodes(t, Role::MenuItem).iter().any(|n| n.help.as_deref().is_some_and(|s| s.contains("Checked") && s.contains("Codex"))));
    s.click(Role::MenuItem, "Refresh all");
    s.wait("partial refresh", |t| has(t, Role::Heading, "2/2") && has(t, Role::Heading, "Failed 1"));
    s.shot("limits-partial");
    s.key(Key::Escape, Mods::NONE);
    s.resize(1600, 900, 1.25);
    if s.find(Role::Button, "Settings").is_none() {
        s.ctrl('b');
    }
    s.wait("settings reachable in the upper toolbar", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Settings" && n.bounds.w >= 28. && n.bounds.y < 12.));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Usage and limits");
    s.click(Role::MenuItem, "Refresh interval");
    s.shot("limits-intervals");
    s.click(Role::MenuItem, "30 min");
    s.click(Role::MenuItem, "Automatic refresh");
    s.shot("limits-off");
    s.close();
    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let settings = db.snapshot().unwrap().wait().unwrap().settings;
    assert!(!settings.auto_refresh);
    assert_eq!(settings.refresh_interval(), 30);
}
