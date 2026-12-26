#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

#[test]
fn native_scale() {
    stage::bilingual_frames(&[(1366, 768, 1.), (1920, 1080, 1.), (2560, 1440, 1.)]);
}
