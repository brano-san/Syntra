#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn shutdown_releases_database_before_immediate_restart() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.text("Сохранить");
    let lock = std::fs::File::options().read(true).write(true).open(shop.0.join("data/syntra.db.lock")).unwrap();
    for i in 0..6 {
        assert!(lock.try_lock().is_err());
        s.close();
        lock.try_lock().expect("database still owned after close");
        lock.unlock().unwrap();
        s = Stage::open(i % 2 == 0, 1280, 720, 1.);
        s.wait("draft", |tree| nodes(tree, Role::Edit).iter().any(|n| n.value.as_deref() == Some("Сохранить")));
    }
    s.close();
}
