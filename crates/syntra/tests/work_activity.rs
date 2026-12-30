#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn actions_and_images_survive_restart_and_agent_links_open_the_child() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1600, 960, 1.);
    for (name, color, height) in [("before.png", [87, 130, 216, 255], 80), ("after.png", [57, 178, 140, 255], 60)] {
        let path = shop.0.join("Orchard").join(name);
        let mut pixels = vec![];
        for y in 0..height {
            for x in 0..140 {
                let bar = x % 20 > 4 && y > height - 8 - (x / 20) * 8 && y < height - 4;
                pixels.extend_from_slice(if bar { &color } else { &[43, 48, 57, 255] });
            }
        }
        png(std::fs::File::create(path).unwrap(), 140, height, &pixels);
    }
    s.pair();
    s.say(0, "image");
    s.wait_text("Viewed 1 image");
    s.click(Role::ToggleButton, "Viewed 1 image");
    s.wait("Claude thumbnail", |tree| has(tree, Role::Image, "Image 1"));
    s.say(1, "activity");
    s.answer("Both renderings checked.");
    assert!(s.node(Role::ToggleButton, "Edited 1 file").bounds.y < s.node(Role::ToggleButton, "Ran 3 commands").bounds.y);
    assert!(!has(&s.tree(), Role::Image, "before.png"));
    s.click(Role::ToggleButton, "Viewed 2 images");
    s.wait("Codex thumbnails", |tree| has(tree, Role::Image, "after.png"));
    s.wait("decoded thumbnails", |tree| {
        let images = nodes(tree, Role::Image);
        [("before.png", 80.), ("after.png", 60.)].into_iter().all(|(name, height)| images.iter().any(|n| n.name == name && n.focusable && (n.bounds.h - height).abs() < 0.5))
    });
    let before = s.node(Role::Image, "before.png").bounds;
    let after = s.node(Role::Image, "after.png").bounds;
    assert!(before.right() < after.x && before.y < after.y && before.w == after.w);
    s.shot("images-100");
    s.hit(after);
    s.wait("image viewer", |tree| has(tree, Role::Dialog, "Image viewer") && has(tree, Role::Image, "after.png"));
    s.key(Key::Escape, Mods::NONE);
    s.say(0, "agents 2 quick");
    s.wait_text("2 agents · 0 tasks");
    s.wait_text("Agents · 2/2 done");
    s.click(Role::ToggleButton, "Agents · 2/2 done");
    s.wait("expanded worker links", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Review changes" && n.bounds.h >= 24.));
    s.click(Role::Button, "Review changes");
    s.wait_text("Checks passed");
    s.click(Role::Button, "Main conversation");
    s.wait_text("Agents · 2/2 done");
    s.resize(2000, 1200, 1.25);
    s.shot("agents-125");
    let mut s = s.restart(true, 1.25);
    s.wait_text("Просмотрел 2 изображения");
    s.wait_text("Просмотрел 1 изображение");
    s.wait_text("Агенты · завершено 2/2");
    assert!(s.node(Role::ToggleButton, "Изменил файл").bounds.y < s.node(Role::ToggleButton, "Выполнил 3 команды").bounds.y);
    s.wait("restored images", |tree| has(tree, Role::Image, "after.png"));
    s.resize(2100, 1350, 1.5);
    s.shot("restored-150");
    s.resize(1900, 1640, 2.);
    s.shot("narrow-200");
    s.resize(1600, 960, 1.);
    if !has(&s.tree(), Role::Button, "Review changes") {
        s.click(Role::ToggleButton, "Агенты · завершено 2/2");
    }
    s.wait("expanded worker links", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Review changes" && n.bounds.h >= 24.));
    s.click(Role::Button, "Review changes");
    s.wait_text("Checks passed");
    s.close();
}
