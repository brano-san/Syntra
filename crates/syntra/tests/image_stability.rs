#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::time::{Duration, Instant};
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

fn write_sample(path: &std::path::Path, color: [u8; 4]) {
    let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), 800, 250);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::NoCompression);
    encoder.write_header().unwrap().write_image_data(&color.repeat(800 * 250)).unwrap();
}

fn visible(s: &mut Stage, pixels: &[u8]) -> [bool; 3] {
    let tree = s.tree();
    [("First", icons::PINK), ("Second", icons::BLUE), ("Repeated", icons::PINK)].map(|(name, expected)| {
        let Some(node) = tree.nodes.iter().find(|node| node.role == Role::Image && node.name == name) else { return false };
        let (x, y) = center(node.bounds);
        node.bounds.w > 100. && node.bounds.h > 40. && [-30., 0., 30.].into_iter().all(|dx| s.sample(pixels, x + dx, y) == expected)
    })
}

fn next_frame(s: &mut Stage) -> [bool; 3] {
    std::thread::sleep(Duration::from_millis(32));
    s.event(Event::Wake);
    s.event(Event::Timer);
    let pixels = s.pixels();
    visible(s, &pixels)
}

#[test]
#[ignore = "requires syntra-lab and a native graphics device, takes at least 60 seconds"]
fn visible_images_stay_ready_for_one_minute() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 900, 1.);
    for (name, color) in [("before.png", icons::PINK), ("after.png", icons::BLUE)] {
        write_sample(&shop.0.join("Orchard").join(name), color);
    }
    s.select(0, "Codex");
    s.say(0, "stream-images");
    let deadline = Instant::now() + PATIENCE;
    let mut loaded = [false; 3];
    loop {
        let current = next_frame(&mut s);
        for i in 0..3 {
            assert!(!loaded[i] || current[i], "image {i} disappeared while its neighbors were loading");
        }
        loaded = current;
        if loaded == [true; 3] {
            break;
        }
        assert!(Instant::now() < deadline, "images did not load\n{}", describe(&s.tree()));
    }
    s.shot("images-streaming");
    let start = Instant::now();
    let mut frames = 0;
    let mut streaming = 0;
    while start.elapsed() < Duration::from_secs(60) {
        let current = next_frame(&mut s);
        assert_eq!(current, loaded, "frame {frames} at {:?}", start.elapsed());
        frames += 1;
        if has(&s.tree(), Role::Button, "Stop") {
            streaming += 1;
        }
    }
    eprintln!("{} ms, {frames} captured frames, {streaming} during streaming, zero dropped images", start.elapsed().as_millis());
    assert!(streaming >= 2 && frames > streaming);
    s.shot("images-idle");
    let tab = s.in_pane(0, Role::Tab, "").name;
    s.ctrl('t');
    s.wait("new tab", |tree| nodes(tree, Role::Tab).len() == 2);
    s.click(Role::Tab, &tab);
    assert_eq!(next_frame(&mut s), loaded);
    s.resize(1024, 880, 1.);
    let deadline = Instant::now() + PATIENCE;
    while next_frame(&mut s) != loaded {
        assert!(Instant::now() < deadline, "images were not restored after graphics device recreation");
    }
    for _ in 0..15 {
        assert_eq!(next_frame(&mut s), loaded);
    }
    let path = shop.0.join("Orchard/after.png");
    let green = [0, 255, 0, 255];
    let initial = path.metadata().unwrap();
    let replacement = path.with_file_name("replacement.png");
    write_sample(&replacement, green);
    std::fs::File::options().write(true).open(&replacement).unwrap().set_modified(initial.modified().unwrap()).unwrap();
    std::fs::rename(replacement, &path).unwrap();
    assert_eq!(path.metadata().unwrap().modified().unwrap(), initial.modified().unwrap());
    assert_eq!(path.metadata().unwrap().len(), initial.len());
    s.event(Event::Focus(false));
    s.event(Event::Focus(true));
    let deadline = Instant::now() + PATIENCE;
    loop {
        std::thread::sleep(Duration::from_millis(32));
        s.event(Event::Wake);
        s.event(Event::Timer);
        let pixels = s.pixels();
        let (x, y) = center(s.node(Role::Image, "Second").bounds);
        let color = s.sample(&pixels, x, y);
        if color == green {
            break;
        }
        assert_eq!(color, icons::BLUE);
        assert!(Instant::now() < deadline, "file replacement did not update the image");
    }
    s.shot("images-replaced");
    std::fs::remove_file(&path).unwrap();
    s.event(Event::Focus(false));
    s.event(Event::Focus(true));
    s.wait("deleted file", |tree| has(tree, Role::Text, "Image unavailable") && !has(tree, Role::Image, "Second"));
    std::fs::write(&path, b"damaged").unwrap();
    s.click(Role::Button, "Retry");
    s.step(Duration::from_millis(250));
    for _ in 0..15 {
        assert_eq!(next_frame(&mut s), [true, false, true]);
    }
    write_sample(&path, icons::BLUE);
    s.click(Role::Button, "Retry");
    let deadline = Instant::now() + PATIENCE;
    while next_frame(&mut s) != loaded {
        assert!(Instant::now() < deadline, "manual retry did not restore the repaired image");
    }
    s.close();
}
