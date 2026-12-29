#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use std::time::Instant;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Mods, MouseButton};

#[test]
fn every_transcript_link_has_a_working_copy_action_in_the_first_frame() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    let path = shop.0.join("Orchard/src/main.rs");
    let uri = format!("file:///{}", path.display().to_string().trim_start_matches('/')).replace('\\', "/").replace(' ', "%20");
    let links = [("website", "https://example.org/a?q=b"), ("source", "src/main.rs:2:1"), ("folder", "src/"), ("missing", "missing.txt"), ("fileuri", uri.as_str())];
    let message = links.map(|(label, target)| format!("[{label}]({target})")).join(" · ");
    s.say(0, &format!("text {message}"));
    s.wait("rendered links", |t| has(t, Role::Link, "fileuri") && !has(t, Role::Button, "Stop"));
    for trial in 0..3 {
        for (label, target) in links {
            let (x, y) = center(s.node(Role::Link, label).bounds);
            s.move_to((x, y));
            s.settle();
            s.desk.clipboard = None;
            let start = Instant::now();
            s.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE });
            s.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
            let input = start.elapsed();
            s.settle();
            let layout = start.elapsed();
            #[cfg(windows)]
            s.screen.draw_and_wait().unwrap();
            let elapsed = start.elapsed();
            let copy = s.find(Role::MenuItem, "Copy link").unwrap_or_else(|| panic!("no first-frame copy for {label}"));
            assert!(copy.enabled && copy.bounds.w > 0. && copy.bounds.h > 0.);
            s.hit(copy.bounds);
            assert_eq!(s.desk.clipboard.as_deref(), Some(target), "{label}");
            assert!(s.desk.urls.is_empty());
            assert!(!has(&s.tree(), Role::MenuItem, "Copy link"));
            eprintln!("{label} trial {trial} · input {input:?} · frame {:?} · GPU wait {:?} · total {elapsed:?}", layout - input, elapsed - layout);
        }
    }
    let source = s.node(Role::Link, "source").bounds;
    let website = s.node(Role::Link, "website").bounds;
    s.hit(source);
    s.hit(website);
    let copy = s.node(Role::MenuItem, "Copy link").bounds;
    s.hit(copy);
    assert_eq!(s.desk.clipboard.as_deref(), Some(links[0].1));
    assert!(s.desk.urls.is_empty());
    s.close();
}
