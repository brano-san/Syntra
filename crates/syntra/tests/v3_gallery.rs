#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

#[test]
fn gallery_from_stored_markdown_includes_virtualized_images_and_restores_the_chat() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1920, 1080, 1.);
    let root = shop.0.join("Orchard");
    s.event(Event::ReducedMotion(true));
    s.event(Event::ThemeChanged { dark: true });
    s.say(0, "mixed");
    s.wait("rendered sample", |t| has(t, Role::Text, "value = 42") && !has(t, Role::Button, "Stop"));
    let sample = s.pixels();
    png(std::fs::File::create(root.join("screenshot.png")).unwrap(), 1920, 1080, &sample);
    png(std::fs::File::create(root.join("sample.png")).unwrap(), 80, 40, &icons::BLUE.repeat(3200));
    s.say(0, "text ![First](sample.png)");
    s.wait("first image", |t| has(t, Role::Image, "First") && !has(t, Role::Button, "Stop"));
    s.say(0, &format!("text {}\n\n![Second](screenshot.png)\n\n![Third](missing.png)", "Text between screenshots. ".repeat(480)));
    s.wait("second image", |t| nodes(t, Role::Image).iter().any(|n| n.name.contains("Second") && n.bounds.w > 270.) && has(t, Role::Text, "Image unavailable") && !has(t, Role::Button, "Stop"));
    s.shot("v3-gallery-chat");
    let at = s.node(Role::Image, "Second").bounds;
    s.hit(at);
    s.wait("gallery at second image", |t| has(t, Role::Dialog, "Image viewer") && has(t, Role::Status, "2 / 3") && has(t, Role::Image, "screenshot.png"));
    s.shot("v3-gallery-fit");
    let frame = s.node(Role::Image, "screenshot.png").bounds;
    assert!(frame.x > 0. && frame.y > 0. && frame.right() < 1920. && frame.bottom() < 1080.);
    assert!((frame.w / frame.h - 16. / 9.).abs() < 0.01);
    s.click(Role::Button, "Actual size");
    s.wait("native pixels", |t| has(t, Role::Status, "100%"));
    s.shot("v3-gallery-native");
    s.wheel(frame, 2.);
    s.drag((920., 470.), (820., 530.));
    s.shot("v3-gallery-zoom");
    s.click(Role::Button, "More actions");
    s.wait("image actions", |t| has(t, Role::Button, "Show in folder") && has(t, Role::Button, "Copy image"));
    s.shot("v3-gallery-actions");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Left, Mods::NONE);
    s.wait("first image at physical size", |t| has(t, Role::Status, "1 / 3") && nodes(t, Role::Image).iter().any(|n| n.bounds.w == 80. && n.bounds.h == 40.));
    let image = s.node(Role::Image, "sample.png").bounds;
    let (x, y) = center(image);
    let frame = s.pixels();
    assert_eq!(s.sample(&frame, x, y), icons::BLUE);
    s.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 2, mods: Mods::NONE });
    s.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    s.wait("double click zoom", |t| has(t, Role::Status, "200%"));
    s.key(Key::Right, Mods::NONE);
    s.key(Key::Right, Mods::NONE);
    s.wait("missing third image", |t| has(t, Role::Status, "3 / 3") && has(t, Role::Status, "Cannot display"));
    s.key(Key::Escape, Mods::NONE);
    s.wait("chat restored", |t| has(t, Role::Image, "Second") && !has(t, Role::Dialog, "Image viewer"));
    assert_eq!(s.node(Role::Image, "Second").bounds, at);
    s.close();
}
