use super::*;

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn markup_is_not_interpreted_in_os_notifications() {
    assert_eq!(escape("A & B</text>"), "A &amp; B&lt;/text&gt;");
}

#[cfg(windows)]
#[test]
#[ignore = "submits a silent toast to the current Windows desktop"]
fn native_windows_toast() {
    struct Wake;
    impl Waker for Wake {
        fn wake(&self) {}
    }
    platform::identity();
    let (tx, rx) = bounded(8);
    let (sender, requests) = bounded(1);
    let worker = std::thread::spawn(move || platform::run(requests, Sink { tx, waker: Arc::new(Wake) }));
    let alert = Alert { destination: None, title: "Syntra".into(), body: "Тестовое уведомление".into(), sound: false, quiet: true };
    assert!(sender.send(Request::Show(alert)).is_ok());
    let state = rx.recv_timeout(std::time::Duration::from_secs(8));
    if let Ok(Response::Access(access)) = state {
        println!("Windows notification access {access:?}");
    }
    assert!(matches!(state, Ok(Response::Access(Access::Available))));
    assert!(!matches!(rx.recv_timeout(std::time::Duration::from_secs(2)), Ok(Response::Access(Access::Unavailable))));
    drop(sender);
    assert!(worker.join().is_ok());
}
