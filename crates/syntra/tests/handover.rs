#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;
use std::time::{Duration, Instant};

#[test]
fn a_busy_folder_opens_once_released() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.say(0, "text compass");
    s.answer("compass");
    s.close();

    let file = std::fs::File::options().read(true).write(true).open(shop.0.join("data/syntra.db.lock")).unwrap();
    let deadline = Instant::now() + PATIENCE;
    while file.try_lock().is_err() {
        assert!(Instant::now() < deadline, "the closed window kept its data locked");
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut s = Stage::open(false, 1280, 720, 1.);
    let tree = s.wait("opening", |t| t.nodes.iter().any(|n| n.role == Role::Alert && n.name.starts_with("Opening your chats")));
    assert!(!has(&tree, Role::Edit, "") && !has(&tree, Role::Tab, ""));
    s.shot("opening");
    drop(file);
    s.wait_text("compass");
    s.close();
}
