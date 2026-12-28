#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::time::{Duration, Instant};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

fn advance(s: &mut Stage, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        s.step(Duration::from_millis(12));
    }
}

#[test]
fn command_progress_and_ordered_details_survive_a_live_turn_and_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.);
    s.select(0, "Codex");
    s.say(0, "command-demo");
    s.wait("active shell command", |tree| has(tree, Role::Status, "Running a command") && has(tree, Role::ToggleButton, "Running cargo test && git status | tee log"));
    let row = s.node(Role::Status, "Working").bounds;
    let composer = s.in_pane(0, Role::Edit, "Write").bounds;
    assert!(row.bottom() <= composer.y);
    let mut dots = std::collections::BTreeSet::new();
    for frame in 0..7 {
        let pixels = s.pixels();
        dots.insert(s.sample(&pixels, row.x + 3., center(row).1));
        s.shot(&format!("command-pulse-{frame}"));
        advance(&mut s, 90);
        assert_eq!(s.node(Role::Status, "Working").bounds, row);
        assert_eq!(s.in_pane(0, Role::Edit, "Write").bounds, composer);
    }
    assert!(dots.len() >= 3, "{dots:?}");
    let header = s.node(Role::ToggleButton, "Running cargo test").bounds;
    s.hit(header);
    s.shot("command-opening");
    advance(&mut s, 200);
    s.wait_text("running tests");
    s.node(Role::Text, "pwsh → WSL Ubuntu → bash");
    assert_eq!(s.node(Role::ToggleButton, "Running cargo test").bounds, header);
    s.shot("command-open");
    let copy = nodes(&s.tree(), Role::Button).into_iter().find(|node| node.name == "Copy").unwrap().bounds;
    s.hit(copy);
    advance(&mut s, 140);
    assert!(s.desk.spoken.iter().any(|message| message == "Copied"));
    assert_eq!(s.desk.clipboard.as_deref(), Some(r#"pwsh -NoProfile -Command "wsl.exe -d Ubuntu --exec bash -lc 'cargo test && git status | tee log'""#));
    s.shot("command-copied");
    s.event(Event::ReducedMotion(true));
    s.hit(composer);
    s.text("finish");
    s.click(Role::Button, "Steer");
    s.answer("Checks complete.");
    s.wait("turn summary", |tree| has(tree, Role::ToggleButton, "Worked for"));
    s.click(Role::ToggleButton, "Worked for");
    s.wait_text("Commands 5");
    s.wait_text("Errors 1");
    s.shot("turn-summary");
    s.click(Role::ToggleButton, "Worked for");
    assert_eq!(nodes(&s.tree(), Role::ToggleButton).iter().filter(|n| n.name.starts_with("Worked for")).count(), 1);
    assert!(!has(&s.tree(), Role::Status, "Working"));
    assert!(!has(&s.tree(), Role::Text, "1 failed"));
    s.shot("command-collapsed");
    s.click(Role::ToggleButton, "Ran 4 commands");
    let headers = ["git status", "git diff --stat", "git diff --exit-code", "git log -1"].map(|name| s.node(Role::ToggleButton, name));
    assert!(headers.windows(2).all(|pair| pair[0].bounds.y < pair[1].bounds.y));
    s.click(Role::ToggleButton, "git diff --exit-code");
    s.wait_text("Exit code 1");
    s.shot("command-failed");
    let mut s = s.restart(true, 1.);
    s.resize(1280, 1150, 1.);
    s.key(syntra_gfx::input::Key::End, syntra_gfx::input::Mods::CTRL);
    s.wait("restored summary", |tree| has(tree, Role::ToggleButton, "Время работы"));
    s.click(Role::ToggleButton, "Время работы");
    s.wait_text("Команд 5");
    s.shot("turn-restored");
    s.click(Role::ToggleButton, "Время работы");
    s.wait_text("Код выхода 1");
    s.resize(950, 1160, 1.5);
    s.shot("command-restored-150");
    s.close();
}
