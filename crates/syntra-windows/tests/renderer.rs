#![cfg(windows)]
use syntra_gfx::{shell::*, input::*, render::*, text::*, a11y::Tree};
use syntra_windows::*;
use std::sync::Arc;

#[derive(Default)]
struct Scene {
    waker: Option<Arc<dyn Waker>>,
    frames: usize,
    timer: bool,
    timed: bool,
}
impl Application for Scene {
    fn start(&mut self, w: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        self.waker = Some(w);
    }
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        if matches!(e, Event::Timer) {
            self.timed = true;
        }
        if matches!(e, Event::Wake) {
            cx.quit();
        }
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        self.frames += 1;
        g.dl.clear = Color::rgb(0x102030);
        let style = FontStyle::new(FontFamily::Ui, 24., false);
        g.text(2., 30., "Hello Привет", style, Color::rgb(0xffffff), 300.);
        g.text(2., 70., "🙂", style, Color::rgb(0xffffff), 100.);
        if g.textures.get(1).is_none() {
            assert!(g.textures.insert(1, 1, 1, vec![255, 0, 0, 255]).is_ok());
            assert!(g.textures.insert(2, 1, 1, vec![0, 255, 0, 255]).is_ok());
        }
        let r = Rect::new(150., 50., 50., 50.);
        g.image(1, r);
        g.image(2, r.inset(10., 10.));
        g.image(1, r.inset(15., 15.));
        if self.timer && !self.timed {
            return FrameOutcome { next: Some(std::time::Duration::from_millis(5)), ime: None };
        }
        if let Some(w) = &self.waker {
            w.wake();
        }
        FrameOutcome::default()
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn stop(&mut self) {
        assert!(!self.timer || self.timed && self.frames >= 2);
    }
}
#[test]
fn arabic_punctuation_and_grapheme_boundaries() {
    let style = FontStyle::new(FontFamily::Ui, 20., false);
    let mut gfx = Gfx::new(DWriteText::new().unwrap(), 128);
    let arabic = "هدوء.";
    let w = gfx.measure(arabic, style);
    assert!(w > 0.);
    assert!((gfx.caret_x(arabic, style, 0) - w).abs() < 0.1);
    assert!(gfx.caret_x(arabic, style, arabic.len()).abs() < 0.1);
    assert_eq!(gfx.hit(arabic, style, 0.), arabic.len());
    let emoji = "👨‍👩‍👧‍👦";
    for x in 0..50 {
        assert!([0, emoji.len()].contains(&gfx.hit(emoji, style, x as f32)));
    }
}

#[test]
fn warp_text_and_textures() {
    let result = render_offscreen(&mut Scene::default(), 300, 100, 1., true).unwrap();
    let pixel = |x: usize, y: usize| &result.rgba[(300 * y + x) * 4..(300 * y + x + 1) * 4];
    assert_eq!(pixel(0, 0), [16, 32, 48, 255]);
    assert_eq!(pixel(151, 51), [255, 0, 0, 255]);
    assert_eq!(pixel(161, 61), [0, 255, 0, 255]);
    assert_eq!(pixel(171, 71), [255, 0, 0, 255]);
    assert!(result.rgba[..300 * 40 * 4].as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count() > 150);
    assert!((45..80).any(|y| (0..40).any(|x| {
        let p = pixel(x, y);
        p[0] > 180 && p[2] < 100
    })));
}
#[test]
fn hidden_window_renders_and_wakes() {
    run(Scene { timer: true, ..Default::default() }, WindowOptions { title: "Syntra smoke".into(), width: 300., height: 120., min_width: 100., min_height: 80., placement: None, visible: false }).unwrap();
}
