#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn effort_motion_retargets_without_jumps_and_sleeps_when_idle() {
    let a = App::new(false);
    let chat = &a.chats[&a.current().unwrap()];
    let track = Rect::new(0., 0., 240., 4.);
    let start = Instant::now();
    let mut m = EffortMotion::default();
    let frame = |m: &mut EffortMotion, ms, idx, animate| m.frame(1, chat, track, 3, Some(idx), (start + Duration::from_millis(ms), animate));
    assert!(!frame(&mut m, 0, 0, true));
    assert!(frame(&mut m, 10, 2, true));
    assert!(frame(&mut m, 55, 2, true));
    let before = m.position;
    assert!((0.1..0.99).contains(&before));
    assert!(frame(&mut m, 55, 0, true));
    assert_eq!(m.position, before);
    assert!(!frame(&mut m, 220, 0, true));
    assert_eq!(m.position, 0.);
    assert!(m.press(0.));
    m.drag(61.);
    assert_eq!(m.gesture.as_ref().unwrap().preview, 0);
    m.drag(66.);
    assert_eq!(m.gesture.as_ref().unwrap().preview, 1);
    m.drag(58.);
    assert_eq!(m.gesture.as_ref().unwrap().preview, 1);
    assert_eq!(m.position, 58. / 240.);
    m.cancel();
    assert!(!frame(&mut m, 225, 2, false));
    assert_eq!(m.position, 1.);
    assert!(!m.frame(1, chat, track, 1, Some(0), (start, true)));
    assert_eq!(m.position, 0.5);
    assert!(!m.press(12.));
}
