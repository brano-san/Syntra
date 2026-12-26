use super::*;
use windows::Win32::System::Threading::WaitForSingleObject;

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
