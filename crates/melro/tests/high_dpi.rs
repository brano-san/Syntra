#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

#[test]
fn double_scale() {
    stage::bilingual_frames(&[(1280, 720, 2.), (1366, 768, 2.), (1920, 1080, 2.)]);
}
