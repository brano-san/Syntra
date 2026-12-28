#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{ClipboardContent, Event, Key, Mods, MouseButton};
use std::time::{Duration, Instant};

fn chart(width: u32, height: u32, offset: u32) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let column = x * 12 / width;
            let row = y * 12 / height;
            let color = if column == 0 || column == 11 || row <= 1 || row == 11 {
                [32, 38, 51, 255]
            } else if x * 12 % width > width / 5 && row >= 3 + (column * 13 + offset) % 7 {
                if column > 7 {
                    [104, 200, 176, 255]
                } else {
                    [115, 164, 248, 255]
                }
            } else if y * 12 % height < 12 {
                [54, 60, 73, 255]
            } else {
                [32, 38, 51, 255]
            };
            pixels.extend_from_slice(&color);
        }
    }
    let mut data = vec![];
    png(&mut data, width, height, &pixels);
    data
}

fn advance(s: &mut Stage, ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        s.step(Duration::from_millis(12));
    }
}

#[test]
fn screenshots_fit_and_preview_without_losing_draft_or_selection() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.say(0, "text Compare the charts");
    s.answer("Compare the charts");
    s.text("Compare these views");
    s.key(Key::Left, Mods { shift: true, ..Mods::NONE });
    s.paste(ClipboardContent { png: Some(chart(640, 360, 1)), ..Default::default() });
    s.wait("pasted screenshot", |t| has(t, Role::Image, "paste.png"));
    let thumb = s.node(Role::Image, "paste.png").bounds;
    assert!((40.0..=48.0).contains(&thumb.h));
    assert!((thumb.w / thumb.h - 16. / 9.).abs() < 0.01);
    s.move_to(center(thumb));
    s.wait("preview metadata", |t| has(t, Role::Status, "640 × 360"));
    advance(&mut s, 180);
    let status = s.node(Role::Status, "640 × 360");
    assert!(status.name.contains("PNG") && status.name.contains("KiB"), "{}", status.name);
    assert!(status.bounds.bottom() <= thumb.y);
    s.shot("attachments-hover");
    s.move_to((10., 10.));
    s.wait("preview dismissed", |t| !has(t, Role::Status, "640 × 360"));
    let mut paths = Vec::new();
    for i in 0..4 {
        let path = shop.0.join(format!("results-{i}.png"));
        std::fs::write(&path, chart(420, 300, i)).unwrap();
        paths.push(path);
    }
    s.paste(ClipboardContent { files: paths, ..Default::default() });
    s.wait("all thumbnails", |t| nodes(t, Role::Image).len() == 5);
    s.shot("attachments-row");
    s.click(Role::Button, "Preview · results-0");
    s.wait("second picture", |t| has(t, Role::Status, "2 / 5") && has(t, Role::Image, "results-0"));
    s.press((350., 140.), MouseButton::Forward);
    s.release((350., 140.), MouseButton::Forward);
    s.wait("forward", |t| has(t, Role::Status, "3 / 5") && has(t, Role::Image, "results-1"));
    s.press((350., 140.), MouseButton::Back);
    s.release((350., 140.), MouseButton::Back);
    s.wait("back", |t| has(t, Role::Status, "2 / 5"));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Remove attachment · results-0");
    s.text("!");
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("Compare these view!"));
    advance(&mut s, 200);
    let replaced = shop.0.join("results-0.png");
    std::fs::write(&replaced, chart(160, 320, 3)).unwrap();
    s.paste(ClipboardContent { files: vec![replaced], ..Default::default() });
    s.wait("replaced image", |t| nodes(t, Role::Image).iter().any(|n| n.name.ends_with("results-0.png") && (n.bounds.w / n.bounds.h - 0.5).abs() < 0.01));
    let replaced = s.node(Role::Image, "results-0.png").bounds;
    s.move_to(center(replaced));
    s.wait("refreshed metadata", |t| has(t, Role::Status, "160 × 320"));
    s.move_to((10., 10.));
    s.event(Event::ThemeChanged { dark: false });
    for (w, h, k) in [(860, 760, 1.25), (720, 850, 1.5), (740, 1120, 2.)] {
        s.resize(w, h, k);
        s.wait("resized", |t| has(t, Role::Image, "paste.png"));
        let image = s.node(Role::Image, "paste.png");
        assert!(image.bounds.right() < w as f32);
        let id = s.node(Role::Button, "Preview · paste.png").id;
        s.event(Event::A11yFocus(id));
        s.wait("focused preview", |t| has(t, Role::Status, "640 × 360"));
        advance(&mut s, 180);
        let card = s.node(Role::Status, "640 × 360").bounds;
        assert!(card.x >= 0. && card.right() <= w as f32 && card.y > 0. && card.bottom() < h as f32);
        s.shot(&format!("attachments-light-{}", (k * 100.) as u32));
    }
    s.node(Role::Button, "Attachments");
    s.close();
}
