#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::panic)]

mod stage;
#[path = "perf/heap.rs"]
mod heap;
#[path = "redesign_perf/wheel.rs"]
mod wheel;
#[path = "redesign_perf/cards.rs"]
mod cards;
#[path = "redesign_perf/fixture.rs"]
mod fixture;
#[path = "redesign_perf/scroll.rs"]
mod scroll;
#[path = "redesign_perf/analytics.rs"]
mod analytics;

use std::{
    env, process,
    sync::Arc,
    time::{Duration, Instant},
};
use syntra_core::event::ImageSource;
use syntra_gfx::{
    a11y::{Role, Tree},
    input::{Event, HitArea, Key, Mods},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use syntra_ui::{
    effect::{Effect, Update},
    App,
};
use syntra_windows::Offscreen;
use windows::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    Scroll(usize),
    Opaque,
    Transparent,
    One,
    Four,
    StaticTen,
    Ten,
    Twenty,
    Collapsed,
    Minimized,
    Git,
    Settings,
    Image,
    Diff,
}

impl Case {
    fn running(self) -> usize {
        match self {
            Self::One => 1,
            Self::Four => 4,
            Self::StaticTen | Self::Ten => 10,
            Self::Twenty | Self::Collapsed | Self::Minimized => 20,
            _ => 0,
        }
    }
}

struct Scene(App, Option<Instant>, Option<Case>);

impl Application for Scene {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        self.0.event(event, cx)
    }
    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<Tree> {
        self.0.accessibility()
    }
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        gfx.supports_transparency = true;
        let outcome = self.0.frame(gfx, FrameInfo { now: self.1.unwrap_or(info.now), ..info });
        if let Some(case) = self.2.take() {
            assert_eq!(gfx.dl.clear.0 == 0, case == Case::Transparent);
            if case == Case::Image {
                assert!(gfx.dl.instances.iter().any(|i| i.texture_id().is_some()));
            }
        }
        outcome
    }
}

fn cpu_ms() -> f64 {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: All four writable FILETIMEs live through the synchronous query on the current process.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut start, &mut end, &mut kernel, &mut user) }.unwrap();
    let ticks = |v: FILETIME| ((v.dwHighDateTime as u64) << 32) | v.dwLowDateTime as u64;
    (ticks(kernel) + ticks(user)) as f64 / 10_000.
}

fn frame(scene: &mut Scene, screen: &mut Offscreen) -> (FrameOutcome, [f64; 3]) {
    let start = Instant::now();
    let outcome = screen.prepare(scene);
    let prepare = start.elapsed().as_secs_f64() * 1000.;
    screen.draw_and_wait().unwrap();
    let total = start.elapsed().as_secs_f64() * 1000.;
    (outcome, [prepare, total - prepare, total])
}

fn prepare_until(scene: &mut Scene, screen: &mut Offscreen, ready: impl Fn(&Tree, &FrameOutcome) -> bool) -> Tree {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let outcome = screen.prepare(scene);
        let tree = scene.accessibility().unwrap();
        if ready(&tree, &outcome) || Instant::now() > deadline {
            return tree;
        }
    }
}

fn forced_frames(scene: &mut Scene, screen: &mut Offscreen, scroll_at: Option<(f32, f32)>, animate: bool) {
    let mut samples = [[0.; 200]; 3];
    let start = Instant::now();
    for i in 0..200 {
        if animate {
            scene.1 = Some(start + Duration::from_millis(25 * i as u64));
        }
        if let Some((x, y)) = scroll_at {
            scene.event(Event::Wheel { x, y, dx: 0., dy: -3. / 66., precise: true, mods: Mods::NONE }, &mut stage::Desk::default());
        }
        let (_, times) = frame(scene, screen);
        for (row, t) in samples.iter_mut().zip(times) {
            row[i] = t;
        }
    }
    for (name, mut row) in ["prepare", "draw_wait", "total"].into_iter().zip(samples) {
        row.sort_unstable_by(f64::total_cmp);
        if name == "total" {
            for hz in [60., 120., 144., 165.] {
                let over = row.iter().filter(|&&ms| ms > 1000. / hz).count();
                println!("refresh_hz={hz} over_budget={over}/200");
            }
        }
        println!("scroll={} n=200 {name}_ms p50={:.3} p95={:.3}", scroll_at.is_some(), row[99], row[189]);
    }
}

fn paced_frames(scene: &mut Scene, screen: &mut Offscreen, case: Case) {
    let mut outcome = frame(scene, screen).0;
    let initial = outcome.next;
    let start = Instant::now();
    let stop = start + Duration::from_millis(2200);
    let cpu = cpu_ms();
    let mut rendered = 0;
    loop {
        let remaining = stop.saturating_duration_since(Instant::now());
        let wait = outcome.next.unwrap_or(remaining);
        std::thread::sleep(wait.min(remaining));
        if Instant::now() >= stop {
            break;
        }
        scene.event(Event::Timer, &mut stage::Desk::default());
        outcome = frame(scene, screen).0;
        rendered += 1;
    }
    let used = cpu_ms() - cpu;
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    println!("deadline={initial:?} timer_frames={rendered} wall_ms={elapsed:.2} process_cpu_ms={used:.2} one_core_pct={:.2}", used / elapsed * 100.);
    match case {
        Case::One | Case::Four | Case::Ten | Case::Twenty => assert!(rendered > 0),
        Case::StaticTen => {
            assert!(initial.is_some_and(|delay| !delay.is_zero() && delay <= Duration::from_secs(1)));
            assert!((1..=3).contains(&rendered));
        }
        _ => assert_eq!((initial, rendered), (None, 0)),
    }
}

fn verify_visible_projects(tree: &Tree) {
    let rows = tree.nodes.iter().filter(|n| n.role == Role::TreeItem);
    let first = rows.clone().next().unwrap().bounds;
    let header = tree.nodes.iter().find(|n| n.role == Role::Button && n.name.starts_with("Working  "));
    let capacity = header.map_or(24, |n| ((n.bounds.y - 7. - first.y) / first.h).ceil() as usize);
    assert_eq!(rows.count(), capacity.min(24));
}

fn run(case: Case) {
    println!("\nscenario={case:?}");
    let mut screen = Offscreen::new(1920, 1200, 1., false).unwrap();
    let (mut scene, updates) = fixture::workspace(case);
    let mut desk = stage::Desk::default();
    frame(&mut scene, &mut screen);
    for update in updates {
        scene.0.update(update);
    }
    let (_, first) = frame(&mut scene, &mut screen);
    if case == Case::Diff {
        println!("initial_diff_prepare_ms={:.3} total_ms={:.3}", first[0], first[2]);
    }
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..5 {
        frame(&mut scene, &mut screen);
    }
    let tree = scene.accessibility().unwrap();
    verify_visible_projects(&tree);
    assert_eq!(scene.0.visible_sessions().len(), if case == Case::Four { 4 } else { 1 });
    if case.running() > 0 {
        assert!(stage::has(&tree, Role::Button, &format!("Working  {}", case.running())));
    }
    let effects = scene.0.take_effects();
    let mut dispatch_ms = 0.;
    match case {
        Case::Collapsed => scene.event(Event::Key { key: Key::Char('b'), pressed: true, repeat: false, mods: Mods::CTRL }, &mut desk),
        Case::Minimized => scene.event(Event::Visible(false), &mut desk),
        Case::Settings | Case::Diff => {
            let label = if case == Case::Settings { "Settings" } else { "Show more" };
            let id = tree.nodes.iter().find(|node| node.role == Role::Button && node.name == label).unwrap().id;
            let start = Instant::now();
            scene.event(Event::A11yInvoke(id), &mut desk);
            dispatch_ms = start.elapsed().as_secs_f64() * 1000.;
        }
        Case::Git => assert_eq!(tree.nodes.iter().filter(|n| n.role == Role::Button && n.name.contains("+125")).count(), 3),
        Case::Image => {
            let (key, bytes, side) = effects
                .into_iter()
                .find_map(|e| match e {
                    Effect::DecodeImage { key, source: ImageSource::Encoded { bytes, .. }, max_side, .. } => Some((key, bytes, max_side)),
                    _ => None,
                })
                .unwrap();
            let start = Instant::now();
            let image = syntra::runtime::decode_image(&bytes, side).unwrap();
            println!("png_decode_ms={:.3}", start.elapsed().as_secs_f64() * 1000.);
            scene.0.update(Update::Image { key, image: Ok(image) });
        }
        _ => {}
    }
    let (_, transition) = frame(&mut scene, &mut screen);
    if matches!(case, Case::Collapsed | Case::Settings | Case::Image | Case::Diff) {
        std::thread::sleep(Duration::from_millis(300));
        frame(&mut scene, &mut screen);
    }
    if matches!(case, Case::Settings | Case::Image | Case::Diff) {
        println!("dispatch_ms={dispatch_ms:.3} first_frame_prepare_ms={:.3} total_ms={:.3}", transition[0], transition[2]);
    }
    let tree = scene.accessibility().unwrap();
    match case {
        Case::Settings => assert!(stage::has(&tree, Role::Dialog, "Settings")),
        Case::Image => assert!(stage::has(&tree, Role::Image, "Search latency")),
        Case::Diff => assert!(stage::has(&tree, Role::Button, "Show less")),
        Case::Collapsed | Case::Minimized => {
            assert!(scene.0.take_effects().iter().any(|e| matches!(e, Effect::WatchGit { roots, .. } if roots.is_empty())));
        }
        _ => {}
    }
    scene.2 = Some(case);
    for _ in 0..12 {
        frame(&mut scene, &mut screen);
    }
    paced_frames(&mut scene, &mut screen, case);
    if case != Case::Minimized {
        forced_frames(&mut scene, &mut screen, None, case.running() > 0);
    }
    if case == Case::Diff {
        let line = tree.nodes.iter().find(|n| n.name.contains("let new =")).unwrap();
        forced_frames(&mut scene, &mut screen, Some(stage::center(line.bounds)), false);
        let after = scene.accessibility().unwrap();
        assert!(after.nodes.iter().any(|n| n.name.contains("let new =")));
        assert!(!after.nodes.iter().any(|n| n.name == line.name));
    }
    println!("{}", serde_json::to_string(&syntra_lab::procstat::process(process::id()).unwrap()).unwrap());
}

#[test]
fn ten_quiet_background_cards_only_wake_for_the_elapsed_time() {
    let mut screen = Offscreen::new(1920, 1200, 1., false).unwrap();
    let (mut scene, updates) = fixture::workspace(Case::StaticTen);
    for update in updates {
        scene.0.update(update);
    }
    let tree = prepare_until(&mut scene, &mut screen, |tree, outcome| stage::has(tree, Role::Button, "Working  10") && outcome.next != Some(Duration::ZERO));
    verify_visible_projects(&tree);
    assert!(stage::has(&tree, Role::Button, "Working  10"));
    let next = frame(&mut scene, &mut screen).0.next;
    assert!(next.is_some_and(|delay| !delay.is_zero() && delay <= Duration::from_secs(1)));
}

#[test]
fn long_running_turn_shows_minutes_and_seconds() {
    let mut screen = Offscreen::new(1180, 740, 1., false).unwrap();
    let (mut scene, updates) = fixture::workspace_at(Case::One, syntra_core::records::Language::Russian, 1_897_000);
    for update in updates {
        scene.0.update(update);
    }
    prepare_until(&mut scene, &mut screen, |tree, _| stage::has(tree, Role::Status, "Работаю"));
    let pixels = screen.shot(&mut scene).unwrap();
    let tree = scene.accessibility().unwrap();
    assert!(stage::has(&tree, Role::Status, "Работаю") && stage::has(&tree, Role::Text, "31 мин "));
    assert!(!stage::has(&tree, Role::Text, "1897 с"));
    if let Some(folder) = env::var_os("SYNTRA_SHOTS") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::fs::File::create(std::path::Path::new(&folder).join("duration-ru.png")).unwrap();
        stage::png(file, 1180, 740, &pixels.rgba);
    }
}

#[test]
#[ignore = "cargo test --profile measure -p syntra --test redesign_perf -- --ignored --nocapture --test-threads=1"]
fn redesign_cost() {
    use Case::*;
    if cfg!(debug_assertions) {
        panic!("use --profile measure");
    }
    let cases = [Opaque, Transparent, One, Four, StaticTen, Ten, Twenty, Collapsed, Minimized, Git, Settings, Image, Diff];
    if let Ok(name) = env::var("SYNTRA_COST_CASE") {
        run(cases.into_iter().find(|c| format!("{c:?}") == name).unwrap());
        return;
    }
    let exe = env::current_exe().unwrap();
    for case in cases {
        let status = process::Command::new(&exe).args(["--ignored", "--nocapture", "--exact", "redesign_cost"]).env("SYNTRA_COST_CASE", format!("{case:?}")).status().unwrap();
        assert!(status.success(), "{case:?}");
    }
}
