#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use std::time::Duration;

#[test]
fn recover_one_image_without_disturbing_its_neighbor() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 810, 1.);
    let first = shop.0.join("Orchard/before.png");
    let missing = shop.0.join("after.png");
    png(std::fs::File::create_new(&first).unwrap(), 220, 110, &icons::PINK.repeat(220 * 110));
    png(std::fs::File::create_new(&missing).unwrap(), 192, 96, &icons::BLUE.repeat(192 * 96));
    s.select(0, "Codex");
    s.say(0, "activity");
    s.answer("Both renderings checked.");
    s.click(Role::ToggleButton, "Viewed 2 images");
    s.wait("one valid thumbnail and one failure", |t| has(t, Role::Image, "before.png") && nodes(t, Role::ToggleButton).iter().any(|n| n.name == "Could not load 1 image" && n.focusable && n.bounds.h >= 26.));
    s.shot("images-unavailable");
    s.click(Role::ToggleButton, "Could not load 1 image");
    s.wait("manual recovery", |t| has(t, Role::Button, "Locate original"));
    s.shot("images-diagnostics");
    s.click(Role::Button, "Locate original");
    s.pick(vec![missing.clone()]);
    s.wait("both thumbnails", |t| nodes(t, Role::Image).iter().filter(|n| n.name.ends_with(".png") && (n.bounds.h - 70.).abs() < 1.).count() == 2);
    s.step(Duration::from_millis(100));
    s.shot("images-recovered");
    s.close();
    png(std::fs::File::create(&first).unwrap(), 140, 50, &icons::BLUE.repeat(140 * 50));
    std::fs::remove_file(missing).unwrap();
    let mut s = Stage::open(true, 1366, 810, 1.);
    s.wait("restored images", |t| has(t, Role::Image, "before.png") && has(t, Role::Image, "after.png"));
    s.click(Role::Image, "before.png");
    for (name, width, color) in [("before.png", 220., icons::PINK), ("after.png", 192., icons::BLUE)] {
        s.wait("original bytes", |t| has(t, Role::Dialog, "Просмотр изображений") && has(t, Role::Image, name));
        let image = s.node(Role::Image, name).bounds;
        let (x, y) = center(image);
        assert_eq!(image.w, width);
        let frame = s.pixels();
        assert_eq!(s.sample(&frame, x, y), color);
        s.key(Key::Right, Mods::NONE);
    }
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
