use super::{Report, Samples, Stage, Start, ready, until};
use melro::shell::Shell;
use melro_gfx::{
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
    fn start(&mut self, waker: std::sync::Arc<dyn melro_gfx::shell::Waker>, cx: &mut dyn WindowCx) {
        self.0.start(waker, cx);
    }
    fn hit_area(&self, x: f32, y: f32) -> melro_gfx::input::HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<melro_gfx::a11y::Tree> {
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

pub fn stream(s: &mut Stage, report: &mut Report, command: &str) {
    let editors: Vec<_> = s.tree().nodes.into_iter().filter(|n| n.role == Role::Edit).collect();
    assert_eq!(editors.len(), 4);
    for editor in editors {
        assert!(editor.value.unwrap_or_default().is_empty());
        let x = editor.bounds.x + 10.;
        let y = editor.bounds.y + 10.;
        down(s, x, y);
        up(s, x, y);
        s.event(Event::Text(command.into()));
        press(s, Key::Enter, Mods::NONE);
        s.step(Duration::ZERO);
    }
    until(s, |tree| tree.nodes.iter().filter(|n| n.role == Role::Button && n.name == "Stop").count() == 4 && tree.nodes.iter().filter(|n| n.role == Role::Text && n.name.starts_with("start word")).count() >= 4);
    let mut frames = Frames::default();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2400) {
        // SAFETY: DwmFlush waits for the compositor without accessing caller memory.
        assert_eq!(unsafe { DwmFlush() }, 0);
        frames.frame(s, |_| {});
    }
    if command == "stream" {
        frames.report(report, "stream.cpu", "stream.draw");
    } else {
        frames.report(report, "burst.cpu", "burst.draw");
    }
    until(s, |tree| tree.nodes.iter().filter(|n| n.role == Role::Button && n.name == "Send").count() == 4);
    s.settle();
}
