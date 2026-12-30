#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn cybersecurity_notice_replaces_warning_and_restores_the_original_draft() {
    let lab = Workshop::new();
    let mut s = lab.start(true, 1600, 1000, 1.);
    s.event(Event::ReducedMotion(true));
    s.event(Event::ThemeChanged { dark: true });
    s.click(Role::Button, "Модель ·");
    s.click(Role::Button, "Выбрать модель");
    s.click(Role::MenuItem, "Codex");
    s.key(Key::Escape, Mods::NONE);
    s.key(Key::Escape, Mods::NONE);
    s.node(Role::Button, "Модель · Codex");
    s.ctrl('b');
    s.resize(1120, 660, 1.25);
    let prompt = "cyber Проверка обработки отказа";
    s.say(0, prompt);
    s.move_to((1050., 440.));
    s.wait_text("Предупреждение о кибербезопасности");
    s.shot("warning");
    let tree = s.wait_text("Запрос заблокирован Codex");
    assert_eq!(count(&tree, Role::Text, "Запрос заблокирован Codex"), 1);
    assert!(!has(&tree, Role::Text, "Предупреждение о кибербезопасности"));
    assert!(!has(&tree, Role::Text, "HTTP 403"));
    s.shot("blocked");
    s.click(Role::ToggleButton, "Подробнее");
    s.wait_text("HTTP 403");
    s.node(Role::Button, "Открыть справочный центр");
    s.shot("details");
    s.resize(520, 800, 1.5);
    s.event(Event::ThemeChanged { dark: false });
    s.settle();
    s.shot("narrow");
    s.resize(1120, 660, 1.25);
    s.click(Role::ToggleButton, "Подробнее");
    s.say(0, "cyber continue");
    s.answer("Request completed.");
    s.wait_text("Ход завершён");
    s.shot("completed");
    let mut s = s.restart(false, 1.);
    s.wait_text("Codex blocked the request");
    s.wait_text("Cybersecurity warning · Turn completed");
    assert_eq!(count(&s.tree(), Role::Button, "Edit request"), 1);
    s.click(Role::Button, "Edit request");
    assert_eq!(s.node(Role::Edit, "").value.as_deref(), Some(prompt));
    s.text(" edited");
    s.click(Role::Button, "Edit request");
    assert_eq!(s.node(Role::Edit, "").value.as_deref(), Some("cyber Проверка обработки отказа edited"));
    assert_eq!(count(&s.tree(), Role::Text, prompt), 1);
    s.shot("restored");
    s.close();
}
