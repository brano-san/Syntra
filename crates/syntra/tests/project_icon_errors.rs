#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, MouseButton};

fn choose(s: &mut Stage, shop: &Workshop, file: &str, reason: &str) {
    let at = center(s.node(Role::TreeItem, "Orchard").bounds);
    s.press(at, MouseButton::Right);
    s.release(at, MouseButton::Right);
    s.click(Role::MenuItem, "Выбрать значок");
    s.pick(vec![shop.0.join(file)]);
    s.wait(reason, |t| has(t, Role::Alert, reason));
    let msg = s.node(Role::Alert, reason).name;
    assert!(!msg.contains(['\u{1e}', '\u{1f}']) && !msg.contains(file), "{msg}");
    assert!(icons::icons(s, "Orchard", "text one", icons::BLUE));
}

#[test]
fn rejected_icons_explain_the_reason_and_preserve_the_saved_icon() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, "text one");
    s.answer("one");
    let mut good = Vec::new();
    png(&mut good, 16, 16, &icons::BLUE.repeat(256));
    icons::assign(&mut s, &shop, "Orchard", "blue.png", &good);
    icons::wait_icon(&mut s, "Orchard", "text one", icons::BLUE);
    icons::assign(&mut s, &shop, "Orchard", "wrong.png", b"unrecognized");
    s.wait("icon formats", |t| has(t, Role::Alert, "PNG, SVG, JPEG, GIF, WebP, ICO or Android XML"));
    let alert = s.node(Role::Alert, "Unrecognized project icon format");
    assert!(!alert.name.contains("MiB") && !alert.name.contains("МиБ"));
    s.shot("icon-error-en");

    let mut s = s.restart(true, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("saved project", |t| has(t, Role::TreeItem, "Orchard") && has(t, Role::Tab, "text one"));
    icons::wait_icon(&mut s, "Orchard", "text one", icons::BLUE);
    choose(&mut s, &shop, "wrong.png", "PNG, SVG, JPEG, GIF, WebP, ICO или Android XML");
    std::fs::write(shop.0.join("empty.ico"), []).unwrap();
    choose(&mut s, &shop, "empty.ico", "пуст");
    std::fs::write(shop.0.join("broken.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    choose(&mut s, &shop, "broken.png", "повреждено");
    std::fs::File::create(shop.0.join("large.jpg")).unwrap().set_len((64 << 20) + 1).unwrap();
    choose(&mut s, &shop, "large.jpg", "больше 64 МиБ");
    choose(&mut s, &shop, "missing.png", "перемещён или удалён");
    choose(&mut s, &shop, "wrong.png", "PNG, SVG, JPEG, GIF, WebP, ICO или Android XML");
    let wide = s.node(Role::Alert, "Формат значка проекта не распознан");
    assert!(wide.bounds.bottom() <= s.node(Role::Edit, "Напишите сообщение").bounds.y);
    s.shot("icon-error-ru-wide");
    s.resize(400, 540, 1.);
    let alert = s.node(Role::Alert, "значка проекта");
    assert!(!alert.name.contains("МиБ") && !alert.name.contains("MiB"));
    assert!(alert.bounds.h >= wide.bounds.h && alert.bounds.h > 38.);
    assert!(alert.bounds.x >= 0. && alert.bounds.right() <= 400.);
    assert!(alert.bounds.bottom() <= s.node(Role::Edit, "Напишите сообщение").bounds.y);
    s.shot("icon-error-ru");
    s.resize(1280, 800, 1.);
    icons::wait_icon(&mut s, "Orchard", "text one", icons::BLUE);
    let mut s = s.restart(false, 1.);
    s.wait("saved icon", |t| has(t, Role::TreeItem, "Orchard") && has(t, Role::Tab, "text one"));
    icons::wait_icon(&mut s, "Orchard", "text one", icons::BLUE);
    s.close();
}
