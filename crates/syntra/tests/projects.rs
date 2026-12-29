#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

use stage::icons::*;

#[test]
fn project_icons_persist() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    pair(&mut s, &shop);
    s.shot("projects");
    let mut pixels = PINK.repeat(1536 * 768);
    pixels[..1536 * 6 * 4].fill(0);
    let mut large = Vec::new();
    let mut encoder = png::Encoder::new(&mut large, 1536, 768);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::NoCompression);
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    assert!(large.len() > 4 << 20);
    assign(&mut s, &shop, "Orchard", "large.png", &large);
    wait_icon(&mut s, "Orchard", "text one", PINK);
    s.close();
    {
        let db = syntra_store::Store::open(shop.0.join("data/syntra.db")).unwrap();
        let projects = db.snapshot().unwrap().wait().unwrap().projects;
        let orchard = projects.iter().find(|p| p.name == "Orchard").unwrap();
        let bytes = db.icon(orchard.id).unwrap().wait().unwrap().unwrap().original;
        assert!(bytes.len() < 256 * 128 * 4);
        let saved = syntra::runtime::decode_image(&bytes, u32::MAX).unwrap();
        assert_eq!((saved.width, saved.height), (256, 128));
        assert_eq!(&saved.rgba[..4], &[0; 4]);
        assert_eq!(&saved.rgba[256 * 4..256 * 4 + 4], &PINK);
        let meadow = projects.iter().find(|p| p.name == "Meadow").unwrap();
        let legacy = std::fs::read(shop.0.join("blue.ico")).unwrap();
        db.set_icon(meadow.id, meadow.icon_revision + 1, Some(legacy)).unwrap().wait().unwrap();
    }
    let mut s = Stage::open(false, 1366, 768, 1.);
    s.wait("restored tabs", |t| has(t, Role::Tab, "text two") && has(t, Role::Tab, "text one"));
    wait_icon(&mut s, "Orchard", "text one", PINK);
    wait_icon(&mut s, "Meadow", "text two", BLUE);
    let side = s.node(Role::TreeItem, "Orchard").bounds;
    let tab = s.node(Role::Tab, "text one").bounds;
    let frame = s.pixels();
    for (x, y) in [(side.x + 16., side.y + side.h * 0.5), (tab.x + 18., tab.y + 17.)] {
        assert_eq!(s.sample(&frame, x - 6., y), PINK);
        assert_ne!(s.sample(&frame, x, y - 6.), PINK);
        assert_ne!(s.sample(&frame, x, y + 6.), PINK);
    }
    s.answer("two");
    s.shot("projects-restored");
    s.close();
}
