#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

#[test]
fn commands_are_typed_and_mutations_are_confirmed() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 800, 1.);
    s.event(Event::ReducedMotion(true));
    s.select(0, "Codex");
    s.say(0, "text base");
    s.answer("base");
    for (command, result) in [
        ("/apps", "Calendar"),
        ("/plugins", "Lab plugin"),
        ("/hooks", "Lab event"),
        ("/memories", "Orchard memo"),
        ("/experimental", "lab-feature"),
        ("/mcp", "Orchard MCP"),
        ("/rc", "disabled"),
        ("/remote", "disabled"),
        ("/goal orchard objective", "orchard objective"),
        ("/goal", "orchard objective"),
        ("/goal pause", "paused"),
        ("/goal resume", "active"),
        ("/goal clear", "Goal cleared"),
        ("/feedback --send fixture only", "Feedback sent"),
        ("/review", "Review started"),
    ] {
        s.say(0, command);
        if command.contains(' ') || command == "/review" {
            if command == "/review" {
                s.shot("codex-review");
                s.key(Key::Escape, Mods::NONE);
                assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("/review"));
                s.key(Key::Enter, Mods::NONE);
            }
            s.click(Role::Button, "Confirm command");
        }
        s.wait(result, |t| t.nodes.iter().any(|n| n.name.contains(result)) && nodes(t, Role::Edit).iter().any(|e| e.name.contains("Write") && e.value.as_deref().is_none_or(str::is_empty)));
        if command == "/mcp" {
            assert!(describe(&s.tree()).contains("Browser untested"));
            s.shot("codex-mcp");
        }
        s.key(Key::Escape, Mods::NONE);
    }
    s.answer("Review complete");
    assert_eq!(count(&s.tree(), Role::Text, "Review complete"), 1);
    s.say(0, "/fork");
    s.wait("forked Codex conversation", |t| nodes(t, Role::Tab).len() == 2 && count(t, Role::Text, "Review complete") == 1);
    s.say(0, "text forked answer");
    s.answer("forked answer");
    s.shot("codex-fork");
    s.close();
}
