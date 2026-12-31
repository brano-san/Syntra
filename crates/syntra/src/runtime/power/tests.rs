use super::*;

#[test]
fn windows_power_request_is_reused_and_released() {
    let mut power = Inhibitor::default();
    assert!(power.request.is_none());
    power.update(true, false);
    let handle = *power.request.as_ref().unwrap().0;
    assert!(!handle.is_invalid());
    power.update(true, false);
    assert_eq!(*power.request.as_ref().unwrap().0, handle);
    power.update(false, false);
    assert!(power.request.is_none());
}
