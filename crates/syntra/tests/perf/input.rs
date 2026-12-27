use super::{Report, Samples, Stage, Start, ready, until};
use syntra::shell::Shell;
use syntra_gfx::{
    a11y::Role,
    input::{Event, Key, Mods, MouseButton},
    shell::{Application, FrameInfo, FrameOutcome, WindowCx},
    text::{Gfx, TextBackend},
};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Frames {
    cpu: Samples,
    draw: Samples,
}

impl Frames {
    fn frame(&mut self, stage: &mut Stage, input: impl FnOnce(&mut Stage)) {
        let start = Start::now();
        input(stage);
        stage.step(Duration::ZERO);
        self.finish(stage, &start);
    }

    fn finish(&mut self, stage: &mut Stage, start: &Start) {
        let prepared = start.elapsed();
        stage.screen.draw_and_wait().unwrap();
        self.draw.add(start);
        self.cpu.record(start, prepared);
    }

    fn report(self, report: &mut Report, cpu: &'static str, draw: &'static str) {
        report.push(cpu, self.cpu);
        report.push(draw, self.draw);
    }
}

fn press(s: &mut Stage, key: Key, mods: Mods) {
    for pressed in [true, false] {
        s.event(Event::Key { key, mods, pressed, repeat: false });
    }
}
fn down(s: &mut Stage, x: f32, y: f32) {
    s.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE });
}
fn up(s: &mut Stage, x: f32, y: f32) {
    s.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
}

struct Resize<'a>(&'a mut Shell, u32);
impl Application for Resize<'_> {
    fn start(&mut self, waker: std::sync::Arc<dyn syntra_gfx::shell::Waker>, cx: &mut dyn WindowCx) {
        self.0.start(waker, cx);
    }
    fn hit_area(&self, x: f32, y: f32) -> syntra_gfx::input::HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<syntra_gfx::a11y::Tree> {
        self.0.accessibility()
    }
    fn stop(&mut self) {
        self.0.stop();
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        self.0.event(e, cx);
    }
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        self.0.frame(gfx, FrameInfo { width: self.1 as f32, ..info })
    }
}

fn positions(s: &mut Stage) -> Vec<String> {
    let tree = s.tree();
    let list = tree.nodes.iter().find(|n| n.role == Role::List && n.name == "Chat 000").unwrap();
    tree.nodes.iter().filter(|n| n.parent == Some(list.id) && n.role == Role::ListItem).map(|n| n.name.clone()).collect()
}

pub fn interact(s: &mut Stage, report: &mut Report, first: &str, last: &str) {
    let doc = s.find(Role::List, "Chat 000").unwrap().bounds;
    let x = doc.right() - 6.;
    let y = doc.bottom() - 10.;
    let mut frames = Frames::default();
    let initial = positions(s);
    for _ in 0..100 {
        frames.frame(s, |s| s.event(Event::Wheel { x: doc.x + 10., y: doc.y + 80., dx: 0., dy: 2., precise: true, mods: Mods::NONE }));
    }
    assert_ne!(initial, positions(s));
    frames.report(report, "wheel.cpu", "wheel.draw");
    let mut frames = Frames::default();
    let mut random = 42u32;
    let mut seen = std::collections::HashSet::new();
    down(s, x, y);
    for _ in 0..100 {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        let y = doc.y + 12. + (doc.h - 24.) * (random as f32 / u32::MAX as f32);
        frames.frame(s, |s| s.event(Event::MouseMove { x, y, mods: Mods::NONE }));
        seen.insert(positions(s));
    }
    up(s, x, y);
    assert!(seen.len() > 3, "scrollbar drag did not move the document");
    frames.report(report, "drag.cpu", "drag.draw");
    let mut frames = Frames::default();
    for _ in 0..50 {
        for (key, position) in [(Key::Home, first), (Key::End, last)] {
            frames.frame(s, |s| press(s, key, Mods::NONE));
            until(s, |tree| ready(tree, "Chat 000", Some(position)));
        }
    }
    frames.report(report, "jump.cpu", "jump.draw");
    let mut frames = Frames::default();
    let mut switches = Samples::default();
    let mut history = Samples::default();
    for i in 0..102 {
        let (key, title) = if i % 2 == 0 { ('2', "Chat 004") } else { ('1', "Chat 000") };
        let start = Start::now();
        frames.frame(s, |s| press(s, Key::Char(key), Mods::CTRL));
        until(s, |tree| ready(tree, title, None));
        if i < 2 {
            frames = Frames::default();
        } else {
            switches.add(&start);
            if key == '1' {
                history.add(&start);
            }
        }
    }
    frames.report(report, "tab.cpu", "tab.draw");
    report.push("tab.visible", switches);
    report.push("history.visible", history);
    press(s, Key::Char('l'), Mods::CTRL);
    let mut frames = Frames::default();
    for _ in 0..100 {
        frames.frame(s, |s| s.event(Event::Text("x".into())));
    }
    assert!(s.tree().nodes.iter().any(|n| n.role == Role::Edit && n.value.as_ref().is_some_and(|v| v.len() == 100)));
    frames.report(report, "type.cpu", "type.draw");
    press(s, Key::Char('a'), Mods::CTRL);
    press(s, Key::Backspace, Mods::NONE);
    let mut frames = Frames::default();
    for i in 0..100 {
        let width = 1204 + i * 4;
        let start = Start::now();
        s.event(Event::Resized { width, height: 900 });
        s.screen.prepare(&mut Resize(&mut s.shell, width));
        frames.finish(s, &start);
        if i == 0 {
            assert!(s.find(Role::List, "Chat 000").unwrap().bounds.w < doc.w - 50.);
        }
    }
    frames.report(report, "rewrap.cpu", "rewrap.draw");
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmFlush() -> i32;
}

pub fn churn(s: &mut Stage, report: &mut Report) {
    for round in ["tabs.round1", "tabs.round2", "tabs.round3", "tabs.round4", "tabs.round5", "tabs.round6", "tabs.round7", "tabs.round8"] {
        let mut frames = Frames::default();
        for pane in 0..4 {
            for _ in 0..6 {
                frames.frame(s, |s| press(s, Key::Tab, Mods::CTRL));
            }
            for (key, mods) in [('t', Mods::CTRL), ('w', Mods::CTRL), ('t', Mods::CTRL_SHIFT), ('w', Mods::CTRL)] {
                frames.frame(s, |s| press(s, Key::Char(key), mods));
            }
            if pane < 3 {
                frames.frame(s, |s| press(s, Key::Right, Mods { ctrl: true, alt: true, shift: false }));
            }
        }
        for _ in 0..3 {
            frames.frame(s, |s| press(s, Key::Left, Mods { ctrl: true, alt: true, shift: false }));
        }
        report.push(round, frames.draw);
    }
}

use super::metrics::Memory;
use syntra::runtime::metrics;
use syntra_core::ids::SessionId;
use syntra_ui::transcript::observe_frames;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn extra(s: &mut Stage, report: &mut Report) {
    for (key, label) in [('f', "search.chat"), ('k', "search.all")] {
        let mut times = Samples::default();
        for i in 0..12 {
            s.ctrl(key);
            s.ctrl('a');
            let query = if i % 2 == 0 { "bookmark" } else { "identifier" };
            let start = Start::now();
            s.text(query);
            s.screen.draw_and_wait().unwrap();
            until(s, |tree| tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name.contains(query)));
            times.add(&start);
            s.key(Key::Escape, Mods::NONE);
        }
        report.push(label, times);
    }
    let mut split = Frames::default();
    for _ in 0..20 {
        split.frame(s, |s| press(s, Key::Char('d'), Mods::CTRL_SHIFT));
        assert_eq!(super::stage::nodes(&s.tree(), Role::TabList).len(), 5);
        s.ctrl('w');
        assert_eq!(super::stage::nodes(&s.tree(), Role::TabList).len(), 4);
    }
    split.report(report, "split.cpu", "split.draw");
    let divider = super::stage::nodes(&s.tree(), Role::Splitter).into_iter().find(|n| n.bounds.h > n.bounds.w).unwrap().bounds;
    let (x, y) = super::stage::center(divider);
    let initial = s.pane(0);
    let mut drag = Frames::default();
    down(s, x, y);
    for i in 1..=60 {
        let dx = if i <= 30 { i } else { 60 - i };
        drag.frame(s, |s| s.event(Event::MouseMove { x: x + dx as f32, y, mods: Mods::NONE }));
        if i == 30 {
            assert_ne!(initial, s.pane(0))
        }
    }
    up(s, x, y);
    drag.report(report, "divider.cpu", "divider.draw");
    let doc = s.node(Role::List, "Chat 000").bounds;
    s.click_at(doc.x + 10., doc.y + 30.);
    s.key(Key::Home, Mods::NONE);
    until(s, |tree| tree.nodes.iter().any(|n| n.role == Role::Text && n.name.contains("Проверь изменения") && doc.contains(n.bounds.x, n.bounds.y)));
    let t = s.tree();
    let mut texts = t.nodes.iter().filter(|n| n.role == Role::Text && doc.contains(n.bounds.x, n.bounds.y) && n.bounds.bottom() < doc.bottom());
    let a = texts.find(|n| n.name.contains("Проверь изменения")).unwrap();
    let b = texts.rfind(|n| n.parent != a.parent && n.bounds.y > a.bounds.bottom()).unwrap();
    let mut selections = Frames::default();
    for _ in 0..30 {
        selections.frame(s, |s| {
            down(s, a.bounds.x + 1., a.bounds.y + 6.);
            let x = b.bounds.right() - 2.;
            let y = b.bounds.y + 6.;
            s.event(Event::MouseMove { x, y, mods: Mods::NONE });
            up(s, x, y);
        });
    }
    selections.report(report, "selection.cpu", "selection.draw");
    s.ctrl('c');
    let deadline = Instant::now() + Duration::from_secs(3);
    while s.desk.clipboard.is_none() {
        assert!(Instant::now() < deadline);
        s.step(Duration::from_millis(10));
    }
    let copied = s.desk.clipboard.as_ref().unwrap();
    assert!(copied.contains("изменения") && copied.contains('\n'), "{copied}");
    s.key(Key::End, Mods::NONE);
}

pub fn memory(label: &str) {
    let family = syntra_lab::procstat::processes(std::process::id(), true).unwrap();
    println!("memory {label} {}", serde_json::to_string(&family).unwrap());
}

pub fn idle(s: &mut Stage) {
    let start = Instant::now();
    while let Some(left) = Duration::from_secs(5).checked_sub(start.elapsed()) {
        s.step(left);
        s.screen.draw_and_wait().unwrap();
    }
}

fn shown(id: SessionId) {
    assert!((100..104).contains(&id.0), "hidden transcript {id:?}");
    SEEN.set(SEEN.get() | 1 << (id.0 - 100));
}
thread_local! {static SEEN:std::cell::Cell<u8>=const{std::cell::Cell::new(0)};}

pub fn stream(s: &mut Stage, report: &mut Report, rate: usize) -> Vec<String> {
    let slow = rate == 500;
    let seconds = if slow { 20 } else { 3 };
    let (started, deltas, ended) = metrics::counts();
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() + 3000;
    let origin = Instant::now() + Duration::from_secs(3);
    let commands: Vec<_> = (0..24).map(|lane| format!("replay {rate} {lane} {epoch}")).collect();
    for tab in (0..6).rev() {
        for pane in 0..4 {
            let edit = s.in_pane(pane, Role::Edit, "");
            s.hit(edit.bounds);
            s.ctrl((b'1' + tab as u8) as char);
            let lane = 4 * tab + pane;
            until(s, |tree| tree.nodes.iter().any(|n| n.role == Role::List && n.name == format!("Chat {lane:03}")));
            s.say(pane, &commands[lane]);
        }
    }
    while metrics::counts().0 < started + 24 {
        assert!(Instant::now() < origin, "late starts {:?} {}", metrics::counts(), super::stage::describe(&s.tree()));
        s.step(Duration::from_millis(5));
    }
    assert!(Instant::now() < origin);
    until(s, |t| super::stage::count(t, Role::Button, "Stop") == 4);
    let doc = s.node(Role::List, "Chat 000").bounds;
    let edit = s.in_pane(1, Role::Edit, "").bounds;
    s.hit(edit);
    let family = syntra_lab::procstat::processes(std::process::id(), true).unwrap();
    assert!(family.len() > 1 && Instant::now() < origin);
    let mut tree_private = 0;
    let mut peak = Memory::default();
    let mut frames = Frames::default();
    let mut input = Frames::default();
    let mut scroll = Frames::default();
    let mut typed = 0usize;
    let mut moved = 0;
    let mut before = None;
    let mut tick = 0usize;
    let mut bins = Vec::new();
    let mut prev = deltas;
    SEEN.set(0);
    observe_frames(Some(shown));
    while let Some(wait) = origin.checked_duration_since(Instant::now()) {
        s.step(wait);
    }
    while origin.elapsed() < Duration::from_secs(seconds) {
        // SAFETY: DwmFlush takes no pointers and waits only for the compositor.
        assert_eq!(unsafe { DwmFlush() }, 0);
        let at = origin.elapsed();
        let start = Start::now();
        let mut action = None;
        if slow && (5..15).contains(&at.as_secs()) && tick.is_multiple_of(3) {
            s.event(Event::Wheel { x: doc.x + 10., y: doc.y + 80., dx: 0., dy: 2., precise: true, mods: Mods::NONE });
            moved += 1;
            action = Some(&mut scroll);
        } else if tick % 5 == 1 {
            if typed.is_multiple_of(2) {
                s.event(Event::Text("x".into()))
            } else {
                press(s, Key::Backspace, Mods::NONE)
            }
            typed += 1;
            action = Some(&mut input);
        }
        s.step(Duration::ZERO);
        let cpu = start.elapsed();
        s.screen.draw_and_wait().unwrap();
        let elapsed = start.elapsed();
        frames.cpu.record(&start, cpu);
        frames.draw.record(&start, elapsed);
        if let Some(action) = action {
            action.cpu.record(&start, cpu);
            action.draw.record(&start, elapsed);
        }
        peak.peak();
        if tick.is_multiple_of(24) {
            let committed = family.iter().map(|p| syntra_lab::procstat::memory(p.pid).private_bytes.unwrap()).sum::<u64>();
            tree_private = tree_private.max(committed);
        }
        if tick == 0 {
            before = Some(positions(s))
        }
        if typed == 1 && tick == 1 {
            assert!(s.in_pane(1, Role::Edit, "").value.is_some_and(|v| v == "x"))
        }
        if at.as_secs() < seconds && at.as_secs() as usize > bins.len() {
            let n = metrics::counts().1;
            bins.push(n - prev);
            prev = n;
        }
        tick += 1;
    }
    observe_frames(None);
    assert_eq!(SEEN.get(), 15);
    bins.push(metrics::counts().1 - prev);
    println!("rate={rate} seconds={:.3} bins={bins:?} peak={} tree_private={tree_private} queues={:?}", origin.elapsed().as_secs_f64(), serde_json::to_string(&peak).unwrap(), metrics::peaks());
    assert_eq!(bins.len(), seconds as usize);
    assert!(bins.iter().all(|n| *n > 0));
    if slow {
        assert!(moved > 0 && before.unwrap() != positions(s));
        assert!(s.find(Role::Button, "Jump to latest").is_some());
        scroll.report(report, "scroll.live.cpu", "scroll.live.draw");
        frames.report(report, "stream.cpu", "stream.draw");
        input.report(report, "input.live.cpu", "input.live.draw");
    } else {
        frames.report(report, "burst.cpu", "burst.draw");
        input.report(report, "input.burst.cpu", "input.burst.draw");
    }
    while metrics::counts().2 < ended + 24 {
        assert!(origin.elapsed() < Duration::from_secs(seconds + 8), "stalled {:?}", metrics::counts());
        s.step(Duration::from_millis(2));
    }
    println!("drained={:.3} counts={:?}", origin.elapsed().as_secs_f64(), metrics::counts());
    assert_eq!(metrics::counts(), (started + 24, deltas + rate * seconds as usize, ended + 24));
    until(s, |t| super::stage::count(t, Role::Button, "Send") == 4);
    if typed % 2 == 1 {
        s.key(Key::Backspace, Mods::NONE);
    }
    if slow {
        s.click(Role::Button, "Jump to latest");
    }
    memory(if slow { "stream" } else { "burst" });
    commands
}

pub fn indexed(report: &mut Report, last: &str, path: &std::path::Path) {
    use std::sync::{Arc, mpsc};
    struct Wake(mpsc::SyncSender<()>);
    impl syntra_gfx::shell::Waker for Wake {
        fn wake(&self) {
            let _ = self.0.try_send(());
        }
    }
    let mut device = syntra_windows::Offscreen::new(1600, 900, 1., false).unwrap();
    let mut samples = Samples::default();
    for _ in 0..20 {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut desk = super::stage::Desk::default();
        let start = Start::now();
        let mut shell = Shell::new(false);
        shell.start(Arc::new(Wake(sender)), &mut desk);
        for event in [Event::Resized { width: 1600, height: 900 }, Event::ScaleChanged(1.), Event::Focus(true), Event::Visible(true)] {
            shell.event(event, &mut desk);
        }
        let mut closing = false;
        while !desk.quit {
            assert!(start.elapsed() < Duration::from_secs(5), "indexed viewport {last}");
            if receiver.recv_timeout(Duration::from_millis(1)).is_ok() {
                shell.event(Event::Wake, &mut desk)
            }
            shell.event(Event::Timer, &mut desk);
            device.prepare(&mut shell);
            if !closing {
                device.draw_and_wait().unwrap();
                if shell.accessibility().is_some_and(|tree| ready(&tree, "Chat 000", Some(last))) {
                    samples.add(&start);
                    closing = true;
                    shell.event(Event::CloseRequested, &mut desk);
                }
            }
        }
        assert!(closing);
        drop(shell);
        super::released(path);
    }
    report.push("indexed.viewport", samples);
}
