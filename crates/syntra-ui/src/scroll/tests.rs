#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use crate::theme::DARK;
use std::time::Duration;
use syntra_gfx::{testing::TestText, text::Gfx};

struct Bench {
    gfx: Gfx<TestText>,
    start: Instant,
    clock: f64,
    scroll: Scroller,
    content: f32,
    view: f32,
    animate: bool,
    more: bool,
}

impl Bench {
    fn new(content: f32, view: f32) -> Self {
        let mut bench = Self { gfx: Gfx::new(TestText, 256), start: Instant::now(), clock: 0., scroll: Scroller::default(), content, view, animate: true, more: false };
        bench.scroll.layout(content, view);
        bench
    }

    fn turn(&mut self, dy: f32, precise: bool) -> bool {
        self.scroll.wheel(wheel((0., dy), precise, WheelStep::default()))
    }

    fn draw(&mut self, ms: f64) -> f64 {
        self.clock += ms;
        let now = self.start + Duration::from_secs_f64(self.clock / 1000.);
        let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut self.gfx, palette: DARK, scale: 1., text_scale: 1., now, now_ms: 0, pointer: None, russian: false, animate: self.animate, next_frame: None };
        self.scroll.frame(&mut ui, self.content, self.view);
        self.more = ui.next_frame.is_some();
        self.scroll.offset
    }

    fn settle(&mut self, ms: f64) -> Vec<f64> {
        let mut path = vec![self.draw(ms)];
        while self.more {
            path.push(self.draw(ms));
            assert!(path.len() < 2000);
        }
        path
    }
}

fn wheel(delta: (f32, f32), precise: bool, step: WheelStep) -> Wheel {
    Wheel::new(delta, precise, Mods::NONE, step, 1.).unwrap()
}

fn speeds(path: &[f64], ms: f64) -> Vec<f64> {
    path.windows(2).map(|pair| (pair[1] - pair[0]) * 1000. / ms).collect()
}

#[test]
fn one_notch_starts_at_once_and_settles_softly_on_a_whole_pixel() {
    let ms = 1000. / 240.;
    let mut bench = Bench::new(4000., 500.);
    assert!(bench.turn(-1., false));
    let path = bench.settle(ms);
    assert!(path[0] > 1., "{}", path[0]);
    assert!(path.windows(2).all(|pair| pair[1] >= pair[0]));
    assert_eq!(path.last(), Some(&66.));
    let elapsed = path.len() as f64 * ms;
    assert!((140. ..240.).contains(&elapsed), "{elapsed}");
    let speed = speeds(&path, ms);
    let peak = (0..speed.len()).max_by(|&a, &b| speed[a].total_cmp(&speed[b])).unwrap();
    assert!(peak as f64 * ms < 40., "{peak}");
    assert!(speed[peak..speed.len() - 1].windows(2).all(|pair| pair[1] <= pair[0] + 1.));
    assert!(speed[speed.len() - 2] < 60.);
    assert!(path[path.len() - 2] >= 65.);
}

#[test]
fn quick_notches_join_into_one_movement_without_losing_distance() {
    let ms = 1000. / 240.;
    let mut bench = Bench::new(9000., 500.);
    let mut path = vec![];
    for _ in 0..12 {
        bench.turn(-1., false);
        for _ in 0..12 {
            path.push(bench.draw(ms));
        }
    }
    let speed = speeds(&path, ms);
    let steady = &speed[48..];
    let (low, high) = steady.iter().fold((f64::MAX, 0f64), |(low, high), &v| (low.min(v), high.max(v)));
    assert!(low > 900. && high < 1700., "{low} {high}");
    assert!(speed.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 420.));
    path.extend(bench.settle(ms));
    assert_eq!(path.last(), Some(&792.));
}

#[test]
fn a_burst_within_one_frame_travels_the_full_distance() {
    let mut bench = Bench::new(90000., 500.);
    for _ in 0..30 {
        bench.turn(-1., false);
    }
    assert_eq!(bench.settle(1000. / 60.).last(), Some(&1980.));
    assert!(bench.clock < 400., "{}", bench.clock);
}

#[test]
fn turning_back_during_the_movement_reverses_within_two_frames() {
    let ms = 1000. / 120.;
    let mut bench = Bench::new(9000., 500.);
    bench.scroll.jump(3000.);
    for _ in 0..4 {
        bench.turn(-1., false);
    }
    for _ in 0..5 {
        bench.draw(ms);
    }
    let turned = bench.scroll.offset;
    assert!(turned < 3264.);
    bench.turn(1., false);
    let path = bench.settle(ms);
    assert!(path[0] - turned < 8. && path[1] < path[0] && path[2] < turned, "{turned} {path:?}");
    assert!(path.windows(2).all(|pair| pair[1] <= pair[0] + 0.5));
    assert!((path.last().unwrap() - (turned - 66.)).abs() <= 0.5);
}

#[test]
fn fractional_wheels_keep_their_total_and_answer_faster() {
    let ms = 1000. / 240.;
    let mut fine = Bench::new(4000., 500.);
    for _ in 0..8 {
        fine.turn(-0.125, false);
    }
    let path = fine.settle(ms);
    assert_eq!(path.last(), Some(&66.));
    let mut notch = Bench::new(4000., 500.);
    notch.turn(-1., false);
    assert!(path.len() * 3 < notch.settle(ms).len() * 2);
}

#[test]
fn touchpad_movement_is_applied_directly_and_never_continues_by_itself() {
    let mut bench = Bench::new(4000., 500.);
    let mut expected = 0.;
    for dy in [-0.1f32, -0.35, -0.02, 0.15, -0.4] {
        bench.turn(dy, true);
        expected -= f64::from(dy) * 66.;
        assert!((bench.scroll.offset - expected).abs() < 0.001);
        bench.draw(4.);
        assert!(!bench.more);
        assert!((bench.scroll.offset - expected).abs() < 0.001);
    }
}

#[test]
fn both_edges_stop_the_movement_and_ignore_further_notches() {
    let mut bench = Bench::new(700., 500.);
    for _ in 0..40 {
        bench.turn(-1., false);
    }
    let path = bench.settle(1000. / 144.);
    assert!(path.iter().all(|y| (0. ..=200.).contains(y)));
    assert_eq!(path.last(), Some(&200.));
    assert!(!bench.turn(-1., false));
    bench.draw(5.);
    assert!(!bench.more && !bench.scroll.moving());
    assert!(bench.turn(1., false));
    assert!(bench.draw(5.) < 200.);
    for _ in 0..40 {
        bench.turn(1., false);
    }
    let path = bench.settle(5.);
    assert!(path.iter().all(|y| (0. ..=200.).contains(y)));
    assert_eq!(path.last(), Some(&0.));
    assert!(!bench.turn(1., false));
}

#[test]
fn content_that_fits_never_moves() {
    let mut bench = Bench::new(480., 500.);
    assert!(!bench.turn(-1., false));
    assert!(!bench.turn(-0.5, true));
    assert_eq!(bench.draw(5.), 0.);
    assert!(!bench.more);
}

#[test]
fn content_can_shrink_and_grow_during_the_movement() {
    let mut bench = Bench::new(4000., 500.);
    bench.turn(-5., false);
    bench.draw(5.);
    bench.content = 620.;
    let path = bench.settle(5.);
    assert!(path.iter().all(|y| *y <= 120.));
    assert_eq!(path.last(), Some(&120.));
    bench.content = 530.;
    assert_eq!(bench.draw(5.), 30.);
    assert!(!bench.more);
    bench.turn(-1., false);
    bench.content = 4000.;
    assert!(!bench.more);
    assert!(bench.settle(5.).iter().all(|y| *y == 30.), "{}", bench.scroll.offset);
    bench.turn(-2., false);
    bench.draw(5.);
    bench.content = 9000.;
    bench.view = 300.;
    assert_eq!(bench.settle(5.).last(), Some(&162.));
}

#[test]
fn another_input_takes_over_at_once() {
    let mut bench = Bench::new(4000., 500.);
    bench.turn(-3., false);
    bench.draw(20.);
    bench.scroll.jump(900.);
    assert_eq!(bench.draw(5.), 900.);
    assert!(!bench.more);
    bench.turn(-1., false);
    bench.draw(20.);
    let before = bench.scroll.offset;
    bench.turn(0.5, true);
    assert!((bench.scroll.offset - before + 33.).abs() < 0.001);
    bench.draw(5.);
    assert!(!bench.more);
    bench.scroll.jump(0.);
    bench.turn(-1., false);
    bench.turn(-0.5, true);
    assert_eq!(bench.settle(5.).last(), Some(&99.));
}

#[test]
fn every_refresh_rate_follows_the_same_curve() {
    let sample = |hz: f64, at: f64| {
        let ms = 1000. / hz;
        let mut bench = Bench::new(9000., 500.);
        bench.turn(-2., false);
        bench.draw(0.);
        let mut before = (bench.clock, bench.scroll.offset);
        loop {
            let offset = bench.draw(ms);
            if bench.clock >= at {
                return before.1 + (offset - before.1) * (at - before.0) / (bench.clock - before.0);
            }
            before = (bench.clock, offset);
        }
    };
    for at in [30., 60., 100., 160.] {
        let reference = sample(1000., at);
        for hz in [60., 75., 120., 144., 165., 240.] {
            let offset = sample(hz, at);
            assert!((offset - reference).abs() < 2.5, "{hz} Hz at {at} ms: {offset} instead of {reference}");
        }
    }
    for hz in [30., 60., 75., 120., 144., 165., 240.] {
        let mut bench = Bench::new(9000., 500.);
        bench.turn(-2., false);
        assert_eq!(bench.settle(1000. / hz).last(), Some(&132.));
        assert!((140. ..290.).contains(&bench.clock), "{hz} Hz: {}", bench.clock);
    }
}

#[test]
fn uneven_frames_do_not_overshoot() {
    let mut bench = Bench::new(9000., 500.);
    bench.turn(-3., false);
    let mut last = 0.;
    for ms in [4., 33., 2., 18., 90., 1., 7., 45., 16., 300.] {
        let offset = bench.draw(ms);
        assert!(offset >= last && offset <= 198.);
        last = offset;
    }
    assert_eq!(bench.settle(16.).last(), Some(&198.));
}

#[test]
fn a_finished_movement_requests_no_frames_and_leaves_no_motion() {
    let mut bench = Bench::new(9000., 500.);
    bench.turn(-1., false);
    bench.settle(1000. / 240.);
    let frames = bench.clock / (1000. / 240.);
    assert!(frames < 60., "{frames}");
    for _ in 0..100 {
        assert_eq!(bench.draw(1000. / 240.), 66.);
        assert!(!bench.more && !bench.scroll.moving());
    }
    bench.turn(-1., false);
    assert!(bench.draw(1000. / 240.) < 72.);
}

#[test]
fn a_movement_left_in_the_background_does_not_replay_later() {
    let mut bench = Bench::new(9000., 500.);
    for _ in 0..10 {
        bench.turn(-1., false);
    }
    let left = bench.draw(5.);
    assert!((bench.draw(5000.) - left).abs() < 1.);
    assert!(!bench.more);
    for _ in 0..10 {
        bench.turn(-1., false);
    }
    let left = bench.draw(5.);
    bench.clock += 5000.;
    bench.turn(-1., false);
    assert!((bench.settle(5.).last().unwrap() - left - 66.).abs() <= 0.5);
}

#[test]
fn reduced_motion_moves_the_whole_distance_in_one_frame() {
    let mut bench = Bench::new(9000., 500.);
    bench.animate = false;
    bench.turn(-2., false);
    assert_eq!(bench.draw(5.), 132.);
    assert!(!bench.more);
    bench.scroll.nudge(-40.);
    assert_eq!(bench.draw(5.), 92.);
    bench.animate = true;
    bench.turn(-2., false);
    bench.draw(5.);
    bench.animate = false;
    assert_eq!(bench.draw(5.), 224.);
    assert!(!bench.more);
}

#[test]
fn painted_offsets_are_whole_pixels_in_every_frame() {
    let mut bench = Bench::new(9000.4, 500.3);
    bench.turn(-1., false);
    for _ in 0..80 {
        bench.draw(1000. / 240.);
        assert_eq!(bench.scroll.offset().fract(), 0.);
    }
    assert_eq!(bench.scroll.max().fract(), 0.);
}

#[test]
fn system_settings_choose_the_distance_of_a_notch() {
    let notch = |step, view| wheel((0., -1.), false, step).vertical(view);
    assert_eq!(notch(WheelStep::default(), 500.), 66.);
    assert_eq!(notch(WheelStep { lines: 1., chars: 3. }, 500.), 22.);
    assert_eq!(notch(WheelStep { lines: 10., chars: 3. }, 500.), 220.);
    assert_eq!(notch(WheelStep { lines: 0., chars: 3. }, 500.), 0.);
    assert!((notch(WheelStep { lines: WheelStep::PAGE, chars: 3. }, 500.) - 450.).abs() < 0.01);
    assert!((notch(WheelStep { lines: 100., chars: 3. }, 500.) - 450.).abs() < 0.01);
    assert!((notch(WheelStep::default(), 60.) - 54.).abs() < 0.01);
    assert_eq!(notch(WheelStep::default(), 4.), 22.);
    assert_eq!(wheel((0., -1.), true, WheelStep { lines: WheelStep::PAGE, chars: 3. }).vertical(500.), 66.);
    assert_eq!(wheel((1., 0.), false, WheelStep { lines: 3., chars: 6. }).horizontal(500.), 114.);
    let large = Wheel::new((0., -1.), false, Mods::NONE, WheelStep::default(), 1.5).unwrap();
    assert_eq!(large.vertical(500.), 99.);
}

#[test]
fn shift_and_tilt_select_the_axis() {
    let make = |delta, mods| Wheel::new(delta, false, mods, WheelStep::default(), 1.).unwrap();
    assert!(make((1., 0.), Mods::NONE).sideways());
    assert!(make((0., -1.), Mods::SHIFT).sideways());
    assert!(!make((0., -1.), Mods::NONE).sideways());
    assert!(!make((0.2, -1.), Mods::NONE).sideways());
    assert_eq!(make((0., -1.), Mods::SHIFT).along(500.), 57.);
    assert_eq!(make((-1., 0.), Mods::NONE).along(500.), -57.);
    assert_eq!(make((0., -1.), Mods::NONE).along(500.), 66.);
    for delta in [(0., 0.), (f32::NAN, 1.), (0., f32::INFINITY)] {
        assert!(Wheel::new(delta, false, Mods::NONE, WheelStep::default(), 1.).is_none());
    }
}

#[test]
fn following_a_moving_target_keeps_the_speed_and_arrives() {
    let mut bench = Bench::new(4000., 500.);
    let mut path = vec![];
    for step in 0..40 {
        bench.scroll.approach(if step < 8 { 300. } else { 420. });
        path.push(bench.draw(8.));
    }
    path.extend(bench.settle(8.));
    assert!(path.windows(2).all(|pair| pair[1] >= pair[0]));
    assert_eq!(path.last(), Some(&420.));
    bench.scroll.approach(420.);
    bench.draw(8.);
    assert!(!bench.more);
}

#[test]
fn rows_cover_the_view_and_the_cursor_stays_inside() {
    let mut scroll = Scroller::default();
    scroll.layout(1000., 100.);
    assert_eq!(scroll.rows(20., 50), 0..5);
    scroll.jump(30.);
    assert_eq!(scroll.rows(20., 50), 1..7);
    assert_eq!(scroll.within(0, 20.), 2);
    assert_eq!(scroll.within(4, 20.), 4);
    assert_eq!(scroll.within(40, 20.), 5);
    scroll.reveal(400., 420.);
    assert_eq!(scroll.offset(), 320.);
    scroll.reveal(340., 360.);
    assert_eq!(scroll.offset(), 320.);
    scroll.reveal(100., 120.);
    assert_eq!(scroll.offset(), 100.);
}
