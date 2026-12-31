#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn offline_backoff_is_bounded_persistent_and_reset_on_success() {
    let mut schedule = Schedule::default();
    assert_eq!(schedule.delay(10), Duration::ZERO);
    assert_eq!(schedule.startup_delay(10), STARTUP_DELAY);
    let at = now();
    for seconds in [900, 1800, 3600, 7200, 14400, 28800, 57600, 86400, 86400] {
        schedule.record(at, false);
        assert_eq!(schedule.delay(at + 5), Duration::from_secs(seconds - 5));
        assert_eq!(schedule.startup_delay(at + 5), Duration::from_secs(seconds - 5));
    }
    let path = std::env::temp_dir().join(format!("syntra-updates-{}-{}.json", std::process::id(), at));
    schedule.save(&path).unwrap();
    let mut restored = Schedule::read(&path);
    assert_eq!(restored.failures, 9);
    restored.record(at, true);
    restored.save(&path).unwrap();
    let restored = Schedule::read(&path);
    assert_eq!(restored.failures, 0);
    assert_eq!(restored.delay(at + 1), Duration::from_secs(DAILY - 1));
    assert_eq!(restored.startup_delay(at + 1), STARTUP_DELAY);
    fs::remove_file(path).unwrap();
}

#[test]
fn scheduled_and_manual_work_share_a_slot_and_cancellation_does_not_leak() {
    let control = Control::default();
    assert!(control.begin(Mode::Automatic).is_none());
    control.configure(true);
    let automatic = control.begin(Mode::Automatic).unwrap();
    assert!(control.begin(Mode::Manual).is_none());
    control.configure(false);
    assert!(automatic.load(SeqCst));
    control.finish();
    let manual = control.begin(Mode::Manual).unwrap();
    control.configure(false);
    assert!(!manual.load(SeqCst));
    assert!(control.begin(Mode::Manual).is_none());
    control.cancel(false);
    assert!(manual.load(SeqCst));
    control.finish();
    assert!(!control.begin(Mode::Manual).unwrap().load(SeqCst));
}

#[test]
fn restart_needs_a_ready_download_idle_window_and_acknowledged_checkpoint() {
    let (exit, _) = bounded(1);
    let (requests, _) = bounded(1);
    let (_, events) = bounded(1);
    let mut port = Port { control: Arc::default(), requests, events, exit, status: Status::default(), checking_exit: false, interrupted: false, restarting: false, enabled: None };
    assert!(!port.prepare_restart(false));
    port.status.phase = Phase::Ready;
    assert!(!port.prepare_restart(true));
    assert_eq!(port.status.phase, Phase::Deferred);
    for failure in [Failure::Busy, Failure::Save] {
        assert!(port.prepare_restart(false));
        assert!(!port.prepare_restart(false));
        port.checked(Err(failure), false);
        assert!(!port.restarting);
    }
    assert!(port.prepare_restart(false));
    port.checked(Ok(()), true);
    assert!(!port.restarting);
    assert!(port.prepare_restart(false));
    port.interrupt_restart();
    port.checked(Ok(()), false);
    assert!(!port.restarting);
    assert!(port.prepare_restart(false));
    port.checked(Ok(()), false);
    assert!(port.restarting);
    port.interrupt_restart();
    assert!(!port.restarting);
}

#[test]
fn an_update_needs_saved_work_and_stopped_processes() {
    let report = |left_running, workspace_saved, store_flushed, truncated| ShutdownReport { left_running, workspace_saved, store_flushed, truncated };
    assert_eq!(closed_cleanly(true, &report(Some(0), true, true, false)), Ok(()));
    assert_eq!(closed_cleanly(false, &report(Some(0), true, true, false)), Err(Failure::Save));
    for lost in [report(Some(0), false, true, false), report(Some(0), true, false, false), report(Some(0), false, false, true)] {
        assert_eq!(closed_cleanly(true, &lost), Err(Failure::Save));
    }
    assert_eq!(closed_cleanly(true, &report(None, true, true, true)), Err(Failure::Output));
    for left in [None, Some(2)] {
        assert_eq!(closed_cleanly(true, &report(left, true, true, false)), Err(Failure::Processes));
    }
}
