mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

#[test]
fn default_titles_use_the_isolated_provider_and_stay_out_of_history() {
    let shop = Workshop::new();
    shop.provider_defaults(true);
    let mut s = Stage::open(false, 1360, 850, 1.);
    s.wait("initial tab", |t| has(t, Role::Edit, ""));
    shop.add(&mut s, "Orchard");
    s.event(Event::ReducedMotion(true));
    let setting = "Generate titles with Claude Code";
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    assert_eq!(s.node(Role::MenuItem, setting).value.as_deref(), Some("On"));
    s.click(Role::MenuItem, setting);
    assert_eq!(s.node(Role::MenuItem, setting).value.as_deref(), Some("Off"));
    s.click(Role::MenuItem, setting);
    s.wait("title opt-in", |t| nodes(t, Role::MenuItem).iter().any(|e| e.name == setting && e.value.as_deref() == Some("On")));
    assert_eq!(s.node(Role::MenuItem, "Generate titles with Codex").value.as_deref(), Some("On"));
    s.shot("feedback06-opt-in");
    s.key(Key::Escape, Mods::NONE);
    s.select(0, "Claude");
    s.say(0, "text orchard-431");
    s.answer("orchard-431");
    let title = "Verified orchard";
    s.wait("isolated title", |t| nodes(t, Role::Tab).iter().any(|n| n.name.contains(title)));
    assert!(!has(&s.tree(), Role::Text, title));
    s.shot("feedback06-title");
    s.close();
    let mut s = shop.start(false, 1360, 850, 1.);
    s.wait("restored title", |t| nodes(t, Role::Tab).iter().any(|n| n.name.contains(title)));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    assert_eq!(s.node(Role::MenuItem, setting).value.as_deref(), Some("On"));
    s.close();
}
