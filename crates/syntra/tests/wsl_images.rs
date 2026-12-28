#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[path = "stage/wsl.rs"]
mod wsl;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
#[ignore = "requires the isolated WSL stage with test providers and SYNTRA_HOSTD"]
fn wsl_image_snapshot_survives_removal_of_the_entire_remote_fixture() {
    let remote = wsl::Project::new("Orchard", "");
    let shop = Workshop::new();
    for (name, color) in [("before.png", icons::PINK), ("after.png", icons::BLUE)] {
        let file = std::fs::File::create_new(remote.path.join(name)).unwrap();
        png(file, 160, 80, &color.repeat(160 * 80));
    }
    let mut s = shop.start(false, 1280, 800, 1.);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    s.click(Role::Button, "Project ·");
    let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds;
    s.hit(entry);
    s.select(0, "Codex");
    s.say(0, "activity");
    s.answer("Both renderings checked.");
    s.click(Role::ToggleButton, "Viewed 2 images");
    s.wait("remote capture", |t| nodes(t, Role::Image).iter().filter(|n| n.name.ends_with(".png") && (n.bounds.h - 70.).abs() < 1.).count() == 2);
    s.shot("wsl-saved-images");
    let processes = remote.processes(false);
    s.close();
    remote.check_exit(&processes);
    drop(remote);
    let mut s = Stage::open(true, 1280, 800, 1.);
    s.wait("restored thumbnails", |t| nodes(t, Role::Image).iter().filter(|n| n.name.ends_with(".png") && (n.bounds.h - 70.).abs() < 1.).count() == 2);
    s.shot("wsl-offline-images");
    s.click(Role::Image, "before.png");
    for (name, color) in [("before.png", icons::PINK), ("after.png", icons::BLUE)] {
        s.wait("stored original", |t| has(t, Role::Dialog, "Просмотр изображений") && has(t, Role::Image, name));
        let image = s.node(Role::Image, name).bounds;
        assert_eq!((image.w, image.h), (160., 80.));
        let (x, y) = center(image);
        let frame = s.pixels();
        assert_eq!(s.sample(&frame, x, y), color);
        s.key(Key::Right, Mods::NONE);
    }
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
