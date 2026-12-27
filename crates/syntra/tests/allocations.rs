#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
#[path = "perf/heap.rs"]
mod heap;

use stage::*;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use syntra_core::{
    event::{ProviderKind, Scope},
    transcript::Body,
};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

const DELTAS: usize = 1500;

fn measure<T>(name: &str, n: usize, run: impl FnOnce() -> T) -> T {
    let count = heap::ALLOCS.load(Relaxed);
    let result = run();
    let allocations = heap::ALLOCS.load(Relaxed) - count;
    println!("{name:22} n={n:4} total={allocations:7} per unit={:.2}", allocations as f64 / n as f64);
    result
}

fn frames(s: &mut Stage, name: &str) {
    for _ in 0..5 {
        s.settle();
        s.screen.draw().unwrap();
    }
    measure(name, 100, || {
        for _ in 0..100 {
            s.settle();
            s.screen.draw().unwrap();
        }
    });
}

fn send(s: &mut Stage, name: &str, answer: &str) {
    measure(name, 1, || {
        s.key(Key::Enter, Mods::NONE);
        s.answer(answer);
    });
}

#[test]
#[ignore = "Counts Rust allocations across UI, runtime and store using syntra-lab providers"]
fn allocations() {
    let shop = Workshop::new();
    // SAFETY: This integration binary runs one test and isolates its environment before starting the shell.
    unsafe {
        for name in ["USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            std::env::set_var(name, &shop.0);
        }
        std::env::set_var("CODEX_HOME", shop.0.join(".codex"));
        std::env::set_var("CLAUDE_CONFIG_DIR", shop.0.join(".claude"));
        std::env::set_var("SYNTRA_DISABLE_WSL_DISCOVERY", "1");
    }
    shop.use_provider_defaults();
    let mut s = measure("open", 1, || {
        let mut s = Stage::open(false, 1280, 800, 1.);
        s.event(Event::ReducedMotion(true));
        s.wait("initial tab", |t| has(t, Role::Edit, ""));
        s
    });
    frames(&mut s, "empty frame");
    measure("project", 1, || shop.add(&mut s, "Orchard"));
    s.select(0, "Codex");
    frames(&mut s, "project frame");
    let (x, y) = center(s.node(Role::Edit, "Write").bounds);
    measure("pointer move", 100, || {
        for i in 0..100 {
            s.event(Event::MouseMove { x: x + i as f32, y, mods: Mods::NONE });
        }
    });
    measure("hover + frame", 100, || {
        for i in 0..100 {
            s.move_to((x + i as f32, y));
            s.screen.draw().unwrap();
        }
    });
    s.click_at(x, y);
    let answer = "Check the latest changes to this project and describe your findings";
    let prompt = format!("text {answer}");
    measure("typing + frame", prompt.chars().count(), || {
        for c in prompt.chars() {
            s.text(c.encode_utf8(&mut [0; 4]));
            s.screen.draw().unwrap();
        }
    });
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(prompt.as_str()));
    send(&mut s, "first turn", answer);
    frames(&mut s, "chat frame");
    s.click(Role::Edit, "Write");
    s.text("text second");
    send(&mut s, "next turn", "second");
    s.click(Role::Edit, "Write");
    s.text("stream");
    measure("stream", DELTAS, || {
        s.key(Key::Enter, Mods::NONE);
        let start = Instant::now();
        for i in 1..=180 {
            std::thread::sleep(Duration::from_secs_f64(i as f64 / 60.).saturating_sub(start.elapsed()));
            s.settle();
            s.screen.draw().unwrap();
        }
        s.wait("end of stream", |t| has(t, Role::Text, "start word") && !has(t, Role::Button, "Stop"));
    });
    frames(&mut s, "after stream frame");
    s.ctrl('\\');
    s.select(1, "Claude");
    let edit = s.in_pane(1, Role::Edit, "");
    s.hit(edit.bounds);
    s.text("text parallel pane");
    send(&mut s, "Claude turn", "parallel pane");
    frames(&mut s, "two pane frame");
    measure("close", 1, || s.close());

    let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
    let snapshot = db.snapshot().unwrap().wait().unwrap();
    let session = snapshot.sessions.iter().find(|s| s.meta.provider == ProviderKind::Codex).unwrap();
    let page = db.blocks(session.meta.id, Scope::Foreground, 0..session.blocks).unwrap().wait().unwrap();
    let expected = format!("start{} done", " word".repeat(DELTAS - 2));
    assert!(page.blocks.iter().any(|b| matches!(&b.body, Body::Assistant { text, complete: true, .. } if text == &expected)));
}
