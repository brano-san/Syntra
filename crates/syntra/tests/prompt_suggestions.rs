#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn prompts_travel_from_each_provider_into_an_editable_draft_only_on_tab() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1360, 850, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    assert_eq!(s.node(Role::MenuItem, "Prompt suggestions").value.as_deref(), Some("On"));
    s.shot("prompt-settings");
    s.key(Key::Escape, Mods::NONE);
    for provider in ["Claude", "Codex"] {
        if provider == "Codex" {
            s.ctrl('t');
        }
        s.select(0, provider);
        s.say(0, "text Finished checking the build");
        let prompt = format!("Run the {provider} tests");
        s.wait("next prompt", |t| nodes(t, Role::Edit).iter().any(|e| e.help.as_deref().is_some_and(|h| h.contains(&prompt))));
        assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(""));
        s.shot(&format!("prompt-{provider}"));
        s.key(Key::Tab, Mods::NONE);
        assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some(prompt.as_str()));
        assert!(!has(&s.tree(), Role::Button, "Stop"));
        s.ctrl('a');
        s.text("text Updated the build");
        s.key(Key::Enter, Mods::NONE);
        s.wait("follow-up prompt", |t| nodes(t, Role::Edit).iter().any(|e| e.help.as_deref().is_some_and(|h| h.contains(&prompt))));
        s.key(Key::Escape, Mods::NONE);
        let edit = s.node(Role::Edit, "Write");
        assert!(!edit.help.as_deref().is_some_and(|h| h.contains(&prompt)));
        assert_eq!(edit.value.as_deref(), Some(""));
        assert!(!has(&s.tree(), Role::Text, &prompt));
    }
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    s.click(Role::MenuItem, "Prompt suggestions");
    s.wait("suggestions disabled", |t| nodes(t, Role::MenuItem).iter().any(|e| e.name == "Prompt suggestions" && e.value.as_deref() == Some("Off")));
    s.close();
    let mut s = shop.start(false, 1360, 850, 1.);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    assert_eq!(s.node(Role::MenuItem, "Prompt suggestions").value.as_deref(), Some("Off"));
    s.close();
}
