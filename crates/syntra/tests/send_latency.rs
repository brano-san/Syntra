#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[derive(Clone, Copy)]
enum Input {
    Type(u64),
    Paste(u64),
}

fn send(s: &mut Stage, round: usize, input: Input) -> [u128; 4] {
    let name = format!("probe{round}");
    let prompt = format!("lab-receipt {name}");
    let prefix = format!("received {name} ");
    let delay = match input {
        Input::Type(ms) => {
            s.click(Role::Edit, "Write");
            s.text(&prompt);
            ms
        }
        Input::Paste(ms) => ms,
    };
    let deadline = Instant::now() + Duration::from_millis(delay);
    while Instant::now() < deadline {
        s.step(Duration::from_millis(12));
    }
    if matches!(input, Input::Paste(_)) {
        s.click(Role::Edit, "Write");
        s.paste(syntra_gfx::input::ClipboardContent { text: Some(prompt.clone()), ..Default::default() });
    }
    let mut cleared = None;
    let mut printed = None;
    let mut received = None;
    let wall = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros();
    let began = Instant::now();
    s.key(Key::Enter, Mods::NONE);
    let event = began.elapsed().as_micros();
    loop {
        let tree = s.tree();
        let elapsed = began.elapsed().as_micros();
        for n in &tree.nodes {
            if n.role == Role::Edit && n.name.contains("Write") && n.value.as_deref() == Some("") {
                cleared.get_or_insert(elapsed);
            }
            if n.role == Role::Text {
                if n.name == prompt {
                    printed.get_or_insert(elapsed);
                }
                if let Some(stamp) = n.name.strip_prefix(&prefix).and_then(|v| v.parse::<u128>().ok()) {
                    received.get_or_insert(stamp.saturating_sub(wall));
                }
            }
        }
        if let (Some(clear), Some(print), Some(arrival)) = (cleared, printed, received) {
            if !has(&tree, Role::Button, "Stop") {
                return [event, clear, print, arrival];
            }
        }
        assert!(began.elapsed() < PATIENCE, "{cleared:?} {printed:?} {received:?} {}", describe(&tree));
        s.step(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "Measures Enter, composer clearing, message rendering and receipt by both local test providers"]
fn send_latency() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    for (i, provider) in ["Codex", "Claude"].iter().enumerate() {
        if i > 0 {
            s.ctrl('t');
        }
        s.select(0, provider);
        let mut rows = Vec::new();
        for n in 0..=20 {
            let row = send(&mut s, n, Input::Type(0));
            if n == 0 {
                println!("{provider} first [frame, clear, show, provider] us {row:?}");
            } else {
                rows.push(row);
            }
        }
        for (index, label) in ["frame", "clear", "show", "provider"].iter().enumerate() {
            rows.sort_unstable_by_key(|row| row[index]);
            println!("{provider} {label} us p50={} p95={} max={}", rows[9][index], rows[18][index], rows[19][index]);
        }
        for (i, input) in [Input::Type(0), Input::Type(650), Input::Type(650), Input::Type(650), Input::Type(650), Input::Type(650), Input::Paste(0), Input::Paste(300)].into_iter().enumerate() {
            s = s.restart(false, 1.);
            s.event(Event::ReducedMotion(true));
            s.wait("restored history", |t| has(t, Role::Text, "received probe20 "));
            let row = send(&mut s, 21 + i, input);
            let (phase, delay) = match input {
                Input::Type(ms) => ("typing", ms),
                Input::Paste(ms) => ("before-paste", ms),
            };
            println!("{provider} resume {phase}={delay}ms [frame, clear, show, provider] us {row:?}");
        }
    }
    s.close();
}
