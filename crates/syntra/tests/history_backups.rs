#![allow(clippy::unwrap_used)]

mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn history_backups_are_visible_in_native_settings() {
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let data = shop.0.join("data");
    for number in 0..3 {
        std::fs::copy(data.join("syntra.db"), data.join(format!("syntra.db.backup.{number}"))).unwrap();
    }
    std::fs::write(data.join("syntra.db"), b"broken history").unwrap();
    let mut first = Stage::open(false, 1280, 960, 1.);
    first.event(Event::ReducedMotion(true));
    first.wait("recovery notice", |tree| has(tree, Role::Alert, "syntra.db.damaged.0"));
    first.shot("recovery");
    first.close();
    let mut s = Stage::open(false, 1280, 960, 1.);
    s.wait("initial tab", |tree| has(tree, Role::Edit, ""));
    s.wait("empty history reminder", |tree| has(tree, Role::Alert, "syntra.db.damaged.0"));
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Diagnostics");
    let listed = |tree: &syntra_gfx::a11y::Tree| count(tree, Role::MenuItem, "syntra.db.damaged.0") == 1 && (0..3).all(|n| count(tree, Role::MenuItem, &format!("syntra.db.backup.{n}")) == 1);
    s.wait("history backups", listed);
    s.shot("backups");
    s.resize(640, 720, 1.);
    s.key(Key::Char('f'), Mods::CTRL);
    s.text("syntra.db.");
    s.wait("filtered backups", listed);
    s.shot("backups-narrow");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.close();

    let database = data.join("syntra.db");
    let layout = syntra_core::layout::Layout::new();
    let original = serde_json::to_vec(&layout).unwrap();
    let store = syntra_store::Store::open(&database).unwrap();
    store.save_layout(syntra_core::ids::WindowId(1), layout).unwrap().wait().unwrap();
    drop(store);
    let mut bytes = std::fs::read(&database).unwrap();
    let at = bytes.windows(original.len()).position(|entry| entry == original).unwrap();
    bytes[at] = b'!';
    std::fs::write(&database, bytes).unwrap();
    let mut recovered = Stage::open(true, 640, 720, 1.);
    recovered.event(Event::ReducedMotion(true));
    recovered.wait("catalog recovery notice", |tree| has(tree, Role::Alert, "syntra.db.catalog.N"));
    recovered.shot("catalog-recovery");
    recovered.key(Key::Char('t'), Mods::CTRL);
    recovered.close();
    assert!(data.join("syntra.db.catalog.0").is_file());
    assert!(!data.join("syntra.db.catalog.1").exists());
}
