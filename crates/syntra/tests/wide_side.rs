#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn wide_usage_and_environment_search() {
    let shop = Workshop::new();
    let mut s = shop.start(true, 2560, 1440, 1.25);
    s.event(syntra_gfx::input::Event::ReducedMotion(true));
    s.text("/btw");
    s.key(Key::Enter, Mods::NONE);
    s.shot("v4-wide-side");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Настройки");
    s.click(Role::Tab, "О Syntra");
    s.shot("v4-about");
    s.click(Role::Tab, "Среды выполнения");
    s.shot("v4-environments");
    s.click(Role::Edit, "Найти настройку");
    s.text("WSL");
    s.wait("search by old category", |t| has(t, Role::Heading, "Среды выполнения"));
    s.close();
}
