use super::*;
use windows::Win32::System::Threading::WaitForSingleObject;

#[test]
fn short_text_is_ready_before_the_next_key_and_other_formats_stay_queued() {
    let jobs = Jobs::new().unwrap();
    assert!(jobs.immediate_paste(|| panic!()).is_none());
    assert!(jobs.queue_read(17));
    let event = jobs.immediate_paste(|| Some("Привет 🙂".into()));
    assert!(matches!(event, Some(Event::Clipboard { token: 17, content }) if content.text.as_deref() == Some("Привет 🙂")));
    assert!(!jobs.copying());
    assert!(jobs.immediate_paste(|| panic!()).is_none());
    assert!(jobs.queue_read(18));
    assert!(jobs.immediate_paste(|| None).is_none());
    assert!(jobs.queue_read(19));
    assert!(jobs.immediate_paste(|| panic!()).is_none());
    assert_eq!(*jobs.reads.borrow(), [18, 19]);
    assert!(jobs.copying());
    jobs.reads.borrow_mut().clear();
    jobs.converting.set(true);
    assert!(jobs.queue_read(20));
    assert!(jobs.immediate_paste(|| panic!()).is_none());
    assert_eq!(*jobs.reads.borrow(), [20]);
}

#[test]
fn conversion_signals_once_and_returns_the_callers_token() {
    let jobs = Jobs::new().unwrap();
    jobs.convert(u64::MAX, Snapshot::default()).unwrap();
    // SAFETY: The job owner keeps the completion event live across both waits.
    unsafe {
        assert_eq!(WaitForSingleObject(jobs.handle(), 2000), WAIT_OBJECT_0);
        assert_eq!(WaitForSingleObject(jobs.handle(), 0), WAIT_TIMEOUT);
    }
    assert_eq!(jobs.results.try_recv().unwrap(), Event::Clipboard { token: u64::MAX, content: Default::default() });
    assert!(jobs.results.try_recv().is_err());
}
