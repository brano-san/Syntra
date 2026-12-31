use super::*;
use super::super::{Host, run, wide};
use syntra_gfx::{
    shell::*,
    text::{Gfx, TextBackend},
    input::{HitArea, Mods},
    a11y::Tree,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows_core::PCWSTR;

fn enter(mods: Mods) -> Event {
    Event::Key { key: Key::Enter, mods, pressed: true, repeat: false }
}

#[test]
fn review_timeout_preserves_enter_and_line_breaks_in_order() {
    let jobs = Jobs::new().unwrap();
    let (reader, _requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    let mut queue = VecDeque::from([Event::Text("next".into()), enter(Mods::NONE), enter(Mods::SHIFT), enter(Mods::CTRL), Event::Text("!".into())]);
    assert_eq!(jobs.next_event(&mut queue), None);
    jobs.reads.borrow_mut()[0].deadline = Instant::now();
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(17)));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("next".into())));
    assert!(jobs.held_after_failure.get());
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::SHIFT)));
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::CTRL)));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("!".into())));
    assert_eq!(jobs.next_event(&mut queue), None);
    queue.push_back(enter(Mods::NONE));
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
    assert!(!jobs.held_after_failure.get());
}

#[test]
fn a_mark_keeps_its_place_behind_held_input_and_before_later_input() {
    let jobs = Jobs::new().unwrap();
    let (reader, _requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    let mut queue = VecDeque::new();
    assert!(jobs.queue_read(17));
    assert!(!jobs.mark_held(&mut queue));
    queue.extend([Event::Text("before".into()), enter(Mods::NONE), Event::Wake]);
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert!(jobs.mark_held(&mut queue));
    queue.push_back(Event::Text("after".into()));
    assert_eq!(jobs.next_event(&mut queue), None);
    jobs.complete(17, ClipboardContent { text: Some("pasted".into()), ..Default::default() });
    assert!(matches!(jobs.next_event(&mut queue), Some(Event::Clipboard { token: 17, .. })));
    for expected in [Event::Text("before".into()), enter(Mods::NONE), Event::InputCaughtUp, Event::Text("after".into())] {
        assert_eq!(jobs.next_event(&mut queue), Some(expected));
    }
    assert_eq!(jobs.next_event(&mut queue), None);
}

#[test]
fn failed_paste_guard_ends_at_the_original_queue_boundary() {
    for failures in [1, 2] {
        for empty in [true, false] {
            let jobs = Jobs::new().unwrap();
            let mut queue: VecDeque<_> = (1..=failures).map(failed_read).collect();
            if !empty {
                queue.extend([Event::Text("first".into()), Event::Wake, enter(Mods::NONE)]);
            }
            for token in 1..=failures {
                assert_eq!(jobs.next_event(&mut queue), Some(failed_read(token)));
            }
            queue.push_back(enter(Mods::NONE));
            if !empty {
                assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("first".into())));
                assert!(jobs.held_after_failure.get());
                assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
                assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
                assert!(jobs.held_after_failure.get());
            }
            assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
            assert!(!jobs.held_after_failure.get());
            assert_eq!(jobs.next_event(&mut queue), None);
        }
    }
}

#[test]
fn review_queued_pastes_expire_even_if_the_reader_never_returns() {
    let jobs = Jobs::new().unwrap();
    let (reader, requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    assert!(jobs.queue_read(18));
    assert_eq!(requests.try_recv(), Ok(17));
    let mut queue = VecDeque::new();
    jobs.reads.borrow_mut()[0].deadline = Instant::now();
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(17)));
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(18)));
    assert!(!jobs.queue_read(19));
    assert!(requests.try_recv().is_err());
    jobs.complete(17, ClipboardContent { text: Some("late".into()), ..Default::default() });
    assert_eq!(jobs.next_event(&mut queue), None);
    assert!(jobs.queue_read(20));
    assert_eq!(requests.try_recv(), Ok(20));
}

#[test]
fn review_failed_read_preserves_click_focus_and_accessibility_actions() {
    for failed in [true, false] {
        let jobs = Jobs::new().unwrap();
        let (reader, _requests) = sync_channel(1);
        jobs.reader.replace(Some(reader));
        assert!(jobs.queue_read(17));
        let held = [
            Event::MouseDown { button: MouseButton::Left, clicks: 1, x: 2., y: 1., mods: Mods::NONE },
            Event::MouseUp { button: MouseButton::Left, x: 2., y: 1., mods: Mods::NONE },
            Event::Key { key: Key::Char('a'), mods: Mods::CTRL, pressed: true, repeat: false },
            Event::Text("other chat".into()),
            Event::A11yInvoke(1),
            Event::Key { key: Key::Space, mods: Mods::NONE, pressed: true, repeat: false },
            Event::Text(" ".into()),
            enter(Mods::CTRL_SHIFT),
        ];
        let mut queue = VecDeque::from(held.clone());
        jobs.complete(17, ClipboardContent { failed, ..Default::default() });
        assert_eq!(jobs.next_event(&mut queue), Some(failed_read(17)));
        for event in held {
            assert_eq!(jobs.next_event(&mut queue), Some(event));
            assert!(jobs.held_after_failure.get());
        }
        assert_eq!(jobs.next_event(&mut queue), None);
    }
}

#[test]
fn review_deferred_image_preserves_its_deadline_and_drops_late_results() {
    let jobs = Jobs::new().unwrap();
    let (reader, requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    assert_eq!(requests.try_recv(), Ok(17));
    let text_deadline = jobs.deadline().unwrap();
    jobs.defer(17);
    let image_deadline = jobs.deadline().unwrap();
    assert!(image_deadline > text_deadline);
    let mut queue = VecDeque::from([Event::Text("typing".into()), enter(Mods::NONE), Event::Wake]);
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("typing".into())));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert_eq!(jobs.next_event(&mut queue), None);
    assert!(jobs.queue_read(18));
    jobs.reads.borrow_mut()[1].deadline = Instant::now();
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(18)));
    assert_eq!(jobs.deadline(), Some(image_deadline));
    jobs.reads.borrow_mut()[0].deadline = Instant::now();
    jobs.complete(17, ClipboardContent { png: Some(vec![1]), ..Default::default() });
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(17)));
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
    assert_eq!(jobs.next_event(&mut queue), None);
    assert_eq!(jobs.deadline(), None);
    assert!(requests.try_recv().is_err());
}

#[test]
fn short_text_is_ready_before_the_next_key_and_other_formats_stay_queued() {
    let jobs = Jobs::new().unwrap();
    let (reader, requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    let mut queue = VecDeque::from([Event::Text("next".into()), enter(Mods::NONE), Event::Wake, Event::Timer]);
    assert_eq!(requests.try_recv(), Ok(17));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Timer));
    assert_eq!(jobs.next_event(&mut queue), None);
    for token in 18..=32 {
        assert!(jobs.queue_read(token));
    }
    assert!(!jobs.queue_read(33));
    assert!(requests.try_recv().is_err());
    for token in 17..=32 {
        if token > 17 {
            assert_eq!(requests.try_recv(), Ok(token));
        }
        let content = ClipboardContent { text: Some(token.to_string()), ..Default::default() };
        jobs.complete(token, content.clone());
        assert_eq!(jobs.next_event(&mut queue), Some(Event::Clipboard { token, content }));
    }
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("next".into())));
    assert_eq!(jobs.next_event(&mut queue), Some(enter(Mods::NONE)));
}

#[derive(Default)]
struct Paste {
    frames: usize,
    woke: bool,
    events: Vec<Event>,
    released: Option<SyncSender<()>>,
}

impl Application for Paste {
    fn start(&mut self, waker: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        // SAFETY: This test window belongs to the calling thread and has a live Host<Paste>.
        let host = unsafe {
            let hwnd = FindWindowW(PCWSTR(wide(&format!("Syntra-{}", GetCurrentThreadId())).as_ptr()), None).unwrap();
            &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host<Paste>)
        };
        let jobs = &host.state.jobs;
        let (tx, rx) = sync_channel(1);
        self.released = Some(tx);
        let source = reader(jobs.replies.clone(), move |_, token, replies| {
            if token == 17 {
                waker.wake();
                rx.recv_timeout(Duration::from_secs(5)).ok()?;
            } else {
                replies.post(Reply::Deferred(token));
            }
            Some(ClipboardContent { text: Some("Привет 🙂".into()), ..Default::default() })
        })
        .unwrap();
        jobs.reader.replace(Some(source));
        assert!(jobs.queue_read(17));
        host.state.send(Event::Text("next".into()));
        super::super::tests::finish_after(6000, 98);
    }

    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        match event {
            Event::Wake => {
                self.woke = true;
                cx.request_frame();
            }
            Event::Clipboard { token: 18, .. } | Event::CloseRequested => cx.quit(),
            Event::Text(_) => cx.request_clipboard(18),
            _ => {}
        }
        if matches!(event, Event::Clipboard { .. } | Event::Text(_)) {
            self.events.push(event);
        }
    }

    fn frame<B: TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        self.frames += 1;
        if self.woke {
            if let Some(released) = self.released.take() {
                let _ = released.try_send(());
            }
        }
        FrameOutcome::default()
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn stop(&mut self) {
        assert!(self.woke && self.frames >= 2);
        let paste = |token| Event::Clipboard { token, content: ClipboardContent { text: Some("Привет 🙂".into()), ..Default::default() } };
        assert_eq!(self.events, [paste(17), Event::Text("next".into()), paste(18)]);
    }
}

#[test]
fn delayed_owner_allows_wake_and_frames_before_pasting_in_order() {
    run(Paste::default(), WindowOptions { title: "Test paste".into(), width: 320., height: 200., min_width: 10., min_height: 10., placement: None, visible: false }).unwrap();
}

#[test]
fn a_mark_takes_the_place_of_the_wake_that_brought_the_click() {
    let jobs = Jobs::new().unwrap();
    let (reader, _requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    let mut queue = VecDeque::from([Event::Text("a".into()), Event::Wake, Event::Text("b".into()), enter(Mods::NONE)]);
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert!(jobs.mark_held(&mut queue));
    assert!(jobs.mark_held(&mut queue));
    assert_eq!(queue, [Event::Text("a".into()), Event::InputCaughtUp, Event::InputCaughtUp, Event::Text("b".into()), enter(Mods::NONE)]);
}

#[test]
fn a_click_seen_before_its_wake_waits_for_the_input_ahead_of_that_wake() {
    let jobs = Jobs::new().unwrap();
    let mut queue = VecDeque::from([Event::Timer, Event::Text("a".into()), Event::Wake, Event::Text("b".into())]);
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Timer));
    assert!(jobs.mark_held(&mut queue));
    assert_eq!(queue, [Event::Text("a".into()), Event::InputCaughtUp, Event::Wake, Event::Text("b".into())]);
    let mut queue = VecDeque::from([Event::Wake, Event::Text("b".into())]);
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert!(!jobs.mark_held(&mut queue));
    assert_eq!(queue, [Event::Text("b".into())]);
}
