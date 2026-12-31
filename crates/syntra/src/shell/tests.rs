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
fn a_minimized_window_is_woken_at_the_reset_deadline() {
    let waker = Arc::new(WakeCount::default());
    let alarm = Alarm::set(wall_clock() + 150, waker.clone()).unwrap();
    assert_eq!(waker.0.load(Ordering::Relaxed), 0);
    let until = Instant::now() + Duration::from_secs(10);
    while waker.0.load(Ordering::Relaxed) == 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(waker.0.load(Ordering::Relaxed), 1);
    assert!(wall_clock() >= alarm.deadline);
    let cancelled = Alarm::set(wall_clock() + 150, waker.clone()).unwrap();
    drop(cancelled);
    thread::sleep(Duration::from_millis(400));
    assert_eq!(waker.0.load(Ordering::Relaxed), 1);
}

#[test]
fn startup_failures_use_the_system_language_until_the_profile_loads() {
    for (russian_system, expected) in [(true, "Не открыто"), (false, "Not opened")] {
        let mut shell = Shell::new(russian_system);
        let (tx, rx) = bounded(1);
        shell.boot = Some(rx);
        assert!(tx.send(Boot::Failed(phrase!("Not opened", "Не открыто").into())).is_ok());
        shell.event(Event::Wake, &mut Counter::default());
        let mut gfx = Gfx::new(syntra_gfx::testing::TestText, 512);
        shell.app.frame(&mut gfx, FrameInfo { width: 900., height: 700., scale: 1., now: Instant::now(), maximized: false, focused: true });
        assert!(shell.app.accessibility().unwrap().nodes.iter().any(|node| node.name == expected));
    }
}

#[test]
fn shutdown_releases_the_single_instance_claim_and_never_detaches_again() -> std::io::Result<()> {
    use crate::owner::Owner;
    let key = std::env::temp_dir().join(format!("shell-owner-{}", syntra_core::ids::NativeId::unique().as_str()));
    let mut shell = Shell::new(false).with_owner(Owner::open(&key)?);
    let mut cx = Counter::default();
    assert!(Owner::open(&key)?.is_none());
    shell.event(Event::SessionEnding, &mut cx);
    assert!(shell.hidden && !shell.detached);
    assert!(Owner::open(&key)?.is_some());
    shell.event(Event::CloseRequested, &mut cx);
    shell.event(Event::Wake, &mut cx);
    assert!(shell.hidden && !shell.detached);
    Ok(())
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

#[test]
fn a_window_that_cannot_be_reopened_is_never_detached() {
    for reachable in [true, false] {
        for kept in [true, false] {
            assert_eq!(closing(true, false, reachable, kept), if kept { Closing::Confirm } else { Closing::Keep });
            assert_eq!(closing(true, true, reachable, kept), if reachable { Closing::Detach } else { Closing::Unreachable });
            assert_eq!([closing(false, true, reachable, kept), closing(false, false, reachable, kept)], [Closing::Quit, Closing::Quit]);
        }
    }
}

#[test]
fn returning_to_a_kept_window_lets_it_be_minimized_again() {
    let mut shell = Shell::new(false);
    let mut cx = Counter::default();
    shell.initialized = true;
    shell.kept = true;
    shell.event(Event::Visible(false), &mut cx);
    assert!(shell.kept);
    shell.event(Event::Visible(true), &mut cx);
    assert!(!shell.kept);
}

#[cfg(windows)]
#[test]
fn detached_window_ignores_resize_and_toast_delivery_until_explicit_activation() {
    let mut shell = Shell::new(false);
    let mut cx = Counter::default();
    let (send, receive) = bounded(4);
    shell.connect_notifications(bounded(2).0, receive);
    shell.initialized = true;
    shell.detached = true;
    shell.shown = false;
    assert!(send.send(NotificationResponse::Access(syntra_ui::app::notifications::Access::Available)).is_ok());
    for event in [Event::Visible(true), Event::Focus(true), Event::Wake, Event::CloseRequested] {
        shell.event(event, &mut cx);
        assert!(shell.detached && !shell.shown);
        assert_eq!(cx.activations, 0);
    }
    assert!(send.send(NotificationResponse::Activate(None)).is_ok());
    shell.event(Event::Wake, &mut cx);
    assert!(!shell.detached && shell.shown);
    assert_eq!(cx.activations, 1);
    shell.event(Event::TrayOpen, &mut cx);
    assert_eq!(cx.activations, 1);
    shell.detached = true;
    shell.event(Event::TrayOpen, &mut cx);
    assert_eq!(cx.activations, 2);
}
