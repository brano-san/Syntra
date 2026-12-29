#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{DropPhase, Event, MouseButton, Mods, Key};
use syntra_gfx::render::Rect;
use std::fs;
use std::time::{Duration, Instant};

const CAPSULE: &str = include_str!("fixtures/capsule.xml");
const MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/ic_launcher" /></manifest>"#;
const LAUNCHER: &str = r#"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="@color/launcher" /><foreground android:drawable="@drawable/ic_launcher_foreground" /></adaptive-icon>"#;
const SKY: [u8; 4] = [57, 112, 212, 255];
const TEAL: [u8; 4] = [18, 155, 134, 255];
const GOLD: [u8; 4] = [255, 189, 99, 255];

fn color_xml(c: [u8; 4]) -> String {
    format!(r##"<resources><color name="launcher">#{:02x}{:02x}{:02x}</color></resources>"##, c[0], c[1], c[2])
}

fn sidebar(s: &mut Stage, project: &str, scale: f32) -> Rect {
    let side = s.node(Role::TreeItem, project).bounds;
    Rect::new((16. * scale).round(), (center(side).1 - 8. * scale).round(), 16. * scale, 16. * scale)
}

fn measured(s: &Stage, pixels: &[u8], r: Rect, target: [u8; 4]) -> usize {
    s.crop(pixels, r).as_chunks::<4>().0.iter().filter(|pixel| pixel.iter().zip(target).all(|(&x, y)| x.abs_diff(y) <= 3)).count()
}

fn wait_for_color(s: &mut Stage, project: &str, scale: f32, target: [u8; 4]) {
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(40));
        let r = sidebar(s, project, scale);
        let pixels = s.pixels();
        if measured(s, &pixels, r, target) > 18 {
            println!("{project} {target:?} after {:?}", start.elapsed());
            return;
        }
        if start.elapsed() > PATIENCE {
            s.shot("discovery-failed");
            panic!("missing color {target:?} at {r:?}\n{}", describe(&s.tree()));
        }
    }
}

fn capsule(s: &mut Stage, scale: f32, dark: bool) {
    let r = sidebar(s, "Orchard", scale);
    let frame = s.pixels();
    let value = |x: f32, y: f32| s.sample(&frame, r.x + x * scale, r.y + y * scale)[0];
    assert!(value(4., 11.) > 223 && value(11., 4.) > 223, "capsule ends, {scale}, {dark}");
    assert!(value(3., 3.) < 185 && value(12., 12.) < 185, "transparent margins or neutral surface, {scale}, {dark}: {r:?}, {}, {}", value(3., 3.), value(12., 12.));
    let gap = (0..4).map(|d| value(6. + d as f32, 9. - d as f32)).min().unwrap();
    assert!(gap < 233, "capsule seam, {scale}, {gap}");
}

fn menu(s: &mut Stage) {
    let p = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(p, MouseButton::Right);
    s.release(p, MouseButton::Right);
}

fn gallery(s: &mut Stage, russian: bool) {
    menu(s);
    s.click(Role::MenuItem, if russian { "Значок проекта" } else { "Project icon" });
    s.wait("adaptive icon alternative", |t| has(t, Role::MenuItem, "ic_launcher.xml"));
}

#[test]
fn launcher_and_capsule_follow_their_sources_and_survive_dpi_and_restart() {
    let shop = Workshop::new();
    let main = shop.0.join("Orchard/app/src/main");
    for dir in ["drawable", "values", "mipmap-anydpi-v26"] {
        fs::create_dir_all(main.join("res").join(dir)).unwrap();
    }
    let colors = main.join("res/values/colors.xml");
    let foreground = main.join("res/drawable/ic_launcher_foreground.xml");
    fs::write(main.join("AndroidManifest.xml"), MANIFEST).unwrap();
    fs::write(main.join("res/mipmap-anydpi-v26/ic_launcher.xml"), LAUNCHER).unwrap();
    fs::write(&foreground, CAPSULE).unwrap();
    fs::write(&colors, color_xml(SKY)).unwrap();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text Check the launcher");
    s.answer("Check the launcher");
    wait_for_color(&mut s, "Orchard", 1., SKY);
    let tab = s.node(Role::Tab, "Check the launcher").bounds;
    let px = s.pixels();
    assert!(measured(&s, &px, tab, SKY) > 18);
    let footer = s.in_pane(0, Role::Button, "Orchard").bounds;
    assert!(measured(&s, &px, footer, SKY) > 18);
    s.shot("adaptive-auto");
    fs::write(&colors, color_xml(TEAL)).unwrap();
    wait_for_color(&mut s, "Orchard", 1., TEAL);
    fs::write(&foreground, CAPSULE.replace("#FFFFFF", "#FFBD63")).unwrap();
    wait_for_color(&mut s, "Orchard", 1., GOLD);
    s.shot("adaptive-refreshed");
    fs::write(&foreground, CAPSULE).unwrap();
    menu(&mut s);
    s.click(Role::MenuItem, "Choose icon");
    s.pick(vec![foreground.clone()]);
    s.wait("icon source menu", |tree| has(tree, Role::TreeItem, "Orchard"));
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(25));
        let rect = sidebar(&mut s, "Orchard", 1.);
        let frame = s.pixels();
        if measured(&s, &frame, rect, TEAL) == 0 && measured(&s, &frame, rect, [255; 4]) > 25 {
            break;
        }
        assert!(start.elapsed() < PATIENCE, "foreground did not replace adaptive icon");
    }
    capsule(&mut s, 1., true);
    gallery(&mut s, false);
    s.node(Role::MenuItem, "Reset icon");
    s.shot("capsule-gallery");
    s.key(Key::Escape, Mods::NONE);
    s.ctrl('t');
    let web = shop.0.join("Relay/public");
    fs::create_dir_all(&web).unwrap();
    fs::write(web.join("favicon.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48"><rect x="1" y="1" width="46" height="46" rx="12" fill="#3970d4"/><path d="M25 5 12 27H23L20 43 36 20H25Z" fill="#fff"/></svg>"##).unwrap();
    shop.add(&mut s, "Relay");
    s.say(0, "text Prepare the web preview");
    s.answer("Prepare the web preview");
    wait_for_color(&mut s, "Relay", 1., SKY);
    s.shot("web-and-capsule");
    s.click(Role::Tab, "Check the launcher");
    s.say(0, "slow 3");
    s.wait_text("streaming");
    let at = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.move_to(at);
    s.shot("capsule-working");
    s.click(Role::Tab, "Prepare the web preview");
    s.move_to((400., 300.));
    for dpi in [100, 125, 150, 175, 200] {
        let scale = dpi as f32 / 100.;
        if dpi != 100 {
            s.resize(12 * dpi, 8 * dpi, scale);
            wait_for_color(&mut s, "Orchard", scale, [255; 4]);
        }
        for dark in [true, false] {
            s.event(Event::ThemeChanged { dark });
            s.settle();
            s.shot(&format!("capsule-{}-{dpi}", if dark { "dark" } else { "light" }));
            capsule(&mut s, scale, dark);
        }
    }
    s.close();
    fs::write(&colors, color_xml(SKY)).unwrap();
    let mut s = Stage::open(true, 1280, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("restored project", |t| has(t, Role::TreeItem, "Orchard"));
    wait_for_color(&mut s, "Orchard", 1., [255; 4]);
    gallery(&mut s, true);
    s.node(Role::MenuItem, "Сбросить значок");
    s.shot("capsule-restored-ru");
    s.click(Role::MenuItem, "ic_launcher.xml");
    wait_for_color(&mut s, "Orchard", 1., SKY);
    gallery(&mut s, true);
    s.click(Role::MenuItem, "Сбросить значок");
    fs::write(&colors, color_xml(TEAL)).unwrap();
    wait_for_color(&mut s, "Orchard", 1., TEAL);
    gallery(&mut s, true);
    s.node(Role::MenuItem, "Определить автоматически");
    s.shot("adaptive-gallery-ru");
    s.key(Key::Escape, Mods::NONE);
    let (x, y) = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.event(Event::Files { x, y, phase: DropPhase::Over, paths: vec![] });
    s.shot("icon-drop");
    s.event(Event::Files { x, y, phase: DropPhase::Drop, paths: vec![foreground.clone()] });
    let start = Instant::now();
    loop {
        s.step(Duration::from_millis(25));
        let r = sidebar(&mut s, "Orchard", 1.);
        let px = s.pixels();
        if measured(&s, &px, r, TEAL) == 0 {
            break;
        }
        assert!(start.elapsed() < PATIENCE, "drop did not replace icon");
    }
    capsule(&mut s, 1., true);
    s.close();
    fs::remove_file(foreground).unwrap();
    let mut s = Stage::open(true, 1280, 720, 1.);
    s.wait("restored project", |t| has(t, Role::TreeItem, "Orchard"));
    wait_for_color(&mut s, "Orchard", 1., [255; 4]);
    capsule(&mut s, 1., true);
    s.shot("capsule-offline");
    s.close();
}
