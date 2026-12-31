#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn cloud_uses_separate_bounded_queue_and_keeps_cancellation() {
    let mut pool = Pool::new().unwrap();
    let (utilities, pending) = bounded(2);
    pool.utilities = utilities;
    let (general, jobs) = bounded(1);
    pool.tasks = general;
    for i in 1..=2 {
        let operation = syntra_core::command::Utility::Cloud { environment: "fixture".into(), prompt: "fixture".into() };
        pool.submit(RequestId(i), Request::Utility { cwd: String::new(), operation }).unwrap();
    }
    pool.submit(RequestId(3), Request::Stat { path: String::new(), base: None }).unwrap();
    assert_eq!(jobs.try_recv().unwrap().id, RequestId(3));
    pool.cancel(RequestId(1));
    assert!(pending.try_recv().unwrap().stop.load(Ordering::Acquire));
    pool.stop();
    assert!(pending.try_recv().unwrap().stop.load(Ordering::Acquire));
}
