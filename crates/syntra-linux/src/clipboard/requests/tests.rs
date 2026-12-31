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
    Some(Pending { token, expires: Instant::now(), waiting: Vec::new(), parts: Vec::new(), broken: true })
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
    let mut clipboard = Clipboard::default();
    assert!(clipboard.wait(Some(AsyncRequestSerial::get()), 5, now));
    assert_eq!(clipboard.deadline(), Some(now + ANSWER_LIMIT));
    assert!(clipboard.expired(now).is_empty());
    assert_eq!(clipboard.expired(now + ANSWER_LIMIT).into_iter().map(answered).collect::<Vec<_>>(), [5]);
    assert!(clipboard.deadline().is_none() && clipboard.expired(now + ANSWER_LIMIT).is_empty());
}

#[derive(Debug)]
struct Offered(TypeHint, Result<&'static str, std::io::ErrorKind>);
impl TypedData for Offered {
    fn type_(&self) -> &dyn winit::data_transfer::TransferType {
        &self.0
    }
    fn try_read(&self) -> Option<Box<dyn std::io::BufRead>> {
        None
    }
    fn try_as_uris(&self) -> std::io::Result<Vec<String>> {
        Ok(self.1?.lines().map(str::to_owned).collect())
    }
    fn try_as_string(&self) -> std::io::Result<String> {
        Ok(self.1?.to_owned())
    }
}

#[test]
fn two_middle_click_pastes_are_answered_separately() {
    let now = Instant::now();
    let mut clipboard = Clipboard::default();
    let serials = [AsyncRequestSerial::get(), AsyncRequestSerial::get()];
    for (serial, token) in serials.into_iter().zip([1, 2]) {
        assert!(clipboard.wait(Some(serial), token, now));
    }
    for (serial, token) in serials.into_iter().zip([1, 2]).rev() {
        let [Some(Event::Clipboard { token: answered, content }), None] = clipboard.received(serial, &Offered(TypeHint::Plaintext, Ok("text"))) else { panic!() };
        assert_eq!((answered, content.text.as_deref(), content.failed), (token, Some("text"), false));
    }
    assert!(clipboard.deadline().is_none());
}

#[test]
fn a_middle_click_paste_that_cannot_start_is_reported() {
    let now = Instant::now();
    let mut clipboard = Clipboard::default();
    assert!(clipboard.wait(None, 3, now));
    assert_eq!(clipboard.deadline(), Some(now));
    assert_eq!(clipboard.expired(now).into_iter().map(answered).collect::<Vec<_>>(), [3]);
    for token in 0..super::super::PRIMARY_LIMIT as u64 {
        assert!(clipboard.wait(None, token, now));
    }
    assert!(!clipboard.wait(None, 99, now));
}

#[test]
fn a_clipboard_without_supported_data_is_empty_and_a_failed_start_is_an_error() {
    let unsupported = || (Err(FetchError::TransferType), TypeHint::Plaintext);
    let lost = || (Err(FetchError::UnknownTransfer(winit::data_transfer::DataTransferId::from_raw(1))), PNG);
    for (started, failed) in [(vec![unsupported()], false), (vec![unsupported(), lost()], true)] {
        let (mut requests, _events, _) = requests(1);
        requests.wait(4, started, Instant::now());
        assert!(requests.pending.is_none());
        let [Event::Clipboard { token: 4, content }] = &requests.answers()[..] else { panic!() };
        assert_eq!(*content, ClipboardContent { failed, ..Default::default() });
    }
}

#[test]
fn only_unreadable_clipboard_data_counts_as_a_failed_read() {
    let broken = std::io::ErrorKind::InvalidData;
    for (parts, silent, failed, files) in [
        (vec![Offered(TypeHint::UriList, Ok("https://example.org/a"))], false, false, 0),
        (vec![Offered(TypeHint::UriList, Ok("file:///tmp/a"))], false, false, 1),
        (vec![Offered(TypeHint::UriList, Err(broken))], false, true, 0),
        (vec![Offered(TypeHint::UriList, Ok("https://example.org/a")), Offered(TypeHint::Plaintext, Err(broken))], false, true, 0),
        (vec![Offered(TypeHint::UriList, Ok("https://example.org/a"))], true, true, 0),
        (vec![Offered(TypeHint::UriList, Ok("file:///tmp/a"))], true, false, 1),
    ] {
        let (mut requests, events, _) = requests(1);
        let parts: Vec<_> = parts.into_iter().map(|part| (part.0, Arc::new(part) as Arc<dyn TypedData>)).collect();
        let started: Vec<_> = parts.iter().map(|(kind, _)| (Ok(AsyncRequestSerial::get()), *kind)).chain(silent.then(|| (Ok(AsyncRequestSerial::get()), PNG))).collect();
        let serials: Vec<_> = started.iter().filter_map(|(serial, _)| serial.as_ref().ok().copied()).collect();
        requests.wait(6, started, Instant::now());
        for (serial, (_, data)) in serials.into_iter().zip(&parts) {
            assert!(requests.receive(serial, data));
        }
        if silent {
            requests.finish();
        }
        let Ok(Event::Clipboard { token: 6, content }) = events.recv_timeout(Duration::from_secs(5)) else { panic!() };
        assert_eq!((content.failed, content.files.len()), (failed, files), "{parts:?}");
    }
}
