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
            assert!(!s.tree().nodes.iter().any(|n| shows(n, "USD")));
            s.shot(&format!("turn-usage-{codex}-{ru}"));
            s.key(Key::Escape, Mods::NONE);
        }
        s.close();
    }
}
