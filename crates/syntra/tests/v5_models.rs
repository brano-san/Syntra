#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Event, MouseButton, Mods};
use std::time::Instant;

#[test]
fn settings_and_effort_across_scales() {
    let shop = Workshop::new();
    let mut s = Stage::open(false, 1280, 800, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    for ru in [false, true] {
        if ru {
            s = s.restart(true, 1.);
            s.wait("project", |t| has(t, Role::TreeItem, "Orchard"));
        }
        let say = |en, ru_label| if ru { ru_label } else { en };
        s.event(Event::ThemeChanged { dark: true });
        s.event(Event::ReducedMotion(true));
        s.click(Role::Button, say("Settings", "Настройки"));
        s.click(Role::Tab, say("Providers", "Провайдеры"));
        s.click(Role::MenuItem, "Claude Code");
        s.click(Role::MenuItem, say("Claude · Default model", "Claude · Модель по умолчанию"));
        s.wait("catalogue", |t| has(t, Role::MenuItem, "Haiku"));
        s.node(Role::Heading, say("Model selection", "Выбор модели"));
        let lang = say("en", "ru");
        for pct in [100, 125, 150, 200] {
            s.resize(12 * pct, 8 * pct, pct as f32 / 100.);
            s.shot(&format!("v5-{lang}-model-{pct}"));
        }
        s.key(Key::Escape, Mods::NONE);
        s.key(Key::Escape, Mods::NONE);
        s.key(Key::Escape, Mods::NONE);
        s.ctrl('t');
        s.resize(720, 640, 1.5);
        let reason = say("Recommended model not listed", "Рекомендуемой модели нет в списке");
        s.wait("model status", |t| has(t, Role::Button, reason));
        s.shot(&format!("v5-{lang}-model-status-narrow"));
        s.resize(1280, 800, 1.);
        s.click(Role::Button, say("Model ·", "Модель ·"));
        s.click(Role::Button, say("Choose model", "Выбрать модель"));
        s.click(Role::MenuItem, "Haiku");
        assert!(!has(&s.tree(), Role::Button, reason));
        s.event(Event::ReducedMotion(false));
        for pct in [100, 125, 150, 200] {
            s.resize(12 * pct, 8 * pct, pct as f32 / 100.);
            let low = s.node(Role::ToggleButton, say("Effort · Low", "Усилие · Низкое")).bounds;
            let high = s.node(Role::ToggleButton, say("Effort · High", "Усилие · Высокое")).bounds;
            let (x, y) = center(low);
            let stop = center(high).0;
            s.press((x, y), MouseButton::Left);
            let mut timings = Vec::new();
            for i in 0..96 {
                let t = Instant::now();
                s.move_to((x + (stop - x) * i as f32 / 96., y));
                timings.push(t.elapsed().as_micros());
                if i == 33 {
                    s.shot(&format!("v5-{lang}-drag-{pct}"));
                }
            }
            s.release((stop - 16., y), MouseButton::Left);
            s.shot(&format!("v5-{lang}-settle-{pct}"));
            timings.sort_unstable();
            eprintln!("{lang} {pct} prepare us p50={} p95={} max={} over16667={}", timings[48], timings[91], timings[95], timings.iter().filter(|v| **v > 16667).count());
            assert_eq!(s.node(Role::ToggleButton, say("Effort · High", "Усилие · Высокое")).selected, Some(true));
        }
        s.key(Key::Escape, Mods::NONE);
        s.resize(1280, 800, 1.);
    }
    s.close();
}
