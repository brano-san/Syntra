#![allow(clippy::unwrap_used)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn chat_previews_a_screenshot_from_another_folder_before_opening_the_gallery() {
    let shop = Workshop::new();
    let path = std::env::var_os("SYNTRA_TEST_SCREENSHOT").map(std::path::PathBuf::from).unwrap_or_else(|| {
        let path = shop.0.join("provider-compatibility.png");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/screenshots/syntra_main.png"), &path).unwrap();
        path
    });
    let bytes = std::fs::read(&path).unwrap();
    let image = syntra::runtime::decode_image(&bytes, u32::MAX).unwrap();
    let ratio = image.width as f32 / image.height as f32;
    assert!(!path.starts_with(shop.0.join("Orchard")));
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.event(Event::ThemeChanged { dark: true });
    let label = "Предупреждение о старой версии Codex";
    let link = path.to_str().unwrap().replace('\\', "/").replace(' ', "%20");
    s.say(0, &format!("text ![{label}]({link})"));
    s.wait("inline screenshot", |t| !has(t, Role::Button, "Stop") && nodes(t, Role::Image).iter().any(|n| n.name == label && n.bounds.w > 100. && (n.bounds.w / n.bounds.h - ratio).abs() < 0.02));
    s.settle();
    let at = s.node(Role::Image, label).bounds;
    assert!(!has(&s.tree(), Role::Dialog, "Image viewer"));
    let frame = s.pixels();
    let colors = (1..20).flat_map(|x| (1..12).map(move |y| (x, y))).map(|(x, y)| s.sample(&frame, at.x + at.w * x as f32 / 20., at.y + at.h * y as f32 / 12.)).collect::<std::collections::HashSet<_>>();
    assert!(colors.len() > 5);
    s.shot("chat-inline-preview");
    s.hit(at);
    let name = path.file_name().unwrap().to_str().unwrap();
    s.wait("original screenshot", |t| has(t, Role::Dialog, "Image viewer") && nodes(t, Role::Image).iter().any(|n| n.name.contains(name) && n.bounds.w > at.w));
    s.shot("chat-inline-gallery");
    s.key(Key::Escape, Mods::NONE);
    s.wait("back to preview", |t| has(t, Role::Image, label) && !has(t, Role::Dialog, "Image viewer"));
    s.close();
}
