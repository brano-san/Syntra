use super::{heap, *};
use std::sync::atomic::Ordering::Relaxed;
use syntra_core::{
    event::{AgentEvent, Scope, SessionEvent},
    ids::{ConnectionId, SessionId},
    records::{Language, ThemeChoice},
    session::SessionState,
};

const HZ: f64 = 240.;
const NOTCHES: usize = 16;
const GAP: usize = 12;
const LIMIT: usize = 600;

type Streams = Vec<(SessionId, ConnectionId, SessionState)>;

struct Sample {
    prepare: f64,
    gpu: f64,
    allocations: usize,
    bytes: usize,
}

fn percentile(samples: &[Sample], share: f64, value: impl Fn(&Sample) -> f64) -> f64 {
    let mut values: Vec<_> = samples.iter().map(value).collect();
    values.sort_unstable_by(f64::total_cmp);
    values.get(((values.len() as f64 * share) as usize).min(values.len().saturating_sub(1))).copied().unwrap_or_default()
}

fn report(name: &str, samples: &[Sample]) {
    let mean = |value: fn(&Sample) -> usize| samples.iter().map(value).sum::<usize>() as f64 / samples.len().max(1) as f64;
    println!(
        "{name:28} frames={:4} prepare_ms p50={:.3} p95={:.3} p99={:.3} max={:.3} gpu_ms p50={:.3} p95={:.3} allocations mean={:.1} p95={:.0} kib mean={:.1}",
        samples.len(),
        percentile(samples, 0.5, |s| s.prepare),
        percentile(samples, 0.95, |s| s.prepare),
        percentile(samples, 0.99, |s| s.prepare),
        percentile(samples, 1., |s| s.prepare),
        percentile(samples, 0.5, |s| s.gpu),
        percentile(samples, 0.95, |s| s.gpu),
        mean(|s| s.allocations),
        percentile(samples, 0.95, |s| s.allocations as f64),
        mean(|s| s.bytes) / 1024.,
    );
}

fn measured(scene: &mut Scene, screen: &mut Offscreen, wheel: Option<(f32, f32, f32)>, desk: &mut stage::Desk) -> (FrameOutcome, Sample) {
    let allocations = heap::ALLOCS.load(Relaxed);
    let bytes = heap::BYTES.load(Relaxed);
    let start = Instant::now();
    scene.event(Event::Timer, desk);
    if let Some((x, y, dy)) = wheel {
        scene.event(Event::Wheel { x, y, dx: 0., dy, precise: false, mods: Mods::NONE }, desk);
    }
    let outcome = screen.prepare(scene);
    let prepare = start.elapsed().as_secs_f64() * 1000.;
    let allocations = heap::ALLOCS.load(Relaxed) - allocations;
    let bytes = heap::BYTES.load(Relaxed) - bytes;
    screen.draw_and_wait().unwrap();
    (outcome, Sample { prepare, gpu: start.elapsed().as_secs_f64() * 1000. - prepare, allocations, bytes })
}

fn stream(scene: &mut Scene, streams: &mut Streams, index: usize) {
    for (session, connection, state) in streams {
        let text = ["Тест ", "выполнен", " успешно", ". ", "Перехожу ", "к следующей ", "проверке.\n\n"][index % 7];
        let event = AgentEvent::TextDelta { key: "response".into(), text: text.into() };
        assert!(state.apply(SessionEvent { session: *session, connection: *connection, at_ms: 1_900_000_000_000 + index as i64, scope: Scope::Foreground, event }));
        scene.0.update(Update::Session(state.take_batch().unwrap()));
    }
}

fn gesture(name: &str, scene: &mut Scene, screen: &mut Offscreen, at: (f32, f32), streams: &mut Streams) {
    let mut desk = stage::Desk::default();
    let start = Instant::now() + Duration::from_secs(2);
    let mut moving = Vec::new();
    let mut idle = Vec::new();
    let mut tail = 0;
    for i in 0..LIMIT {
        scene.1 = Some(start + Duration::from_secs_f64(i as f64 / HZ));
        let notch = (i % GAP == 0 && i / GAP < NOTCHES).then(|| (at.0, at.1, if i / GAP < NOTCHES * 3 / 4 { -1. } else { 1. }));
        if !streams.is_empty() && i % 4 == 0 {
            stream(scene, streams, i / 4);
        }
        let (outcome, sample) = measured(scene, screen, notch, &mut desk);
        if i < GAP * NOTCHES {
            moving.push(sample);
        } else {
            if outcome.next == Some(Duration::ZERO) && streams.is_empty() {
                tail = i - GAP * (NOTCHES - 1);
            }
            idle.push(sample);
        }
    }
    report(&format!("{name} wheel"), &moving);
    report(&format!("{name} after"), &idle[idle.len() / 2..]);
    println!("{name:28} frames still requested after the last notch={tail}");
}

fn settle(scene: &mut Scene, screen: &mut Offscreen, updates: Vec<Update>) {
    frame(scene, screen);
    for update in updates {
        scene.0.update(update);
    }
    for _ in 0..10 {
        frame(scene, screen);
    }
}

fn open(size: (u32, u32), case: Case, running: bool) -> (Scene, Offscreen) {
    let (mut scene, mut updates) = fixture::workspace_at(case, Language::Russian, 5000);
    updates.retain(|update| !matches!(update, Update::Session(batch) if !running && batch.session == SessionId(2)));
    let mut screen = Offscreen::new(size.0, size.1, 1., false).unwrap();
    settle(&mut scene, &mut screen, updates);
    (scene, screen)
}

fn appearance(scene: &mut Scene, screen: &mut Offscreen) {
    for (role, name) in [(Role::Button, "Настройки"), (Role::Tab, "Внешний вид")] {
        let tree = scene.accessibility().unwrap();
        let node = tree.nodes.iter().find(|n| n.role == role && n.name == name).or_else(|| tree.nodes.iter().find(|n| n.name == name)).unwrap();
        scene.event(Event::A11yInvoke(node.id), &mut stage::Desk::default());
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..5 {
            frame(scene, screen);
        }
    }
}

#[test]
#[ignore = "cargo test --profile measure -p syntra --test redesign_perf wheel_cost -- --ignored --nocapture --test-threads=1"]
fn wheel_cost() {
    if cfg!(debug_assertions) {
        panic!("use --profile measure");
    }
    let mut desk = stage::Desk::default();
    let (mut scene, mut screen) = open((1920, 1080), Case::Opaque, true);
    appearance(&mut scene, &mut screen);
    gesture("settings", &mut scene, &mut screen, (1100., 540.), &mut vec![]);

    for (words, running) in [(10_000, true), (1_000_000, true), (1_000_000, false)] {
        let (mut scene, mut screen) = open((1920, 1080), Case::Scroll(words), running);
        scene.event(Event::Wheel { x: 720., y: 400., dx: 0., dy: 60., precise: true, mods: Mods::NONE }, &mut desk);
        for _ in 0..3 {
            frame(&mut scene, &mut screen);
        }
        let name = if running { "" } else { " still" };
        gesture(&format!("chat {words} words{name}"), &mut scene, &mut screen, (720., 400.), &mut vec![]);
    }

    for size in [2_000, 32_000, 200_000] {
        let (mut scene, mut screen) = open((1920, 1080), Case::Scroll(10_000), false);
        let tree = scene.accessibility().unwrap();
        let field = tree.nodes.iter().filter(|n| n.role == Role::Edit).max_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y)).unwrap();
        let (id, bounds) = (field.id, field.bounds);
        scene.event(Event::A11yFocus(id), &mut desk);
        scene.event(Event::Text("Проверь каждый кадр и следующую строку. ".repeat(size / 74)), &mut desk);
        for _ in 0..10 {
            frame(&mut scene, &mut screen);
        }
        let at = (bounds.x + 60., bounds.y - 40.);
        scene.event(Event::Wheel { x: at.0, y: at.1, dx: 0., dy: 8., precise: true, mods: Mods::NONE }, &mut desk);
        gesture(&format!("draft {size} bytes"), &mut scene, &mut screen, at, &mut vec![]);
    }

    let (mut scene, mut streams) = cards::workspace_scene(Language::Russian, ThemeChoice::Dark, false, true);
    let mut screen = Offscreen::new(1920, 1080, 1., false).unwrap();
    frame(&mut scene, &mut screen);
    for i in 0..400 {
        stream(&mut scene, &mut streams, i);
    }
    for _ in 0..10 {
        frame(&mut scene, &mut screen);
    }
    gesture("four streaming panes", &mut scene, &mut screen, (600., 400.), &mut streams);
    appearance(&mut scene, &mut screen);
    gesture("settings over streaming", &mut scene, &mut screen, (1100., 540.), &mut streams);
}
