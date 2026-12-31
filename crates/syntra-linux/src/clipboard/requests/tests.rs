use super::*;
use crate::clipboard::Clipboard;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use winit::event_loop::EventLoopProxyProvider;

#[derive(Debug, Default)]
struct Wakes(AtomicUsize);
impl EventLoopProxyProvider for Wakes {
    fn wake_up(&self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}
fn requests(capacity: usize) -> (Requests, crossbeam_channel::Receiver<Event>, Arc<Wakes>) {
    let wakes = Arc::new(Wakes::default());
    let (sender, events) = crossbeam_channel::bounded(capacity);
    let replies = Replies { proxy: EventLoopProxy::new(wakes.clone()), sender };
    (Requests { replies, pending: None, converting: Weak::new(), chooser: Weak::new(), unanswered: Vec::new() }, events, wakes)
}
fn pending(token: u64) -> Option<Pending> {
    Some(Pending { token, expires: Instant::now(), waiting: Vec::new(), parts: Vec::new() })
}
fn answered(event: Event) -> u64 {
    let Event::Clipboard { token, content } = event else { panic!("{event:?}") };
    assert_eq!(content, ClipboardContent { failed: true, ..Default::default() });
    token
}

#[test]
fn a_full_event_queue_delays_a_clipboard_answer_without_losing_it() {
    let (mut requests, events, wakes) = requests(128);
    for _ in 0..128 {
        requests.replies.sender.try_send(Event::Wake).unwrap();
    }
    requests.pending = pending(7);
    requests.finish();
    let limit = Instant::now() + Duration::from_secs(5);
    while requests.converting.strong_count() != 0 {
        assert!(Instant::now() < limit);
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(wakes.0.load(Ordering::Acquire), 0);
    for _ in 0..128 {
        assert!(matches!(events.recv_timeout(Duration::from_secs(5)), Ok(Event::Wake)));
    }
    assert_eq!(answered(events.recv_timeout(Duration::from_secs(5)).unwrap()), 7);
}

#[test]
fn a_clipboard_request_made_while_another_is_converted_is_answered_at_once() {
    let (mut requests, events, wakes) = requests(1);
    let busy = Arc::new(());
    requests.converting = Arc::downgrade(&busy);
    requests.replies.sender.try_send(Event::Wake).unwrap();
    requests.pending = pending(9);
    requests.finish();
    assert_eq!(wakes.0.load(Ordering::Acquire), 1);
    assert_eq!(requests.answers().into_iter().map(answered).collect::<Vec<_>>(), [9]);
    assert!(requests.answers().is_empty());
    assert_eq!(events.len(), 1);
}

#[test]
fn a_silent_selection_owner_ends_the_middle_click_paste() {
    let now = Instant::now();
    let mut clipboard = Clipboard { primary: Some((AsyncRequestSerial::get(), 5, now + ANSWER_LIMIT)), ..Default::default() };
    assert_eq!(clipboard.deadline(), Some(now + ANSWER_LIMIT));
    assert!(clipboard.expired(now).is_none());
    assert_eq!(clipboard.expired(now + ANSWER_LIMIT).map(answered), Some(5));
    assert!(clipboard.deadline().is_none() && clipboard.expired(now + ANSWER_LIMIT).is_none());
}
