#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods, MouseButton};

#[test]
fn usage_popup_for_each_provider_is_available_from_the_saved_turn_in_both_languages() {
    for codex in [false, true] {
        let shop = Workshop::new();
        let mut s = shop.start(false, 1180, 800, 1.);
        s.event(Event::ReducedMotion(true));
        if codex {
            s.select(0, "Codex");
        }
        s.say(0, "mixed");
        s.answer("Checking the project.");
        for ru in [false, true] {
            if ru {
                s = s.restart(true, 1.);
                s.event(Event::ReducedMotion(true));
                s.wait_text("Checking the project");
            }
            let title = if ru { "Статистика хода" } else { "Turn metrics" };
            s.wait(title, |tree| has(tree, Role::Button, title));
            let metrics = s.node(Role::Button, title).bounds;
            let copy = nodes(&s.tree(), Role::Button).into_iter().map(|n| n.bounds).find(|r| (r.y - metrics.y).abs() < 1. && (r.right() - metrics.x).abs() < 1.).unwrap();
            assert_eq!(copy.h, metrics.h);
            s.move_to(center(metrics));
            if std::env::var_os("SYNTRA_SHOTS").is_some() {
                std::thread::sleep(std::time::Duration::from_millis(330));
                s.settle();
                s.shot(&format!("metrics-compact-{codex}-{ru}"));
            }
            s.hit(metrics);
            s.wait(title, |tree| has(tree, Role::Menu, title));
            let label = if ru { "Всего" } else { "Total" };
            assert_eq!(s.node(Role::Text, label).value.as_deref(), Some(if codex { "15" } else { "3" }));
            if !codex {
                assert_eq!(s.node(Role::Text, if ru { "Основной агент" } else { "Main agent" }).value.as_deref(), Some("3"));
            }
            s.move_to((30., 10.));
            s.shot(&format!("metrics-details-{codex}-{ru}"));
            s.click(Role::MenuItem, if ru { "Копировать точные" } else { "Copy exact" });
            let clipboard = s.desk.clipboard.as_deref().unwrap();
            let total = if codex { 15 } else { 3 };
            assert!(clipboard.starts_with(&format!("{label}\t{total}\n")));
            assert!(!clipboard.contains("Checking"));
            if has(&s.tree(), Role::Menu, title) {
                s.key(Key::Escape, Mods::NONE);
            }
            if ru {
                s.resize(435, 510, 1.);
                let viewport = s.node(Role::List, "mixed").bounds;
                s.wheel(viewport, 500.);
            }
            let r = s.node(Role::Text, "Checking the project").bounds;
            let position = (r.x + 12., r.y + r.h / 2.);
            assert!(nodes(&s.tree(), Role::List).iter().any(|list| list.bounds.contains(position.0, position.1)));
            s.press(position, MouseButton::Right);
            s.release(position, MouseButton::Right);
            s.click(Role::MenuItem, if ru { "Расход за ход" } else { "Token usage for this turn" });
            let input = if ru { "Входные токены" } else { "Input tokens" };
            let output = if ru { "Выходные токены" } else { "Output tokens" };
            s.wait_text(input);
            assert_eq!(s.node(Role::Text, input).value.as_deref(), Some(if codex { "10" } else { "2" }));
            assert_eq!(s.node(Role::Text, output).value.as_deref(), Some(if codex { "5" } else { "1" }));
            if !codex {
                assert_eq!(s.node(Role::Text, if ru { "Основной агент" } else { "Main agent" }).value.as_deref(), Some("3"));
            }
            assert!(!s.tree().nodes.iter().any(|n| shows(n, "USD")));
            s.shot(&format!("turn-usage-{codex}-{ru}"));
            s.key(Key::Escape, Mods::NONE);
        }
        s.close();
    }
}
