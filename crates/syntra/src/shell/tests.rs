use super::*;
use syntra_gfx::input::CursorIcon;
use syntra_gfx::shell::Placement;
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Default)]
struct Counter {
    requests: usize,
    redraws: usize,
    activations: usize,
}

impl WindowCx for Counter {
    fn activate(&mut self) {
        self.activations += 1;
    }
    fn attention(&mut self) {
        self.requests += 1;
    }
    fn request_frame(&mut self) {
        self.redraws += 1;
    }
    fn set_cursor(&mut self, _: CursorIcon) {}
    fn capture_pointer(&mut self, _: bool) {}
    fn set_title(&mut self, _: &str) {}
    fn hide(&mut self) {}
    fn minimize(&mut self) {}
    fn toggle_maximize(&mut self) {}
    fn placement(&self) -> Option<Placement> {
        None
    }
    fn drag_threshold(&self) -> f32 {
        4.
    }
    fn request_clipboard(&mut self, _: u64) {}
    fn set_clipboard_text(&mut self, _: &str) -> bool {
        false
    }
    fn set_clipboard_png(&mut self, _: &[u8]) -> bool {
        false
    }
    fn open_url(&mut self, _: &str) -> bool {
        false
    }
    fn open_path(&mut self, _: &Path) -> bool {
        false
    }
    fn reveal_path(&mut self, _: &Path) -> bool {
        false
    }
    fn pick_files(&mut self, _: u64, _: &str, _: bool) {}
    fn pick_save(&mut self, _: u64, _: &str, _: &str) {}
    fn announce(&mut self, _: &str, _: bool) {}
    fn quit(&mut self) {}
}

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Waker for WakeCount {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn review_minimized_no_self_wake_before_runtime_arrives() {
    let mut shell = Shell::new(false);
    let mut cx = Counter::default();
    let waker = Arc::new(WakeCount::default());
    shell.waker = Some(waker.clone());
    let (_boot, boot) = bounded(1);
    shell.boot = Some(boot);
    let (tx, rx) = bounded(4);
    shell.updates = Some(rx);
    shell.event(Event::Visible(false), &mut cx);
    for _ in 0..4 {
        assert!(tx.try_send(Update::Targets(vec![])).is_ok());
    }
    shell.event(Event::Wake, &mut cx);
    assert_eq!(waker.0.load(Ordering::Relaxed), 0);
}

#[test]
fn a_late_opener_failure_reaches_the_window() {
    let mut shell = Shell::new(false);
    let mut cx = Counter::default();
    let (asks, received) = bounded(1);
    shell.asks = Some(received);
    shell.event(Event::Wake, &mut cx);
    assert_eq!(cx.redraws, 0);
    asks.send(Ask::Failed("The browser did not open")).unwrap();
    shell.event(Event::Wake, &mut cx);
    assert!(cx.redraws > 0 && asks.is_empty());
}

#[test]
fn a_notification_click_does_not_restore_the_window_during_shutdown() {
    use crate::notifications::Response;
    let mut shell = Shell::new(false);
    let mut cx = Counter::default();
    let (requests, _pending) = bounded(4);
    let (clicks, responses) = bounded(4);
    shell.desktop = Some(Desktop::connected(requests, responses));
    assert!(clicks.try_send(Response::Activate(None)).is_ok());
    shell.settle(&mut cx);
    assert_eq!(cx.activations, 1);
    shell.app.event(Event::CloseRequested, &mut cx);
    assert!(shell.app.should_hide());
    assert!(clicks.try_send(Response::Activate(None)).is_ok());
    assert!(clicks.try_send(Response::ActivateWith(None, "token".into())).is_ok());
    shell.settle(&mut cx);
    assert!(clicks.is_empty());
    assert_eq!(cx.activations, 1);
}
