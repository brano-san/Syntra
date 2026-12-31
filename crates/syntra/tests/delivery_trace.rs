#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use std::time::{Duration, Instant};
use std::io::Write;

#[test]
#[ignore = "optimized three-pane Direct3D frame timing"]
fn delivery_trace() {
    let dir = std::path::PathBuf::from(std::env::var_os("SYNTRA_SHOTS").unwrap());
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    s.event(Event::ReducedMotion(true));
    s.ctrl('b');
    s.ctrl('d');
    s.ctrl('d');
    s.say(0, "text ready");
    s.answer("ready");
    for pane in [1, 2] {
        s.say(pane, "slow 300");
        s.wait("streaming", |tree| count(tree, Role::Button, "Stop") == pane);
    }
    s.event(Event::ReducedMotion(false));
    let mut rows = Vec::new();
    let tick = Duration::from_secs_f64(1. / 60.);
    for n in 0..30 {
        for pane in [0, 1] {
            if pane == 1 && n >= 3 {
                s.click(Role::Button, "Remove from queue · 1");
                s.wait("room for a visible flight", |tree| nodes(tree, Role::Button).iter().filter(|n| n.name.starts_with("Edit queued message")).count() == 2);
            }
            let field = s.in_pane(pane, Role::Edit, "").bounds;
            s.hit(field);
            if n % 5 == 1 {
                s.ctrl('o');
                s.pick(vec![shop.0.join("Orchard/src/main.rs")]);
                s.wait_text("main.rs");
            }
            let tail = if n % 3 == 2 { " Пример строки для проверки длинного запроса.".repeat(80) } else { String::new() };
            s.text(&format!("text item-{pane}-{n:02}{tail}"));
            s.settle();
            let start = Instant::now();
            let mut last = start;
            for pressed in [true, false] {
                s.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed, repeat: false });
            }
            for frame in 1..=20 {
                let t = Instant::now();
                s.event(Event::Wake);
                s.event(Event::Timer);
                s.screen.prepare(&mut s.shell);
                s.screen.draw_and_wait().unwrap();
                let cost = t.elapsed();
                let target = start + tick * frame;
                if let Some(wait) = target.checked_duration_since(Instant::now()).and_then(|d| d.checked_sub(Duration::from_millis(2))) {
                    std::thread::sleep(wait);
                }
                while Instant::now() < target {
                    std::hint::spin_loop();
                }
                let end = Instant::now();
                rows.push((pane, n, frame, (end - last).as_micros(), cost.as_micros()));
                last = end;
            }
            if pane == 1 {
                let key = format!("item-1-{n:02}");
                assert!(nodes(&s.tree(), Role::Button).iter().any(|b| b.name.starts_with("Edit queued message") && b.name.contains(&key)), "missing visible destination {key}");
            }
            if pane == 0 {
                s.wait("delivery", |tree| count(tree, Role::Button, "Stop") == 2 && has(tree, Role::Text, &format!("item-0-{n:02}")));
            }
        }
    }
    let mut file = std::fs::File::create(dir.join("frame-intervals.csv")).unwrap();
    writeln!(file, "queued,send,frame,interval_us,work_us").unwrap();
    for (p, n, f, i, c) in rows {
        writeln!(file, "{p},{n},{f},{i},{c}").unwrap();
    }
    s.close();
}
