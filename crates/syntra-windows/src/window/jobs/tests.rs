use super::*;
use super::super::{Host, run, wide};
use syntra_gfx::{
    shell::*,
    text::{Gfx, TextBackend},
    input::HitArea,
    a11y::Tree,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows_core::PCWSTR;
use std::time::Duration;

#[test]
fn short_text_is_ready_before_the_next_key_and_other_formats_stay_queued() {
    let jobs = Jobs::new().unwrap();
    let (reader, requests) = sync_channel(1);
    jobs.reader.replace(Some(reader));
    assert!(jobs.queue_read(17));
    let mut queue = VecDeque::from([Event::Text("next".into()), Event::Wake, Event::Timer]);
    assert_eq!(requests.try_recv(), Ok(17));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Wake));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Timer));
    assert_eq!(jobs.next_event(&mut queue), None);
    jobs.ordered.set(Some(std::time::Instant::now()));
    assert_eq!(jobs.next_event(&mut queue), Some(failed_read(17)));
    assert_eq!(jobs.next_event(&mut queue), Some(Event::Text("next".into())));
    for token in 18..=32 {
        assert!(jobs.queue_read(token));
    }
    assert!(!jobs.queue_read(33));
    assert!(requests.try_recv().is_err());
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
