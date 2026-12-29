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
    let mut s = Stage::open(false, 1280, 960, 1.);
    s.wait("initial tab", |tree| has(tree, Role::Edit, ""));
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Diagnostics");
    let listed = |tree: &syntra_gfx::a11y::Tree| (0..3).all(|n| count(tree, Role::MenuItem, &format!("syntra.db.backup.{n}")) == 1);
    s.wait("history backups", listed);
    s.shot("backups");
    s.resize(640, 720, 1.);
    s.key(Key::Char('f'), Mods::CTRL);
    s.text("syntra.db.backup");
    s.wait("filtered backups", listed);
    s.shot("backups-narrow");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
