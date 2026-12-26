#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

#[test]
fn scaled_displays() {
    stage::bilingual_frames(&[(1280, 720, 1.), (1366, 768, 1.25), (1920, 1080, 1.5), (2560, 1440, 1.75), (2560, 1440, 2.)]);
}
